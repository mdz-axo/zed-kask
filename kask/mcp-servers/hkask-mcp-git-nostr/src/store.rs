//! Durable operation records and redacted receipts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const MAX_PROGRESS: usize = 200;
pub const MAX_OPERATIONS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Reconciling,
}

impl OperationState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Reconciling => "reconciling",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageState {
    Pending,
    Running,
    Succeeded,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationStage {
    pub name: String,
    pub state: StageState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressEvent {
    pub at: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperationRecord {
    pub id: String,
    pub kind: String,
    pub state: OperationState,
    pub repo_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_store: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relays: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    pub request: Value,
    #[serde(default)]
    pub progress: Vec<ProgressEvent>,
    #[serde(default)]
    pub stages: Vec<OperationStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relay_outcomes: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_back: Option<Value>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_of: Option<String>,
    #[serde(default)]
    pub cancel_requested: bool,
}

impl OperationRecord {
    pub fn new(
        id: String,
        kind: impl Into<String>,
        repo_key: String,
        request: Value,
        idempotency_key: Option<String>,
    ) -> Self {
        Self {
            id,
            kind: kind.into(),
            state: OperationState::Queued,
            repo_key,
            repo_path: None,
            repository: None,
            object_store: None,
            visibility: None,
            relays: Vec::new(),
            idempotency_key,
            created_at: hkask_types::time::now_rfc3339(),
            started_at: None,
            finished_at: None,
            request: redact_json(request),
            progress: Vec::new(),
            stages: Vec::new(),
            result: None,
            error: None,
            event_ids: Vec::new(),
            relay_outcomes: Vec::new(),
            read_back: None,
            attempts: 0,
            retry_of: None,
            cancel_requested: false,
        }
    }

    pub fn push_progress(&mut self, message: impl Into<String>) {
        self.progress.push(ProgressEvent {
            at: hkask_types::time::now_rfc3339(),
            message: message.into(),
        });
        if self.progress.len() > MAX_PROGRESS {
            let excess = self.progress.len() - MAX_PROGRESS;
            self.progress.drain(0..excess);
        }
    }

    pub fn set_stage(&mut self, name: &str, state: StageState, detail: Option<String>) {
        if let Some(stage) = self.stages.iter_mut().find(|stage| stage.name == name) {
            stage.state = state;
            stage.detail = detail;
            return;
        }
        self.stages.push(OperationStage {
            name: name.to_string(),
            state,
            detail,
        });
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoreData {
    version: u32,
    operations: BTreeMap<String, OperationRecord>,
    idempotency: BTreeMap<String, String>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("operation store I/O failed at {path}: {detail}")]
    Io { path: String, detail: String },
    #[error("operation store at {path} is corrupt: {detail}")]
    Corrupt { path: String, detail: String },
    #[error("operation not found: {0}")]
    NotFound(String),
}

pub struct OperationStore {
    path: PathBuf,
    data: Mutex<StoreData>,
}

impl OperationStore {
    pub fn default_path() -> PathBuf {
        hkask_types::agent_paths::resolve_under_data_dir(
            &hkask_types::agent_paths::mcp_server_subdir("git-nostr", "operations"),
        )
        .join("operations.json")
    }

    pub fn open(path: PathBuf) -> Result<Self, StoreError> {
        let data = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| StoreError::Corrupt {
                path: path.display().to_string(),
                detail: error.to_string(),
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => StoreData {
                version: 1,
                ..StoreData::default()
            },
            Err(error) => {
                return Err(StoreError::Io {
                    path: path.display().to_string(),
                    detail: error.to_string(),
                });
            }
        };
        Ok(Self {
            path,
            data: Mutex::new(data),
        })
    }

    fn lock(&self) -> MutexGuard<'_, StoreData> {
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn persist(&self, data: &StoreData) -> Result<(), StoreError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| StoreError::Io {
                path: parent.display().to_string(),
                detail: error.to_string(),
            })?;
        }
        let encoded = serde_json::to_vec_pretty(data).map_err(|error| StoreError::Corrupt {
            path: self.path.display().to_string(),
            detail: error.to_string(),
        })?;
        let temp = self.path.with_extension("json.tmp");
        std::fs::write(&temp, encoded).map_err(|error| StoreError::Io {
            path: temp.display().to_string(),
            detail: error.to_string(),
        })?;
        std::fs::rename(&temp, &self.path).map_err(|error| StoreError::Io {
            path: self.path.display().to_string(),
            detail: error.to_string(),
        })?;
        Ok(())
    }

    pub fn insert(&self, record: OperationRecord) -> Result<OperationRecord, StoreError> {
        let mut data = self.lock();
        if let Some(key) = &record.idempotency_key {
            if let Some(existing) = data.idempotency.get(key) {
                if let Some(existing) = data.operations.get(existing) {
                    return Ok(existing.clone());
                }
            }
        }
        let mut next = data.clone();
        if let Some(key) = &record.idempotency_key {
            next.idempotency.insert(key.clone(), record.id.clone());
        }
        next.operations.insert(record.id.clone(), record.clone());
        prune(&mut next);
        self.persist(&next)?;
        *data = next;
        Ok(record)
    }

    pub fn get(&self, id: &str) -> Option<OperationRecord> {
        self.lock().operations.get(id).cloned()
    }

    pub fn list(&self) -> Vec<OperationRecord> {
        let mut operations: Vec<_> = self.lock().operations.values().cloned().collect();
        operations.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
        operations
    }

    pub fn find_by_idempotency_key(&self, key: &str) -> Option<OperationRecord> {
        let data = self.lock();
        let id = data.idempotency.get(key)?;
        data.operations.get(id).cloned()
    }

    pub fn update(
        &self,
        id: &str,
        mutate: impl FnOnce(&mut OperationRecord),
    ) -> Result<OperationRecord, StoreError> {
        let mut data = self.lock();
        let (previous, snapshot) = {
            let record = data
                .operations
                .get_mut(id)
                .ok_or_else(|| StoreError::NotFound(id.to_string()))?;
            let previous = record.clone();
            mutate(record);
            (previous, record.clone())
        };
        if let Err(error) = self.persist(&data) {
            // The mutation is not durable; restore the in-memory record so
            // a caller that keeps going cannot read a state the disk never
            // saw. `update_logged` reports the failure to the operator log.
            if let Some(record) = data.operations.get_mut(id) {
                *record = previous;
            }
            return Err(error);
        }
        Ok(snapshot)
    }

    /// Fire-and-forget update for paths that must keep an operation moving
    /// (progress, stage, terminal state). The durable record is the
    /// operator's only view of what was published, so a failed update is
    /// logged rather than dropped.
    pub fn update_logged(&self, id: &str, mutate: impl FnOnce(&mut OperationRecord)) {
        if let Err(error) = self.update(id, mutate) {
            tracing::warn!(
                target: "hkask.git_nostr",
                operation = %id,
                path = %self.path.display(),
                %error,
                "operation record update failed; in-memory state was rolled back"
            );
        }
    }

    /// Never auto-replay interrupted work. A human or the panel must inspect
    /// the recorded stages and retry, which re-checks remote state first.
    pub fn recover_interrupted(&self) -> Result<usize, StoreError> {
        let mut data = self.lock();
        let mut next = data.clone();
        let now = hkask_types::time::now_rfc3339();
        let mut recovered = 0;
        for record in next.operations.values_mut() {
            if matches!(
                record.state,
                OperationState::Queued | OperationState::Running
            ) {
                record.state = OperationState::Reconciling;
                record.finished_at = Some(now.clone());
                record.error = Some(
                    "the Git-Nostr operation service restarted before this operation reached a terminal state; inspect the recorded stages and retry"
                        .to_string(),
                );
                record.push_progress("recovered after restart; no side effect was replayed");
                recovered += 1;
            }
        }
        if recovered > 0 {
            self.persist(&next)?;
            *data = next;
        }
        Ok(recovered)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn prune(data: &mut StoreData) {
    if data.operations.len() <= MAX_OPERATIONS {
        return;
    }
    let mut terminal: Vec<_> = data
        .operations
        .values()
        .filter(|record| record.state.is_terminal())
        .map(|record| (record.created_at.clone(), record.id.clone()))
        .collect();
    terminal.sort();
    let remove = data.operations.len() - MAX_OPERATIONS;
    for (_, id) in terminal.into_iter().take(remove) {
        if let Some(record) = data.operations.remove(&id) {
            if let Some(key) = record.idempotency_key {
                if data.idempotency.get(&key) == Some(&id) {
                    data.idempotency.remove(&key);
                }
            }
        }
    }
}

pub fn redact_json(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                let lower = key.to_ascii_lowercase();
                let secret = lower == "token"
                    || lower == "password"
                    || lower == "secret"
                    || lower == "authorization"
                    || lower == "credential"
                    || lower == "credentials"
                    || lower.ends_with("_token")
                    || lower.ends_with("_secret")
                    || lower.ends_with("_password")
                    || lower == "nsec"
                    || lower == "ncryptsec";
                if secret {
                    out.insert(key, json!("[redacted]"));
                } else {
                    out.insert(key, redact_json(value));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact_json).collect()),
        Value::String(text) => Value::String(redact_url_userinfo(&text)),
        other => other,
    }
}

pub fn redact_url_userinfo(raw: &str) -> String {
    let Ok(mut url) = url::Url::parse(raw) else {
        return redact_url_userinfo_fallback(raw);
    };
    if url.username().is_empty() && url.password().is_none() {
        return raw.to_string();
    }
    // Some URLs cannot be parsed at all (a credentialed `file:` URL fails
    // with `IdnaError`), and some schemes parse userinfo but reject
    // stripping it. Both paths must fail closed to a placeholder rather
    // than persist the credential.
    let stripped = url.set_username("").is_ok()
        && url.set_password(None).is_ok()
        && url.username().is_empty()
        && url.password().is_none();
    if !stripped {
        return "[redacted-url]".to_string();
    }
    url.to_string()
}

/// String-level credential redaction for inputs `url::Url` rejects (a
/// credentialed `file://` URL fails parsing with `IdnaError`, and the raw
/// string would otherwise be persisted verbatim). Only the authority's
/// userinfo is replaced; a string with no `scheme://userinfo@` shape is
/// returned unchanged.
fn redact_url_userinfo_fallback(raw: &str) -> String {
    let Some(scheme_end) = raw.find("://") else {
        return raw.to_string();
    };
    let authority_start = scheme_end + 3;
    let authority_end = raw[authority_start..]
        .find('/')
        .map(|offset| authority_start + offset)
        .unwrap_or(raw.len());
    let authority = &raw[authority_start..authority_end];
    let Some(at) = authority.rfind('@') else {
        return raw.to_string();
    };
    if authority[..at].is_empty() {
        return raw.to_string();
    }
    let mut redacted = String::with_capacity(raw.len());
    redacted.push_str(&raw[..authority_start]);
    redacted.push_str("[redacted]@");
    redacted.push_str(&authority[at + 1..]);
    redacted.push_str(&raw[authority_end..]);
    redacted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_credentials_from_urls_the_parser_rejects() {
        // A credentialed `file:` URL fails to parse (IdnaError), so the
        // string fallback must keep the credential out of the record.
        let value = json!({"clone": "file://user:pass@example.com/tmp/repo.git"});
        let redacted = redact_json(value);
        assert_eq!(
            redacted["clone"].as_str().unwrap(),
            "file://[redacted]@example.com/tmp/repo.git"
        );
    }

    #[test]
    fn redacts_secrets_and_credentialed_urls() {
        let value = json!({
            "token": "secret",
            "nested": {"password": "hunter2", "keep": "yes"},
            "clone": "https://user:pass@example.com/repo.git",
            "idempotency_key": "idem"
        });
        let redacted = redact_json(value);
        assert_eq!(redacted["token"], "[redacted]");
        assert_eq!(redacted["nested"]["password"], "[redacted]");
        assert_eq!(redacted["nested"]["keep"], "yes");
        assert_eq!(redacted["clone"], "https://example.com/repo.git");
        assert_eq!(redacted["idempotency_key"], "idem");
    }

    #[test]
    fn a_failed_persist_rolls_the_in_memory_record_back() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("operations.json");
        let mut store = OperationStore::open(path).expect("store opens");
        let record = OperationRecord::new(
            "op-1".to_string(),
            "push",
            "/tmp/repo".to_string(),
            json!({}),
            None,
        );
        store.insert(record).expect("insert");
        let before = store.get("op-1").expect("record present");

        // A path whose parent is a regular file fails create_dir_all, so the
        // next persist fails after the in-memory mutation.
        let blocked = dir.path().join("not-a-directory");
        std::fs::write(&blocked, b"x").expect("blocker file");
        store.path = blocked.join("operations.json");

        let result = store.update("op-1", |record| {
            record.state = OperationState::Cancelled;
        });
        assert!(result.is_err(), "the persist failure must surface");
        let after = store.get("op-1").expect("record still present");
        assert_eq!(
            after.state, before.state,
            "a failed persist must not leave memory diverged from disk"
        );
    }

    #[test]
    fn store_round_trips_and_recovers_interrupted_work() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("operations.json");
        let store = OperationStore::open(path.clone()).expect("store opens");
        let mut record = OperationRecord::new(
            "op-1".to_string(),
            "push",
            "/tmp/repo".to_string(),
            json!({"token": "secret"}),
            Some("idem".to_string()),
        );
        record.state = OperationState::Running;
        store.insert(record).expect("insert");
        assert_eq!(store.get("op-1").unwrap().request["token"], "[redacted]");
        let replay = OperationRecord::new(
            "op-2".to_string(),
            "push",
            "/tmp/repo".to_string(),
            json!({}),
            Some("idem".to_string()),
        );
        assert_eq!(store.insert(replay).unwrap().id, "op-1");
        assert!(store.get("op-2").is_none());
        assert_eq!(store.recover_interrupted().unwrap(), 1);
        assert_eq!(
            store.get("op-1").unwrap().state,
            OperationState::Reconciling
        );
        let reopened = OperationStore::open(path).expect("reopen");
        assert_eq!(
            reopened.get("op-1").unwrap().state,
            OperationState::Reconciling
        );
    }
}
