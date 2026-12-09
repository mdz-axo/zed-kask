//! The scenario project record's file-backed store (PR-01, PR-07).
//!
//! One `projects.json` snapshot published by atomic rename (the
//! `ForecastStore` compaction pattern: synced same-directory tempfile,
//! rename, then directory sync on Unix). Projects are low-volume by
//! design — created once per subject, updated occasionally — so a
//! per-write full snapshot needs no journal. A snapshot that cannot be read
//! back leaves the store unloaded (`load_error`) and every write refused:
//! the next snapshot would replace the file and drop every project in it.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::store::{unloaded_error, unloaded_reason};
use crate::types::{EventTree, ScenarioProject};

/// File-backed store for scenario project records.
#[derive(Debug, Default)]
pub struct ProjectStore {
    projects: HashMap<String, ScenarioProject>,
    snapshot_path: Option<PathBuf>,
    /// Set when the snapshot exists and did not load.
    load_error: Option<String>,
    /// Monotonic counter incremented on every persisted mutation so panels can
    /// skip redundant detail fetches when nothing has changed.
    changes: u64,
}

impl ProjectStore {
    /// Create a store, loading the snapshot from disk when present.
    /// `None` is the in-memory mode (tests, or a data-dir-less run).
    pub fn new(snapshot_path: Option<PathBuf>) -> Self {
        let mut store = Self {
            projects: HashMap::new(),
            snapshot_path,
            load_error: None,
            changes: 0,
        };
        store.load();
        store
    }

    fn load(&mut self) {
        let Some(path) = self.snapshot_path.clone() else {
            return;
        };
        if !path.exists() {
            return;
        }
        let loaded = fs::read_to_string(&path)
            .map_err(|error| format!("cannot be read ({error})"))
            .and_then(|data| {
                serde_json::from_str::<HashMap<String, ScenarioProject>>(&data)
                    .map_err(|error| format!("does not parse ({error})"))
            });
        match loaded {
            Ok(projects) => self.projects = projects,
            Err(what) => {
                let reason = unloaded_reason(&path, &what);
                tracing::warn!(target: "hkask.mcp.scenarios", %reason, "Project store did not load");
                self.load_error = Some(reason);
            }
        }
    }

    /// Why the snapshot did not load, when it did not. While this is set the
    /// store holds no projects and every write is refused.
    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// Monotonic count of persisted project mutations in this process.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Iterate over all loaded projects.
    pub(crate) fn values(&self) -> impl Iterator<Item = &ScenarioProject> {
        self.projects.values()
    }

    /// Look up a project by id.
    pub(crate) fn get(&self, project_id: &str) -> Option<&ScenarioProject> {
        self.projects.get(project_id)
    }

    /// Insert or update a project and publish the snapshot atomically.
    ///
    /// The candidate map is published first and swapped into memory only after
    /// the snapshot succeeds, so a rejected project never becomes readable.
    pub(crate) fn upsert(&mut self, project: ScenarioProject) -> io::Result<()> {
        if let Some(reason) = &self.load_error {
            return Err(unloaded_error(reason));
        }
        let mut candidate = self.projects.clone();
        candidate.insert(project.project_id.clone(), project);
        self.persist(&candidate)?;
        self.projects = candidate;
        self.changes = self.changes.saturating_add(1);
        Ok(())
    }

    /// Remove a project by id and publish the snapshot atomically.
    /// Returns `Ok(None)` without writing when the id is absent.
    pub(crate) fn remove(&mut self, project_id: &str) -> io::Result<Option<ScenarioProject>> {
        if let Some(reason) = &self.load_error {
            return Err(unloaded_error(reason));
        }
        let Some(removed) = self.projects.remove(project_id) else {
            return Ok(None);
        };
        if let Err(err) = self.persist(&self.projects) {
            // Restore in-memory state if disk publication fails so memory never
            // diverges from the last published snapshot.
            self.projects.insert(removed.project_id.clone(), removed);
            return Err(err);
        }
        self.changes = self.changes.saturating_add(1);
        Ok(Some(removed))
    }

    /// The most recently stored tree across all projects: the tree
    /// `scenario_status` shows, in this session and after a restart. Trees
    /// stored before `last_tree_at` existed order by their project's
    /// `updated_at` date, then by project id.
    pub fn last_tree(&self) -> Option<EventTree> {
        self.projects
            .values()
            .filter(|project| project.last_tree.is_some())
            .max_by(|a, b| {
                (a.last_tree_at, a.updated_at, &a.project_id).cmp(&(
                    b.last_tree_at,
                    b.updated_at,
                    &b.project_id,
                ))
            })
            .and_then(|project| project.last_tree.clone())
    }

    /// Publish the full snapshot: synced same-directory tempfile, atomic
    /// rename, then directory sync on Unix — the `ForecastStore::compact`
    /// ordering. A failed write leaves the previous snapshot readable.
    fn persist(&self, projects: &HashMap<String, ScenarioProject>) -> io::Result<()> {
        let Some(path) = &self.snapshot_path else {
            return Ok(());
        };
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let data = serde_json::to_vec_pretty(projects)?;
        let mut snapshot = tempfile::NamedTempFile::new_in(parent)?;
        snapshot.write_all(&data)?;
        snapshot.as_file().sync_all()?;
        snapshot.persist(path).map_err(|error| error.error)?;
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ScenarioProject;
    use chrono::NaiveDate;

    fn project(project_id: &str) -> ScenarioProject {
        let today = NaiveDate::from_ymd_opt(2026, 10, 20).expect("date");
        ScenarioProject {
            project_id: project_id.to_string(),
            subject: project_id.to_string(),
            framing_document: None,
            last_tree: None,
            last_tree_at: None,
            linked_board_id: None,
            linked_goal_id: None,
            indicators: Vec::new(),
            update_history: Vec::new(),
            created_at: today,
            updated_at: today,
        }
    }

    /// A snapshot that cannot be published must not leave the rejected
    /// project readable, and must not advance the change counter.
    #[test]
    fn failed_upsert_leaves_the_previous_project_and_changes_intact() {
        let dir = tempfile::tempdir().expect("tempdir");
        let snapshot = dir.path().join("projects.json");
        let mut store = ProjectStore::new(Some(snapshot.clone()));
        store.upsert(project("kept")).expect("initial upsert");
        assert_eq!(store.changes(), 1);

        // A regular file where the snapshot's parent directory must be makes
        // create_dir_all fail deterministically, without permission games.
        let blocker = dir.path().join("blocker");
        fs::write(&blocker, b"not a directory").expect("blocker");
        store.snapshot_path = Some(blocker.join("projects.json"));

        store
            .upsert(project("rejected"))
            .expect_err("unwritable snapshot path");
        assert!(
            store.get("rejected").is_none(),
            "rejected project is visible"
        );
        assert!(store.get("kept").is_some(), "prior project was lost");
        assert_eq!(store.changes(), 1, "failed upsert advanced changes");

        // Restore writability: the rejected project must never reach disk.
        store.snapshot_path = Some(snapshot.clone());
        store.upsert(project("after")).expect("upsert after repair");
        let reloaded = ProjectStore::new(Some(snapshot));
        assert!(reloaded.get("rejected").is_none());
        assert!(reloaded.get("kept").is_some());
        assert!(reloaded.get("after").is_some());
    }
}
