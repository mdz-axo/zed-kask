#![forbid(unsafe_code)]
// `clap` is in [dependencies] for the bin target (`src/main.rs`); the lib
// itself does not use it, so `unused_crate_dependencies` fires on the lib
// target. This is the legitimate bin-needs-dep case.
#![allow(unused_crate_dependencies)]

pub mod ast;
pub mod churn;
pub mod error;
pub mod hotspots;
pub mod ratchets;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::ast::{FileAstMetrics, SatdMarker, analyze_rust_source, is_rust_source};
use crate::churn::{ChurnSummary, collect_churn, is_ignored_path};
use crate::error::TdProbeError;
use crate::hotspots::{HotspotRecord, rank_hotspots};
use crate::ratchets::{RatchetBaselines, collect_ratchet_baselines};

#[derive(Debug, Clone)]
pub struct ProbeConfig {
    pub repo_root: PathBuf,
    pub scope: Option<PathBuf>,
    pub window_days: u32,
    pub top_hotspots: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeSummary {
    pub rust_files_scanned: usize,
    pub rust_files_parse_failed: usize,
    pub total_loc: u64,
    pub total_error_masking: u64,
    pub total_suppression_attrs: u64,
    pub total_satd_markers: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub walk_errors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TdTelemetry {
    pub schema_version: String,
    pub repo_root: String,
    pub scope: String,
    pub head_commit: Option<String>,
    pub churn_available: bool,
    pub churn_unavailable_reason: Option<String>,
    pub churn_window_days: u32,
    pub commits_scanned: u64,
    pub bot_commits_filtered: u64,
    pub summary: ProbeSummary,
    pub ratchet_baselines: RatchetBaselines,
    pub hotspots: Vec<HotspotRecord>,
    pub satd_markers: Vec<SatdMarker>,
}

fn normalize_rel_path(repo_root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(repo_root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

pub fn run_probe(config: &ProbeConfig) -> Result<TdTelemetry, TdProbeError> {
    if !config.repo_root.is_dir() {
        return Err(TdProbeError::InvalidRepoPath(config.repo_root.clone()));
    }
    let repo_root =
        std::fs::canonicalize(&config.repo_root).map_err(|source| TdProbeError::Io {
            path: config.repo_root.clone(),
            source,
        })?;

    let scan_root = match &config.scope {
        Some(rel) => {
            let joined = if rel.is_absolute() {
                rel.clone()
            } else {
                repo_root.join(rel)
            };
            let canonical = std::fs::canonicalize(&joined).map_err(|source| TdProbeError::Io {
                path: joined,
                source,
            })?;
            if !canonical.starts_with(&repo_root) {
                return Err(TdProbeError::ScopeEscapesRepo(canonical));
            }
            canonical
        }
        None => repo_root.clone(),
    };

    let scope_rel = normalize_rel_path(&repo_root, &scan_root).unwrap_or_default();
    let scope_label = if scope_rel.is_empty() {
        ".".to_string()
    } else {
        scope_rel
    };

    let churn: ChurnSummary = collect_churn(&repo_root, Some(&scope_label), config.window_days);
    let ratchet_baselines = collect_ratchet_baselines(&repo_root);

    let mut ast_files: Vec<FileAstMetrics> = Vec::new();
    let mut all_satd: Vec<SatdMarker> = Vec::new();
    let mut walk_errors: Vec<String> = Vec::new();
    let mut read_errors: Vec<String> = Vec::new();

    for entry in WalkDir::new(&scan_root).into_iter().filter_entry(|e| {
        if let Some(rel) = normalize_rel_path(&repo_root, e.path()) {
            !is_ignored_path(&rel)
        } else {
            true
        }
    }) {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                walk_errors.push(err.to_string());
                continue;
            }
        };
        if !entry.file_type().is_file() || !is_rust_source(entry.path()) {
            continue;
        }
        let Some(rel_path) = normalize_rel_path(&repo_root, entry.path()) else {
            continue;
        };
        if is_ignored_path(&rel_path) {
            continue;
        }
        let source = match std::fs::read_to_string(entry.path()) {
            Ok(s) => s,
            Err(err) => {
                read_errors.push(format!("{rel_path}: {err}"));
                continue;
            }
        };
        let metrics = analyze_rust_source(&rel_path, &source);
        all_satd.extend(metrics.satd_markers.clone());
        ast_files.push(metrics);
    }

    ast_files.sort_by(|a, b| a.path.cmp(&b.path));
    all_satd.sort_by(|a, b| a.file.cmp(&b.file).then_with(|| a.line.cmp(&b.line)));
    walk_errors.sort();
    read_errors.sort();

    let summary = ProbeSummary {
        rust_files_scanned: ast_files.len(),
        rust_files_parse_failed: ast_files.iter().filter(|f| !f.parse_ok).count(),
        total_loc: ast_files.iter().map(|f| f.loc).sum(),
        total_error_masking: ast_files.iter().map(|f| f.error_masking_count).sum(),
        total_suppression_attrs: ast_files.iter().map(|f| f.suppression_attr_count).sum(),
        total_satd_markers: all_satd.len(),
        walk_errors,
        read_errors,
    };

    let hotspots = rank_hotspots(&ast_files, &churn, config.top_hotspots);

    Ok(TdTelemetry {
        schema_version: "td-telemetry-v1".to_string(),
        repo_root: repo_root.to_string_lossy().into_owned(),
        scope: scope_label,
        head_commit: churn.head_commit,
        churn_available: churn.available,
        churn_unavailable_reason: churn.unavailable_reason,
        churn_window_days: churn.window_days,
        commits_scanned: churn.commits_scanned,
        bot_commits_filtered: churn.bot_commits_filtered,
        summary,
        ratchet_baselines,
        hotspots,
        satd_markers: all_satd,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_non_utf8_rust_file_in_read_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("bad.rs"), [0xff, 0xfe, 0xfd]).expect("write");
        let telemetry = run_probe(&ProbeConfig {
            repo_root: dir.path().to_path_buf(),
            scope: None,
            window_days: 30,
            top_hotspots: 10,
        })
        .expect("probe runs");
        assert_eq!(telemetry.summary.rust_files_scanned, 0);
        assert_eq!(telemetry.summary.read_errors.len(), 1);
        assert!(telemetry.summary.read_errors[0].contains("bad.rs"));
    }
}
