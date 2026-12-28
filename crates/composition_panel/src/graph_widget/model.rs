//! Render-oriented view model for the composition graph.
//!
//! The widget is deliberately independent of the panel's canonical graph
//! parser: the panel maps its `GraphFile` into this small model, so the widget
//! has no dependency on YAML, the builder, or the workspace. The model carries
//! only what the layered view needs — nodes, edges, and timeline marks.

use std::collections::BTreeSet;

/// Which layer a node belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GraphLayer {
    Story,
    Work,
    Process,
}

impl GraphLayer {
    pub fn label(self) -> &'static str {
        match self {
            GraphLayer::Story => "Story",
            GraphLayer::Work => "Work",
            GraphLayer::Process => "Process",
        }
    }
}

/// One node in the layered view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphNode {
    pub id: String,
    pub label: String,
    pub golem_class: String,
    pub layer: GraphLayer,
    /// Optional project-relative source path, surfaced by the Open button.
    pub source_path: Option<String>,
    /// Human-readable key/value rows shown in the selection details.
    pub details: Vec<(String, String)>,
    /// Story-node or thread ids this node (a decision) resumes from.
    pub links: Vec<String>,
}

/// One directed relationship between two nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub relation: String,
    pub label: Option<String>,
    pub chapter_range: Option<String>,
}

/// One timeline observation used by the scrubber.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineMark {
    pub chapter_index: u32,
    pub character: String,
    pub location: Option<String>,
    pub with: Vec<String>,
    pub note: Option<String>,
}

/// The complete input to the widget.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompositionGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub timeline: Vec<TimelineMark>,
}

impl CompositionGraph {
    pub fn node(&self, id: &str) -> Option<&GraphNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// Every GOLEM class present, sorted for a stable filter toolbar.
    pub fn classes(&self) -> BTreeSet<String> {
        self.nodes
            .iter()
            .map(|node| node.golem_class.clone())
            .collect()
    }

    /// Every chapter index present in the timeline, sorted and deduplicated.
    pub fn chapters(&self) -> Vec<u32> {
        let mut chapters: Vec<u32> = self
            .timeline
            .iter()
            .map(|mark| mark.chapter_index)
            .collect();
        chapters.sort_unstable();
        chapters.dedup();
        chapters
    }
}

/// Visibility filter for the layered view.
///
/// Layers are independent toggles; classes are hidden by name. An empty
/// `hidden_classes` set means every class is visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphFilter {
    pub story: bool,
    pub work: bool,
    pub process: bool,
    pub hidden_classes: BTreeSet<String>,
}

impl Default for GraphFilter {
    fn default() -> Self {
        Self {
            story: true,
            work: true,
            process: true,
            hidden_classes: BTreeSet::new(),
        }
    }
}

impl GraphFilter {
    pub fn layer_visible(&self, layer: GraphLayer) -> bool {
        match layer {
            GraphLayer::Story => self.story,
            GraphLayer::Work => self.work,
            GraphLayer::Process => self.process,
        }
    }

    pub fn set_layer_visible(&mut self, layer: GraphLayer, visible: bool) {
        match layer {
            GraphLayer::Story => self.story = visible,
            GraphLayer::Work => self.work = visible,
            GraphLayer::Process => self.process = visible,
        }
    }

    pub fn class_visible(&self, golem_class: &str) -> bool {
        !self.hidden_classes.contains(golem_class)
    }

    pub fn set_class_visible(&mut self, golem_class: &str, visible: bool) {
        if visible {
            self.hidden_classes.remove(golem_class);
        } else {
            self.hidden_classes.insert(golem_class.to_string());
        }
    }

    pub fn allows(&self, node: &GraphNode) -> bool {
        self.layer_visible(node.layer) && self.class_visible(&node.golem_class)
    }
}
