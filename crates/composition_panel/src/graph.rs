//! Canonical composition-graph model and parsers.
//!
//! The story layer is a GOLEM-aligned graph (nodes, edges, timeline, facts,
//! threads). The process layer is the L1 decision history written by the
//! `composition-partner` skill. Both are human-readable and human-editable;
//! this module is the deterministic read path the panel uses.

use std::collections::HashSet;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

pub const GRAPH_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GraphFile {
    pub version: u32,
    #[serde(default)]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub story: StoryGraph,
    #[serde(default)]
    pub process: ProcessGraph,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StoryGraph {
    #[serde(default)]
    pub nodes: Vec<StoryNode>,
    #[serde(default)]
    pub edges: Vec<StoryEdge>,
    #[serde(default)]
    pub timeline: Vec<TimelineEntry>,
    #[serde(default)]
    pub facts: Vec<FactEntry>,
    #[serde(default)]
    pub threads: Vec<ThreadEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoryNode {
    pub id: String,
    pub golem_class: String,
    pub label: String,
    #[serde(default)]
    pub properties: serde_json::Value,
    /// `ai` for builder-created nodes; absent/`human` for author-owned nodes.
    /// The builder never modifies or removes a node whose origin is not `ai`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoryEdge {
    pub source: String,
    pub target: String,
    pub relation: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub chapter_range: Option<String>,
    /// `ai` for builder-created edges; absent/`human` for author-owned edges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimelineEntry {
    pub character: String,
    pub chapter_index: u32,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub with: Vec<String>,
    #[serde(default)]
    pub knows: Vec<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// Optional project-relative path to the source passage.
    #[serde(default)]
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FactEntry {
    pub fact: String,
    #[serde(default)]
    pub source_span: Option<String>,
    #[serde(default)]
    pub chapter_or_section_id: Option<String>,
    /// Optional project-relative path to the source passage.
    #[serde(default)]
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThreadEntry {
    pub thread_id: String,
    pub description: String,
    pub state: String,
    #[serde(default)]
    pub chapter_or_section_id: Option<String>,
    #[serde(default)]
    pub evidence: Option<String>,
    /// Optional project-relative path to the source passage.
    #[serde(default)]
    pub source_path: Option<String>,
    /// `ai` for builder-created threads; absent/`human` for author-owned threads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProcessGraph {
    #[serde(default)]
    pub decisions: Vec<DecisionEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DecisionEntry {
    pub timestamp: String,
    pub decision: String,
    pub kind: String,
    pub form: String,
    pub text: String,
    #[serde(default)]
    pub sources: Vec<String>,
    /// Optional story-node or thread ids this decision resumes from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DecisionsParse {
    pub entries: Vec<DecisionEntry>,
    pub warnings: Vec<String>,
}

pub fn parse_graph_yaml(input: &str) -> Result<GraphFile> {
    let graph: GraphFile = serde_yaml_ng::from_str(input)?;
    validate_graph(&graph)?;
    Ok(graph)
}

pub fn validate_graph(graph: &GraphFile) -> Result<()> {
    if graph.version != GRAPH_VERSION {
        bail!(
            "unsupported graph version {} (expected {})",
            graph.version,
            GRAPH_VERSION
        );
    }

    let mut node_ids = HashSet::new();
    for node in &graph.story.nodes {
        if node.id.trim().is_empty() {
            bail!("story node with empty id");
        }
        if !node_ids.insert(node.id.as_str()) {
            bail!("duplicate story node id `{}`", node.id);
        }
    }

    for edge in &graph.story.edges {
        if !node_ids.contains(edge.source.as_str()) {
            bail!(
                "edge references unknown source node `{}` ({} -> {})",
                edge.source,
                edge.source,
                edge.target
            );
        }
        if !node_ids.contains(edge.target.as_str()) {
            bail!(
                "edge references unknown target node `{}` ({} -> {})",
                edge.target,
                edge.source,
                edge.target
            );
        }
    }

    for entry in &graph.story.timeline {
        if !node_ids.contains(entry.character.as_str()) {
            bail!(
                "timeline references unknown character node `{}`",
                entry.character
            );
        }
        if let Some(location) = &entry.location {
            if !node_ids.contains(location.as_str()) {
                bail!("timeline references unknown location node `{}`", location);
            }
        }
    }

    for thread in &graph.story.threads {
        if !matches!(thread.state.as_str(), "planted" | "advanced" | "paid_off") {
            bail!(
                "thread `{}` has invalid state `{}` (expected planted, advanced, or paid_off)",
                thread.thread_id,
                thread.state
            );
        }
    }

    for decision in &graph.process.decisions {
        validate_decision(decision)?;
    }

    Ok(())
}

pub fn validate_decision(decision: &DecisionEntry) -> Result<()> {
    if decision.timestamp.trim().is_empty() {
        bail!("decision with empty timestamp");
    }
    if !matches!(
        decision.decision.as_str(),
        "accepted" | "rejected" | "stopped"
    ) {
        bail!("invalid decision `{}`", decision.decision);
    }
    if !matches!(decision.kind.as_str(), "nudge" | "option") {
        bail!("invalid decision kind `{}`", decision.kind);
    }
    if !matches!(
        decision.form.as_str(),
        "question" | "action" | "method" | "sample"
    ) {
        bail!("invalid decision form `{}`", decision.form);
    }
    if decision.text.trim().is_empty() {
        bail!("decision with empty text");
    }
    Ok(())
}

/// Parse the L1 decision log written by `composition-partner`.
///
/// The log is human-editable, so malformed entries are skipped with a warning
/// rather than failing the whole read.
pub fn parse_decisions_md(input: &str) -> DecisionsParse {
    let mut parsed = DecisionsParse::default();
    let mut current: Option<DecisionEntry> = None;

    for (index, raw) in input.lines().enumerate() {
        let line_number = index + 1;
        let line = raw.trim_end();

        if let Some(header) = line.strip_prefix("## ") {
            if let Some(entry) = current.take() {
                push_decision(entry, &mut parsed);
            }
            current = parse_decision_header(header, line_number, &mut parsed.warnings);
            continue;
        }

        let Some(entry) = current.as_mut() else {
            continue;
        };

        if let Some(rest) = line.strip_prefix("- form:") {
            entry.form = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("- text:") {
            entry.text = unquote(rest.trim());
        } else if let Some(rest) = line.strip_prefix("- sources:") {
            entry.sources = parse_sources(rest.trim());
        } else if let Some(rest) = line.strip_prefix("- links:") {
            entry.links = parse_sources(rest.trim());
        } else if !line.trim().is_empty() {
            parsed
                .warnings
                .push(format!("line {line_number}: unrecognized decision line"));
        }
    }

    if let Some(entry) = current.take() {
        push_decision(entry, &mut parsed);
    }

    parsed
}

fn parse_decision_header(
    header: &str,
    line_number: usize,
    warnings: &mut Vec<String>,
) -> Option<DecisionEntry> {
    let (timestamp, rest) = header
        .split_once(" — ")
        .or_else(|| header.split_once(" - "))
        .or_else(|| {
            warnings.push(format!(
                "line {line_number}: decision header missing ` — ` separator"
            ));
            None
        })?;
    let (decision, kind) = rest.rsplit_once(' ').or_else(|| {
        warnings.push(format!("line {line_number}: decision header missing kind"));
        None
    })?;

    Some(DecisionEntry {
        timestamp: timestamp.trim().to_string(),
        decision: decision.trim().to_string(),
        kind: kind.trim().to_string(),
        form: String::new(),
        text: String::new(),
        sources: Vec::new(),
        links: Vec::new(),
    })
}

fn push_decision(entry: DecisionEntry, parsed: &mut DecisionsParse) {
    match validate_decision(&entry) {
        Ok(()) => parsed.entries.push(entry),
        Err(error) => parsed
            .warnings
            .push(format!("decision `{}` skipped: {error}", entry.timestamp)),
    }
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

fn parse_sources(value: &str) -> Vec<String> {
    let value = value.trim();
    let inner = value
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(value);
    inner
        .split(',')
        .map(|item| item.trim().trim_matches('"').to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_GRAPH: &str = r#"
version: 1
generated_at: "2026-12-07T19:00:00Z"
sources:
  - "codex: composition/codex.md"
story:
  nodes:
    - id: char:mara
      golem_class: gc:G1_Character
      label: Mara
      properties:
        aliases: [Mara Venn]
    - id: char:elias
      golem_class: gc:G1_Character
      label: Elias
    - id: loc:harbor
      golem_class: gc:G13_Narrative_Location
      label: Harbor
  edges:
    - source: char:mara
      target: char:elias
      relation: gc:G4_Social_Relationship
      label: distrusts
      chapter_range: ch-01..ch-03
  timeline:
    - character: char:mara
      chapter_index: 2
      location: loc:harbor
      status: searching
      with: [char:elias]
      knows: [ledger_pawned]
      note: Finds the ledger.
  facts:
    - fact: Mara found the ledger in the harbor office.
      source_span: Mara found the ledger in the harbor office.
      chapter_or_section_id: ch-02
  threads:
    - thread_id: bell-question
      description: The bell's question is heard.
      state: planted
      chapter_or_section_id: ch-01
      evidence: A low note under the bell.
process:
  decisions:
    - timestamp: "2026-12-07T19:00:00Z"
      decision: accepted
      kind: nudge
      form: action
      text: Write the harbor confrontation.
      sources: [scene:ch-02]
"#;

    #[test]
    fn parses_valid_graph() {
        let graph = parse_graph_yaml(VALID_GRAPH).expect("valid graph");
        assert_eq!(graph.version, 1);
        assert_eq!(graph.story.nodes.len(), 3);
        assert_eq!(graph.story.edges.len(), 1);
        assert_eq!(graph.story.timeline.len(), 1);
        assert_eq!(graph.story.facts.len(), 1);
        assert_eq!(graph.story.threads.len(), 1);
        assert_eq!(graph.process.decisions.len(), 1);
        assert_eq!(
            graph.process.decisions[0].sources,
            vec!["scene:ch-02".to_string()]
        );
    }

    #[test]
    fn parses_json_scaffold_as_yaml() {
        let input = r#"{
  "version": 1,
  "generated_at": "2026-12-07T19:00:00Z",
  "sources": ["codex: composition/codex.md"],
  "story": {
    "nodes": [
      {
        "id": "char:mara",
        "golem_class": "gc:G1_Character",
        "label": "Mara",
        "properties": {"aliases": ["Mara Venn"]}
      }
    ],
    "edges": [],
    "timeline": [],
    "facts": [],
    "threads": []
  },
  "process": {"decisions": []}
}"#;
        let graph = parse_graph_yaml(input).expect("JSON is valid YAML");
        assert_eq!(graph.version, 1);
        assert_eq!(graph.story.nodes[0].id, "char:mara");
        assert_eq!(
            graph.story.nodes[0].properties["aliases"][0],
            serde_json::json!("Mara Venn")
        );
    }

    #[test]
    fn rejects_duplicate_node_ids() {
        let input = r#"
version: 1
story:
  nodes:
    - id: char:mara
      golem_class: gc:G1_Character
      label: Mara
    - id: char:mara
      golem_class: gc:G1_Character
      label: Mara Again
"#;
        let error = parse_graph_yaml(input).expect_err("duplicate id must fail");
        assert!(error.to_string().contains("duplicate story node id"));
    }

    #[test]
    fn rejects_unknown_edge_target() {
        let input = r#"
version: 1
story:
  nodes:
    - id: char:mara
      golem_class: gc:G1_Character
      label: Mara
  edges:
    - source: char:mara
      target: char:ghost
      relation: gc:G4_Social_Relationship
"#;
        let error = parse_graph_yaml(input).expect_err("unknown target must fail");
        assert!(error.to_string().contains("unknown target node"));
    }

    #[test]
    fn rejects_invalid_thread_state() {
        let input = r#"
version: 1
story:
  threads:
    - thread_id: bell-question
      description: The bell's question is heard.
      state: resolved
"#;
        let error = parse_graph_yaml(input).expect_err("invalid state must fail");
        assert!(error.to_string().contains("invalid state"));
    }

    #[test]
    fn parses_decision_log() {
        let input = r#"# Composition decisions

## 2026-12-07T19:00:00Z — accepted nudge
- form: action
- text: "Write the harbor confrontation."
- sources: [scene:ch-02, codex:characters]

## 2026-12-07T19:05:00Z — rejected option
- form: sample
- text: "The ledger lay open between them."
- sources: []
"#;
        let parsed = parse_decisions_md(input);
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        assert_eq!(parsed.entries.len(), 2);
        assert_eq!(parsed.entries[0].decision, "accepted");
        assert_eq!(parsed.entries[0].kind, "nudge");
        assert_eq!(parsed.entries[0].form, "action");
        assert_eq!(
            parsed.entries[0].sources,
            vec!["scene:ch-02".to_string(), "codex:characters".to_string()]
        );
        assert_eq!(parsed.entries[1].decision, "rejected");
        assert!(parsed.entries[1].sources.is_empty());
    }

    #[test]
    fn fuzz_malformed_inputs_never_panic() {
        // Deterministic xorshift fuzz: no external crate, no wall-clock seed.
        let alphabet = [
            "version: 1\n",
            "story:\n",
            "  nodes:\n",
            "    - id: ",
            "golem_class: gc:G1_Character\n",
            "label: Mara\n",
            "edges:\n",
            "source: char:mara\n",
            "target: char:elias\n",
            "relation: gc:G4_Social_Relationship\n",
            "timeline:\n",
            "threads:\n",
            "process:\n",
            "decisions:\n",
            "timestamp: \"\"\n",
            "decision: accepted\n",
            "kind: nudge\n",
            "form: action\n",
            "text: \"\"\n",
            "- form: action\n",
            "- text: \"hello\"\n",
            "- sources: [a, b]\n",
            "## 2026-01-01T00:00:00Z — accepted nudge\n",
            "<!-- human-private -->",
            "<!-- /human-private -->",
            "\"",
            "'",
            "\\",
            "\u{0}\n",
            "\u{1f600}\n",
            "\t",
            "  - ",
            "[unclosed",
            "{bad",
            "\u{7f}",
        ];
        let mut state = 0x9E3779B97F4A7C15u64;
        for _ in 0..2_000 {
            let mut input = String::new();
            for _ in 0..(state % 12) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                input.push_str(alphabet[(state as usize) % alphabet.len()]);
            }
            let _ = parse_graph_yaml(&input);
            let _ = parse_decisions_md(&input);
        }
    }

    #[test]
    fn fuzz_truncated_valid_prefixes_never_panic() {
        for (end, _) in VALID_GRAPH.char_indices() {
            let input = &VALID_GRAPH[..end];
            let _ = parse_graph_yaml(input);
        }
        let _ = parse_graph_yaml(VALID_GRAPH);
        let decisions = "## 2026-12-07T19:00:00Z — accepted nudge\n- form: action\n- text: \"x\"\n- sources: [a]\n";
        for (end, _) in decisions.char_indices() {
            let _ = parse_decisions_md(&decisions[..end]);
        }
        let _ = parse_decisions_md(decisions);
    }

    #[test]
    fn malformed_decision_is_skipped_with_warning() {
        let input = r#"
## 2026-12-07T19:00:00Z — accepted nudge
- form: action
- text: "Write the harbor confrontation."
- sources: [scene:ch-02]

## not-a-timestamp — accepted nudge
- form: action
- text: ""
- sources: []
"#;
        let parsed = parse_decisions_md(input);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.warnings.len(), 1);
        assert!(parsed.warnings[0].contains("skipped"));
    }
}
