use crate::{AgentMessage, AgentMessageContent, UserMessage, UserMessageContent};
use acp_thread::ClientUserMessageId;
use agent_client_protocol::v2::schema as acp_v2;
use agent_settings::AgentProfileId;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use collections::{HashMap, HashSet, IndexMap};
use futures::{FutureExt, future::Shared};
use gpui::{BackgroundExecutor, Global, Task};
use indoc::indoc;
use language_model::Speed;
use parking_lot::Mutex;
use project::AgentId;
use serde::{Deserialize, Serialize};
use sqlez::{
    bindable::{Bind, Column},
    connection::Connection,
    statement::Statement,
};
use std::{
    io::{ErrorKind, Read},
    path::PathBuf,
    sync::Arc,
};
use ui::{App, SharedString};
use util::{ResultExt, path_list::PathList};
use zed_env_vars::ZED_STATELESS;

pub type DbMessage = crate::Message;
pub type DbLanguageModel = crate::legacy_thread::SerializedLanguageModel;

#[derive(Debug, Clone)]
pub struct DbThreadMetadata {
    pub id: acp_v2::SessionId,
    pub parent_session_id: Option<acp_v2::SessionId>,
    pub title: SharedString,
    pub updated_at: DateTime<Utc>,
    pub created_at: Option<DateTime<Utc>>,
    /// The workspace folder paths this thread was created against, sorted
    /// lexicographically. Used for grouping threads by project in the sidebar.
    pub folder_paths: PathList,
}

/// Result of compressing thread message rows into the zstd BLOB format.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MessageCompactionStats {
    pub threads: usize,
    pub messages: usize,
    pub compressed_messages: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
    /// Threads left untouched because they matched the exclusion set.
    pub excluded_threads: usize,
}

/// Threads an offline compaction must leave untouched.
///
/// The compactor runs with the editor closed, so "currently being worked on"
/// is expressed as a recency window over `threads.updated_at` plus any exact
/// ids the operator names. A thread whose timestamp cannot be parsed is
/// excluded: compaction must not touch a row it cannot classify.
#[derive(Debug, Clone, Default)]
pub struct CompactionExclusions {
    pub thread_ids: std::collections::HashSet<String>,
    pub updated_since: Option<DateTime<Utc>>,
}

impl CompactionExclusions {
    fn excludes(&self, id: &str, updated_at: &str) -> bool {
        if self.thread_ids.contains(id) {
            return true;
        }
        let Some(cutoff) = self.updated_since else {
            return false;
        };
        match DateTime::parse_from_rfc3339(updated_at) {
            Ok(updated_at) => updated_at.with_timezone(&Utc) >= cutoff,
            Err(error) => {
                log::warn!(
                    "thread compaction could not parse updated_at {updated_at:?} for \
                     {id}: {error:#}; excluding it"
                );
                true
            }
        }
    }
}

impl From<&DbThreadMetadata> for acp_thread::AgentSessionInfo {
    fn from(meta: &DbThreadMetadata) -> Self {
        Self {
            session_id: meta.id.clone(),
            work_dirs: Some(meta.folder_paths.clone()),
            title: Some(meta.title.clone()),
            updated_at: Some(meta.updated_at),
            created_at: meta.created_at,
            meta: None,
        }
    }
}

/// Lifecycle status of a durable parent→child subagent spawn edge (Study 5 / C4,
/// `omc:Provenance` / `SEPIO:0000058`, reference model: `codex-rs/agent-graph-store`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadSpawnEdgeStatus {
    Active,
    Completed,
    Failed,
    Cancelled,
}

impl ThreadSpawnEdgeStatus {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "active" => Ok(Self::Active),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => anyhow::bail!("unknown thread spawn edge status: `{other}`"),
        }
    }
}

/// Durable parent→child subagent spawn-graph edge persisted in `threads.db`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSpawnEdge {
    pub parent_thread_id: acp_v2::SessionId,
    pub child_thread_id: acp_v2::SessionId,
    pub status: ThreadSpawnEdgeStatus,
    pub depth: u8,
    /// Optional digest or identifier binding the edge to its `DelegationAuthority`.
    pub delegation_digest: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DbThread {
    pub title: SharedString,
    pub messages: Vec<Arc<DbMessage>>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub detailed_summary: Option<SharedString>,
    #[serde(default)]
    pub initial_project_snapshot: Option<Arc<crate::ProjectSnapshot>>,
    #[serde(default)]
    pub cumulative_token_usage: language_model::TokenUsage,
    #[serde(default)]
    pub request_token_usage: HashMap<acp_thread::ClientUserMessageId, language_model::TokenUsage>,
    #[serde(default)]
    pub model: Option<DbLanguageModel>,
    #[serde(default)]
    pub profile: Option<AgentProfileId>,
    /// The thread's intrinsic agent identity (S5, D2/D6). Required: the
    /// operator ruled no backward compatibility, so pre-S5 blobs without an
    /// identity are abandoned rather than defaulted. Subagents persist
    /// their inherited identity.
    pub agent_id: AgentId,
    #[serde(default)]
    pub delegation_authority: Option<crate::DelegationAuthority>,
    #[serde(default)]
    pub subagent_context: Option<crate::SubagentContext>,
    #[serde(default)]
    pub speed: Option<Speed>,
    #[serde(default, alias = "reasoning_effort")]
    pub thinking_effort: Option<String>,
    #[serde(default)]
    pub thinking_enabled: bool,
    #[serde(default)]
    pub thread_only: bool,
    #[serde(default)]
    pub profile_downgraded_for_restricted_workspace: bool,
    #[serde(default)]
    pub draft_prompt: Option<Vec<acp_v2::ContentBlock>>,
    #[serde(default)]
    pub ui_scroll_position: Option<SerializedScrollPosition>,
    #[serde(default)]
    pub sandboxed_terminal_temp_dir: Option<PathBuf>,
    /// Sandbox escalations the user approved "for the rest of this thread".
    /// Persisted so reopening a thread keeps its grants. See
    /// [`crate::sandboxing::ThreadSandboxGrants`].
    #[serde(default)]
    pub sandbox_grants: DbSandboxGrants,
    /// zed-kask: D100 (Seam A) — this thread is privacy-marked: its
    /// inference resolves only to a local Ollama or llama.cpp model, and
    /// content it produces carries the private provenance mark at ingest. Serialized in the D28 metadata blob; a legacy blob
    /// without the field reads as unmarked — threads written before D100
    /// existed were never marked, so the default is honest history, not a
    /// fail-open (the routing gate fails closed on load).
    #[serde(default)]
    pub private_inference_marked: bool,
    /// Monotonic: any private provenance has touched this thread. Separate
    /// from the current routing mark so the one-way private latch survives
    /// truncation and reload.
    #[serde(default)]
    pub private_history_seen: bool,
    /// Per-turn verified execution provenance (`provider`, `model`, `private`,
    /// optional `memory_status`), keyed by user message ID.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub request_provenance: HashMap<acp_thread::ClientUserMessageId, acp_thread::RequestProvenance>,
}

/// Serialized form of the sandbox permissions the user granted "for the rest of
/// this thread" (the "Allow for this thread" prompt option). Stored inside the
/// thread blob; round-trips with [`crate::sandboxing::ThreadSandboxGrants`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DbSandboxGrants {
    /// Paths granted write access, each paired with the canonical
    /// (symlink-resolved) target established when the grant was approved; each
    /// covers its whole subtree. Legacy rows stored a bare path string per
    /// entry, which still deserializes (as a grant with no resolved canonical)
    /// via [`settings::GrantedWritePath`]'s string-or-object format.
    #[serde(default)]
    pub write_paths: Vec<settings::GrantedWritePath>,
    /// Host patterns granted network access, in canonical string form (e.g.
    /// `github.com`, `*.npmjs.org`). Parsed back into patterns on load.
    #[serde(default)]
    pub network_hosts: Vec<String>,
    /// Whether arbitrary-host network access was granted.
    #[serde(default)]
    pub network_any_host: bool,
    /// Whether unrestricted filesystem writes (the broad escape hatch) were
    /// granted.
    #[serde(default)]
    pub allow_fs_write_all: bool,

    /// Whether the model-requested fully-unsandboxed escape was granted.
    #[serde(default)]
    pub unsandboxed: bool,
    /// Whether running commands unsandboxed was allowed because the OS sandbox
    /// could not be created (the fallback prompt's "for this thread" option).
    #[serde(default)]
    pub sandbox_fallback: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SerializedScrollPosition {
    pub item_ix: usize,
    pub offset_in_item: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SharedThread {
    pub title: SharedString,
    pub messages: Vec<Arc<DbMessage>>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub model: Option<DbLanguageModel>,
    #[serde(default)]
    pub delegation_authority: Option<crate::DelegationAuthority>,
    /// zed-kask: D100 (Seam A) — the privacy mark travels with the shared
    /// content, so an imported private-marked thread re-arms its routing
    /// gate on load instead of silently running on a public provider.
    #[serde(default)]
    pub private_inference_marked: bool,
    #[serde(default)]
    pub private_history_seen: bool,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub request_provenance: HashMap<acp_thread::ClientUserMessageId, acp_thread::RequestProvenance>,
    pub version: String,
}

impl SharedThread {
    pub const VERSION: &'static str = "1.0.0";

    pub fn from_db_thread(thread: &DbThread) -> Self {
        Self {
            title: thread.title.clone(),
            messages: thread.messages.clone(),
            updated_at: thread.updated_at,
            model: thread.model.clone(),
            delegation_authority: thread.delegation_authority.clone(),
            private_inference_marked: thread.private_inference_marked,
            private_history_seen: thread.private_history_seen,
            request_provenance: thread.request_provenance.clone(),
            version: Self::VERSION.to_string(),
        }
    }

    pub fn to_db_thread(self) -> DbThread {
        DbThread {
            title: format!("🔗 {}", self.title).into(),
            messages: self.messages,
            updated_at: self.updated_at,
            detailed_summary: None,
            initial_project_snapshot: None,
            cumulative_token_usage: Default::default(),
            request_token_usage: Default::default(),
            model: self.model,
            profile: None,
            // A shared/imported thread is a new local thread: the importer
            // picks the agent when opening it, so it starts as the native
            // Zed agent.
            agent_id: crate::ZED_AGENT_ID.clone(),
            subagent_context: None,
            speed: None,
            thinking_effort: None,
            thinking_enabled: false,
            thread_only: false,
            profile_downgraded_for_restricted_workspace: false,
            draft_prompt: None,
            ui_scroll_position: None,
            sandboxed_terminal_temp_dir: None,
            sandbox_grants: DbSandboxGrants::default(),
            delegation_authority: self.delegation_authority,
            private_inference_marked: self.private_inference_marked,
            private_history_seen: self.private_history_seen,
            request_provenance: self.request_provenance,
        }
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        const COMPRESSION_LEVEL: i32 = 3;
        let json = serde_json::to_vec(self)?;
        let compressed = zstd::encode_all(json.as_slice(), COMPRESSION_LEVEL)?;
        Ok(compressed)
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        let decompressed = zstd::decode_all(data)?;
        Ok(serde_json::from_slice(&decompressed)?)
    }
}

impl DbThread {
    pub const VERSION: &'static str = "0.3.0";

    pub fn to_markdown(&self) -> String {
        crate::messages_to_markdown(&self.messages)
    }

    pub fn from_json(json: &[u8]) -> Result<Self> {
        let saved_thread_json = serde_json::from_slice::<serde_json::Value>(json)?;
        match saved_thread_json.get("version") {
            Some(serde_json::Value::String(version)) => match version.as_str() {
                Self::VERSION => Ok(serde_json::from_value(saved_thread_json)?),
                _ => Self::upgrade_from_agent_1(crate::legacy_thread::SerializedThread::from_json(
                    json,
                )?),
            },
            _ => {
                Self::upgrade_from_agent_1(crate::legacy_thread::SerializedThread::from_json(json)?)
            }
        }
    }

    fn upgrade_from_agent_1(thread: crate::legacy_thread::SerializedThread) -> Result<Self> {
        let mut messages = Vec::new();
        let mut request_token_usage = HashMap::default();

        let mut last_user_message_id = None;
        for (ix, msg) in thread.messages.into_iter().enumerate() {
            let message = match msg.role {
                language_model::Role::User => {
                    let mut content = Vec::new();

                    // Convert segments to content
                    for segment in msg.segments {
                        match segment {
                            crate::legacy_thread::SerializedMessageSegment::Text { text } => {
                                content.push(UserMessageContent::Text(text));
                            }
                            crate::legacy_thread::SerializedMessageSegment::Thinking {
                                text,
                                ..
                            } => {
                                // User messages don't have thinking segments, but handle gracefully
                                content.push(UserMessageContent::Text(text));
                            }
                            crate::legacy_thread::SerializedMessageSegment::RedactedThinking {
                                ..
                            } => {
                                // User messages don't have redacted thinking, skip.
                            }
                        }
                    }

                    // If no content was added, add context as text if available
                    if content.is_empty() && !msg.context.is_empty() {
                        content.push(UserMessageContent::Text(msg.context));
                    }

                    let id = ClientUserMessageId::new();
                    last_user_message_id = Some(id.clone());

                    crate::Message::User(UserMessage {
                        // MessageId from old format can't be meaningfully converted, so generate a new one
                        id,
                        content: Arc::from(content),
                    })
                }
                language_model::Role::Assistant => {
                    let mut content = Vec::new();

                    // Convert segments to content
                    for segment in msg.segments {
                        match segment {
                            crate::legacy_thread::SerializedMessageSegment::Text { text } => {
                                content.push(AgentMessageContent::Text(text));
                            }
                            crate::legacy_thread::SerializedMessageSegment::Thinking {
                                text,
                                signature,
                            } => {
                                content.push(AgentMessageContent::Thinking { text, signature });
                            }
                            crate::legacy_thread::SerializedMessageSegment::RedactedThinking {
                                data,
                            } => {
                                content.push(AgentMessageContent::RedactedThinking(data));
                            }
                        }
                    }

                    // Convert tool uses
                    let mut tool_names_by_id = HashMap::default();
                    for tool_use in msg.tool_uses {
                        tool_names_by_id.insert(tool_use.id.clone(), tool_use.name.clone());
                        content.push(AgentMessageContent::ToolUse(
                            language_model::LanguageModelToolUse {
                                id: tool_use.id,
                                name: tool_use.name.into(),
                                raw_input: serde_json::to_string(&tool_use.input)
                                    .unwrap_or_default(),
                                input: language_model::LanguageModelToolUseInput::Json(
                                    tool_use.input,
                                ),
                                is_input_complete: true,
                                thought_signature: None,
                            },
                        ));
                    }

                    // Convert tool results
                    let mut tool_results = IndexMap::default();
                    for tool_result in msg.tool_results {
                        let name = tool_names_by_id
                            .remove(&tool_result.tool_use_id)
                            .unwrap_or_else(|| SharedString::from("unknown"));
                        tool_results.insert(
                            tool_result.tool_use_id.clone(),
                            language_model::LanguageModelToolResult {
                                tool_use_id: tool_result.tool_use_id,
                                tool_name: name.into(),
                                is_error: tool_result.is_error,
                                content: vec![tool_result.content],
                                output: tool_result.output,
                            },
                        );
                    }

                    if let Some(last_user_message_id) = &last_user_message_id
                        && let Some(token_usage) = thread.request_token_usage.get(ix).copied()
                    {
                        request_token_usage.insert(last_user_message_id.clone(), token_usage);
                    }

                    crate::Message::Agent(AgentMessage {
                        content,
                        tool_results,
                        reasoning_details: None,
                    })
                }
                language_model::Role::System => {
                    // Skip system messages as they're not supported in the new format
                    continue;
                }
            };

            messages.push(Arc::new(message));
        }

        Ok(Self {
            title: thread.summary,
            messages,
            updated_at: thread.updated_at,
            detailed_summary: match thread.detailed_summary_state {
                crate::legacy_thread::DetailedSummaryState::NotGenerated
                | crate::legacy_thread::DetailedSummaryState::Generating => None,
                crate::legacy_thread::DetailedSummaryState::Generated { text, .. } => Some(text),
            },
            initial_project_snapshot: thread.initial_project_snapshot,
            cumulative_token_usage: thread.cumulative_token_usage,
            request_token_usage,
            model: thread.model,
            profile: thread.profile,
            agent_id: crate::ZED_AGENT_ID.clone(),
            subagent_context: None,
            speed: None,
            thinking_effort: None,
            thinking_enabled: false,
            thread_only: false,
            profile_downgraded_for_restricted_workspace: false,
            draft_prompt: None,
            ui_scroll_position: None,
            sandboxed_terminal_temp_dir: None,
            sandbox_grants: DbSandboxGrants::default(),
            delegation_authority: None,
            // zed-kask: D100 — the agent-1 legacy format predates the
            // privacy mark; an upgraded thread starts unmarked.
            private_inference_marked: false,
            private_history_seen: false,
            request_provenance: HashMap::default(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataType {
    #[serde(rename = "zstd")]
    Zstd,
}

impl Bind for DataType {
    fn bind(&self, statement: &Statement, start_index: i32) -> Result<i32> {
        let value = match self {
            DataType::Zstd => "zstd",
        };
        value.bind(statement, start_index)
    }
}

impl Column for DataType {
    fn column(statement: &mut Statement, start_index: i32) -> Result<(Self, i32)> {
        let (value, next_index) = String::column(statement, start_index)?;
        let data_type = match value.as_str() {
            "zstd" => DataType::Zstd,
            _ => anyhow::bail!("Unknown data type: {}", value),
        };
        Ok((data_type, next_index))
    }
}

pub(crate) struct ThreadsDatabase {
    executor: BackgroundExecutor,
    connection: Arc<Mutex<Connection>>,
    /// In production, saves take real time (serialization, zstd, disk I/O) while
    /// the user keeps typing, so new save requests routinely arrive mid-write.
    /// The test executor completes writes instantly, so tests use this gate to
    /// hold a write in flight and interleave more save requests with it.
    #[cfg(test)]
    write_gate: Mutex<Option<Shared<futures::channel::oneshot::Receiver<()>>>>,
    #[cfg(test)]
    save_count: std::sync::atomic::AtomicUsize,
}

const LIST_THREADS_QUERY: &str = "SELECT id, parent_id, folder_paths, folder_paths_order, summary, updated_at, created_at FROM threads WHERE id NOT IN (SELECT id FROM deleted_threads) ORDER BY updated_at DESC, created_at DESC";
const RECORD_DELETION_QUERY: &str =
    "INSERT INTO deleted_threads (id, deleted_at) VALUES (?1, ?2) ON CONFLICT(id) DO NOTHING";

struct GlobalThreadsDatabase(Shared<Task<Result<Arc<ThreadsDatabase>, Arc<anyhow::Error>>>>);

impl Global for GlobalThreadsDatabase {}

impl ThreadsDatabase {
    pub(crate) fn connection(&self) -> &Arc<Mutex<Connection>> {
        &self.connection
    }

    pub(crate) fn executor(&self) -> &BackgroundExecutor {
        &self.executor
    }

    pub fn connect(cx: &mut App) -> Shared<Task<Result<Arc<ThreadsDatabase>, Arc<anyhow::Error>>>> {
        if cx.has_global::<GlobalThreadsDatabase>() {
            return cx.global::<GlobalThreadsDatabase>().0.clone();
        }
        let executor = cx.background_executor().clone();
        let task = executor
            .spawn({
                let executor = executor.clone();
                async move {
                    match ThreadsDatabase::new(executor) {
                        Ok(db) => Ok(Arc::new(db)),
                        Err(err) => Err(Arc::new(err)),
                    }
                }
            })
            .shared();

        cx.set_global(GlobalThreadsDatabase(task.clone()));
        task
    }

    pub fn new(executor: BackgroundExecutor) -> Result<Self> {
        let mut file_backed = false;
        let connection = if *ZED_STATELESS {
            Connection::open_memory(Some("THREAD_FALLBACK_DB"))
        } else if cfg!(any(feature = "test-support", test)) {
            // rust stores the name of the test on the current thread.
            // We use this to automatically create a database that will
            // be shared within the test (for the test_retrieve_old_thread)
            // but not with concurrent tests.
            //
            // zed-kask: D28 — in test builds the override is NOT checked
            // here because the global `Mutex` would leak between concurrent
            // tests (one test setting the override would redirect other
            // tests' `ThreadsDatabase::new` to a file path they don't expect,
            // causing SQLite schema-migration races).
            let thread = std::thread::current();
            let test_name = thread.name();
            Connection::open_memory(Some(&format!(
                "THREAD_FALLBACK_{}",
                test_name.unwrap_or_default()
            )))
        } else {
            // zed-kask: D28 — Standardized Artifact Storage.
            // Archived chat threads live under the kask data root
            // (`{data_dir}/threads/threads.db`), resolved via the kask-side
            // `threads_db_path_override` hook (set by `kask_bridge` at
            // startup), NOT the upstream `paths::data_dir()` (which points at
            // the zed-kask app data root `~/.local/share/zed-kask/`). This
            // keeps all kask artifacts under one rooted tree per the
            // standardized storage layout
            // (kask/docs/architecture/standardized-artifact-storage.md).
            //
            // Pre-release: no back-compat. The override is always wired early
            // in `main.rs` (user-independent), so this branch is the
            // production path.
            file_backed = true;
            let kask_path = crate::threads_db_path_override().with_context(|| {
                "threads_db_path_override not wired — main.rs must call \
                 set_threads_db_path_override before constructing ThreadsDatabase"
            })?;
            if let Some(parent) = kask_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            Self::open_threads_file_connection(&kask_path)?
        };

        connection.exec(indoc! {"
            CREATE TABLE IF NOT EXISTS threads (
                id TEXT PRIMARY KEY,
                parent_id TEXT,
                folder_paths TEXT,
                folder_paths_order TEXT,
                summary TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                data_type TEXT NOT NULL,
                data BLOB NOT NULL,
                created_at TEXT,
                format INTEGER NOT NULL DEFAULT 0
            )
        "})?()
        .map_err(|e| e.context("Failed to create threads table"))?;

        // zed-kask: D28 — per-message thread storage. Messages live one row
        // each in `thread_messages`; the `threads.data` blob carries only
        // the thread metadata (a DbThread serialized with an empty
        // messages list) for new-format threads. `threads.format` is the
        // format marker: 0 = legacy whole-thread blob, 1 = plain
        // per-message rows, 2 = zstd-compressed per-message rows. Legacy
        // blobs are converged by the startup backfill
        // (`backfill_legacy_threads`); loads accept formats 1 and 2 and
        // fail loudly on any other marker.
        connection.exec(indoc! {"
            CREATE TABLE IF NOT EXISTS thread_messages (
                thread_id TEXT NOT NULL,
                ix INTEGER NOT NULL,
                data TEXT NOT NULL,
                PRIMARY KEY (thread_id, ix)
            )
        "})?()
        .map_err(|e| e.context("Failed to create thread_messages table"))?;

        // zed-kask: C4 — durable parent->child subagent spawn-graph edges
        // persisted alongside `DelegationAuthority` (`omc:Provenance`).
        connection.exec(indoc! {"
            CREATE TABLE IF NOT EXISTS thread_spawn_edges (
                parent_thread_id TEXT NOT NULL,
                child_thread_id TEXT NOT NULL,
                status TEXT NOT NULL,
                depth INTEGER NOT NULL DEFAULT 1,
                delegation_digest TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (parent_thread_id, child_thread_id)
            )
        "})?()
        .map_err(|e| e.context("Failed to create thread_spawn_edges table"))?;
        Self::ensure_deleted_threads_table(&connection)?;

        // zed-kask: D135 Phase 2B — durable delegation executions, a
        // sequence-chained approval/lifecycle ledger, and per-action
        // idempotency records. Additive CREATE TABLE IF NOT EXISTS: Phase 2A
        // databases gain the tables on open with no data migration.
        connection.exec(indoc! {"
            CREATE TABLE IF NOT EXISTS delegation_executions (
                execution_key TEXT PRIMARY KEY,
                contract_id TEXT NOT NULL,
                contract_digest TEXT NOT NULL,
                parent_thread_id TEXT NOT NULL,
                child_thread_id TEXT,
                task_id TEXT NOT NULL,
                state TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                data_json TEXT NOT NULL
            )
        "})?()
        .map_err(|e| e.context("Failed to create delegation_executions table"))?;
        connection
            .exec(indoc! {"
                CREATE INDEX IF NOT EXISTS delegation_executions_child
                ON delegation_executions (child_thread_id)
            "})
            .and_then(|mut statement| statement())
            .map_err(|e| e.context("Failed to create delegation_executions child index"))?;
        connection
            .exec(indoc! {"
                CREATE INDEX IF NOT EXISTS delegation_executions_contract
                ON delegation_executions (contract_digest)
            "})
            .and_then(|mut statement| statement())
            .map_err(|e| e.context("Failed to create delegation_executions contract index"))?;
        connection.exec(indoc! {"
                CREATE TABLE IF NOT EXISTS delegation_ledger (
                    ledger_key TEXT NOT NULL,
                    contract_digest TEXT NOT NULL,
                    sequence INTEGER NOT NULL,
                    event_id TEXT NOT NULL UNIQUE,
                    kind TEXT NOT NULL,
                    recorded_at TEXT NOT NULL,
                    actor_json TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    approval_id TEXT,
                    prev_event_digest TEXT,
                    event_digest TEXT NOT NULL,
                    PRIMARY KEY (ledger_key, sequence)
                )
            "})?()
        .map_err(|e| e.context("Failed to create delegation_ledger table"))?;
        connection
            .exec(indoc! {"
                CREATE INDEX IF NOT EXISTS delegation_ledger_contract
                ON delegation_ledger (contract_digest)
            "})
            .and_then(|mut statement| statement())
            .map_err(|e| e.context("Failed to create delegation_ledger contract index"))?;
        connection
            .exec(indoc! {"
                CREATE INDEX IF NOT EXISTS delegation_ledger_approval
                ON delegation_ledger (approval_id)
            "})
            .and_then(|mut statement| statement())
            .map_err(|e| e.context("Failed to create delegation_ledger approval index"))?;
        connection
            .exec(indoc! {"
                CREATE INDEX IF NOT EXISTS delegation_ledger_kind
                ON delegation_ledger (kind)
            "})
            .and_then(|mut statement| statement())
            .map_err(|e| e.context("Failed to create delegation_ledger kind index"))?;
        connection.exec(indoc! {"
            CREATE TABLE IF NOT EXISTS delegation_actions (
                execution_key TEXT NOT NULL,
                action_id TEXT NOT NULL,
                run_index INTEGER NOT NULL,
                tool_name TEXT NOT NULL,
                tool_use_id TEXT NOT NULL,
                state TEXT NOT NULL,
                result_json TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (execution_key, action_id)
            )
        "})?()
        .map_err(|e| e.context("Failed to create delegation_actions table"))?;

        // Additive column migration for databases created before
        // per-message storage (PRAGMA-checked, the D87 pattern). Scoped so
        // the check statement drops before the connection moves into the
        // database handle.
        let has_format_column = {
            let mut format_check = connection.select_bound::<(), i64>(indoc! {"
                SELECT COUNT(*) FROM pragma_table_info('threads')
                WHERE name = 'format'
            "})?;
            format_check(())?.first().copied().unwrap_or(0) > 0
        };
        if !has_format_column {
            connection.exec("ALTER TABLE threads ADD COLUMN format INTEGER NOT NULL DEFAULT 0")?()
                .map_err(|e| e.context("Failed to add format column"))?;
        }

        Self::ensure_message_compression_column(&connection)?;

        // The columns added above are stored after the `data` blob, so reading
        // them from the table walks every thread's overflow pages. This index
        // covers `LIST_THREADS_QUERY`, so listing threads never touches the blobs.
        connection
            .exec(indoc! {"
                CREATE INDEX IF NOT EXISTS threads_list_metadata ON threads (
                    updated_at, created_at, id, parent_id, folder_paths, folder_paths_order, summary
                )
            "})
            .and_then(|mut create_index| create_index())
            .map_err(|e| e.context("Failed to create threads list index"))
            .log_err();

        let db = Self {
            executor,
            connection: Arc::new(Mutex::new(connection)),
            #[cfg(test)]
            write_gate: Mutex::new(None),
            #[cfg(test)]
            save_count: Default::default(),
        };

        // zed-kask: D28 — converge legacy whole-thread blobs at startup on
        // the real database: the lazy first-open migration only reaches
        // threads someone opens, so the archived rest is walked here once
        // (a no-op SELECT once the database is converged).
        if file_backed {
            db.backfill_legacy_threads().detach();
        }

        Ok(db)
    }

    /// zed-kask: D28 — serialize the metadata blob shared by the save
    /// path and the legacy backfill: the thread with an EMPTY messages
    /// list (every field except the messages), version-wrapped and
    /// zstd-compressed. Returns the taken messages alongside the blob so
    /// the caller writes them as rows.
    fn serialize_metadata(thread: DbThread) -> Result<(Vec<Arc<DbMessage>>, DataType, Vec<u8>)> {
        const COMPRESSION_LEVEL: i32 = 3;

        #[derive(Serialize)]
        struct SerializedThread {
            #[serde(flatten)]
            thread: DbThread,
            version: &'static str,
        }

        let mut thread = thread;
        let messages = std::mem::take(&mut thread.messages);
        let json_data = serde_json::to_string(&SerializedThread {
            thread,
            version: DbThread::VERSION,
        })?;
        let data = zstd::encode_all(json_data.as_bytes(), COMPRESSION_LEVEL)?;
        Ok((messages, DataType::Zstd, data))
    }

    /// Additive column for zstd-compressed message rows. `data` remains the
    /// format-1 payload; format-2 rows store their payload in `data_zstd`.
    fn ensure_message_compression_column(connection: &Connection) -> Result<()> {
        let has_column = {
            let mut check = connection.select_bound::<(), i64>(indoc! {"
                SELECT COUNT(*) FROM pragma_table_info('thread_messages')
                WHERE name = 'data_zstd'
            "})?;
            check(())?.first().copied().unwrap_or(0) > 0
        };
        if !has_column {
            connection.exec("ALTER TABLE thread_messages ADD COLUMN data_zstd BLOB")?()
                .map_err(|e| e.context("Failed to add data_zstd column"))?;
        }
        Ok(())
    }

    /// Durable deletion identities are never cleared: session ids are UUIDs and
    /// are not reused, so retaining the fence is what prevents late resurrection.
    fn ensure_deleted_threads_table(connection: &Connection) -> Result<()> {
        connection.exec(indoc! {"
            CREATE TABLE IF NOT EXISTS deleted_threads (
                id TEXT PRIMARY KEY,
                deleted_at TEXT NOT NULL
            )
        "})?()
        .map_err(|e| e.context("Failed to create deleted_threads table"))?;
        Ok(())
    }

    fn thread_is_deleted(connection: &Connection, id: &acp_v2::SessionId) -> Result<bool> {
        let mut select = connection
            .select_bound::<Arc<str>, i64>("SELECT 1 FROM deleted_threads WHERE id = ?")?;
        Ok(select(id.0.clone())?.into_iter().next().is_some())
    }

    fn ensure_thread_not_deleted(connection: &Connection, id: &acp_v2::SessionId) -> Result<()> {
        if Self::thread_is_deleted(connection, id)? {
            anyhow::bail!("thread {id:?} is deleted");
        }
        Ok(())
    }

    /// zed-kask: D28 — open the file-backed threads database connection
    /// with WAL journal mode. In legacy rollback-journal mode, COMMIT must
    /// upgrade to an EXCLUSIVE file lock; when another process holds a
    /// read, SQLite returns SQLITE_BUSY immediately WITHOUT invoking the
    /// busy handler, so busy_timeout cannot retry it (the same
    /// SQLITE_BUSY-immediacy class documented at
    /// hkask-storage/src/database/sqlite.rs). That was the COMMIT failure
    /// that wedged the shared connection (2026-10-19). WAL commits write to
    /// the WAL file instead — readers never block a writer. The pragma
    /// persists in the database header, so this is a one-time conversion
    /// for pre-existing databases and a no-op afterwards.
    ///
    /// A separate helper (not inline in `new`) so tests exercise the real
    /// production open path over a temp file without the process-global
    /// override (which the test-build branch of `new` bypasses).
    fn open_threads_file_connection(path: &std::path::Path) -> Result<Connection> {
        let connection = Connection::open_file(&path.to_string_lossy());
        connection.exec("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?()
            .with_context(|| format!("Failed to set WAL journal mode on {}", path.display()))?;
        // Fail-visible read-back: upstream `Connection::open_file` silently
        // falls back to an in-memory database when the file cannot be opened,
        // and the WAL pragma is a no-op there (journal_mode stays `memory`).
        // Surface that degradation instead of silently running a
        // non-persistent database under a file path.
        let mode = {
            let mut select = connection.select_bound::<(), String>("PRAGMA journal_mode;")?;
            select(())?.into_iter().next().unwrap_or_default()
        };
        if !mode.eq_ignore_ascii_case("wal") {
            log::warn!(
                "threads database at {} is not in WAL journal mode (read back \"{mode}\") \
                 — the file-backed open may have fallen back to an in-memory database",
                path.display()
            );
        }
        Ok(connection)
    }

    fn save_thread_sync(
        connection: &Arc<Mutex<Connection>>,
        id: acp_v2::SessionId,
        thread: DbThread,
        folder_paths: &PathList,
    ) -> Result<()> {
        let title = thread.title.to_string();
        let updated_at = thread.updated_at.to_rfc3339();
        let parent_id = thread
            .subagent_context
            .as_ref()
            .map(|ctx| ctx.parent_thread_id.0.clone());
        let serialized_folder_paths = folder_paths.serialize();
        let (folder_paths_str, folder_paths_order_str): (Option<String>, Option<String>) =
            if folder_paths.is_empty() {
                (None, None)
            } else {
                (
                    Some(serialized_folder_paths.paths),
                    Some(serialized_folder_paths.order),
                )
            };
        // zed-kask: D28 — per-message storage: the metadata blob plus one
        // row per message. Format-2 saves compare existing JSON before writing
        // so identical rows are not recompressed or rewritten; format-0/1 saves
        // always rewrite to preserve representation migration. In-place edits
        // still upsert and shrinking saves still trim.
        let subagent_edge_meta = thread.subagent_context.as_ref().map(|ctx| {
            (
                ctx.parent_thread_id.0.clone(),
                ctx.depth as i64,
                thread
                    .delegation_authority
                    .as_ref()
                    .map(|auth| format!("{auth:?}")),
            )
        });
        let (messages, data_type, data) = Self::serialize_metadata(thread)?;

        // Use the thread's updated_at as created_at for new threads.
        // This ensures that the creation time reflects when the thread was conceptually
        // created, not when it was saved to the database.
        let created_at = updated_at.clone();

        let connection = connection.lock();
        Self::in_transaction(&connection, "thread save", || {
            Self::ensure_thread_not_deleted(&connection, &id)?;
            let skip_unchanged = {
                let mut select = connection
                    .select_bound::<Arc<str>, i64>("SELECT format FROM threads WHERE id = ?")?;
                select(id.0.clone())?.first().copied().unwrap_or(2) == 2
            };
            Self::save_thread_in_transaction(
                &connection,
                &id,
                &title,
                &updated_at,
                parent_id,
                folder_paths_str,
                folder_paths_order_str,
                data_type,
                data,
                &created_at,
                &messages,
                skip_unchanged,
            )?;
            if let Some((parent_thread_id, depth, delegation_digest)) = subagent_edge_meta {
                Self::upsert_spawn_edge_on_connection(
                    &connection,
                    &parent_thread_id,
                    &id.0,
                    ThreadSpawnEdgeStatus::Active,
                    depth,
                    delegation_digest,
                    &created_at,
                    &updated_at,
                )?;
            }
            Ok(())
        })
    }

    /// Best-effort rollback on an already-failing path: the original error
    /// is the one the caller sees; a rollback failure is logged, never
    /// silently discarded (.rules).
    fn rollback(connection: &Connection, operation: &str) {
        match connection.exec("ROLLBACK") {
            Ok(mut rollback) => {
                if let Err(error) = rollback() {
                    log::warn!("failed to roll back {operation} transaction: {error:?}");
                }
            }
            Err(error) => {
                log::warn!("failed to prepare {operation} rollback: {error:?}");
            }
        }
    }

    /// zed-kask: D28 — run one unit of thread-storage work in a single
    /// transaction: BEGIN IMMEDIATE, the unit, then COMMIT — or ROLLBACK
    /// with the original error propagated. ROLLBACK runs on BOTH failure
    /// arms: a unit failure, and a failed COMMIT (a failed COMMIT leaves
    /// the transaction OPEN on the connection, so skipping the rollback
    /// wedges it — every later BEGIN fails with "cannot start a transaction
    /// within a transaction"; observed live 2026-10-19: one COMMIT
    /// SQLITE_BUSY, then 370+ consecutive save failures). A rollback
    /// failure is logged, never silently discarded. Shared by saves, the
    /// legacy first-open migration, and the legacy backfill so a crash can
    /// never leave a format marker pointing at partially-written rows.
    pub(crate) fn in_transaction(
        connection: &Connection,
        operation: &str,
        unit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        connection.exec("BEGIN IMMEDIATE")?()
            .map_err(|e| e.context(format!("Failed to begin {operation} transaction")))?;
        match unit() {
            Ok(()) => match connection.exec("COMMIT")?() {
                Ok(()) => Ok(()),
                Err(error) => {
                    let error = error.context(format!("Failed to commit {operation} transaction"));
                    Self::rollback(connection, operation);
                    Err(error)
                }
            },
            Err(error) => {
                Self::rollback(connection, operation);
                Err(error)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn save_thread_in_transaction(
        connection: &Connection,
        id: &acp_v2::SessionId,
        title: &str,
        updated_at: &str,
        parent_id: Option<Arc<str>>,
        folder_paths: Option<String>,
        folder_paths_order: Option<String>,
        data_type: DataType,
        data: Vec<u8>,
        created_at: &str,
        messages: &[Arc<DbMessage>],
        skip_unchanged: bool,
    ) -> Result<()> {
        let mut insert = connection.exec_bound::<(Arc<str>, Option<Arc<str>>, Option<String>, Option<String>, String, String, DataType, Vec<u8>, String, i64)>(indoc! {"
            INSERT INTO threads (id, parent_id, folder_paths, folder_paths_order, summary, updated_at, data_type, data, created_at, format)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(id) DO UPDATE SET
                parent_id = excluded.parent_id,
                folder_paths = excluded.folder_paths,
                folder_paths_order = excluded.folder_paths_order,
                summary = excluded.summary,
                updated_at = excluded.updated_at,
                data_type = excluded.data_type,
                data = excluded.data,
                created_at = excluded.created_at,
                format = excluded.format
        "})?;
        insert((
            id.0.clone(),
            parent_id,
            folder_paths,
            folder_paths_order,
            title.to_string(),
            updated_at.to_string(),
            data_type,
            data,
            created_at.to_string(),
            2,
        ))?;

        Self::write_message_rows(connection, id, messages, skip_unchanged)
    }

    /// zed-kask: D28 — write changed message rows and trim rows at or beyond
    /// the new length. When `skip_unchanged` is true, existing JSON is compared
    /// before compression so an identical format-2 save leaves plain and
    /// compressed rows untouched. Format-0/1 migration passes false and always
    /// rewrites. In-place edits still upsert; new and changed payloads are
    /// zstd-compressed when smaller than the JSON, and format 2 permits mixes.
    fn write_message_rows(
        connection: &Connection,
        id: &acp_v2::SessionId,
        messages: &[Arc<DbMessage>],
        skip_unchanged: bool,
    ) -> Result<()> {
        let mut trim = connection.exec_bound::<(Arc<str>, i64)>(indoc! {"
            DELETE FROM thread_messages WHERE thread_id = ? AND ix >= ?
        "})?;
        trim((id.0.clone(), messages.len() as i64))?;

        let mut select_existing = connection
            .select_bound::<(Arc<str>, i64), (String, Option<Vec<u8>>)>(indoc! {"
                SELECT data, data_zstd FROM thread_messages
                WHERE thread_id = ?1 AND ix = ?2
            "})?;
        let mut upsert_message = connection
            .exec_bound::<(Arc<str>, i64, String, Option<Vec<u8>>)>(indoc! {"
                INSERT INTO thread_messages (thread_id, ix, data, data_zstd)
                VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT(thread_id, ix) DO UPDATE SET
                    data = excluded.data,
                    data_zstd = excluded.data_zstd
            "})?;
        for (ix, message) in messages.iter().enumerate() {
            let json = serde_json::to_vec(message)
                .with_context(|| format!("failed to serialize message {ix} of thread {id:?}"))?;
            if skip_unchanged {
                if let Some((data, compressed)) = select_existing((id.0.clone(), ix as i64))?
                    .into_iter()
                    .next()
                {
                    let unchanged = match compressed {
                        Some(bytes) => {
                            const CHUNK_SIZE: usize = 16 * 1024;
                            let mut decoder = zstd::stream::read::Decoder::with_buffer(
                                bytes.as_slice(),
                            )
                            .with_context(|| {
                                format!(
                                    "failed to decompress existing message {ix} of thread {id:?}"
                                )
                            })?;
                            // Bound frame window allocation by configuration (21 = 2 MiB),
                            // preserving the pinned encoder's ordinary log-21 frames. Exact
                            // total auxiliary bytes remain library-dependent; this is not a
                            // hard total-memory proof.
                            decoder.window_log_max(21).with_context(|| {
                                format!("failed to bound zstd window for existing message {ix} of thread {id:?}")
                            })?;
                            let mut chunk = [0u8; CHUNK_SIZE];
                            let cap = json.len().saturating_add(CHUNK_SIZE);
                            let mut offset = 0usize;
                            let mut equal = true;
                            while offset < cap {
                                let read_len = (cap - offset).min(CHUNK_SIZE);
                                let read = decoder
                                    .read(&mut chunk[..read_len])
                                    .with_context(|| {
                                        format!("failed to decompress existing message {ix} of thread {id:?}")
                                    })?;
                                if read == 0 {
                                    break;
                                }
                                if equal && offset < json.len() {
                                    let comparable = read.min(json.len() - offset);
                                    equal =
                                        chunk[..comparable] == json[offset..offset + comparable];
                                }
                                offset += read;
                            }
                            // Valid rows beyond this bound intentionally error instead of
                            // taking the changed-row upsert path; EOF compares normally.
                            let mut probe = [0u8; 1];
                            let probe_read = decoder.read(&mut probe).with_context(|| {
                                format!(
                                    "failed to decompress existing message {ix} of thread {id:?}"
                                )
                            })?;
                            if probe_read != 0 {
                                anyhow::bail!(
                                    "existing message exceeds the bounded comparison (message {ix} of thread {id:?})"
                                );
                            }
                            equal && offset == json.len()
                        }
                        None => data.into_bytes() == json,
                    };
                    if unchanged {
                        continue;
                    }
                }
            }
            let compressed = zstd::encode_all(json.as_slice(), 3)
                .with_context(|| format!("failed to compress message {ix} of thread {id:?}"))?;
            if compressed.len() < json.len() {
                upsert_message((id.0.clone(), ix as i64, String::new(), Some(compressed)))?;
            } else {
                upsert_message((id.0.clone(), ix as i64, String::from_utf8(json)?, None))?;
            }
        }
        Ok(())
    }

    pub fn deleted_thread_ids(&self) -> Task<Result<HashSet<acp_v2::SessionId>>> {
        let connection = self.connection.clone();
        self.executor.spawn(async move {
            let connection = connection.lock();
            let mut select =
                connection.select_bound::<(), Arc<str>>("SELECT id FROM deleted_threads")?;
            Ok(select(())?
                .into_iter()
                .map(acp_v2::SessionId::new)
                .collect())
        })
    }

    pub fn list_threads(&self) -> Task<Result<Vec<DbThreadMetadata>>> {
        let connection = self.connection.clone();

        self.executor.spawn(async move {
            let connection = connection.lock();

            let mut select = connection.select_bound::<(), (
                Arc<str>,
                Option<Arc<str>>,
                Option<String>,
                Option<String>,
                String,
                String,
                Option<String>,
            )>(LIST_THREADS_QUERY)?;

            let rows = select(())?;
            let mut threads = Vec::new();

            for (
                id,
                parent_id,
                folder_paths,
                folder_paths_order,
                summary,
                updated_at,
                created_at,
            ) in rows
            {
                let folder_paths = folder_paths
                    .map(|paths| {
                        PathList::deserialize(&util::path_list::SerializedPathList {
                            paths,
                            order: folder_paths_order.unwrap_or_default(),
                        })
                    })
                    .unwrap_or_default();
                let created_at = created_at
                    .as_deref()
                    .map(DateTime::parse_from_rfc3339)
                    .transpose()?
                    .map(|dt| dt.with_timezone(&Utc));

                threads.push(DbThreadMetadata {
                    id: acp_v2::SessionId::new(id),
                    parent_session_id: parent_id.map(acp_v2::SessionId::new),
                    title: summary.into(),
                    updated_at: DateTime::parse_from_rfc3339(&updated_at)?.with_timezone(&Utc),
                    created_at,
                    folder_paths,
                });
            }

            Ok(threads)
        })
    }

    pub fn load_thread(&self, id: acp_v2::SessionId) -> Task<Result<Option<DbThread>>> {
        let connection = self.connection.clone();

        self.executor.spawn(async move {
            let connection = connection.lock();
            let mut select =
                connection.select_bound::<Arc<str>, (DataType, Vec<u8>, i64)>(indoc! {"
                SELECT data_type, data, format FROM threads
                WHERE id = ? AND id NOT IN (SELECT id FROM deleted_threads) LIMIT 1
            "})?;

            let rows = select(id.0.clone())?;
            if let Some((data_type, data, format)) = rows.into_iter().next() {
                if format == 1 || format == 2 {
                    // zed-kask: D28 — per-message format: the blob is the
                    // metadata (DbThread with an empty messages list) and
                    // the messages are read row by row. Format 1 rows are
                    // plain JSON; format 2 rows may be zstd BLOBs.
                    Ok(Some(Self::load_thread_messages(
                        &connection,
                        &id,
                        data_type,
                        data,
                        format,
                    )?))
                } else {
                    // zed-kask: D28 — no legacy read path remains: the
                    // startup backfill converges format-0 blobs, so any
                    // other marker here is a blob the backfill skipped
                    // (unparseable) or a database the backfill has not
                    // reached. Fail loudly rather than misassemble the
                    // thread as an empty metadata shell.
                    anyhow::bail!(
                        "thread {id:?} has format marker {format}, expected \
                         per-message format 1 or 2 (legacy whole-thread blobs are \
                         converted by the startup backfill)"
                    );
                }
            } else {
                Ok(None)
            }
        })
    }

    /// zed-kask: D28 — read a per-message-format thread: the metadata blob
    /// plus one row per message, in index order. A gap in the row indexes
    /// cannot be produced by a save (saves are transactional), so it is
    /// corruption and fails loudly instead of silently misassembling the
    /// thread.
    fn load_thread_messages(
        connection: &Connection,
        id: &acp_v2::SessionId,
        data_type: DataType,
        data: Vec<u8>,
        format: i64,
    ) -> Result<DbThread> {
        let mut thread = Self::deserialize_thread(data_type, data)?;
        let mut select =
            connection.select_bound::<Arc<str>, (i64, String, Option<Vec<u8>>)>(indoc! {"
                SELECT ix, data, data_zstd FROM thread_messages
                WHERE thread_id = ? ORDER BY ix
            "})?;
        let rows = select(id.0.clone())?;
        let mut messages = Vec::with_capacity(rows.len());
        for (ix, json, compressed) in rows {
            if ix != messages.len() as i64 {
                anyhow::bail!(
                    "message row gap at index {ix} for thread {id:?} (expected {})",
                    messages.len()
                );
            }
            let message: Arc<DbMessage> = if format == 2 {
                match compressed {
                    Some(bytes) => {
                        let json = zstd::decode_all(bytes.as_slice()).with_context(|| {
                            format!("failed to decompress message {ix} of thread {id:?}")
                        })?;
                        serde_json::from_slice(&json).with_context(|| {
                            format!("failed to parse message {ix} of thread {id:?}")
                        })?
                    }
                    None => serde_json::from_str(&json).with_context(|| {
                        format!("failed to parse message {ix} of thread {id:?}")
                    })?,
                }
            } else {
                serde_json::from_str(&json)
                    .with_context(|| format!("failed to parse message {ix} of thread {id:?}"))?
            };
            messages.push(message);
        }
        thread.messages = messages;
        Ok(thread)
    }

    /// zed-kask: D28 — convert one legacy whole-thread blob to per-message
    /// storage through the production parse path, in one transaction: the
    /// message rows via the production row writer, and a metadata-only
    /// blob replacing the fat one (once the rows and the format marker
    /// commit together, the blob's crash-recovery role is done). Only
    /// `data_type`, `data` and `format` are written — the row's own
    /// summary, timestamps and folder paths stay untouched. A thread
    /// deleted between the walk and its unit is already converged.
    fn backfill_legacy_thread(connection: &Connection, id: &acp_v2::SessionId) -> Result<()> {
        let (data_type, data) = {
            let mut select = connection.select_bound::<Arc<str>, (DataType, Vec<u8>)>(indoc! {"
                    SELECT data_type, data FROM threads WHERE id = ? LIMIT 1
                "})?;
            match select(id.0.clone())?.into_iter().next() {
                Some((data_type, data)) => (data_type, data),
                None => return Ok(()),
            }
        };
        let thread = Self::deserialize_thread(data_type, data)?;
        let (messages, data_type, data) = Self::serialize_metadata(thread)?;

        Self::in_transaction(connection, "thread backfill", || {
            if Self::thread_is_deleted(connection, id)? {
                return Ok(());
            }
            Self::write_message_rows(connection, id, &messages, false)?;
            let mut update = connection.exec_bound::<(DataType, Vec<u8>, Arc<str>)>(indoc! {"
                    UPDATE threads SET data_type = ?1, data = ?2, format = 2 WHERE id = ?3
                "})?;
            update((data_type, data, id.0.clone()))?;
            Ok(())
        })
    }

    /// zed-kask: D28 — backfill: convert every remaining legacy
    /// whole-thread blob to per-message rows. The lazy first-open
    /// migration only reaches threads someone opens; archived threads
    /// nothing will ever open stay format 0 forever, so this walk runs at
    /// startup on the file-backed database and converges them. Each unit
    /// is one idempotent transaction; an interrupted backfill resumes on
    /// the next start (the walk selects only format-0 rows). A thread
    /// whose blob fails to parse is logged and skipped — it stays format
    /// 0 and fails loudly on open at the format guard, never blocking the
    /// rest of the walk. Returns `(converted, failed)`.
    pub fn backfill_legacy_threads(&self) -> Task<Result<(usize, usize)>> {
        let connection = self.connection.clone();
        let timer = self.executor.clone();
        self.executor.spawn(async move {
            let ids = {
                let connection = connection.lock();
                let mut select = connection.select_bound::<(), Arc<str>>(indoc! {"
                        SELECT id FROM threads
                        WHERE format = 0 AND id NOT IN (SELECT id FROM deleted_threads)
                    "})?;
                select(())?
            };
            let mut converted = 0usize;
            let mut failed = 0usize;
            for id in ids {
                let result = {
                    let connection = connection.lock();
                    Self::backfill_legacy_thread(&connection, &acp_v2::SessionId::new(id))
                };
                match result {
                    Ok(()) => converted += 1,
                    Err(error) => {
                        log::warn!("legacy thread backfill skipped a thread: {error:#}");
                        failed += 1;
                    }
                }
                // Throttle: hand the connection back to thread opens
                // between units.
                timer.timer(std::time::Duration::from_millis(1)).await;
            }
            if converted > 0 || failed > 0 {
                log::info!(
                    "legacy thread backfill: {converted} converted, {failed} skipped \
                     (unparseable blobs stay format 0 and fail on open, as before)"
                );
            }
            Ok((converted, failed))
        })
    }

    /// Compress one thread's format-1 message rows in place and mark the
    /// thread format 2 in the same transaction. Rows whose compressed form
    /// is not smaller stay plain JSON, which format 2 permits.
    fn compress_thread_message_rows(
        connection: &Connection,
        id: &acp_v2::SessionId,
    ) -> Result<(usize, usize, u64, u64)> {
        let rows = {
            let mut select = connection.select_bound::<Arc<str>, (i64, String)>(indoc! {"
                SELECT ix, data FROM thread_messages WHERE thread_id = ? ORDER BY ix
            "})?;
            select(id.0.clone())?
        };
        let mut messages = 0usize;
        let mut compressed_messages = 0usize;
        let mut bytes_before = 0u64;
        let mut bytes_after = 0u64;
        Self::in_transaction(connection, "thread message compression", || {
            let mut update =
                connection.exec_bound::<(String, Option<Vec<u8>>, Arc<str>, i64)>(indoc! {"
                    UPDATE thread_messages
                    SET data = ?1, data_zstd = ?2
                    WHERE thread_id = ?3 AND ix = ?4
                "})?;
            for (ix, json) in &rows {
                messages += 1;
                bytes_before += json.len() as u64;
                let compressed = zstd::encode_all(json.as_bytes(), 3)?;
                if compressed.len() < json.len() {
                    compressed_messages += 1;
                    bytes_after += compressed.len() as u64;
                    update((String::new(), Some(compressed), id.0.clone(), *ix))?;
                } else {
                    bytes_after += json.len() as u64;
                    update((json.clone(), None, id.0.clone(), *ix))?;
                }
            }
            let mut mark =
                connection.exec_bound::<Arc<str>>("UPDATE threads SET format = 2 WHERE id = ?")?;
            mark(id.0.clone())?;
            Ok(())
        })?;
        Ok((messages, compressed_messages, bytes_before, bytes_after))
    }

    fn compact_message_storage_sync(
        connection: &Connection,
        exclusions: &CompactionExclusions,
    ) -> Result<MessageCompactionStats> {
        let mut stats = MessageCompactionStats::default();

        // Convert any legacy whole-thread blobs first; the backfill writes
        // format-2 rows through the production row writer.
        let legacy_ids = {
            let mut select = connection.select_bound::<(), (Arc<str>, String)>(
                "SELECT id, updated_at FROM threads
                 WHERE format = 0 AND id NOT IN (SELECT id FROM deleted_threads)",
            )?;
            select(())?
        };
        for (id, updated_at) in legacy_ids {
            // Exclusions protect an active thread from the compression
            // rewrite, but a legacy format-0 blob must still be backfilled:
            // verification and the normal read path have no legacy decoder.
            // Backfill writes the per-message format; the format-1 pass below
            // is what performs the expensive compression.
            if exclusions.excludes(&id, &updated_at) {
                stats.excluded_threads += 1;
            }
            let id = acp_v2::SessionId::new(id);
            match Self::backfill_legacy_thread(connection, &id) {
                Ok(()) => stats.threads += 1,
                Err(error) => log::warn!("thread compaction skipped legacy thread: {error:#}"),
            }
        }

        let ids = {
            let mut select = connection.select_bound::<(), (Arc<str>, String)>(
                "SELECT id, updated_at FROM threads
                 WHERE format = 1 AND id NOT IN (SELECT id FROM deleted_threads)",
            )?;
            select(())?
        };
        for (id, updated_at) in ids {
            if exclusions.excludes(&id, &updated_at) {
                stats.excluded_threads += 1;
                continue;
            }
            let id = acp_v2::SessionId::new(id);
            match Self::compress_thread_message_rows(connection, &id) {
                Ok((messages, compressed, before, after)) => {
                    stats.threads += 1;
                    stats.messages += messages;
                    stats.compressed_messages += compressed;
                    stats.bytes_before += before;
                    stats.bytes_after += after;
                }
                Err(error) => {
                    log::warn!("thread message compression failed for {id:?}: {error:#}")
                }
            }
        }
        Ok(stats)
    }

    /// Compress existing message rows and optionally reclaim the freed pages.
    /// Intended for offline maintenance: `VACUUM` requires an exclusive lock
    /// and can copy the whole database, so it must not run on a live editor DB.
    pub(crate) fn compact_path(
        path: &std::path::Path,
        vacuum: bool,
        exclusions: &CompactionExclusions,
    ) -> Result<MessageCompactionStats> {
        let connection = Connection::open_file(&path.to_string_lossy());
        Self::ensure_message_compression_column(&connection)?;
        Self::ensure_deleted_threads_table(&connection)?;
        let stats = Self::compact_message_storage_sync(&connection, exclusions)?;
        if vacuum {
            connection.exec("VACUUM")?()?;
        }
        Ok(stats)
    }

    /// Read every thread and message back after maintenance. Used by the
    /// offline compactor so a successful run proves the new representation is
    /// loadable, not merely smaller.
    pub(crate) fn verify_path(path: &std::path::Path) -> Result<usize> {
        let connection = Connection::open_file(&path.to_string_lossy());
        Self::ensure_message_compression_column(&connection)?;
        Self::ensure_deleted_threads_table(&connection)?;
        let mut coexisting = connection.select_bound::<(), Arc<str>>(
            "SELECT id FROM deleted_threads WHERE id IN (SELECT id FROM threads)",
        )?;
        let coexisting = coexisting(())?;
        if !coexisting.is_empty() {
            anyhow::bail!("deleted threads still have native rows: {coexisting:?}");
        }
        let mut select = connection.select_bound::<(), (Arc<str>, DataType, Vec<u8>, i64)>(
            "SELECT id, data_type, data, format FROM threads",
        )?;
        let rows = select(())?;
        let mut verified = 0usize;
        for (id, data_type, data, format) in rows {
            let id = acp_v2::SessionId::new(id);
            if format != 1 && format != 2 {
                anyhow::bail!("thread {id:?} has format marker {format}, expected 1 or 2");
            }
            Self::load_thread_messages(&connection, &id, data_type, data, format)?;
            verified += 1;
        }
        Ok(verified)
    }

    pub fn save_thread(
        &self,
        id: acp_v2::SessionId,
        thread: DbThread,
        folder_paths: PathList,
    ) -> Task<Result<()>> {
        let connection = self.connection.clone();
        #[cfg(test)]
        let write_gate = self.write_gate.lock().clone();
        #[cfg(test)]
        self.save_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);

        self.executor.spawn(async move {
            #[cfg(test)]
            if let Some(write_gate) = write_gate {
                write_gate.await.ok();
            }
            Self::save_thread_sync(&connection, id, thread, &folder_paths)
        })
    }

    #[cfg(test)]
    pub fn save_count(&self) -> usize {
        self.save_count.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn set_write_gate(&self, gate: futures::channel::oneshot::Receiver<()>) {
        *self.write_gate.lock() = Some(gate.shared());
    }

    fn deserialize_thread(data_type: DataType, data: Vec<u8>) -> Result<DbThread> {
        let json_data = match data_type {
            DataType::Zstd => {
                let decompressed = zstd::decode_all(&data[..])?;
                String::from_utf8(decompressed)?
            }
        };
        DbThread::from_json(json_data.as_bytes())
    }

    fn sandboxed_terminal_temp_dir(data_type: DataType, data: Vec<u8>) -> Option<PathBuf> {
        match Self::deserialize_thread(data_type, data) {
            Ok(thread) => thread.sandboxed_terminal_temp_dir,
            Err(error) => {
                log::warn!("failed to deserialize thread before deleting it: {error:#}");
                None
            }
        }
    }

    fn remove_sandboxed_terminal_temp_dir(temp_dir: PathBuf) {
        match std::fs::remove_dir_all(&temp_dir) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                log::warn!(
                    "failed to remove sandboxed terminal temp directory {}: {error}",
                    temp_dir.display()
                );
            }
        }
    }

    pub fn delete_thread(&self, id: acp_v2::SessionId) -> Task<Result<()>> {
        let connection = self.connection.clone();

        self.executor.spawn(async move {
            let sandboxed_terminal_temp_dirs = {
                let connection = connection.lock();

                let mut select_children =
                    connection.select_bound::<Arc<str>, Arc<str>>(indoc! {"
                    SELECT id FROM threads WHERE parent_id = ?
                "})?;

                let mut select =
                    connection.select_bound::<Arc<str>, (DataType, Vec<u8>)>(indoc! {"
                    SELECT data_type, data FROM threads WHERE id = ? LIMIT 1
                "})?;

                let mut delete = connection.exec_bound::<Arc<str>>(indoc! {"
                    DELETE FROM threads WHERE id = ?
                "})?;
                let mut record_deletion =
                    connection.exec_bound::<(Arc<str>, String)>(RECORD_DELETION_QUERY)?;

                // zed-kask: D28 — per-message rows go with their thread.
                let mut delete_messages = connection.exec_bound::<Arc<str>>(indoc! {"
                    DELETE FROM thread_messages WHERE thread_id = ?
                "})?;

                // zed-kask: C4 — spawn-graph edges go with either endpoint.
                let mut delete_spawn_edges =
                    connection.exec_bound::<(Arc<str>, Arc<str>)>(indoc! {"
                    DELETE FROM thread_spawn_edges
                    WHERE parent_thread_id = ?1 OR child_thread_id = ?2
                "})?;

                let mut sandboxed_terminal_temp_dirs = Vec::new();
                // zed-kask: D28/D146 — membership discovery and the complete
                // transitive cascade are one transaction; filesystem cleanup
                // happens only after commit.
                Self::in_transaction(&connection, "thread delete", || {
                    let mut ids_to_delete = vec![id.0.clone()];
                    let mut frontier = vec![id.0.clone()];
                    while let Some(parent) = frontier.pop() {
                        for child in select_children(parent)? {
                            ids_to_delete.push(child.clone());
                            frontier.push(child);
                        }
                    }

                    let deleted_at = Utc::now().to_rfc3339();
                    for thread_id in ids_to_delete {
                        record_deletion((thread_id.clone(), deleted_at.clone()))?;
                        if let Some(temp_dir) = select(thread_id.clone())?
                            .into_iter()
                            .next()
                            .and_then(|(data_type, data)| {
                                Self::sandboxed_terminal_temp_dir(data_type, data)
                            })
                        {
                            sandboxed_terminal_temp_dirs.push(temp_dir);
                        }
                        delete_spawn_edges((thread_id.clone(), thread_id.clone()))?;
                        delete_messages(thread_id.clone())?;
                        delete(thread_id)?;
                    }
                    Ok(())
                })?;

                sandboxed_terminal_temp_dirs
            };

            for temp_dir in sandboxed_terminal_temp_dirs {
                Self::remove_sandboxed_terminal_temp_dir(temp_dir);
            }

            Ok(())
        })
    }

    pub fn delete_threads(&self) -> Task<Result<()>> {
        let connection = self.connection.clone();

        self.executor.spawn(async move {
            let sandboxed_terminal_temp_dirs = {
                let connection = connection.lock();

                let mut select =
                    connection.select_bound::<(), (Arc<str>, DataType, Vec<u8>)>(indoc! {"
                    SELECT id, data_type, data FROM threads
                "})?;
                let mut record_deletion =
                    connection.exec_bound::<(Arc<str>, String)>(RECORD_DELETION_QUERY)?;
                let mut delete = connection.exec_bound::<()>(indoc! {"
                    DELETE FROM threads
                "})?;

                // zed-kask: D28 — per-message rows go with their threads.
                let mut delete_messages = connection.exec_bound::<()>(indoc! {"
                    DELETE FROM thread_messages
                "})?;

                let mut delete_spawn_edges = connection.exec_bound::<()>(indoc! {"
                    DELETE FROM thread_spawn_edges
                "})?;

                let mut sandboxed_terminal_temp_dirs = Vec::new();
                Self::in_transaction(&connection, "threads delete", || {
                    let deleted_at = Utc::now().to_rfc3339();
                    for (thread_id, data_type, data) in select(())? {
                        record_deletion((thread_id, deleted_at.clone()))?;
                        if let Some(temp_dir) = Self::sandboxed_terminal_temp_dir(data_type, data) {
                            sandboxed_terminal_temp_dirs.push(temp_dir);
                        }
                    }
                    delete_spawn_edges(())?;
                    delete_messages(())?;
                    delete(())?;
                    Ok(())
                })?;

                sandboxed_terminal_temp_dirs
            };

            for temp_dir in sandboxed_terminal_temp_dirs {
                Self::remove_sandboxed_terminal_temp_dir(temp_dir);
            }

            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert_spawn_edge_on_connection(
        connection: &Connection,
        parent_thread_id: &Arc<str>,
        child_thread_id: &Arc<str>,
        status: ThreadSpawnEdgeStatus,
        depth: i64,
        delegation_digest: Option<String>,
        created_at: &str,
        updated_at: &str,
    ) -> Result<()> {
        let mut upsert = connection.exec_bound::<(
            Arc<str>,
            Arc<str>,
            String,
            i64,
            Option<String>,
            String,
            String,
        )>(indoc! {"
            INSERT INTO thread_spawn_edges (
                parent_thread_id, child_thread_id, status, depth,
                delegation_digest, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(parent_thread_id, child_thread_id) DO UPDATE SET
                status = excluded.status,
                depth = excluded.depth,
                delegation_digest = COALESCE(excluded.delegation_digest, thread_spawn_edges.delegation_digest),
                updated_at = excluded.updated_at
        "})?;
        upsert((
            parent_thread_id.clone(),
            child_thread_id.clone(),
            status.as_str().to_string(),
            depth,
            delegation_digest,
            created_at.to_string(),
            updated_at.to_string(),
        ))?;
        Ok(())
    }

    /// Persist (or upsert) a durable parent→child subagent spawn edge (C4).
    #[cfg(test)]
    pub fn record_spawn_edge(&self, edge: ThreadSpawnEdge) -> Task<Result<()>> {
        let connection = self.connection.clone();
        self.executor.spawn(async move {
            let connection = connection.lock();
            Self::upsert_spawn_edge_on_connection(
                &connection,
                &edge.parent_thread_id.0,
                &edge.child_thread_id.0,
                edge.status,
                edge.depth as i64,
                edge.delegation_digest,
                &edge.created_at.to_rfc3339(),
                &edge.updated_at.to_rfc3339(),
            )
        })
    }

    /// Update the status of an existing durable spawn edge.
    #[cfg(test)]
    pub fn update_spawn_edge_status(
        &self,
        parent_thread_id: acp_v2::SessionId,
        child_thread_id: acp_v2::SessionId,
        status: ThreadSpawnEdgeStatus,
        updated_at: DateTime<Utc>,
    ) -> Task<Result<()>> {
        let connection = self.connection.clone();
        self.executor.spawn(async move {
            let connection = connection.lock();
            let mut update =
                connection.exec_bound::<(String, String, Arc<str>, Arc<str>)>(indoc! {"
                    UPDATE thread_spawn_edges
                    SET status = ?1, updated_at = ?2
                    WHERE parent_thread_id = ?3 AND child_thread_id = ?4
                "})?;
            update((
                status.as_str().to_string(),
                updated_at.to_rfc3339(),
                parent_thread_id.0,
                child_thread_id.0,
            ))?;
            Ok(())
        })
    }

    /// List durable spawn edges originating from `parent_thread_id`, oldest first.
    #[cfg(test)]
    pub fn list_spawn_edges_for_parent(
        &self,
        parent_thread_id: acp_v2::SessionId,
    ) -> Task<Result<Vec<ThreadSpawnEdge>>> {
        let connection = self.connection.clone();
        self.executor.spawn(async move {
            let connection = connection.lock();
            let mut select = connection.select_bound::<Arc<str>, (
                Arc<str>,
                Arc<str>,
                String,
                i64,
                Option<String>,
                String,
                String,
            )>(indoc! {"
                SELECT parent_thread_id, child_thread_id, status, depth,
                       delegation_digest, created_at, updated_at
                FROM thread_spawn_edges
                WHERE parent_thread_id = ?
                ORDER BY created_at ASC, child_thread_id ASC
            "})?;
            let rows = select(parent_thread_id.0)?;
            rows.into_iter()
                .map(
                    |(parent, child, status, depth, delegation_digest, created_at, updated_at)| {
                        Ok(ThreadSpawnEdge {
                            parent_thread_id: acp_v2::SessionId::new(parent),
                            child_thread_id: acp_v2::SessionId::new(child),
                            status: ThreadSpawnEdgeStatus::parse(&status)?,
                            depth: u8::try_from(depth).map_err(|_| {
                                anyhow::anyhow!("invalid spawn edge depth: {depth}")
                            })?,
                            delegation_digest,
                            created_at: DateTime::parse_from_rfc3339(&created_at)?
                                .with_timezone(&Utc),
                            updated_at: DateTime::parse_from_rfc3339(&updated_at)?
                                .with_timezone(&Utc),
                        })
                    },
                )
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol::v1::schema as acp;
    use chrono::{DateTime, TimeZone, Utc};
    use collections::HashMap;
    use gpui::TestAppContext;
    use std::sync::Arc;

    fn compressed_with_window(json: &[u8], window_log: u32) -> Vec<u8> {
        use std::io::Write;

        let mut raw = zstd::stream::raw::Encoder::new(3).unwrap();
        raw.set_parameter(zstd::stream::raw::CParameter::WindowLog(window_log))
            .unwrap();
        let mut encoder = zstd::stream::write::Encoder::with_encoder(Vec::new(), raw);
        encoder.write_all(json).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn test_shared_thread_roundtrip() {
        let original = SharedThread {
            title: "Test Thread".into(),
            messages: vec![],
            updated_at: Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
            model: None,
            delegation_authority: Some(crate::DelegationAuthority::from_mcp_tools(&[
                "a/read".into()
            ])),
            private_inference_marked: false,
            private_history_seen: false,
            request_provenance: HashMap::default(),
            version: SharedThread::VERSION.to_string(),
        };

        let bytes = original.to_bytes().expect("Failed to serialize");
        let restored = SharedThread::from_bytes(&bytes).expect("Failed to deserialize");

        assert_eq!(restored.title, original.title);
        assert_eq!(restored.version, original.version);
        assert_eq!(restored.updated_at, original.updated_at);
        assert_eq!(restored.delegation_authority, original.delegation_authority);
        let imported = restored.to_db_thread();
        let exported = SharedThread::from_db_thread(&imported);
        assert_eq!(exported.delegation_authority, original.delegation_authority);
    }

    fn session_id(value: &str) -> acp_v2::SessionId {
        acp_v2::SessionId::new(Arc::<str>::from(value))
    }

    #[test]
    fn test_session_metadata_preserves_backing_storage() {
        let storage: Arc<str> = Arc::from("  session/雪:\"quoted\"\\opaque  ");
        let metadata = DbThreadMetadata {
            id: acp_v2::SessionId::new(storage.clone()),
            parent_session_id: None,
            title: "Opaque session".into(),
            updated_at: Utc::now(),
            created_at: None,
            folder_paths: PathList::default(),
        };
        let session_info = acp_thread::AgentSessionInfo::from(&metadata);

        assert_eq!(session_info.session_id.0.as_ref(), storage.as_ref());
        assert!(Arc::ptr_eq(&session_info.session_id.0, &storage));
        assert!(Arc::ptr_eq(&metadata.id.0, &storage));
    }

    #[gpui::test]
    async fn test_session_ids_preserve_legacy_persistence(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).expect("create database");
        let thread_id = session_id("  session/雪:\"quoted\"\\opaque  ");
        let parent_id = session_id("  parent/雪:\"quoted\"\\opaque  ");
        // zed-kask: D28 — upstream inserts this row as a raw `json` blob and
        // loads it through a legacy read path the fork removed (per-message
        // format 1/2 only; legacy blobs converge via the startup backfill).
        // Same subject — opaque session ids survive persistence — over the
        // fork's mechanism: a format-0 zstd legacy blob, converted by the
        // backfill, then loaded through the per-message path.
        let mut legacy_thread = make_thread(
            "Legacy subagent",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        legacy_thread.subagent_context = Some(crate::SubagentContext {
            parent_thread_id: parent_id.clone(),
            depth: 1,
            outcomes: Vec::new(),
            approved_delegation: None,
        });
        #[derive(Serialize)]
        struct LegacySerializedThread<'a> {
            #[serde(flatten)]
            thread: &'a DbThread,
            version: &'static str,
        }
        let json = serde_json::to_string(&LegacySerializedThread {
            thread: &legacy_thread,
            version: DbThread::VERSION,
        })
        .expect("encode legacy JSON");
        let blob = zstd::encode_all(json.as_bytes(), 3).expect("compress legacy blob");
        {
            let connection = database.connection.lock();
            let mut insert = connection
                .exec_bound::<(Arc<str>, Arc<str>, Vec<u8>)>(indoc! {"
                    INSERT INTO threads (id, parent_id, summary, updated_at, data_type, data)
                    VALUES (?1, ?2, 'Legacy subagent', '2024-01-01T00:00:00Z', 'zstd', ?3)
                "})
                .expect("prepare legacy row");
            insert((thread_id.0.clone(), parent_id.0.clone(), blob)).expect("insert legacy row");
        }

        let (converted, failed) = database
            .backfill_legacy_threads()
            .await
            .expect("backfill legacy row");
        assert_eq!((converted, failed), (1, 0));

        let restored = database
            .load_thread(thread_id.clone())
            .await
            .expect("load legacy row")
            .expect("legacy row exists");
        assert_eq!(
            restored
                .subagent_context
                .as_ref()
                .expect("subagent context survives the backfill")
                .parent_thread_id,
            parent_id
        );
        let entries = database.list_threads().await.expect("list legacy row");
        let metadata = entries.first().expect("legacy metadata exists");
        assert_eq!(metadata.id, thread_id);
        assert_eq!(metadata.parent_session_id.as_ref(), Some(&parent_id));

        database
            .save_thread(thread_id.clone(), restored, PathList::default())
            .await
            .expect("save with v2 session IDs");
        {
            let connection = database.connection.lock();
            let mut select = connection
                .select_bound::<Arc<str>, (String, String, DataType, Vec<u8>)>(
                    "SELECT id, parent_id, data_type, data FROM threads WHERE id = ?",
                )
                .expect("prepare saved row query");
            let rows = select(thread_id.0.clone()).expect("query saved row");
            let (stored_id, stored_parent_id, data_type, data) =
                rows.first().expect("saved row exists");
            assert_eq!(stored_id, thread_id.0.as_ref());
            assert_eq!(stored_parent_id, parent_id.0.as_ref());
            assert_eq!(*data_type, DataType::Zstd);
            let json = zstd::decode_all(data.as_slice()).expect("decompress saved JSON");
            let saved_json: serde_json::Value =
                serde_json::from_slice(&json).expect("decode saved JSON");
            assert_eq!(saved_json["version"], DbThread::VERSION);
            assert_eq!(
                saved_json["subagent_context"]["parent_thread_id"],
                parent_id.0.as_ref()
            );
            assert_eq!(saved_json["subagent_context"]["depth"], 1);
        }

        database
            .delete_thread(thread_id.clone())
            .await
            .expect("delete using v2 ID");
        assert!(
            database
                .load_thread(thread_id)
                .await
                .expect("load deleted row")
                .is_none()
        );
    }

    fn approved_delegation_fixture() -> hkask_kata_kanban::ApprovedDelegation {
        let contract: hkask_kata_kanban::DelegationContract =
            serde_json::from_str(include_str!(
                "../../../kask/registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
            ))
            .expect("co-managed contract fixture");
        let approved_at = Utc.with_ymd_and_hms(2026, 12, 13, 0, 0, 0).unwrap();
        let mut approvals = Vec::new();
        let mut native_bindings = Vec::new();
        for (kind, suffix) in [
            (hkask_kata_kanban::ApprovalKind::Envelope, "envelope"),
            (hkask_kata_kanban::ApprovalKind::Assignment, "assignment"),
        ] {
            let interaction_id = format!("operator-thread:call-1:{suffix}");
            let approval_id = format!("approval:{interaction_id}");
            let approval = hkask_kata_kanban::DelegationApproval::issue(
                &contract,
                hkask_kata_kanban::NativeApprovalDecision {
                    approval_id: approval_id.clone(),
                    kind,
                    decision: hkask_kata_kanban::ApprovalDecision::Approved,
                    board_id: Some("board-1".into()),
                    task_id: Some(contract.task.reference_id.clone()),
                    checkpoint_id: None,
                    request_id: None,
                    approver_id: "operator".into(),
                    approved_at,
                    expires_at: None,
                    supersedes_approval_id: None,
                    receipt_id: format!("native-receipt:{interaction_id}"),
                    interaction_id: interaction_id.clone(),
                    session_id: "session-1".into(),
                    notes: None,
                },
            )
            .expect("issue fixture approval");
            approvals.push(approval);
            native_bindings.push(hkask_kata_kanban::NativeApprovalBinding {
                approval_id,
                interaction_id,
                session_id: "session-1".into(),
            });
        }
        let approved = hkask_kata_kanban::ApprovedDelegation {
            contract,
            approvals,
            native_bindings,
        };
        approved.validate().expect("valid fixture bundle");
        approved
    }

    fn make_thread(title: &str, updated_at: DateTime<Utc>) -> DbThread {
        DbThread {
            title: title.to_string().into(),
            messages: Vec::new(),
            updated_at,
            detailed_summary: None,
            initial_project_snapshot: None,
            cumulative_token_usage: Default::default(),
            request_token_usage: HashMap::default(),
            model: None,
            profile: None,
            agent_id: crate::ZED_AGENT_ID.clone(),
            subagent_context: None,
            speed: None,
            thinking_effort: None,
            thinking_enabled: false,
            thread_only: false,
            profile_downgraded_for_restricted_workspace: false,
            draft_prompt: None,
            ui_scroll_position: None,
            sandboxed_terminal_temp_dir: None,
            sandbox_grants: DbSandboxGrants::default(),
            delegation_authority: None,
            private_inference_marked: false,
            private_history_seen: false,
            request_provenance: HashMap::default(),
        }
    }

    #[gpui::test]
    async fn test_save_thread_stores_versioned_json(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("versioned-thread");
        let mut thread = make_thread(
            "Thread \"雪\"",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        thread.detailed_summary = Some(
            "A long summary with \"quotes\", \\ and 雪\n"
                .repeat(8192)
                .into(),
        );
        let expected = serde_json::to_value(&thread).unwrap();

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();

        let (data_type, data) = {
            let connection = database.connection.lock();
            let mut select = connection
                .select_bound::<Arc<str>, (DataType, Vec<u8>)>(
                    "SELECT data_type, data FROM threads WHERE id = ?",
                )
                .unwrap();
            select(thread_id.0).unwrap().into_iter().next().unwrap()
        };
        assert_eq!(data_type, DataType::Zstd);
        let json = zstd::decode_all(data.as_slice()).unwrap();
        let saved_json: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(saved_json["version"], DbThread::VERSION);
        let restored = DbThread::from_json(&json).unwrap();
        assert_eq!(serde_json::to_value(restored).unwrap(), expected);
    }

    #[gpui::test]
    async fn test_list_threads_orders_by_created_at(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let older_id = session_id("thread-a");
        let newer_id = session_id("thread-b");

        let older_thread = make_thread(
            "Thread A",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        let newer_thread = make_thread(
            "Thread B",
            Utc.with_ymd_and_hms(2024, 1, 2, 0, 0, 0).unwrap(),
        );

        database
            .save_thread(older_id.clone(), older_thread, PathList::default())
            .await
            .unwrap();
        database
            .save_thread(newer_id.clone(), newer_thread, PathList::default())
            .await
            .unwrap();

        let entries = database.list_threads().await.unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, newer_id);
        assert_eq!(entries[1].id, older_id);
    }

    #[gpui::test]
    async fn test_list_threads_reads_only_the_index(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let plan = database
            .connection
            .lock()
            .select::<(i32, i32, i32, String)>(&format!("EXPLAIN QUERY PLAN {LIST_THREADS_QUERY}"))
            .unwrap()()
        .unwrap();
        let details = plan
            .into_iter()
            .map(|(_, _, _, detail)| detail)
            .collect::<Vec<_>>();
        assert_eq!(
            details,
            [
                "SCAN threads USING COVERING INDEX threads_list_metadata",
                "USING INDEX sqlite_autoindex_deleted_threads_1 FOR IN-OPERATOR",
            ]
        );
    }

    #[gpui::test]
    async fn test_save_thread_replaces_metadata(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let thread_id = session_id("thread-a");
        let original_thread = make_thread(
            "Thread A",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        let updated_thread = make_thread(
            "Thread B",
            Utc.with_ymd_and_hms(2024, 1, 2, 0, 0, 0).unwrap(),
        );

        database
            .save_thread(thread_id.clone(), original_thread, PathList::default())
            .await
            .unwrap();
        database
            .save_thread(thread_id.clone(), updated_thread, PathList::default())
            .await
            .unwrap();

        let entries = database.list_threads().await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, thread_id);
        assert_eq!(entries[0].title.as_ref(), "Thread B");
        assert_eq!(
            entries[0].updated_at,
            Utc.with_ymd_and_hms(2024, 1, 2, 0, 0, 0).unwrap()
        );
        assert!(
            entries[0].created_at.is_some(),
            "created_at should be populated"
        );
    }

    // zed-kask: D28 — per-message storage pins.

    fn resume_messages(count: usize) -> Vec<Arc<DbMessage>> {
        (0..count).map(|_| Arc::new(DbMessage::Resume)).collect()
    }

    fn text_user_message(id: ClientUserMessageId, text: &str) -> Arc<DbMessage> {
        Arc::new(DbMessage::User(UserMessage {
            id,
            content: Arc::from(vec![UserMessageContent::Text(text.into())]),
        }))
    }

    /// Insert a raw legacy-format row (format 0) by hand — the pre-D28
    /// storage format — for pins that need to control the blob bytes.
    fn insert_legacy_row(
        database: &ThreadsDatabase,
        thread_id: &acp_v2::SessionId,
        summary: &str,
        updated_at: String,
        blob: Vec<u8>,
    ) {
        let connection = database.connection.lock();
        let mut insert = connection
            .exec_bound::<(Arc<str>, String, String, DataType, Vec<u8>, String)>(indoc! {"
                INSERT INTO threads (id, summary, updated_at, data_type, data, created_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "})
            .unwrap();
        insert((
            thread_id.0.clone(),
            summary.to_string(),
            updated_at.clone(),
            DataType::Zstd,
            blob,
            updated_at,
        ))
        .unwrap();
    }

    /// Insert a legacy whole-thread blob (format 0) built from a thread
    /// with `message_count` messages — the pre-D28 storage format.
    fn insert_legacy_blob(
        database: &ThreadsDatabase,
        thread_id: &acp_v2::SessionId,
        title: &str,
        message_count: usize,
    ) {
        insert_legacy_blob_at(
            database,
            thread_id,
            title,
            message_count,
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
    }

    fn insert_legacy_blob_at(
        database: &ThreadsDatabase,
        thread_id: &acp_v2::SessionId,
        title: &str,
        message_count: usize,
        updated_at: DateTime<Utc>,
    ) {
        let mut thread = make_thread(title, updated_at);
        thread.messages = resume_messages(message_count);
        #[derive(Serialize)]
        struct LegacySerializedThread<'a> {
            #[serde(flatten)]
            thread: &'a DbThread,
            version: &'static str,
        }
        let json = serde_json::to_string(&LegacySerializedThread {
            thread: &thread,
            version: DbThread::VERSION,
        })
        .unwrap();
        let blob = zstd::encode_all(json.as_bytes(), 3).unwrap();
        insert_legacy_row(
            database,
            thread_id,
            title,
            thread.updated_at.to_rfc3339(),
            blob,
        );
    }

    fn thread_format(database: &ThreadsDatabase, id: &acp_v2::SessionId) -> i64 {
        let connection = database.connection.lock();
        let mut select = connection
            .select_bound::<Arc<str>, i64>("SELECT format FROM threads WHERE id = ?")
            .unwrap();
        select(id.0.clone()).unwrap().first().copied().unwrap_or(-1)
    }

    fn message_row_count(database: &ThreadsDatabase, id: &acp_v2::SessionId) -> i64 {
        let connection = database.connection.lock();
        let mut select = connection
            .select_bound::<Arc<str>, i64>(
                "SELECT COUNT(*) FROM thread_messages WHERE thread_id = ?",
            )
            .unwrap();
        select(id.0.clone()).unwrap().first().copied().unwrap_or(-1)
    }

    fn total_changes(database: &ThreadsDatabase) -> i64 {
        let connection = database.connection.lock();
        let mut select = connection
            .select_row::<i64>("SELECT total_changes()")
            .unwrap();
        select().unwrap().unwrap()
    }

    #[gpui::test]
    async fn test_per_message_round_trip(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("per-message");
        let mut thread = make_thread(
            "Per Message",
            Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap(),
        );
        thread.messages = resume_messages(3);

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();

        let loaded = database
            .load_thread(thread_id.clone())
            .await
            .unwrap()
            .expect("thread should load");
        assert_eq!(loaded.title.as_ref(), "Per Message");
        assert_eq!(loaded.messages.len(), 3);
        assert!(
            loaded
                .messages
                .iter()
                .all(|m| matches!(**m, DbMessage::Resume)),
            "messages should round-trip"
        );
        assert_eq!(thread_format(&database, &thread_id), 2, "format marker set");
        assert_eq!(
            message_row_count(&database, &thread_id),
            3,
            "one row per message"
        );
    }

    #[gpui::test]
    async fn test_unchanged_messages_are_not_rewritten(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("unchanged-messages");
        let original_text = "lorem ipsum dolor sit amet ".repeat(20_000);
        let changed_text = format!("{original_text} changed");
        let message_id = ClientUserMessageId::new();
        let thread_with = |updated_at, text: &str| {
            let mut thread = make_thread("Unchanged", updated_at);
            thread.messages = vec![
                text_user_message(message_id.clone(), text),
                Arc::new(DbMessage::Resume),
            ];
            thread
        };

        database
            .save_thread(
                thread_id.clone(),
                thread_with(
                    Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap(),
                    &original_text,
                ),
                PathList::default(),
            )
            .await
            .unwrap();

        for (day, text, expected_writes) in [
            (2, original_text.as_str(), 1),
            (3, changed_text.as_str(), 2),
        ] {
            let before = total_changes(&database);
            database
                .save_thread(
                    thread_id.clone(),
                    thread_with(Utc.with_ymd_and_hms(2024, 2, day, 0, 0, 0).unwrap(), text),
                    PathList::default(),
                )
                .await
                .unwrap();
            assert_eq!(
                total_changes(&database) - before,
                expected_writes,
                "save {day}: identical rows are skipped and in-place edits are preserved"
            );
        }

        let loaded = database
            .load_thread(thread_id)
            .await
            .unwrap()
            .expect("thread should load");
        let crate::Message::User(message) = loaded.messages[0].as_ref() else {
            panic!("expected user message");
        };
        let UserMessageContent::Text(text) = &message.content[0] else {
            panic!("expected text");
        };
        assert_eq!(text, &changed_text);
        assert!(matches!(
            loaded.messages[1].as_ref(),
            crate::Message::Resume
        ));
    }

    #[gpui::test]
    async fn test_over_cap_compressed_row_fails_closed(cx: &mut TestAppContext) {
        const CHUNK_SIZE: usize = 16 * 1024;

        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("over-cap-compressed-row");
        let replacement = text_user_message(ClientUserMessageId::new(), "replacement");
        let replacement_json = serde_json::to_vec(&replacement).unwrap();
        let over_cap_len = replacement_json.len() + CHUNK_SIZE + 1;
        let oversized_value = serde_json::Value::String("x".repeat(over_cap_len - 2));
        let oversized_json = serde_json::to_vec(&oversized_value).unwrap();
        assert_eq!(oversized_json.len(), over_cap_len);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&oversized_json).unwrap(),
            oversized_value,
            "fixture must be genuinely valid JSON"
        );
        let compressed = compressed_with_window(&oversized_json, 10);
        let original_compressed = compressed.clone();

        {
            let connection = database.connection.lock();
            let mut insert = connection
                .exec_bound::<(Arc<str>, i64, Option<Vec<u8>>)>(
                    "INSERT INTO thread_messages (thread_id, ix, data, data_zstd) \
                     VALUES (?1, ?2, '', ?3)",
                )
                .unwrap();
            insert((thread_id.0.clone(), 0, Some(compressed))).unwrap();
        }

        let error = {
            let connection = database.connection.lock();
            ThreadsDatabase::write_message_rows(&connection, &thread_id, &[replacement], true)
                .expect_err("over-cap row must fail closed")
        };
        assert!(
            error.to_string().contains("exceeds the bounded comparison"),
            "unexpected error context: {error:#}"
        );

        let stored = {
            let connection = database.connection.lock();
            let mut select = connection
                .select_bound::<(Arc<str>, i64), Option<Vec<u8>>>(
                    "SELECT data_zstd FROM thread_messages \
                     WHERE thread_id = ?1 AND ix = ?2",
                )
                .unwrap();
            select((thread_id.0, 0))
                .unwrap()
                .into_iter()
                .next()
                .unwrap()
        };
        assert_eq!(
            stored,
            Some(original_compressed),
            "over-cap error must not upsert the existing row"
        );
    }

    #[gpui::test]
    async fn test_exact_cap_eof_compares_normally(cx: &mut TestAppContext) {
        const CHUNK_SIZE: usize = 16 * 1024;

        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("exact-cap-eof");
        let replacement = text_user_message(ClientUserMessageId::new(), "replacement");
        let replacement_json = serde_json::to_vec(&replacement).unwrap();
        let exact_cap_len = replacement_json.len() + CHUNK_SIZE;
        let existing_value = serde_json::Value::String("x".repeat(exact_cap_len - 2));
        let existing_json = serde_json::to_vec(&existing_value).unwrap();
        assert_eq!(existing_json.len(), exact_cap_len);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&existing_json).unwrap(),
            existing_value,
            "fixture must be genuinely valid JSON"
        );
        let compressed = compressed_with_window(&existing_json, 10);

        {
            let connection = database.connection.lock();
            let mut insert = connection
                .exec_bound::<(Arc<str>, i64, Option<Vec<u8>>)>(
                    "INSERT INTO thread_messages (thread_id, ix, data, data_zstd) \
                     VALUES (?1, ?2, '', ?3)",
                )
                .unwrap();
            insert((thread_id.0.clone(), 0, Some(compressed))).unwrap();
        }

        let before = total_changes(&database);
        {
            let connection = database.connection.lock();
            ThreadsDatabase::write_message_rows(&connection, &thread_id, &[replacement], true)
                .unwrap();
        }
        assert_eq!(
            total_changes(&database) - before,
            1,
            "exact-cap EOF must compare normally and upsert the changed row"
        );
    }

    #[gpui::test]
    async fn test_window_log_max_alias_rejects_log_22_frame(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("window-log-max-alias");
        let replacement = text_user_message(ClientUserMessageId::new(), "replacement");
        let existing_json = serde_json::to_vec(&serde_json::json!({"window": "log-22"})).unwrap();
        let compressed = compressed_with_window(&existing_json, 22);
        let original_compressed = compressed.clone();

        {
            let connection = database.connection.lock();
            let mut insert = connection
                .exec_bound::<(Arc<str>, i64, Option<Vec<u8>>)>(
                    "INSERT INTO thread_messages (thread_id, ix, data, data_zstd) \
                     VALUES (?1, ?2, '', ?3)",
                )
                .unwrap();
            insert((thread_id.0.clone(), 0, Some(compressed))).unwrap();
        }

        let error = {
            let connection = database.connection.lock();
            ThreadsDatabase::write_message_rows(&connection, &thread_id, &[replacement], true)
                .expect_err("log-22 frame must exceed the configured window ceiling")
        };
        assert!(
            error
                .to_string()
                .contains("failed to decompress existing message 0"),
            "unexpected error context: {error:#}"
        );

        let stored = {
            let connection = database.connection.lock();
            let mut select = connection
                .select_bound::<(Arc<str>, i64), Option<Vec<u8>>>(
                    "SELECT data_zstd FROM thread_messages \
                     WHERE thread_id = ?1 AND ix = ?2",
                )
                .unwrap();
            select((thread_id.0, 0))
                .unwrap()
                .into_iter()
                .next()
                .unwrap()
        };
        assert_eq!(
            stored,
            Some(original_compressed),
            "window rejection must not upsert the existing row"
        );
    }

    #[gpui::test]
    async fn test_corrupt_compressed_row_surfaces_write_error(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("corrupt-compressed-row");
        let replacement = text_user_message(ClientUserMessageId::new(), "replacement");
        let mut compressed = zstd::encode_all(vec![b'x'; 1024].as_slice(), 3).unwrap();
        compressed.truncate(compressed.len() / 2);

        {
            let connection = database.connection.lock();
            let mut insert = connection
                .exec_bound::<(Arc<str>, i64, Option<Vec<u8>>)>(
                    "INSERT INTO thread_messages (thread_id, ix, data, data_zstd) \
                     VALUES (?1, ?2, '', ?3)",
                )
                .unwrap();
            insert((thread_id.0.clone(), 0, Some(compressed))).unwrap();
        }

        let error = {
            let connection = database.connection.lock();
            ThreadsDatabase::write_message_rows(&connection, &thread_id, &[replacement], true)
                .expect_err("truncated zstd must surface a decoder error")
        };
        assert!(
            error
                .to_string()
                .contains("failed to decompress existing message 0"),
            "unexpected error context: {error:#}"
        );
    }

    #[gpui::test]
    async fn test_format_one_identical_save_still_compresses(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("format-one-identical-save");
        let large_text = "lorem ipsum dolor sit amet ".repeat(20_000);
        let message_id = ClientUserMessageId::new();
        let thread_with = |updated_at| {
            let mut thread = make_thread("Format one", updated_at);
            thread.messages = vec![text_user_message(message_id.clone(), &large_text)];
            thread
        };

        let first = thread_with(Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap());
        let json = serde_json::to_string(&first.messages[0]).unwrap();
        database
            .save_thread(thread_id.clone(), first, PathList::default())
            .await
            .unwrap();
        {
            let connection = database.connection.lock();
            let mut plain = connection
                .exec_bound::<(String, Arc<str>)>(
                    "UPDATE thread_messages SET data = ?1, data_zstd = NULL \
                     WHERE thread_id = ?2",
                )
                .unwrap();
            plain((json, thread_id.0.clone())).unwrap();
            let mut mark = connection
                .exec_bound::<Arc<str>>("UPDATE threads SET format = 1 WHERE id = ?")
                .unwrap();
            mark(thread_id.0.clone()).unwrap();
        }

        database
            .save_thread(
                thread_id.clone(),
                thread_with(Utc.with_ymd_and_hms(2024, 2, 2, 0, 0, 0).unwrap()),
                PathList::default(),
            )
            .await
            .unwrap();

        let (plain_bytes, compressed_bytes) = {
            let connection = database.connection.lock();
            let mut select = connection
                .select_bound::<Arc<str>, (i64, i64)>(
                    "SELECT length(data), length(data_zstd) FROM thread_messages \
                     WHERE thread_id = ?",
                )
                .unwrap();
            let rows = select(thread_id.0.clone()).unwrap();
            (rows[0].0, rows[0].1)
        };
        assert_eq!(plain_bytes, 0, "format-1 promotion compresses the row");
        assert!(compressed_bytes > 0, "compressed payload is present");
        assert_eq!(thread_format(&database, &thread_id), 2);

        {
            let connection = database.connection.lock();
            let mut corrupt = connection
                .exec_bound::<(Vec<u8>, Arc<str>)>(
                    "UPDATE thread_messages SET data = '', data_zstd = ?1 \
                     WHERE thread_id = ?2",
                )
                .unwrap();
            corrupt((vec![0, 1, 2, 3], thread_id.0.clone())).unwrap();
            let mut mark = connection
                .exec_bound::<Arc<str>>("UPDATE threads SET format = 1 WHERE id = ?")
                .unwrap();
            mark(thread_id.0.clone()).unwrap();
        }
        database
            .save_thread(
                thread_id.clone(),
                thread_with(Utc.with_ymd_and_hms(2024, 2, 3, 0, 0, 0).unwrap()),
                PathList::default(),
            )
            .await
            .unwrap();
        assert_eq!(
            database
                .load_thread(thread_id)
                .await
                .unwrap()
                .expect("rewritten thread should load")
                .messages
                .len(),
            1,
            "format-1 saves replace the old payload without decoding it"
        );
    }

    #[gpui::test]
    async fn test_message_rows_compress_and_migrate(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("compressed-messages");
        let large_text = "lorem ipsum dolor sit amet ".repeat(20_000);
        let mut thread = make_thread(
            "Compressed",
            Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap(),
        );
        thread.messages = vec![Arc::new(DbMessage::User(UserMessage {
            id: ClientUserMessageId::new(),
            content: Arc::from(vec![UserMessageContent::Text(large_text.clone())]),
        }))];

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();
        assert_eq!(thread_format(&database, &thread_id), 2);
        let loaded = database
            .load_thread(thread_id.clone())
            .await
            .unwrap()
            .expect("thread should load");
        let crate::Message::User(loaded_message) = loaded.messages[0].as_ref() else {
            panic!("expected user message");
        };
        let UserMessageContent::Text(loaded_text) = &loaded_message.content[0] else {
            panic!("expected text");
        };
        assert_eq!(loaded_text, &large_text);

        let (plain_bytes, compressed_bytes) = {
            let connection = database.connection.lock();
            let mut select = connection
                .select_bound::<Arc<str>, (i64, i64)>(
                    "SELECT length(data), length(data_zstd) FROM thread_messages \
                     WHERE thread_id = ?",
                )
                .unwrap();
            let rows = select(thread_id.0.clone()).unwrap();
            (rows[0].0, rows[0].1)
        };
        assert_eq!(plain_bytes, 0, "compressed row leaves data empty");
        assert!(
            compressed_bytes < large_text.len() as i64 / 10,
            "repetitive JSON should compress well"
        );

        // Simulate a format-1 row, then migrate it through the production path.
        let json = serde_json::to_string(&loaded.messages[0]).unwrap();
        {
            let connection = database.connection.lock();
            let mut update = connection
                .exec_bound::<(String, Arc<str>)>(
                    "UPDATE thread_messages SET data = ?1, data_zstd = NULL \
                     WHERE thread_id = ?2",
                )
                .unwrap();
            update((json, thread_id.0.clone())).unwrap();
            let mut mark = connection
                .exec_bound::<Arc<str>>("UPDATE threads SET format = 1 WHERE id = ?")
                .unwrap();
            mark(thread_id.0.clone()).unwrap();
        }

        let temp = tempfile::Builder::new()
            .prefix("zed-agent-threads-compact-")
            .tempdir()
            .unwrap();
        let path = temp.path().join("threads.db");
        {
            let connection = database.connection.lock();
            let destination = ThreadsDatabase::open_threads_file_connection(&path).unwrap();
            connection.backup_main(&destination).unwrap();
        }

        let stats =
            ThreadsDatabase::compact_path(&path, false, &CompactionExclusions::default()).unwrap();
        assert!(stats.threads >= 1);
        assert!(stats.compressed_messages >= 1);
        assert!(stats.bytes_after < stats.bytes_before);

        let file_database = ThreadsDatabase {
            executor: cx.executor(),
            connection: Arc::new(Mutex::new(
                ThreadsDatabase::open_threads_file_connection(&path).unwrap(),
            )),
            write_gate: Mutex::new(None),
            save_count: Default::default(),
        };
        assert_eq!(thread_format(&file_database, &thread_id), 2);
        let reloaded = file_database
            .load_thread(thread_id.clone())
            .await
            .unwrap()
            .expect("migrated thread should load");
        assert_eq!(reloaded.messages.len(), 1);
    }

    #[test]
    fn compaction_exclusions_match_ids_and_cutoff() {
        let cutoff = Utc.with_ymd_and_hms(2024, 6, 1, 0, 0, 0).unwrap();
        let exclusions = CompactionExclusions {
            thread_ids: ["named".to_string()].into_iter().collect(),
            updated_since: Some(cutoff),
        };
        assert!(exclusions.excludes("named", "2020-01-01T00:00:00+00:00"));
        assert!(exclusions.excludes("other", "2024-06-01T00:00:00+00:00"));
        assert!(!exclusions.excludes("other", "2024-05-31T23:59:59+00:00"));
        // An unclassifiable timestamp is excluded, never compressed blind.
        assert!(exclusions.excludes("other", "not-a-timestamp"));
        assert!(!CompactionExclusions::default().excludes("other", "not-a-timestamp"));
    }

    #[gpui::test]
    async fn test_compaction_excludes_active_threads(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let active_id = session_id("compact-active");
        let legacy_active_id = session_id("compact-legacy-active");
        let idle_id = session_id("compact-idle");

        for (id, title) in [(&active_id, "Active"), (&idle_id, "Idle")] {
            let mut thread = make_thread(title, Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap());
            thread.messages = resume_messages(1);
            database
                .save_thread(id.clone(), thread, PathList::default())
                .await
                .unwrap();
        }
        // Simulate format-1 rows: plain JSON in `data`, no `data_zstd`.
        for id in [&active_id, &idle_id] {
            let connection = database.connection.lock();
            let mut select = connection
                .select_bound::<Arc<str>, (String, Option<Vec<u8>>)>(
                    "SELECT data, data_zstd FROM thread_messages WHERE thread_id = ?",
                )
                .unwrap();
            let (plain, compressed) = select(id.0.clone()).unwrap()[0].clone();
            let json = match compressed {
                Some(compressed) => {
                    String::from_utf8(zstd::decode_all(compressed.as_slice()).unwrap()).unwrap()
                }
                None => plain,
            };
            let mut update = connection
                .exec_bound::<(String, Arc<str>)>(
                    "UPDATE thread_messages SET data = ?1, data_zstd = NULL \
                     WHERE thread_id = ?2",
                )
                .unwrap();
            update((json, id.0.clone())).unwrap();
            let mut mark = connection
                .exec_bound::<Arc<str>>("UPDATE threads SET format = 1 WHERE id = ?")
                .unwrap();
            mark(id.0.clone()).unwrap();
        }
        // A legacy thread updated inside the recency window.
        insert_legacy_blob_at(&database, &legacy_active_id, "Legacy active", 1, Utc::now());

        let temp = tempfile::Builder::new()
            .prefix("zed-agent-threads-compact-exclude-")
            .tempdir()
            .unwrap();
        let path = temp.path().join("threads.db");
        {
            let connection = database.connection.lock();
            let destination = ThreadsDatabase::open_threads_file_connection(&path).unwrap();
            connection.backup_main(&destination).unwrap();
        }

        let exclusions = CompactionExclusions {
            thread_ids: [active_id.0.to_string()].into_iter().collect(),
            updated_since: Some(Utc::now() - chrono::Duration::hours(1)),
        };
        let stats = ThreadsDatabase::compact_path(&path, false, &exclusions).unwrap();
        assert_eq!(stats.excluded_threads, 2, "named active + recent legacy");

        let file_database = ThreadsDatabase {
            executor: cx.executor(),
            connection: Arc::new(Mutex::new(
                ThreadsDatabase::open_threads_file_connection(&path).unwrap(),
            )),
            write_gate: Mutex::new(None),
            save_count: Default::default(),
        };
        assert_eq!(
            thread_format(&file_database, &active_id),
            1,
            "named active thread stays plain"
        );
        assert_eq!(
            thread_format(&file_database, &legacy_active_id),
            2,
            "recent legacy thread is backfilled to the readable format, not compressed"
        );
        assert_eq!(
            ThreadsDatabase::verify_path(&path).unwrap(),
            3,
            "the verified count includes the excluded legacy thread"
        );
        assert_eq!(
            thread_format(&file_database, &idle_id),
            2,
            "idle thread is compressed"
        );
    }

    #[gpui::test]
    async fn test_save_overwrites_message_rows_in_place(cx: &mut TestAppContext) {
        // Messages mutate after being saved (tool results fill in mid-turn),
        // so a save must overwrite existing rows, not append; and a
        // shrinking message list must not leave orphan rows.
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("upsert-all");
        let mut first = make_thread("Upsert", Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap());
        first.messages = resume_messages(2);
        database
            .save_thread(thread_id.clone(), first, PathList::default())
            .await
            .unwrap();

        let mut second = make_thread("Upsert", Utc.with_ymd_and_hms(2024, 2, 2, 0, 0, 0).unwrap());
        second.messages = resume_messages(3);
        database
            .save_thread(thread_id.clone(), second, PathList::default())
            .await
            .unwrap();
        assert_eq!(message_row_count(&database, &thread_id), 3);

        let mut third = make_thread("Upsert", Utc.with_ymd_and_hms(2024, 2, 3, 0, 0, 0).unwrap());
        third.messages = resume_messages(1);
        database
            .save_thread(thread_id.clone(), third, PathList::default())
            .await
            .unwrap();

        let loaded = database
            .load_thread(thread_id.clone())
            .await
            .unwrap()
            .expect("thread should load");
        assert_eq!(loaded.messages.len(), 1, "shrinking save trims rows");
        assert_eq!(message_row_count(&database, &thread_id), 1);
    }

    /// zed-kask: D28 — with the lazy migration deleted, a format-0 row (a
    /// blob the backfill skipped, or a database the backfill has not
    /// reached) fails loudly on load instead of silently misassembling as
    /// an empty metadata shell.
    #[gpui::test]
    async fn test_legacy_format_fails_loudly_on_load(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("legacy-load");
        insert_legacy_blob(&database, &thread_id, "Legacy", 2);

        let error = database
            .load_thread(thread_id.clone())
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("format"),
            "a legacy format-0 row must fail loudly naming the format, got: {error}"
        );
        assert_eq!(
            thread_format(&database, &thread_id),
            0,
            "the row is untouched by the failed load"
        );
    }

    /// zed-kask: D28 — the startup backfill converges legacy threads
    /// nothing will ever open: a format-0 blob is converted to rows plus
    /// a metadata-only blob without any load_thread call, and the thread
    /// still opens afterwards.
    #[gpui::test]
    async fn test_backfill_converts_legacy_threads_without_opening(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("backfill");
        insert_legacy_blob(&database, &thread_id, "Backfill", 2);

        let (converted, failed) = database.backfill_legacy_threads().await.unwrap();
        assert_eq!((converted, failed), (1, 0));
        assert_eq!(thread_format(&database, &thread_id), 2, "converted");
        assert_eq!(message_row_count(&database, &thread_id), 2);

        // The blob is now metadata-only (an empty messages list).
        {
            let connection = database.connection.lock();
            let mut select = connection
                .select_bound::<Arc<str>, (DataType, Vec<u8>)>(
                    "SELECT data_type, data FROM threads WHERE id = ? LIMIT 1",
                )
                .unwrap();
            let (data_type, data) = select(thread_id.0.clone())
                .unwrap()
                .into_iter()
                .next()
                .unwrap();
            let metadata = ThreadsDatabase::deserialize_thread(data_type, data).unwrap();
            assert!(
                metadata.messages.is_empty(),
                "the backfilled blob is metadata-only"
            );
        }

        // The thread still opens through the per-message read path.
        let loaded = database
            .load_thread(thread_id.clone())
            .await
            .unwrap()
            .expect("backfilled thread should load");
        assert_eq!(loaded.messages.len(), 2);
        assert_eq!(loaded.title.as_ref(), "Backfill");
    }

    /// zed-kask: D28 — the backfill is idempotent and resumable: a second
    /// run is a no-op (the walk selects only format-0 rows), so an
    /// interrupted backfill resumes cleanly on the next start.
    #[gpui::test]
    async fn test_backfill_is_idempotent(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let first = session_id("backfill-a");
        let second = session_id("backfill-b");
        insert_legacy_blob(&database, &first, "First", 2);
        insert_legacy_blob(&database, &second, "Second", 3);

        let (converted, failed) = database.backfill_legacy_threads().await.unwrap();
        assert_eq!((converted, failed), (2, 0));
        assert_eq!(thread_format(&database, &first), 2);
        assert_eq!(thread_format(&database, &second), 2);
        assert_eq!(message_row_count(&database, &first), 2);
        assert_eq!(message_row_count(&database, &second), 3);

        // Second run: nothing left to convert, nothing duplicated.
        let (converted, failed) = database.backfill_legacy_threads().await.unwrap();
        assert_eq!((converted, failed), (0, 0));
        assert_eq!(message_row_count(&database, &first), 2);
        assert_eq!(message_row_count(&database, &second), 3);
    }

    /// zed-kask: D28 — an unparseable legacy blob is skipped, not fatal:
    /// it stays format 0 (and fails loudly on open at the format guard)
    /// while the rest of the walk converts.
    #[gpui::test]
    async fn test_backfill_skips_unparseable_blobs(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let good = session_id("backfill-good");
        insert_legacy_blob(&database, &good, "Good", 2);
        let corrupt = session_id("backfill-corrupt");
        insert_legacy_row(
            &database,
            &corrupt,
            "Corrupt",
            "2024-01-01T00:00:00+00:00".to_string(),
            b"not a zstd stream".to_vec(),
        );

        let (converted, failed) = database.backfill_legacy_threads().await.unwrap();
        assert_eq!((converted, failed), (1, 1));
        assert_eq!(
            thread_format(&database, &good),
            2,
            "the good thread converted"
        );
        assert_eq!(
            thread_format(&database, &corrupt),
            0,
            "the corrupt thread stays format 0 for the loud open failure"
        );
        assert!(
            database.load_thread(corrupt.clone()).await.is_err(),
            "the corrupt blob still fails on open, loudly at the format guard"
        );
    }

    #[gpui::test]
    async fn test_message_row_gap_fails_loudly(cx: &mut TestAppContext) {
        // A gap in the row indexes is corruption (saves are transactional,
        // so they cannot produce one); the load must fail loudly rather
        // than silently misassemble the thread.
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("gap");
        let mut thread = make_thread("Gap", Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap());
        thread.messages = resume_messages(3);
        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();

        {
            let connection = database.connection.lock();
            let mut delete_middle = connection
                .exec_bound::<(Arc<str>, i64)>(
                    "DELETE FROM thread_messages WHERE thread_id = ? AND ix = ?",
                )
                .unwrap();
            delete_middle((thread_id.0.clone(), 1)).unwrap();
        }

        let error = database
            .load_thread(thread_id.clone())
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("message row gap"),
            "a row gap must fail loudly, got: {error}"
        );
    }

    #[gpui::test]
    async fn test_delete_thread_removes_message_rows(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("delete-rows");
        let mut thread = make_thread("Delete", Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap());
        thread.messages = resume_messages(2);
        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();
        assert_eq!(message_row_count(&database, &thread_id), 2);

        database.delete_thread(thread_id.clone()).await.unwrap();

        assert_eq!(
            message_row_count(&database, &thread_id),
            0,
            "message rows go with their thread"
        );
    }

    #[gpui::test]
    async fn test_deleted_thread_rejects_late_save(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("deleted-late-save");
        let thread = make_thread(
            "Deleted",
            Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap(),
        );
        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();
        database.delete_thread(thread_id.clone()).await.unwrap();

        let error = database
            .save_thread(
                thread_id.clone(),
                make_thread(
                    "Late save",
                    Utc.with_ymd_and_hms(2024, 2, 2, 0, 0, 0).unwrap(),
                ),
                PathList::default(),
            )
            .await
            .unwrap_err();

        assert!(
            error.to_string().contains("deleted"),
            "a late save must name the deletion fence, got: {error}"
        );
        assert_eq!(thread_format(&database, &thread_id), -1);
        assert!(database.load_thread(thread_id).await.unwrap().is_none());
    }

    #[gpui::test]
    async fn test_delete_threads_fences_every_session(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let first = session_id("bulk-delete-first");
        let second = session_id("bulk-delete-second");
        for id in [&first, &second] {
            database
                .save_thread(
                    id.clone(),
                    make_thread(
                        "Bulk delete",
                        Utc.with_ymd_and_hms(2024, 2, 1, 0, 0, 0).unwrap(),
                    ),
                    PathList::default(),
                )
                .await
                .unwrap();
        }

        database.delete_threads().await.unwrap();

        let deleted = database.deleted_thread_ids().await.unwrap();
        assert!(deleted.contains(&first), "first deletion was not fenced");
        assert!(deleted.contains(&second), "second deletion was not fenced");
        for id in [first, second] {
            let result = database
                .save_thread(
                    id.clone(),
                    make_thread(
                        "Late bulk save",
                        Utc.with_ymd_and_hms(2024, 2, 2, 0, 0, 0).unwrap(),
                    ),
                    PathList::default(),
                )
                .await;
            assert!(result.is_err(), "late save recreated {id:?}");
        }
    }

    #[test]
    fn test_subagent_context_defaults_to_none() {
        let json = r#"{
            "title": "Old Thread",
            "messages": [],
            "updated_at": "2024-01-01T00:00:00Z",
            "agent_id": "Zed Agent"
        }"#;

        let db_thread: DbThread = serde_json::from_str(json).expect("Failed to deserialize");

        assert!(
            db_thread.subagent_context.is_none(),
            "Legacy threads without subagent_context should default to None"
        );
    }

    #[test]
    fn test_draft_prompt_defaults_to_none() {
        let json = r#"{
            "title": "Old Thread",
            "messages": [],
            "updated_at": "2024-01-01T00:00:00Z",
            "agent_id": "Zed Agent"
        }"#;

        let db_thread: DbThread = serde_json::from_str(json).expect("Failed to deserialize");

        assert!(
            db_thread.draft_prompt.is_none(),
            "Legacy threads without draft_prompt field should default to None"
        );
    }

    #[test]
    fn test_missing_agent_id_fails_loudly() {
        // S5/D2/D6: the operator ruled no backward compatibility, so a
        // pre-S5 blob without an intrinsic identity is abandoned rather
        // than defaulted.
        let json = r#"{
            "title": "Pre-S5 Thread",
            "messages": [],
            "updated_at": "2024-01-01T00:00:00Z"
        }"#;

        let result: Result<DbThread, _> = serde_json::from_str(json);
        assert!(
            result.is_err(),
            "pre-S5 threads without agent_id must be abandoned, not defaulted"
        );
    }

    #[gpui::test]
    async fn test_draft_prompt_preserves_legacy_and_v2_content(cx: &mut TestAppContext) {
        let legacy_draft = serde_json::to_value(vec![
            acp::ContentBlock::Text(acp::TextContent::new("legacy draft")),
            acp::ContentBlock::ResourceLink(acp::ResourceLink::new("file", "file:///a.md")),
        ])
        .expect("serialize v1 draft");
        let mut thread: DbThread = serde_json::from_value(serde_json::json!({
            "title": "Draft Thread",
            "messages": [],
            "updated_at": "2024-01-01T00:00:00Z",
            "agent_id": "Zed Agent",
            "draft_prompt": legacy_draft,
        }))
        .expect("decode legacy thread with v2 draft blocks");
        assert_eq!(
            serde_json::to_value(&thread.draft_prompt).expect("serialize decoded draft"),
            legacy_draft
        );

        let extension = serde_json::json!({
            "type": "_draft_card",
            "payload": {"items": [1, {"enabled": true}], "optional": null},
            "_meta": {"source": "draft", "nested": {"version": 2}},
        });
        let extension_block: acp_v2::ContentBlock =
            serde_json::from_value(extension.clone()).expect("decode v2-only draft block");
        assert!(matches!(extension_block, acp_v2::ContentBlock::Other(_)));
        thread
            .draft_prompt
            .as_mut()
            .expect("legacy draft exists")
            .push(extension_block);
        let mut expected = legacy_draft.as_array().expect("draft is an array").clone();
        expected.push(extension);

        let database = ThreadsDatabase::new(cx.executor()).expect("create database");
        let thread_id = session_id("draft-thread");
        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .expect("save mixed-version draft");
        let restored = database
            .load_thread(thread_id)
            .await
            .expect("load draft")
            .expect("saved thread exists");
        assert_eq!(
            serde_json::to_value(restored.draft_prompt).expect("serialize restored draft"),
            serde_json::Value::Array(expected)
        );
    }

    #[test]
    fn test_sandboxed_terminal_temp_dir_defaults_to_none() {
        let json = r#"{
            "title": "Old Thread",
            "messages": [],
            "updated_at": "2024-01-01T00:00:00Z",
            "agent_id": "Zed Agent"
        }"#;

        let db_thread: DbThread = serde_json::from_str(json).expect("Failed to deserialize");

        assert!(
            db_thread.sandboxed_terminal_temp_dir.is_none(),
            "Legacy threads without sandboxed_terminal_temp_dir should default to None"
        );
    }

    #[test]
    fn test_sandbox_grants_default_when_absent() {
        let json = r#"{
            "title": "Old Thread",
            "messages": [],
            "updated_at": "2024-01-01T00:00:00Z",
            "agent_id": "Zed Agent"
        }"#;

        let db_thread: DbThread = serde_json::from_str(json).expect("Failed to deserialize");

        assert_eq!(
            db_thread.sandbox_grants,
            DbSandboxGrants::default(),
            "Legacy threads without sandbox_grants should default to empty grants"
        );
    }

    #[gpui::test]
    async fn test_sandbox_grants_roundtrip_through_save_load(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("sandbox-grants-thread");
        let mut thread = make_thread(
            "Sandbox Grants Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        let grants = DbSandboxGrants {
            write_paths: vec![
                // A legacy bare-string grant (no resolved canonical) and a grant
                // carrying its resolved canonical, to exercise both forms of the
                // string-or-object round-trip.
                settings::GrantedWritePath::from_requested(PathBuf::from("/tmp/build")),
                settings::GrantedWritePath::resolved(
                    PathBuf::from("/tmp/link"),
                    PathBuf::from("/tmp/real"),
                ),
            ],
            network_hosts: vec!["github.com".to_string(), "*.npmjs.org".to_string()],
            network_any_host: false,
            allow_fs_write_all: false,
            unsandboxed: true,
            sandbox_fallback: true,
        };
        thread.sandbox_grants = grants.clone();

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();

        let loaded = database
            .load_thread(thread_id)
            .await
            .unwrap()
            .expect("thread should exist");
        assert_eq!(loaded.sandbox_grants, grants);
    }

    #[gpui::test]
    async fn test_sandboxed_terminal_temp_dir_roundtrips_through_save_load(
        cx: &mut TestAppContext,
    ) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("sandbox-temp-dir-thread");
        let temp_dir = tempfile::Builder::new()
            .prefix("zed-agent-terminal-test-")
            .tempdir()
            .unwrap()
            .keep();
        let mut thread = make_thread(
            "Sandbox Temp Dir Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        thread.sandboxed_terminal_temp_dir = Some(temp_dir.clone());

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();

        let loaded = database
            .load_thread(thread_id)
            .await
            .unwrap()
            .expect("thread should exist");
        assert_eq!(loaded.sandboxed_terminal_temp_dir, Some(temp_dir.clone()));
        std::fs::remove_dir_all(temp_dir).unwrap();
    }

    #[gpui::test]
    async fn test_delete_thread_removes_sandboxed_terminal_temp_dir(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let thread_id = session_id("sandbox-temp-dir-delete-thread");
        let temp_dir = tempfile::Builder::new()
            .prefix("zed-agent-terminal-test-")
            .tempdir()
            .unwrap()
            .keep();
        std::fs::write(temp_dir.join("sentinel"), b"content").unwrap();
        let mut thread = make_thread(
            "Sandbox Temp Dir Delete Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        thread.sandboxed_terminal_temp_dir = Some(temp_dir.clone());

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();
        database.delete_thread(thread_id).await.unwrap();

        assert!(!temp_dir.exists());
    }

    #[gpui::test]
    async fn test_delete_thread_deletes_subagent_threads(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let parent_id = session_id("parent-thread");
        let child_id = session_id("child-thread");
        let grandchild_id = session_id("grandchild-thread");
        let unrelated_id = session_id("unrelated-thread");

        let parent_thread = make_thread(
            "Parent Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );

        let mut child_thread = make_thread(
            "Child Subagent Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        child_thread.subagent_context = Some(crate::SubagentContext {
            parent_thread_id: parent_id.clone(),
            depth: 1,
            outcomes: Vec::new(),
            approved_delegation: None,
        });

        let mut grandchild_thread = make_thread(
            "Grandchild Subagent Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        grandchild_thread.subagent_context = Some(crate::SubagentContext {
            parent_thread_id: child_id.clone(),
            depth: 2,
            outcomes: Vec::new(),
            approved_delegation: None,
        });

        let unrelated_thread = make_thread(
            "Unrelated Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );

        for (id, thread) in [
            (parent_id.clone(), parent_thread),
            (child_id.clone(), child_thread),
            (grandchild_id.clone(), grandchild_thread),
            (unrelated_id.clone(), unrelated_thread),
        ] {
            database
                .save_thread(id, thread, PathList::default())
                .await
                .unwrap();
        }

        database.delete_thread(parent_id.clone()).await.unwrap();

        let remaining = database.list_threads().await.unwrap();
        let remaining_ids: Vec<_> = remaining.iter().map(|thread| thread.id.clone()).collect();
        assert_eq!(remaining_ids, vec![unrelated_id]);
    }

    #[gpui::test]
    async fn test_delete_thread_cascade_rolls_back_on_failure(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let parent_id = session_id("parent-thread");
        let child_id = session_id("child-thread");
        let grandchild_id = session_id("grandchild-thread");

        let parent = make_thread("Parent", Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap());
        let mut child = make_thread("Child", Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap());
        child.subagent_context = Some(crate::SubagentContext {
            parent_thread_id: parent_id.clone(),
            depth: 1,
            outcomes: Vec::new(),
            approved_delegation: None,
        });
        let mut grandchild = make_thread(
            "Grandchild",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        grandchild.subagent_context = Some(crate::SubagentContext {
            parent_thread_id: child_id.clone(),
            depth: 2,
            outcomes: Vec::new(),
            approved_delegation: None,
        });

        for (id, mut thread) in [
            (parent_id.clone(), parent),
            (child_id.clone(), child),
            (grandchild_id.clone(), grandchild),
        ] {
            thread.messages = resume_messages(1);
            database
                .save_thread(id, thread, PathList::default())
                .await
                .unwrap();
        }
        {
            let connection = database.connection.lock();
            connection
                .exec(
                    "CREATE TRIGGER fail_child_delete BEFORE DELETE ON threads \
                     WHEN OLD.id = 'child-thread' BEGIN \
                     SELECT RAISE(ABORT, 'forced child delete failure'); END",
                )
                .unwrap()()
            .unwrap();
        }

        let error = database.delete_thread(parent_id.clone()).await.unwrap_err();
        assert!(error.to_string().contains("forced child delete failure"));
        assert!(
            database
                .load_thread(parent_id.clone())
                .await
                .unwrap()
                .is_some(),
            "the parent delete must roll back"
        );
        assert_eq!(message_row_count(&database, &parent_id), 1);
        assert!(
            database
                .load_thread(child_id.clone())
                .await
                .unwrap()
                .is_some(),
            "the child must remain after the forced failure"
        );
        assert!(
            database
                .load_thread(grandchild_id.clone())
                .await
                .unwrap()
                .is_some(),
            "the grandchild must remain after the forced failure"
        );
        assert_eq!(message_row_count(&database, &child_id), 1);
        assert_eq!(message_row_count(&database, &grandchild_id), 1);
        assert_eq!(
            database
                .list_spawn_edges_for_parent(parent_id)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            database
                .list_spawn_edges_for_parent(child_id)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            database.deleted_thread_ids().await.unwrap().is_empty(),
            "rolled-back deletions must not leave fences"
        );
    }

    #[gpui::test]
    async fn test_subagent_context_roundtrips_through_save_load(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let parent_id = session_id("parent-thread");
        let child_id = session_id("child-thread");

        let mut child_thread = make_thread(
            "Subagent Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        child_thread.subagent_context = Some(crate::SubagentContext {
            parent_thread_id: parent_id.clone(),
            depth: 2,
            outcomes: Vec::new(),
            approved_delegation: Some(approved_delegation_fixture()),
        });

        database
            .save_thread(child_id.clone(), child_thread, PathList::default())
            .await
            .unwrap();

        let loaded = database
            .load_thread(child_id)
            .await
            .unwrap()
            .expect("thread should exist");

        let context = loaded
            .subagent_context
            .expect("subagent_context should be restored");
        assert_eq!(context.parent_thread_id, parent_id);
        assert_eq!(context.depth, 2);
        let approved = context
            .approved_delegation
            .as_ref()
            .expect("approved delegation should be restored");
        approved.validate().expect("restored bundle validates");
        assert_eq!(approved.approvals.len(), 2);
    }

    #[gpui::test]
    async fn test_non_subagent_thread_has_no_subagent_context(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let thread_id = session_id("regular-thread");
        let thread = make_thread(
            "Regular Thread",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();

        let loaded = database
            .load_thread(thread_id)
            .await
            .unwrap()
            .expect("thread should exist");

        assert!(
            loaded.subagent_context.is_none(),
            "Regular threads should have no subagent_context"
        );
    }

    #[gpui::test]
    async fn test_folder_paths_roundtrip(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let thread_id = session_id("folder-thread");
        let thread = make_thread(
            "Folder Thread",
            Utc.with_ymd_and_hms(2024, 6, 15, 12, 0, 0).unwrap(),
        );

        let folder_paths = PathList::new(&[
            std::path::PathBuf::from("/home/user/project-a"),
            std::path::PathBuf::from("/home/user/project-b"),
        ]);

        database
            .save_thread(thread_id.clone(), thread, folder_paths.clone())
            .await
            .unwrap();

        let threads = database.list_threads().await.unwrap();
        assert_eq!(threads.len(), 1);
    }

    #[gpui::test]
    async fn test_folder_paths_empty_when_not_set(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let thread_id = session_id("no-folder-thread");
        let thread = make_thread(
            "No Folder Thread",
            Utc.with_ymd_and_hms(2024, 6, 15, 12, 0, 0).unwrap(),
        );

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();

        let threads = database.list_threads().await.unwrap();
        assert_eq!(threads.len(), 1);
    }

    #[test]
    fn test_scroll_position_defaults_to_none() {
        let json = r#"{
            "title": "Old Thread",
            "messages": [],
            "updated_at": "2024-01-01T00:00:00Z",
            "agent_id": "Zed Agent"
        }"#;

        let db_thread: DbThread = serde_json::from_str(json).expect("Failed to deserialize");

        assert!(
            db_thread.ui_scroll_position.is_none(),
            "Legacy threads without scroll_position field should default to None"
        );
    }

    #[gpui::test]
    async fn test_scroll_position_roundtrips_through_save_load(cx: &mut TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();

        let thread_id = session_id("thread-with-scroll");

        let mut thread = make_thread(
            "Thread With Scroll",
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
        );
        thread.ui_scroll_position = Some(SerializedScrollPosition {
            item_ix: 42,
            offset_in_item: 13.5,
        });

        database
            .save_thread(thread_id.clone(), thread, PathList::default())
            .await
            .unwrap();

        let loaded = database
            .load_thread(thread_id)
            .await
            .unwrap()
            .expect("thread should exist");

        let scroll = loaded
            .ui_scroll_position
            .expect("scroll_position should be restored");
        assert_eq!(scroll.item_ix, 42);
        assert!((scroll.offset_in_item - 13.5).abs() < f32::EPSILON);
    }

    // zed-kask: D28 — pins the canonical archived-threads DB path.
    // Tests the accessor through a scoped test-thread override. Production
    // continues to use the ProcessGlobal composition-root hook. This does not
    // construct a `ThreadsDatabase`: test builds deliberately use isolated
    // in-memory connections while production requires the wired path.
    #[test]
    fn test_threads_db_override_hook_round_trips() {
        let baseline = crate::threads_db_path_override();
        let sentinel = std::path::PathBuf::from("/tmp/kask-test-threads.db");
        {
            let _override = crate::scoped_threads_db_path_override_for_test(sentinel.clone());
            assert_eq!(
                crate::threads_db_path_override(),
                Some(sentinel),
                "the current test thread must observe its path override"
            );
        }
        assert_eq!(
            crate::threads_db_path_override(),
            baseline,
            "dropping the scoped override must restore prior state"
        );
    }

    /// zed-kask: D28 — a failed COMMIT rolls its transaction back so the
    /// shared connection stays reusable. Before the fix, a COMMIT failure
    /// (the observed SQLITE_BUSY on 2026-10-19) propagated without rolling
    /// back, leaving the transaction OPEN on the connection — every later
    /// BEGIN failed with "cannot start a transaction within a transaction"
    /// (370+ consecutive save failures, permanent until restart). The pin
    /// forces the COMMIT failure deterministically with a DEFERRABLE
    /// INITIALLY DEFERRED foreign-key violation: the unit's INSERT succeeds
    /// (deferred check), and the violation fires at COMMIT — exactly the
    /// commit-failure arm `rollback` was missing.
    #[gpui::test]
    async fn test_commit_failure_rolls_back_and_leaves_connection_reusable(
        cx: &mut TestAppContext,
    ) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let connection = database.connection.lock();
        connection.exec("PRAGMA foreign_keys = ON;").unwrap()().unwrap();
        connection
            .exec(indoc! {"
            CREATE TABLE commit_pin_parent (id INTEGER PRIMARY KEY);
            CREATE TABLE commit_pin_child (
                id INTEGER PRIMARY KEY,
                parent_id INTEGER NOT NULL REFERENCES commit_pin_parent(id)
                DEFERRABLE INITIALLY DEFERRED
            );
        "})
            .unwrap()()
        .unwrap();

        // The unit succeeds (the FK check is deferred); COMMIT fails on the
        // dangling reference — the commit-failure arm.
        let insert_violating_child = || {
            let mut insert = connection
                .exec_bound::<i64>("INSERT INTO commit_pin_child (id, parent_id) VALUES (1, ?1)")
                .unwrap();
            insert(99)
        };
        let error = ThreadsDatabase::in_transaction(
            &connection,
            "commit-failure pin",
            insert_violating_child,
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").to_lowercase().contains("foreign key"),
            "the pin must fail at COMMIT on the deferred FK, got: {error:#}"
        );

        // The pin: a subsequent transaction on the same shared connection
        // must succeed. Pre-fix behavior: "cannot start a transaction within
        // a transaction".
        ThreadsDatabase::in_transaction(&connection, "post-failure reuse", || {
            let mut insert = connection
                .exec_bound::<i64>("INSERT INTO commit_pin_parent (id) VALUES (?1)")
                .unwrap();
            insert(1)?;
            Ok(())
        })
        .expect("the connection must stay reusable after a failed COMMIT");
        let mut select = connection
            .select_bound::<(), i64>("SELECT COUNT(*) FROM commit_pin_parent")
            .unwrap();
        assert_eq!(
            select(()).unwrap().first().copied(),
            Some(1),
            "the reuse transaction committed"
        );
    }

    /// zed-kask: D28 — the file-backed open path puts the threads database in
    /// WAL journal mode (a temp file, exercising the real production helper).
    #[test]
    fn test_file_backed_open_uses_wal_journal_mode() {
        let temp = tempfile::Builder::new()
            .prefix("zed-agent-threads-wal-")
            .tempdir()
            .unwrap();
        let path = temp.path().join("threads.db");
        let connection = ThreadsDatabase::open_threads_file_connection(&path).unwrap();
        let mut select = connection
            .select_bound::<(), String>("PRAGMA journal_mode;")
            .unwrap();
        let mode = select(()).unwrap().into_iter().next().unwrap();
        assert_eq!(mode, "wal", "the production open path must set WAL");
    }

    /// zed-kask: C4 — durable parent->child subagent spawn edges persist via
    /// `record_spawn_edge` / `save_thread`, transition status cleanly, and
    /// cascade when the parent thread is deleted.
    #[gpui::test]
    async fn test_spawn_edges_round_trip_and_cascade_on_delete(cx: &mut TestAppContext) {
        let parent_id = acp_v2::SessionId::new("parent-thread");
        let child_id = acp_v2::SessionId::new("child-thread");
        let t0 = Utc.with_ymd_and_hms(2026, 11, 18, 12, 0, 0).unwrap();
        let t1 = Utc.with_ymd_and_hms(2026, 11, 18, 12, 5, 0).unwrap();

        let db = ThreadsDatabase::new(cx.background_executor.clone()).unwrap();
        db.save_thread(
            parent_id.clone(),
            make_thread("Parent", t0),
            PathList::default(),
        )
        .await
        .unwrap();
        db.record_spawn_edge(ThreadSpawnEdge {
            parent_thread_id: parent_id.clone(),
            child_thread_id: child_id.clone(),
            status: ThreadSpawnEdgeStatus::Active,
            depth: 1,
            delegation_digest: Some("sha256:delegation-abc".to_string()),
            created_at: t0,
            updated_at: t0,
        })
        .await
        .unwrap();
        db.update_spawn_edge_status(
            parent_id.clone(),
            child_id.clone(),
            ThreadSpawnEdgeStatus::Completed,
            t1,
        )
        .await
        .unwrap();

        let edges = db
            .list_spawn_edges_for_parent(parent_id.clone())
            .await
            .unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].parent_thread_id, parent_id);
        assert_eq!(edges[0].child_thread_id, child_id);
        assert_eq!(edges[0].status, ThreadSpawnEdgeStatus::Completed);
        assert_eq!(edges[0].depth, 1);
        assert_eq!(
            edges[0].delegation_digest.as_deref(),
            Some("sha256:delegation-abc")
        );
        assert_eq!(edges[0].created_at, t0);
        assert_eq!(edges[0].updated_at, t1);

        // Deleting parent cascades spawn edges cleanly.
        db.delete_thread(parent_id.clone()).await.unwrap();
        let after_delete = db.list_spawn_edges_for_parent(parent_id).await.unwrap();
        assert!(after_delete.is_empty());
    }
}
