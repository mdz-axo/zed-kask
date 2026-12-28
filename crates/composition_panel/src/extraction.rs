//! Adapters from skill extraction outputs to the deterministic builder input.
//!
//! `co-composition` Stage 3 emits `entity_updates`, `relationship_updates`,
//! `timeline_entries`, `fact_updates`, and `thread_updates`; `story-craft`
//! Phase 5 emits GOLEM assertion triples. Both are mapped into [`BuildInput`]
//! so the existing `--dry-run` → author approval → write flow remains the only
//! path into `graph.yaml`.

use serde::Deserialize;

use crate::builder::{
    BuildInput, EntityUpdate, FactUpdate, RelationshipUpdate, ThreadUpdate, TimelineInput,
};
use crate::graph::{DecisionEntry, GraphFile};
use crate::privacy::strip_private_blocks;

/// The `co-composition/extract-state` output shape, plus the provenance the
/// adapter needs to stamp on every element.
#[derive(Debug, Clone, Deserialize)]
pub struct ExtractionInput {
    pub generated_at: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub chapter_or_section_id: Option<String>,
    /// Default project-relative source path for elements that omit one.
    #[serde(default)]
    pub source_path: Option<String>,
    #[serde(default)]
    pub existing_graph: Option<GraphFile>,
    #[serde(default)]
    pub entity_updates: Vec<EntityUpdate>,
    #[serde(default)]
    pub relationship_updates: Vec<RelationshipUpdate>,
    #[serde(default)]
    pub timeline_entries: Vec<TimelineInput>,
    #[serde(default)]
    pub fact_updates: Vec<FactUpdate>,
    #[serde(default)]
    pub thread_updates: Vec<ThreadUpdate>,
    #[serde(default)]
    pub decisions: Vec<DecisionEntry>,
}

/// A batch of GOLEM assertion triples from `corpus_extract_assertions`.
#[derive(Debug, Clone, Deserialize)]
pub struct AssertionBatch {
    pub generated_at: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub existing_graph: Option<GraphFile>,
    #[serde(default)]
    pub assertions: Vec<AssertionInput>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssertionInput {
    pub subject: String,
    pub predicate: String,
    pub object: String,
    #[serde(default)]
    pub source_path: Option<String>,
}

/// Map `co-composition` extraction output into builder input.
///
/// `source_path` on the batch is a default: an element's own `source_path`
/// always wins. `continuity_debts` and `epistemic_references` are advisory
/// extraction outputs, not graph state, and are intentionally not mapped.
pub fn extraction_to_build_input(input: ExtractionInput) -> BuildInput {
    let default_path = input.source_path;

    let entities = input
        .entity_updates
        .into_iter()
        .map(|mut entity| {
            if entity.source_path.is_none() {
                entity.source_path = default_path.clone();
            }
            entity
        })
        .collect();

    let timeline = input
        .timeline_entries
        .into_iter()
        .map(|mut entry| {
            if entry.source_path.is_none() {
                entry.source_path = default_path.clone();
            }
            entry
        })
        .collect();

    let default_chapter = input.chapter_or_section_id.clone();

    let facts = input
        .fact_updates
        .into_iter()
        .map(|mut fact| {
            if fact.source_path.is_none() {
                fact.source_path = default_path.clone();
            }
            if fact.chapter_or_section_id.is_none() {
                fact.chapter_or_section_id = default_chapter.clone();
            }
            fact
        })
        .collect();

    let threads = input
        .thread_updates
        .into_iter()
        .map(|mut thread| {
            if thread.source_path.is_none() {
                thread.source_path = default_path.clone();
            }
            if thread.chapter_or_section_id.is_none() {
                thread.chapter_or_section_id = default_chapter.clone();
            }
            thread
        })
        .collect();

    BuildInput {
        generated_at: input.generated_at,
        sources: input.sources,
        existing_graph: input.existing_graph,
        entities,
        relationships: input.relationship_updates,
        timeline,
        facts,
        threads,
        work: None,
        decisions: input.decisions,
    }
}

/// Map GOLEM assertion triples into builder input.
///
/// `gc:G4_Social_Relationship` triples become edges; the node-class
/// predicates become entities whose `summary` is the triple object. Unknown
/// predicates are skipped with a warning rather than inventing graph
/// semantics. Returns the build input and the warnings.
pub fn assertions_to_build_input(batch: AssertionBatch) -> (BuildInput, Vec<String>) {
    let mut entities = Vec::new();
    let mut relationships = Vec::new();
    let mut warnings = Vec::new();

    for assertion in batch.assertions {
        let subject = strip_private_blocks(&assertion.subject);
        let predicate = strip_private_blocks(&assertion.predicate);
        let object = strip_private_blocks(&assertion.object);
        let source_path = assertion.source_path.as_deref().map(strip_private_blocks);

        match predicate.as_str() {
            "gc:G4_Social_Relationship" => relationships.push(RelationshipUpdate {
                source_character: subject,
                target_character: object,
                relation: predicate,
                chapter_range: None,
            }),
            "gc:G1_Character"
            | "gc:G7_Narrative_Sequence"
            | "gc:G12_Setting"
            | "gc:G13_Narrative_Location"
            | "gc:G16_Object" => entities.push(EntityUpdate {
                entity: subject,
                golem_class: predicate,
                summary: object,
                source_path,
                ..EntityUpdate::default()
            }),
            _ => warnings.push(format!(
                "skipped assertion with unsupported predicate `{predicate}`"
            )),
        }
    }

    let input = BuildInput {
        generated_at: batch.generated_at,
        sources: batch.sources,
        existing_graph: batch.existing_graph,
        entities,
        relationships,
        timeline: Vec::new(),
        facts: Vec::new(),
        threads: Vec::new(),
        work: None,
        decisions: Vec::new(),
    };
    (input, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::build_graph;

    #[test]
    fn extraction_defaults_source_path_and_preserves_fields() {
        let input: ExtractionInput = serde_json::from_value(serde_json::json!({
            "generated_at": "2026-12-07T19:00:00Z",
            "sources": ["codex: composition/codex.md"],
            "source_path": "chapters/ch_02.md",
            "entity_updates": [
                {"entity": "Mara", "golem_class": "gc:G1_Character", "aliases": ["Mara Venn"], "summary": "A clerk."}
            ],
            "relationship_updates": [
                {"source_character": "Mara", "target_character": "Elias", "relation": "gc:G4_Social_Relationship"}
            ],
            "timeline_entries": [
                {"character": "Mara", "chapter_index": 2, "location": "Harbor"}
            ],
            "fact_updates": [
                {"fact": "Mara found the ledger.", "source_span": "Mara found the ledger."}
            ],
            "thread_updates": [
                {"thread_id": "bell-question", "description": "The bell.", "state": "planted"}
            ],
            "decisions": [
                {"timestamp": "2026-12-07T19:00:00Z", "decision": "accepted", "kind": "nudge", "form": "action", "text": "Write it.", "links": ["char:mara"]}
            ]
        }))
        .expect("extraction input");

        let build = extraction_to_build_input(input);
        assert_eq!(
            build.entities[0].source_path.as_deref(),
            Some("chapters/ch_02.md")
        );
        assert_eq!(
            build.timeline[0].source_path.as_deref(),
            Some("chapters/ch_02.md")
        );
        assert_eq!(
            build.facts[0].source_path.as_deref(),
            Some("chapters/ch_02.md")
        );
        assert_eq!(
            build.threads[0].source_path.as_deref(),
            Some("chapters/ch_02.md")
        );
        assert_eq!(build.decisions[0].links, vec!["char:mara".to_string()]);
    }

    #[test]
    fn private_blocks_never_reach_the_graph() {
        let input: ExtractionInput = serde_json::from_value(serde_json::json!({
            "generated_at": "2026-12-07T19:00:00Z",
            "entity_updates": [
                {
                    "entity": "Mara",
                    "golem_class": "gc:G1_Character",
                    "summary": "Public. <!-- human-private -->secret<!-- /human-private -->"
                }
            ],
            "fact_updates": [
                {"fact": "A fact. <!-- human-private -->hidden<!-- /human-private -->"}
            ],
            "decisions": [
                {
                    "timestamp": "2026-12-07T19:00:00Z",
                    "decision": "accepted",
                    "kind": "nudge",
                    "form": "action",
                    "text": "Do it. <!-- human-private -->private nudge<!-- /human-private -->"
                }
            ]
        }))
        .expect("extraction input");

        let output = build_graph(extraction_to_build_input(input)).expect("build");
        let yaml = serde_yaml_ng::to_string(&output.graph).expect("serialize");
        assert!(!yaml.contains("human-private"));
        assert!(!yaml.contains("secret"));
        assert!(!yaml.contains("hidden"));
        assert!(!yaml.contains("private nudge"));
        assert!(yaml.contains("Public."));
        assert!(yaml.contains("A fact."));
    }

    #[test]
    fn end_to_end_fixture_draft_to_graph_to_panel_model() {
        let extraction: ExtractionInput = serde_json::from_value(serde_json::json!({
            "generated_at": "2026-12-07T19:00:00Z",
            "sources": ["codex: composition/codex.md"],
            "source_path": "chapters/ch_02.md",
            "entity_updates": [
                {
                    "entity": "Mara",
                    "golem_class": "gc:G1_Character",
                    "aliases": ["Mara Venn"],
                    "summary": "A harbor clerk.",
                    "properties": {"voice": "hemingway", "register": "terse"}
                },
                {"entity": "Harbor", "golem_class": "gc:G13_Narrative_Location"}
            ],
            "relationship_updates": [
                {
                    "source_character": "Mara",
                    "target_character": "Harbor",
                    "relation": "gc:G4_Social_Relationship",
                    "chapter_range": "ch-01..ch-02"
                }
            ],
            "timeline_entries": [
                {
                    "character": "Mara",
                    "chapter_index": 2,
                    "location": "Harbor",
                    "status": "searching"
                }
            ],
            "thread_updates": [
                {
                    "thread_id": "bell-question",
                    "description": "The bell's question is heard.",
                    "state": "planted"
                }
            ],
            "decisions": [
                {
                    "timestamp": "2026-12-07T19:00:00Z",
                    "decision": "accepted",
                    "kind": "nudge",
                    "form": "action",
                    "text": "Write the harbor confrontation.",
                    "links": ["char:mara"]
                }
            ]
        }))
        .expect("fixture extraction");

        let build = extraction_to_build_input(extraction);
        let output = build_graph(build).expect("build graph");
        let yaml = serde_yaml_ng::to_string(&output.graph).expect("serialize");
        let reparsed = crate::graph::parse_graph_yaml(&yaml).expect("panel parse");
        assert_eq!(reparsed.story.nodes.len(), 2);
        assert_eq!(reparsed.story.edges.len(), 1);
        assert_eq!(reparsed.story.timeline.len(), 1);
        assert_eq!(reparsed.story.threads.len(), 1);
        assert_eq!(reparsed.process.decisions.len(), 1);
        assert_eq!(
            reparsed.story.nodes[0].properties["voice"],
            serde_json::json!("hemingway")
        );
        assert_eq!(
            reparsed.story.nodes[0].properties["source_path"],
            serde_json::json!("chapters/ch_02.md")
        );
        assert_eq!(
            reparsed.process.decisions[0].links,
            vec!["char:mara".to_string()]
        );

        let model = crate::graph_view_model(&reparsed, &reparsed.process.decisions);
        assert!(model.node("char:mara").is_some());
        assert!(model.node("decision:0").is_some());
    }

    #[test]
    fn assertions_map_known_predicates_and_warn_on_unknown() {
        let batch: AssertionBatch = serde_json::from_value(serde_json::json!({
            "generated_at": "2026-12-07T19:00:00Z",
            "assertions": [
                {"subject": "Mara", "predicate": "gc:G1_Character", "object": "A harbor clerk."},
                {"subject": "Mara", "predicate": "gc:G4_Social_Relationship", "object": "Elias"},
                {"subject": "Mara", "predicate": "schema:knows", "object": "Elias"}
            ]
        }))
        .expect("assertion batch");

        let (build, warnings) = assertions_to_build_input(batch);
        assert_eq!(build.entities.len(), 1);
        assert_eq!(build.entities[0].entity, "Mara");
        assert_eq!(build.entities[0].summary, "A harbor clerk.");
        assert_eq!(build.relationships.len(), 1);
        assert_eq!(build.relationships[0].source_character, "Mara");
        assert_eq!(build.relationships[0].target_character, "Elias");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("schema:knows"));
    }
}
