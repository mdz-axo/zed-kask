//! Operation-scoped corpus database registries.
//!
//! A corpus write operation may select any structured corpus database through
//! `db_path`; multiple corpora are a supported workflow. What must not happen
//! is a process-lifetime registry retaining a pool for every path a caller ever
//! named. Instead, each canonical path has one leased registry shared by the
//! operations active on that path, and the registry is dropped when the last
//! lease leaves.
//!
//! Same-path operations share one pool and may run concurrently: cancellation
//! depends on it (`corpus_purge_qa` must signal an in-flight writer while that
//! writer is still running). Different paths never share a registry and run
//! independently. The map holds only weak references, so an idle path leaves
//! no entry behind.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use hkask_storage::DatabaseRegistry;

struct PathScope {
    registry: DatabaseRegistry,
}

struct PathEntry {
    scope: Weak<PathScope>,
    active: usize,
}

/// Server-lifetime weak registry of per-canonical-path leased registries.
#[derive(Clone, Default)]
pub(crate) struct CorpusDbScopes {
    locks: Arc<Mutex<HashMap<PathBuf, PathEntry>>>,
}

/// One operation's lease on a path-scoped registry.
///
/// The lease must outlive every store and worker created from
/// [`Self::registry`]; callers declare it before the stores they open.
pub(crate) struct CorpusDbScope {
    path: Option<Arc<PathScope>>,
    key: PathBuf,
    scopes: CorpusDbScopes,
}

impl CorpusDbScope {
    pub(crate) fn registry(&self) -> &DatabaseRegistry {
        &self
            .path
            .as_ref()
            .expect("an active scope always holds its path")
            .registry
    }

    #[cfg(test)]
    fn shares_registry_with(&self, other: &Self) -> bool {
        match (&self.path, &other.path) {
            (Some(this), Some(other)) => Arc::ptr_eq(this, other),
            _ => false,
        }
    }
}

impl Drop for CorpusDbScope {
    fn drop(&mut self) {
        let Some(path) = self.path.take() else {
            return;
        };
        let mut locks = self
            .scopes
            .locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut remove = false;
        if let Some(entry) = locks.get_mut(&self.key) {
            if entry
                .scope
                .upgrade()
                .is_some_and(|current| Arc::ptr_eq(&current, &path))
            {
                entry.active = entry.active.saturating_sub(1);
                remove = entry.active == 0;
            } else {
                // The entry was replaced; this lease only releases its own Arc.
                remove = false;
            }
        }
        if remove {
            locks.remove(&self.key);
        }
        // Drop this lease's Arc while holding the map lock. When it was the
        // last lease, the registry dies before a new operation can create a
        // second pool; when others remain, the shared registry stays alive.
        drop(path);
    }
}

/// Mirror the storage registry's canonical key: canonical parent + file name,
/// resolving an existing symlink so aliases share one registry.
fn scope_key(db_path: &str) -> PathBuf {
    let path = Path::new(db_path);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| parent.join(path.file_name().unwrap_or_default()))
}

impl CorpusDbScopes {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) async fn begin(&self, db_path: &str) -> CorpusDbScope {
        let key = scope_key(db_path);
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        locks.retain(|_, entry| entry.scope.strong_count() > 0);
        let path = match locks.get_mut(&key) {
            Some(entry) => match entry.scope.upgrade() {
                Some(path) => {
                    entry.active += 1;
                    path
                }
                None => {
                    let path = Arc::new(PathScope {
                        registry: DatabaseRegistry::new(),
                    });
                    *entry = PathEntry {
                        scope: Arc::downgrade(&path),
                        active: 1,
                    };
                    path
                }
            },
            None => {
                let path = Arc::new(PathScope {
                    registry: DatabaseRegistry::new(),
                });
                locks.insert(
                    key.clone(),
                    PathEntry {
                        scope: Arc::downgrade(&path),
                        active: 1,
                    },
                );
                path
            }
        };
        drop(locks);
        CorpusDbScope {
            path: Some(path),
            key,
            scopes: self.clone(),
        }
    }

    #[cfg(test)]
    fn lock_count(&self) -> usize {
        self.locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_path(dir: &Path, name: &str) -> String {
        dir.join(name).to_string_lossy().into_owned()
    }

    /// expect: same-path operations share one registry and run concurrently,
    /// so a purge can signal an in-flight writer instead of deadlocking
    /// behind it.
    #[tokio::test]
    async fn same_path_scopes_share_one_registry_and_run_concurrently() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = db_path(dir.path(), "corpus.db");
        let scopes = CorpusDbScopes::new();
        let first = scopes.begin(&path).await;
        let second = tokio::time::timeout(std::time::Duration::from_secs(1), scopes.begin(&path))
            .await
            .expect("same-path operations must not serialize");
        assert!(first.shares_registry_with(&second));
    }

    /// expect: different corpus DBs use independent registries.
    #[tokio::test]
    async fn different_paths_use_independent_registries() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scopes = CorpusDbScopes::new();
        let first = scopes.begin(&db_path(dir.path(), "a.db")).await;
        let second = scopes.begin(&db_path(dir.path(), "b.db")).await;
        assert!(!first.shares_registry_with(&second));
    }

    /// expect: idle paths do not accumulate lock entries; the last lease
    /// removes its entry.
    #[tokio::test]
    async fn idle_lock_entries_are_reclaimed() {
        let dir = tempfile::tempdir().expect("temp dir");
        let scopes = CorpusDbScopes::new();
        for index in 0..10 {
            let scope = scopes
                .begin(&db_path(dir.path(), &format!("{index}.db")))
                .await;
            drop(scope);
        }
        assert_eq!(scopes.lock_count(), 0);
        let _live = scopes.begin(&db_path(dir.path(), "live.db")).await;
        assert_eq!(scopes.lock_count(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_aliases_share_one_registry() {
        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("target.db");
        std::fs::write(&target, b"").expect("target");
        let alias = dir.path().join("alias.db");
        std::os::unix::fs::symlink(&target, &alias).expect("symlink");
        let scopes = CorpusDbScopes::new();
        let first = scopes.begin(target.to_str().expect("target path")).await;
        let second = scopes.begin(alias.to_str().expect("alias path")).await;
        assert!(first.shares_registry_with(&second));
    }

    /// expect: after the last writable operation drops its store and scope,
    /// the database is openable through the exclusive maintenance lease.
    /// While an operation is active it is not.
    #[tokio::test]
    async fn the_last_scope_releases_the_database_for_quiesced_open() {
        crate::helpers::seed_test_passphrase();
        let dir = tempfile::tempdir().expect("temp dir");
        let path = db_path(dir.path(), "corpus.db");
        let scopes = CorpusDbScopes::new();
        let scope = scopes.begin(&path).await;
        let store = crate::helpers::open_memory_store(scope.registry(), &path, "test-passphrase")
            .expect("writable corpus store");
        assert!(
            hkask_storage::open_database_quiesced(&path, "test-passphrase").is_err(),
            "an active operation must hold the maintenance lease"
        );
        drop(store);
        drop(scope);
        assert_eq!(scopes.lock_count(), 0);

        let mut released = false;
        for _ in 0..40 {
            if hkask_storage::open_database_quiesced(&path, "test-passphrase").is_ok() {
                released = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(released, "the last scope released every pool and lease");
    }
}
