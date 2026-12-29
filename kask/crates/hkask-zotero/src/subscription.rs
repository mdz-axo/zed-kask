//! Persisted `ZoteroSubscription` store (`{data_dir}/mcp/zotero/subscriptions.json`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use uuid::Uuid;

use crate::types::{ZoteroError, ZoteroSubscription};

/// Validate a subscription identifier strictly so it is safe as a filename segment.
///
/// Must be non-empty (1..=128 chars), ASCII `[A-Za-z0-9._-]`, and contain no
/// `..`, `/`, or `\` (and not equal `.`).
pub fn validate_subscription_id(id: &str) -> Result<(), ZoteroError> {
    if id.is_empty()
        || id.len() > 128
        || id == "."
        || id.contains("..")
        || id.contains('/')
        || id.contains('\\')
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(ZoteroError::InvalidConfig(format!(
            "subscription_id must be 1..=128 ASCII [A-Za-z0-9._-] characters without '..' or path separators, got '{id}'"
        )));
    }
    Ok(())
}

/// Durable JSON store for multi-corpus Zotero subscriptions.
#[derive(Debug, Clone)]
pub struct SubscriptionStore {
    path: PathBuf,
    write_lock: Arc<Mutex<()>>,
}

impl SubscriptionStore {
    pub fn under_data_dir(data_dir: &Path) -> Self {
        Self {
            path: data_dir
                .join("mcp")
                .join("zotero")
                .join("subscriptions.json"),
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn with_path(path: PathBuf) -> Self {
        Self {
            path,
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn list(&self) -> Result<Vec<ZoteroSubscription>, ZoteroError> {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.list_unlocked()
    }

    fn list_unlocked(&self) -> Result<Vec<ZoteroSubscription>, ZoteroError> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&self.path)
            .map_err(|e| ZoteroError::Io(format!("read {}: {e}", self.path.display())))?;
        serde_json::from_str(&raw)
            .map_err(|e| ZoteroError::InvalidConfig(format!("parse subscriptions.json: {e}")))
    }

    pub fn get(&self, subscription_id: &str) -> Result<ZoteroSubscription, ZoteroError> {
        validate_subscription_id(subscription_id)?;
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.list_unlocked()?
            .into_iter()
            .find(|s| s.subscription_id == subscription_id)
            .ok_or_else(|| {
                ZoteroError::NotFound(format!("subscription '{subscription_id}' not found"))
            })
    }

    pub fn upsert(&self, sub: ZoteroSubscription) -> Result<ZoteroSubscription, ZoteroError> {
        validate_subscription_id(&sub.subscription_id)?;
        sub.target.validate()?;
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.list_unlocked()?;
        if let Some(existing) = all
            .iter_mut()
            .find(|s| s.subscription_id == sub.subscription_id)
        {
            *existing = sub.clone();
        } else {
            all.push(sub.clone());
        }
        self.save_unlocked(&all)?;
        Ok(sub)
    }

    pub fn remove(&self, subscription_id: &str) -> Result<bool, ZoteroError> {
        validate_subscription_id(subscription_id)?;
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.list_unlocked()?;
        let before = all.len();
        all.retain(|s| s.subscription_id != subscription_id);
        let removed = all.len() < before;
        if removed {
            self.save_unlocked(&all)?;
        }
        Ok(removed)
    }

    pub fn update_cursor(
        &self,
        subscription_id: &str,
        partition: &str,
        version: u64,
        synced_at: String,
    ) -> Result<(), ZoteroError> {
        validate_subscription_id(subscription_id)?;
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.list_unlocked()?;
        let sub = all
            .iter_mut()
            .find(|s| s.subscription_id == subscription_id)
            .ok_or_else(|| {
                ZoteroError::NotFound(format!("subscription '{subscription_id}' not found"))
            })?;
        sub.cursors.insert(partition.to_string(), version);
        sub.last_synced_at = Some(synced_at);
        self.save_unlocked(&all)
    }

    fn save_unlocked(&self, subs: &[ZoteroSubscription]) -> Result<(), ZoteroError> {
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)
            .map_err(|e| ZoteroError::Io(format!("create_dir_all {}: {e}", parent.display())))?;
        let body = serde_json::to_string_pretty(subs)
            .map_err(|e| ZoteroError::InvalidConfig(format!("serialize subscriptions: {e}")))?;
        let tmp_path = parent.join(format!(".subscriptions.{}.tmp", Uuid::new_v4().simple()));
        fs::write(&tmp_path, body)
            .map_err(|e| ZoteroError::Io(format!("write temp {}: {e}", tmp_path.display())))?;
        if let Err(e) = fs::rename(&tmp_path, &self.path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(ZoteroError::Io(format!(
                "rename {} -> {}: {e}",
                tmp_path.display(),
                self.path.display()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{CorpusBinding, LibraryTarget};
    use std::collections::BTreeMap;

    #[test]
    fn subscription_store_roundtrips_and_partitions_cursors() {
        let dir = tempfile::tempdir().unwrap();
        let store = SubscriptionStore::under_data_dir(dir.path());
        let sub = ZoteroSubscription {
            subscription_id: "dist-sys".to_string(),
            target: LibraryTarget::User {
                user_id: "19230089".to_string(),
            },
            collection_key: Some("ABCD1234".to_string()),
            corpus_binding: CorpusBinding {
                entity_ref_prefix: "corpus:dist-sys:".to_string(),
                db_path: "/tmp/fine.db".to_string(),
                staging_dir: "/tmp/staging".to_string(),
            },
            license_policy: "d10_allowlist".to_string(),
            cursors: BTreeMap::new(),
            last_synced_at: None,
        };
        store.upsert(sub).unwrap();
        store
            .update_cursor("dist-sys", "web", 42, "2026-12-28T00:00:00Z".to_string())
            .unwrap();
        store
            .update_cursor(
                "dist-sys",
                "local:srv-1",
                7,
                "2026-12-28T00:01:00Z".to_string(),
            )
            .unwrap();

        let loaded = store.get("dist-sys").unwrap();
        assert_eq!(loaded.cursors.get("web"), Some(&42));
        assert_eq!(loaded.cursors.get("local:srv-1"), Some(&7));
        assert!(store.remove("dist-sys").unwrap());
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn validate_subscription_id_rejects_traversal_and_illegal_chars() {
        for valid in ["dist-sys", "my_sub.v1", "A0-_.z"] {
            assert!(
                validate_subscription_id(valid).is_ok(),
                "expected '{valid}' to be valid"
            );
        }
        for invalid in [
            "",
            ".",
            "..",
            "../escape",
            "a/../b",
            "a/b",
            "a\\b",
            "has space",
            "semi;colon",
            &"x".repeat(129),
        ] {
            assert!(
                matches!(
                    validate_subscription_id(invalid),
                    Err(ZoteroError::InvalidConfig(_))
                ),
                "expected '{invalid}' to be rejected"
            );
        }
    }

    #[test]
    fn subscription_store_atomic_writes_leave_no_temp_files_under_concurrency() {
        let dir = tempfile::tempdir().unwrap();
        let store = SubscriptionStore::under_data_dir(dir.path());
        let mut handles = Vec::new();
        for i in 0..8 {
            let s = store.clone();
            handles.push(std::thread::spawn(move || {
                let sub = ZoteroSubscription {
                    subscription_id: format!("sub-{i}"),
                    target: LibraryTarget::User {
                        user_id: "19230089".to_string(),
                    },
                    collection_key: None,
                    corpus_binding: CorpusBinding {
                        entity_ref_prefix: format!("corpus:sub-{i}:"),
                        db_path: "/tmp/fine.db".to_string(),
                        staging_dir: "/tmp/staging".to_string(),
                    },
                    license_policy: "d10_allowlist".to_string(),
                    cursors: BTreeMap::new(),
                    last_synced_at: None,
                };
                s.upsert(sub).unwrap();
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(store.list().unwrap().len(), 8);
        let parent = store.path().parent().unwrap();
        let leftover_tmps: Vec<_> = fs::read_dir(parent)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            leftover_tmps.is_empty(),
            "expected no leftover temp files, found {leftover_tmps:?}"
        );
    }
}
