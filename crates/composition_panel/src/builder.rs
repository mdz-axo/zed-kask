//! Deterministic composition-graph builder and merge.
//!
//! Maps `co-composition` extraction outputs and L1 decisions into the
//! canonical graph, assigning stable ids and merging without overwriting
//! author-owned nodes, edges, or threads. Builder-created elements carry
//! `origin: ai`; an absent origin means human-owned and is preserved.

use std::collections::{HashMap, HashSet};
use std::fmt;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::graph::{
    DecisionEntry, FactEntry, GraphFile, ProcessGraph, StoryEdge, StoryGraph, StoryNode,
    ThreadEntry, TimelineEntry, WorkGraph, validate_graph,
};
use crate::privacy::{strip_private_blocks, strip_private_json};

#[derive(Debug, Clone, Deserialize)]
pub struct BuildInput {
    pub generated_at: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub existing_graph: Option<GraphFile>,
    #[serde(default)]
    pub entities: Vec<EntityUpdate>,
    #[serde(default)]
    pub relationships: Vec<RelationshipUpdate>,
    #[serde(default)]
    pub timeline: Vec<TimelineInput>,
    #[serde(default)]
    pub facts: Vec<FactUpdate>,
    #[serde(default)]
    pub threads: Vec<ThreadUpdate>,
    #[serde(default)]
    pub work: Option<WorkGraph>,
    #[serde(default)]
    pub decisions: Vec<DecisionEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct EntityUpdate {
    pub entity: String,
    pub golem_class: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub summary: String,
    /// Optional project-relative source path, stored in `properties` so the
    /// panel's Open buttons can reach the extraction source.
    #[serde(default)]
    pub source_path: Option<String>,
    /// Extra properties (for example `voice`/`register` from writing-style).
    /// Merged into AI-managed nodes only; human-owned nodes are preserved.
    #[serde(default)]
    pub properties: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RelationshipUpdate {
    pub source_character: String,
    pub target_character: String,
    pub relation: String,
    #[serde(default)]
    pub chapter_range: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TimelineInput {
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
    #[serde(default)]
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FactUpdate {
    pub fact: String,
    #[serde(default)]
    pub source_span: Option<String>,
    #[serde(default)]
    pub chapter_or_section_id: Option<String>,
    #[serde(default)]
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ThreadUpdate {
    pub thread_id: String,
    pub description: String,
    pub state: String,
    #[serde(default)]
    pub chapter_or_section_id: Option<String>,
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default)]
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct GraphDiff {
    pub added_nodes: Vec<String>,
    pub updated_nodes: Vec<String>,
    pub preserved_nodes: Vec<String>,
    pub added_edges: Vec<String>,
    pub preserved_edges: Vec<String>,
    pub added_timeline: usize,
    pub added_facts: usize,
    pub added_threads: Vec<String>,
    pub updated_threads: Vec<String>,
    pub preserved_threads: Vec<String>,
    pub added_decisions: usize,
}

#[derive(Debug, Clone)]
pub struct BuildOutput {
    pub graph: GraphFile,
    pub diff: GraphDiff,
}

pub fn build_graph(input: BuildInput) -> Result<BuildOutput> {
    let mut graph = input.existing_graph.unwrap_or_else(empty_graph);
    if graph.version != 1 {
        return Err(anyhow::anyhow!(
            "unsupported existing graph version {} (expected 1)",
            graph.version
        ));
    }
    graph.version = 1;
    graph.generated_at = Some(strip_private_blocks(&input.generated_at));
    for source in input.sources {
        let source = strip_private_blocks(&source);
        if !graph.sources.contains(&source) {
            graph.sources.push(source);
        }
    }

    let existing_node_ids: Vec<String> = graph
        .story
        .nodes
        .iter()
        .map(|node| node.id.clone())
        .collect();
    let mut allocator = IdAllocator::new(&graph.story.nodes);
    let mut diff = GraphDiff::default();

    for entity in input.entities {
        let entity_name = strip_private_blocks(&entity.entity);
        let golem_class = strip_private_blocks(&entity.golem_class);
        let aliases: Vec<String> = entity
            .aliases
            .iter()
            .map(|alias| strip_private_blocks(alias))
            .collect();
        let summary = strip_private_blocks(&entity.summary);
        let source_path = entity.source_path.as_deref().map(strip_private_blocks);
        let mut extra_properties = entity.properties.unwrap_or_else(|| json!({}));
        strip_private_json(&mut extra_properties);

        let id = allocator.resolve(&entity_name, &golem_class);
        if let Some(existing) = graph.story.nodes.iter_mut().find(|node| node.id == id) {
            if is_ai(existing) {
                let mut changed = merge_aliases(&mut existing.properties, &aliases);
                if !summary.trim().is_empty() {
                    changed |= set_summary_if_empty(&mut existing.properties, &summary);
                }
                changed |= merge_properties(&mut existing.properties, &extra_properties);
                if let Some(path) = &source_path {
                    changed |= set_property(&mut existing.properties, "source_path", json!(path));
                }
                if changed {
                    push_unique(&mut diff.updated_nodes, id.clone());
                }
                // Aliases merged into an existing AI node must be resolvable
                // by later relationships/timeline entries in this same build.
                allocator.index_aliases(&id, &golem_class, &aliases);
            } else {
                push_unique(&mut diff.preserved_nodes, id.clone());
            }
        } else {
            let mut properties = json!({});
            merge_aliases(&mut properties, &aliases);
            if !summary.trim().is_empty() {
                set_summary_if_empty(&mut properties, &summary);
            }
            merge_properties(&mut properties, &extra_properties);
            if let Some(path) = &source_path {
                set_property(&mut properties, "source_path", json!(path));
            }
            allocator.index_aliases(&id, &golem_class, &aliases);
            graph.story.nodes.push(StoryNode {
                id: id.clone(),
                golem_class,
                label: entity_name,
                properties,
                origin: Some("ai".to_string()),
            });
            diff.added_nodes.push(id);
        }
    }

    let mut edge_keys: HashSet<(String, String, String, Option<String>)> = graph
        .story
        .edges
        .iter()
        .map(|edge| {
            (
                edge.source.clone(),
                edge.target.clone(),
                edge.relation.clone(),
                edge.chapter_range.clone(),
            )
        })
        .collect();
    for edge in &graph.story.edges {
        diff.preserved_edges.push(format!(
            "{} -> {} ({})",
            edge.source, edge.target, edge.relation
        ));
    }

    for relationship in input.relationships {
        let source_name = strip_private_blocks(&relationship.source_character);
        let target_name = strip_private_blocks(&relationship.target_character);
        let relation = strip_private_blocks(&relationship.relation);
        let chapter_range = relationship
            .chapter_range
            .as_deref()
            .map(strip_private_blocks);
        let source = allocator
            .lookup_in_class(&source_name, "gc:G1_Character")
            .or_else(|| allocator.lookup(&source_name))
            .ok_or_else(|| {
                anyhow::anyhow!("relationship references unknown entity `{source_name}`")
            })?;
        let target = allocator
            .lookup_in_class(&target_name, "gc:G1_Character")
            .or_else(|| allocator.lookup(&target_name))
            .ok_or_else(|| {
                anyhow::anyhow!("relationship references unknown entity `{target_name}`")
            })?;
        let key = (
            source.clone(),
            target.clone(),
            relation.clone(),
            chapter_range.clone(),
        );
        if edge_keys.insert(key) {
            graph.story.edges.push(StoryEdge {
                source: source.clone(),
                target: target.clone(),
                relation: relation.clone(),
                label: None,
                chapter_range,
                origin: Some("ai".to_string()),
            });
            diff.added_edges
                .push(format!("{source} -> {target} ({relation})"));
        }
    }

    for entry in input.timeline {
        let character_name = strip_private_blocks(&entry.character);
        let location_name = entry.location.as_deref().map(strip_private_blocks);
        let status = entry.status.as_deref().map(strip_private_blocks);
        let with_names: Vec<String> = entry
            .with
            .iter()
            .map(|name| strip_private_blocks(name))
            .collect();
        let knows: Vec<String> = entry
            .knows
            .iter()
            .map(|fact| strip_private_blocks(fact))
            .collect();
        let note = entry.note.as_deref().map(strip_private_blocks);
        let source_path = entry.source_path.as_deref().map(strip_private_blocks);

        let character = allocator
            .lookup_in_class(&character_name, "gc:G1_Character")
            .or_else(|| allocator.lookup(&character_name))
            .ok_or_else(|| {
                anyhow::anyhow!("timeline references unknown character `{character_name}`")
            })?;
        let location = location_name
            .as_ref()
            .map(|name| {
                allocator
                    .lookup_in_class(name, "gc:G13_Narrative_Location")
                    .or_else(|| allocator.lookup(name))
                    .ok_or_else(|| anyhow::anyhow!("timeline references unknown location `{name}`"))
            })
            .transpose()?;
        let mut with = Vec::new();
        for name in &with_names {
            with.push(
                allocator
                    .lookup_in_class(name, "gc:G1_Character")
                    .or_else(|| allocator.lookup(name))
                    .ok_or_else(|| {
                        anyhow::anyhow!("timeline references unknown companion `{name}`")
                    })?,
            );
        }
        let timeline_entry = TimelineEntry {
            character,
            chapter_index: entry.chapter_index,
            location,
            status,
            with,
            knows,
            note,
            source_path,
        };
        if !graph.story.timeline.contains(&timeline_entry) {
            graph.story.timeline.push(timeline_entry);
            diff.added_timeline += 1;
        }
    }

    for fact in input.facts {
        let fact_entry = FactEntry {
            fact: strip_private_blocks(&fact.fact),
            source_span: fact.source_span.as_deref().map(strip_private_blocks),
            chapter_or_section_id: fact
                .chapter_or_section_id
                .as_deref()
                .map(strip_private_blocks),
            source_path: fact.source_path.as_deref().map(strip_private_blocks),
        };
        if !graph.story.facts.contains(&fact_entry) {
            graph.story.facts.push(fact_entry);
            diff.added_facts += 1;
        }
    }

    for thread in input.threads {
        let thread_id = strip_private_blocks(&thread.thread_id);
        let description = strip_private_blocks(&thread.description);
        let state = strip_private_blocks(&thread.state);
        let chapter_or_section_id = thread
            .chapter_or_section_id
            .as_deref()
            .map(strip_private_blocks);
        let evidence = thread.evidence.as_deref().map(strip_private_blocks);
        let source_path = thread.source_path.as_deref().map(strip_private_blocks);

        if let Some(existing) = graph
            .story
            .threads
            .iter_mut()
            .find(|existing| existing.thread_id == thread_id)
        {
            if is_ai_thread(existing) {
                let mut changed = false;
                if !description.trim().is_empty() && existing.description != description {
                    existing.description = description;
                    changed = true;
                }
                if existing.state != state {
                    existing.state = state;
                    changed = true;
                }
                if chapter_or_section_id.is_some()
                    && existing.chapter_or_section_id != chapter_or_section_id
                {
                    existing.chapter_or_section_id = chapter_or_section_id;
                    changed = true;
                }
                if evidence.is_some() && existing.evidence != evidence {
                    existing.evidence = evidence;
                    changed = true;
                }
                if source_path.is_some() && existing.source_path != source_path {
                    existing.source_path = source_path;
                    changed = true;
                }
                if changed {
                    push_unique(&mut diff.updated_threads, existing.thread_id.clone());
                } else {
                    push_unique(&mut diff.preserved_threads, existing.thread_id.clone());
                }
            } else {
                push_unique(&mut diff.preserved_threads, existing.thread_id.clone());
            }
        } else {
            graph.story.threads.push(ThreadEntry {
                thread_id: thread_id.clone(),
                description,
                state,
                chapter_or_section_id,
                evidence,
                source_path,
                origin: Some("ai".to_string()),
            });
            diff.added_threads.push(thread_id);
        }
    }

    if let Some(work_in) = input.work {
        for mut node in work_in.nodes {
            node.label = strip_private_blocks(&node.label);
            strip_private_json(&mut node.properties);
            node.origin = Some("ai".to_string());
            if let Some(existing) = graph.work.nodes.iter_mut().find(|n| n.id == node.id) {
                if existing.origin.as_deref() == Some("ai") {
                    *existing = node;
                    diff.updated_nodes.push(existing.id.clone());
                } else {
                    push_unique(&mut diff.preserved_nodes, existing.id.clone());
                }
            } else {
                diff.added_nodes.push(node.id.clone());
                graph.work.nodes.push(node);
            }
        }
        for mut edge in work_in.edges {
            edge.label = edge.label.as_deref().map(strip_private_blocks);
            edge.origin = Some("ai".to_string());
            let key = format!("{}:{}:{}", edge.source, edge.relation, edge.target);
            if !graph.work.edges.iter().any(|e| {
                e.source == edge.source && e.target == edge.target && e.relation == edge.relation
            }) {
                diff.added_edges.push(key);
                graph.work.edges.push(edge);
            } else {
                push_unique(&mut diff.preserved_edges, key);
            }
        }
        for mut obs in work_in.observations {
            obs.evidence_ref = strip_private_blocks(&obs.evidence_ref);
            if !graph.work.observations.contains(&obs) {
                graph.work.observations.push(obs);
            }
        }
        for mut receipt in work_in.receipts {
            receipt.note = receipt.note.as_deref().map(strip_private_blocks);
            if !graph.work.receipts.contains(&receipt) {
                graph.work.receipts.push(receipt);
            }
        }
        for mut debt in work_in.debts {
            debt.description = strip_private_blocks(&debt.description);
            debt.origin = Some("ai".to_string());
            if let Some(existing) = graph
                .work
                .debts
                .iter_mut()
                .find(|d| d.debt_id == debt.debt_id)
            {
                if existing.origin.as_deref() == Some("ai") {
                    *existing = debt;
                }
            } else {
                graph.work.debts.push(debt);
            }
        }
    }

    for mut decision in input.decisions {
        decision.timestamp = strip_private_blocks(&decision.timestamp);
        decision.decision = strip_private_blocks(&decision.decision);
        decision.kind = strip_private_blocks(&decision.kind);
        decision.form = strip_private_blocks(&decision.form);
        decision.text = strip_private_blocks(&decision.text);
        decision.sources = decision
            .sources
            .iter()
            .map(|source| strip_private_blocks(source))
            .collect();
        decision.links = decision
            .links
            .iter()
            .map(|link| strip_private_blocks(link))
            .collect();
        if !graph.process.decisions.contains(&decision) {
            graph.process.decisions.push(decision);
            diff.added_decisions += 1;
        }
    }

    for id in existing_node_ids {
        if !diff.updated_nodes.contains(&id) {
            push_unique(&mut diff.preserved_nodes, id);
        }
    }

    validate_graph(&graph)?;
    Ok(BuildOutput { graph, diff })
}

fn empty_graph() -> GraphFile {
    GraphFile {
        version: 1,
        generated_at: None,
        sources: Vec::new(),
        story: StoryGraph::default(),
        work: WorkGraph::default(),
        process: ProcessGraph::default(),
    }
}

fn is_ai(node: &StoryNode) -> bool {
    node.origin.as_deref() == Some("ai")
}

fn is_ai_thread(thread: &ThreadEntry) -> bool {
    thread.origin.as_deref() == Some("ai")
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.contains(&value) {
        values.push(value);
    }
}

fn normalize_name(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    slug.trim_matches('-').to_string()
}

fn class_prefix(golem_class: &str) -> &'static str {
    match golem_class {
        "gc:G1_Character" => "char",
        "gc:G4_Social_Relationship" => "rel",
        "gc:G7_Narrative_Sequence" => "seq",
        "gc:G9_Narrative_Unit" => "unit",
        "gc:G12_Setting" => "setting",
        "gc:G13_Narrative_Location" => "loc",
        "gc:G16_Object" => "obj",
        _ => "node",
    }
}

struct IdAllocator {
    used_ids: HashSet<String>,
    name_to_id: HashMap<String, String>,
    class_name_to_id: HashMap<(String, String), String>,
}

impl IdAllocator {
    fn new(nodes: &[StoryNode]) -> Self {
        let mut allocator = Self {
            used_ids: HashSet::new(),
            name_to_id: HashMap::new(),
            class_name_to_id: HashMap::new(),
        };
        for node in nodes {
            let prefix = class_prefix(&node.golem_class).to_string();
            allocator.used_ids.insert(node.id.clone());
            allocator.index_aliases(&node.id, &node.golem_class, &node_aliases(node));
            let norm_label = normalize_name(&node.label);
            let norm_id = normalize_name(&node.id);
            allocator
                .class_name_to_id
                .insert((prefix.clone(), norm_label.clone()), node.id.clone());
            allocator
                .class_name_to_id
                .insert((prefix, norm_id.clone()), node.id.clone());
            allocator
                .name_to_id
                .entry(norm_label)
                .or_insert_with(|| node.id.clone());
            allocator.name_to_id.insert(norm_id, node.id.clone());
        }
        allocator
    }

    fn index_aliases(&mut self, id: &str, golem_class: &str, aliases: &[String]) {
        let prefix = class_prefix(golem_class).to_string();
        for alias in aliases {
            let normalized = normalize_name(alias);
            if !normalized.is_empty() {
                self.class_name_to_id
                    .entry((prefix.clone(), normalized.clone()))
                    .or_insert_with(|| id.to_string());
                self.name_to_id
                    .entry(normalized)
                    .or_insert_with(|| id.to_string());
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<String> {
        self.name_to_id.get(&normalize_name(name)).cloned()
    }

    fn lookup_in_class(&self, name: &str, golem_class: &str) -> Option<String> {
        let prefix = class_prefix(golem_class).to_string();
        self.class_name_to_id
            .get(&(prefix, normalize_name(name)))
            .cloned()
    }

    fn resolve(&mut self, name: &str, golem_class: &str) -> String {
        if let Some(id) = self.lookup_in_class(name, golem_class) {
            return id;
        }
        let prefix = class_prefix(golem_class);
        let slug = slugify(name);
        let base = if slug.is_empty() {
            format!("{prefix}:entity")
        } else {
            format!("{prefix}:{slug}")
        };
        let mut id = base.clone();
        let mut suffix = 2;
        while self.used_ids.contains(&id) {
            id = format!("{base}-{suffix}");
            suffix += 1;
        }
        let norm_name = normalize_name(name);
        let norm_id = normalize_name(&id);
        self.used_ids.insert(id.clone());
        self.class_name_to_id
            .insert((prefix.to_string(), norm_name.clone()), id.clone());
        self.class_name_to_id
            .insert((prefix.to_string(), norm_id.clone()), id.clone());
        self.name_to_id
            .entry(norm_name)
            .or_insert_with(|| id.clone());
        self.name_to_id.insert(norm_id, id.clone());
        id
    }
}

fn node_aliases(node: &StoryNode) -> Vec<String> {
    node.properties
        .get("aliases")
        .and_then(|value| value.as_array())
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str())
                .map(|value| value.to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn merge_aliases(properties: &mut serde_json::Value, aliases: &[String]) -> bool {
    if !properties.is_object() {
        return false;
    }
    let object = properties.as_object_mut().expect("object");
    let entry = object.entry("aliases").or_insert_with(|| json!([]));
    if !entry.is_array() {
        *entry = json!([]);
    }
    let array = entry.as_array_mut().expect("array");
    let mut existing: HashSet<String> = array
        .iter()
        .filter_map(|value| value.as_str())
        .map(normalize_name)
        .collect();
    let mut changed = false;
    for alias in aliases {
        if existing.insert(normalize_name(alias)) {
            array.push(json!(alias));
            changed = true;
        }
    }
    changed
}

fn merge_properties(properties: &mut serde_json::Value, extra: &serde_json::Value) -> bool {
    let (Some(target), Some(extra)) = (properties.as_object_mut(), extra.as_object()) else {
        return false;
    };
    let mut changed = false;
    for (key, value) in extra {
        if target.get(key) != Some(value) {
            target.insert(key.clone(), value.clone());
            changed = true;
        }
    }
    changed
}

fn set_property(properties: &mut serde_json::Value, key: &str, value: serde_json::Value) -> bool {
    let Some(target) = properties.as_object_mut() else {
        return false;
    };
    if target.get(key) == Some(&value) {
        return false;
    }
    target.insert(key.to_string(), value);
    true
}

fn set_summary_if_empty(properties: &mut serde_json::Value, summary: &str) -> bool {
    if !properties.is_object() {
        return false;
    }
    let object = properties.as_object_mut().expect("object");
    let is_empty = object
        .get("summary")
        .and_then(|value| value.as_str())
        .map_or(true, |value| value.trim().is_empty());
    if is_empty {
        object.insert("summary".to_string(), json!(summary));
        true
    } else {
        false
    }
}

impl fmt::Display for GraphDiff {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            formatter,
            "added nodes: {}",
            join_or_none(&self.added_nodes)
        )?;
        writeln!(
            formatter,
            "updated nodes: {}",
            join_or_none(&self.updated_nodes)
        )?;
        writeln!(
            formatter,
            "preserved nodes: {}",
            join_or_none(&self.preserved_nodes)
        )?;
        writeln!(
            formatter,
            "added edges: {}",
            join_or_none(&self.added_edges)
        )?;
        writeln!(
            formatter,
            "preserved edges: {}",
            join_or_none(&self.preserved_edges)
        )?;
        writeln!(formatter, "added timeline entries: {}", self.added_timeline)?;
        writeln!(formatter, "added facts: {}", self.added_facts)?;
        writeln!(
            formatter,
            "added threads: {}",
            join_or_none(&self.added_threads)
        )?;
        writeln!(
            formatter,
            "updated threads: {}",
            join_or_none(&self.updated_threads)
        )?;
        writeln!(
            formatter,
            "preserved threads: {}",
            join_or_none(&self.preserved_threads)
        )?;
        write!(formatter, "added decisions: {}", self.added_decisions)
    }
}

fn join_or_none(values: &[String]) -> String {
    if values.is_empty() {
        "none".to_string()
    } else {
        values.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(name: &str, class: &str, aliases: &[&str], summary: &str) -> EntityUpdate {
        EntityUpdate {
            entity: name.to_string(),
            golem_class: class.to_string(),
            aliases: aliases.iter().map(|alias| alias.to_string()).collect(),
            summary: summary.to_string(),
            source_path: None,
            properties: None,
        }
    }

    fn base_input() -> BuildInput {
        BuildInput {
            generated_at: "2026-12-07T19:00:00Z".to_string(),
            sources: vec!["codex: composition/codex.md".to_string()],
            existing_graph: None,
            entities: vec![
                entity("Mara", "gc:G1_Character", &["Mara Venn"], "A harbor clerk."),
                entity("Elias", "gc:G1_Character", &[], "A harbor official."),
                entity("Harbor", "gc:G13_Narrative_Location", &[], "The harbor."),
            ],
            relationships: vec![RelationshipUpdate {
                source_character: "Mara".to_string(),
                target_character: "Elias".to_string(),
                relation: "gc:G4_Social_Relationship".to_string(),
                chapter_range: Some("ch-01..ch-03".to_string()),
            }],
            timeline: vec![TimelineInput {
                character: "Mara".to_string(),
                chapter_index: 2,
                location: Some("Harbor".to_string()),
                status: Some("searching".to_string()),
                with: vec!["Elias".to_string()],
                knows: vec!["ledger_pawned".to_string()],
                note: Some("Finds the ledger.".to_string()),
                source_path: Some("chapters/ch_02.md".to_string()),
            }],
            facts: vec![FactUpdate {
                fact: "Mara found the ledger in the harbor office.".to_string(),
                source_span: Some("Mara found the ledger in the harbor office.".to_string()),
                chapter_or_section_id: Some("ch-02".to_string()),
                source_path: Some("chapters/ch_02.md".to_string()),
            }],
            threads: vec![ThreadUpdate {
                thread_id: "bell-question".to_string(),
                description: "The bell's question is heard.".to_string(),
                state: "planted".to_string(),
                chapter_or_section_id: Some("ch-01".to_string()),
                evidence: Some("A low note under the bell.".to_string()),
                source_path: Some("chapters/ch_01.md".to_string()),
            }],
            work: None,
            decisions: vec![DecisionEntry {
                timestamp: "2026-12-07T19:00:00Z".to_string(),
                decision: "accepted".to_string(),
                kind: "nudge".to_string(),
                form: "action".to_string(),
                text: "Write the harbor confrontation.".to_string(),
                sources: vec!["scene:ch-02".to_string()],
                links: vec!["char:mara".to_string()],
            }],
        }
    }

    #[test]
    fn aliases_merged_into_an_existing_ai_node_are_indexed_for_later_relationships() {
        let first = build_graph(base_input()).expect("first build");
        let mut second_input = base_input();
        second_input.existing_graph = Some(first.graph);
        second_input.entities = vec![entity(
            "Mara",
            "gc:G1_Character",
            &["MV"],
            "A harbor clerk.",
        )];
        second_input.relationships = vec![RelationshipUpdate {
            source_character: "MV".to_string(),
            target_character: "Elias".to_string(),
            relation: "gc:G4_Social_Relationship".to_string(),
            chapter_range: None,
        }];
        second_input.timeline = Vec::new();
        second_input.facts = Vec::new();
        second_input.threads = Vec::new();
        second_input.decisions = Vec::new();

        let second = build_graph(second_input).expect("the merged alias must resolve");
        assert!(
            second
                .graph
                .story
                .edges
                .iter()
                .any(|edge| edge.source == "char:mara" && edge.target == "char:elias"),
            "the relationship must use the merged alias: {:?}",
            second.graph.story.edges
        );
    }

    #[test]
    fn private_blocks_are_stripped_from_generated_at_and_sources() {
        let mut input = base_input();
        input.generated_at =
            "2026-12-07<!-- human-private -->secret<!-- /human-private -->".to_string();
        input.sources = vec![
            "codex: composition/codex.md<!-- human-private -->secret<!-- /human-private -->"
                .to_string(),
        ];
        let output = build_graph(input).expect("build");
        assert_eq!(output.graph.generated_at.as_deref(), Some("2026-12-07"));
        assert_eq!(
            output.graph.sources,
            vec!["codex: composition/codex.md".to_string()]
        );
    }

    #[test]
    fn assigns_stable_ids_and_dedupes_aliases() {
        let output = build_graph(base_input()).expect("build");
        let ids: Vec<&str> = output
            .graph
            .story
            .nodes
            .iter()
            .map(|node| node.id.as_str())
            .collect();
        assert_eq!(ids, ["char:mara", "char:elias", "loc:harbor"]);
        assert_eq!(output.graph.story.edges.len(), 1);
        assert_eq!(output.graph.story.timeline.len(), 1);
        assert_eq!(output.graph.story.facts.len(), 1);
        assert_eq!(output.graph.story.threads.len(), 1);
        assert_eq!(output.graph.process.decisions.len(), 1);
        assert_eq!(output.diff.added_nodes.len(), 3);
    }

    #[test]
    fn alias_reuses_existing_node_and_updates_ai_properties() {
        let first = build_graph(base_input()).expect("first build");
        let mut second_input = base_input();
        second_input.existing_graph = Some(first.graph);
        second_input.entities = vec![entity(
            "Mara Venn",
            "gc:G1_Character",
            &["Mara"],
            "A clerk who knows the harbor.",
        )];
        second_input.relationships = Vec::new();
        second_input.timeline = Vec::new();
        second_input.facts = Vec::new();
        second_input.threads = Vec::new();
        second_input.decisions = Vec::new();

        let second = build_graph(second_input).expect("second build");
        assert_eq!(second.graph.story.nodes.len(), 3);
        let mara = second
            .graph
            .story
            .nodes
            .iter()
            .find(|node| node.id == "char:mara")
            .expect("mara");
        let aliases = node_aliases(mara);
        assert!(aliases.contains(&"Mara Venn".to_string()));
        assert_eq!(
            mara.properties.get("summary").and_then(|v| v.as_str()),
            Some("A harbor clerk.")
        );
        assert!(second.diff.updated_nodes.contains(&"char:mara".to_string()));
    }

    #[test]
    fn human_nodes_and_edges_are_preserved() {
        let mut existing = empty_graph();
        existing.story.nodes.push(StoryNode {
            id: "char:mara".to_string(),
            golem_class: "gc:G1_Character".to_string(),
            label: "Mara".to_string(),
            properties: json!({"aliases": ["M"], "summary": "Human summary."}),
            origin: None,
        });
        existing.story.edges.push(StoryEdge {
            source: "char:mara".to_string(),
            target: "char:mara".to_string(),
            relation: "gc:G4_Social_Relationship".to_string(),
            label: Some("self".to_string()),
            chapter_range: None,
            origin: None,
        });

        let mut input = base_input();
        input.existing_graph = Some(existing);
        input.entities = vec![entity(
            "Mara",
            "gc:G1_Character",
            &["Mara Venn"],
            "AI summary that must not overwrite.",
        )];
        input.relationships = vec![RelationshipUpdate {
            source_character: "Mara".to_string(),
            target_character: "Mara".to_string(),
            relation: "gc:G4_Social_Relationship".to_string(),
            chapter_range: None,
        }];
        input.timeline = Vec::new();
        input.facts = Vec::new();
        input.threads = Vec::new();
        input.decisions = Vec::new();

        let output = build_graph(input).expect("build");
        let mara = &output.graph.story.nodes[0];
        assert_eq!(mara.label, "Mara");
        assert_eq!(
            mara.properties.get("summary").and_then(|v| v.as_str()),
            Some("Human summary.")
        );
        assert_eq!(node_aliases(mara), ["M".to_string()]);
        assert_eq!(output.graph.story.edges.len(), 1);
        assert!(
            output
                .diff
                .preserved_nodes
                .contains(&"char:mara".to_string())
        );
        assert_eq!(output.diff.added_edges.len(), 0);
    }

    #[test]
    fn human_threads_are_preserved_and_ai_threads_update() {
        let mut existing = empty_graph();
        existing.story.threads.push(ThreadEntry {
            thread_id: "human-thread".to_string(),
            description: "Human description.".to_string(),
            state: "planted".to_string(),
            chapter_or_section_id: Some("ch-01".to_string()),
            evidence: None,
            source_path: None,
            origin: None,
        });
        existing.story.threads.push(ThreadEntry {
            thread_id: "ai-thread".to_string(),
            description: "AI description.".to_string(),
            state: "planted".to_string(),
            chapter_or_section_id: Some("ch-01".to_string()),
            evidence: None,
            source_path: None,
            origin: Some("ai".to_string()),
        });

        let mut input = base_input();
        input.existing_graph = Some(existing);
        input.entities = Vec::new();
        input.relationships = Vec::new();
        input.timeline = Vec::new();
        input.facts = Vec::new();
        input.threads = vec![
            ThreadUpdate {
                thread_id: "human-thread".to_string(),
                description: "AI overwrite attempt.".to_string(),
                state: "paid_off".to_string(),
                chapter_or_section_id: Some("ch-02".to_string()),
                evidence: Some("AI evidence.".to_string()),
                source_path: None,
            },
            ThreadUpdate {
                thread_id: "ai-thread".to_string(),
                description: "AI description updated.".to_string(),
                state: "paid_off".to_string(),
                chapter_or_section_id: Some("ch-02".to_string()),
                evidence: Some("AI evidence.".to_string()),
                source_path: None,
            },
        ];
        input.decisions = Vec::new();

        let output = build_graph(input).expect("build");
        let human = output
            .graph
            .story
            .threads
            .iter()
            .find(|thread| thread.thread_id == "human-thread")
            .expect("human thread");
        assert_eq!(human.description, "Human description.");
        assert_eq!(human.state, "planted");
        let ai = output
            .graph
            .story
            .threads
            .iter()
            .find(|thread| thread.thread_id == "ai-thread")
            .expect("ai thread");
        assert_eq!(ai.description, "AI description updated.");
        assert_eq!(ai.state, "paid_off");
        assert!(
            output
                .diff
                .preserved_threads
                .contains(&"human-thread".to_string())
        );
        assert!(
            output
                .diff
                .updated_threads
                .contains(&"ai-thread".to_string())
        );
    }

    #[test]
    fn id_collision_gets_stable_suffix() {
        let mut input = base_input();
        input.entities = vec![
            entity("Mara!", "gc:G1_Character", &[], ""),
            entity("Mara?", "gc:G1_Character", &[], ""),
        ];
        input.relationships = Vec::new();
        input.timeline = Vec::new();
        input.facts = Vec::new();
        input.threads = Vec::new();
        input.decisions = Vec::new();

        let output = build_graph(input).expect("build");
        let ids: Vec<&str> = output
            .graph
            .story
            .nodes
            .iter()
            .map(|node| node.id.as_str())
            .collect();
        assert_eq!(ids, ["char:mara", "char:mara-2"]);
    }

    #[test]
    fn unsupported_existing_version_fails() {
        let mut existing = empty_graph();
        existing.version = 2;
        let mut input = base_input();
        input.existing_graph = Some(existing);
        let error = build_graph(input).expect_err("unsupported version must fail");
        assert!(
            error
                .to_string()
                .contains("unsupported existing graph version")
        );
    }

    #[test]
    fn non_object_properties_are_preserved() {
        let mut existing = empty_graph();
        existing.story.nodes.push(StoryNode {
            id: "char:mara".to_string(),
            golem_class: "gc:G1_Character".to_string(),
            label: "Mara".to_string(),
            properties: json!("human-custom-properties"),
            origin: Some("ai".to_string()),
        });
        let mut input = base_input();
        input.existing_graph = Some(existing);
        input.entities = vec![entity(
            "Mara",
            "gc:G1_Character",
            &["Mara Venn"],
            "AI summary.",
        )];
        input.relationships = Vec::new();
        input.timeline = Vec::new();
        input.facts = Vec::new();
        input.threads = Vec::new();
        input.decisions = Vec::new();

        let output = build_graph(input).expect("build");
        assert_eq!(
            output.graph.story.nodes[0].properties,
            json!("human-custom-properties")
        );
    }

    #[test]
    fn human_origin_is_not_serialized() {
        let mut existing = empty_graph();
        existing.story.nodes.push(StoryNode {
            id: "char:mara".to_string(),
            golem_class: "gc:G1_Character".to_string(),
            label: "Mara".to_string(),
            properties: json!({}),
            origin: None,
        });
        let yaml = serde_yaml_ng::to_string(&existing).expect("serialize");
        assert!(!yaml.contains("origin"), "{yaml}");
    }

    #[test]
    fn references_by_id_resolve() {
        let first = build_graph(base_input()).expect("first build");
        let mut second_input = base_input();
        second_input.existing_graph = Some(first.graph);
        second_input.entities = Vec::new();
        second_input.relationships = vec![RelationshipUpdate {
            source_character: "char:mara".to_string(),
            target_character: "char:elias".to_string(),
            relation: "gc:G4_Social_Relationship".to_string(),
            chapter_range: Some("ch-04".to_string()),
        }];
        second_input.timeline = Vec::new();
        second_input.facts = Vec::new();
        second_input.threads = Vec::new();
        second_input.decisions = Vec::new();

        let second = build_graph(second_input).expect("id references resolve");
        assert_eq!(second.graph.story.edges.len(), 2);
        assert_eq!(second.diff.added_edges.len(), 1);
    }

    #[test]
    fn unknown_relationship_entity_fails_closed() {
        let mut input = base_input();
        input.relationships = vec![RelationshipUpdate {
            source_character: "Mara".to_string(),
            target_character: "Ghost".to_string(),
            relation: "gc:G4_Social_Relationship".to_string(),
            chapter_range: None,
        }];
        let error = build_graph(input).expect_err("unknown entity must fail");
        assert!(error.to_string().contains("unknown entity `Ghost`"));
    }

    #[test]
    fn decisions_are_deduplicated() {
        let first = build_graph(base_input()).expect("first build");
        let mut second_input = base_input();
        second_input.existing_graph = Some(first.graph);
        second_input.entities = Vec::new();
        second_input.relationships = Vec::new();
        second_input.timeline = Vec::new();
        second_input.facts = Vec::new();
        second_input.threads = Vec::new();
        second_input.decisions = vec![DecisionEntry {
            timestamp: "2026-12-07T19:05:00Z".to_string(),
            decision: "rejected".to_string(),
            kind: "option".to_string(),
            form: "sample".to_string(),
            text: "The ledger lay open.".to_string(),
            sources: Vec::new(),
            links: Vec::new(),
        }];

        let second = build_graph(second_input).expect("second build");
        assert_eq!(second.graph.process.decisions.len(), 2);
        assert_eq!(second.diff.added_decisions, 1);
    }

    #[test]
    fn round_trips_through_yaml() {
        let output = build_graph(base_input()).expect("build");
        let yaml = serde_yaml_ng::to_string(&output.graph).expect("serialize");
        let reparsed = crate::graph::parse_graph_yaml(&yaml).expect("parse");
        assert_eq!(reparsed, output.graph);
    }
}
