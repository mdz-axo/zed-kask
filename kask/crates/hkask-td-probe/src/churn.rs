use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use smol::process::Command;

use crate::error::TdProbeError;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileChurn {
    pub commits: u64,
    pub recent_commits_14d: u64,
    pub lines_added: u64,
    pub lines_deleted: u64,
    pub last_commit_unix: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChurnSummary {
    pub window_days: u32,
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub head_commit: Option<String>,
    pub commits_scanned: u64,
    pub bot_commits_filtered: u64,
    pub files: BTreeMap<String, FileChurn>,
}

const DEFAULT_BOT_MARKERS: &[&str] = &["[bot]", "dependabot", "renovate", "github-actions"];

const IGNORED_PATH_SEGMENTS: &[&str] = &["target", "vendor", "node_modules", ".git", ".lake"];

const IGNORED_FILENAMES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "flake.lock",
];

pub fn is_ignored_path(rel_path: &str) -> bool {
    if rel_path
        .split('/')
        .any(|segment| IGNORED_PATH_SEGMENTS.contains(&segment))
    {
        return true;
    }
    let file_name = Path::new(rel_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    IGNORED_FILENAMES.contains(&file_name)
}

fn normalize_numstat_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(open) = trimmed.find('{')
        && let Some(rel_close) = trimmed[open + 1..].find('}')
    {
        let close = open + 1 + rel_close;
        let inner = &trimmed[open + 1..close];
        if let Some((_, new_part)) = inner.split_once(" => ") {
            let prefix = &trimmed[..open];
            let suffix = &trimmed[close + 1..];
            let combined = format!("{prefix}{new_part}{suffix}");
            return combined
                .replace("//", "/")
                .trim_start_matches('/')
                .to_string();
        }
    }
    if let Some((_, new_path)) = trimmed.split_once(" => ") {
        return new_path.trim().to_string();
    }
    trimmed.to_string()
}

fn is_bot_author(author: &str) -> bool {
    let lower = author.to_ascii_lowercase();
    DEFAULT_BOT_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

fn run_git(repo_root: &Path, args: &[&str]) -> Result<String, TdProbeError> {
    let output = smol::block_on(async {
        Command::new("git")
            .arg("-C")
            .arg(repo_root)
            .arg("--no-pager")
            .args(args)
            .output()
            .await
    })
    .map_err(|source| TdProbeError::Io {
        path: repo_root.to_path_buf(),
        source,
    })?;

    if !output.status.success() {
        return Err(TdProbeError::GitCommand {
            command: format!("git {}", args.join(" ")),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn collect_churn(repo_root: &Path, scope_rel: Option<&str>, window_days: u32) -> ChurnSummary {
    let head_commit = match run_git(repo_root, &["rev-parse", "--short", "HEAD"]) {
        Ok(out) => Some(out.trim().to_string()),
        Err(err) => {
            return ChurnSummary {
                window_days,
                available: false,
                unavailable_reason: Some(err.to_string()),
                head_commit: None,
                commits_scanned: 0,
                bot_commits_filtered: 0,
                files: BTreeMap::new(),
            };
        }
    };

    let now_unix = run_git(repo_root, &["log", "-1", "--format=%ct"])
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let recent_cutoff = now_unix.saturating_sub(14 * 86_400);
    let window_start = now_unix.saturating_sub(i64::from(window_days) * 86_400);

    let since_arg = format!("--since=@{window_start}");
    let mut args = vec![
        "log",
        "--no-merges",
        &since_arg,
        "--format=@@@%ct|%an",
        "--numstat",
    ];
    if let Some(scope) = scope_rel
        && !scope.is_empty()
        && scope != "."
    {
        args.push("--");
        args.push(scope);
    }

    let log_output = match run_git(repo_root, &args) {
        Ok(out) => out,
        Err(err) => {
            return ChurnSummary {
                window_days,
                available: false,
                unavailable_reason: Some(err.to_string()),
                head_commit,
                commits_scanned: 0,
                bot_commits_filtered: 0,
                files: BTreeMap::new(),
            };
        }
    };

    let (commits_scanned, bot_commits_filtered, files) =
        parse_git_numstat(&log_output, recent_cutoff);

    ChurnSummary {
        window_days,
        available: true,
        unavailable_reason: None,
        head_commit,
        commits_scanned,
        bot_commits_filtered,
        files,
    }
}

pub fn parse_git_numstat(
    log_output: &str,
    recent_cutoff_unix: i64,
) -> (u64, u64, BTreeMap<String, FileChurn>) {
    let mut files: BTreeMap<String, FileChurn> = BTreeMap::new();
    let mut commits_scanned = 0u64;
    let mut bot_commits_filtered = 0u64;
    let mut current_ts: i64 = 0;
    let mut skip_commit = false;

    for line in log_output.lines() {
        if let Some(header) = line.strip_prefix("@@@") {
            let mut parts = header.splitn(2, '|');
            current_ts = parts
                .next()
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            let author = parts.next().unwrap_or("");
            if is_bot_author(author) {
                bot_commits_filtered += 1;
                skip_commit = true;
            } else {
                commits_scanned += 1;
                skip_commit = false;
            }
            continue;
        }

        if skip_commit || line.trim().is_empty() {
            continue;
        }

        let mut cols = line.splitn(3, '\t');
        let added_str = cols.next().unwrap_or("");
        let deleted_str = cols.next().unwrap_or("");
        let raw_path = cols.next().unwrap_or("").trim();
        let norm_path = normalize_numstat_path(raw_path);
        if norm_path.is_empty() || is_ignored_path(&norm_path) {
            continue;
        }

        let added = added_str.parse::<u64>().unwrap_or(0);
        let deleted = deleted_str.parse::<u64>().unwrap_or(0);
        let entry = files.entry(norm_path).or_default();
        entry.commits += 1;
        if current_ts >= recent_cutoff_unix {
            entry.recent_commits_14d += 1;
        }
        entry.lines_added += added;
        entry.lines_deleted += deleted;
        entry.last_commit_unix = Some(match entry.last_commit_unix {
            Some(prev) => prev.max(current_ts),
            None => current_ts,
        });
    }

    (commits_scanned, bot_commits_filtered, files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_bot_commits_and_lockfiles() {
        let log = "\
@@@1700000500|Alice
10\t2\tsrc/lib.rs
50\t10\tCargo.lock
@@@1700000400|dependabot[bot]
3\t3\tsrc/lib.rs
@@@1698000000|Bob
5\t1\tsrc/lib.rs
";
        let (scanned, bots, files) = parse_git_numstat(log, 1700000000);
        assert_eq!(scanned, 2);
        assert_eq!(bots, 1);
        assert!(!files.contains_key("Cargo.lock"));
        let lib = files.get("src/lib.rs").expect("src/lib.rs tracked");
        assert_eq!(lib.commits, 2);
        assert_eq!(lib.recent_commits_14d, 1);
        assert_eq!(lib.lines_added, 15);
        assert_eq!(lib.lines_deleted, 3);
        assert_eq!(lib.last_commit_unix, Some(1700000500));
    }

    #[test]
    fn ignores_nested_build_and_lake_directories() {
        assert!(is_ignored_path("kask/lean/.lake/build/foo.rs"));
        assert!(is_ignored_path("vendor/ardia/target/debug/lib.rs"));
        assert!(is_ignored_path("web/node_modules/pkg/index.js"));
        assert!(!is_ignored_path("kask/crates/hkask-td-probe/src/lib.rs"));
    }

    #[test]
    fn normalizes_git_numstat_rename_paths() {
        let log = "\
@@@1700000500|Alice
4\t2\tsrc/{old => new}.rs
1\t0\tcrates/{ => sub}/lib.rs
3\t1\t{old => }/root.rs
2\t1\told_top.rs => new_top.rs
";
        let (_scanned, _bots, files) = parse_git_numstat(log, 1700000000);
        assert!(files.contains_key("src/new.rs"));
        assert!(files.contains_key("crates/sub/lib.rs"));
        assert!(files.contains_key("root.rs"));
        assert!(files.contains_key("new_top.rs"));
        assert!(!files.contains_key("src/{old => new}.rs"));
    }
}
