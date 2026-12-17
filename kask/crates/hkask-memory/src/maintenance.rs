//! Admission-aware memory maintenance: age prune and normalized-value dedup.
//!
//! This is the canonical home for the maintenance semantics the curator MCP
//! server previously reimplemented. The two operations differ in scope:
//!
//! - **Prune** scans the configured prefixes (or the whole store when
//!   `prefixes` is `None`), applies the age cutoff and admission filter, and
//!   hard-deletes matching rows. `limit` is ignored: prune is uncapped.
//! - **Dedup** scans the whole store, orders newest-first by `observed_at`,
//!   applies `limit` to the raw rows *before* admission, then groups by
//!   `(entity, attribute, normalized_value, inference_provenance)` and keeps
//!   the highest-confidence row per group.
//!
//! The ordering and grouping rules are load-bearing. A public call must not
//! delete a private row, and a private call must not delete a public row
//! merely because it shares a normalized value. `RowAdmission::PublicOnly`
//! is the public-call filter; `RowAdmission::All` is the private-call and
//! editor-private-store mode.

use std::collections::{HashMap, HashSet};

use hkask_storage::HMem;
use hkask_types::InferenceProvenance;

use crate::memory_store::{DedupOutcome, MemoryStore, MemoryStoreError, PruneOutcome};

/// Entity prefix holding conversation-turn storage, not knowledge facts.
pub(crate) const TURN_STORAGE_PREFIX: &str = "curator:thread:";

/// Normalize a string value for near-duplicate comparison: lowercase, strip
/// punctuation, collapse internal whitespace runs to one space, and trim the
/// ends. Two values that differ only in case, spacing, or punctuation are
/// duplicates.
fn normalize_value(value: &str) -> String {
    let lower = value.to_lowercase();
    let mut result = String::with_capacity(lower.len());
    let mut prev_was_space = false;
    for ch in lower.chars() {
        if ch.is_whitespace() {
            if !prev_was_space && !result.is_empty() {
                result.push(' ');
            }
            prev_was_space = true;
        } else if ch.is_ascii_punctuation() {
            prev_was_space = false;
        } else {
            result.push(ch);
            prev_was_space = false;
        }
    }
    result.trim_end().to_string()
}

/// Which rows a maintenance call may see and delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAdmission {
    /// Every row, including `PrivateInference` rows. Used by private call
    /// contexts and by the editor's private-store maintenance.
    All,
    /// Exclude `PrivateInference` rows. Used by public call contexts.
    PublicOnly,
}

impl RowAdmission {
    /// Whether this admission mode permits `h_mem`.
    #[must_use]
    pub fn admits(self, h_mem: &HMem) -> bool {
        match self {
            Self::All => true,
            Self::PublicOnly => h_mem.inference_provenance != InferenceProvenance::PrivateInference,
        }
    }
}

/// Scope for one maintenance pass.
///
/// `prefixes` scopes prune (`None` = whole store). Dedup always scans the
/// whole store, matching the curator's existing behavior. `limit` applies to
/// dedup only: it is the newest-raw-row bound applied before admission;
/// `None` means uncapped. Prune ignores `limit`.
#[derive(Debug, Clone)]
pub struct MaintenanceScope {
    pub prefixes: Option<Vec<String>>,
    pub max_age_days: i64,
    pub spare_recalled_within_days: Option<i64>,
    pub limit: Option<usize>,
    pub admission: RowAdmission,
}

/// Prune outcome plus the rows the admission filter excluded.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PruneReport {
    pub outcome: PruneOutcome,
    pub excluded_private: usize,
}

/// Dedup outcome plus the rows the admission filter excluded.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DedupReport {
    pub outcome: DedupOutcome,
    pub excluded_private: usize,
}

/// Scan every h_mem under `prefix`, paginating past the storage layer's
/// 100,000-row page cap.
///
/// Pages are read in `(valid_from, id)` keyset order and the next page starts
/// strictly after the last row of the previous one. A page boundary inside a
/// run of equal `valid_from` values therefore resumes inside the tie instead
/// of re-reading the same page and then advancing a timestamp cursor past the
/// remaining rows.
pub fn scan_hmems_by_prefix_uncapped(
    memory: &MemoryStore,
    prefix: &str,
) -> Result<Vec<HMem>, MemoryStoreError> {
    const PAGE_CAP: usize = 100_000;
    let mut cursor: Option<(String, String)> = None;
    let mut all = Vec::new();
    loop {
        let page = memory.h_mems_by_prefix_keyset(
            prefix,
            cursor
                .as_ref()
                .map(|(valid_from, id)| (valid_from.as_str(), id.as_str())),
            PAGE_CAP,
        )?;
        let page_len = page.len();
        if let Some(last) = page.last() {
            cursor = Some((last.observed_at.to_rfc3339(), last.id.to_string()));
        }
        all.extend(page);
        if page_len < PAGE_CAP {
            break;
        }
    }
    Ok(all)
}

impl MemoryStore {
    /// Age-prune h_mems under the scope's prefixes and admission mode.
    ///
    /// `prefixes: None` scans the whole store. `limit` is ignored: prune is
    /// uncapped, matching the curator's maintenance valve.
    pub fn prune_by_age_in_scope(
        &self,
        scope: &MaintenanceScope,
    ) -> Result<PruneReport, MemoryStoreError> {
        let now = chrono::Utc::now();
        let cutoff = now - chrono::Duration::days(scope.max_age_days);
        let spare_cutoff = scope
            .spare_recalled_within_days
            .map(|days| now - chrono::Duration::days(days));

        let raw_rows = match &scope.prefixes {
            Some(prefixes) => {
                let mut seen = HashSet::new();
                let mut out = Vec::new();
                for prefix in prefixes {
                    for row in scan_hmems_by_prefix_uncapped(self, prefix)? {
                        if seen.insert(row.id) {
                            out.push(row);
                        }
                    }
                }
                out
            }
            None => scan_hmems_by_prefix_uncapped(self, "")?,
        };

        let mut outcome = PruneOutcome {
            candidates: 0,
            deleted_count: 0,
            spared_count: 0,
            failed_count: 0,
        };
        let mut excluded_private = 0usize;

        for h_mem in raw_rows {
            if h_mem.observed_at >= cutoff {
                continue;
            }
            if !scope.admission.admits(&h_mem) {
                excluded_private += 1;
                continue;
            }
            outcome.candidates += 1;
            if let Some(ref spare_cutoff) = spare_cutoff {
                if h_mem.recalled_at > *spare_cutoff {
                    outcome.spared_count += 1;
                    continue;
                }
            }
            match self.delete_h_mem(&h_mem.id) {
                Ok(()) => outcome.deleted_count += 1,
                Err(error) => {
                    outcome.failed_count += 1;
                    tracing::warn!(
                        target: "reg.memory.maintenance",
                        %error,
                        h_mem_id = %h_mem.id,
                        "Failed to delete aged h_mem during prune_by_age_in_scope"
                    );
                }
            }
        }

        Ok(PruneReport {
            outcome,
            excluded_private,
        })
    }

    /// Deduplicate normalized string values under the scope's admission mode.
    ///
    /// Scans the whole store, orders newest-first by `observed_at`, applies
    /// `limit` to the raw rows before admission, then groups by
    /// `(entity, attribute, normalized_value, inference_provenance)` and
    /// keeps the highest-confidence row per group. `prefixes` is ignored:
    /// dedup is a whole-store hygiene operation.
    pub fn dedup_by_normalized_value_in_scope(
        &self,
        scope: &MaintenanceScope,
    ) -> Result<DedupReport, MemoryStoreError> {
        let mut all_rows = scan_hmems_by_prefix_uncapped(self, "")?;
        all_rows.sort_by_key(|row| std::cmp::Reverse(row.observed_at));
        let scanned_rows: Vec<HMem> = match scope.limit {
            Some(limit) => all_rows.into_iter().take(limit).collect(),
            None => all_rows,
        };
        let scanned = scanned_rows.len();

        let mut groups: HashMap<(String, String, String, InferenceProvenance), Vec<&HMem>> =
            HashMap::new();
        let mut skipped_non_string = 0usize;
        let mut skipped_turn_storage = 0usize;
        let mut excluded_private = 0usize;

        for h_mem in &scanned_rows {
            if !scope.admission.admits(h_mem) {
                excluded_private += 1;
                continue;
            }
            if h_mem.entity.starts_with(TURN_STORAGE_PREFIX) {
                skipped_turn_storage += 1;
                continue;
            }
            let Some(value_str) = h_mem.value.as_str() else {
                skipped_non_string += 1;
                continue;
            };
            let key = (
                h_mem.entity.to_string(),
                h_mem.attribute.clone(),
                normalize_value(value_str),
                h_mem.inference_provenance,
            );
            groups.entry(key).or_default().push(h_mem);
        }

        let mut outcome = DedupOutcome {
            scanned,
            groups_with_dupes: 0,
            deleted_count: 0,
            failed_count: 0,
            skipped_non_string,
            skipped_turn_storage,
        };

        for group in groups.values() {
            if group.len() < 2 {
                continue;
            }
            outcome.groups_with_dupes += 1;
            let mut sorted = group.clone();
            sorted.sort_by(|a, b| {
                b.confidence
                    .value()
                    .partial_cmp(&a.confidence.value())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            for h_mem in &sorted[1..] {
                match self.delete_h_mem(&h_mem.id) {
                    Ok(()) => outcome.deleted_count += 1,
                    Err(error) => {
                        outcome.failed_count += 1;
                        tracing::warn!(
                            target: "reg.memory.maintenance",
                            %error,
                            h_mem_id = %h_mem.id,
                            "Failed to delete duplicate h_mem during dedup_by_normalized_value_in_scope"
                        );
                    }
                }
            }
        }

        Ok(DedupReport {
            outcome,
            excluded_private,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_storage::{DatabaseDriver, EmbeddingStore, HMemStore, SqliteDriver};
    use hkask_types::{Confidence, WebID};
    use std::sync::Arc;

    fn store_with_driver() -> (Arc<dyn DatabaseDriver>, MemoryStore) {
        let driver = SqliteDriver::in_memory_driver();
        let store = MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(Arc::clone(&driver), hkask_storage::embedding_dim())
                .expect("embedding store"),
        );
        (driver, store)
    }

    fn private_row(
        entity: &str,
        attribute: &str,
        value: &str,
        confidence: f64,
        observed_at: chrono::DateTime<chrono::Utc>,
    ) -> HMem {
        let mut row = HMem::new_fixture(
            entity,
            attribute,
            serde_json::Value::String(value.to_string()),
            WebID::new(),
        )
        .with_confidence(Confidence::new(confidence))
        .with_inference_provenance(InferenceProvenance::PrivateInference);
        row.observed_at = observed_at;
        row
    }

    fn public_row(
        entity: &str,
        attribute: &str,
        value: &str,
        confidence: f64,
        observed_at: chrono::DateTime<chrono::Utc>,
    ) -> HMem {
        let mut row = HMem::new_fixture(
            entity,
            attribute,
            serde_json::Value::String(value.to_string()),
            WebID::new(),
        )
        .with_confidence(Confidence::new(confidence));
        row.observed_at = observed_at;
        row
    }

    fn scope(limit: Option<usize>, admission: RowAdmission) -> MaintenanceScope {
        MaintenanceScope {
            prefixes: Some(vec!["skill_use_issue:".to_string()]),
            max_age_days: 1,
            spare_recalled_within_days: None,
            limit,
            admission,
        }
    }

    #[test]
    fn dedup_in_scope_applies_limit_before_admission_and_preserves_lanes() {
        let (_driver, store) = store_with_driver();
        let now = chrono::Utc::now();

        let private_newest = private_row("lane:dedup", "fact", "secret dup", 0.8, now);
        let private_older = private_row(
            "lane:dedup",
            "fact",
            "secret dup.",
            0.6,
            now - chrono::Duration::hours(1),
        );
        let public_newer = public_row(
            "lane:dedup",
            "fact",
            "public dup",
            0.9,
            now - chrono::Duration::days(1),
        );
        let public_older = public_row(
            "lane:dedup",
            "fact",
            "public dup.",
            0.7,
            now - chrono::Duration::days(2),
        );
        let public_newer_id = public_newer.id;
        let public_older_id = public_older.id;
        for row in [private_newest, private_older, public_newer, public_older] {
            store.store(row).expect("seed row");
        }

        let limited = store
            .dedup_by_normalized_value_in_scope(&scope(Some(2), RowAdmission::PublicOnly))
            .expect("dedup");
        assert_eq!(limited.outcome.scanned, 2);
        assert_eq!(limited.excluded_private, 2);
        assert_eq!(limited.outcome.deleted_count, 0);
        assert!(store.get_by_id(&public_newer_id).expect("lookup").is_some());
        assert!(store.get_by_id(&public_older_id).expect("lookup").is_some());

        let all = store
            .dedup_by_normalized_value_in_scope(&scope(Some(4), RowAdmission::PublicOnly))
            .expect("dedup");
        assert_eq!(all.outcome.scanned, 4);
        assert_eq!(all.excluded_private, 2);
        assert_eq!(all.outcome.deleted_count, 1);
        assert!(store.get_by_id(&public_newer_id).expect("lookup").is_some());
        assert!(store.get_by_id(&public_older_id).expect("lookup").is_none());
    }

    #[test]
    fn private_dedup_does_not_delete_a_public_row() {
        let (_driver, store) = store_with_driver();
        let now = chrono::Utc::now();

        let private_high = private_row("lane:shared", "fact", "shared fact", 0.9, now);
        let private_low = private_row(
            "lane:shared",
            "fact",
            "shared fact.",
            0.8,
            now - chrono::Duration::hours(1),
        );
        let public_low = public_row(
            "lane:shared",
            "fact",
            "shared fact.",
            0.5,
            now - chrono::Duration::hours(2),
        );
        let private_low_id = private_low.id;
        let public_low_id = public_low.id;
        for row in [private_high, private_low, public_low] {
            store.store(row).expect("seed row");
        }

        let report = store
            .dedup_by_normalized_value_in_scope(&scope(None, RowAdmission::All))
            .expect("dedup");
        assert_eq!(report.outcome.deleted_count, 1);
        assert!(
            store.get_by_id(&private_low_id).expect("lookup").is_none(),
            "the lower-confidence private duplicate is deleted"
        );
        assert!(
            store.get_by_id(&public_low_id).expect("lookup").is_some(),
            "the public row must survive a private-call dedup"
        );
    }

    #[test]
    fn prune_in_scope_excludes_private_rows_and_reports_them() {
        let (_driver, store) = store_with_driver();
        let old = chrono::Utc::now() - chrono::Duration::days(30);

        let private = private_row(
            "skill_use_issue:private-aged",
            "secret",
            "do not delete from public",
            0.9,
            old,
        );
        let private_id = private.id;
        let public = public_row(
            "skill_use_issue:public-aged",
            "note",
            "public aged row",
            0.9,
            old,
        );
        let public_id = public.id;
        store.store(private).expect("seed private");
        store.store(public).expect("seed public");

        let report = store
            .prune_by_age_in_scope(&scope(None, RowAdmission::PublicOnly))
            .expect("prune");
        assert_eq!(report.outcome.deleted_count, 1);
        assert_eq!(report.excluded_private, 1);
        assert!(store.get_by_id(&private_id).expect("lookup").is_some());
        assert!(store.get_by_id(&public_id).expect("lookup").is_none());
    }

    #[test]
    fn normalize_value_handles_case_punctuation_and_whitespace() {
        assert_eq!(normalize_value("AAPL"), "aapl");
        assert_eq!(normalize_value("AAPL."), "aapl");
        assert_eq!(normalize_value(" aapl "), "aapl");
        assert_eq!(normalize_value("AaPL,  Inc."), "aapl inc");
        assert_eq!(normalize_value("  multiple   spaces  "), "multiple spaces");
        assert_eq!(normalize_value(""), "");
    }

    #[test]
    fn normalize_value_strips_punctuation_from_numeric_strings() {
        // The aggressive punctuation stripping is intentional for ticker-like
        // values; non-string JSON numbers never reach normalization at all.
        assert_eq!(normalize_value("3.14"), "314");
        assert_eq!(normalize_value("3,14"), "314");
        assert_eq!(normalize_value("3-14"), "314");
        assert_eq!(normalize_value("3.14"), normalize_value("314"));
        assert_ne!(normalize_value("3.14"), normalize_value("3.15"));
    }

    #[test]
    fn scan_hmems_by_prefix_uncapped_reads_past_the_page_cap() {
        let (driver, store) = store_with_driver();
        let webid = WebID::from_persona(b"curator");
        let mut template =
            HMem::new_fixture("bulk:scan", "fact", serde_json::json!("unique-0"), webid);
        template.observed_at = chrono::DateTime::parse_from_rfc3339("2000-01-03T00:00:00+00:00")
            .expect("timestamp")
            .with_timezone(&chrono::Utc);
        let template_id = template.id.as_uuid();
        store.store(template).expect("template row");

        driver
            .execute_batch(&format!(
                "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 100000)
                 INSERT INTO hmems (id, entity, attribute, value, valid_from, recalled_at, confidence, perspective, visibility, owner_webid, ontology, provenance, inference_provenance)
                 SELECT '00000000-0000-0000-0000-' || substr('000000000000' || x, -12), 'bulk:scan', 'fact', '{{\"v\":\"v\"}}', '2000-01-02T00:00:00+00:00', '2000-01-02T00:00:00+00:00', 1.0, NULL, 'private', owner_webid, '{{\"dimensions\":[\"what\"],\"dc_type\":\"bibo:Statement\",\"dc_source\":\"test\"}}', 'model_inference', 'public_provider'
                 FROM cnt, hmems WHERE hmems.id = '{template_id}'"
            ))
            .expect("bulk insert");

        let rows = scan_hmems_by_prefix_uncapped(&store, "").expect("uncapped scan");
        assert_eq!(rows.len(), 100_001, "the scan must cross the 100k page cap");
    }

    #[test]
    fn scan_hmems_by_prefix_uncapped_does_not_skip_timestamp_ties() {
        let (driver, store) = store_with_driver();
        let webid = WebID::from_persona(b"curator");
        let mut template =
            HMem::new_fixture("bulk:tie", "fact", serde_json::json!("unique-0"), webid);
        template.observed_at = chrono::DateTime::parse_from_rfc3339("2000-01-03T00:00:00+00:00")
            .expect("timestamp")
            .with_timezone(&chrono::Utc);
        let template_id = template.id.as_uuid();
        store.store(template).expect("template row");

        driver
            .execute_batch(&format!(
                "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 100001)
                 INSERT INTO hmems (id, entity, attribute, value, valid_from, recalled_at, confidence, perspective, visibility, owner_webid, ontology, provenance, inference_provenance)
                 SELECT '00000000-0000-0000-0000-' || substr('000000000000' || x, -12), 'bulk:tie', 'fact', '{{\"v\":\"v\"}}', '2000-01-02T00:00:00+00:00', '2000-01-02T00:00:00+00:00', 1.0, NULL, 'private', owner_webid, '{{\"dimensions\":[\"what\"],\"dc_type\":\"bibo:Statement\",\"dc_source\":\"test\"}}', 'model_inference', 'public_provider'
                 FROM cnt, hmems WHERE hmems.id = '{template_id}'"
            ))
            .expect("bulk insert");

        let rows = scan_hmems_by_prefix_uncapped(&store, "").expect("uncapped scan");
        assert_eq!(
            rows.len(),
            100_002,
            "a page boundary inside the tied timestamp must not skip rows"
        );
    }
}
