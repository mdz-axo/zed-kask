use hkask_rubric::*;

fn criteria() -> Vec<Criterion> {
    vec![
        Criterion {
            id: "g1".into(),
            class: CriterionClass::Gate,
            statement: "tests pass".into(),
            authority: Authority::Deterministic,
            weight: 0,
            tier: None,
            scale: Scale::Binary,
            evidence_rule: "CI report".into(),
            verifiability_risks: Vec::new(),
        },
        Criterion {
            id: "d1".into(),
            class: CriterionClass::Disqualifier,
            statement: "no bypass".into(),
            authority: Authority::Deterministic,
            weight: 0,
            tier: None,
            scale: Scale::Binary,
            evidence_rule: "diff scan".into(),
            verifiability_risks: Vec::new(),
        },
        Criterion {
            id: "q1".into(),
            class: CriterionClass::Quality,
            statement: "architecture preserved".into(),
            authority: Authority::NamedHuman,
            weight: 1,
            tier: Some(QualityTier::Mandatory),
            scale: Scale::Binary,
            evidence_rule: "architect review".into(),
            verifiability_risks: Vec::new(),
        },
        Criterion {
            id: "q2".into(),
            class: CriterionClass::Quality,
            statement: "explanation clear".into(),
            authority: Authority::PinnedAiJudge,
            weight: 1,
            tier: Some(QualityTier::Optional),
            scale: Scale::Anchored02,
            evidence_rule: "judge report".into(),
            verifiability_risks: Vec::new(),
        },
    ]
}

fn finding(
    criterion: &Criterion,
    verdict: Verdict,
    assessor: &str,
    produced_by: ProducedBy,
    confirmed_by: Option<&str>,
) -> Finding {
    Finding {
        criterion_id: criterion.id.clone(),
        verdict,
        authority: criterion.authority,
        assessor: assessor.into(),
        produced_by,
        confirmed_by: confirmed_by.map(str::to_string),
        evidence_refs: if verdict == Verdict::Unknown {
            vec![]
        } else {
            vec![format!("{}-evidence", criterion.id)]
        },
        note: format!("{} assessed", criterion.id),
        rating: (criterion.scale == Scale::Anchored02 && verdict != Verdict::Unknown)
            .then_some(2.0),
        judgment_delta: None,
    }
}

fn rationale_for(finding: &Finding) -> CriterionRationale {
    CriterionRationale {
        criterion_id: finding.criterion_id.clone(),
        verdict: finding.verdict,
        authority: finding.authority,
        assessor: finding.assessor.clone(),
        evidence_refs: finding.evidence_refs.clone(),
        explanation: format!("{} explanation", finding.criterion_id),
        revision_guidance: if finding.verdict == Verdict::Pass {
            String::new()
        } else {
            format!("revise {}", finding.criterion_id)
        },
        reinforcement_guidance: if finding.verdict == Verdict::Pass {
            format!("repeat {} evidence", finding.criterion_id)
        } else {
            String::new()
        },
    }
}

fn human_mediated_assessment() -> RubricAssessment {
    let criteria = criteria();
    let findings = vec![
        finding(
            &criteria[0],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
        ),
        finding(
            &criteria[1],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
        ),
        finding(
            &criteria[2],
            Verdict::Pass,
            "alice",
            ProducedBy::Human,
            Some("alice"),
        ),
        finding(
            &criteria[3],
            Verdict::Pass,
            "judge-1",
            ProducedBy::Agent,
            Some("alice"),
        ),
    ];
    RubricAssessment {
        criteria,
        execution: ExecutionPlan {
            stage: ExecutionStage::HumanMediated,
            reviewer: Some("alice".into()),
            assignments: vec![
                Assignment {
                    criterion_id: "g1".into(),
                    authority: Authority::Deterministic,
                    mode: ExecutionMode::Automatic,
                    assignee: "ci".into(),
                },
                Assignment {
                    criterion_id: "d1".into(),
                    authority: Authority::Deterministic,
                    mode: ExecutionMode::Automatic,
                    assignee: "ci".into(),
                },
                Assignment {
                    criterion_id: "q1".into(),
                    authority: Authority::NamedHuman,
                    mode: ExecutionMode::HumanRecorded,
                    assignee: "alice".into(),
                },
                Assignment {
                    criterion_id: "q2".into(),
                    authority: Authority::PinnedAiJudge,
                    mode: ExecutionMode::Proposed,
                    assignee: "judge-1".into(),
                },
            ],
            transitions: vec![],
        },
        findings: findings.clone(),
        decision: DecisionReceipt {
            status: DecisionStatus::ReadyForHumanReview,
            blocks_acceptance: false,
            human_closure_required: true,
            quality_score: Some(1.0),
            threshold: Some(0.75),
        },
        rationale: DecisionRationale {
            criterion_rationales: findings.iter().map(rationale_for).collect(),
            blocking_reasons: vec![],
            revision_guidance: vec![],
            future_work_guidance: vec!["keep the evidence".into()],
            confidence_basis: "all required conditions established".into(),
            residual_unknowns: vec![],
            declared_assumptions: vec![],
            advisory_flags: vec![],
            dispute_path: "human review".into(),
        },
        limitations: vec!["fixture only".into()],
    }
}

#[test]
fn valid_human_mediated_assessment_passes() {
    validate_assessment(&human_mediated_assessment()).expect("valid assessment");
}

#[test]
fn ai_judge_cannot_be_mandatory_or_a_disqualifier() {
    let mut criteria_set = criteria();
    criteria_set[2].authority = Authority::PinnedAiJudge;
    let error = validate_criteria(&criteria_set).expect_err("AI mandatory quality refused");
    assert!(matches!(error, RubricError::InvalidField { .. }), "{error}");

    let mut criteria_set = criteria();
    criteria_set[1].authority = Authority::PinnedAiJudge;
    let error = validate_criteria(&criteria_set).expect_err("AI disqualifier refused");
    assert!(matches!(error, RubricError::InvalidField { .. }), "{error}");
}

#[test]
fn automated_stage_defers_named_human_and_blocks() {
    let mut assessment = human_mediated_assessment();
    assessment.execution.stage = ExecutionStage::AutomatedAgenticVerification;
    assessment.execution.reviewer = None;
    assessment.execution.assignments = vec![
        Assignment {
            criterion_id: "g1".into(),
            authority: Authority::Deterministic,
            mode: ExecutionMode::Automatic,
            assignee: "ci".into(),
        },
        Assignment {
            criterion_id: "d1".into(),
            authority: Authority::Deterministic,
            mode: ExecutionMode::Automatic,
            assignee: "ci".into(),
        },
        Assignment {
            criterion_id: "q1".into(),
            authority: Authority::NamedHuman,
            mode: ExecutionMode::Deferred,
            assignee: "alice".into(),
        },
        Assignment {
            criterion_id: "q2".into(),
            authority: Authority::PinnedAiJudge,
            mode: ExecutionMode::Automatic,
            assignee: "judge-1".into(),
        },
    ];
    for finding in &mut assessment.findings {
        finding.produced_by = ProducedBy::Agent;
        finding.confirmed_by = None;
        if finding.criterion_id == "q1" {
            finding.verdict = Verdict::Unknown;
            finding.evidence_refs.clear();
        }
    }
    assessment.decision = DecisionReceipt {
        status: DecisionStatus::RequiredConditionNotEstablished,
        blocks_acceptance: true,
        human_closure_required: true,
        quality_score: Some(0.0),
        threshold: Some(0.75),
    };
    assessment.rationale.criterion_rationales =
        assessment.findings.iter().map(rationale_for).collect();
    assessment.rationale.blocking_reasons = vec!["q1 not established".into()];
    assessment.rationale.revision_guidance = vec!["route to named human".into()];
    assessment.rationale.future_work_guidance.clear();
    assessment.rationale.confidence_basis.clear();

    validate_assessment(&assessment).expect("automated deferral is valid");

    assessment.findings[2].verdict = Verdict::Pass;
    assessment.findings[2].evidence_refs = vec!["fabricated".into()];
    let error = validate_assessment(&assessment).expect_err("agent cannot establish q1");
    assert!(matches!(error, RubricError::ExecutionStage(_)), "{error}");
}

#[test]
fn human_managed_rejects_agent_findings() {
    let mut assessment = human_mediated_assessment();
    assessment.execution.stage = ExecutionStage::HumanManaged;
    for assignment in &mut assessment.execution.assignments {
        assignment.mode = ExecutionMode::HumanRecorded;
    }
    for finding in &mut assessment.findings {
        finding.produced_by = ProducedBy::Human;
        finding.confirmed_by = Some("alice".into());
    }
    validate_assessment(&assessment).expect("human-managed run is valid");

    assessment.findings[3].produced_by = ProducedBy::Agent;
    let error = validate_assessment(&assessment).expect_err("agent finding rejected");
    assert!(matches!(error, RubricError::ExecutionStage(_)), "{error}");
}

#[test]
fn decision_mismatch_is_rejected() {
    let mut assessment = human_mediated_assessment();
    assessment.findings[1].verdict = Verdict::Fail;
    let error = validate_assessment(&assessment).expect_err("decision must be recomputed");
    assert!(matches!(error, RubricError::DecisionMismatch(_)), "{error}");
}

#[test]
fn authority_substitution_is_rejected() {
    let mut assessment = human_mediated_assessment();
    assessment.findings[2].authority = Authority::Deterministic;
    let error = validate_assessment(&assessment).expect_err("authority is pinned");
    assert!(matches!(error, RubricError::InvalidField { .. }), "{error}");
}

#[test]
fn execution_stage_cannot_deescalate() {
    let mut assessment = human_mediated_assessment();
    assessment.execution.transitions = vec![StageTransition {
        from: ExecutionStage::HumanManaged,
        to: ExecutionStage::HumanMediated,
        reason: "attempted de-escalation".into(),
        actor: "system".into(),
        created_at: 1,
    }];
    let error = validate_assessment(&assessment).expect_err("de-escalation refused");
    assert!(matches!(error, RubricError::ExecutionStage(_)), "{error}");
}

#[test]
fn worksheet_defers_named_human_in_automated_mode() {
    let mut assessment = human_mediated_assessment();
    assessment.execution.stage = ExecutionStage::AutomatedAgenticVerification;
    assessment.execution.reviewer = None;
    for assignment in &mut assessment.execution.assignments {
        assignment.mode = if assignment.authority == Authority::NamedHuman {
            ExecutionMode::Deferred
        } else {
            ExecutionMode::Automatic
        };
    }
    for finding in &mut assessment.findings {
        finding.produced_by = ProducedBy::Agent;
        finding.confirmed_by = None;
        if finding.criterion_id == "q1" {
            finding.verdict = Verdict::Unknown;
            finding.evidence_refs.clear();
        }
    }
    let worksheet = Worksheet::from_assessment(&assessment);
    let q1 = worksheet
        .rows
        .iter()
        .find(|row| row.criterion.id == "q1")
        .expect("q1 row");
    assert!(q1.finding.is_none());
    assert!(q1.prompt.contains("Deferred"));
    let q2 = worksheet
        .rows
        .iter()
        .find(|row| row.criterion.id == "q2")
        .expect("q2 row");
    assert!(q2.finding.is_some());
}

#[test]
fn worksheet_hides_agent_verdicts_in_human_managed_mode() {
    let mut assessment = human_mediated_assessment();
    assessment.execution.stage = ExecutionStage::HumanManaged;
    for assignment in &mut assessment.execution.assignments {
        assignment.mode = ExecutionMode::HumanRecorded;
    }
    for finding in &mut assessment.findings {
        finding.produced_by = ProducedBy::Human;
        finding.confirmed_by = Some("alice".into());
    }
    let worksheet = Worksheet::from_assessment(&assessment);
    assert!(
        worksheet.rows.iter().all(|row| row.finding.is_none()),
        "human-managed worksheets must not show agent verdicts"
    );
}

#[test]
fn worksheet_shows_proposals_in_human_mediated_mode() {
    let worksheet = Worksheet::from_assessment(&human_mediated_assessment());
    assert!(
        worksheet.rows.iter().all(|row| row.finding.is_some()),
        "human-mediated worksheets show proposed findings for confirmation"
    );
}

#[test]
fn advisory_ai_unknown_does_not_block_threshold_acceptance() {
    let criteria = criteria();
    let findings = vec![
        finding(
            &criteria[0],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
        ),
        finding(
            &criteria[1],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
        ),
        finding(
            &criteria[2],
            Verdict::Pass,
            "alice",
            ProducedBy::Human,
            Some("alice"),
        ),
        finding(
            &criteria[3],
            Verdict::Unknown,
            "judge-1",
            ProducedBy::Agent,
            Some("alice"),
        ),
    ];
    let receipt = compute_decision(&criteria, &findings, Some(0.75));
    assert_eq!(
        receipt.status,
        DecisionStatus::ReadyForHumanReviewWithAdvisoryFlags
    );
    assert!(!receipt.blocks_acceptance);
}

#[test]
fn threshold_without_a_quality_score_is_not_established() {
    let criteria = criteria();
    let gate_and_disqualifier = vec![criteria[0].clone(), criteria[1].clone()];
    let findings = vec![
        finding(
            &gate_and_disqualifier[0],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
        ),
        finding(
            &gate_and_disqualifier[1],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
        ),
    ];
    let receipt = compute_decision(&gate_and_disqualifier, &findings, Some(0.75));
    assert_eq!(receipt.status, DecisionStatus::ScoreThresholdNotEstablished);
}

#[test]
fn anchored_failure_keeps_partial_credit() {
    let anchored = Criterion {
        id: "q3".into(),
        class: CriterionClass::Quality,
        statement: "partial credit".into(),
        authority: Authority::NamedHuman,
        weight: 1,
        tier: Some(QualityTier::Mandatory),
        scale: Scale::Anchored02,
        evidence_rule: "review".into(),
        verifiability_risks: Vec::new(),
    };
    let mut finding = finding(
        &anchored,
        Verdict::Fail,
        "alice",
        ProducedBy::Human,
        Some("alice"),
    );
    finding.rating = Some(1.0);
    let receipt = compute_decision(&[anchored], &[finding], None);
    assert_eq!(receipt.quality_score, Some(0.5));
}

#[test]
fn mandatory_failure_is_not_masked_by_an_unknown() {
    let criteria = criteria();
    let mut second = criteria[2].clone();
    second.id = "q3".into();
    let findings = vec![
        finding(
            &criteria[2],
            Verdict::Fail,
            "alice",
            ProducedBy::Human,
            Some("alice"),
        ),
        finding(
            &second,
            Verdict::Unknown,
            "alice",
            ProducedBy::Human,
            Some("alice"),
        ),
    ];
    let receipt = compute_decision(&[criteria[2].clone(), second], &findings, None);
    assert_eq!(receipt.status, DecisionStatus::MandatoryQualityNotPassed);
}

#[test]
fn execution_transitions_must_chain() {
    let mut assessment = human_mediated_assessment();
    assessment.execution.transitions = vec![
        StageTransition {
            from: ExecutionStage::AutomatedAgenticVerification,
            to: ExecutionStage::HumanMediated,
            reason: "escalate".into(),
            actor: "alice".into(),
            created_at: 1,
        },
        StageTransition {
            from: ExecutionStage::HumanManaged,
            to: ExecutionStage::HumanManaged,
            reason: "skip".into(),
            actor: "alice".into(),
            created_at: 2,
        },
    ];
    let error = validate_execution(
        &assessment.criteria,
        &assessment.execution,
        &assessment.findings,
    )
    .expect_err("a transition chain with a gap must be rejected");
    assert!(error.to_string().contains("must chain"), "{error}");
}

#[test]
fn decision_precedence_matches_the_gate_contract() {
    let criteria = criteria();
    let mut findings = vec![
        finding(
            &criteria[0],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
        ),
        finding(
            &criteria[1],
            Verdict::Fail,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
        ),
        finding(
            &criteria[2],
            Verdict::Pass,
            "alice",
            ProducedBy::Human,
            Some("alice"),
        ),
        finding(
            &criteria[3],
            Verdict::Pass,
            "judge-1",
            ProducedBy::Agent,
            Some("alice"),
        ),
    ];
    let receipt = compute_decision(&criteria, &findings, Some(0.75));
    assert_eq!(receipt.status, DecisionStatus::VoidedByDisqualifier);
    assert!(receipt.blocks_acceptance);
    assert!(receipt.human_closure_required);

    findings[1].verdict = Verdict::Pass;
    findings[2].verdict = Verdict::Unknown;
    findings[2].evidence_refs.clear();
    let receipt = compute_decision(&criteria, &findings, Some(0.75));
    assert_eq!(
        receipt.status,
        DecisionStatus::RequiredConditionNotEstablished
    );
}

#[test]
fn verifiability_risks_enforce_uniqueness_and_non_deterministic_judgment() {
    let mut c = criteria();
    // Named-human criterion may carry open_world_judgment and confounded_outcome.
    c[2].verifiability_risks = vec![
        VerifiabilityRisk::OpenWorldJudgment,
        VerifiabilityRisk::LongFeedbackLoop,
    ];
    assert!(validate_criteria(&c).is_ok());

    // Duplicate risk is rejected.
    c[2].verifiability_risks
        .push(VerifiabilityRisk::OpenWorldJudgment);
    let err = validate_criteria(&c).unwrap_err();
    assert!(matches!(
        err,
        RubricError::InvalidField {
            field: "criterion.verifiability_risks",
            ..
        }
    ));

    // Deterministic gate cannot carry open_world_judgment or confounded_outcome.
    let mut det_judgment = criteria();
    det_judgment[0].verifiability_risks = vec![VerifiabilityRisk::OpenWorldJudgment];
    let err = validate_criteria(&det_judgment).unwrap_err();
    assert!(matches!(
        err,
        RubricError::InvalidField {
            field: "criterion.verifiability_risks",
            ..
        }
    ));

    let mut det_confounded = criteria();
    det_confounded[0].verifiability_risks = vec![VerifiabilityRisk::ConfoundedOutcome];
    let err = validate_criteria(&det_confounded).unwrap_err();
    assert!(matches!(
        err,
        RubricError::InvalidField {
            field: "criterion.verifiability_risks",
            ..
        }
    ));

    // Backward-compatible serde: omitted verifiability_risks defaults to empty.
    let legacy_json = r#"{
        "id": "g1",
        "class": "gate",
        "statement": "tests pass",
        "authority": "deterministic",
        "weight": 0,
        "scale": "binary",
        "evidence_rule": "CI report"
    }"#;
    let parsed: Criterion = serde_json::from_str(legacy_json).expect("legacy criterion parses");
    assert!(parsed.verifiability_risks.is_empty());
}

#[test]
fn judgment_delta_enforces_human_confirmation_and_change_invariants() {
    let c = criteria();
    let base_findings = || {
        vec![
            finding(&c[0], Verdict::Pass, "ci", ProducedBy::Agent, Some("alice")),
            finding(&c[1], Verdict::Pass, "ci", ProducedBy::Agent, Some("alice")),
            finding(
                &c[2],
                Verdict::Fail,
                "alice",
                ProducedBy::Human,
                Some("alice"),
            ),
            finding(
                &c[3],
                Verdict::Pass,
                "judge-1",
                ProducedBy::Agent,
                Some("alice"),
            ),
        ]
    };

    // Valid override delta: human overrode agent's Pass -> Fail.
    let mut valid = base_findings();
    valid[2].judgment_delta = Some(JudgmentDelta {
        prior_verdict: Verdict::Pass,
        prior_note: "agent thought architecture held".into(),
        assistance: HumanAssistanceKind::OverrodeVerdict,
        delta_reason: "introduced hidden circular dependency across crates".into(),
    });
    assert!(validate_findings(&c, &valid).is_ok());

    // Unconfirmed finding cannot carry a judgment delta.
    let mut unconfirmed = valid.clone();
    unconfirmed[2].confirmed_by = None;
    let err = validate_findings(&c, &unconfirmed).unwrap_err();
    assert!(matches!(
        err,
        RubricError::InvalidField {
            field: "finding.judgment_delta",
            ..
        }
    ));

    // Parse-don't-validate: `"none"` is rejected at deserialization rather than runtime.
    let noop_json =
        r#"{"prior_verdict":"pass","prior_note":"x","assistance":"none","delta_reason":"y"}"#;
    assert!(serde_json::from_str::<JudgmentDelta>(noop_json).is_err());

    // Blank delta_reason is rejected.
    let mut blank_reason = valid.clone();
    blank_reason[2]
        .judgment_delta
        .as_mut()
        .unwrap()
        .delta_reason = "   ".into();
    let err = validate_findings(&c, &blank_reason).unwrap_err();
    assert!(matches!(
        err,
        RubricError::InvalidField {
            field: "finding.judgment_delta",
            ..
        }
    ));

    // OverrodeVerdict requires prior_verdict != verdict.
    let mut unchanged = valid.clone();
    unchanged[2].judgment_delta.as_mut().unwrap().prior_verdict = Verdict::Fail;
    let err = validate_findings(&c, &unchanged).unwrap_err();
    assert!(matches!(
        err,
        RubricError::InvalidField {
            field: "finding.judgment_delta",
            ..
        }
    ));

    // Backward-compatible serde: omitted judgment_delta defaults to None.
    let legacy_json = r#"{
        "criterion_id": "g1",
        "verdict": "pass",
        "authority": "deterministic",
        "assessor": "ci",
        "produced_by": "agent",
        "evidence_refs": ["e1"],
        "note": "ok"
    }"#;
    let parsed: Finding = serde_json::from_str(legacy_json).expect("legacy finding parses");
    assert!(parsed.judgment_delta.is_none());
}
