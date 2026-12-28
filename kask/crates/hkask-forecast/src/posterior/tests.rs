use super::*;

fn node(id: &str, base: f64) -> PosteriorNode {
    PosteriorNode {
        id: id.into(),
        base_probability: base,
        parents: Vec::new(),
        dependencies: Vec::new(),
    }
}

fn dep(parent: &str, conditionals: &[f64]) -> PosteriorDependency {
    PosteriorDependency {
        parent_ids: vec![parent.into()],
        conditionals: conditionals.to_vec(),
    }
}

/// The a → b → c chain fixture — P(a)=0.5, P(b|¬a)=0.1, P(b|a)=0.6,
/// P(c|¬b)=0.2, P(c|b)=0.7 — shared by the polytree and
/// backward-inference tests. The two-node fixtures keep their own
/// constructions (their priors and shapes are each test's own).
fn chain_nodes() -> Vec<PosteriorNode> {
    let mut b = node("b", 0.0);
    b.parents = vec!["a".into()];
    b.dependencies = vec![dep("a", &[0.1, 0.6])];
    let mut c = node("c", 0.0);
    c.parents = vec!["b".into()];
    c.dependencies = vec![dep("b", &[0.2, 0.7])];
    vec![node("a", 0.5), b, c]
}

#[test]
fn root_uses_its_base_probability() {
    let nodes = vec![node("a", 0.7)];
    let m = forward_marginals(&nodes, &[0], &HashMap::new());
    assert_eq!(m, vec![0.7]);
}

#[test]
fn dependent_marginalizes_over_parents() {
    // a (0.8) → b, with P(b|¬a)=0.1, P(b|a)=0.6 → P(b)=0.1*0.2 + 0.6*0.8 = 0.5
    let a = node("a", 0.8);
    let mut b = node("b", 0.0);
    b.parents = vec!["a".into()];
    b.dependencies = vec![dep("a", &[0.1, 0.6])];
    let nodes = vec![a, b];
    let m = forward_marginals(&nodes, &[0, 1], &HashMap::new());
    assert!((m[1] - 0.5).abs() < 1e-9, "got {}", m[1]);
}

#[test]
fn hard_evidence_clamps_and_propagates_to_children() {
    // a (0.2) → b [0.1, 0.6]. Base P(b)=0.1*0.8+0.6*0.2=0.2.
    // Evidence a=0.9 → P(b)=0.1*0.1+0.6*0.9=0.55.
    let a = node("a", 0.2);
    let mut b = node("b", 0.0);
    b.parents = vec!["a".into()];
    b.dependencies = vec![dep("a", &[0.1, 0.6])];
    let nodes = vec![a, b];
    let mut evidence = HashMap::new();
    evidence.insert(0, Evidence::Hard(0.9));
    let m = forward_marginals(&nodes, &[0, 1], &evidence);
    assert!((m[0] - 0.9).abs() < 1e-9);
    assert!((m[1] - 0.55).abs() < 1e-9, "got {}", m[1]);
}

#[test]
fn soft_evidence_applies_bayesian_update() {
    // LR=1.0 is a no-op; LR=3.0 on prior 0.5 yields 0.75.
    let nodes = vec![node("a", 0.5)];
    let mut evidence = HashMap::new();
    evidence.insert(0, Evidence::Soft(1.0));
    let m = forward_marginals(&nodes, &[0], &evidence);
    assert!((m[0] - 0.5).abs() < 1e-9, "LR=1.0 no-op, got {}", m[0]);
    let mut evidence = HashMap::new();
    evidence.insert(0, Evidence::Soft(3.0));
    let m = forward_marginals(&nodes, &[0], &evidence);
    assert!(
        (m[0] - 0.75).abs() < 1e-9,
        "LR=3.0 on 0.5 → 0.75, got {}",
        m[0]
    );
}

#[test]
fn multi_group_combines_by_noisy_or() {
    // Node c with two single-parent groups: over a ([0.1, 0.6], P(a)=0.8
    // → 0.5) and over b ([0.2, 0.7], P(b)=0.5 → 0.45). Combined by the
    // server's documented noisy-OR rule: 1 − (1−0.5)(1−0.45) = 0.725 —
    // NOT the widget's former product (0.225), which disagreed with
    // scenario_quantify's multi-group marginalization.
    let a = node("a", 0.8);
    let b = node("b", 0.5);
    let mut c = node("c", 0.0);
    c.parents = vec!["a".into(), "b".into()];
    c.dependencies = vec![dep("a", &[0.1, 0.6]), dep("b", &[0.2, 0.7])];
    let nodes = vec![a, b, c];
    let m = forward_marginals(&nodes, &[0, 1, 2], &HashMap::new());
    assert!((m[2] - 0.725).abs() < 1e-9, "got {}", m[2]);
}

#[test]
fn high_fan_in_falls_back_to_base_marginal() {
    // One parent above the exact-marginalization cap exceeds the O(2^n)
    // guard; the engine falls back to the base marginal (warned, never
    // silent). The test tracks the shared constant, not a copied 21.
    let over_cap = MAX_EXACT_MARGINALIZATION_PARENTS + 1;
    let mut nodes: Vec<PosteriorNode> =
        (0..over_cap).map(|i| node(&format!("p{i}"), 0.5)).collect();
    let mut child = node("child", 0.3);
    child.parents = (0..over_cap).map(|i| format!("p{i}")).collect();
    child.dependencies = vec![PosteriorDependency {
        parent_ids: (0..over_cap).map(|i| format!("p{i}")).collect(),
        conditionals: Vec::new(),
    }];
    nodes.push(child);
    let topo: Vec<usize> = (0..nodes.len()).collect();
    let mut evidence = HashMap::new();
    evidence.insert(0, Evidence::Hard(0.9));
    let m = forward_marginals(&nodes, &topo, &evidence);
    let child_idx = nodes.len() - 1;
    assert!((m[child_idx] - 0.3).abs() < 1e-9, "got {}", m[child_idx]);
}

#[test]
fn is_polytree_true_for_chain_false_for_diamond() {
    let chain = chain_nodes();
    assert!(is_polytree(&chain));

    // Diamond: a → b, a → c, b → d, c → d — undirected cycle.
    let mut db = node("b", 0.0);
    db.parents = vec!["a".into()];
    db.dependencies = vec![dep("a", &[0.1, 0.6])];
    let mut dc = node("c", 0.0);
    dc.parents = vec!["a".into()];
    dc.dependencies = vec![dep("a", &[0.2, 0.7])];
    let mut d = node("d", 0.0);
    d.parents = vec!["b".into(), "c".into()];
    d.dependencies = vec![dep("b", &[0.1, 0.6]), dep("c", &[0.2, 0.7])];
    let diamond = vec![node("a", 0.5), db, dc, d];
    assert!(!is_polytree(&diamond));
}

fn two_nodes() -> Vec<PosteriorNode> {
    let mut b = node("b", 0.5);
    b.parents = vec!["a".into()];
    b.dependencies = vec![dep("a", &[0.2, 0.8])];
    vec![node("a", 0.5), b]
}

#[test]
fn observed_false_uses_complementary_likelihoods() {
    let actual = recompute_posteriors(
        &two_nodes(),
        &[0, 1],
        &HashMap::from([(1, Evidence::Hard(0.0))]),
    )
    .expect("possible false observation");
    assert!(
        (actual[0] - 0.2).abs() < 1e-12 && actual[1] == 0.0,
        "got {actual:?}"
    );
}

#[test]
fn absent_evidence_preserves_priors() {
    let actual =
        recompute_posteriors(&two_nodes(), &[0, 1], &HashMap::new()).expect("no observations");
    assert!(
        (actual[0] - 0.5).abs() < 1e-12 && (actual[1] - 0.5).abs() < 1e-12,
        "got {actual:?}"
    );
}

#[test]
fn fractional_observation_clamps_and_updates_ancestors() {
    let actual = recompute_posteriors(
        &two_nodes(),
        &[0, 1],
        &HashMap::from([(1, Evidence::Hard(0.9))]),
    )
    .expect("compatible marginal");
    // 0.9 * P(a|b) + 0.1 * P(a|not b) = .9*.8 + .1*.2.
    assert!(
        (actual[0] - 0.74).abs() < 1e-12 && (actual[1] - 0.9).abs() < 1e-12,
        "got {actual:?}"
    );
}

#[test]
fn multiple_fixed_marginals_do_not_drift() {
    let mut nodes = two_nodes();
    let mut sibling = node("c", 0.5);
    sibling.parents = vec!["a".into()];
    sibling.dependencies = vec![dep("a", &[0.1, 0.9])];
    nodes.push(sibling);
    let actual = recompute_posteriors(
        &nodes,
        &[0, 1, 2],
        &HashMap::from([(0, Evidence::Hard(0.8)), (1, Evidence::Hard(0.6))]),
    )
    .expect("compatible marginals");
    for (actual, expected) in actual.iter().zip([0.8, 0.6, 0.74]) {
        assert!(
            (actual - expected).abs() < 1e-12,
            "got {actual}, expected {expected}"
        );
    }
}

#[test]
fn rare_but_possible_evidence_is_not_rejected() {
    let mut nodes = two_nodes();
    nodes[1].dependencies[0].conditionals = vec![1e-20, 2e-20];
    let actual = recompute_posteriors(&nodes, &[0, 1], &HashMap::from([(1, Evidence::Hard(1.0))]))
        .expect("small positive likelihoods still define a posterior");
    assert!((actual[0] - 2.0 / 3.0).abs() < 1e-12, "got {actual:?}");
}

#[test]
fn impossible_observation_is_not_a_probability() {
    let nodes = vec![node("a", 0.0)];
    assert_eq!(
        recompute_posteriors(&nodes, &[0], &HashMap::from([(0, Evidence::Hard(1.0))])),
        Err(PosteriorError::ImpossibleEvidence)
    );
}

#[test]
fn incompatible_fractional_constraints_are_surfaced() {
    let mut nodes = two_nodes();
    nodes[1].dependencies[0].conditionals = vec![0.0, 1.0];
    assert!(matches!(
        recompute_posteriors(
            &nodes,
            &[0, 1],
            &HashMap::from([(0, Evidence::Hard(0.2)), (1, Evidence::Hard(0.8))])
        ),
        Err(PosteriorError::ImpossibleEvidence | PosteriorError::UnsatisfiedMarginals)
    ));
}

#[test]
fn incomplete_conditional_table_is_rejected() {
    let mut nodes = two_nodes();
    nodes[1].dependencies[0].conditionals.truncate(1);
    assert!(matches!(
        recompute_posteriors(&nodes, &[0, 1], &HashMap::new()),
        Err(PosteriorError::InvalidModel(_))
    ));
}

/// Independent oracle: enumerate the joint product of the supplied CPTs,
/// condition on observations, then (optionally) mix one uncertain observed
/// partition. It does not implement message passing or constraint fitting.
fn enumerated(nodes: &[PosteriorNode], evidence: &HashMap<usize, Evidence>) -> Vec<f64> {
    let index: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut joint: Vec<(usize, f64)> = (0..1usize << nodes.len())
        .map(|state| {
            let mut mass = 1.0;
            for (i, node) in nodes.iter().enumerate() {
                let p =
                    if node.dependencies.is_empty() {
                        node.base_probability
                    } else {
                        1.0 - node
                            .dependencies
                            .iter()
                            .map(|group| {
                                let assignment = group.parent_ids.iter().enumerate().fold(
                                    0,
                                    |bits, (slot, id)| {
                                        bits | (((state >> index[id.as_str()]) & 1) << slot)
                                    },
                                );
                                1.0 - group.conditionals[assignment]
                            })
                            .product::<f64>()
                    };
                mass *= if (state >> i) & 1 == 1 { p } else { 1.0 - p };
            }
            for (&i, &kind) in evidence {
                match kind {
                    Evidence::Hard(q) if q == 0.0 || q == 1.0 => {
                        if ((state >> i) & 1) as f64 != q {
                            mass = 0.0;
                        }
                    }
                    Evidence::Soft(lr) if (state >> i) & 1 == 1 => mass *= lr,
                    _ => {}
                }
            }
            (state, mass)
        })
        .collect();
    let fractional: Vec<_> = evidence
        .iter()
        .filter_map(|(&i, &kind)| match kind {
            Evidence::Hard(q) if q > 0.0 && q < 1.0 => Some((i, q)),
            _ => None,
        })
        .collect();
    assert!(
        fractional.len() <= 1,
        "oracle intentionally covers one uncertain partition only"
    );
    if let Some(&(i, q)) = fractional.first() {
        let total: f64 = joint.iter().map(|(_, mass)| mass).sum();
        let p: f64 = joint
            .iter()
            .filter(|(state, _)| (state >> i) & 1 == 1)
            .map(|(_, mass)| mass)
            .sum::<f64>()
            / total;
        for (state, mass) in &mut joint {
            *mass *= if (*state >> i) & 1 == 1 {
                q / p
            } else {
                (1.0 - q) / (1.0 - p)
            };
        }
    }
    let total: f64 = joint.iter().map(|(_, mass)| mass).sum();
    (0..nodes.len())
        .map(|i| {
            joint
                .iter()
                .filter(|(state, _)| (state >> i) & 1 == 1)
                .map(|(_, mass)| mass)
                .sum::<f64>()
                / total
        })
        .collect()
}

#[test]
fn collider_observation_explains_away_without_recycling() {
    let mut c = node("c", 0.5);
    c.parents = vec!["a".into(), "b".into()];
    c.dependencies = vec![PosteriorDependency {
        parent_ids: c.parents.clone(),
        conditionals: vec![0.0, 1.0, 1.0, 1.0],
    }];
    let actual = recompute_posteriors(
        &[node("a", 0.5), node("b", 0.5), c],
        &[0, 1, 2],
        &HashMap::from([(2, Evidence::Hard(1.0))]),
    )
    .expect("OR observation is possible");
    assert!(
        (actual[0] - 2.0 / 3.0).abs() < 1e-12
            && (actual[1] - 2.0 / 3.0).abs() < 1e-12
            && actual[2] == 1.0,
        "got {actual:?}"
    );
}

#[test]
fn noisy_or_groups_match_joint_enumeration() {
    let mut c = node("c", 0.5);
    c.parents = vec!["a".into(), "b".into()];
    c.dependencies = vec![dep("a", &[0.1, 0.6]), dep("b", &[0.2, 0.8])];
    let nodes = vec![node("a", 0.5), node("b", 0.4), c];
    let evidence = HashMap::from([(2, Evidence::Hard(1.0))]);
    let actual =
        recompute_posteriors(&nodes, &[0, 1, 2], &evidence).expect("possible noisy-OR evidence");
    for (actual, expected) in actual.iter().zip(enumerated(&nodes, &evidence)) {
        assert!(
            (actual - expected).abs() < 1e-12,
            "got {actual}, expected {expected}"
        );
    }
}

proptest::proptest! {
    #[test]
    fn supported_polytrees_match_independent_joint_enumeration(
        priors in proptest::array::uniform2(0.05f64..0.95),
        table in proptest::array::uniform4(0.05f64..0.95),
        left in proptest::array::uniform2(0.05f64..0.95),
        right in proptest::array::uniform2(0.05f64..0.95),
        observed in proptest::bool::ANY,
        target in 0.05f64..0.95,
        ratio in 0.1f64..10.0,
    ) {
        let mut c = node("c", 0.5);
        c.parents = vec!["a".into(), "b".into()];
        c.dependencies = vec![PosteriorDependency { parent_ids: c.parents.clone(), conditionals: table.to_vec() }];
        let mut d = node("d", 0.5); d.parents = vec!["c".into()]; d.dependencies = vec![dep("c", &left)];
        let mut e = node("e", 0.5); e.parents = vec!["c".into()]; e.dependencies = vec![dep("c", &right)];
        let nodes = vec![node("a", priors[0]), node("b", priors[1]), c, d, e];
        let evidence = HashMap::from([(0, Evidence::Hard(target)), (3, Evidence::Hard(f64::from(observed))), (4, Evidence::Soft(ratio))]);
        let actual = recompute_posteriors(&nodes, &[0,1,2,3,4], &evidence).expect("strictly positive finite model");
        let expected = enumerated(&nodes, &evidence);
        for (actual, expected) in actual.iter().zip(&expected) { proptest::prop_assert!((actual-expected).abs()<1e-10, "got {}, expected {}", actual, expected); }
        let reversed: Vec<_> = nodes.iter().rev().cloned().collect();
        let reordered_evidence = evidence.iter().map(|(&i,&v)| (4-i,v)).collect();
        let reordered = recompute_posteriors(&reversed, &[4,3,2,1,0], &reordered_evidence).expect("same model reordered");
        for (actual, reordered) in actual.iter().zip(reordered.iter().rev()) { proptest::prop_assert!((actual-reordered).abs()<1e-10); }
    }
}

#[test]
fn observed_child_true_uses_evidence_once() {
    let nodes = two_nodes();
    let evidence = HashMap::from([(1, Evidence::Hard(1.0))]);
    let actual = recompute_posteriors(&nodes, &[0, 1], &evidence).expect("valid two-node evidence");
    // P(a | b) = (0.5 * 0.8) / (0.5 * 0.8 + 0.5 * 0.2).
    assert!((actual[0] - 0.8).abs() < 1e-12, "got {actual:?}");
}

#[test]
fn backward_inference_updates_parent_on_leaf_evidence() {
    // Chain a → b → c. Priors: P(a)=0.5, P(b|¬a)=0.1, P(b|a)=0.6,
    // P(c|¬b)=0.2, P(c|b)=0.7. Forward: P(b)=0.35, P(c)=0.375.
    // Evidence c=0.9 (high) → P(b) and P(a) should both increase.
    let nodes = chain_nodes();
    let mut evidence = HashMap::new();
    evidence.insert(2, Evidence::Hard(0.9));
    let posteriors =
        recompute_posteriors(&nodes, &[0, 1, 2], &evidence).expect("compatible polytree evidence");
    // Mix P(node | c) and P(node | not c) using the fixed .9/.1 partition.
    for (actual, expected) in posteriors.iter().zip([0.64, 0.6048, 0.9]) {
        assert!(
            (actual - expected).abs() < 1e-12,
            "got {actual}, expected {expected}"
        );
    }
}

#[test]
fn backward_inference_updates_sibling_on_evidence() {
    // Branching polytree: a → b, a → c. Evidence on b updates a
    // (backward), then an edge-excluding message reaches sibling c
    // (forward). Neither child's evidence is counted a second time.
    let mut b = node("b", 0.0);
    b.parents = vec!["a".into()];
    b.dependencies = vec![dep("a", &[0.1, 0.9])];
    let mut c = node("c", 0.0);
    c.parents = vec!["a".into()];
    c.dependencies = vec![dep("a", &[0.2, 0.8])];
    let nodes = vec![node("a", 0.5), b, c];
    let mut evidence = HashMap::new();
    evidence.insert(1, Evidence::Hard(0.9));
    let posteriors =
        recompute_posteriors(&nodes, &[0, 1, 2], &evidence).expect("compatible polytree evidence");
    for (actual, expected) in posteriors.iter().zip([0.82, 0.9, 0.692]) {
        assert!(
            (actual - expected).abs() < 1e-12,
            "got {actual}, expected {expected}"
        );
    }
}
