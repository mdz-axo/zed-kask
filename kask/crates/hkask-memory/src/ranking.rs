//! Recall ordering — the ordering half of memory recall.
//!
//! Recall orders candidates by relevance only: the cosine similarity between
//! the query and the stored passage. This follows MemGPT's archival memory
//! search, which "performs vector search based on cosine similarity" and
//! returns the top-K documents by that similarity (Packer et al., 2023,
//! *MemGPT: Towards LLMs as Operating Systems*, §3.2.1, arXiv:2310.08560).
//! Relevance is the only ordering term in that model.
//!
//! This replaced the earlier heuristic
//! `relevance × confidence × (1 + min(connectedness × 0.1, 0.5))`. Its
//! confidence multiplier and co-occurrence bonus had no published source, and
//! the `memory_links` table that fed the bonus was removed with them.
//! Confidence still gates injection: the injector's `recall_min_confidence`
//! threshold filters candidates after ordering. It no longer reorders them.
//!
//! The bridge owns candidate collection, privacy and author filtering, and the
//! decay-clock touch; the curator MCP server owns its per-entity fragment cap.
//! Both order through [`rank_by_relevance`], so the two recall surfaces share
//! one ordering policy.

use std::cmp::Ordering;

/// Order `candidates` by descending `relevance` and keep the first `limit`.
///
/// The order is stable: candidates with equal relevance keep their arrival
/// order, so a semantic-leg hit wins a tie against a keyword-leg hit (the
/// bridge assembles the semantic leg first). A NaN relevance compares equal
/// to every other value, so a candidate carrying one is left in arrival order
/// instead of aborting the sort.
pub fn rank_by_relevance<T>(
    candidates: Vec<T>,
    limit: usize,
    relevance: impl Fn(&T) -> f64,
) -> Vec<T> {
    let mut ordered = candidates;
    ordered.sort_by(|a, b| {
        relevance(b)
            .partial_cmp(&relevance(a))
            .unwrap_or(Ordering::Equal)
    });
    ordered.truncate(limit);
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(entity: &str, relevance: f64, confidence: f64) -> (String, f64, f64) {
        (entity.to_string(), relevance, confidence)
    }

    fn entities(candidates: &[(String, f64, f64)]) -> Vec<&str> {
        candidates
            .iter()
            .map(|(entity, _, _)| entity.as_str())
            .collect()
    }

    #[test]
    fn orders_by_descending_relevance_and_truncates() {
        let ranked = rank_by_relevance(
            vec![
                candidate("low", 0.1, 0.9),
                candidate("high", 0.9, 0.1),
                candidate("middle", 0.5, 0.5),
            ],
            2,
            |(_, relevance, _)| *relevance,
        );

        assert_eq!(entities(&ranked), ["high", "middle"]);
    }

    #[test]
    fn confidence_does_not_reorder_candidates() {
        // Equal relevance, different confidence: arrival order is the whole
        // order. Confidence gates injection; it is not an ordering term.
        let ranked = rank_by_relevance(
            vec![
                candidate("first-low-confidence", 0.8, 0.5),
                candidate("second-high-confidence", 0.8, 1.0),
            ],
            10,
            |(_, relevance, _)| *relevance,
        );

        assert_eq!(
            entities(&ranked),
            ["first-low-confidence", "second-high-confidence"]
        );
    }

    #[test]
    fn equal_relevance_keeps_arrival_order() {
        let ranked = rank_by_relevance(
            vec![candidate("first", 0.5, 0.5), candidate("second", 0.5, 0.5)],
            10,
            |(_, relevance, _)| *relevance,
        );

        assert_eq!(entities(&ranked), ["first", "second"]);
    }

    #[test]
    fn nan_relevance_is_left_in_arrival_order() {
        let ranked = rank_by_relevance(
            vec![
                candidate("high", 0.9, 1.0),
                candidate("nan", f64::NAN, 1.0),
                candidate("low", 0.2, 1.0),
            ],
            10,
            |(_, relevance, _)| *relevance,
        );

        assert_eq!(entities(&ranked), ["high", "nan", "low"]);
    }

    #[test]
    fn zero_limit_returns_no_candidates() {
        let ranked = rank_by_relevance(vec![candidate("only", 1.0, 1.0)], 0, |(_, r, _)| *r);
        assert!(ranked.is_empty());
    }
}
