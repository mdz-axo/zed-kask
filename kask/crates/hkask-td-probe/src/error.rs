use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TdProbeError {
    #[error("repository path does not exist or is not a directory: {0}")]
    InvalidRepoPath(PathBuf),

    #[error("scope path escapes repository root: {0}")]
    ScopeEscapesRepo(PathBuf),

    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("git command failed ({command}): {stderr}")]
    GitCommand { command: String, stderr: String },

    #[error("JSON serialization failed: {0}")]
    Json(#[from] serde_json::Error),
}
