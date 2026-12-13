//! Composition — propagate prior updates through an event tree.
//!
//! The former prediction-market composition bridge (`compose_market_tree`,
//! `convert_market_record`, and `DependencySpec`) was removed with the
//! abandoned market/CMP surface. What remains is the generic Bayesian
//! propagation used by `scenario_propagate`.

use std::collections::HashMap;

use super::build_event_tree;

use crate::types::{EventTree, ScenarioError, ScenarioEvent};

/// One step in a propagation journal: a node's marginal before and after a
/// prior update elsewhere in the tree. The journal is the tâtonnement record:
/// each entry is one round of the market's one-step-ahead adjustment
/// (Bhattacharya Prop. 6, arXiv:2211.03244).
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct PropagationEntry {
    pub event_id: String,
    pub marginal_before: f64,
    pub marginal_after: f64,
    pub delta: f64,
}

/// Result of updating one node's prior and propagating through the tree.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct PropagationResult {
    /// The updated tree (all marginals recomputed).
    pub tree: EventTree,
    /// Every node whose marginal changed (including the updated node itself),
    /// in topological order.
    pub journal: Vec<PropagationEntry>,
    /// Joint probability before and after.
    pub joint_before: f64,
    pub joint_after: f64,
}

/// Update one event's prior probability and propagate the change through the
/// tree: every descendant marginal and the joint are recomputed.
///
/// This closes the gap identified at territory-map C30 (scalar Bayes only):
/// `scenario_update` revises a probability in isolation; this function
/// recomputes the whole tree so downstream consumers always read a coherent
/// joint.
///
/// The update sets the node's *prior* (its stored `probability`); CPTs are
/// untouched — conditioning structure is caller-authored and stable under
/// evidence revision. Nodes not reachable from the updated node are
/// unaffected but are re-validated with the tree (cheap, and keeps one
/// validation path).
pub(crate) fn propagate_prior_update(
    events: &[ScenarioEvent],
    updated_event_id: &str,
    new_prior: f64,
) -> Result<PropagationResult, ScenarioError> {
    if !new_prior.is_finite() || !(0.0..=1.0).contains(&new_prior) {
        return Err(ScenarioError::InvalidProbability(
            updated_event_id.to_string(),
            new_prior,
        ));
    }

    // Baseline tree (before).
    let tree_before = build_event_tree(events)?;
    let marginal_before: HashMap<String, f64> = tree_before
        .nodes
        .iter()
        .map(|n| (n.event.id.clone(), n.marginal_probability))
        .collect();

    // Apply the prior update.
    let mut updated_events = events.to_vec();
    let target = updated_events
        .iter_mut()
        .find(|e| e.id == updated_event_id)
        .ok_or_else(|| ScenarioError::EventNotFound(updated_event_id.to_string()))?;
    target.probability = new_prior;
    target.update_count += 1;

    // Rebuilt tree (after).
    let tree_after = build_event_tree(&updated_events)?;

    let mut journal: Vec<PropagationEntry> = Vec::new();
    for node in &tree_after.nodes {
        let before = marginal_before
            .get(&node.event.id)
            .copied()
            .unwrap_or(node.marginal_probability);
        let delta = node.marginal_probability - before;
        if delta.abs() > 1e-12 {
            journal.push(PropagationEntry {
                event_id: node.event.id.clone(),
                marginal_before: before,
                marginal_after: node.marginal_probability,
                delta,
            });
        }
    }

    Ok(PropagationResult {
        joint_before: tree_before.joint_probability,
        joint_after: tree_after.joint_probability,
        tree: tree_after,
        journal,
    })
}
