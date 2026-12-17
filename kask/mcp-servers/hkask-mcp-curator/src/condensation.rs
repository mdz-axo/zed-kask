//! Read-only condensation-candidate scan — the detection half of the
//! therapy condensation loop.
//!
//! The knowledge layer is additive-only (memory-system-specification.md §6):
//! distillation never edits or deletes a lesson, and near-duplicate
//! formulations are explicitly out of scope for the write path
//! (`distillation.rs` `prepare_lesson`). Left unmeasured, same-key
//! reformulations accumulate silently across threads. This pass is the
//! measurement: at most once per day it groups knowledge-layer lessons by
//! (entity, attribute), scores each cluster with average pairwise embedding
//! cosine over the vectors the write path already stored (no inference
//! calls), falling back to token Jaccard when no unique largest model cohort
//! has at least two vectors, and writes one `curator-process` record
//! (`condensation_candidates_<yyyy-mm-dd>`) for the therapy skill to consume.
//!
//! It never edits or deletes a lesson. Every condensation remains a
//! user-approved therapy proposal. Pinned by
//! `scan_adds_only_its_process_record`.

use crate::CuratorDb;
use hkask_memory::MemoryStore;
use hkask_storage::{HMem, Provenance};
use hkask_types::regulation::RegulationSpan;
use hkask_types::{Confidence, InferenceProvenance, Visibility, WebID};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Minimum rows under one (entity, attribute) key before it is a cluster.
pub(crate) const MIN_CLUSTER_SIZE: usize = 3;
/// Ceiling on the clusters reported in the record, largest first. Every
/// detected cluster is reported; the ceiling only keeps the record from
/// growing without limit.
pub(crate) const MAX_REPORTED_CLUSTERS: usize = 5000;
/// Sample h_mem ids carried per reported cluster.
pub(crate) const MAX_SAMPLE_IDS: usize = 5;
/// Texts compared per cluster (bounds the pairwise work on a large cluster).
const MAX_SIMILARITY_TEXTS: usize = 50;
/// Average pairwise token-Jaccard at or above which a cluster is classified
/// `near_duplicate` when embeddings are unavailable. A heuristic, labeled as
/// such in the record.
pub(crate) const NEAR_DUPLICATE_JACCARD: f64 = 0.5;
/// Average pairwise embedding cosine at or above which a cluster is a
/// high-confidence `near_duplicate`.
pub(crate) const NEAR_DUPLICATE_COSINE: f64 = 0.75;
/// Average pairwise embedding cosine at or above which a cluster is
/// `related` — review-worthy, but not a high-confidence duplicate.
pub(crate) const RELATED_COSINE: f64 = 0.5;
/// Lexical-Jaccard floor for the `related` band when embeddings are
/// unavailable (paraphrases share fewer tokens than meanings).
pub(crate) const RELATED_JACCARD: f64 = 0.25;

const RECORD_ENTITY: &str = "curator-process";
const RECORD_PREFIX: &str = "condensation_candidates_";

#[derive(Debug, Default, PartialEq)]
pub(crate) struct CondensationOutcome {
    pub knowledge_rows: usize,
    pub private_rows_excluded: usize,
    pub clusters_total: usize,
    pub rows_in_clusters: usize,
    pub near_duplicate_clusters: usize,
    pub related_clusters: usize,
    pub record_written: bool,
    pub skipped_same_day: bool,
}

#[derive(Debug)]
struct Cluster {
    entity: String,
    attribute: String,
    count: usize,
    sample_ids: Vec<String>,
    token_sets: Vec<HashSet<String>>,
    vectors: Vec<(String, Vec<f32>)>,
}

impl Cluster {
    fn new(entity: String, attribute: String) -> Self {
        Self {
            entity,
            attribute,
            count: 0,
            sample_ids: Vec::new(),
            token_sets: Vec::new(),
            vectors: Vec::new(),
        }
    }

    fn average_jaccard(&self) -> Option<f64> {
        if self.token_sets.len() < 2 {
            return None;
        }
        let mut total = 0.0;
        let mut pairs = 0usize;
        for (index, left) in self.token_sets.iter().enumerate() {
            for right in &self.token_sets[index + 1..] {
                total += jaccard(left, right);
                pairs += 1;
            }
        }
        (pairs > 0).then(|| total / pairs as f64)
    }

    fn average_cosine(&self) -> Option<f64> {
        // A tie has no uniquely supported model. Let the lexical path decide.
        let mut model_counts: HashMap<&str, usize> = HashMap::new();
        for (model, _) in &self.vectors {
            *model_counts.entry(model.as_str()).or_insert(0) += 1;
        }
        let largest = *model_counts.values().max()?;
        if largest < 2 {
            return None;
        }
        let mut leaders = model_counts
            .into_iter()
            .filter(|(_, count)| *count == largest);
        let (model, _) = leaders.next()?;
        if leaders.next().is_some() {
            return None;
        }
        let same_model: Vec<_> = self
            .vectors
            .iter()
            .filter(|(candidate, _)| candidate == model)
            .map(|(_, vector)| vector)
            .collect();
        let mut total = 0.0;
        let mut pairs = 0usize;
        for (index, left) in same_model.iter().enumerate() {
            for right in &same_model[index + 1..] {
                total += cosine(left, right);
                pairs += 1;
            }
        }
        (pairs > 0).then(|| total / pairs as f64)
    }

    /// Prefer a unique largest embedding cohort, then token Jaccard, then no score.
    fn similarity(&self) -> (&'static str, Option<f64>) {
        if let Some(score) = self.average_cosine() {
            ("embedding", Some(score))
        } else if let Some(score) = self.average_jaccard() {
            ("lexical", Some(score))
        } else {
            ("none", None)
        }
    }

    fn classification(similarity: (&str, Option<f64>)) -> &'static str {
        match similarity {
            ("embedding", Some(score)) if score >= NEAR_DUPLICATE_COSINE => "near_duplicate",
            ("embedding", Some(score)) if score >= RELATED_COSINE => "related",
            ("lexical", Some(score)) if score >= NEAR_DUPLICATE_JACCARD => "near_duplicate",
            ("lexical", Some(score)) if score >= RELATED_JACCARD => "related",
            (_, Some(_)) => "distinct_lessons",
            (_, None) => "insufficient_text",
        }
    }
}

/// Timer entry point: resolve the store and run the daily scan.
pub(crate) fn run_condensation_scan(
    db: &CuratorDb,
    webid: WebID,
    now: chrono::DateTime<chrono::Utc>,
) -> CondensationOutcome {
    let stores = db.get();
    let Some(memory) = stores.memory.as_ref() else {
        tracing::warn!(
            target: "hkask.mcp.curator.condensation",
            "Curator memory store unavailable — condensation scan skipped (store self-heals on next open)"
        );
        return CondensationOutcome::default();
    };
    scan_and_record(memory, webid, now)
}

/// The scan itself, over an open store. Writes at most one process record
/// per UTC day; never mutates a lesson.
fn scan_and_record(
    memory: &MemoryStore,
    webid: WebID,
    now: chrono::DateTime<chrono::Utc>,
) -> CondensationOutcome {
    let date = now.format("%Y-%m-%d").to_string();
    let attribute = format!("{RECORD_PREFIX}{date}");

    let existing = match memory.h_mems_by_entity(RECORD_ENTITY) {
        Ok(existing) => existing,
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.curator.condensation",
                %error,
                "Failed to read curator-process records — condensation scan skipped"
            );
            return CondensationOutcome::default();
        }
    };
    if existing.iter().any(|record| record.attribute == attribute) {
        return CondensationOutcome {
            skipped_same_day: true,
            ..CondensationOutcome::default()
        };
    }

    // The empty prefix is the storage layer's match-all fallback; the
    // wrapper caps the read at 100_000 rows and warns on a full page.
    let rows = match memory.h_mems_by_entity_prefix("") {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.curator.condensation",
                %error,
                "Failed to read memory for the condensation scan"
            );
            return CondensationOutcome::default();
        }
    };

    // Existing embeddings, keyed by (entity_ref, canonical passage). The
    // scan makes no inference calls: it reuses the vectors the write path
    // already stored. The cluster decides whether the embedding evidence is usable.
    let mut vectors: HashMap<(String, String), (String, Vec<f32>)> = HashMap::new();
    match memory.all_embeddings_with_text() {
        Ok(embeddings) => {
            for (entity_ref, vector, passage, model) in embeddings {
                if let Some(passage) = passage {
                    vectors.insert((entity_ref, passage), (model, vector));
                }
            }
        }
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.curator.condensation",
                %error,
                "Failed to read embeddings — condensation scan falls back to lexical similarity"
            );
        }
    }

    let mut outcome = CondensationOutcome::default();
    let mut clusters: BTreeMap<(String, String), Cluster> = BTreeMap::new();
    for row in &rows {
        // Knowledge lessons are bare lowercase-hyphen slugs. System records
        // (`curator:thread:`, `skill_use_issue:`, `kanban:`, …) and the
        // curator's own process records are not lessons.
        if row.entity.contains(':') || row.entity == RECORD_ENTITY {
            continue;
        }
        if row.inference_provenance == InferenceProvenance::PrivateInference {
            outcome.private_rows_excluded += 1;
            continue;
        }
        outcome.knowledge_rows += 1;
        let key = (row.entity.to_string(), row.attribute.clone());
        let cluster = clusters
            .entry(key.clone())
            .or_insert_with(|| Cluster::new(key.0, key.1));
        cluster.count += 1;
        if cluster.sample_ids.len() < MAX_SAMPLE_IDS {
            cluster.sample_ids.push(row.id.to_string());
        }
        if cluster.token_sets.len() < MAX_SIMILARITY_TEXTS {
            if let Some(text) = row.value.get("text").and_then(|value| value.as_str()) {
                cluster.token_sets.push(token_set(text));
            }
        }
        if cluster.vectors.len() < MAX_SIMILARITY_TEXTS {
            if let Some(passage) = hkask_memory::semantic_passage_for_h_mem(row) {
                if let Some((model, vector)) = vectors.get(&(row.entity.to_string(), passage)) {
                    cluster.vectors.push((model.clone(), vector.clone()));
                }
            }
        }
    }

    let mut flagged: Vec<&Cluster> = clusters
        .values()
        .filter(|cluster| cluster.count >= MIN_CLUSTER_SIZE)
        .collect();
    flagged.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.entity.cmp(&right.entity))
            .then_with(|| left.attribute.cmp(&right.attribute))
    });

    outcome.clusters_total = flagged.len();
    outcome.rows_in_clusters = flagged.iter().map(|cluster| cluster.count).sum();
    let mut reported = Vec::new();
    for cluster in flagged {
        let (basis, score) = cluster.similarity();
        let classification = Cluster::classification((basis, score));
        match classification {
            "near_duplicate" => outcome.near_duplicate_clusters += 1,
            "related" => outcome.related_clusters += 1,
            _ => {}
        }
        if reported.len() < MAX_REPORTED_CLUSTERS {
            let jaccard = match basis {
                "embedding" => cluster.average_jaccard(),
                _ => score,
            };
            reported.push(serde_json::json!({
                "entity": cluster.entity,
                "attribute": cluster.attribute,
                "count": cluster.count,
                "classification": classification,
                "similarity_basis": basis,
                "similarity": score.map(|value| (value * 1000.0).round() / 1000.0),
                "avg_jaccard": jaccard.map(|value| (value * 1000.0).round() / 1000.0),
                "sample_ids": cluster.sample_ids,
            }));
        }
    }

    let text = format!(
        "Condensation-candidate scan {date}: {} duplicate-key clusters ({} rows) across {} knowledge lessons; {} near-duplicate and {} related clusters are condensation candidates for therapy.",
        outcome.clusters_total,
        outcome.rows_in_clusters,
        outcome.knowledge_rows,
        outcome.near_duplicate_clusters,
        outcome.related_clusters,
    );
    let recall_text = format!(
        "condensation candidates {date}: {} clusters, {} near-duplicate, {} related",
        outcome.clusters_total, outcome.near_duplicate_clusters, outcome.related_clusters
    );
    let value = serde_json::json!({
        "text": text,
        "recall_text": recall_text,
        "scanned_at": now.to_rfc3339(),
        "knowledge_rows": outcome.knowledge_rows,
        "private_rows_excluded": outcome.private_rows_excluded,
        "clusters_total": outcome.clusters_total,
        "rows_in_clusters": outcome.rows_in_clusters,
        "near_duplicate_clusters": outcome.near_duplicate_clusters,
        "related_clusters": outcome.related_clusters,
        "min_cluster_size": MIN_CLUSTER_SIZE,
        "near_duplicate_jaccard": NEAR_DUPLICATE_JACCARD,
        "near_duplicate_cosine": NEAR_DUPLICATE_COSINE,
        "related_cosine": RELATED_COSINE,
        "related_jaccard": RELATED_JACCARD,
        "clusters": reported,
    });
    let record = HMem::new(RECORD_ENTITY, &attribute, value, webid)
        // Write invariant 7: tagged as written — a platform record of one
        // execution of the condensation-scan procedure (process axis).
        .with_ontology(hkask_types::HMemOntology::process(
            "condensation-scan",
            "scan",
            "curator-mcp:condensation",
        ))
        .with_confidence(Confidence::new(0.5))
        .with_visibility(Visibility::Shared)
        // A platform record of what the scan measured — not a synthesis.
        .with_provenance(Provenance::ToolObserved);
    match memory.store(record) {
        Ok(()) => {
            outcome.record_written = true;
            RegulationSpan::Curation.emit("condensation_scanned");
        }
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.curator.condensation",
                %error,
                "Failed to write the condensation-candidate record"
            );
        }
    }
    outcome
}

fn token_set(text: &str) -> HashSet<String> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|token| token.len() > 2)
        .map(str::to_lowercase)
        .collect()
}

fn jaccard(left: &HashSet<String>, right: &HashSet<String>) -> f64 {
    let union = left.union(right).count();
    if union == 0 {
        return 1.0;
    }
    left.intersection(right).count() as f64 / union as f64
}

fn cosine(left: &[f32], right: &[f32]) -> f64 {
    if left.len() != right.len() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut left_norm = 0.0f32;
    let mut right_norm = 0.0f32;
    for (left, right) in left.iter().zip(right) {
        dot += left * right;
        left_norm += left * left;
        right_norm += right * right;
    }
    if left_norm == 0.0 || right_norm == 0.0 {
        return 0.0;
    }
    (dot / (left_norm.sqrt() * right_norm.sqrt())) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use hkask_storage::database::sqlite::SqliteDriver;
    use hkask_storage::{EmbeddingStore, HMemStore};
    use std::sync::Arc;

    fn test_store() -> MemoryStore {
        let driver = SqliteDriver::in_memory_driver();
        let h_mem_store = HMemStore::from_driver(Arc::clone(&driver));
        let embedding = EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim())
            .expect("embeddings");
        MemoryStore::new(h_mem_store, embedding)
    }

    fn webid() -> WebID {
        WebID::from_persona(b"curator")
    }

    fn store_lesson(store: &MemoryStore, entity: &str, attribute: &str, text: &str) {
        let lesson = HMem::new_fixture(
            entity,
            attribute,
            serde_json::json!({ "text": text }),
            webid(),
        )
        .with_confidence(Confidence::new(0.5));
        store.store(lesson).expect("store lesson");
    }

    fn fixed_now() -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap()
    }

    #[test]
    fn scan_adds_only_its_process_record() {
        let store = test_store();
        for text in [
            "alpha beta gamma delta",
            "alpha beta gamma epsilon",
            "alpha beta gamma zeta",
        ] {
            store_lesson(&store, "test-lesson", "shared-key", text);
        }
        // Below the cluster threshold.
        store_lesson(&store, "other-lesson", "pair-key", "one two three");
        store_lesson(&store, "other-lesson", "pair-key", "one two four");
        let before = store.h_mem_count().expect("count before");

        let outcome = scan_and_record(&store, webid(), fixed_now());

        assert_eq!(outcome.clusters_total, 1);
        assert_eq!(outcome.rows_in_clusters, 3);
        assert_eq!(outcome.near_duplicate_clusters, 1);
        assert!(outcome.record_written);
        assert_eq!(
            store.h_mem_count().expect("count after"),
            before + 1,
            "the scan adds only its process record — no lesson is edited or deleted"
        );
        let records = store.h_mems_by_entity(RECORD_ENTITY).expect("records");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].attribute, format!("{RECORD_PREFIX}2026-12-10"));
        assert!(
            records[0]
                .value
                .get("text")
                .and_then(|v| v.as_str())
                .is_some()
        );
        assert!(
            records[0]
                .value
                .get("recall_text")
                .and_then(|v| v.as_str())
                .is_some()
        );
        let clusters = records[0]
            .value
            .get("clusters")
            .and_then(|value| value.as_array())
            .expect("clusters array");
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0]["entity"], "test-lesson");
        assert_eq!(clusters[0]["count"], 3);
        assert_eq!(clusters[0]["classification"], "near_duplicate");
    }

    #[test]
    fn scan_reports_every_cluster_beyond_the_former_cap() {
        // The former cap of 50 reported clusters hid most of a live scan's
        // 232 clusters.
        let cluster_count = 232;
        let store = test_store();
        for index in 0..cluster_count {
            let entity = format!("lesson-{index}");
            for text in ["alpha beta gamma", "alpha beta delta", "alpha beta epsilon"] {
                store_lesson(&store, &entity, "shared-key", text);
            }
        }
        // One cluster with more rows than the per-cluster sample cap.
        for text in [
            "alpha beta gamma",
            "alpha beta delta",
            "alpha beta epsilon",
            "alpha beta zeta",
            "alpha beta eta",
            "alpha beta theta",
            "alpha beta iota",
        ] {
            store_lesson(&store, "lesson-wide", "shared-key", text);
        }

        let outcome = scan_and_record(&store, webid(), fixed_now());

        assert_eq!(outcome.clusters_total, cluster_count + 1);
        let records = store.h_mems_by_entity(RECORD_ENTITY).expect("records");
        let clusters = records[0]
            .value
            .get("clusters")
            .and_then(|value| value.as_array())
            .expect("clusters array");
        assert_eq!(clusters.len(), cluster_count + 1);
        let reported: HashSet<&str> = clusters
            .iter()
            .filter_map(|cluster| cluster["entity"].as_str())
            .collect();
        assert_eq!(
            reported.len(),
            cluster_count + 1,
            "each cluster is reported once"
        );
        for cluster in clusters {
            assert_eq!(cluster["attribute"], "shared-key");
            assert_eq!(cluster["classification"], "near_duplicate");
        }
        let wide = clusters
            .iter()
            .find(|cluster| cluster["entity"] == "lesson-wide")
            .expect("the wide cluster is reported");
        assert_eq!(wide["count"], 7);
        assert_eq!(
            wide["sample_ids"].as_array().map(Vec::len),
            Some(MAX_SAMPLE_IDS)
        );
    }

    #[test]
    fn same_day_rerun_skips_and_next_day_writes() {
        let store = test_store();
        for text in ["alpha beta gamma", "alpha beta delta", "alpha beta epsilon"] {
            store_lesson(&store, "test-lesson", "shared-key", text);
        }
        let day_one = fixed_now();
        let first = scan_and_record(&store, webid(), day_one);
        assert!(first.record_written);

        let same_day = scan_and_record(&store, webid(), day_one + chrono::Duration::hours(2));
        assert!(same_day.skipped_same_day);
        assert_eq!(
            store
                .h_mems_by_entity(RECORD_ENTITY)
                .expect("records")
                .len(),
            1
        );

        let next_day = scan_and_record(&store, webid(), day_one + chrono::Duration::days(1));
        assert!(next_day.record_written);
        assert_eq!(
            store
                .h_mems_by_entity(RECORD_ENTITY)
                .expect("records")
                .len(),
            2
        );
    }

    #[test]
    fn private_and_system_rows_are_excluded() {
        let store = test_store();
        for text in ["alpha beta gamma", "alpha beta delta", "alpha beta epsilon"] {
            store_lesson(&store, "test-lesson", "shared-key", text);
        }
        let private = HMem::new_fixture(
            "private-lesson",
            "shared-key",
            serde_json::json!({ "text": "alpha beta gamma" }),
            webid(),
        )
        .with_confidence(Confidence::new(0.5))
        .with_inference_provenance(InferenceProvenance::PrivateInference);
        store.store(private).expect("private lesson");
        store_lesson(&store, "curator:thread:abc", "chunk:0", "alpha beta gamma");
        store_lesson(
            &store,
            "skill_use_issue:demo",
            "tool_failure:x",
            "alpha beta gamma",
        );
        store_lesson(
            &store,
            "curator-process",
            "therapy_session_2026-12-10",
            "alpha beta gamma",
        );

        let outcome = scan_and_record(&store, webid(), fixed_now());

        assert_eq!(outcome.knowledge_rows, 3);
        assert_eq!(outcome.private_rows_excluded, 1);
        assert_eq!(outcome.clusters_total, 1);
        assert_eq!(outcome.rows_in_clusters, 3);
    }

    #[test]
    fn distinct_lessons_under_one_key_are_not_near_duplicates() {
        let store = test_store();
        store_lesson(
            &store,
            "distinct-lesson",
            "shared-key",
            "the quick brown fox jumps over the lazy dog",
        );
        store_lesson(
            &store,
            "distinct-lesson",
            "shared-key",
            "quarterly revenue increased by twelve percent year over year",
        );
        store_lesson(
            &store,
            "distinct-lesson",
            "shared-key",
            "always verify the build provenance before deploying a release",
        );

        let outcome = scan_and_record(&store, webid(), fixed_now());

        assert_eq!(outcome.clusters_total, 1);
        assert_eq!(outcome.near_duplicate_clusters, 0);
        let records = store.h_mems_by_entity(RECORD_ENTITY).expect("records");
        let clusters = records[0]
            .value
            .get("clusters")
            .and_then(|value| value.as_array())
            .expect("clusters array");
        assert_eq!(clusters[0]["classification"], "distinct_lessons");
    }

    #[test]
    fn related_band_is_review_worthy_not_a_duplicate_verdict() {
        let store = test_store();
        // Lexical Jaccard ~0.33: above the related floor, below near-duplicate.
        store_lesson(
            &store,
            "related-lesson",
            "shared-key",
            "alpha beta gamma delta",
        );
        store_lesson(
            &store,
            "related-lesson",
            "shared-key",
            "alpha beta gamma epsilon",
        );
        store_lesson(&store, "related-lesson", "shared-key", "alpha beta zeta");

        let outcome = scan_and_record(&store, webid(), fixed_now());

        assert_eq!(outcome.clusters_total, 1);
        assert_eq!(outcome.near_duplicate_clusters, 0);
        assert_eq!(outcome.related_clusters, 1);
        let records = store.h_mems_by_entity(RECORD_ENTITY).expect("records");
        let clusters = records[0]
            .value
            .get("clusters")
            .and_then(|value| value.as_array())
            .expect("clusters array");
        assert_eq!(clusters[0]["classification"], "related");
        assert_eq!(clusters[0]["similarity_basis"], "lexical");
    }

    fn cluster_with_embedding_pair(left: &[f32], right: &[f32]) -> Cluster {
        let mut cluster = Cluster::new("lesson".into(), "shared-key".into());
        cluster.vectors = vec![
            ("test-model".into(), left.to_vec()),
            ("test-model".into(), right.to_vec()),
        ];
        cluster
    }

    #[test]
    fn embedding_classification_includes_both_cutoffs() {
        let left = [1.0; 16];
        // With four or two sign flips, the dot product is 8 or 12 and
        // the product of the norms is 16. Perturb the last negative component
        // in either direction to cross the cutoff without a rounding tie.
        for (flips, expected) in [
            (4, ["distinct_lessons", "related", "related"]),
            (2, ["related", "near_duplicate", "near_duplicate"]),
        ] {
            let mut right = [1.0; 16];
            right[16 - flips..].fill(-1.0);
            for (delta, label) in [-1.0 / 1024.0, 0.0, 1.0 / 1024.0].into_iter().zip(expected) {
                right[15] = -1.0 + delta;
                let cluster = cluster_with_embedding_pair(&left, &right);
                assert_eq!(
                    Cluster::classification(cluster.similarity()),
                    label,
                    "{flips} flips, {delta:+}"
                );
            }
        }
    }

    #[test]
    fn f32_rounding_keeps_a_borderline_embedding_pair_related() {
        let cluster =
            cluster_with_embedding_pair(&[1.0, 0.0, 0.0, 0.0], &[1.0, 1.0, 1.0, 1.0_f32.next_up()]);
        // The f32 squared norm rounds to 4; with f64 intermediates it is
        // slightly larger, placing the same input below the related cutoff.
        assert_eq!(cluster.similarity(), ("embedding", Some(0.5)));
        assert_eq!(Cluster::classification(cluster.similarity()), "related");
    }

    #[test]
    fn degenerate_embedding_pairs_score_zero_instead_of_falling_back() {
        for (left, right) in [
            (&[1.0_f32][..], &[1.0, 0.0][..]),
            (&[][..], &[][..]),
            (&[0.0][..], &[1.0][..]),
        ] {
            let mut cluster = cluster_with_embedding_pair(left, right);
            let tokens = HashSet::from(["shared".into()]);
            cluster.token_sets = vec![tokens.clone(), tokens];
            assert_eq!(cluster.similarity(), ("embedding", Some(0.0)));
            assert_eq!(
                Cluster::classification(cluster.similarity()),
                "distinct_lessons"
            );

            cluster.vectors[1].0 = "different-model".into();
            assert_eq!(cluster.similarity(), ("lexical", Some(1.0)));
            assert_eq!(
                Cluster::classification(cluster.similarity()),
                "near_duplicate"
            );
        }
    }

    #[test]
    fn embedding_similarity_averages_all_pairs_from_the_largest_model_cohort() {
        let mut cluster = Cluster::new("lesson".into(), "shared-key".into());
        cluster.vectors = vec![
            ("singleton".into(), vec![0.0, 1.0]),
            ("majority".into(), vec![1.0, 0.0]),
            ("majority".into(), vec![1.0, 0.0]),
            ("majority".into(), vec![0.0, 1.0]),
        ];

        // The majority cohort contributes one identical pair and two orthogonal pairs.
        assert_eq!(cluster.similarity(), ("embedding", Some(1.0 / 3.0)));
    }

    fn store_embedded_lesson(store: &MemoryStore, entity: &str, text: &str, model: &str, y: f32) {
        let lesson = HMem::new_fixture(
            entity,
            "shared-key",
            serde_json::json!({ "text": text }),
            webid(),
        )
        .with_confidence(Confidence::new(0.5));
        let passage = hkask_memory::semantic_passage_for_h_mem(&lesson).expect("canonical passage");
        let mut vector = vec![0.0f32; hkask_storage::embedding_dim()];
        vector[0] = 1.0;
        vector[1] = y;
        store.store(lesson).expect("store lesson");
        store
            .store_embedding(entity, &vector, model, Some(&passage))
            .expect("store embedding");
    }

    #[test]
    fn tied_model_cohorts_use_lexical_evidence_for_the_totals_and_report() {
        let store = test_store();
        for (word, model, y) in [
            ("alpha", "first", 0.0),
            ("beta", "first", 0.0),
            ("gamma", "second", 2.0),
            ("delta", "second", -2.0),
        ] {
            store_embedded_lesson(&store, "tied", &format!("shared {word}"), model, y);
        }

        let outcome = scan_and_record(&store, webid(), fixed_now());
        let records = store.h_mems_by_entity(RECORD_ENTITY).expect("records");
        let report = &records[0].value;
        assert_eq!(outcome.related_clusters, 1);
        assert_eq!(outcome.near_duplicate_clusters, 0);
        assert_eq!(report["related_clusters"], 1);
        assert_eq!(report["near_duplicate_clusters"], 0);
        assert_eq!(report["clusters"][0]["classification"], "related");
        assert_eq!(report["clusters"][0]["similarity_basis"], "lexical");
        assert_eq!(report["clusters"][0]["similarity"], 0.333);
    }

    #[test]
    fn embedding_similarity_drives_classification_when_available() {
        let store = test_store();
        for (index, text) in ["alpha beta gamma", "alpha beta delta", "alpha beta epsilon"]
            .iter()
            .enumerate()
        {
            store_embedded_lesson(
                &store,
                "embedded-lesson",
                text,
                "test-model",
                0.01 * index as f32,
            );
        }

        let outcome = scan_and_record(&store, webid(), fixed_now());

        assert_eq!(outcome.clusters_total, 1);
        assert_eq!(outcome.near_duplicate_clusters, 1);
        let records = store.h_mems_by_entity(RECORD_ENTITY).expect("records");
        let clusters = records[0]
            .value
            .get("clusters")
            .and_then(|value| value.as_array())
            .expect("clusters array");
        assert_eq!(clusters[0]["classification"], "near_duplicate");
        assert_eq!(clusters[0]["similarity_basis"], "embedding");
    }
}
