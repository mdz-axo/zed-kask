//! Dual-axis ontology recall queries (`dc_type`, `dc_subject`, `pko_procedure`,
//! `ontology_namespace`) for `HMemStore` (P5.4 dual-axis anchoring).
//!
//! The `ontology` column is a JSON blob, so these queries reach into it with
//! SQLite's `json_extract`. Every query is guarded by `ontology_is_json()`:
//! SQLite raises "malformed JSON" on a bad blob, which would abort the whole
//! query and blind every ontology recall rather than just excluding the bad
//! row. The guard makes an unparsable blob mean "unanchored" — the same
//! reading `row_to_h_mem` already gives it — instead of a hard failure.

use super::{DbValue, HMEM_COLUMNS, HMem, HMemError, HMemStore};

impl HMemStore {
    /// A predicate that is true only when `ontology` holds parseable JSON.
    /// Rows failing this are treated as unanchored.
    fn ontology_is_json(&self) -> &'static str {
        "json_valid(ontology)"
    }

    /// Scalar extraction of `$.<field>` from `ontology`.
    fn ontology_scalar(&self, field: &str) -> String {
        format!("json_extract(ontology, '$.{field}')")
    }

    /// Text rendering of the JSON sub-document at `$.<field>` (used for
    /// substring matching over an array field).
    fn ontology_json_text(&self, field: &str) -> String {
        format!("json_extract(ontology, '$.{field}')")
    }

    /// Query h_mems whose Dublin Core type (`$.dc_type`) matches exactly.
    ///
    /// The state-axis type query: "give me every `bibo:Article` h_mem".
    #[must_use = "result must be used"]
    pub fn query_by_dc_type(&self, dc_type: &str) -> Result<Vec<HMem>, HMemError> {
        let valid = self.ontology_is_json();
        let extract = self.ontology_scalar("dc_type");
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {valid} AND {extract} = ?1 \
                 ORDER BY valid_from DESC"
            ),
            &[DbValue::Text(dc_type.to_string())],
        )
    }

    /// Query h_mems whose Dublin Core subject list (`$.dc_subject`) contains
    /// the given term as a substring.
    ///
    /// `dc_subject` is an array, so the match runs against its JSON rendering
    /// (`["a","b"]`). Two consequences the caller must know:
    ///
    /// - The subject must not contain SQL LIKE wildcards (`%`, `_`) — they
    ///   would be interpreted as wildcards.
    /// - JSON punctuation is part of the haystack, so a needle containing
    ///   `"`, `[`, `]`, or `,` can match structure rather than content. A
    ///   needle spanning two elements never matches (element boundaries are
    ///   real separators), but `,` alone matches any multi-element row. Pass
    ///   plain concept text.
    #[must_use = "result must be used"]
    pub fn query_by_dc_subject(&self, subject: &str) -> Result<Vec<HMem>, HMemError> {
        let valid = self.ontology_is_json();
        let extract = self.ontology_json_text("dc_subject");
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {valid} AND {extract} LIKE ?1 \
                 ORDER BY valid_from DESC"
            ),
            &[DbValue::Text(format!("%{subject}%"))],
        )
    }

    /// Query h_mems belonging to a PKO procedure (`$.pko_procedure`).
    ///
    /// The process-axis query: "give me every step of `diagnose-bug-123`".
    #[must_use = "result must be used"]
    pub fn query_by_pko_procedure(&self, procedure: &str) -> Result<Vec<HMem>, HMemError> {
        let valid = self.ontology_is_json();
        let extract = self.ontology_scalar("pko_procedure");
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {valid} AND {extract} = ?1 \
                 ORDER BY valid_from DESC"
            ),
            &[DbValue::Text(procedure.to_string())],
        )
    }

    /// Query h_mems carrying at least one tag from an open-world ontology
    /// namespace (`$.ontology_tags.<namespace>`).
    ///
    /// This is what makes adding a domain ontology (GOLEM, SEPIO, OMC)
    /// a data change rather than a schema change: the namespace is a key in
    /// the blob, and this query reaches it without a migration.
    ///
    /// The namespace is bound as a parameter — it is caller-supplied and
    /// must not be interpolated into the SQL text. SQLite has no
    /// parameterizable JSON path, so the path is built by concatenation
    /// inside SQL (`'$.ontology_tags.' || ?1`) rather than by Rust string
    /// interpolation — the namespace stays a bound parameter and cannot
    /// inject SQL.
    #[must_use = "result must be used"]
    pub fn query_by_ontology_namespace(&self, namespace: &str) -> Result<Vec<HMem>, HMemError> {
        let predicate = "json_extract(ontology, '$.ontology_tags.' || ?1) IS NOT NULL".to_string();
        let params = vec![DbValue::Text(namespace.to_string())];
        let valid = self.ontology_is_json();
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {valid} AND {predicate} \
                 ORDER BY valid_from DESC"
            ),
            &params,
        )
    }
}
