//! Deterministic layered layout for the composition graph.
//!
//! Story nodes are laid out left-to-right with a simplified Sugiyama scheme:
//! a deterministic DFS removes back edges (so cycles are tolerated), longest-
//! path layering assigns columns, and barycenter sweeps order each column.
//! Process nodes form a separate grid band below the story graph. The layout
//! is a pure function of the graph and the active filter, so it is stable
//! across reloads and cheap to recompute.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};

use gpui::{Pixels, Point, px};

use super::model::{CompositionGraph, GraphFilter, GraphLayer};

/// Drawn node radius in graph-space pixels.
pub const NODE_RADIUS: f32 = 12.0;
/// Hit radius is larger than the drawn node so small nodes stay grabbable.
pub const HIT_RADIUS: f32 = NODE_RADIUS * 1.8;

const LAYER_GAP_X: f32 = 220.0;
const NODE_GAP_Y: f32 = 88.0;
const PADDING: f32 = 56.0;
const PROCESS_BAND_GAP: f32 = 96.0;
const PROCESS_MAX_COLUMNS: usize = 4;

/// A node with its graph-space position.
#[derive(Debug, Clone)]
pub struct LayoutNode {
    pub id: String,
    pub label: String,
    pub golem_class: String,
    pub layer: GraphLayer,
    pub source_path: Option<String>,
    pub details: Vec<(String, String)>,
    pub links: Vec<String>,
    pub position: Point<Pixels>,
}

/// An edge resolved to indices into [`GraphLayout::nodes`].
#[derive(Debug, Clone)]
pub struct LayoutEdge {
    pub source: usize,
    pub target: usize,
    pub relation: String,
    pub label: Option<String>,
    pub chapter_range: Option<String>,
}

/// The complete laid-out graph.
#[derive(Debug, Clone, Default)]
pub struct GraphLayout {
    pub nodes: Vec<LayoutNode>,
    pub edges: Vec<LayoutEdge>,
    pub width: Pixels,
    pub height: Pixels,
    /// Story node indices per layer, left to right.
    pub story_layers: Vec<Vec<usize>>,
    /// Process node indices in the band below the story graph.
    pub process_nodes: Vec<usize>,
}

impl GraphLayout {
    pub fn node_index(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }
}

/// Compute the layered layout for the visible portion of `graph`.
pub fn compute_layout(graph: &CompositionGraph, filter: &GraphFilter) -> GraphLayout {
    let visible: Vec<&super::model::GraphNode> = graph
        .nodes
        .iter()
        .filter(|node| filter.allows(node))
        .collect();

    let mut index: HashMap<&str, usize> = HashMap::new();
    for (idx, node) in visible.iter().enumerate() {
        index.insert(node.id.as_str(), idx);
    }

    let mut nodes: Vec<LayoutNode> = visible
        .iter()
        .map(|node| LayoutNode {
            id: node.id.clone(),
            label: node.label.clone(),
            golem_class: node.golem_class.clone(),
            layer: node.layer,
            source_path: node.source_path.clone(),
            details: node.details.clone(),
            links: node.links.clone(),
            position: Point::new(px(0.0), px(0.0)),
        })
        .collect();

    let mut edges: Vec<LayoutEdge> = Vec::new();
    for edge in &graph.edges {
        let (Some(&source), Some(&target)) = (
            index.get(edge.source.as_str()),
            index.get(edge.target.as_str()),
        ) else {
            continue;
        };
        edges.push(LayoutEdge {
            source,
            target,
            relation: edge.relation.clone(),
            label: edge.label.clone(),
            chapter_range: edge.chapter_range.clone(),
        });
    }

    let story: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.layer != GraphLayer::Process)
        .map(|(idx, _)| idx)
        .collect();
    let mut process: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.layer == GraphLayer::Process)
        .map(|(idx, _)| idx)
        .collect();
    process.sort_by(|a, b| nodes[*a].id.cmp(&nodes[*b].id));

    let story_layers = assign_story_layers(&nodes, &edges, &story);
    let story_height = position_story_nodes(&mut nodes, &story_layers);
    let (process_width, process_height) =
        position_process_nodes(&mut nodes, &process, story_height);

    let story_width = if story_layers.is_empty() {
        0.0
    } else {
        PADDING * 2.0 + (story_layers.len() - 1) as f32 * LAYER_GAP_X
    };
    let width = story_width.max(process_width);
    let height = story_height + process_height;

    GraphLayout {
        nodes,
        edges,
        width: px(width),
        height: px(height),
        story_layers,
        process_nodes: process,
    }
}

/// Assign story nodes to columns. Back edges are removed by a deterministic
/// DFS so cycles cannot stall the longest-path layering.
fn assign_story_layers(
    nodes: &[LayoutNode],
    edges: &[LayoutEdge],
    story: &[usize],
) -> Vec<Vec<usize>> {
    if story.is_empty() {
        return Vec::new();
    }

    let story_set: HashSet<usize> = story.iter().copied().collect();
    let mut adjacency: HashMap<usize, Vec<usize>> = HashMap::new();
    for &node in story {
        adjacency.insert(node, Vec::new());
    }
    for edge in edges {
        if story_set.contains(&edge.source) && story_set.contains(&edge.target) {
            adjacency.entry(edge.source).or_default().push(edge.target);
        }
    }
    for neighbors in adjacency.values_mut() {
        neighbors.sort_by(|a, b| nodes[*a].id.cmp(&nodes[*b].id));
        neighbors.dedup();
    }

    let mut order = story.to_vec();
    order.sort_by(|a, b| nodes[*a].id.cmp(&nodes[*b].id));

    let dag = break_cycles(&order, &adjacency);

    let mut indegree: HashMap<usize, usize> = order.iter().map(|&node| (node, 0)).collect();
    let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(from, to) in &dag {
        *indegree.get_mut(&to).expect("story node") += 1;
        children.entry(from).or_default().push(to);
    }

    let mut layer_of: HashMap<usize, usize> = HashMap::new();
    let mut queue: VecDeque<usize> = order
        .iter()
        .copied()
        .filter(|node| indegree[node] == 0)
        .collect();
    while let Some(node) = queue.pop_front() {
        let node_layer = *layer_of.entry(node).or_insert(0);
        for &child in children.get(&node).into_iter().flatten() {
            let child_layer = layer_of.entry(child).or_insert(0);
            *child_layer = (*child_layer).max(node_layer + 1);
            *indegree.get_mut(&child).expect("story node") -= 1;
            if indegree[&child] == 0 {
                queue.push_back(child);
            }
        }
    }

    let max_layer = layer_of.values().copied().max().unwrap_or(0);
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_layer + 1];
    for &node in &order {
        layers[layer_of[&node]].push(node);
    }

    // Two barycenter sweeps (down then up) reduce edge crossings while keeping
    // a deterministic id tie-break.
    for _ in 0..2 {
        for layer in 1..layers.len() {
            order_by_barycenter(&mut layers, layer, &dag, nodes, true);
        }
        for layer in (0..layers.len().saturating_sub(1)).rev() {
            order_by_barycenter(&mut layers, layer, &dag, nodes, false);
        }
    }

    layers
}

/// Iterative DFS that returns the edges of an acyclic subgraph. Tree,
/// forward, and cross edges are kept; back edges (to a node on the current
/// stack) are dropped. Node and neighbor order are id-sorted, so the result is
/// deterministic for a given graph.
fn break_cycles(order: &[usize], adjacency: &HashMap<usize, Vec<usize>>) -> Vec<(usize, usize)> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Color {
        White,
        Gray,
        Black,
    }

    let mut color: HashMap<usize, Color> = order.iter().map(|&node| (node, Color::White)).collect();
    let mut dag = Vec::new();

    for &start in order {
        if color[&start] != Color::White {
            continue;
        }
        color.insert(start, Color::Gray);
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        while let Some((node, next_index)) = stack.pop() {
            let neighbors = adjacency.get(&node).map(Vec::as_slice).unwrap_or(&[]);
            if next_index >= neighbors.len() {
                color.insert(node, Color::Black);
                continue;
            }
            stack.push((node, next_index + 1));
            let next = neighbors[next_index];
            match color[&next] {
                Color::White => {
                    dag.push((node, next));
                    color.insert(next, Color::Gray);
                    stack.push((next, 0));
                }
                Color::Gray => {
                    // Back edge: dropping it breaks the cycle.
                }
                Color::Black => dag.push((node, next)),
            }
        }
    }

    dag
}

fn order_by_barycenter(
    layers: &mut [Vec<usize>],
    layer: usize,
    dag: &[(usize, usize)],
    nodes: &[LayoutNode],
    forward: bool,
) {
    let neighbor_layer = if forward { layer - 1 } else { layer + 1 };
    let neighbor_rank: HashMap<usize, f32> = layers[neighbor_layer]
        .iter()
        .enumerate()
        .map(|(rank, &node)| (node, rank as f32))
        .collect();

    let mut keyed: Vec<(f32, String, usize)> = layers[layer]
        .iter()
        .enumerate()
        .map(|(rank, &node)| {
            let mut sum = 0.0;
            let mut count = 0usize;
            for &(from, to) in dag {
                // Edges are source -> target with layers increasing source-to-target.
                // Forward ordering at layer L reads incoming edges (the node is
                // `to`, its neighbor is `from` in L-1); reverse ordering reads
                // outgoing edges (the node is `from`, its neighbor is `to` in
                // L+1). The previous assignment was reversed in both directions,
                // so neighbor_rank never matched and barycenters fell back to the
                // current rank.
                let (current, neighbor) = if forward { (to, from) } else { (from, to) };
                if current == node
                    && let Some(position) = neighbor_rank.get(&neighbor)
                {
                    sum += position;
                    count += 1;
                }
            }
            let barycenter = if count == 0 {
                rank as f32
            } else {
                sum / count as f32
            };
            (barycenter, nodes[node].id.clone(), node)
        })
        .collect();

    keyed.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    layers[layer] = keyed.into_iter().map(|(_, _, node)| node).collect();
}

fn position_story_nodes(nodes: &mut [LayoutNode], layers: &[Vec<usize>]) -> f32 {
    if layers.is_empty() {
        return 0.0;
    }
    let max_rows = layers.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let story_height = PADDING * 2.0 + (max_rows.saturating_sub(1)) as f32 * NODE_GAP_Y;

    for (layer_index, members) in layers.iter().enumerate() {
        let count = members.len();
        let layer_height = PADDING * 2.0 + (count.saturating_sub(1)) as f32 * NODE_GAP_Y;
        let y_offset = (story_height - layer_height) / 2.0;
        for (rank, &node) in members.iter().enumerate() {
            nodes[node].position = Point::new(
                px(PADDING + layer_index as f32 * LAYER_GAP_X),
                px(PADDING + y_offset + rank as f32 * NODE_GAP_Y),
            );
        }
    }

    story_height
}

fn position_process_nodes(
    nodes: &mut [LayoutNode],
    process: &[usize],
    story_height: f32,
) -> (f32, f32) {
    if process.is_empty() {
        return (0.0, 0.0);
    }
    let columns = ((process.len() as f32).sqrt().ceil() as usize).clamp(1, PROCESS_MAX_COLUMNS);
    let rows = process.len().div_ceil(columns);
    let band_gap = if story_height > 0.0 {
        PROCESS_BAND_GAP
    } else {
        0.0
    };

    for (index, &node) in process.iter().enumerate() {
        let column = index % columns;
        let row = index / columns;
        nodes[node].position = Point::new(
            px(PADDING + column as f32 * LAYER_GAP_X),
            px(story_height + band_gap + row as f32 * NODE_GAP_Y),
        );
    }

    let width = PADDING * 2.0 + (columns.saturating_sub(1)) as f32 * LAYER_GAP_X;
    let height = band_gap + PADDING + (rows.saturating_sub(1)) as f32 * NODE_GAP_Y;
    (width, height)
}

/// Parse a chapter range such as `ch-01..ch-03` (inclusive) and test whether
/// `chapter` falls inside it. A single chapter (`ch-02`) matches only itself.
pub fn chapter_range_contains(range: &str, chapter: u32) -> bool {
    let range = range.trim();
    if range.is_empty() {
        return false;
    }
    let (start, end) = match range.split_once("..") {
        Some((start, end)) => (parse_chapter(start), parse_chapter(end)),
        None => {
            let only = parse_chapter(range);
            (only, only)
        }
    };
    match (start, end) {
        (Some(start), Some(end)) => {
            let (low, high) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            (low..=high).contains(&chapter)
        }
        _ => false,
    }
}

fn parse_chapter(text: &str) -> Option<u32> {
    let digits: String = text
        .chars()
        .skip_while(|ch| !ch.is_ascii_digit())
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Nodes that a timeline scrubber should highlight for `chapter`.
///
/// Timeline entries contribute their character, location, and companions;
/// edges whose `chapter_range` contains the chapter contribute both
/// endpoints. An empty set means the chapter has no anchored nodes.
pub fn active_nodes_for_chapter(graph: &CompositionGraph, chapter: u32) -> HashSet<String> {
    let mut active = HashSet::new();
    for mark in &graph.timeline {
        if mark.chapter_index == chapter {
            active.insert(mark.character.clone());
            if let Some(location) = &mark.location {
                active.insert(location.clone());
            }
            active.extend(mark.with.iter().cloned());
        }
    }
    for edge in &graph.edges {
        if edge
            .chapter_range
            .as_deref()
            .is_some_and(|range| chapter_range_contains(range, chapter))
        {
            active.insert(edge.source.clone());
            active.insert(edge.target.clone());
        }
    }
    active
}

#[cfg(test)]
mod tests {
    use super::super::model::{GraphEdge, GraphNode, TimelineMark};
    use super::*;
    use hkask_bridge_ontology::golem;

    fn node(id: &str, class: &str, layer: GraphLayer) -> GraphNode {
        GraphNode {
            id: id.to_string(),
            label: id.to_string(),
            golem_class: class.to_string(),
            layer,
            source_path: None,
            details: Vec::new(),
            links: Vec::new(),
        }
    }

    fn edge(source: &str, target: &str) -> GraphEdge {
        GraphEdge {
            source: source.to_string(),
            target: target.to_string(),
            relation: golem::SOCIAL_RELATIONSHIP.to_string(),
            label: None,
            chapter_range: None,
        }
    }

    fn story_graph(nodes: Vec<GraphNode>, edges: Vec<GraphEdge>) -> CompositionGraph {
        CompositionGraph {
            nodes,
            edges,
            timeline: Vec::new(),
        }
    }

    #[test]
    fn barycenter_uses_connected_neighbor_positions_in_both_directions() {
        let layout_node = |id: &str| LayoutNode {
            id: id.to_string(),
            label: id.to_string(),
            golem_class: golem::CHARACTER.to_string(),
            layer: GraphLayer::Story,
            source_path: None,
            details: Vec::new(),
            links: Vec::new(),
            position: Point::new(px(0.0), px(0.0)),
        };
        let nodes = vec![
            layout_node("a"),
            layout_node("b"),
            layout_node("c"),
            layout_node("d"),
        ];
        // a -> d and b -> c. Forward at layer 1 must read incoming edges:
        // d takes a's rank (0), c takes b's rank (1), so d sorts first.
        let dag = vec![(0, 3), (1, 2)];
        let mut layers = vec![vec![0, 1], vec![2, 3]];
        order_by_barycenter(&mut layers, 1, &dag, &nodes, true);
        assert_eq!(layers[1], vec![3, 2]);

        // Reverse at layer 0 reads outgoing edges: a reaches d (rank 0 in
        // layer 1), b reaches c (rank 1), so a sorts first.
        let mut layers = vec![vec![0, 1], vec![3, 2]];
        order_by_barycenter(&mut layers, 0, &dag, &nodes, false);
        assert_eq!(layers[0], vec![0, 1]);
    }

    #[test]
    fn chain_layers_increase_x() {
        let graph = story_graph(
            vec![
                node("char:a", golem::CHARACTER, GraphLayer::Story),
                node("char:b", golem::CHARACTER, GraphLayer::Story),
                node("char:c", golem::CHARACTER, GraphLayer::Story),
            ],
            vec![edge("char:a", "char:b"), edge("char:b", "char:c")],
        );
        let layout = compute_layout(&graph, &GraphFilter::default());
        assert_eq!(layout.story_layers.len(), 3);
        assert!(layout.nodes[0].position.x < layout.nodes[1].position.x);
        assert!(layout.nodes[1].position.x < layout.nodes[2].position.x);
    }

    #[test]
    fn cycles_terminate_and_are_deterministic() {
        let graph = story_graph(
            vec![
                node("char:a", golem::CHARACTER, GraphLayer::Story),
                node("char:b", golem::CHARACTER, GraphLayer::Story),
                node("char:c", golem::CHARACTER, GraphLayer::Story),
            ],
            vec![
                edge("char:a", "char:b"),
                edge("char:b", "char:c"),
                edge("char:c", "char:a"),
            ],
        );
        let first = compute_layout(&graph, &GraphFilter::default());
        let second = compute_layout(&graph, &GraphFilter::default());
        let positions = |layout: &GraphLayout| {
            layout
                .nodes
                .iter()
                .map(|node| (node.id.clone(), node.position))
                .collect::<Vec<_>>()
        };
        assert_eq!(positions(&first), positions(&second));
        assert_eq!(first.nodes.len(), 3);
        assert!(!first.story_layers.is_empty());
    }

    #[test]
    fn filters_hide_nodes_and_incident_edges() {
        let graph = story_graph(
            vec![
                node("char:a", golem::CHARACTER, GraphLayer::Story),
                node("loc:harbor", golem::NARRATIVE_LOCATION, GraphLayer::Story),
            ],
            vec![edge("char:a", "loc:harbor")],
        );
        let mut filter = GraphFilter::default();
        filter.set_class_visible(golem::NARRATIVE_LOCATION, false);
        let layout = compute_layout(&graph, &filter);
        assert_eq!(layout.nodes.len(), 1);
        assert_eq!(layout.nodes[0].id, "char:a");
        assert!(layout.edges.is_empty());
    }

    #[test]
    fn process_nodes_form_a_separate_band() {
        let graph = story_graph(
            vec![
                node("char:a", golem::CHARACTER, GraphLayer::Story),
                node("decision:0", "process:Decision", GraphLayer::Process),
            ],
            Vec::new(),
        );
        let layout = compute_layout(&graph, &GraphFilter::default());
        assert_eq!(layout.process_nodes.len(), 1);
        let story_y = layout.nodes[layout.story_layers[0][0]].position.y;
        let process_y = layout.nodes[layout.process_nodes[0]].position.y;
        assert!(process_y > story_y);
    }

    #[test]
    fn chapter_ranges_are_inclusive_and_tolerant() {
        assert!(chapter_range_contains("ch-01..ch-03", 1));
        assert!(chapter_range_contains("ch-01..ch-03", 2));
        assert!(chapter_range_contains("ch-01..ch-03", 3));
        assert!(!chapter_range_contains("ch-01..ch-03", 4));
        assert!(chapter_range_contains("ch-02", 2));
        assert!(!chapter_range_contains("ch-02", 3));
        assert!(!chapter_range_contains("unparseable", 1));
    }

    #[test]
    fn timeline_activation_includes_entries_and_edge_ranges() {
        let mut graph = story_graph(
            vec![
                node("char:mara", golem::CHARACTER, GraphLayer::Story),
                node("char:elias", golem::CHARACTER, GraphLayer::Story),
                node("loc:harbor", golem::NARRATIVE_LOCATION, GraphLayer::Story),
            ],
            vec![GraphEdge {
                source: "char:mara".to_string(),
                target: "char:elias".to_string(),
                relation: golem::SOCIAL_RELATIONSHIP.to_string(),
                label: None,
                chapter_range: Some("ch-01..ch-02".to_string()),
            }],
        );
        graph.timeline.push(TimelineMark {
            chapter_index: 2,
            character: "char:mara".to_string(),
            location: Some("loc:harbor".to_string()),
            with: vec!["char:elias".to_string()],
            note: None,
        });
        let active = active_nodes_for_chapter(&graph, 2);
        assert!(active.contains("char:mara"));
        assert!(active.contains("char:elias"));
        assert!(active.contains("loc:harbor"));
        assert!(active_nodes_for_chapter(&graph, 7).is_empty());
    }
}
