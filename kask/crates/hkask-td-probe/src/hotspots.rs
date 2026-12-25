use serde::{Deserialize, Serialize};

use crate::ast::FileAstMetrics;
use crate::churn::ChurnSummary;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotspotRecord {
    pub path: String,
    pub hotspot_score: f64,
    pub interest_probability: String,
    pub commits: u64,
    pub recent_commits_14d: u64,
    pub loc: u64,
    pub cyclomatic_complexity: u64,
    pub max_nesting_depth: u64,
    pub pub_surface_ratio: f64,
    pub error_masking_count: u64,
    pub suppression_attr_count: u64,
    pub satd_count: usize,
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

fn classify_interest_probability(churn_available: bool, commits: u64, max_commits: u64) -> String {
    if !churn_available {
        return "unmeasured".to_string();
    }
    if commits == 0 || max_commits == 0 {
        return "low".to_string();
    }
    let ratio = commits as f64 / max_commits as f64;
    if ratio >= 0.5 || commits >= 10 {
        "high".to_string()
    } else if ratio >= 0.15 || commits >= 3 {
        "medium".to_string()
    } else {
        "low".to_string()
    }
}

pub fn rank_hotspots(
    ast_files: &[FileAstMetrics],
    churn: &ChurnSummary,
    top_n: usize,
) -> Vec<HotspotRecord> {
    let max_commits = ast_files
        .iter()
        .map(|f| churn.files.get(&f.path).map_or(0, |c| c.commits))
        .max()
        .unwrap_or(0);

    let max_complexity = ast_files
        .iter()
        .map(|f| f.cyclomatic_complexity.max(1))
        .max()
        .unwrap_or(1);

    let mut records: Vec<HotspotRecord> = ast_files
        .iter()
        .map(|f| {
            let file_churn = churn.files.get(&f.path);
            let commits = file_churn.map_or(0, |c| c.commits);
            let recent_14d = file_churn.map_or(0, |c| c.recent_commits_14d);

            let churn_norm = if churn.available && max_commits > 0 {
                commits as f64 / max_commits as f64
            } else {
                0.0
            };
            let complexity_norm = f.cyclomatic_complexity as f64 / max_complexity as f64;
            let hotspot_score = round4(churn_norm * complexity_norm);

            HotspotRecord {
                path: f.path.clone(),
                hotspot_score,
                interest_probability: classify_interest_probability(
                    churn.available,
                    commits,
                    max_commits,
                ),
                commits,
                recent_commits_14d: recent_14d,
                loc: f.loc,
                cyclomatic_complexity: f.cyclomatic_complexity,
                max_nesting_depth: f.max_nesting_depth,
                pub_surface_ratio: round4(f.pub_surface_ratio),
                error_masking_count: f.error_masking_count,
                suppression_attr_count: f.suppression_attr_count,
                satd_count: f.satd_markers.len(),
            }
        })
        .collect();

    records.sort_by(|a, b| {
        b.hotspot_score
            .total_cmp(&a.hotspot_score)
            .then_with(|| b.cyclomatic_complexity.cmp(&a.cyclomatic_complexity))
            .then_with(|| a.path.cmp(&b.path))
    });
    records.truncate(top_n);
    records
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::churn::FileChurn;

    fn stub_ast(path: &str, complexity: u64) -> FileAstMetrics {
        FileAstMetrics {
            path: path.to_string(),
            parse_ok: true,
            loc: 100,
            fn_count: 5,
            cyclomatic_complexity: complexity,
            max_nesting_depth: 3,
            pub_items: 2,
            private_items: 3,
            pub_surface_ratio: 0.4,
            error_masking_count: 0,
            suppression_attr_count: 0,
            satd_markers: Vec::new(),
        }
    }

    #[test]
    fn high_churn_complex_file_outranks_untouched_complex_file() {
        let mut files = BTreeMap::new();
        files.insert(
            "src/hot.rs".to_string(),
            FileChurn {
                commits: 12,
                recent_commits_14d: 3,
                lines_added: 200,
                lines_deleted: 80,
                last_commit_unix: Some(1700000000),
            },
        );
        let churn = ChurnSummary {
            window_days: 180,
            available: true,
            unavailable_reason: None,
            head_commit: Some("abc1234".to_string()),
            commits_scanned: 12,
            bot_commits_filtered: 0,
            files,
        };
        let asts = vec![stub_ast("src/cold.rs", 50), stub_ast("src/hot.rs", 40)];
        let ranked = rank_hotspots(&asts, &churn, 10);
        assert_eq!(ranked[0].path, "src/hot.rs");
        assert_eq!(ranked[0].interest_probability, "high");
        assert_eq!(ranked[1].path, "src/cold.rs");
        assert_eq!(ranked[1].interest_probability, "low");
        assert_eq!(ranked[1].hotspot_score, 0.0);
    }

    #[test]
    fn unavailable_churn_marks_interest_unmeasured() {
        let churn = ChurnSummary {
            window_days: 180,
            available: false,
            unavailable_reason: Some("not a git repo".to_string()),
            head_commit: None,
            commits_scanned: 0,
            bot_commits_filtered: 0,
            files: BTreeMap::new(),
        };
        let asts = vec![stub_ast("src/a.rs", 25)];
        let ranked = rank_hotspots(&asts, &churn, 10);
        assert_eq!(ranked[0].interest_probability, "unmeasured");
    }
}
