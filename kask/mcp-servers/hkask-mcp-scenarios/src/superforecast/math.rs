//! Forecast math — pure deterministic functions: Fermi decomposition, event-tree
//! conditional probability propagation, Brier scoring, sensitivity ranking, and
//! framing-document construction. No I/O, no `ForecastStore` state — the stateful
//! orchestration (assessment, composition, conversion, persistence) remains in
//! `superforecast.rs`.
//!
//! Extracted from `superforecast.rs` (deep-module split).

use std::collections::{HashMap, HashSet};

use hkask_forecast as forecast;

use crate::requests::{FramingAnswers, StakeholderAnswer};
use crate::types::{
    EventTree, EventTreeNode, FramingDocument, ScenarioError, ScenarioEvent, ScenarioType,
    StakeholderConfig, SubQuestion, TimeHorizon, UseCase,
};
// ── Fermi decomposition ────────────────────────────────────────────────────

/// Fermi decomposition calibration. Converts SubQuestion to FermiQuestion and
/// delegates to the shared hkask-forecast engine.
#[must_use = "calibration result should be used or the error handled"]
pub fn calibrate_from_fermi(sub_questions: &[SubQuestion]) -> Result<f64, ScenarioError> {
    let fqs: Vec<forecast::FermiQuestion> = sub_questions
        .iter()
        .map(|sq| forecast::FermiQuestion::new(sq.question.clone(), sq.estimate, sq.confidence))
        .collect();
    Ok(forecast::calibrate_from_fermi(&fqs)?)
}

// ── Event tree computation ─────────────────────────────────────────────────

/// Compute marginal probabilities for all events in a dependency tree
/// via full joint conditional-table marginalization under parent independence.
///
/// Root events (no parents) use their stored probability.
/// Dependent events marginalize over the full joint truth-assignment space
/// of each dependency group:
///
///   P_g(E) = Sum_a P_g(E | a) * Product_i P(p_i)^{a_i} * (1-P(p_i))^{1-a_i}
///
/// where a ranges over the 2^n bitmap of group g's parent truth assignments,
/// and parent probabilities P(p_i) are assumed independent.
///
/// # Multi-group combination rule (noisy-OR)
///
/// When `depends_on` holds more than one dependency group, each group is
/// marginalized independently and the per-group marginals are combined by
/// noisy-OR:
///
///   P(E) = 1 - Product_g (1 - P_g(E))
///
/// Rationale: disjoint groups (overlap is rejected at validation) model
/// separate sufficient causal mechanisms for E, each of which produces E
/// with probability P_g(E) on its own; E occurs iff at least one mechanism
/// fires, and the mechanisms are assumed independent — the same independence
/// assumption the per-group formula already makes between parents. Noisy-OR
// is the standard closed form under that assumption and reduces to the
// single-group formula when there is one group (1-(1-p) ≈ p, within 1 ULP in
// IEEE-754), so single-group results differ by at most one ULP — numerically
// negligible.
///
/// Returns a map of event_id -> resolved marginal probability.
pub(crate) fn compute_marginal_probabilities(
    events: &[ScenarioEvent],
    topo_order: &[String],
) -> HashMap<String, f64> {
    let event_map: HashMap<&str, &ScenarioEvent> =
        events.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut resolved: HashMap<String, f64> = HashMap::new();

    for id in topo_order {
        let event = match event_map.get(id.as_str()) {
            Some(e) => e,
            None => continue,
        };

        if event.depends_on.is_empty() {
            // Root node: use own probability
            resolved.insert(id.clone(), event.probability);
        } else {
            // Full joint marginalization per dependency group under parent
            // independence, delegated to the shared `hkask_forecast::marginalize`
            // so this and the graph widget's re-propagation stay one source of
            // truth for the per-group formula. Groups are then combined by
            // noisy-OR (see the doc comment above for the rule and rationale).
            let group_marginals: Vec<f64> = event
                .depends_on
                .iter()
                .map(|dep| {
                    let parent_probs: Vec<f64> = dep
                        .parent_event_ids
                        .iter()
                        .map(|pid| {
                            resolved.get(pid).copied().unwrap_or_else(|| {
                                tracing::warn!(
                                    parent_id = %pid,
                                    event_id = %id,
                                    "Parent not found in resolved map; defaulting to 0.0"
                                );
                                0.0
                            })
                        })
                        .collect();
                    hkask_forecast::marginalize(&parent_probs, &dep.conditionals)
                })
                .collect();

            let marginal = hkask_forecast::combine_independent_channels(&group_marginals);
            resolved.insert(id.clone(), marginal.clamp(0.0, 1.0));
        }
    }

    resolved
}

/// Build a full event tree from a list of events.
/// Topologically sorts based on dependencies, computes marginal probabilities,
/// and produces an EventTree with resolved nodes.
#[must_use = "tree should be used or error inspected"]
pub(crate) fn build_event_tree(events: &[ScenarioEvent]) -> Result<EventTree, ScenarioError> {
    if events.is_empty() {
        return Err(ScenarioError::NoEvents);
    }

    // Validate all events. Ids key every map below, so a blank or repeated
    // id is refused by name before it can surface as a false cycle.
    let mut seen_ids = HashSet::new();
    for event in events {
        if event.id.trim().is_empty() || !seen_ids.insert(event.id.as_str()) {
            return Err(ScenarioError::DuplicateEvent(event.id.clone()));
        }
        event.validate()?;
    }

    // Topological sort by Kahn's algorithm
    let toposort = topological_sort(events)?;
    if !parents_are_independent(events) {
        return Err(ScenarioError::InvalidInput(
            "multiply-connected dependency graph: this engine requires a polytree to compute coherent probabilities".into(),
        ));
    }

    // Identify root nodes (no dependencies)
    let root_ids: Vec<String> = events
        .iter()
        .filter(|e| e.depends_on.is_empty())
        .map(|e| e.id.clone())
        .collect();

    // Compute marginal probabilities
    let marginals = compute_marginal_probabilities(events, &toposort);

    // Build tree nodes
    let event_map: HashMap<&str, &ScenarioEvent> =
        events.iter().map(|e| (e.id.as_str(), e)).collect();

    let mut nodes: Vec<EventTreeNode> = Vec::new();

    for id in &toposort {
        let event = event_map
            .get(id.as_str())
            .ok_or_else(|| ScenarioError::EventNotFound(id.clone()))?;
        let marginal = marginals.get(id).copied().unwrap_or(event.probability);

        // Certainty distance: |P - 0.5| × 2 — how far from coin-flip
        // (1 = most certain, 0 = coin-flip). The sensitivity ranking
        // inverts this to rank uncertainty.
        let certainty_distance = (marginal - 0.5).abs() * 2.0; // scale to [0, 1]

        nodes.push(EventTreeNode {
            event: (*event).clone(),
            marginal_probability: marginal,
            certainty_distance,
        });
    }

    let joint_prob = joint_probability(&nodes);

    let subject = events
        .first()
        .map(|e| e.subject.clone())
        .unwrap_or_default();
    let time_horizon = events
        .first()
        .map(|e| e.time_horizon)
        .unwrap_or(TimeHorizon::Strategic);
    let scenario_type = events
        .first()
        .map(|e| e.scenario_type)
        .unwrap_or(ScenarioType::StrategicDecision);

    Ok(EventTree {
        subject,
        time_horizon,
        scenario_type,
        nodes,
        root_ids,
        topo_order: toposort,
        joint_probability: joint_prob,
    })
}

/// Probability that every event occurs, from resolved nodes in topological
/// order: each root contributes its marginal, and each dependent node
/// contributes its all-parents-true conditional (groups combined by the same
/// noisy-OR rule as the marginal computation).
fn joint_probability(nodes: &[EventTreeNode]) -> f64 {
    nodes
        .iter()
        .map(|node| {
            if node.event.depends_on.is_empty() {
                node.marginal_probability
            } else {
                // All-parents-true conditional per group:
                // conditionals[last] = P_g(E | all of group g's parents
                // true). With multiple groups, combine by noisy-OR so the
                // factor is P(E | every parent in every group true).
                let all_parents_true: Vec<f64> = node
                    .event
                    .depends_on
                    .iter()
                    .map(|dep| dep.conditionals.last().copied().unwrap_or(0.0))
                    .collect();
                forecast::combine_independent_channels(&all_parents_true)
            }
        })
        .product()
}

/// Kahn's algorithm for topological sort of events by dependency graph.
fn topological_sort(events: &[ScenarioEvent]) -> Result<Vec<String>, ScenarioError> {
    let event_ids: Vec<String> = events.iter().map(|e| e.id.clone()).collect();
    let id_set: HashSet<&str> = event_ids.iter().map(|s| s.as_str()).collect();

    // Build adjacency list and in-degree map. The in-degree map is a
    // BTreeMap so the zero-in-degree seed (and with it the whole Kahn
    // order, the nodes array, and the joint product's float order) is
    // deterministic run-to-run — a HashMap seed varied the tree's order
    // for identical input.
    let mut in_degree: std::collections::BTreeMap<String, u32> =
        event_ids.iter().map(|id| (id.clone(), 0)).collect();
    let mut adjacency: HashMap<String, Vec<String>> = event_ids
        .iter()
        .map(|id| (id.clone(), Vec::new()))
        .collect();

    for event in events {
        for dep in &event.depends_on {
            for parent_id in &dep.parent_event_ids {
                if !id_set.contains(parent_id.as_str()) {
                    return Err(ScenarioError::UnknownParent(
                        event.id.clone(),
                        parent_id.clone(),
                    ));
                }
                adjacency
                    .get_mut(parent_id)
                    .ok_or_else(|| ScenarioError::EventNotFound(parent_id.clone()))?
                    .push(event.id.clone());
                *in_degree
                    .get_mut(&event.id)
                    .ok_or_else(|| ScenarioError::EventNotFound(event.id.clone()))? += 1;
            }
        }
    }

    // Kahn's algorithm
    let mut queue: Vec<String> = in_degree
        .iter()
        .filter(|(_, deg)| **deg == 0)
        .map(|(id, _)| id.clone())
        .collect();
    let mut sorted: Vec<String> = Vec::new();

    while let Some(node) = queue.pop() {
        sorted.push(node.clone());
        if let Some(children) = adjacency.get(&node) {
            for child in children {
                if let Some(deg) = in_degree.get_mut(child) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push(child.clone());
                    }
                }
            }
        }
    }

    if sorted.len() != events.len() {
        return Err(ScenarioError::CycleDetected);
    }

    Ok(sorted)
}

/// Whether every node's parents are independent of one another, which is
/// conservatively guaranteed for the supported model when the underlying
/// undirected graph has no cycle. Used both for admission and for flagging
/// pre-existing project trees that were quantified with the old approximation.
pub(crate) fn parents_are_independent(events: &[ScenarioEvent]) -> bool {
    let index: HashMap<&str, usize> = events
        .iter()
        .enumerate()
        .map(|(i, event)| (event.id.as_str(), i))
        .collect();
    let mut root: Vec<usize> = (0..events.len()).collect();
    fn find(root: &mut [usize], mut node: usize) -> usize {
        while root[node] != node {
            root[node] = root[root[node]];
            node = root[node];
        }
        node
    }
    for (child, event) in events.iter().enumerate() {
        for dep in &event.depends_on {
            for parent_id in &dep.parent_event_ids {
                let Some(&parent) = index.get(parent_id.as_str()) else {
                    continue;
                };
                let (a, b) = (find(&mut root, parent), find(&mut root, child));
                if a == b {
                    return false;
                }
                root[a] = b;
            }
        }
    }
    true
}

// ── Sensitivity: which events drive outcome variance ───────────────────────

/// Rank events by their contribution to outcome uncertainty.
/// Uses |P - 0.5| as a proxy — events closer to 0.5 contribute
/// more uncertainty because they're closer to a coin flip.
/// Higher score = more uncertainty.
#[must_use = "ranking result should be used"]
pub(crate) fn sensitivity_ranking(tree: &EventTree) -> Vec<(String, f64)> {
    let mut ranked: Vec<(String, f64)> = tree
        .nodes
        .iter()
        .map(|n| (n.event.id.clone(), 1.0 - n.certainty_distance))
        .collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    ranked
}

// ── Forecast record helpers ────────────────────────────────────────────────

// Brainstorming and framing templates moved to `templates` module.

/// Structure a completed framing conversation into a FramingDocument.
/// Takes the subject and the typed conversation answers, validates the two
/// closed vocabularies, and produces a FramingDocument suitable for feeding
/// into scenario_brainstorm.
pub(crate) fn structure_framing_document(
    subject: &str,
    answers: &FramingAnswers,
) -> Result<FramingDocument, ScenarioError> {
    if subject.trim().is_empty() {
        return Err(ScenarioError::InvalidInput(
            "subject must be non-empty".into(),
        ));
    }
    for (index, entry) in answers.evidence_ledger.iter().enumerate() {
        if entry.claim.trim().is_empty() {
            return Err(ScenarioError::InvalidInput(format!(
                "evidence_ledger[{index}].claim must be non-empty"
            )));
        }
        if entry.source_refs.is_empty()
            || entry
                .source_refs
                .iter()
                .any(|source_ref| source_ref.trim().is_empty())
        {
            return Err(ScenarioError::InvalidInput(format!(
                "evidence_ledger[{index}].source_refs must contain at least one non-empty source reference"
            )));
        }
        if chrono::DateTime::parse_from_rfc3339(&entry.observed_at).is_err() {
            return Err(ScenarioError::InvalidInput(format!(
                "evidence_ledger[{index}].observed_at must be RFC 3339"
            )));
        }
    }
    // The two closed vocabularies are the ones scenario_frame's own template
    // names. An absent key takes the default; a value outside the set is
    // refused, never silently replaced by the default.
    let time_horizon = match answers.time_horizon.as_deref() {
        None => TimeHorizon::Strategic,
        Some(value) => TimeHorizon::parse(value).ok_or_else(|| {
            ScenarioError::InvalidInput(format!(
                "time_horizon '{value}' must be one of: {}",
                crate::requests::TIME_HORIZONS.join(", ")
            ))
        })?,
    };
    let use_case = match answers.use_case.as_deref() {
        None => UseCase::LandscapeExploration,
        Some(value) => serde_json::from_value::<UseCase>(serde_json::Value::String(
            value.to_owned(),
        ))
        .map_err(|_| {
            ScenarioError::InvalidInput(format!(
                "use_case '{value}' must be one of: strategic_decision, investment_thesis, monitoring_dashboard, landscape_exploration, contingency_planning"
            ))
        })?,
    };

    let stakeholders: Vec<StakeholderConfig> = answers
        .stakeholders
        .iter()
        .map(|answer| match answer {
            StakeholderAnswer::Role(role) => StakeholderConfig {
                role: role.clone(),
                primary_concern: String::new(),
                likely_blind_spots: Vec::new(),
                include_as_persona: true,
            },
            StakeholderAnswer::Detailed(detail) => StakeholderConfig {
                role: detail.role.clone(),
                primary_concern: detail.primary_concern.clone(),
                likely_blind_spots: detail.likely_blind_spots.clone(),
                include_as_persona: detail.include_as_persona,
            },
        })
        .collect();

    Ok(FramingDocument {
        focal_question: answers.focal_question.clone(),
        decision_at_stake: answers.decision_at_stake.clone(),
        time_horizon,
        action_deadline: answers
            .action_deadline
            .clone()
            .filter(|deadline| !deadline.is_empty()),
        in_scope: answers.in_scope.clone(),
        out_of_scope: answers.out_of_scope.clone(),
        stakeholders,
        use_case,
        success_criteria: answers.success_criteria.clone(),
        constraints: answers.constraints.clone(),
        surfaced_assumptions: answers.surfaced_assumptions.clone(),
        exploration_prompts: answers.exploration_prompts.clone(),
        evidence_ledger: answers.evidence_ledger.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{EventDependency, ScenarioEvent, ScenarioType, TimeHorizon};
    use chrono::NaiveDate;

    /// A hand-usable event constructor with the non-structural fields
    /// pinned (mirrors the property_tests builder).
    fn event(id: &str, depends_on: Vec<EventDependency>) -> ScenarioEvent {
        ScenarioEvent {
            id: id.to_string(),
            name: format!("Event {id}"),
            question: format!("Does event {id} occur?"),
            deadline: NaiveDate::from_ymd_opt(2027, 12, 31).expect("valid static date"),
            time_horizon: TimeHorizon::Strategic,
            scenario_type: ScenarioType::StrategicDecision,
            subject: "topo-tests".to_string(),
            probability: 0.5,
            basis: None,
            depends_on,
            sub_questions: Vec::new(),
            base_rate: None,
            reference_class: None,
            update_count: 0,
        }
    }

    fn dep(parents: &[&str]) -> EventDependency {
        EventDependency {
            parent_event_ids: parents.iter().map(|p| p.to_string()).collect(),
            conditionals: vec![1.0; 1 << parents.len()],
        }
    }

    /// The topological order is deterministic: three independent roots and
    /// one child of all three. The former HashMap seed varied the order
    /// run-to-run (and with it the nodes array and the joint product's
    /// float multiplication order) for identical input — the BTreeMap
    /// seed makes the Kahn order reproducible.
    #[test]
    fn topological_order_is_deterministic() {
        let events = vec![
            event("a", vec![]),
            event("b", vec![]),
            event("c", vec![]),
            event("child", vec![dep(&["a", "b", "c"])]),
        ];
        let first = topological_sort(&events).expect("acyclic");
        let second = topological_sort(&events).expect("acyclic");
        assert_eq!(first, second, "identical input must yield identical order");
        // The BTreeMap seed sorts the zero-in-degree roots; the LIFO queue
        // pops them reverse-sorted, then the child.
        assert_eq!(first, vec!["c", "b", "a", "child"]);
    }
}
