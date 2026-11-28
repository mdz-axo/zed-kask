//! Bare Git repository store under `{data_dir}/mcp/nostr-grasp/repos/<npub>/<repo>.git`.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use thiserror::Error;
use tokio::process::Command;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid repository owner npub")]
    InvalidOwner,
    #[error("invalid repository name")]
    InvalidRepoName,
    #[error("git init --bare failed: {0}")]
    GitInitFailed(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoEntry {
    pub owner_npub: String,
    pub repo_id: String,
    pub bytes: u64,
    pub modified_at: Option<u64>,
    pub clone_path: String,
}

#[derive(Debug)]
pub struct RepoStore {
    root: PathBuf,
}

impl RepoStore {
    pub fn open(root: PathBuf) -> Result<Self, StorageError> {
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Validate `<owner_npub>` and `<repo_id>` (without `.git`) and return the
    /// canonical bare repository path under `self.root`.
    pub fn resolve_bare_repo_path(
        &self,
        owner_npub: &str,
        repo_id: &str,
    ) -> Result<([u8; 32], PathBuf), StorageError> {
        let pubkey =
            hkask_nostr_core::decode_npub(owner_npub).map_err(|_| StorageError::InvalidOwner)?;
        validate_repo_name(repo_id)?;
        let canonical_npub = hkask_nostr_core::encode_npub(&pubkey);
        Ok((
            pubkey,
            self.root
                .join(canonical_npub)
                .join(format!("{repo_id}.git")),
        ))
    }

    /// Ensure `<owner_npub>/<repo_id>.git` exists as a bare Git repository,
    /// initializing it with `git init --bare` if absent.
    pub async fn ensure_bare_repo(
        &self,
        owner_npub: &str,
        repo_id: &str,
    ) -> Result<PathBuf, StorageError> {
        let (_, path) = self.resolve_bare_repo_path(owner_npub, repo_id)?;
        if path.join("HEAD").exists() {
            return Ok(path);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let output = Command::new("git")
            .arg("init")
            .arg("--bare")
            .arg(&path)
            .output()
            .await?;
        if !output.status.success() {
            return Err(StorageError::GitInitFailed(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        Ok(path)
    }

    /// Total bytes stored under `self.root`.
    pub fn total_bytes(&self) -> u64 {
        dir_size_bytes(&self.root)
    }

    /// List bare repositories, optionally filtered by owning author pubkey,
    /// ordered newest-modified first.
    pub fn list_repos(&self, author_filter: Option<[u8; 32]>, limit: usize) -> Vec<RepoEntry> {
        let mut entries = Vec::new();
        let Ok(owner_dirs) = std::fs::read_dir(&self.root) else {
            return entries;
        };
        for owner_entry in owner_dirs.flatten() {
            let owner_path = owner_entry.path();
            if !owner_path.is_dir() {
                continue;
            }
            let Some(owner_name) = owner_path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Ok(pubkey) = hkask_nostr_core::decode_npub(owner_name) else {
                continue;
            };
            if let Some(want) = author_filter
                && pubkey != want
            {
                continue;
            }
            let Ok(repo_dirs) = std::fs::read_dir(&owner_path) else {
                continue;
            };
            for repo_entry in repo_dirs.flatten() {
                let repo_path = repo_entry.path();
                if !repo_path.is_dir() {
                    continue;
                }
                let Some(dir_name) = repo_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Some(repo_id) = dir_name.strip_suffix(".git") else {
                    continue;
                };
                if !repo_path.join("HEAD").exists() {
                    continue;
                }
                let modified_at = std::fs::metadata(&repo_path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs());
                entries.push(RepoEntry {
                    owner_npub: owner_name.to_string(),
                    repo_id: repo_id.to_string(),
                    bytes: dir_size_bytes(&repo_path),
                    modified_at,
                    clone_path: format!("/{owner_name}/{repo_id}.git"),
                });
            }
        }
        entries.sort_by(|a, b| {
            b.modified_at
                .cmp(&a.modified_at)
                .then_with(|| a.owner_npub.cmp(&b.owner_npub))
                .then_with(|| a.repo_id.cmp(&b.repo_id))
        });
        entries.truncate(limit);
        entries
    }
}

pub fn validate_repo_name(name: &str) -> Result<(), StorageError> {
    if name.is_empty()
        || name.len() > 128
        || name == "."
        || name == ".."
        || name.contains("..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(StorageError::InvalidRepoName);
    }
    Ok(())
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(read_dir) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total: u64 = 0;
    for entry in read_dir.flatten() {
        let p = entry.path();
        if let Ok(meta) = std::fs::symlink_metadata(&p) {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                total = total.saturating_add(dir_size_bytes(&p));
            }
        }
    }
    total
}
