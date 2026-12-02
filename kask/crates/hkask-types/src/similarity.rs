//! Vector similarity primitives shared across the kask crates
//! (corpus retrieval, federated recall, media embeddings, research evidence).
//!
//! One implementation; two published contracts:
//!
//! - [`cosine_similarity`] — signed similarity in `[-1, 1]`, `0.0` for
//!   degenerate inputs. Callers needing a `[0, 1]` relevance score (e.g.
//!   corpus retrieval ranking) clamp at their own boundary. [`cosine_distance`]
//!   is `1 - similarity` for non-degenerate pairs.
//! - [`cosine_distance`] — retrieval distance in `[0, 2]`; degenerate inputs
//!   are maximally distant (`2.0`), never silently truncated — the contract
//!   the federated-recall callers depend on.
//!
//! Computed in f64 from f32 inputs. Degenerate input (length mismatch, empty,
//! or a zero-norm side) never produces NaN.

/// Signed cosine similarity in `[-1, 1]`; `0.0` for degenerate input.
///
/// NOT clamped above or below: anti-correlated vectors score negative.
/// Callers that need a `[0, 1]` score must clamp at their own boundary and
/// say so there.
#[must_use]
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    cosine_kernel(a, b).unwrap_or(0.0)
}

/// Cosine distance in `[0, 2]`. Identical → 0, orthogonal → 1, opposite → 2,
/// degenerate (empty, mismatched length, or zero-norm side) → 2. Clamped to
/// `[0.0, 2.0]` so float error cannot push it outside the documented range.
#[must_use]
pub fn cosine_distance(a: &[f32], b: &[f32]) -> f64 {
    match cosine_kernel(a, b) {
        Some(similarity) => (1.0 - similarity).clamp(0.0, 2.0),
        None => 2.0,
    }
}

/// The shared kernel: `None` for degenerate input (length mismatch, empty,
/// or either zero-norm side), otherwise the raw similarity.
fn cosine_kernel(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum();
    let norm_a: f64 = a
        .iter()
        .map(|x| f64::from(*x) * f64::from(*x))
        .sum::<f64>()
        .sqrt();
    let norm_b: f64 = b
        .iter()
        .map(|y| f64::from(*y) * f64::from(*y))
        .sum::<f64>()
        .sqrt();
    if norm_a == 0.0 || norm_b == 0.0 {
        return None;
    }
    Some(dot / (norm_a * norm_b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_is_similar_and_zero_distance() {
        let v = [1.0_f32, 2.0, 3.0];
        assert!((cosine_similarity(&v, &v) - 1.0).abs() < 1e-12);
        assert!(cosine_distance(&v, &v) < 1e-12);
    }

    #[test]
    fn orthogonal_is_zero_similarity_and_unit_distance() {
        let v = [1.0_f32, 0.0];
        let w = [0.0_f32, 1.0];
        assert_eq!(cosine_similarity(&v, &w), 0.0);
        assert!((cosine_distance(&v, &w) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn opposite_is_negative_similarity_and_full_distance() {
        let v = [1.0_f32, 0.0];
        let w = [-1.0_f32, 0.0];
        assert!((cosine_similarity(&v, &w) - (-1.0)).abs() < 1e-12);
        assert!((cosine_distance(&v, &w) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn zero_norm_similarity_is_zero_distance_is_two() {
        let zero = [0.0_f32, 0.0];
        let v = [1.0, 1.0];
        assert_eq!(cosine_similarity(&zero, &v), 0.0);
        assert_eq!(cosine_similarity(&v, &zero), 0.0);
        assert_eq!(cosine_distance(&zero, &v), 2.0);
        assert_eq!(cosine_distance(&v, &zero), 2.0);
    }

    #[test]
    fn length_mismatch_and_empty_inputs_are_degenerate() {
        let v = [1.0_f32, 2.0, 3.0];
        assert_eq!(cosine_similarity(&v, &[1.0, 2.0]), 0.0);
        assert_eq!(cosine_distance(&v, &[1.0, 2.0]), 2.0);
        assert_eq!(cosine_similarity(&[], &[]), 0.0);
        assert_eq!(cosine_distance(&[], &[]), 2.0);
    }

    #[test]
    fn float_error_stays_clamped() {
        // An exactly-opposite pair through the 1 - dot/(na*nb) path can
        // land a hair outside [0, 2]; the clamp pins the documented range.
        let v = [f32::MIN_POSITIVE, 0.0];
        let w = [-f32::MIN_POSITIVE, 0.0];
        let d = cosine_distance(&v, &w);
        assert!((0.0..=2.0).contains(&d));
    }
}
