//! Read-only relation graph over resolved ontology concepts.
//!
//! Edges carry their authority: derived constituent edges come from the
//! recorded operator rulings; published edges (direct parents and inverse
//! properties) come from the pinned source file that states them. This is not
//! an instance-fact graph or an OWL reasoner: no transitive or inferred edge is
//! ever added. A path proves only the stated relations between concept IDs.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

#[cfg(test)]
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{derived, published, term_resolution::resolve_term};

pub const MAX_HOPS: u8 = 4;
const MAX_VISITS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    HasConstituent,
    InverseOf,
    /// The source directly states the parent: SUMO `subclass`, `instance`,
    /// `subrelation`, `subAttribute`; schema.org `subTypeOf`, `subPropertyOf`,
    /// or an enumeration member's type.
    HasParent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationEdge {
    pub from: String,
    pub relation: Relation,
    pub to: String,
    /// Published page or recorded operator ruling; never a model-supplied URI.
    pub authority: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraversalStatus {
    Neighbors,
    PathFound,
    NoSupportedPath,
    InvalidQuery,
    BudgetExhausted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraversalResult {
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    pub status: TraversalStatus,
    /// Outgoing edges for a neighbor query, or ordered edges of the shortest
    /// supported directed path for a path query. Never inferred transitive edges.
    pub edges: Vec<RelationEdge>,
    pub visited_nodes: usize,
    pub max_hops: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug)]
pub struct OntologyGraph {
    outgoing: HashMap<String, Vec<RelationEdge>>,
}

impl OntologyGraph {
    fn from_edges(mut edges: Vec<RelationEdge>) -> Self {
        // Insertion order must not change the chosen equal-length path.
        edges.sort_by(|a, b| {
            (&a.from, &a.to, a.relation, &a.authority).cmp(&(
                &b.from,
                &b.to,
                b.relation,
                &b.authority,
            ))
        });
        edges.dedup();
        let mut outgoing: HashMap<String, Vec<RelationEdge>> = HashMap::new();
        for edge in edges {
            outgoing.entry(edge.from.clone()).or_default().push(edge);
        }
        Self { outgoing }
    }

    fn build() -> Self {
        let mut edges = Vec::new();
        for concept in derived::DERIVED_CONCEPTS {
            for constituent in concept.constituents {
                let Some(resolved) = resolve_term(constituent) else {
                    continue;
                };
                if resolved.concept == concept.term {
                    continue;
                }
                edges.push(RelationEdge {
                    from: concept.term.to_string(),
                    relation: Relation::HasConstituent,
                    to: resolved.concept,
                    authority: concept.authority.to_string(),
                });
            }
        }
        // Relations BETWEEN published vocabulary terms, never instance facts.
        // Each edge is asserted by the source row of its `from` term.
        for term in published::terms() {
            for (relation, targets) in [
                (Relation::HasParent, &term.parents),
                (Relation::InverseOf, &term.inverse_of),
            ] {
                for target in targets {
                    edges.push(RelationEdge {
                        from: term.concept.to_string(),
                        relation,
                        to: (*target).to_string(),
                        authority: term.source.to_string(),
                    });
                }
            }
        }
        Self::from_edges(edges)
    }

    /// Return outgoing relations or the shortest directed path, with explicit
    /// absence and budget states. BFS is non-recursive and deterministic.
    pub fn traverse(
        &self,
        from_term: &str,
        to_term: Option<&str>,
        max_hops: u8,
    ) -> TraversalResult {
        let from = resolve_term(from_term);
        let to = to_term.and_then(resolve_term);
        let mut result = TraversalResult {
            from: from.as_ref().map(|source| source.concept.clone()),
            to: to.as_ref().map(|target| target.concept.clone()),
            status: TraversalStatus::NoSupportedPath,
            edges: Vec::new(),
            visited_nodes: 0,
            max_hops,
            note: None,
        };
        if !(1..=MAX_HOPS).contains(&max_hops) || (to_term.is_none() && max_hops != 1) {
            result.status = TraversalStatus::InvalidQuery;
            result.note = Some(format!(
                "max_hops must be 1..={MAX_HOPS} for a path, and 1 for neighbors"
            ));
            return result;
        }
        let Some(from) = from else {
            result.note = Some(
                "The source term did not resolve to a published or derived concept; no graph identity is available"
                    .to_string(),
            );
            return result;
        };
        if to_term.is_some() && to.is_none() {
            result.note = Some(
                "The destination term did not resolve to a published or derived concept; no graph identity is available"
                    .to_string(),
            );
            return result;
        }
        let start = from.concept;
        let Some(target) = to.map(|resolved| resolved.concept) else {
            result.visited_nodes = 1;
            let edges = self
                .outgoing
                .get(&start)
                .map(Vec::as_slice)
                .unwrap_or_default();
            if edges.len() > MAX_VISITS {
                result.status = TraversalStatus::BudgetExhausted;
                result.note = Some(
                    "Outgoing edge budget exhausted; neighbor set is not complete".to_string(),
                );
                return result;
            }
            result.status = TraversalStatus::Neighbors;
            result.edges = edges.to_vec();
            return result;
        };
        if start == target {
            result.note = Some("Identical anchors do not establish a relation".to_string());
            return result;
        }

        let mut queue = VecDeque::from([(start.clone(), 0_u8)]);
        let mut seen = HashSet::from([start]);
        let mut parents: HashMap<String, RelationEdge> = HashMap::new();
        while let Some((node, depth)) = queue.pop_front() {
            if depth == max_hops {
                continue;
            }
            if let Some(edges) = self.outgoing.get(&node) {
                for edge in edges {
                    if seen.contains(&edge.to) {
                        continue;
                    }
                    if seen.len() == MAX_VISITS {
                        result.status = TraversalStatus::BudgetExhausted;
                        result.visited_nodes = seen.len();
                        result.note = Some("Traversal visit budget exhausted; absence of a path is not established".to_string());
                        return result;
                    }
                    seen.insert(edge.to.clone());
                    parents.insert(edge.to.clone(), edge.clone());
                    if edge.to == target {
                        let mut cursor = target;
                        while let Some(previous) = parents.get(&cursor) {
                            result.edges.push(previous.clone());
                            cursor = previous.from.clone();
                        }
                        result.edges.reverse();
                        result.status = TraversalStatus::PathFound;
                        result.visited_nodes = seen.len();
                        return result;
                    }
                    queue.push_back((edge.to.clone(), depth + 1));
                }
            }
        }
        result.visited_nodes = seen.len();
        result.note = Some("No supported directed path within the searched graph and hop bound; this does not prove the relation false".to_string());
        result
    }
}

static GRAPH: OnceLock<OntologyGraph> = OnceLock::new();

pub fn graph() -> &'static OntologyGraph {
    GRAPH.get_or_init(OntologyGraph::build)
}

/// Static TBox self-consistency defect detected over stated ontology relations.
///
/// Grounded in W3C OWL 2 Direct Semantics (2012) and Tarjan (1972) SCC cycle
/// localization (`kask/docs/research/temporal-bitemporal-and-tbox-reference-models.md`
/// §§5–6). This audit inspects only stated edges in [`OntologyGraph`]; it never
/// adds inferred edges or alters traversal behavior.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GraphDefect {
    /// A directed cycle of `Relation::HasParent` edges (`A -> ... -> A`).
    /// Canonicalized so `path[0]` is the lexicographically smallest concept ID.
    ParentCycle { path: Vec<String> },
    /// A concept declares `Relation::InverseOf` pointing to itself (disguised
    /// symmetric property).
    InverseOfSelf { concept: String },
    /// `concept` declares `Relation::InverseOf` pointing to `target`, but
    /// `target` does not state the reciprocal `InverseOf` back to `concept`.
    InverseNotMutual {
        concept: String,
        target: String,
        target_inverses: Vec<String>,
    },
}

/// Run a deterministic static TBox self-consistency audit over stated edges in
/// `graph`: checks `Relation::HasParent` acyclicity via iterative Tarjan SCC
/// and `Relation::InverseOf` non-reflexivity and mutuality.
#[cfg(test)]
pub fn audit_graph_consistency(graph: &OntologyGraph) -> Vec<GraphDefect> {
    let mut defects = Vec::new();

    // 1. InverseOf non-reflexivity and mutuality.
    let mut inverses: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (from, edges) in &graph.outgoing {
        for edge in edges {
            if edge.relation == Relation::InverseOf {
                inverses
                    .entry(from.as_str())
                    .or_default()
                    .insert(edge.to.as_str());
            }
        }
    }
    for (&concept, targets) in &inverses {
        for &target in targets {
            if target == concept {
                defects.push(GraphDefect::InverseOfSelf {
                    concept: concept.to_string(),
                });
            } else {
                let back = inverses.get(target);
                if !back.is_some_and(|set| set.contains(concept)) {
                    defects.push(GraphDefect::InverseNotMutual {
                        concept: concept.to_string(),
                        target: target.to_string(),
                        target_inverses: back
                            .map(|set| set.iter().map(|s| (*s).to_string()).collect())
                            .unwrap_or_default(),
                    });
                }
            }
        }
    }

    // 2. HasParent cycle localization via iterative Tarjan SCC (O(|V| + |E|)).
    let mut parent_adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (from, edges) in &graph.outgoing {
        for edge in edges {
            if edge.relation == Relation::HasParent {
                parent_adj
                    .entry(from.as_str())
                    .or_default()
                    .push(edge.to.as_str());
            }
        }
    }
    for targets in parent_adj.values_mut() {
        targets.sort_unstable();
        targets.dedup();
    }

    let sccs = tarjan_sccs(&parent_adj);
    for mut scc in sccs {
        scc.sort_unstable();
        if scc.len() == 1 {
            let only = scc[0];
            if parent_adj
                .get(only)
                .is_some_and(|targets| targets.contains(&only))
            {
                defects.push(GraphDefect::ParentCycle {
                    path: vec![only.to_string()],
                });
            }
            continue;
        }
        // Extract one canonical shortest cycle starting and ending at the
        // lexicographically smallest node in this SCC.
        let scc_set: HashSet<&str> = scc.iter().copied().collect();
        let start = scc[0];
        if let Some(cycle) = shortest_cycle_in_scc(start, &scc_set, &parent_adj) {
            defects.push(GraphDefect::ParentCycle { path: cycle });
        }
    }

    defects.sort();
    defects.dedup();
    defects
}

/// Iterative Tarjan SCC over a sorted adjacency map (avoids call-stack overflow
/// on deep taxonomies).
#[cfg(test)]
fn tarjan_sccs<'a>(adj: &BTreeMap<&'a str, Vec<&'a str>>) -> Vec<Vec<&'a str>> {
    let mut index_map: HashMap<&'a str, usize> = HashMap::new();
    let mut lowlink: HashMap<&'a str, usize> = HashMap::new();
    let mut on_stack: HashSet<&'a str> = HashSet::new();
    let mut stack: Vec<&'a str> = Vec::new();
    let mut sccs: Vec<Vec<&'a str>> = Vec::new();
    let mut next_index = 0usize;

    for &root in adj.keys() {
        if index_map.contains_key(root) {
            continue;
        }
        index_map.insert(root, next_index);
        lowlink.insert(root, next_index);
        next_index += 1;
        stack.push(root);
        on_stack.insert(root);

        let mut frames: Vec<(&'a str, usize)> = vec![(root, 0)];
        while let Some(&(v, idx)) = frames.last() {
            let neighbors = adj.get(v).map(Vec::as_slice).unwrap_or(&[]);
            if let Some(&w) = neighbors.get(idx) {
                if let Some(frame) = frames.last_mut() {
                    frame.1 += 1;
                }
                if !index_map.contains_key(w) {
                    index_map.insert(w, next_index);
                    lowlink.insert(w, next_index);
                    next_index += 1;
                    stack.push(w);
                    on_stack.insert(w);
                    frames.push((w, 0));
                } else if on_stack.contains(w) {
                    let w_idx = index_map[w];
                    if let Some(lv) = lowlink.get_mut(v) {
                        *lv = (*lv).min(w_idx);
                    }
                }
                continue;
            }
            frames.pop();
            let lv = lowlink[v];
            if let Some(&(parent, _)) = frames.last() {
                if let Some(lp) = lowlink.get_mut(parent) {
                    *lp = (*lp).min(lv);
                }
            }
            if lv == index_map[v] {
                let mut component = Vec::new();
                while let Some(w) = stack.pop() {
                    on_stack.remove(w);
                    component.push(w);
                    if w == v {
                        break;
                    }
                }
                sccs.push(component);
            }
        }
    }
    sccs
}

/// Shortest directed cycle from `start` back to `start` restricted to `scc`.
#[cfg(test)]
fn shortest_cycle_in_scc<'a>(
    start: &'a str,
    scc: &HashSet<&'a str>,
    adj: &BTreeMap<&'a str, Vec<&'a str>>,
) -> Option<Vec<String>> {
    let mut queue: VecDeque<&'a str> = VecDeque::new();
    let mut prev: HashMap<&'a str, &'a str> = HashMap::new();
    for &next in adj.get(start)? {
        if !scc.contains(next) {
            continue;
        }
        if next == start {
            return Some(vec![start.to_string()]);
        }
        if prev.insert(next, start).is_none() {
            queue.push_back(next);
        }
    }
    while let Some(node) = queue.pop_front() {
        let Some(neighbors) = adj.get(node) else {
            continue;
        };
        for &next in neighbors {
            if !scc.contains(next) {
                continue;
            }
            if next == start {
                let mut path = vec![node.to_string()];
                let mut cursor = node;
                while let Some(&p) = prev.get(cursor) {
                    path.push(p.to_string());
                    if p == start {
                        break;
                    }
                    cursor = p;
                }
                path.reverse();
                return Some(path);
            }
            if prev.insert(next, node).is_none() {
                queue.push_back(next);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_two_hop_path_carries_each_distinct_ruling() {
        let path = graph().traverse("sustainable growth rate", Some("net margin"), 2);
        assert_eq!(path.status, TraversalStatus::PathFound);
        assert_eq!(path.edges.len(), 2);
        assert_eq!(path.edges[0].from, "sustainable_growth_rate");
        assert_eq!(path.edges[0].to, "return_on_equity");
        assert_eq!(path.edges[1].to, "net_margin");
        for edge in path.edges {
            assert_eq!(edge.relation, Relation::HasConstituent);
            assert!(edge.authority.contains("operator ruling"));
        }
        // Pin the whole reviewed constituent set, not only one selected path:
        // a wrongly added edge with the same authority must fail this test.
        for (term, expected) in [
            (
                "sustainable growth rate",
                &["retention", "return_on_equity"][..],
            ),
            (
                "return on equity",
                &[
                    "asset_turnover",
                    "equity",
                    "equity_multiplier",
                    "net_income",
                    "net_margin",
                ][..],
            ),
        ] {
            let actual: Vec<_> = graph()
                .traverse(term, None, 1)
                .edges
                .into_iter()
                .map(|edge| edge.to)
                .collect();
            assert_eq!(actual, expected, "incorrect constituent edge for {term}");
        }
    }

    /// expect: every published edge is stated by its source row and cites
    /// that source; inverse properties run in both published directions.
    #[test]
    fn published_relation_is_source_pinned_and_directional() {
        let forward = graph().traverse("schema:hasPart", None, 1);
        assert_eq!(forward.status, TraversalStatus::Neighbors);
        let inverse: Vec<_> = forward
            .edges
            .iter()
            .filter(|edge| edge.relation == Relation::InverseOf)
            .collect();
        assert_eq!(inverse.len(), 1, "{:?}", forward.edges);
        assert_eq!(inverse[0].to, "schema:isPartOf");
        for edge in &forward.edges {
            let source = published::get(&edge.from).expect("edge source is published");
            assert_eq!(edge.authority, source.source);
            let stated = match edge.relation {
                Relation::InverseOf => &source.inverse_of,
                Relation::HasParent => &source.parents,
                Relation::HasConstituent => panic!("no ruling edge on a published term"),
            };
            assert!(stated.contains(&edge.to.as_str()), "unstated edge {edge:?}");
        }
        let reverse = graph().traverse("schema:isPartOf", Some("schema:hasPart"), 1);
        assert_eq!(reverse.status, TraversalStatus::PathFound);
        assert!(
            reverse.edges[0]
                .authority
                .contains("schemaorg-all-https-properties.csv")
        );
    }

    /// expect: published parents are traversable, one stated hop at a time,
    /// never as an inferred shortcut.
    #[test]
    fn published_parents_are_traversable_without_inferred_edges() {
        let neighbors = graph().traverse("Game", None, 1);
        let parents: Vec<_> = neighbors
            .edges
            .iter()
            .map(|edge| edge.to.as_str())
            .collect();
        assert!(parents.contains(&"sumo:Contest"), "{parents:?}");
        assert!(
            neighbors
                .edges
                .iter()
                .all(|edge| edge.relation == Relation::HasParent)
        );
        let path = graph().traverse("Game", Some("SocialInteraction"), 2);
        assert_eq!(path.status, TraversalStatus::PathFound, "{path:?}");
        assert_eq!(
            path.edges.len(),
            2,
            "Game -> Contest -> SocialInteraction, no shortcut"
        );
        assert!(
            path.edges
                .iter()
                .all(|edge| edge.authority.starts_with("Merge.kif"))
        );
    }

    #[test]
    fn absent_edge_and_too_shallow_search_cannot_support_a_conclusion() {
        let shallow = graph().traverse("sustainable growth rate", Some("net margin"), 1);
        assert_eq!(shallow.status, TraversalStatus::NoSupportedPath);
        assert!(shallow.edges.is_empty());
        let removed = OntologyGraph::from_edges(vec![RelationEdge {
            from: "sustainable_growth_rate".into(),
            to: "return_on_equity".into(),
            relation: Relation::HasConstituent,
            authority: "operator ruling 2026-09-10".into(),
        }]);
        let path = removed.traverse("sustainable growth rate", Some("net margin"), 2);
        assert_eq!(path.status, TraversalStatus::NoSupportedPath);
        assert!(path.edges.is_empty());
    }

    #[test]
    fn unresolved_terms_have_no_graph_identity() {
        let path = graph().traverse("zephyr coefficient", Some("another unknown"), 2);
        assert_eq!(path.status, TraversalStatus::NoSupportedPath);
        assert_eq!(path.from, None);
        assert_eq!(path.to, None);
        assert!(path.edges.is_empty());
        assert!(path.note.is_some());

        let missing_destination = graph().traverse("net margin", Some("another unknown"), 2);
        assert_eq!(missing_destination.status, TraversalStatus::NoSupportedPath);
        assert_eq!(missing_destination.from.as_deref(), Some("net_margin"));
        assert_eq!(missing_destination.to, None);
        assert!(missing_destination.edges.is_empty());
        assert!(missing_destination.note.is_some());

        let missing_source = graph().traverse("zephyr coefficient", None, 1);
        assert_eq!(missing_source.status, TraversalStatus::NoSupportedPath);
        assert_eq!(missing_source.from, None);
        assert!(missing_source.edges.is_empty());
    }

    #[test]
    fn query_validation_uses_the_supplied_destination() {
        let invalid_neighbors = graph().traverse("zephyr coefficient", None, 2);
        assert_eq!(invalid_neighbors.status, TraversalStatus::InvalidQuery);

        let unresolved_path = graph().traverse("net margin", Some("another unknown"), 2);
        assert_eq!(unresolved_path.status, TraversalStatus::NoSupportedPath);
    }

    #[test]
    fn bfs_is_directed_stable_and_reports_budget_exhaustion() {
        let edges = vec![
            ("sustainable_growth_rate", "schema:hasPart"),
            ("sustainable_growth_rate", "return_on_equity"),
            ("schema:hasPart", "net_margin"),
            ("return_on_equity", "net_margin"),
        ];
        let make = |ordered: Vec<(&str, &str)>| {
            OntologyGraph::from_edges(
                ordered
                    .into_iter()
                    .map(|(from, to)| RelationEdge {
                        from: from.into(),
                        to: to.into(),
                        relation: Relation::HasConstituent,
                        authority: "test".into(),
                    })
                    .collect(),
            )
        };
        let first = make(edges.clone());
        let second = make(edges.into_iter().rev().collect());
        let path = first.traverse("sustainable growth rate", Some("net margin"), 2);
        assert_eq!(path.status, TraversalStatus::PathFound);
        assert_eq!(path.edges[0].to, "return_on_equity");
        assert_eq!(
            path,
            second.traverse("sustainable growth rate", Some("net margin"), 2)
        );
        assert_eq!(
            first
                .traverse("net margin", Some("sustainable growth rate"), 2)
                .status,
            TraversalStatus::NoSupportedPath
        );
        let oversized = OntologyGraph::from_edges(
            (0..=MAX_VISITS)
                .map(|n| RelationEdge {
                    from: "schema:hasPart".to_string(),
                    to: format!("node_{n}"),
                    relation: Relation::InverseOf,
                    authority: "test".to_string(),
                })
                .collect(),
        );
        let exhausted = oversized.traverse("schema:hasPart", Some("schema:isPartOf"), 2);
        assert_eq!(exhausted.status, TraversalStatus::BudgetExhausted);
        assert_eq!(exhausted.visited_nodes, MAX_VISITS);
        assert!(exhausted.edges.is_empty());
        let neighbors = oversized.traverse("schema:hasPart", None, 1);
        assert_eq!(neighbors.status, TraversalStatus::BudgetExhausted);
        assert!(neighbors.edges.is_empty());
        assert_eq!(
            graph()
                .traverse("schema:hasPart", Some("schema:isPartOf"), 0)
                .status,
            TraversalStatus::InvalidQuery
        );
        assert_eq!(
            graph()
                .traverse("schema:hasPart", Some("schema:isPartOf"), MAX_HOPS + 1)
                .status,
            TraversalStatus::InvalidQuery
        );
        assert_eq!(
            graph()
                .traverse("schema:isPartOf", Some("net margin"), 2)
                .status,
            TraversalStatus::NoSupportedPath
        );
    }

    fn edge(from: &str, relation: Relation, to: &str) -> RelationEdge {
        RelationEdge {
            from: from.to_string(),
            relation,
            to: to.to_string(),
            authority: "test".to_string(),
        }
    }

    #[test]
    fn tbox_audit_detects_parent_cycle_once_in_canonical_order() {
        let forward = OntologyGraph::from_edges(vec![
            edge("ex:B", Relation::HasParent, "ex:C"),
            edge("ex:C", Relation::HasParent, "ex:A"),
            edge("ex:A", Relation::HasParent, "ex:B"),
        ]);
        let reversed = OntologyGraph::from_edges(vec![
            edge("ex:A", Relation::HasParent, "ex:B"),
            edge("ex:C", Relation::HasParent, "ex:A"),
            edge("ex:B", Relation::HasParent, "ex:C"),
        ]);
        let defects = audit_graph_consistency(&forward);
        assert_eq!(
            defects,
            vec![GraphDefect::ParentCycle {
                path: vec!["ex:A".into(), "ex:B".into(), "ex:C".into()],
            }]
        );
        assert_eq!(defects, audit_graph_consistency(&reversed));
    }

    #[test]
    fn tbox_audit_accepts_diamond_dag_without_cycles() {
        let dag = OntologyGraph::from_edges(vec![
            edge("ex:Leaf", Relation::HasParent, "ex:Left"),
            edge("ex:Leaf", Relation::HasParent, "ex:Right"),
            edge("ex:Left", Relation::HasParent, "ex:Root"),
            edge("ex:Right", Relation::HasParent, "ex:Root"),
        ]);
        assert!(audit_graph_consistency(&dag).is_empty());
    }

    #[test]
    fn tbox_audit_detects_self_inverse_and_non_mutual_inverse() {
        let g = OntologyGraph::from_edges(vec![
            edge("ex:sym", Relation::InverseOf, "ex:sym"),
            edge("ex:p", Relation::InverseOf, "ex:q"),
            edge("ex:q", Relation::InverseOf, "ex:r"),
            edge("ex:goodA", Relation::InverseOf, "ex:goodB"),
            edge("ex:goodB", Relation::InverseOf, "ex:goodA"),
        ]);
        let defects = audit_graph_consistency(&g);
        assert_eq!(
            defects,
            vec![
                GraphDefect::InverseOfSelf {
                    concept: "ex:sym".into(),
                },
                GraphDefect::InverseNotMutual {
                    concept: "ex:p".into(),
                    target: "ex:q".into(),
                    target_inverses: vec!["ex:r".into()],
                },
                GraphDefect::InverseNotMutual {
                    concept: "ex:q".into(),
                    target: "ex:r".into(),
                    target_inverses: vec![],
                },
            ]
        );
    }

    #[test]
    fn live_compiled_ontology_graph_has_zero_derived_defects() {
        let defects = audit_graph_consistency(graph());
        let derived_terms: HashSet<&str> =
            derived::DERIVED_CONCEPTS.iter().map(|c| c.term).collect();
        let derived_defects: Vec<&GraphDefect> = defects
            .iter()
            .filter(|d| match d {
                GraphDefect::ParentCycle { path } => {
                    path.iter().any(|n| derived_terms.contains(n.as_str()))
                }
                GraphDefect::InverseOfSelf { concept }
                | GraphDefect::InverseNotMutual { concept, .. } => {
                    derived_terms.contains(concept.as_str())
                }
            })
            .collect();
        assert!(
            derived_defects.is_empty(),
            "DERIVED_CONCEPTS must have zero TBox defects: {derived_defects:?}"
        );
    }
}
