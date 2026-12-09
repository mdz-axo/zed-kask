#![forbid(unsafe_code)]
//! GPUI graph widget for rendering ```` ```graph ```` fenced blocks inline in
//! agent markdown. The first viz type is the MAIA event-tree DAG, which
//! consumes the `scenario_quantify` output shape produced by
//! `hkask-mcp-scenarios` (binomial events with conditional dependencies).
//!
//! Wired behind the D18 seam via [`hkask_viz_core::block_renderer`], which
//! composes this renderer with the media renderer. The agent emits a fenced
//! block whose body is the (curated) `scenario_quantify` JSON, e.g.:
//!
//! ```text
//! ```graph
//! { "viz": "event_tree", "subject": "…", "joint_probability": 0.12,
//!   "nodes": [ { "id": "e0", "name": "…", "marginal_probability": 0.7,
//!                "depends_on": [ { "parent_event_ids": [] } ] }, … ] }
//! ```
//! ```
//!
//! Edges are child-side: each node lists its parents in
//! `depends_on[].parent_event_ids` (the server's edge model) or, as a tolerant
//! fallback, in a flat `parents` array.
//!
//! The create-and-cache pattern (guard → parse → `viz` check → construct) lives
//! in `hkask_viz_core::VizWidget`, implemented for [`GraphWidget`] there.
#![warn(clippy::let_underscore_future)]

pub mod block;
pub mod layout;
pub mod propagate;
pub mod view;

pub use view::{CommitEvidenceCallback, EvidenceCommitItem, GraphWidget};

#[cfg(test)]
mod tests {
    use super::*;

    // Pins the D18 graph block self-selection: a valid event_tree body is
    // claimed; media-shaped and plain-text bodies fall through. See
    // DIVERGENCE.md D18 and the .rules "Tests must pin deliberate zed-kask
    // deviations from upstream".
    #[test]
    fn selects_event_tree_body() {
        let body = r#"{"viz":"event_tree","nodes":[{"id":"e0","name":"root"}]}"#;
        let parsed = block::parse_graph_body(body).expect("valid body parses");
        assert_eq!(parsed.viz.as_deref(), Some("event_tree"));
        assert_eq!(parsed.nodes.len(), 1);
    }

    #[test]
    fn falls_through_non_graph_bodies() {
        // A media-shaped body has no `viz` field → parsed (viz None) but not
        // claimed by the graph renderer.
        let media = r#"{"kind":"video","src":"/clip.mp4"}"#;
        let parsed = block::parse_graph_body(media).expect("json parses");
        assert_ne!(parsed.viz.as_deref(), Some("event_tree"));

        // Plain text is not JSON → parse fails → renderer returns None.
        assert!(block::parse_graph_body("not json").is_err());
    }

    #[test]
    fn delta_label_shows_before_and_after_when_shifted() {
        assert_eq!(
            view::format_node_delta_label("Supplier", Some(0.4), Some(0.62), true),
            "Supplier  40% → 62% (+22%)"
        );
        assert_eq!(
            view::format_node_delta_label("Supplier", Some(0.4), Some(0.4), true),
            "Supplier  40%"
        );
        assert_eq!(
            view::format_node_delta_label("Supplier", Some(0.4), Some(0.62), false),
            "Supplier  62%"
        );
    }

    #[test]
    fn conditional_rules_render_plain_english_if_then_rows() {
        let body = block::parse_graph_body(
            r#"{
                "viz":"event_tree",
                "nodes":[
                    {"id":"e1","name":"Supplier ready","marginal_probability":0.6},
                    {"id":"e2","name":"Ships on time","marginal_probability":0.56,"depends_on":[{"parent_event_ids":["e1"],"conditionals":[0.2,0.8]}]}
                ]
            }"#,
        )
        .expect("valid graph");
        let rules = view::format_conditional_rules(&body, 1);
        assert_eq!(
            rules,
            vec![
                "If Supplier ready does not happen → 20%".to_string(),
                "If Supplier ready happens → 80%".to_string(),
            ]
        );
        assert!(view::format_conditional_rules(&body, 0).is_empty());
    }
}
