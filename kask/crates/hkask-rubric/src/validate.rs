//! Rubric runtime validation: criteria, findings coverage, graduated
//! execution, non-compensatory decision precedence, and rationale integrity.

use std::collections::{HashMap, HashSet};

use crate::error::RubricError;
use crate::types::*;

fn nonblank(value: &str) -> bool {
    !value.trim().is_empty()
}

fn validate_non_compensatory_shape(criterion: &Criterion, label: &str) -> Result<(), RubricError> {
    if criterion.weight != 0 || criterion.tier.is_some() {
        return Err(RubricError::field(
            "criterion.weight",
            format!(
                "{label} `{}` must have zero weight and no tier",
                criterion.id
            ),
        ));
    }
    if criterion.scale != Scale::Binary {
        return Err(RubricError::field(
            "criterion.scale",
            format!("{label} `{}` must use the binary scale", criterion.id),
        ));
    }
    Ok(())
}

pub fn validate_criteria(criteria: &[Criterion]) -> Result<(), RubricError> {
    if criteria.is_empty() {
        return Err(RubricError::field(
            "criteria",
            "at least one criterion is required",
        ));
    }
    let mut seen = HashSet::new();
    for criterion in criteria {
        if !nonblank(&criterion.id) {
            return Err(RubricError::field("criterion.id", "must not be blank"));
        }
        if !seen.insert(criterion.id.as_str()) {
            return Err(RubricError::field(
                "criterion.id",
                format!("duplicate criterion `{}`", criterion.id),
            ));
        }
        if !nonblank(&criterion.statement) {
            return Err(RubricError::field(
                "criterion.statement",
                format!("`{}` has a blank statement", criterion.id),
            ));
        }
        if !nonblank(&criterion.evidence_rule) {
            return Err(RubricError::field(
                "criterion.evidence_rule",
                format!("`{}` has a blank evidence rule", criterion.id),
            ));
        }
        let mut seen_risks = HashSet::new();
        for &risk in &criterion.verifiability_risks {
            if !seen_risks.insert(risk) {
                return Err(RubricError::field(
                    "criterion.verifiability_risks",
                    format!("`{}` has duplicate verifiability risk", criterion.id),
                ));
            }
            if criterion.authority == Authority::Deterministic
                && matches!(
                    risk,
                    VerifiabilityRisk::OpenWorldJudgment | VerifiabilityRisk::ConfoundedOutcome
                )
            {
                return Err(RubricError::field(
                    "criterion.verifiability_risks",
                    format!(
                        "`{}` cannot use deterministic authority alone with open_world_judgment or confounded_outcome",
                        criterion.id
                    ),
                ));
            }
        }
        match criterion.class {
            CriterionClass::Gate => {
                if criterion.authority != Authority::Deterministic {
                    return Err(RubricError::field(
                        "criterion.authority",
                        format!("gate `{}` requires deterministic authority", criterion.id),
                    ));
                }
                validate_non_compensatory_shape(criterion, "gate")?;
            }
            CriterionClass::Disqualifier => {
                if !matches!(
                    criterion.authority,
                    Authority::Deterministic | Authority::NamedHuman
                ) {
                    return Err(RubricError::field(
                        "criterion.authority",
                        format!(
                            "disqualifier `{}` requires deterministic or named_human authority",
                            criterion.id
                        ),
                    ));
                }
                validate_non_compensatory_shape(criterion, "disqualifier")?;
            }
            CriterionClass::Quality => {
                if criterion.weight == 0 {
                    return Err(RubricError::field(
                        "criterion.weight",
                        format!("quality `{}` requires a positive weight", criterion.id),
                    ));
                }
                let Some(tier) = criterion.tier else {
                    return Err(RubricError::field(
                        "criterion.tier",
                        format!("quality `{}` requires a tier", criterion.id),
                    ));
                };
                if criterion.authority == Authority::PinnedAiJudge && tier != QualityTier::Optional
                {
                    return Err(RubricError::field(
                        "criterion.tier",
                        format!(
                            "AI-judged quality `{}` must be optional and advisory",
                            criterion.id
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn stage_rank(stage: ExecutionStage) -> u8 {
    match stage {
        ExecutionStage::AutomatedAgenticVerification => 0,
        ExecutionStage::HumanMediated => 1,
        ExecutionStage::HumanManaged => 2,
    }
}

pub fn validate_execution(
    criteria: &[Criterion],
    execution: &ExecutionPlan,
    findings: &[Finding],
) -> Result<(), RubricError> {
    if matches!(
        execution.stage,
        ExecutionStage::HumanMediated | ExecutionStage::HumanManaged
    ) && execution
        .reviewer
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return Err(RubricError::ExecutionStage(
            "human-mediated and human-managed runs require a reviewer".into(),
        ));
    }

    let mut assignments = HashMap::new();
    for assignment in &execution.assignments {
        if !nonblank(&assignment.assignee) {
            return Err(RubricError::ExecutionStage(format!(
                "assignment for `{}` has a blank assignee",
                assignment.criterion_id
            )));
        }
        if assignments
            .insert(assignment.criterion_id.as_str(), assignment)
            .is_some()
        {
            return Err(RubricError::ExecutionStage(format!(
                "duplicate assignment for `{}`",
                assignment.criterion_id
            )));
        }
    }
    if assignments.len() != criteria.len() {
        return Err(RubricError::ExecutionStage(
            "assignments must cover every criterion exactly once".into(),
        ));
    }

    for criterion in criteria {
        let Some(assignment) = assignments.get(criterion.id.as_str()) else {
            return Err(RubricError::ExecutionStage(format!(
                "missing assignment for `{}`",
                criterion.id
            )));
        };
        if assignment.authority != criterion.authority {
            return Err(RubricError::ExecutionStage(format!(
                "assignment authority for `{}` does not match the criterion",
                criterion.id
            )));
        }
        let mode_ok = match execution.stage {
            ExecutionStage::AutomatedAgenticVerification => match criterion.authority {
                Authority::NamedHuman => assignment.mode == ExecutionMode::Deferred,
                _ => assignment.mode == ExecutionMode::Automatic,
            },
            ExecutionStage::HumanMediated => match criterion.authority {
                Authority::Deterministic => matches!(
                    assignment.mode,
                    ExecutionMode::Automatic | ExecutionMode::HumanConfirmed
                ),
                Authority::PinnedAiJudge => matches!(
                    assignment.mode,
                    ExecutionMode::Proposed | ExecutionMode::HumanConfirmed
                ),
                Authority::NamedHuman => assignment.mode == ExecutionMode::HumanRecorded,
            },
            ExecutionStage::HumanManaged => assignment.mode == ExecutionMode::HumanRecorded,
        };
        if !mode_ok {
            return Err(RubricError::ExecutionStage(format!(
                "assignment mode for `{}` is not permitted at stage {:?}",
                criterion.id, execution.stage
            )));
        }
    }

    for (index, transition) in execution.transitions.iter().enumerate() {
        if stage_rank(transition.to) < stage_rank(transition.from) {
            return Err(RubricError::ExecutionStage(
                "execution stage cannot de-escalate within a run".into(),
            ));
        }
        if !nonblank(&transition.reason) || !nonblank(&transition.actor) {
            return Err(RubricError::ExecutionStage(
                "stage transitions require a reason and actor".into(),
            ));
        }
        if transition.created_at == 0 {
            return Err(RubricError::ExecutionStage(
                "stage transitions require a positive created_at".into(),
            ));
        }
        if let Some(previous) = index
            .checked_sub(1)
            .and_then(|i| execution.transitions.get(i))
            && transition.from != previous.to
        {
            return Err(RubricError::ExecutionStage(
                "stage transitions must chain: each `from` must equal the previous `to`".into(),
            ));
        }
    }
    if let Some(last) = execution.transitions.last()
        && last.to != execution.stage
    {
        return Err(RubricError::ExecutionStage(
            "the last transition must reach the current stage".into(),
        ));
    }

    for finding in findings {
        let Some(criterion) = criteria.iter().find(|c| c.id == finding.criterion_id) else {
            continue;
        };
        match execution.stage {
            ExecutionStage::AutomatedAgenticVerification => {
                if finding.produced_by != ProducedBy::Agent || finding.confirmed_by.is_some() {
                    return Err(RubricError::ExecutionStage(format!(
                        "automated finding `{}` must be agent-produced and unconfirmed",
                        finding.criterion_id
                    )));
                }
                if criterion.authority == Authority::NamedHuman
                    && finding.verdict != Verdict::Unknown
                {
                    return Err(RubricError::ExecutionStage(format!(
                        "automated run cannot establish named-human criterion `{}`",
                        finding.criterion_id
                    )));
                }
            }
            ExecutionStage::HumanMediated => {
                if finding
                    .confirmed_by
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
                {
                    return Err(RubricError::ExecutionStage(format!(
                        "human-mediated finding `{}` requires human confirmation",
                        finding.criterion_id
                    )));
                }
                if criterion.authority == Authority::NamedHuman
                    && finding.produced_by != ProducedBy::Human
                {
                    return Err(RubricError::ExecutionStage(format!(
                        "named-human criterion `{}` must be human-produced",
                        finding.criterion_id
                    )));
                }
            }
            ExecutionStage::HumanManaged => {
                if finding.produced_by != ProducedBy::Human
                    || finding
                        .confirmed_by
                        .as_deref()
                        .map(str::trim)
                        .is_none_or(str::is_empty)
                {
                    return Err(RubricError::ExecutionStage(format!(
                        "human-managed finding `{}` must be human-produced and human-confirmed",
                        finding.criterion_id
                    )));
                }
            }
        }
    }
    Ok(())
}

struct DecisionCounts {
    det_total: usize,
    det_passed: usize,
    det_unknown: usize,
    disqualifiers_triggered: usize,
    disqualifiers_unknown: usize,
    mandatory_not_passed: usize,
    mandatory_unknown: usize,
    ai_total: usize,
    ai_pass: usize,
    unknown_count: usize,
    quality_score: Option<f64>,
}

fn count_decision(criteria: &[Criterion], findings: &[Finding]) -> DecisionCounts {
    let mut counts = DecisionCounts {
        det_total: 0,
        det_passed: 0,
        det_unknown: 0,
        disqualifiers_triggered: 0,
        disqualifiers_unknown: 0,
        mandatory_not_passed: 0,
        mandatory_unknown: 0,
        ai_total: 0,
        ai_pass: 0,
        unknown_count: 0,
        quality_score: None,
    };
    let mut weight_total = 0.0;
    let mut weighted = 0.0;

    for criterion in criteria {
        let Some(finding) = findings.iter().find(|f| f.criterion_id == criterion.id) else {
            continue;
        };
        if finding.verdict == Verdict::Unknown && criterion.authority != Authority::PinnedAiJudge {
            // Advisory AI unknowns are surfaced through ai_pass/ai_total;
            // they must not block threshold acceptance.
            counts.unknown_count += 1;
        }
        match criterion.class {
            CriterionClass::Gate => {
                counts.det_total += 1;
                match finding.verdict {
                    Verdict::Pass => counts.det_passed += 1,
                    Verdict::Unknown => counts.det_unknown += 1,
                    Verdict::Fail => {}
                }
            }
            CriterionClass::Disqualifier => match finding.verdict {
                Verdict::Fail => counts.disqualifiers_triggered += 1,
                Verdict::Unknown => counts.disqualifiers_unknown += 1,
                Verdict::Pass => {}
            },
            CriterionClass::Quality => {
                if criterion.tier == Some(QualityTier::Mandatory) {
                    match finding.verdict {
                        Verdict::Fail => counts.mandatory_not_passed += 1,
                        Verdict::Unknown => counts.mandatory_unknown += 1,
                        Verdict::Pass => {}
                    }
                }
                if criterion.authority == Authority::PinnedAiJudge {
                    counts.ai_total += 1;
                    if finding.verdict == Verdict::Pass {
                        counts.ai_pass += 1;
                    }
                } else {
                    let weight = f64::from(criterion.weight);
                    weight_total += weight;
                    let value = match criterion.scale {
                        Scale::Binary => match finding.verdict {
                            Verdict::Pass => 1.0,
                            Verdict::Fail | Verdict::Unknown => 0.0,
                        },
                        // The authored contract is rating/2 for every known
                        // finding, including a Fail with a partial rating.
                        Scale::Anchored02 => match finding.verdict {
                            Verdict::Unknown => 0.0,
                            Verdict::Pass | Verdict::Fail => {
                                finding.rating.map_or(0.0, |rating| rating / 2.0)
                            }
                        },
                    };
                    weighted += weight * value;
                }
            }
        }
    }
    if weight_total > 0.0 {
        counts.quality_score = Some(weighted / weight_total);
    }
    counts
}

fn same_score(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => (left - right).abs() <= 1e-9,
        (None, None) => true,
        _ => false,
    }
}

pub fn compute_decision(
    criteria: &[Criterion],
    findings: &[Finding],
    threshold: Option<f64>,
) -> DecisionReceipt {
    let counts = count_decision(criteria, findings);
    let status = if counts.disqualifiers_triggered > 0 {
        DecisionStatus::VoidedByDisqualifier
    } else if counts.disqualifiers_unknown > 0 {
        DecisionStatus::BlockedByUnknownDisqualifier
    } else if counts.det_passed + counts.det_unknown < counts.det_total {
        DecisionStatus::FailedDeterministicGate
    } else if counts.mandatory_not_passed > 0 {
        DecisionStatus::MandatoryQualityNotPassed
    } else if counts.det_unknown > 0 || counts.mandatory_unknown > 0 {
        DecisionStatus::RequiredConditionNotEstablished
    } else if threshold.is_some() && (counts.quality_score.is_none() || counts.unknown_count > 0) {
        DecisionStatus::ScoreThresholdNotEstablished
    } else if threshold.is_some()
        && counts
            .quality_score
            .is_some_and(|score| score < threshold.unwrap_or_default())
    {
        DecisionStatus::BelowRubricThreshold
    } else if counts.unknown_count > 0 || counts.ai_pass < counts.ai_total {
        DecisionStatus::ReadyForHumanReviewWithAdvisoryFlags
    } else {
        DecisionStatus::ReadyForHumanReview
    };
    let blocks_acceptance = !matches!(
        status,
        DecisionStatus::ReadyForHumanReview | DecisionStatus::ReadyForHumanReviewWithAdvisoryFlags
    );
    DecisionReceipt {
        status,
        blocks_acceptance,
        human_closure_required: true,
        quality_score: counts.quality_score,
        threshold,
    }
}

pub fn validate_findings(criteria: &[Criterion], findings: &[Finding]) -> Result<(), RubricError> {
    let mut seen = HashSet::new();
    for finding in findings {
        if !seen.insert(finding.criterion_id.as_str()) {
            return Err(RubricError::field(
                "finding.criterion_id",
                format!("duplicate finding for `{}`", finding.criterion_id),
            ));
        }
        let Some(criterion) = criteria.iter().find(|c| c.id == finding.criterion_id) else {
            return Err(RubricError::field(
                "finding.criterion_id",
                format!("extra finding for `{}`", finding.criterion_id),
            ));
        };
        if finding.authority != criterion.authority {
            return Err(RubricError::field(
                "finding.authority",
                format!("`{}` does not match the criterion", finding.criterion_id),
            ));
        }
        if !nonblank(&finding.assessor) {
            return Err(RubricError::field(
                "finding.assessor",
                format!("`{}` has a blank assessor", finding.criterion_id),
            ));
        }
        if !nonblank(&finding.note) {
            return Err(RubricError::field(
                "finding.note",
                format!("`{}` has a blank note", finding.criterion_id),
            ));
        }
        if finding.verdict != Verdict::Unknown && finding.evidence_refs.is_empty() {
            return Err(RubricError::field(
                "finding.evidence_refs",
                format!("`{}` requires evidence", finding.criterion_id),
            ));
        }
        if let Some(delta) = &finding.judgment_delta {
            if !finding.confirmed_by.as_deref().is_some_and(nonblank) {
                return Err(RubricError::field(
                    "finding.judgment_delta",
                    format!(
                        "`{}` judgment delta requires named-human confirmation",
                        finding.criterion_id
                    ),
                ));
            }
            if !nonblank(&delta.delta_reason) {
                return Err(RubricError::field(
                    "finding.judgment_delta",
                    format!(
                        "`{}` judgment delta requires a nonblank delta_reason",
                        finding.criterion_id
                    ),
                ));
            }
            if delta.assistance == HumanAssistanceKind::OverrodeVerdict
                && delta.prior_verdict == finding.verdict
            {
                return Err(RubricError::field(
                    "finding.judgment_delta",
                    format!(
                        "`{}` overrode_verdict delta requires prior_verdict != verdict",
                        finding.criterion_id
                    ),
                ));
            }
        }
        match criterion.scale {
            Scale::Binary => {
                if finding.rating.is_some() {
                    return Err(RubricError::field(
                        "finding.rating",
                        format!(
                            "`{}` uses a binary scale and takes no rating",
                            finding.criterion_id
                        ),
                    ));
                }
            }
            Scale::Anchored02 => {
                if finding.verdict != Verdict::Unknown && finding.rating.is_none() {
                    return Err(RubricError::field(
                        "finding.rating",
                        format!("`{}` requires an anchored rating", finding.criterion_id),
                    ));
                }
                if let Some(rating) = finding.rating
                    && (!(0.0..=2.0).contains(&rating))
                {
                    return Err(RubricError::field(
                        "finding.rating",
                        format!("`{}` rating must be in [0,2]", finding.criterion_id),
                    ));
                }
            }
        }
    }
    if seen.len() != criteria.len() {
        return Err(RubricError::field(
            "findings",
            "findings must cover every criterion exactly once",
        ));
    }
    Ok(())
}

pub fn validate_rationale(
    criteria: &[Criterion],
    findings: &[Finding],
    decision: &DecisionReceipt,
    rationale: &DecisionRationale,
) -> Result<(), RubricError> {
    if !nonblank(&rationale.dispute_path) {
        return Err(RubricError::Rationale(
            "dispute_path must not be blank".into(),
        ));
    }
    let mut seen = HashSet::new();
    for item in &rationale.criterion_rationales {
        if !seen.insert(item.criterion_id.as_str()) {
            return Err(RubricError::Rationale(format!(
                "duplicate rationale for `{}`",
                item.criterion_id
            )));
        }
        let Some(criterion) = criteria.iter().find(|c| c.id == item.criterion_id) else {
            return Err(RubricError::Rationale(format!(
                "extra rationale for `{}`",
                item.criterion_id
            )));
        };
        let Some(finding) = findings
            .iter()
            .find(|f| f.criterion_id == item.criterion_id)
        else {
            return Err(RubricError::Rationale(format!(
                "rationale for `{}` has no finding",
                item.criterion_id
            )));
        };
        if item.verdict != finding.verdict
            || item.authority != finding.authority
            || item.assessor != finding.assessor
        {
            return Err(RubricError::Rationale(format!(
                "rationale for `{}` does not match its finding",
                item.criterion_id
            )));
        }
        if item.authority != criterion.authority {
            return Err(RubricError::Rationale(format!(
                "rationale authority for `{}` does not match the criterion",
                item.criterion_id
            )));
        }
        if !nonblank(&item.explanation) {
            return Err(RubricError::Rationale(format!(
                "rationale for `{}` has a blank explanation",
                item.criterion_id
            )));
        }
        if item.verdict != Verdict::Unknown && item.evidence_refs.is_empty() {
            return Err(RubricError::Rationale(format!(
                "rationale for `{}` requires evidence",
                item.criterion_id
            )));
        }
        if item.verdict != Verdict::Pass && !nonblank(&item.revision_guidance) {
            return Err(RubricError::Rationale(format!(
                "fail/unknown rationale for `{}` requires revision guidance",
                item.criterion_id
            )));
        }
        if item.verdict == Verdict::Pass && !nonblank(&item.reinforcement_guidance) {
            return Err(RubricError::Rationale(format!(
                "pass rationale for `{}` requires reinforcement guidance",
                item.criterion_id
            )));
        }
    }
    if seen.len() != criteria.len() {
        return Err(RubricError::Rationale(
            "rationale must cover every criterion exactly once".into(),
        ));
    }
    if decision.blocks_acceptance {
        if rationale.blocking_reasons.is_empty() || rationale.revision_guidance.is_empty() {
            return Err(RubricError::Rationale(
                "a blocking decision requires blocking reasons and revision guidance".into(),
            ));
        }
    } else if rationale.future_work_guidance.is_empty() || !nonblank(&rationale.confidence_basis) {
        return Err(RubricError::Rationale(
            "a non-blocking decision requires future-work guidance and a confidence basis".into(),
        ));
    }
    Ok(())
}

pub fn validate_assessment(assessment: &RubricAssessment) -> Result<(), RubricError> {
    if assessment.limitations.is_empty() {
        return Err(RubricError::field(
            "assessment.limitations",
            "at least one evidence-access limitation is required",
        ));
    }
    validate_criteria(&assessment.criteria)?;
    validate_findings(&assessment.criteria, &assessment.findings)?;
    validate_execution(
        &assessment.criteria,
        &assessment.execution,
        &assessment.findings,
    )?;

    if let Some(threshold) = assessment.decision.threshold
        && !(0.0..=1.0).contains(&threshold)
    {
        return Err(RubricError::field(
            "decision.threshold",
            "threshold must be within 0.0..=1.0",
        ));
    }
    let expected = compute_decision(
        &assessment.criteria,
        &assessment.findings,
        assessment.decision.threshold,
    );
    if assessment.decision.status != expected.status
        || assessment.decision.blocks_acceptance != expected.blocks_acceptance
        || !assessment.decision.human_closure_required
        || !same_score(assessment.decision.quality_score, expected.quality_score)
        || !same_score(assessment.decision.threshold, expected.threshold)
    {
        return Err(RubricError::DecisionMismatch(format!(
            "declared {:?}, computed {:?}",
            assessment.decision.status, expected.status
        )));
    }
    validate_rationale(
        &assessment.criteria,
        &assessment.findings,
        &assessment.decision,
        &assessment.rationale,
    )?;
    Ok(())
}
