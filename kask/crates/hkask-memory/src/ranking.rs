//! Recall ranking policy — the ordering half of memory recall.
//!
//! The bridge owns candidate collection, privacy/author filtering, and the
//! decay-clock touch. This module owns the policy that turns those candidates
//! into an ordered, truncated result. Keeping the policy here makes it
//! independently testable and replaceable without changing memory semantics.
//!
//! The production policy is the deterministic heuristic that previously lived
//! inline in `RealMemoryPort::recall_from_blocking`:
//!
//! `score = relevance_score × confidence × (1 + min(connectedness × 0.1, 0.5))`
//!
//! Equal scores preserve insertion order (the stable `sort_by` behavior the
//! bridge relied on). No learned ranker is wired by this module.

use hkask_storage::HMemId;
use hkask_types::MemorySnippet;

/// One recall candidate presented to the ranking policy.
#[derive(Debug, Clone)]
pub struct RankCandidate {
    pub snippet: MemorySnippet,
    pub h_mem_id: HMemId,
    /// Co-occurrence count for the candidate's entity in the store being
    /// recalled. The bridge computes this once per unique entity.
    pub connectedness: u64,
}

/// One ranked candidate. `score` is the policy's ordering value.
#[derive(Debug, Clone)]
pub struct RankedCandidate {
    pub snippet: MemorySnippet,
    pub h_mem_id: HMemId,
    pub score: f64,
}

/// The recall ordering policy.
///
/// Implementations must be deterministic for a given candidate order and
/// must return at most `limit` candidates. The bridge touches only the
/// survivors, so truncation here is also the injection boundary.
pub trait RecallRanker: Send + Sync {
    fn rank(&self, candidates: Vec<RankCandidate>, limit: usize) -> Vec<RankedCandidate>;
}

/// The production heuristic: relevance × confidence × capped connectedness.
#[derive(Debug, Default, Clone, Copy)]
pub struct HeuristicRanker;

impl RecallRanker for HeuristicRanker {
    fn rank(&self, candidates: Vec<RankCandidate>, limit: usize) -> Vec<RankedCandidate> {
        let mut ranked: Vec<RankedCandidate> = candidates
            .into_iter()
            .map(|candidate| {
                let connectedness_bonus = (candidate.connectedness as f64 * 0.1).min(0.5);
                let score = candidate.snippet.relevance_score
                    * candidate.snippet.confidence
                    * (1.0 + connectedness_bonus);
                RankedCandidate {
                    snippet: candidate.snippet,
                    h_mem_id: candidate.h_mem_id,
                    score,
                }
            })
            .collect();

        // Stable sort: equal scores keep the candidate assembly order, exactly
        // as the bridge's previous inline `sort_by` did.
        ranked.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        ranked.truncate(limit);
        ranked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(
        entity: &str,
        relevance: f64,
        confidence: f64,
        connectedness: u64,
    ) -> RankCandidate {
        RankCandidate {
            snippet: MemorySnippet {
                text: format!("{entity} text"),
                entity: entity.to_string(),
                confidence,
                relevance_score: relevance,
            },
            h_mem_id: HMemId::new(),
            connectedness,
        }
    }

    #[test]
    fn heuristic_matches_the_legacy_formula() {
        let ranked = HeuristicRanker.rank(
            vec![
                candidate("low", 0.5, 0.5, 0),
                candidate("high", 0.9, 0.8, 5),
                candidate("capped", 0.9, 0.8, 50),
            ],
            10,
        );

        assert_eq!(ranked.len(), 3);
        assert_eq!(ranked[0].snippet.entity, "high");
        assert_eq!(ranked[1].snippet.entity, "capped");
        assert_eq!(ranked[2].snippet.entity, "low");

        let high = ranked
            .iter()
            .find(|item| item.snippet.entity == "high")
            .expect("high candidate");
        assert!((high.score - (0.9 * 0.8 * 1.5)).abs() < f64::EPSILON);

        let capped = ranked
            .iter()
            .find(|item| item.snippet.entity == "capped")
            .expect("capped candidate");
        assert!(
            (capped.score - high.score).abs() < f64::EPSILON,
            "connectedness above 5 must not increase the bonus"
        );
    }

    #[test]
    fn equal_scores_preserve_insertion_order() {
        let first = candidate("first", 0.5, 0.5, 0);
        let second = candidate("second", 0.5, 0.5, 0);
        let ranked = HeuristicRanker.rank(vec![first, second], 10);

        assert_eq!(ranked[0].snippet.entity, "first");
        assert_eq!(ranked[1].snippet.entity, "second");
    }

    #[test]
    fn truncates_to_limit_after_ordering() {
        let ranked = HeuristicRanker.rank(
            vec![
                candidate("low", 0.1, 0.1, 0),
                candidate("high", 0.9, 0.9, 0),
                candidate("middle", 0.5, 0.5, 0),
            ],
            2,
        );

        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].snippet.entity, "high");
        assert_eq!(ranked[1].snippet.entity, "middle");
    }

    #[test]
    fn zero_limit_returns_no_candidates() {
        let ranked = HeuristicRanker.rank(vec![candidate("only", 1.0, 1.0, 0)], 0);
        assert!(ranked.is_empty());
    }
}
