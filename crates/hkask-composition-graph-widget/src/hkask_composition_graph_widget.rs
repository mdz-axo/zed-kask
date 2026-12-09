#![forbid(unsafe_code)]
//! Read-only layered node-link view of the composition graph.
//!
//! This crate is intentionally separate from the scenario-specific
//! `hkask-graph-widget`: the composition graph has GOLEM story nodes, a
//! process layer of author decisions, and a chapter timeline, none of which
//! belong to the event-tree widget. The host panel maps its canonical graph
//! into [`CompositionGraph`] and owns all file access; this widget only
//! renders and emits [`CompositionGraphEvent`]s.

mod layout;
mod model;
mod view;

pub use layout::{
    GraphLayout, LayoutEdge, LayoutNode, active_nodes_for_chapter, chapter_range_contains,
    compute_layout,
};
pub use model::{CompositionGraph, GraphEdge, GraphFilter, GraphLayer, GraphNode, TimelineMark};
pub use view::{CompositionGraphEvent, CompositionGraphView, class_label};
