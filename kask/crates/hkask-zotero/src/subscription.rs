//! Persisted `ZoteroSubscription` store (`{artifacts_dir}/zotero-mcp/subscriptions.json`).

use std::fs;
use std::path::{Path, PathBuf};

use crate::types::{ZoteroError, ZoteroSubscription};

/// Durable JSON store for multi-corpus Zotero subscriptions.
#[derive(Debug, Clone)]
pub struct SubscriptionStore {
    path: PathBuf,
}

impl SubscriptionStore {
    pub fn under_artifacts(artifacts_dir: &Path) -> Self {
        Self {
            path: artifacts_dir.join("zotero-mcp").join("subscriptions.json"),
        }
    }

    pub fn with_path(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn list(&self) -> Result<Vec<ZoteroSubscription>, ZoteroError> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&self.path)
            .map_err(|e| ZoteroError::Io(format!("read {}: {e}", self.path.display())))?;
        serde_json::from_str(&raw)
            .map_err(|e| ZoteroError::InvalidConfig(format!("parse subscriptions.json: {e}")))
    }

    pub fn get(&self, subscription_id: &str) -> Result<ZoteroSubscription, ZoteroError> {
        self.list()?
            .into_iter()
            .find(|s| s.subscription_id == subscription_id)
            .ok_or_else(|| {
                ZoteroError::NotFound(format!("subscription '{subscription_id}' not found"))
            })
    }

    pub fn upsert(&self, sub: ZoteroSubscription) -> Result<ZoteroSubscription, ZoteroError> {
        if sub.subscription_id.trim().is_empty() {
            return Err(ZoteroError::InvalidConfig(
                "subscription_id must not be blank".to_string(),
            ));
        }
        sub.target.validate()?;
        let mut all = self.list()?;
        if let Some(existing) = all
            .iter_mut()
            .find(|s| s.subscription_id == sub.subscription_id)
        {
            *existing = sub.clone();
        } else {
            all.push(sub.clone());
        }
        self.save(&all)?;
        Ok(sub)
    }

    pub fn remove(&self, subscription_id: &str) -> Result<bool, ZoteroError> {
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|s| s.subscription_id != subscription_id);
        let removed = all.len() < before;
        if removed {
            self.save(&all)?;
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
        let mut all = self.list()?;
        let sub = all
            .iter_mut()
            .find(|s| s.subscription_id == subscription_id)
            .ok_or_else(|| {
                ZoteroError::NotFound(format!("subscription '{subscription_id}' not found"))
            })?;
        sub.cursors.insert(partition.to_string(), version);
        sub.last_synced_at = Some(synced_at);
        self.save(&all)
    }

    fn save(&self, subs: &[ZoteroSubscription]) -> Result<(), ZoteroError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                ZoteroError::Io(format!("create_dir_all {}: {e}", parent.display()))
            })?;
        }
        let body = serde_json::to_string_pretty(subs)
            .map_err(|e| ZoteroError::InvalidConfig(format!("serialize subscriptions: {e}")))?;
        fs::write(&self.path, body)
            .map_err(|e| ZoteroError::Io(format!("write {}: {e}", self.path.display())))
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
        let store = SubscriptionStore::under_artifacts(dir.path());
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
}
