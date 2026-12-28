//! Inference IPC protocol — shared types for the MCP inference bridge.
//!
//! When zed-kask launches MCP server child processes, it passes a Unix socket
//! path via the `HKASK_INFERENCE_SOCKET` env var. The MCP server connects to
//! this socket and sends inference requests as JSON-RPC messages. Zed handles
//! the requests using its own `LanguageModelRegistry` (with guard, and
//! zed's configured API keys), eliminating the need for MCP servers to have
//! their own API keys.
//!
//! ## Protocol
//!
//! Each request is a single JSON object on one line (newline-delimited JSON):
//!
//! ```json
//! {"id": 1, "method": "generate", "params": {"prompt": "...", "parameters": {...}}}
//! ```
//!
//! The response is also a single JSON object on one line:
//!
//! ```json
//! {"id": 1, "result": {"text": "...", "model": "...", "usage": {...}}}
//! ```
//!
//! or on error:
//!
//! ```json
//! {"id": 1, "error": {"code": "Generation", "message": "..."}}
//! ```
//!
//! ## Methods
//!
//! - `generate` — single prompt → result
//! - `generate_with_model` — prompt + model override → result
//! - `generate_with_messages` — message array → result
//! - `generate_vision` — prompt + images → result
//! - `embed` — model + texts → embedding vectors (OpenAI-compatible `/embeddings`)
//! - `list_models` — list available models from zed's `LanguageModelRegistry`
//! - `create_worktree_thread` — create a sibling agent thread in a new git
//!   worktree workspace on the zed side (`kanban_task_spawn`'s delegation
//!   path). The child carries an opaque parent-issued grant token and a
//!   request allowlist; dispatch intersects them. Default is deny. Tokens are
//!   per server, not PID-bound or OS isolation against arbitrary same-UID code.
//! - `sign_nostr_note` — sign one untagged kind 1 Nostr note with the
//!   operator's key, in the editor (D106). The child carries the same opaque
//!   grant token; the grant must name `host/sign_nostr_note`. The editor
//!   reads `kask.nostr.autopublish` and, when it is off, shows the note and
//!   waits for the operator before any key is read. The key never crosses
//!   the wire in either direction.
//!
//! Streaming methods (`generate_stream*`) are not supported over IPC — the
//! IPC bridge collects the stream server-side and returns a single result.
//! This matches the existing `LanguageModelInferencePort` pattern.

use serde::{Deserialize, Serialize};

use hkask_types::{
    ChatMessage, ChatToolDefinition, InferenceError, InferenceResult, LLMParameters,
};

/// Environment variable name for the Unix socket path.
pub const INFERENCE_SOCKET_ENV: &str = "HKASK_INFERENCE_SOCKET";

/// Maximum bytes for one newline-delimited IPC frame, on both the client
/// read path and the server `CappedReader`. Requests carry base64-encoded
/// images and multi-message transcripts (CWE-400 cap). This is a
/// cross-process protocol invariant: both sides must agree or one rejects
/// frames the other legitimately sends.
pub const MAX_IPC_LINE_BYTES: u64 = 16 * 1024 * 1024;

/// Error string the server returns when a frame exceeds `MAX_IPC_LINE_BYTES`.
pub const LINE_TOO_LONG: &str = "IPC line exceeds MAX_IPC_LINE_BYTES";
/// Opaque parent-owned delegated-tool grant, scoped to a launched MCP child.
pub const TOOL_GRANT_ENV: &str = "HKASK_TOOL_GRANT";

/// The host effect a grant must name for `InferenceMethod::SignNostrNote`
/// to be admitted. Set per child in `kask.mcp.delegated_tools`; default
/// settings grant it to no server.
pub const NOSTR_SIGN_GRANT: &str = "host/sign_nostr_note";

/// The host effect a grant must name for `InferenceMethod::WalletToolCall`
/// to be admitted (D110). The editor owns the seed and SQLCipher passphrase;
/// the child never receives either.
pub const WALLET_DB_UNLOCK_GRANT: &str = "host/wallet_db_unlock";

/// The host effect a grant must name for `InferenceMethod::WalletSpendApprove`
/// to be admitted (D110). Every value-moving spend requires native GPUI modal
/// approval; there is no autopublish bypass.
pub const WALLET_SPEND_APPROVE_GRANT: &str = "host/wallet_spend_approve";

/// Separate host effect for signing Nostr zap requests (`kind: 9734`) and
/// nutzaps (`kind: 9321`) (D110). Distinct from [`NOSTR_SIGN_GRANT`] so
/// `kask.nostr.autopublish` can never apply to zaps.
pub const NOSTR_ZAP_SIGN_GRANT: &str = "host/sign_nostr_zap";

/// Environment variable name for the admission-to-completion timeout in seconds.
///
/// The zed process publishes its configured `inference_timeout_secs`
/// (the deadline the server-side `LanguageModelInferencePort` enforces on
/// queue wait, model resolution, stream establishment and drain) so IPC clients can set
/// their read deadline to `server_timeout + grace` instead of inventing an
/// independent (and shorter) one. Without this, a slow-but-alive provider
/// whose total request lifetime exceeds the client's read timeout produces a
/// storm of `BrokenPipe` warnings: the client gives up first, closes its
/// socket, and the server's later response write hits EPIPE. With this, the
/// client strictly outlasts the server, so a timed-out inference produces one
/// timeout (the server's), not two contradictory warnings.
///
/// Clients that cannot read this var (or find it empty) fall back to a
/// conservative default — never to zero.
pub const INFERENCE_TIMEOUT_ENV: &str = "HKASK_INFERENCE_TIMEOUT_SECS";

/// A request from the MCP server to the zed inference bridge.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceRequest {
    /// Correlation ID — matches the response to the request.
    pub id: u64,
    /// The method to call.
    pub method: InferenceMethod,
    /// Method parameters.
    pub params: InferenceParams,
}

/// The inference method to invoke.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InferenceMethod {
    Generate,
    GenerateWithModel,
    GenerateWithMessages,
    GenerateVision,
    /// Generate embeddings for a batch of texts. Uses `embed_model` and
    /// `embed_texts` from `InferenceParams`. The result is returned as
    /// `InferenceOutcome::Embeddings`.
    Embed,
    /// List available models from zed's `LanguageModelRegistry`.
    /// The result is returned as `InferenceOutcome::ModelList`.
    ListModels,
    /// Create a sibling agent thread in a new git worktree workspace. Uses
    /// `worktree_prompt`, `worktree_title`, `worktree_name`, `worktree_base_ref`
    /// from `InferenceParams`. The result is returned as
    /// `InferenceOutcome::WorktreeThread`. Used by `kanban_task_spawn` to
    /// isolate spawned agents in a separate worktree (P1: worktree/terminal
    /// model).
    CreateWorktreeThread,

    /// Rerank documents against a query with a dedicated reranker via the
    /// provider's rerank endpoint (OpenRouter `/api/v1/rerank`). Uses
    /// `rerank_model`, `rerank_query`, `rerank_documents` from
    /// `InferenceParams`. The zed side holds the API key and calls the
    /// provider directly — the MCP server never sees the credential. The
    /// result is returned as `InferenceOutcome::RerankScores`.
    Rerank,

    /// Ask a decision model (a System One model served over the provider's
    /// Decisions API — e.g. OpenRouter `/api/alpha/decisions`,
    /// `typesafe/jev-1.14`) typed questions about a state: state in, typed
    /// answers with calibrated per-level probabilities out — never text.
    /// Uses `decision_model`, `decision_state`, `decision_questions` from
    /// `InferenceParams`. The zed side holds the API key and calls the
    /// provider directly — the MCP server never sees the credential. The
    /// result is returned as `InferenceOutcome::DecisionAnswers`.
    Decision,

    /// Sign one kind 1 Nostr note (untagged, or carrying validated NIP-92
    /// `imeta` media tags in `nostr_imeta`) with the operator's key, in the
    /// editor. Uses `nostr_content`, `nostr_created_at`, `nostr_relays` and
    /// `nostr_imeta` from `InferenceParams` and the grant in `tool_grant`,
    /// which must name [`NOSTR_SIGN_GRANT`]. The editor applies
    /// `kask.nostr.autopublish`: off, it shows the note, attachments, signing
    /// identity and relays and signs only when the operator approves; on, it
    /// signs. The result is returned as `InferenceOutcome::NostrSignedEvent`.
    /// The key is read, decrypted and used on the zed side only.
    SignNostrNote,

    /// Sign a short-lived BUD-11 `kind: 24242` Blossom upload authorization
    /// token in the editor before any media bytes leave the machine. Uses
    /// `nostr_created_at`, `blossom_expiration`, `blossom_server_domains`,
    /// `nostr_relays` (the target Blossom server URLs shown in the prompt),
    /// and `blossom_blobs` from `InferenceParams`, gated by [`NOSTR_SIGN_GRANT`]
    /// and `kask.nostr.autopublish`. Returns `InferenceOutcome::NostrSignedEvent`.
    SignBlossomUpload,

    /// Sign a NIP-57 `kind: 9734` zap request in the editor (D110 Phase 4).
    /// Gated strictly by [`NOSTR_ZAP_SIGN_GRANT`]; never bypassed by
    /// `kask.nostr.autopublish`. Returns `InferenceOutcome::NostrSignedEvent`.
    SignNostrZapRequest,

    /// Sign a NIP-61 `kind: 9321` nutzap event in the editor (D110 Phase 4).
    /// Gated strictly by [`NOSTR_ZAP_SIGN_GRANT`]; never bypassed by
    /// `kask.nostr.autopublish`. Returns `InferenceOutcome::NostrSignedEvent`.
    SignNostrNutzap,

    /// Sign a NIP-25 `kind: 7` reaction (<https://nostr-nips.com/nip-25>).
    /// Gated by [`NOSTR_SIGN_GRANT`]. Returns `InferenceOutcome::NostrSignedEvent`.
    SignNostrReaction,

    /// Sign a NIP-09 `kind: 5` event deletion request (<https://nostr-nips.com/nip-09>).
    /// Gated by [`NOSTR_SIGN_GRANT`] and always requires native operator confirmation.
    SignNostrDeletion,

    /// Sign a NIP-10 (`kind: 1`, <https://nostr-nips.com/nip-10>) or NIP-22
    /// (`kind: 1111`, <https://nostr-nips.com/nip-22>) reply/comment.
    /// Gated by [`NOSTR_SIGN_GRANT`]. Returns `InferenceOutcome::NostrSignedEvent`.
    SignNostrReply,

    /// Sign a NIP-18 repost (`kind: 6` or `kind: 16`, <https://nostr-nips.com/nip-18>).
    /// Gated by [`NOSTR_SIGN_GRANT`]. Returns `InferenceOutcome::NostrSignedEvent`.
    SignNostrRepost,

    /// Sign a NIP-02 `kind: 3` follow list (<https://nostr-nips.com/nip-02>).
    /// Gated by [`NOSTR_SIGN_GRANT`] and always requires native operator confirmation.
    SignNostrFollows,

    /// Sign a NIP-23 `kind: 30023` long-form Markdown article (<https://nostr-nips.com/nip-23>).
    /// Gated by [`NOSTR_SIGN_GRANT`] and always requires native operator confirmation.
    SignNostrArticle,

    /// Sign a NIP-01 `kind: 0` profile metadata event (<https://nostr-nips.com/nip-01>).
    /// Gated by [`NOSTR_SIGN_GRANT`] and always requires native operator confirmation.
    SignNostrProfile,

    /// Sign a NIP-84 `kind: 9802` highlight event (<https://nostr-nips.com/nip-84>).
    SignNostrHighlight,

    /// Sign a NIP-34 Git-on-Nostr event (`30617`, `30618`, `1617`-`1619`, or the
    /// optional `10317` Git service list).
    SignNostrGitNip34,

    /// Sign a NIP-100 Kanban-on-Nostr event (`kind: 30301` Board or `kind: 30302` Card).
    SignNostrKanban,

    /// Sign a WoN (Work on Nostr) event (Condition 39101, Offer 39102, Commit
    /// 4601, Submission 39103, Rubric Result 4602, or Escalation 4603).
    SignNostrWon,

    /// Sign a NIP-51 `kind: 10000` (mute) or `kind: 10003` (bookmark) list
    /// (<https://nostr-nips.com/nip-51>). Gated by [`NOSTR_SIGN_GRANT`] and
    /// always requires native operator confirmation.
    SignNostrList,

    /// Request mandatory native GPUI operator approval, cap validation, and
    /// budget reservation (plus optional editor-side NWC execution) for one
    /// bounded payment intent (D110). Uses `wallet_spend_request` from
    /// `InferenceParams`, gated by [`WALLET_SPEND_APPROVE_GRANT`]. Returns
    /// `InferenceOutcome::WalletSpendApproved`.
    WalletSpendApprove,

    /// Execute a non-spending NIP-47 NWC query (`get_balance`, `make_invoice`,
    /// `lookup_invoice`) editor-side using the keychain-held `wallet_nwc_uri`
    /// (D110 Phase 3). Uses `wallet_nwc_query` from `InferenceParams`, gated by
    /// [`WALLET_DB_UNLOCK_GRANT`]. Never moves funds; paying invoices requires
    /// `WalletSpendApprove`. Returns `InferenceOutcome::WalletNwcResult`.
    WalletNwcQuery,

    /// Execute one wallet tool against the editor-hosted wallet engine.
    /// Uses `wallet_tool_name` and `wallet_tool_args` from `InferenceParams`.
    /// Read-only wallet tools are gated by [`WALLET_DB_UNLOCK_GRANT`];
    /// spend-bearing tools additionally require [`WALLET_SPEND_APPROVE_GRANT`].
    /// The editor owns the seed and SQLCipher passphrase; the child never
    /// receives either.
    WalletToolCall,
}

/// Parameters for an inference request.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InferenceParams {
    pub prompt: Option<String>,
    pub messages: Option<Vec<ChatMessage>>,
    pub images: Option<Vec<String>>,
    pub parameters: LLMParameters,
    pub model_override: Option<String>,
    pub tools: Option<Vec<ChatToolDefinition>>,
    /// Embedding model string (provider-prefixed) for `InferenceMethod::Embed`.
    pub embed_model: Option<String>,
    /// Texts to embed for `InferenceMethod::Embed`.
    pub embed_texts: Option<Vec<String>>,
    /// Output width to request from MRL-capable embedding models (the
    /// OpenAI-compatible `dimensions` body field — e.g. Qwen3 Embedding's
    /// Matryoshka truncation). `None` lets the model emit its native width;
    /// callers whose vector stores are width-bound (sqlite-vec `float[N]`
    /// and `int8[N]` tables) must pass the store's width so returned vectors always fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed_dimensions: Option<u32>,

    /// Qualified `server/tool` names the spawned child may use. The zed side
    /// refuses any tool outside this list and the independent parent grant.
    /// CreateWorktreeThread requires this field; an empty list deliberately
    /// creates an inference-only child, never grant-all.
    #[serde(default)]
    pub tool_allowlist: Option<Vec<String>>,
    /// Opaque reference to a parent-owned grant; never a caller-defined permission set.
    pub tool_grant: Option<String>,
    /// Parent-set calling actor (`WebID::to_string()`) forwarded from MCP `_meta`
    /// so host approval brokers can resolve exact per-thread IFC state.
    #[serde(default)]
    pub calling_actor: Option<String>,
    // ── Worktree thread fields (for `InferenceMethod::CreateWorktreeThread`) ──
    /// The initial prompt for the new agent thread.
    #[serde(default)]
    pub worktree_prompt: Option<String>,
    /// A short title for the new thread, shown in the sidebar.
    #[serde(default)]
    pub worktree_title: Option<String>,
    /// Optional name for the new worktree directory. When omitted, the
    /// editor generates a random non-colliding name.
    #[serde(default)]
    pub worktree_name: Option<String>,
    /// Git ref (branch, tag, or commit) to base the new worktree on.
    /// Defaults to `HEAD`.
    #[serde(default)]
    pub worktree_base_ref: Option<String>,
    // ── Rerank fields (for `InferenceMethod::Rerank`) ──
    /// Rerank model string. Only `OpenRouter/`-prefixed models are
    /// rerank-eligible: rerank routes to the OpenRouter endpoint only
    /// (`hkask-inference/src/rerank.rs`); any other prefix degrades to
    /// heuristic rerank with the reason surfaced.
    #[serde(default)]
    pub rerank_model: Option<String>,
    /// The search query to rerank documents against.
    #[serde(default)]
    pub rerank_query: Option<String>,
    /// Documents to rerank — plain text per candidate.
    #[serde(default)]
    pub rerank_documents: Option<Vec<String>>,
    // ── Decision fields (for `InferenceMethod::Decision`) ──
    /// Decision model string (provider-prefixed; only `OpenRouter/`-prefixed
    /// models are decision-eligible — the Decisions API routes to the
    /// OpenRouter endpoint only, `hkask-inference/src/decisions.rs`).
    #[serde(default)]
    pub decision_model: Option<String>,
    /// The state to evaluate — the text (or JSON) the questions are about.
    #[serde(default)]
    pub decision_state: Option<String>,
    /// Typed score questions: an instruction plus ordered level
    /// descriptions per question (`criteria`); the provider answers with a
    /// probability distribution over those levels.
    #[serde(default)]
    pub decision_questions: Option<Vec<DecisionQuestion>>,
    // ── Nostr fields (for `InferenceMethod::SignNostrNote` / `SignBlossomUpload`) ──
    /// The note's text, as it will be published.
    #[serde(default)]
    pub nostr_content: Option<String>,
    /// The note's or auth token's `created_at`, seconds since the Unix epoch.
    #[serde(default)]
    pub nostr_created_at: Option<u64>,
    /// The relays (for `SignNostrNote`) or Blossom server URLs (for
    /// `SignBlossomUpload`) shown to the operator in the approval prompt.
    #[serde(default)]
    pub nostr_relays: Option<Vec<String>>,
    /// Optional NIP-92 `imeta` media attachments for `SignNostrNote`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nostr_imeta: Vec<crate::nostr_wire::NostrMediaAttachment>,
    /// Optional NIP-10 quote target (`q` + `p` tags) for `SignNostrNote`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_quote: Option<crate::nostr_wire::NostrQuoteWire>,
    /// Optional NIP-13 PoW difficulty (`1..=24` leading zero bits) for `SignNostrNote`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_pow_bits: Option<u8>,
    /// Optional decoupled hashtags (`t` tags, up to 16) for `SignNostrNote`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nostr_hashtags: Vec<String>,
    /// Expiration Unix timestamp for `SignBlossomUpload` (`BUD-11` `expiration` tag).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blossom_expiration: Option<u64>,
    /// Lowercase Blossom server `host` / `host:port` values for `BUD-11` `server` tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blossom_server_domains: Vec<String>,
    /// File summaries shown in the approval prompt and scoped into `BUD-11` `x` tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blossom_blobs: Vec<crate::nostr_wire::BlossomBlobSummary>,
    /// Bounded payment intent for `InferenceMethod::WalletSpendApprove` (D110).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallet_spend_request: Option<crate::wallet_wire::WalletSpendRequestWire>,
    /// Non-spending NWC query for `InferenceMethod::WalletNwcQuery` (D110 Phase 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallet_nwc_query: Option<crate::wallet_wire::WalletNwcOperationWire>,
    /// Wallet tool name for `InferenceMethod::WalletToolCall`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallet_tool_name: Option<String>,
    /// Wallet tool arguments for `InferenceMethod::WalletToolCall`. The
    /// editor revalidates them against the tool's typed parameter struct.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallet_tool_args: Option<serde_json::Value>,
    /// NIP-57 zap request payload for `InferenceMethod::SignNostrZapRequest` (D110 Phase 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_zap_request: Option<crate::nostr_wire::NostrZapRequestWire>,
    /// NIP-61 nutzap payload for `InferenceMethod::SignNostrNutzap` (D110 Phase 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_nutzap: Option<crate::nostr_wire::NostrNutzapWire>,
    /// NIP-25 reaction payload for `InferenceMethod::SignNostrReaction`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_reaction: Option<crate::nostr_wire::NostrReactionWire>,
    /// NIP-09 deletion request payload for `InferenceMethod::SignNostrDeletion`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_deletion: Option<crate::nostr_wire::NostrDeletionWire>,
    /// NIP-10/NIP-22 reply payload for `InferenceMethod::SignNostrReply`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_reply: Option<crate::nostr_wire::NostrReplyWire>,
    /// NIP-18 repost payload for `InferenceMethod::SignNostrRepost`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_repost: Option<crate::nostr_wire::NostrRepostWire>,
    /// NIP-02 follow list payload for `InferenceMethod::SignNostrFollows`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_follows: Option<crate::nostr_wire::NostrFollowsWire>,
    /// NIP-23 long-form article payload for `InferenceMethod::SignNostrArticle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_article: Option<crate::nostr_wire::NostrArticleWire>,
    /// NIP-01 `kind: 0` profile metadata payload for `InferenceMethod::SignNostrProfile`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_profile: Option<crate::nostr_wire::NostrProfileWire>,
    /// NIP-84 `kind: 9802` highlight payload for `InferenceMethod::SignNostrHighlight`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_highlight: Option<crate::nostr_wire::NostrHighlightWire>,
    /// NIP-34 Git-on-Nostr payload for `InferenceMethod::SignNostrGitNip34`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_git_nip34: Option<crate::nostr_wire::NostrGitNip34Wire>,
    /// NIP-100 Kanban (`30301`/`30302`) payload for `InferenceMethod::SignNostrKanban`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_kanban: Option<crate::nostr_wire::NostrKanbanNip100Wire>,
    /// WoN (`39101`/`39102`/`4601`/`39103`/`4602`/`4603`) payload for
    /// `InferenceMethod::SignNostrWon`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_won: Option<crate::nostr_wire::NostrWonWire>,
    /// NIP-51 bookmark/mute list payload for `InferenceMethod::SignNostrList`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_list: Option<crate::nostr_wire::NostrListWire>,
}

/// A response from the zed inference bridge to the MCP server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceResponse {
    /// Correlation ID — matches the request.
    pub id: u64,
    /// The result, or an error.
    #[serde(flatten)]
    pub outcome: InferenceOutcome,
}

/// The outcome of an inference request — either success or error.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum InferenceOutcome {
    /// Successful result.
    Result {
        #[serde(rename = "result")]
        result: InferenceResult,
    },
    /// Embedding vectors from `InferenceMethod::Embed`.
    Embeddings {
        #[serde(rename = "embeddings")]
        embeddings: Vec<Vec<f32>>,
        /// Exact model identity supplied by the embedding caller.
        requested_model: String,
        /// Exact model identity returned by the provider, when present.
        actual_model: Option<String>,
        /// Token usage the provider reported for the embedding call.
        usage: hkask_types::ports::InferenceUsage,
    },
    /// Model list from `InferenceMethod::ListModels`.
    ModelList {
        #[serde(rename = "models")]
        models: Vec<ModelListEntry>,
    },
    /// Create a sibling agent thread in a new git worktree workspace.
    WorktreeThread {
        #[serde(rename = "worktree_thread")]
        thread: WorktreeThreadInfo,
    },

    /// Rerank scores from `InferenceMethod::Rerank`. One entry per scored
    /// document, sorted by descending relevance by the provider.
    RerankScores {
        #[serde(rename = "rerank_scores")]
        scores: Vec<RerankScoreEntry>,
        /// Token usage the provider reported for the rerank call.
        usage: hkask_types::ports::InferenceUsage,
    },
    /// Typed answers from `InferenceMethod::Decision`. One entry per
    /// question the provider answered, keyed by the caller's question id.
    DecisionAnswers {
        #[serde(rename = "decision_answers")]
        answers: Vec<DecisionAnswer>,
        /// The exact model identity the provider served (the snapshot id,
        /// e.g. `typesafe/jev-1.14-20261014`).
        #[serde(rename = "decision_model")]
        model: String,
        /// Token usage the provider reported for the decision call.
        usage: hkask_types::ports::InferenceUsage,
    },
    /// The signed event from `InferenceMethod::SignNostrNote`: the NIP-01
    /// event object (`id`, `pubkey`, `created_at`, `kind`, `tags`,
    /// `content`, `sig`), verified before it was returned.
    NostrSignedEvent {
        #[serde(rename = "nostr_event")]
        event: serde_json::Value,
    },
    /// Editor-approved spend receipt from `InferenceMethod::WalletSpendApprove` (D110).
    WalletSpendApproved {
        #[serde(rename = "wallet_spend_approval")]
        approval: crate::wallet_wire::WalletSpendApprovalWire,
    },
    /// Outcome of a non-spending editor-side NWC query (`InferenceMethod::WalletNwcQuery`).
    WalletNwcResult {
        #[serde(rename = "wallet_nwc_result")]
        result: crate::wallet_wire::WalletNwcResultWire,
    },
    /// Outcome of an editor-hosted wallet tool call (`InferenceMethod::WalletToolCall`).
    WalletToolResult {
        #[serde(rename = "wallet_tool_result")]
        result: serde_json::Value,
    },
    /// Error from the inference port.
    Error {
        #[serde(rename = "error")]
        error: InferenceErrorPayload,
    },
}

pub use hkask_types::ports::{
    DecisionAnswer, DecisionLevelProbability, DecisionQuestion, RerankScoreEntry,
};

/// A model entry in a `ListModels` response — a serializable subset of
/// zed's `LanguageModel` trait surface, carrying the fields the corpus
/// server's `ModelInfo` needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelListEntry {
    /// Full model name with provider prefix (e.g. "openrouter/qwen/qwen3-embedding-8b").
    pub name: String,
    /// Provider id (e.g. "openrouter", "ollama").
    pub provider: String,
    /// Whether the model supports vision/multimodal input.
    pub supports_vision: bool,
}

/// Info about a worktree-backed agent thread created via
/// `InferenceMethod::CreateWorktreeThread`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorktreeThreadInfo {
    /// A human-readable confirmation message (e.g. "Worktree thread created").
    pub message: String,
}

/// Serializable form of `InferenceError`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceErrorPayload {
    /// The error kind as a string (matches `InferenceError` variant names).
    pub code: String,
    /// Human-readable error message.
    pub message: String,
    /// The provider's original HTTP status for `Api` errors, carried
    /// structurally so the client reconstructs
    /// `EmbeddingGenerationError::Api(status, _)` instead of re-parsing the
    /// message string. `None` for every other error kind and for status-less
    /// `Api`-coded payloads (`EmptyResponse`, `DimensionMismatch`) —
    /// absence, never a fabricated status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

impl From<InferenceError> for InferenceErrorPayload {
    fn from(e: InferenceError) -> Self {
        let (code, message) = match e {
            InferenceError::Overloaded(m) => ("Overloaded", m),
            InferenceError::Timeout(m) => ("Timeout", m),
            InferenceError::Connection(m) => ("Connection", m),
            InferenceError::Model(m) => ("Model", m),
            InferenceError::Generation(m) => ("Generation", m),
            InferenceError::InvalidArgument(m) => ("InvalidArgument", m),
            InferenceError::Json(m) => ("Json", m),
            InferenceError::CircuitOpen(m) => ("CircuitOpen", m),
            InferenceError::VisionUnsupported(m) => ("VisionUnsupported", m),
            InferenceError::NotConfigured(m) => ("NotConfigured", m),
            InferenceError::Auth(m) => ("Auth", m),
            InferenceError::Unknown { code, message } => {
                return Self {
                    code,
                    message,
                    status: None,
                };
            }
        };
        Self {
            code: code.to_string(),
            message,
            status: None,
        }
    }
}

impl From<InferenceErrorPayload> for InferenceError {
    fn from(e: InferenceErrorPayload) -> Self {
        match e.code.as_str() {
            "Overloaded" => InferenceError::Overloaded(e.message),
            "Timeout" => InferenceError::Timeout(e.message),
            "Connection" => InferenceError::Connection(e.message),
            "Model" => InferenceError::Model(e.message),
            "Generation" => InferenceError::Generation(e.message),
            "InvalidArgument" | "invalid_argument" => InferenceError::InvalidArgument(e.message),
            "Json" => InferenceError::Json(e.message),
            "CircuitOpen" => InferenceError::CircuitOpen(e.message),
            "VisionUnsupported" => InferenceError::VisionUnsupported(e.message),
            "NotConfigured" => InferenceError::NotConfigured(e.message),
            "Auth" | "PermissionDenied" | "permission_denied" => InferenceError::Auth(e.message),
            "Unavailable" | "unavailable" => InferenceError::Connection(e.message),
            "RateLimited" | "rate_limited" => InferenceError::Overloaded(e.message),
            "timeout" => InferenceError::Timeout(e.message),
            code => InferenceError::Unknown {
                code: code.to_string(),
                message: e.message,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        InferenceErrorPayload, InferenceMethod, InferenceOutcome, InferenceParams,
        InferenceRequest, InferenceResponse, NOSTR_SIGN_GRANT,
    };
    use hkask_types::InferenceError;

    /// expect: the sign method and its outcome survive the wire, the method
    /// is spelled `sign_nostr_note`, and a request from a client that knows
    /// nothing of the Nostr fields still parses (they default).
    #[test]
    fn sign_nostr_note_round_trips_and_its_fields_default() {
        let request = InferenceRequest {
            id: 7,
            method: InferenceMethod::SignNostrNote,
            params: InferenceParams {
                tool_grant: Some("token".into()),
                nostr_content: Some("hello".into()),
                nostr_created_at: Some(1_700_000_000),
                nostr_relays: Some(vec!["wss://relay.example".into()]),
                ..Default::default()
            },
        };
        let wire = serde_json::to_string(&request).expect("serializes");
        assert!(wire.contains(r#""method":"sign_nostr_note""#));
        let back: InferenceRequest = serde_json::from_str(&wire).expect("parses");
        assert!(matches!(back.method, InferenceMethod::SignNostrNote));
        assert_eq!(back.params.nostr_content.as_deref(), Some("hello"));
        assert_eq!(back.params.nostr_created_at, Some(1_700_000_000));

        // A client built before these fields existed sends none of them.
        let mut legacy_wire = serde_json::to_value(InferenceParams::default()).expect("serializes");
        let legacy_object = legacy_wire.as_object_mut().expect("an object");
        for field in ["nostr_content", "nostr_created_at", "nostr_relays"] {
            legacy_object.remove(field);
        }
        let legacy: InferenceParams =
            serde_json::from_value(legacy_wire).expect("old params parse");
        assert_eq!(legacy.nostr_content, None);
        assert_eq!(legacy.nostr_created_at, None);
        assert_eq!(legacy.nostr_relays, None);

        let response = InferenceResponse {
            id: 7,
            outcome: InferenceOutcome::NostrSignedEvent {
                event: serde_json::json!({"kind": 1, "content": "hello"}),
            },
        };
        let wire = serde_json::to_string(&response).expect("serializes");
        let back: InferenceResponse = serde_json::from_str(&wire).expect("parses");
        match back.outcome {
            InferenceOutcome::NostrSignedEvent { event } => assert_eq!(event["kind"], 1),
            other => panic!("wrong outcome: {other:?}"),
        }
        assert_eq!(NOSTR_SIGN_GRANT, "host/sign_nostr_note");
    }

    /// The `status` field is wire-optional: a payload from before the field
    /// existed still parses (absent → `None`), and `None` serializes without
    /// the field, so the old wire shape is preserved for non-Api errors.
    #[test]
    fn error_payload_status_is_wire_optional() {
        let legacy = serde_json::from_str::<InferenceErrorPayload>(
            r#"{"code":"Api","message":"rate limited"}"#,
        )
        .expect("legacy payload without status parses");
        assert_eq!(legacy.status, None);
        assert_eq!(legacy.code, "Api");

        let wire = serde_json::to_string(&InferenceErrorPayload {
            code: "Api".to_string(),
            message: "rate limited".to_string(),
            status: Some(429),
        })
        .expect("serializes");
        assert_eq!(
            wire,
            r#"{"code":"Api","message":"rate limited","status":429}"#
        );

        let wire = serde_json::to_string(&InferenceErrorPayload {
            code: "Json".to_string(),
            message: "malformed".to_string(),
            status: None,
        })
        .expect("serializes");
        assert_eq!(wire, r#"{"code":"Json","message":"malformed"}"#);
    }

    #[test]
    fn recovery_significant_codes_and_unknown_codes_survive_the_wire() {
        let invalid: InferenceError = InferenceErrorPayload {
            code: "InvalidArgument".into(),
            message: "bad request".into(),
            status: None,
        }
        .into();
        assert!(matches!(invalid, InferenceError::InvalidArgument(_)));
        assert_eq!(InferenceErrorPayload::from(invalid).code, "InvalidArgument");

        let denied: InferenceError = InferenceErrorPayload {
            code: "PermissionDenied".into(),
            message: "not authorized".into(),
            status: None,
        }
        .into();
        assert!(matches!(denied, InferenceError::Auth(_)));

        let unknown: InferenceError = InferenceErrorPayload {
            code: "FuturePolicy".into(),
            message: "new refusal".into(),
            status: None,
        }
        .into();
        match &unknown {
            InferenceError::Unknown { code, message } => {
                assert_eq!(code, "FuturePolicy");
                assert_eq!(message, "new refusal");
            }
            other => panic!("unknown code was collapsed: {other:?}"),
        }
        assert_eq!(InferenceErrorPayload::from(unknown).code, "FuturePolicy");
    }
}
