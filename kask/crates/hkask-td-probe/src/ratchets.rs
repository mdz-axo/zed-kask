use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatchetEntry {
    pub name: String,
    pub path: String,
    pub present: bool,
    pub count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatchetBaselines {
    pub entries: Vec<RatchetEntry>,
}

fn read_line_count_baseline(repo_root: &Path, name: &str, rel_path: &str) -> RatchetEntry {
    let full = repo_root.join(rel_path);
    match std::fs::read_to_string(&full) {
        Ok(content) => {
            let data_lines: Vec<&str> = content
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .collect();
            // Some baselines store a single integer alongside comment lines
            // (e.g. duplication-ratchet-baseline.txt), while others store one
            // path:line entry per non-comment line.
            let count = if data_lines.len() == 1
                && let Ok(single_num) = data_lines[0].parse::<u64>()
            {
                single_num
            } else {
                data_lines.len() as u64
            };
            RatchetEntry {
                name: name.to_string(),
                path: rel_path.to_string(),
                present: true,
                count: Some(count),
                read_error: None,
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => RatchetEntry {
            name: name.to_string(),
            path: rel_path.to_string(),
            present: false,
            count: None,
            read_error: None,
        },
        Err(err) => RatchetEntry {
            name: name.to_string(),
            path: rel_path.to_string(),
            present: true,
            count: None,
            read_error: Some(err.to_string()),
        },
    }
}

pub fn collect_ratchet_baselines(repo_root: &Path) -> RatchetBaselines {
    let entries = vec![
        read_line_count_baseline(
            repo_root,
            "duplication_clusters",
            "kask/scripts/duplication-ratchet-baseline.txt",
        ),
        read_line_count_baseline(
            repo_root,
            "dead_code_allows",
            "kask/scripts/dead-code-allow-baseline.txt",
        ),
        read_line_count_baseline(
            repo_root,
            "structural_traps",
            "kask/scripts/structural-traps-baseline.txt",
        ),
    ];
    RatchetBaselines { entries }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_integer_and_line_baselines_and_degrades_when_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let scripts = dir.path().join("kask/scripts");
        std::fs::create_dir_all(&scripts).expect("mkdir");
        std::fs::write(
            scripts.join("duplication-ratchet-baseline.txt"),
            "4526\n# Duplication-cluster ratchet comment\n",
        )
        .expect("write");
        std::fs::write(
            scripts.join("dead-code-allow-baseline.txt"),
            "# comment\na.rs:10\nb.rs:20\n",
        )
        .expect("write");

        let baselines = collect_ratchet_baselines(dir.path());
        assert_eq!(baselines.entries.len(), 3);
        assert_eq!(baselines.entries[0].count, Some(4526));
        assert_eq!(baselines.entries[1].count, Some(2));
        assert!(!baselines.entries[2].present);
        assert_eq!(baselines.entries[2].count, None);
        assert_eq!(baselines.entries[2].read_error, None);
    }

    #[test]
    fn distinguishes_unreadable_baseline_from_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let scripts = dir.path().join("kask/scripts");
        std::fs::create_dir_all(scripts.join("duplication-ratchet-baseline.txt")).expect("mkdir");
        let baselines = collect_ratchet_baselines(dir.path());
        let dup = &baselines.entries[0];
        assert!(dup.present);
        assert_eq!(dup.count, None);
        assert!(dup.read_error.is_some());
    }
}
