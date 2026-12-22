use std::sync::Arc;

use crate::{AgentTool, ToolCallEventStream, ToolInput};
use agent_client_protocol::v2::schema as acp;
use anyhow::Result;
use gpui::{App, AppContext as _, Task};
use hkask_bridge_ontology::{
    disambiguation::Disambiguation,
    ontology_graph::{TraversalResult, graph},
    term_resolution::{TermResolution, resolve_term},
    validation::{ValidationResult, validate_concept},
};
use language_model::LanguageModelToolResultContent;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ui::SharedString;

/// Resolve a domain term against the published and derived registries in
/// stable ladder order:
///
/// 1. **Domain supplement** — pinned published sources (the RDF vocabularies,
///    W3C RDF Data Cube, OMC, PKO/P-Plan/PROV, SEPIO,
///    GOLEM/CIDOC-CRM/LRMoo, ML-Schema, RDF/RDFS, DPV, CSO).
///    Never force a term into an ontology that has no place for it.
/// 2. **Derived concepts** — recorded compositions over anchored
///    constituents, each carrying its identity and its authority
///    citation (`derived::DERIVED_CONCEPTS`). This is where operator
///    rulings become durable anchors: "net margin" resolves here with its
///    identity (net income / revenue, post-interest) and its authority
///    (operator ruling 2026-09-10).
/// 3. **Upper ontology** — the full SUMO distribution (every term of the
///    pinned release): formal categorization when no domain or derived
///    concept fits.
/// 4. **General vocabulary** — the full schema.org release, after SUMO so a
///    formal category is preferred.
/// 5. **State-axis senses** — published Dublin Core/BIBO/CiTO terms after
///    schema.org, so artifact typing does not outrank formal categories.
///
/// A published resolution carries the ontology's own `definition` when
/// supplied and its `source` file. Every other sense found on any rung is listed in
/// `alternatives` — the same word often names different concepts in
/// different vocabularies, and the choice stays visible.
///
/// Blank and unmatched terms return `status: unmatched`, `resolution: null`,
/// and no anchor. Never invent a private definition; request an operator ruling
/// when a load-bearing term is unmatched. Tool-input failures return
/// `status: error` and a note rather than a fabricated ontology concept.
///
/// Matching is exact on the full prefixed URI, then case/separator-
/// insensitive on the term name, plus one bounded deterministic
/// normalisation (word-order reversal) — never fuzzy or statistical.
/// An invented anchor is worse than an honest unmatched result.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct OntoAnchorToolInput {
    /// The domain term to anchor (e.g. "net margin", "corporation",
    /// "sustainable growth rate") or a full prefixed URI
    /// (e.g. "pko:Procedure").
    #[serde(deserialize_with = "deserialize_term_field")]
    term: String,
    /// Optional relation question. Omit for the original resolution-only result.
    #[serde(default, deserialize_with = "deserialize_relation_query_field")]
    relation_query: Option<RelationQuery>,
    /// Optional context terms for disambiguation. The exact resolution is
    /// unchanged; the response additionally carries a `disambiguation`
    /// result when this is non-empty.
    #[serde(default)]
    context: Vec<String>,
    /// Optional validation query. When provided, the response additionally
    /// carries a `validation` result checking the concept against
    /// expectations.
    #[serde(default, deserialize_with = "deserialize_validate_field")]
    validate: Option<ValidateQueryInput>,
}

/// A validation query from the tool caller: check an existing concept claim
/// against expectations. Owned strings for JSON deserialization; converted
/// to `hkask_bridge_ontology::validation::ValidateQuery` at the boundary.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidateQueryInput {
    /// The concept URI to validate (e.g. "sumo:Game", "schema:Game").
    /// Can also be a derived term name (e.g. "net margin").
    concept: String,
    /// Expected namespace (e.g. "SUMO", "schema.org", "derived").
    #[serde(default)]
    expect_namespace: Option<String>,
    /// Expected label — checked against the primary name and published labels.
    #[serde(default)]
    expect_label: Option<String>,
}

fn deserialize_validate_field<'de, D>(
    deserializer: D,
) -> Result<Option<ValidateQueryInput>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    super::deserialize_teaching_field(
        deserializer,
        "validate",
        "an optional object like {\"concept\": \"sumo:Game\", \"expect_namespace\": \"SUMO\", \"expect_label\": \"Game\"} (stringified JSON or null also accepted)",
        true,
    )
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationQuery {
    /// Destination term for a shortest directed path; omit to inspect outgoing edges.
    #[serde(default)]
    to: Option<String>,
    /// Bounded hop count: 1–4 for a path (`to` set; default 2), must be 1 for
    /// neighbors (`to` omitted; default 1).
    #[serde(default)]
    max_hops: Option<u8>,
}

fn deserialize_term_field<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    super::deserialize_teaching_field(
        deserializer,
        "term",
        "a domain term string like \"net margin\" or \"pko:Procedure\"",
        false,
    )
}

fn deserialize_relation_query_field<'de, D>(
    deserializer: D,
) -> Result<Option<RelationQuery>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    super::deserialize_teaching_field(
        deserializer,
        "relation_query",
        "an optional object like {\"to\": \"net margin\", \"max_hops\": 2} (stringified JSON or null also accepted)",
        true,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OntoAnchorStatus {
    Resolved,
    Unmatched,
    Error,
}

const UNMATCHED_NOTE: &str = concat!(
    "No published or derived concept matched; no anchor was assigned. ",
    "If this term is load-bearing, request an operator ruling and record it in the ",
    "derived registry (hkask-bridge-ontology/src/derived.rs) with its identity and ",
    "authority; never assign a private definition in the meantime."
);

/// The v4 wire contract keeps the input term and outcome status at the top
/// level. Only a real published or derived match appears under `resolution`;
/// no match is null.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OntoAnchorToolOutput {
    term: String,
    status: OntoAnchorStatus,
    #[serde(default)]
    resolution: Option<TermResolution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    traversal: Option<TraversalResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disambiguation: Option<Disambiguation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    validation: Option<ValidationResult>,
}

impl OntoAnchorToolOutput {
    fn input_error(note: String) -> Self {
        Self {
            term: String::new(),
            status: OntoAnchorStatus::Error,
            resolution: None,
            note: Some(note),
            traversal: None,
            disambiguation: None,
            validation: None,
        }
    }
}

impl From<OntoAnchorToolOutput> for LanguageModelToolResultContent {
    fn from(value: OntoAnchorToolOutput) -> Self {
        serde_json::to_string_pretty(&value)
            .unwrap_or_else(|_| "null".into())
            .into()
    }
}

pub struct OntoAnchorTool;

impl AgentTool for OntoAnchorTool {
    type Input = OntoAnchorToolInput;
    type Output = OntoAnchorToolOutput;

    const NAME: &'static str = "onto_anchor";

    fn kind() -> acp::ToolKind {
        acp::ToolKind::Other
    }

    fn initial_title(
        &self,
        input: Result<Self::Input, serde_json::Value>,
        _cx: &mut App,
    ) -> SharedString {
        match input {
            Ok(input) => {
                let term = input.term.chars().take(80).collect::<String>();
                format!("Anchoring: {term}").into()
            }
            Err(_) => "Ontology Anchor".into(),
        }
    }

    fn run(
        self: Arc<Self>,
        input: ToolInput<Self::Input>,
        _event_stream: ToolCallEventStream,
        cx: &mut App,
    ) -> Task<Result<Self::Output, Self::Output>> {
        cx.background_spawn(async move {
            let input = input.recv().await.map_err(|e| {
                OntoAnchorToolOutput::input_error(format!("failed to receive input: {e}"))
            })?;
            Ok(resolve_onto_anchor(&input))
        })
    }
}

/// The tool's resolution and optional graph traversal, shared with delegated
/// `host/onto_anchor` dispatch.
pub fn resolve_onto_anchor(input: &OntoAnchorToolInput) -> OntoAnchorToolOutput {
    let resolution = resolve_term(&input.term);
    let (status, note) = if resolution.is_some() {
        (OntoAnchorStatus::Resolved, None)
    } else {
        (
            OntoAnchorStatus::Unmatched,
            Some(UNMATCHED_NOTE.to_string()),
        )
    };
    let traversal = input.relation_query.as_ref().map(|query| {
        let max_hops = query
            .max_hops
            .unwrap_or(if query.to.is_some() { 2 } else { 1 });
        graph().traverse(&input.term, query.to.as_deref(), max_hops)
    });
    let disambiguation = if input.context.is_empty() {
        None
    } else {
        let context: Vec<&str> = input.context.iter().map(String::as_str).collect();
        Some(hkask_bridge_ontology::disambiguation::disambiguate(
            &input.term,
            &context,
        ))
    };
    let validation = input.validate.as_ref().map(|query| {
        validate_concept(&hkask_bridge_ontology::validation::ValidateQuery {
            concept: &query.concept,
            expect_namespace: query.expect_namespace.as_deref(),
            expect_label: query.expect_label.as_deref(),
        })
    });
    OntoAnchorToolOutput {
        term: input.term.clone(),
        status,
        resolution,
        note,
        traversal,
        disambiguation,
        validation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_bridge_ontology::sepio;

    fn resolution_input(term: &str) -> OntoAnchorToolInput {
        OntoAnchorToolInput {
            term: term.to_string(),
            relation_query: None,
            context: Vec::new(),
            validate: None,
        }
    }

    fn expect_resolution(term: &str) -> TermResolution {
        resolve_term(term)
            .unwrap_or_else(|| panic!("expected a published or derived match for {term:?}"))
    }

    #[test]
    fn output_round_trips_through_owned_json() -> Result<()> {
        for term in [
            "corporation",
            "net margin",
            "quantity",
            "zephyr coefficient",
        ] {
            let output = resolve_onto_anchor(&resolution_input(term));
            let expected = serde_json::to_value(&output)?;
            let restored: OntoAnchorToolOutput = serde_json::from_value(expected.clone())?;
            assert_eq!(serde_json::to_value(restored)?, expected, "{term}");
        }
        Ok(())
    }

    #[gpui::test]
    async fn context_disambiguates_without_changing_exact_resolution(
        cx: &mut gpui::TestAppContext,
    ) {
        let (event_stream, _event_rx) = ToolCallEventStream::test();
        let output = cx
            .update(|cx| {
                Arc::new(OntoAnchorTool).run(
                    ToolInput::ready(serde_json::json!({
                        "term": "Rust",
                        "context": ["programming language"]
                    })),
                    event_stream,
                    cx,
                )
            })
            .await
            .expect("valid context query");
        let json = serde_json::to_value(output).expect("serialize disambiguation");
        assert_eq!(json["status"], "resolved", "{json}");
        assert_eq!(json["resolution"]["concept"], "sumo:Rust", "{json}");
        assert_eq!(json["disambiguation"]["status"], "resolved", "{json}");
        assert_eq!(
            json["disambiguation"]["selected"]["concept"], "rust_programming_language",
            "{json}"
        );
    }

    #[gpui::test]
    async fn agent_receives_a_provenance_backed_path_and_an_honest_absence(
        cx: &mut gpui::TestAppContext,
    ) {
        let (event_stream, _event_rx) = ToolCallEventStream::test();
        let found = cx
            .update(|cx| {
                Arc::new(OntoAnchorTool).run(
                    ToolInput::ready(serde_json::json!({
                        "term": "sustainable growth rate",
                        "relation_query": {"to": "net margin", "max_hops": 2}
                    })),
                    event_stream,
                    cx,
                )
            })
            .await
            .expect("valid relation query");
        let json = serde_json::to_value(found).expect("serialize path");
        assert_eq!(json["status"], "resolved");
        assert_eq!(json["resolution"]["concept"], "sustainable_growth_rate");
        assert_eq!(json["traversal"]["status"], "path_found");
        assert_eq!(json["traversal"]["edges"][0]["to"], "return_on_equity");
        assert_eq!(json["traversal"]["edges"][1]["to"], "net_margin");
        assert!(
            json["traversal"]["edges"][1]["authority"]
                .as_str()
                .is_some_and(|source| source.contains("operator ruling"))
        );

        let (event_stream, _event_rx) = ToolCallEventStream::test();
        let absent = cx
            .update(|cx| {
                Arc::new(OntoAnchorTool).run(
                    ToolInput::ready(serde_json::json!({
                        "term": "sustainable growth rate",
                        "relation_query": {"to": "net margin", "max_hops": 1}
                    })),
                    event_stream,
                    cx,
                )
            })
            .await
            .expect("valid shallow query");
        let json = serde_json::to_value(absent).expect("serialize absence");
        assert_eq!(json["traversal"]["status"], "no_supported_path");
        assert_eq!(json["traversal"]["edges"], serde_json::json!([]));
    }

    #[gpui::test]
    async fn published_relation_and_unmatched_source_are_distinguished(
        cx: &mut gpui::TestAppContext,
    ) {
        let (event_stream, _event_rx) = ToolCallEventStream::test();
        let found = cx
            .update(|cx| {
                Arc::new(OntoAnchorTool).run(
                    ToolInput::ready(serde_json::json!({
                        "term": "schema:hasPart",
                        "relation_query": {"to": "schema:isPartOf"}
                    })),
                    event_stream,
                    cx,
                )
            })
            .await
            .expect("valid published query");
        let json = serde_json::to_value(found).expect("serialize published path");
        assert_eq!(json["status"], "resolved");
        assert_eq!(json["traversal"]["status"], "path_found");
        assert_eq!(json["traversal"]["edges"][0]["relation"], "inverse_of");
        // The authority is the pinned source file that states the relation.
        assert!(
            json["traversal"]["edges"][0]["authority"]
                .as_str()
                .is_some_and(|source| source.contains("schemaorg-all-https-properties.csv")),
            "{json}"
        );

        let (event_stream, _event_rx) = ToolCallEventStream::test();
        let unmatched = cx
            .update(|cx| {
                Arc::new(OntoAnchorTool).run(
                    ToolInput::ready(serde_json::json!({
                        "term": "zephyr coefficient",
                        "relation_query": {"to": "net margin"}
                    })),
                    event_stream,
                    cx,
                )
            })
            .await
            .expect("unmatched query returns an honest result");
        let json = serde_json::to_value(unmatched).expect("serialize unmatched result");
        assert_eq!(json["status"], "unmatched");
        assert!(json["resolution"].is_null());
        assert_eq!(json["traversal"]["status"], "no_supported_path");
        assert!(json["traversal"]["from"].is_null());
        assert_eq!(json["traversal"]["edges"], serde_json::json!([]));
        assert!(
            json["traversal"]["note"]
                .as_str()
                .is_some_and(|note| note.contains("source term did not resolve")),
            "{json}"
        );
    }

    #[gpui::test]
    async fn invalid_input_returns_an_owned_error(cx: &mut gpui::TestAppContext) {
        let (event_stream, _event_rx) = ToolCallEventStream::test();
        let result = cx
            .update(|cx| {
                Arc::new(OntoAnchorTool).run(
                    ToolInput::invalid_json("invalid tool JSON".to_string()),
                    event_stream,
                    cx,
                )
            })
            .await;
        let error = result.expect_err("invalid JSON must be an error");
        let json = serde_json::to_value(&error).expect("serialize error");
        assert_eq!(json["term"], "");
        assert_eq!(json["status"], "error");
        assert_eq!(json["note"], "failed to receive input: invalid tool JSON");
        assert!(json["resolution"].is_null());
        assert!(json.get("concept").is_none());
        let restored: OntoAnchorToolOutput =
            serde_json::from_value(json).expect("deserialize owned error");
        assert_eq!(restored.status, OntoAnchorStatus::Error);
        assert!(restored.resolution.is_none());
        assert_eq!(
            restored.note.as_deref(),
            Some("failed to receive input: invalid tool JSON")
        );
    }

    /// expect: [P5] Rung 1 — a published domain term resolves to its
    /// vocabulary and URI, across separator and case variants, exactly as
    /// the widget's media tiles anchor on OMC.
    #[test]
    fn domain_terms_resolve_on_rung_one() {
        for (term, expected_uri) in [
            // `assertion` resolves to SEPIO's Assertion concept, the state-axis
            // type for extracted assertion h_mems. Bound to the constant rather
            // than a literal so a constant edit cannot silently drift the pin
            // (the 2026-10-18 FIBO removal landed `sepio:0000030` here — a
            // concept the resolver never produces).
            ("assertion", sepio::ASSERTION),
            ("Provenance", "omc:Provenance"),
            ("omc:Provenance", "omc:Provenance"),
        ] {
            let resolved = expect_resolution(term);
            assert_eq!(resolved.tier, "domain_supplement", "{term}: {resolved:?}");
            assert_eq!(resolved.concept, expected_uri, "{term}: {resolved:?}");
        }
        assert_eq!(expect_resolution("assertion").namespace, "SEPIO");
        assert_eq!(expect_resolution("Provenance").namespace, "OMC");
    }

    /// expect: [P1] Rung 2 — the contested term of the 2026-09-10 session
    /// resolves as a derived concept carrying its recorded identity and
    /// authority. No published vocabulary carries ratio terms (verified
    /// 2026-08-29), so the derived registry — where the operator ruling is
    /// recorded — is the term's home.
    #[test]
    fn net_margin_resolves_on_the_derived_rung() {
        let resolved = expect_resolution("net margin");
        assert_eq!(resolved.tier, "derived", "{resolved:?}");
        assert_eq!(resolved.concept, "net_margin");
        assert_eq!(resolved.identity.as_deref(), Some("net income / revenue"));
        let authority = resolved.authority.expect("authority cited");
        assert!(
            authority.contains("2026-09-10"),
            "the ruling is the authority record: {authority}"
        );
    }

    /// expect: [P5] Rung 3 — a term the upper ontology publishes resolves
    /// on SUMO as `sumo:Quantity`.
    #[test]
    fn upper_ontology_terms_resolve_on_rung_three() {
        let resolved = expect_resolution("quantity");
        assert_eq!(resolved.tier, "upper", "{resolved:?}");
        assert_eq!(resolved.namespace, "SUMO");
        assert_eq!(resolved.concept, "sumo:Quantity");
    }

    #[test]
    fn unmatched_terms_return_none_without_a_substitute_anchor() {
        assert!(resolve_term("zephyr coefficient").is_none());
        let output = resolve_onto_anchor(&resolution_input("zephyr coefficient"));
        assert_eq!(output.status, OntoAnchorStatus::Unmatched);
        assert!(output.resolution.is_none());
        let note = output.note.as_deref().expect("unmatched note present");
        assert!(
            note.contains("No published or derived concept matched; no anchor was assigned."),
            "{note}"
        );
        assert!(
            note.contains("hkask-bridge-ontology/src/derived.rs"),
            "{note}"
        );
        let json = serde_json::to_value(output).expect("serialize unmatched output");
        assert_eq!(json["term"], "zephyr coefficient");
        assert_eq!(json["status"], "unmatched");
        assert!(json["resolution"].is_null());
        assert!(json["note"].is_string());
        assert!(json.get("concept").is_none());
    }

    #[test]
    fn published_rungs_are_real_and_unmatched_terms_return_none() {
        for term in ["corporation", "net margin", "quantity", "academic article"] {
            let resolved = expect_resolution(term);
            assert!(
                matches!(
                    resolved.tier.as_str(),
                    "domain_supplement" | "derived" | "upper" | "general_vocabulary" | "state_axis"
                ),
                "{term}: unrecognized tier {resolved:?}"
            );
            assert!(!resolved.concept.is_empty(), "{term}: {resolved:?}");
        }
        for term in ["zephyr coefficient", "", "  "] {
            assert!(resolve_term(term).is_none(), "{term:?} must not resolve");
        }
    }

    #[test]
    fn relation_query_accepts_stringified_json_and_rejects_unknown_fields_with_teaching() {
        let stringified: OntoAnchorToolInput = serde_json::from_value(serde_json::json!({
            "term": "sustainable growth rate",
            "relation_query": "{\"to\": \"net margin\", \"max_hops\": 2}"
        }))
        .expect("stringified relation_query must parse");
        let rq = stringified.relation_query.expect("relation_query present");
        assert_eq!(rq.to.as_deref(), Some("net margin"));
        assert_eq!(rq.max_hops, Some(2));

        let unknown_field = serde_json::from_value::<OntoAnchorToolInput>(serde_json::json!({
            "term": "sustainable growth rate",
            "relation_query": {"target": "net margin"}
        }))
        .expect_err("unknown field in relation_query must not silently degrade to neighbor query");
        let msg = unknown_field.to_string();
        assert!(
            msg.contains("relation_query: received an object")
                && msg.contains("unknown field `target`"),
            "got: {msg}"
        );

        let non_string_term = serde_json::from_value::<OntoAnchorToolInput>(serde_json::json!({
            "term": 99
        }))
        .expect_err("non-string term must fail with teaching error");
        assert!(
            non_string_term
                .to_string()
                .contains("term: received number 99"),
            "got: {non_string_term}"
        );
    }
}
