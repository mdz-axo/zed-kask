use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::Result;

use super::{
    git::{FileInspection, IndexEntry, RepositoryPort, WorkingModeBasis},
    policy::{BackendPolicy, DenyPolicy, FileMode, FirstPartyPolicy, GenerationPolicy, Severity},
};

pub struct FakeRepository {
    root: PathBuf,
    pub inspections: BTreeMap<PathBuf, FileInspection>,
    pub bytes: BTreeMap<PathBuf, Vec<u8>>,
    inspection_calls: Cell<usize>,
}

impl FakeRepository {
    pub fn new() -> Self {
        Self {
            root: PathBuf::from("/repo"),
            inspections: BTreeMap::new(),
            bytes: BTreeMap::new(),
            inspection_calls: Cell::new(0),
        }
    }

    pub fn with_inspection(mut self, path: impl AsRef<Path>, inspection: FileInspection) -> Self {
        self.inspections
            .insert(path.as_ref().to_path_buf(), inspection);
        self
    }

    pub fn with_bytes(mut self, path: &str, bytes: &[u8]) -> Self {
        self.bytes.insert(PathBuf::from(path), bytes.to_vec());
        self
    }

    pub fn inspection_calls(&self) -> usize {
        self.inspection_calls.get()
    }
}

impl RepositoryPort for FakeRepository {
    fn root(&self) -> &Path {
        &self.root
    }

    fn canonical_root(&self) -> Result<PathBuf> {
        Ok(self.root.clone())
    }

    fn inspect(&self, path: &Path) -> Result<FileInspection> {
        self.inspection_calls.set(self.inspection_calls.get() + 1);
        Ok(self
            .inspections
            .get(path)
            .cloned()
            .unwrap_or_else(|| inspection(FileMode::Missing, None, None)))
    }

    fn read_bytes(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        Ok(self.bytes.get(path).cloned())
    }
}

pub fn first_party_policy() -> FirstPartyPolicy {
    FirstPartyPolicy {
        allowed_licenses: ["MIT", "Apache-2.0", "GPL-3.0-only", "GPL-3.0-or-later"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        denied_families: ["AGPL", "Affero"].into_iter().map(str::to_owned).collect(),
        missing_license_field: Severity::Warning,
        missing_link: Severity::Warning,
        metadata_link_mismatch: Severity::Warning,
        multiple_links: Severity::Warning,
    }
}

pub fn backend_policy() -> BackendPolicy {
    BackendPolicy {
        deny: Some(DenyPolicy {
            config: PathBuf::from("kask/deny.toml"),
        }),
        generation: Some(GenerationPolicy {
            about_script: PathBuf::from("script/generate-licenses"),
            attribution_output: PathBuf::from("assets/licenses.md"),
            stale_attribution: Severity::Warning,
            missing_attribution: Severity::Warning,
        }),
    }
}

pub fn inspection(
    mode: FileMode,
    index: Option<IndexEntry>,
    working_blob: Option<&str>,
) -> FileInspection {
    FileInspection {
        mode,
        index,
        working_mode: match mode {
            FileMode::Regular => Some("100644".to_owned()),
            FileMode::Symlink => Some("120000".to_owned()),
            FileMode::Missing => None,
        },
        working_mode_basis: match mode {
            FileMode::Regular | FileMode::Symlink => WorkingModeBasis::Metadata,
            FileMode::Missing => WorkingModeBasis::Unverified,
        },
        working_blob: working_blob.map(str::to_owned),
        resolved_is_file: match mode {
            FileMode::Regular => Some(true),
            FileMode::Symlink | FileMode::Missing => None,
        },
        link_target: None,
        canonical_path: None,
    }
}

pub fn symlink(target: &str, canonical_path: Option<&str>) -> FileInspection {
    const BLOB: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    FileInspection {
        mode: FileMode::Symlink,
        index: index("120000", BLOB),
        working_mode: Some("120000".to_owned()),
        working_mode_basis: WorkingModeBasis::Metadata,
        working_blob: Some(BLOB.to_owned()),
        resolved_is_file: canonical_path.map(|_| true),
        link_target: Some(PathBuf::from(target)),
        canonical_path: canonical_path.map(PathBuf::from),
    }
}

pub fn index(mode: &str, blob: &str) -> Option<IndexEntry> {
    Some(IndexEntry {
        mode: mode.to_owned(),
        blob: blob.to_owned(),
    })
}

pub fn denied_families() -> BTreeSet<String> {
    ["AGPL", "Affero"].into_iter().map(str::to_owned).collect()
}
