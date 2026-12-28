//! Consolidation, confidence-floor, and age/prunable retention queries for `HMemStore`.

use super::{DbValue, HMEM_COLUMNS, HMem, HMemError, HMemStore};

impl HMemStore {
    /// Count h_mems below confidence threshold. Used by consolidation.
    pub fn count_below_confidence(&self, threshold: f64) -> Result<usize, HMemError> {
        self.count_rows(
            "SELECT COUNT(*) FROM hmems WHERE confidence <= ?1",
            &[DbValue::Real(threshold)],
        )
    }
    /// Query h_mems below a confidence threshold, ordered ASC. Used by consolidation.
    pub fn query_below_confidence(
        &self,
        threshold: f64,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        self.query_rows(
            &format!("SELECT {HMEM_COLUMNS} FROM hmems WHERE confidence <= ?1 ORDER BY confidence ASC, valid_from ASC LIMIT ?2"),
            &[DbValue::Real(threshold), DbValue::Integer(limit as i64)],
        )
    }
    /// Query h_mems below a confidence threshold in
    /// `(confidence, valid_from, id)` keyset order. Consolidation pages with
    /// this so a sweep never loads the whole below-floor set.
    #[must_use = "result must be used"]
    pub fn query_below_confidence_keyset(
        &self,
        threshold: f64,
        after: Option<(f64, &str, &str)>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let mut params: Vec<DbValue> = vec![DbValue::Real(threshold)];
        let cursor = match after {
            Some((confidence, valid_from, id)) => {
                params.push(DbValue::Real(confidence));
                params.push(DbValue::Real(confidence));
                params.push(DbValue::Text(valid_from.to_string()));
                params.push(DbValue::Text(valid_from.to_string()));
                params.push(DbValue::Text(id.to_string()));
                "AND (confidence > ?2 OR (confidence = ?3 AND \
                 (valid_from > ?4 OR (valid_from = ?5 AND id > ?6))))"
            }
            None => "",
        };
        params.push(DbValue::Integer(limit as i64));
        let limit_param = params.len();
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE confidence <= ?1 {cursor} \
                 ORDER BY confidence ASC, valid_from ASC, id ASC LIMIT ?{limit_param}"
            ),
            &params,
        )
    }

    /// Count all h_mems.
    #[must_use = "result must be used"]
    pub fn count(&self) -> Result<usize, HMemError> {
        self.count_rows("SELECT COUNT(*) FROM hmems", &[])
    }

    /// Count h_mems by entity prefix (literal prefix match).
    ///
    /// The counting counterpart of `query_by_entity_prefix` — the same
    /// predicate, so the count never over-reports what a prefix deletion
    /// removes — but returns the row count without loading rows. Used by
    /// the memory-health growth sensor's sheddable-tier count (turn storage
    /// + goal events).
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — count by entity prefix
    /// post: returns the number of h_mems whose entity starts with `prefix`
    #[must_use = "result must be used"]
    pub fn count_by_entity_prefix(&self, prefix: &str) -> Result<usize, HMemError> {
        let (predicate, bounds) = Self::prefix_predicate(prefix);
        self.count_rows(
            &format!("SELECT COUNT(*) FROM hmems WHERE {predicate}"),
            &bounds.into_iter().map(DbValue::Text).collect::<Vec<_>>(),
        )
    }

    /// Query h_mems whose `valid_from` (observation timestamp) is older than
    /// the given cutoff. Used by age-based pruning — distinct from confidence
    /// decay, which lowers recall weight but never deletes. An h_mem that is
    /// old but frequently recalled (`recalled_at` recent) still qualifies for
    /// age pruning here; the caller decides whether to spare actively-recalled
    /// memories by filtering on `recalled_at` after the query.
    ///
    /// pre:  cutoff is a valid RFC 3339 timestamp
    /// post: returns h_mems with `valid_from < cutoff`, ordered oldest
    ///       first
    #[must_use = "result must be used"]
    pub fn query_older_than(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE valid_from < ?1 \
                 ORDER BY valid_from ASC LIMIT ?2"
            ),
            &[
                DbValue::Text(cutoff.to_rfc3339()),
                DbValue::Integer(limit as i64),
            ],
        )?;
        self.warn_on_cap("query_older_than", "valid_from < cutoff", rows.len(), limit);
        Ok(rows)
    }

    /// Query h_mems older than `cutoff` whose entity starts with one of
    /// `prefixes`, oldest first.
    ///
    /// The prefix predicate is part of the SQL `WHERE` clause, so it is
    /// applied before `ORDER BY ... LIMIT`. Filtering prefixes in Rust
    /// after a capped read let a large aged out-of-prefix population fill
    /// the page and starve the in-prefix rows the caller asked for.
    ///
    /// pre:  cutoff is a valid RFC 3339 timestamp; limit > 0
    /// post: returns up to `limit` h_mems with `valid_from < cutoff` and an
    ///       entity matching at least one prefix, ordered oldest first; a
    ///       full page warns — the cap is visible, never silent
    #[must_use = "result must be used"]
    pub fn query_older_than_in_prefixes(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: &[&str],
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        if prefixes.is_empty() {
            return Ok(Vec::new());
        }
        let mut predicates = Vec::with_capacity(prefixes.len());
        let mut params: Vec<DbValue> = vec![DbValue::Text(cutoff.to_rfc3339())];
        for prefix in prefixes {
            let (predicate, bounds) = Self::prefix_predicate(prefix);
            predicates.push(format!("({predicate})"));
            params.extend(bounds.into_iter().map(DbValue::Text));
        }
        params.push(DbValue::Integer(limit as i64));
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE valid_from < ? AND ({}) \
                 ORDER BY valid_from ASC LIMIT ?",
                predicates.join(" OR ")
            ),
            &params,
        )?;
        self.warn_on_cap(
            "query_older_than_in_prefixes",
            "prefix-scoped",
            rows.len(),
            limit,
        );
        Ok(rows)
    }

    /// Build the shared age/prefix/recall predicate for prune scans. The
    /// caller supplies parameter values in the same order the placeholders
    /// are emitted, so the prunable page and the spared count cannot drift
    /// into different scopes.
    fn age_scope_predicates(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: Option<&[&str]>,
        recalled: Option<(&chrono::DateTime<chrono::Utc>, bool)>,
    ) -> (String, Vec<DbValue>) {
        let mut clauses = vec!["valid_from < ?".to_string()];
        let mut params = vec![DbValue::Text(cutoff.to_rfc3339())];
        if let Some(prefixes) = prefixes {
            let mut prefix_predicates = Vec::with_capacity(prefixes.len());
            for prefix in prefixes {
                let (predicate, bounds) = Self::prefix_predicate(prefix);
                prefix_predicates.push(format!("({predicate})"));
                params.extend(bounds.into_iter().map(DbValue::Text));
            }
            clauses.push(format!("({})", prefix_predicates.join(" OR ")));
        }
        if let Some((recalled_cutoff, include_spared)) = recalled {
            clauses.push(
                if include_spared {
                    "recalled_at <= ?"
                } else {
                    "recalled_at > ?"
                }
                .to_string(),
            );
            params.push(DbValue::Text(recalled_cutoff.to_rfc3339()));
        }
        (clauses.join(" AND "), params)
    }

    /// Query the prunable page of an age scan. The `recalled_at <=`
    /// spare-cutoff predicate is applied in SQL before `LIMIT`, so a large
    /// recently-recalled population cannot starve older prunable rows.
    #[must_use = "result must be used"]
    pub fn query_prunable_older_than(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        self.query_prunable_scoped(cutoff, None, spare_cutoff, limit)
    }

    /// Prefix-scoped variant of [`Self::query_prunable_older_than`].
    #[must_use = "result must be used"]
    pub fn query_prunable_older_than_in_prefixes(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: &[&str],
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        if prefixes.is_empty() {
            return Ok(Vec::new());
        }
        self.query_prunable_scoped(cutoff, Some(prefixes), spare_cutoff, limit)
    }

    fn query_prunable_scoped(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: Option<&[&str]>,
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let (predicate, mut params) =
            self.age_scope_predicates(cutoff, prefixes, Some((spare_cutoff, true)));
        params.push(DbValue::Integer(limit as i64));
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {predicate} \
                 ORDER BY valid_from ASC LIMIT ?"
            ),
            &params,
        )?;
        self.warn_on_cap(
            "query_prunable_older_than",
            "age/prefix/spare",
            rows.len(),
            limit,
        );
        Ok(rows)
    }

    /// Count the rows the prunable query excludes because their recall is
    /// inside the grace window. Keeps `PruneOutcome`'s candidate/spared
    /// accounting intact while the page itself contains only prunable rows.
    #[must_use = "result must be used"]
    pub fn count_spared_older_than(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, HMemError> {
        self.count_spared_scoped(cutoff, None, spare_cutoff)
    }

    /// Prefix-scoped variant of [`Self::count_spared_older_than`].
    #[must_use = "result must be used"]
    pub fn count_spared_older_than_in_prefixes(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: &[&str],
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, HMemError> {
        if prefixes.is_empty() {
            return Ok(0);
        }
        self.count_spared_scoped(cutoff, Some(prefixes), spare_cutoff)
    }

    fn count_spared_scoped(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: Option<&[&str]>,
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, HMemError> {
        let (predicate, params) =
            self.age_scope_predicates(cutoff, prefixes, Some((spare_cutoff, false)));
        self.count_rows(
            &format!("SELECT COUNT(*) FROM hmems WHERE {predicate}"),
            &params,
        )
    }
}
