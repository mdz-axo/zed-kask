//! Structured subagent feedback for `spawn_agent`.
//!
//! A delegated task returns more than prose: the subagent's self-assessed
//! status, supporting evidence, and unresolved issues. This module owns that
//! contract — the instruction appended to delegated messages, the
//! sentinel-delimited report block, and fail-soft parsing of the subagent's
//! final message.
//!
//! The pattern is adapted from Sage-A1.5's orchestration protocol
//! (arXiv:2610.28578, Fig. 5): each subagent returns an answer, a status, and
//! evidence with remaining gaps. The fields are **claims reported by the
//! subagent, never verified facts** — D128 classifies `spawn_agent` output as
//! untrusted, so the harness must not treat a self-reported `ok` as a check.
//!
//! Parsing is fail-soft by construction: a missing, malformed, or partial
//! report never turns a completed subagent run into a tool error. The raw
//! final message is always preserved as the answer fallback.

use serde::{Deserialize, Serialize};

/// Marker the subagent is asked to place immediately before its report block.
/// The last occurrence wins, so a report quoted earlier in the answer cannot
/// shadow the real one.
pub(crate) const REPORT_SENTINEL: &str = "<!-- subagent-report -->";

/// The subagent's self-assessed outcome. `Unknown` is the fail-soft default
/// when no report block is present or its status is unrecognized.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentReportStatus {
    Ok,
    #[default]
    Unknown,
    InsufficientEvidence,
    Conflict,
    Ambiguous,
}

/// One piece of evidence the subagent offers for a claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentEvidence {
    /// Source address (URL or path) the claim rests on.
    pub(crate) source: String,
    /// Quote or summary supporting the claim.
    pub(crate) snippet: String,
    /// The claim this evidence supports.
    pub(crate) supports: String,
}

/// The structured final result of a delegated task.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SubagentReport {
    pub(crate) status: SubagentReportStatus,
    #[serde(default)]
    pub(crate) evidence: Vec<SubagentEvidence>,
    #[serde(default)]
    pub(crate) unresolved_issues: Vec<String>,
    /// The subagent's answer: the report's `answer` field when present and
    /// non-empty, otherwise the raw final message.
    pub(crate) answer: String,
}

/// The contract appended to every delegated message. It asks for a
/// sentinel-delimited JSON block so the parser never mistakes an ordinary
/// code fence in the answer for the report.
pub(crate) fn report_instruction() -> &'static str {
    "\n\nWhen you finish, end your final message with a report block exactly in this form:\n\
     <!-- subagent-report -->\n\
     ```json\n\
     {\"answer\": \"<self-contained answer>\", \"status\": \"ok|unknown|insufficient_evidence|conflict|ambiguous\", \
     \"evidence\": [{\"source\": \"<url or path>\", \"snippet\": \"<quote or summary>\", \"supports\": \"<claim>\"}], \
     \"unresolved_issues\": [\"<remaining gap>\"]}\n\
     ```\n\
     Use status \"ok\" only when the answer is complete and supported; \"insufficient_evidence\" when you could not verify it; \"conflict\" when sources disagree; \"ambiguous\" when the task is unclear; \"unknown\" otherwise. This report is your self-assessment, not a verification."
}

/// Extract the report from the subagent's final message.
///
/// Fail-soft: any missing or malformed piece falls back to the raw text with
/// `Unknown` status. The function never errors and never discards the answer.
pub(crate) fn parse_subagent_report(raw: &str) -> SubagentReport {
    let fallback = || SubagentReport {
        status: SubagentReportStatus::Unknown,
        evidence: Vec::new(),
        unresolved_issues: Vec::new(),
        answer: raw.to_string(),
    };

    let Some(json_text) = extract_report_json(raw) else {
        return fallback();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json_text) else {
        return fallback();
    };

    let status = value
        .get("status")
        .and_then(|status| status.as_str())
        .map(parse_status)
        .unwrap_or_default();
    let answer = value
        .get("answer")
        .and_then(|answer| answer.as_str())
        .filter(|answer| !answer.is_empty())
        .unwrap_or(raw)
        .to_string();
    let evidence = value
        .get("evidence")
        .and_then(|evidence| evidence.as_array())
        .map(|items| items.iter().filter_map(parse_evidence).collect())
        .unwrap_or_default();
    let unresolved_issues = value
        .get("unresolved_issues")
        .and_then(|issues| issues.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|issue| issue.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    SubagentReport {
        status,
        evidence,
        unresolved_issues,
        answer,
    }
}

fn parse_status(status: &str) -> SubagentReportStatus {
    match status.trim().to_ascii_lowercase().as_str() {
        "ok" => SubagentReportStatus::Ok,
        "insufficient_evidence" => SubagentReportStatus::InsufficientEvidence,
        "conflict" => SubagentReportStatus::Conflict,
        "ambiguous" => SubagentReportStatus::Ambiguous,
        _ => SubagentReportStatus::Unknown,
    }
}

fn parse_evidence(value: &serde_json::Value) -> Option<SubagentEvidence> {
    Some(SubagentEvidence {
        source: value.get("source")?.as_str()?.to_string(),
        snippet: value.get("snippet")?.as_str()?.to_string(),
        supports: value.get("supports")?.as_str()?.to_string(),
    })
}

/// The JSON text between the last sentinel's ```json fence and its closing
/// fence. Scans for a line whose trimmed content is ```` ``` ```` so backtick
/// fences embedded inside JSON string values do not truncate the report (GI-223).
fn extract_report_json(raw: &str) -> Option<&str> {
    let sentinel_at = raw.rfind(REPORT_SENTINEL)?;
    let after_sentinel = &raw[sentinel_at + REPORT_SENTINEL.len()..];
    let fence_at = after_sentinel.find("```json")?;
    let after_fence = &after_sentinel[fence_at + "```json".len()..];
    let mut offset = 0usize;
    let mut close_at = None;
    for line in after_fence.split_inclusive('\n') {
        if line.trim() == "```" {
            close_at = Some(offset);
            break;
        }
        offset += line.len();
    }
    let close_at = close_at.or_else(|| after_fence.rfind("```"))?;
    Some(after_fence[..close_at].trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report_block(json: &str) -> String {
        format!("{REPORT_SENTINEL}\n```json\n{json}\n```")
    }

    #[test]
    fn well_formed_report_parses_all_fields() {
        let raw = format!(
            "Investigated the claim.\n\n{}",
            report_block(
                r#"{
                    "answer": "The claim holds.",
                    "status": "ok",
                    "evidence": [{
                        "source": "https://example.com/spec",
                        "snippet": "section 4 states the invariant",
                        "supports": "The claim holds."
                    }],
                    "unresolved_issues": ["one edge case remains"]
                }"#
            )
        );

        let report = parse_subagent_report(&raw);
        assert_eq!(report.status, SubagentReportStatus::Ok);
        assert_eq!(report.answer, "The claim holds.");
        assert_eq!(
            report.evidence,
            vec![SubagentEvidence {
                source: "https://example.com/spec".into(),
                snippet: "section 4 states the invariant".into(),
                supports: "The claim holds.".into(),
            }]
        );
        assert_eq!(
            report.unresolved_issues,
            vec!["one edge case remains".to_string()]
        );
    }

    #[test]
    fn missing_report_falls_back_to_raw_answer_and_unknown_status() {
        let raw = "No report block here, just the answer.";
        let report = parse_subagent_report(raw);
        assert_eq!(report.status, SubagentReportStatus::Unknown);
        assert_eq!(report.answer, raw);
        assert!(report.evidence.is_empty());
        assert!(report.unresolved_issues.is_empty());
    }

    #[test]
    fn malformed_json_falls_back_without_error() {
        let raw = format!("Answer first.\n\n{}", report_block("{not json"));
        let report = parse_subagent_report(&raw);
        assert_eq!(report.status, SubagentReportStatus::Unknown);
        assert_eq!(report.answer, raw);
    }

    #[test]
    fn unknown_status_maps_to_unknown_and_keeps_other_fields() {
        let raw = report_block(
            r#"{
                "answer": "Partial.",
                "status": "very_confident",
                "evidence": [],
                "unresolved_issues": ["needs review"]
            }"#,
        );
        let report = parse_subagent_report(&raw);
        assert_eq!(report.status, SubagentReportStatus::Unknown);
        assert_eq!(report.answer, "Partial.");
        assert_eq!(report.unresolved_issues, vec!["needs review".to_string()]);
    }

    #[test]
    fn last_report_block_wins() {
        let raw = format!(
            "{}\n\nRevised answer.\n\n{}",
            report_block(r#"{"answer": "first", "status": "unknown"}"#),
            report_block(r#"{"answer": "second", "status": "ok"}"#)
        );
        let report = parse_subagent_report(&raw);
        assert_eq!(report.answer, "second");
        assert_eq!(report.status, SubagentReportStatus::Ok);
    }

    #[test]
    fn json_fence_without_sentinel_is_ignored() {
        let raw = "Here is code:\n```json\n{\"answer\": \"not a report\"}\n```";
        let report = parse_subagent_report(raw);
        assert_eq!(report.status, SubagentReportStatus::Unknown);
        assert_eq!(report.answer, raw);
    }

    #[test]
    fn empty_answer_field_falls_back_to_raw() {
        let raw = format!(
            "Full text.\n\n{}",
            report_block(r#"{"answer": "", "status": "ok"}"#)
        );
        let report = parse_subagent_report(&raw);
        assert_eq!(report.status, SubagentReportStatus::Ok);
        assert_eq!(report.answer, raw);
    }

    #[test]
    fn partial_evidence_items_are_skipped_not_fatal() {
        let raw = report_block(
            r#"{
                "answer": "Done.",
                "status": "ok",
                "evidence": [
                    {"source": "https://example.com", "snippet": "s", "supports": "c"},
                    {"source": "missing fields"}
                ]
            }"#,
        );
        let report = parse_subagent_report(&raw);
        assert_eq!(report.evidence.len(), 1);
        assert_eq!(report.evidence[0].source, "https://example.com");
    }

    #[test]
    fn report_instruction_carries_the_sentinel_and_status_vocabulary() {
        let instruction = report_instruction();
        assert!(instruction.contains(REPORT_SENTINEL));
        for status in [
            "ok",
            "unknown",
            "insufficient_evidence",
            "conflict",
            "ambiguous",
        ] {
            assert!(instruction.contains(status), "missing status {status}");
        }
    }
}
