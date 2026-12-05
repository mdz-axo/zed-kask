//! WoN validation: structural integrity, graduated execution, decision
//! precedence, rationale coverage, and the three-event chain.
//!
//! This module mirrors the `elicit-rubric` decision semantics so a signed WoN
//! assessment can be checked without trusting the assessor. Candidate 2 of the
//! refactor plan extracts this runtime into a shared rubric crate; until then
//! this is the WoN protocol's verification surface.

use std::collections::{HashMap, HashSet};

use crate::error::WonError;
use crate::types::*;

pub(crate) fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn nonblank(value: &str) -> bool {
    !value.trim().is_empty()
}

pub(crate) fn validate_participant(participant: &Participant) -> Result<(), WonError> {
    if !is_lower_hex_64(&participant.pubkey) {
        return Err(WonError::field(
            "participant.pubkey",
            "expected 64 lowercase hex characters",
        ));
    }
    if let Some(controller) = &participant.controller_pubkey
        && !is_lower_hex_64(controller)
    {
        return Err(WonError::field(
            "participant.controller_pubkey",
            "expected 64 lowercase hex characters",
        ));
    }
    Ok(())
}

pub(crate) fn validate_event_ref(reference: &EventRef) -> Result<(), WonError> {
    if !is_lower_hex_64(&reference.event_id) {
        return Err(WonError::field(
            "event_ref.event_id",
            "expected 64 lowercase hex characters",
        ));
    }
    if let Some(coordinate) = &reference.coordinate
        && !nonblank(coordinate)
    {
        return Err(WonError::field("event_ref.coordinate", "must not be blank"));
    }
    if let Some(relay) = &reference.relay_hint
        && !nonblank(relay)
    {
        return Err(WonError::field("event_ref.relay_hint", "must not be blank"));
    }
    Ok(())
}

pub(crate) fn validate_rubric_ref(rubric: &RubricRef) -> Result<(), WonError> {
    if !nonblank(&rubric.pack_id) {
        return Err(WonError::field("rubric.pack_id", "must not be blank"));
    }
    if !nonblank(&rubric.version) {
        return Err(WonError::field("rubric.version", "must not be blank"));
    }
    if !is_lower_hex_64(&rubric.digest) {
        return Err(WonError::field(
            "rubric.digest",
            "expected 64 lowercase hex characters",
        ));
    }
    Ok(())
}

pub(crate) fn validate_criteria(criteria: &[Criterion]) -> Result<(), WonError> {
    if criteria.is_empty() {
        return Err(WonError::field(
            "criteria",
            "at least one criterion is required",
        ));
    }
    let mut seen = HashSet::new();
    for criterion in criteria {
        if !nonblank(&criterion.id) {
            return Err(WonError::field("criterion.id", "must not be blank"));
        }
        if !seen.insert(criterion.id.as_str()) {
            return Err(WonError::field(
                "criterion.id",
                format!("duplicate criterion `{}`", criterion.id),
            ));
        }
        if !nonblank(&criterion.statement) {
            return Err(WonError::field(
                "criterion.statement",
                format!("`{}` has a blank statement", criterion.id),
            ));
        }
        if !nonblank(&criterion.evidence_rule) {
            return Err(WonError::field(
                "criterion.evidence_rule",
                format!("`{}` has a blank evidence rule", criterion.id),
            ));
        }
        match criterion.class {
            CriterionClass::Gate => {
                if criterion.authority != Authority::Deterministic {
                    return Err(WonError::field(
                        "criterion.authority",
                        format!("gate `{}` requires deterministic authority", criterion.id),
                    ));
                }
                if criterion.weight != 0 || criterion.tier.is_some() {
                    return Err(WonError::field(
                        "criterion.weight",
                        format!("gate `{}` must have zero weight and no tier", criterion.id),
                    ));
                }
                if criterion.scale != Scale::Binary {
                    return Err(WonError::field(
                        "criterion.scale",
                        format!("gate `{}` must use the binary scale", criterion.id),
                    ));
                }
            }
            CriterionClass::Disqualifier => {
                if !matches!(
                    criterion.authority,
                    Authority::Deterministic | Authority::NamedHuman
                ) {
                    return Err(WonError::field(
                        "criterion.authority",
                        format!(
                            "disqualifier `{}` requires deterministic or named_human authority",
                            criterion.id
                        ),
                    ));
                }
                if criterion.weight != 0 || criterion.tier.is_some() {
                    return Err(WonError::field(
                        "criterion.weight",
                        format!(
                            "disqualifier `{}` must have zero weight and no tier",
                            criterion.id
                        ),
                    ));
                }
                if criterion.scale != Scale::Binary {
                    return Err(WonError::field(
                        "criterion.scale",
                        format!("disqualifier `{}` must use the binary scale", criterion.id),
                    ));
                }
            }
            CriterionClass::Quality => {
                if criterion.weight == 0 {
                    return Err(WonError::field(
                        "criterion.weight",
                        format!("quality `{}` requires a positive weight", criterion.id),
                    ));
                }
                let Some(tier) = criterion.tier else {
                    return Err(WonError::field(
                        "criterion.tier",
                        format!("quality `{}` requires a tier", criterion.id),
                    ));
                };
                if criterion.authority == Authority::PinnedAiJudge && tier != QualityTier::Optional
                {
                    return Err(WonError::field(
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

pub(crate) fn validate_conditions(conditions: &ConditionsOfSatisfaction) -> Result<(), WonError> {
    validate_criteria(&conditions.criteria)?;
    if let Some(threshold) = conditions.threshold
        && !(0.0..=1.0).contains(&threshold)
    {
        return Err(WonError::field("conditions.threshold", "must be in [0,1]"));
    }
    if !conditions.human_closure_required {
        return Err(WonError::field(
            "conditions.human_closure_required",
            "must be true: a rubric outcome is not acceptance",
        ));
    }
    Ok(())
}

pub(crate) fn validate_offer(offer: &WorkOffer) -> Result<(), WonError> {
    if !nonblank(&offer.offer_id) {
        return Err(WonError::field("offer.offer_id", "must not be blank"));
    }
    if !nonblank(&offer.task) {
        return Err(WonError::field("offer.task", "must not be blank"));
    }
    if offer.created_at == 0 {
        return Err(WonError::field("offer.created_at", "must be positive"));
    }
    if let Some(expires_at) = offer.expires_at
        && expires_at <= offer.created_at
    {
        return Err(WonError::field(
            "offer.expires_at",
            "must be later than created_at",
        ));
    }
    validate_participant(&offer.requester)?;
    validate_conditions(&offer.conditions)?;
    validate_rubric_ref(&offer.rubric)?;
    Ok(())
}

pub(crate) fn validate_submission(submission: &WorkSubmission) -> Result<(), WonError> {
    if !nonblank(&submission.submission_id) {
        return Err(WonError::field(
            "submission.submission_id",
            "must not be blank",
        ));
    }
    if submission.created_at == 0 {
        return Err(WonError::field("submission.created_at", "must be positive"));
    }
    validate_event_ref(&submission.offer_ref)?;
    validate_participant(&submission.submitter)?;
    if submission.artifacts.is_empty() {
        return Err(WonError::field(
            "submission.artifacts",
            "at least one artifact is required",
        ));
    }
    for artifact in &submission.artifacts {
        if !nonblank(&artifact.uri) {
            return Err(WonError::field("artifact.uri", "must not be blank"));
        }
        if !is_lower_hex_64(&artifact.sha256) {
            return Err(WonError::field(
                "artifact.sha256",
                "expected 64 lowercase hex characters",
            ));
        }
        if let Some(media_type) = &artifact.media_type
            && !nonblank(media_type)
        {
            return Err(WonError::field("artifact.media_type", "must not be blank"));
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

fn validate_execution(
    criteria: &[Criterion],
    execution: &ExecutionPlan,
    findings: &[Finding],
) -> Result<(), WonError> {
    if matches!(
        execution.stage,
        ExecutionStage::HumanMediated | ExecutionStage::HumanManaged
    ) && execution
        .reviewer
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return Err(WonError::ExecutionStage(
            "human-mediated and human-managed runs require a reviewer".into(),
        ));
    }

    let mut assignments = HashMap::new();
    for assignment in &execution.assignments {
        if !nonblank(&assignment.assignee) {
            return Err(WonError::ExecutionStage(format!(
                "assignment for `{}` has a blank assignee",
                assignment.criterion_id
            )));
        }
        if assignments
            .insert(assignment.criterion_id.as_str(), assignment)
            .is_some()
        {
            return Err(WonError::ExecutionStage(format!(
                "duplicate assignment for `{}`",
                assignment.criterion_id
            )));
        }
    }
    if assignments.len() != criteria.len() {
        return Err(WonError::ExecutionStage(
            "assignments must cover every criterion exactly once".into(),
        ));
    }

    for criterion in criteria {
        let Some(assignment) = assignments.get(criterion.id.as_str()) else {
            return Err(WonError::ExecutionStage(format!(
                "missing assignment for `{}`",
                criterion.id
            )));
        };
        if assignment.authority != criterion.authority {
            return Err(WonError::ExecutionStage(format!(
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
            return Err(WonError::ExecutionStage(format!(
                "assignment mode for `{}` is not permitted at stage {:?}",
                criterion.id, execution.stage
            )));
        }
    }

    for transition in &execution.transitions {
        if stage_rank(transition.to) < stage_rank(transition.from) {
            return Err(WonError::ExecutionStage(
                "execution stage cannot de-escalate within a run".into(),
            ));
        }
        if !nonblank(&transition.reason) || !nonblank(&transition.actor) {
            return Err(WonError::ExecutionStage(
                "stage transitions require a reason and actor".into(),
            ));
        }
        if transition.created_at == 0 {
            return Err(WonError::ExecutionStage(
                "stage transitions require a positive created_at".into(),
            ));
        }
    }
    if let Some(last) = execution.transitions.last()
        && last.to != execution.stage
    {
        return Err(WonError::ExecutionStage(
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
                    return Err(WonError::ExecutionStage(format!(
                        "automated finding `{}` must be agent-produced and unconfirmed",
                        finding.criterion_id
                    )));
                }
                if criterion.authority == Authority::NamedHuman
                    && finding.verdict != Verdict::Unknown
                {
                    return Err(WonError::ExecutionStage(format!(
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
                    return Err(WonError::ExecutionStage(format!(
                        "human-mediated finding `{}` requires human confirmation",
                        finding.criterion_id
                    )));
                }
                if criterion.authority == Authority::NamedHuman
                    && finding.produced_by != ProducedBy::Human
                {
                    return Err(WonError::ExecutionStage(format!(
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
                    return Err(WonError::ExecutionStage(format!(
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
        if finding.verdict == Verdict::Unknown {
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
                    let value = match (criterion.scale, finding.verdict) {
                        (_, Verdict::Fail | Verdict::Unknown) => 0.0,
                        (Scale::Binary, Verdict::Pass) => 1.0,
                        (Scale::Anchored02, Verdict::Pass) => {
                            finding.rating.map_or(0.0, |rating| rating / 2.0)
                        }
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

fn compute_decision(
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
    } else if counts.mandatory_not_passed > counts.mandatory_unknown {
        DecisionStatus::MandatoryQualityNotPassed
    } else if counts.det_unknown > 0 || counts.mandatory_unknown > 0 {
        DecisionStatus::RequiredConditionNotEstablished
    } else if threshold.is_some() && counts.unknown_count > 0 {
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

fn validate_findings(criteria: &[Criterion], findings: &[Finding]) -> Result<(), WonError> {
    let mut seen = HashSet::new();
    for finding in findings {
        if !seen.insert(finding.criterion_id.as_str()) {
            return Err(WonError::field(
                "finding.criterion_id",
                format!("duplicate finding for `{}`", finding.criterion_id),
            ));
        }
        let Some(criterion) = criteria.iter().find(|c| c.id == finding.criterion_id) else {
            return Err(WonError::field(
                "finding.criterion_id",
                format!("extra finding for `{}`", finding.criterion_id),
            ));
        };
        if finding.authority != criterion.authority {
            return Err(WonError::field(
                "finding.authority",
                format!("`{}` does not match the criterion", finding.criterion_id),
            ));
        }
        if !nonblank(&finding.assessor) {
            return Err(WonError::field(
                "finding.assessor",
                format!("`{}` has a blank assessor", finding.criterion_id),
            ));
        }
        if !nonblank(&finding.note) {
            return Err(WonError::field(
                "finding.note",
                format!("`{}` has a blank note", finding.criterion_id),
            ));
        }
        if finding.verdict != Verdict::Unknown && finding.evidence_refs.is_empty() {
            return Err(WonError::field(
                "finding.evidence_refs",
                format!("`{}` requires evidence", finding.criterion_id),
            ));
        }
        match criterion.scale {
            Scale::Binary => {
                if finding.rating.is_some() {
                    return Err(WonError::field(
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
                    return Err(WonError::field(
                        "finding.rating",
                        format!("`{}` requires an anchored rating", finding.criterion_id),
                    ));
                }
                if let Some(rating) = finding.rating
                    && (!(0.0..=2.0).contains(&rating))
                {
                    return Err(WonError::field(
                        "finding.rating",
                        format!("`{}` rating must be in [0,2]", finding.criterion_id),
                    ));
                }
            }
        }
    }
    if seen.len() != criteria.len() {
        return Err(WonError::field(
            "findings",
            "findings must cover every criterion exactly once",
        ));
    }
    Ok(())
}

fn validate_rationale(
    criteria: &[Criterion],
    findings: &[Finding],
    decision: &DecisionReceipt,
    rationale: &DecisionRationale,
) -> Result<(), WonError> {
    if !nonblank(&rationale.dispute_path) {
        return Err(WonError::Rationale("dispute_path must not be blank".into()));
    }
    let mut seen = HashSet::new();
    for item in &rationale.criterion_rationales {
        if !seen.insert(item.criterion_id.as_str()) {
            return Err(WonError::Rationale(format!(
                "duplicate rationale for `{}`",
                item.criterion_id
            )));
        }
        let Some(criterion) = criteria.iter().find(|c| c.id == item.criterion_id) else {
            return Err(WonError::Rationale(format!(
                "extra rationale for `{}`",
                item.criterion_id
            )));
        };
        let Some(finding) = findings
            .iter()
            .find(|f| f.criterion_id == item.criterion_id)
        else {
            return Err(WonError::Rationale(format!(
                "rationale for `{}` has no finding",
                item.criterion_id
            )));
        };
        if item.verdict != finding.verdict
            || item.authority != finding.authority
            || item.assessor != finding.assessor
        {
            return Err(WonError::Rationale(format!(
                "rationale for `{}` does not match its finding",
                item.criterion_id
            )));
        }
        if item.authority != criterion.authority {
            return Err(WonError::Rationale(format!(
                "rationale authority for `{}` does not match the criterion",
                item.criterion_id
            )));
        }
        if !nonblank(&item.explanation) {
            return Err(WonError::Rationale(format!(
                "rationale for `{}` has a blank explanation",
                item.criterion_id
            )));
        }
        if item.verdict != Verdict::Unknown && item.evidence_refs.is_empty() {
            return Err(WonError::Rationale(format!(
                "rationale for `{}` requires evidence",
                item.criterion_id
            )));
        }
        if item.verdict != Verdict::Pass && !nonblank(&item.revision_guidance) {
            return Err(WonError::Rationale(format!(
                "fail/unknown rationale for `{}` requires revision guidance",
                item.criterion_id
            )));
        }
        if item.verdict == Verdict::Pass && !nonblank(&item.reinforcement_guidance) {
            return Err(WonError::Rationale(format!(
                "pass rationale for `{}` requires reinforcement guidance",
                item.criterion_id
            )));
        }
    }
    if seen.len() != criteria.len() {
        return Err(WonError::Rationale(
            "rationale must cover every criterion exactly once".into(),
        ));
    }
    if decision.blocks_acceptance {
        if rationale.blocking_reasons.is_empty() || rationale.revision_guidance.is_empty() {
            return Err(WonError::Rationale(
                "a blocking decision requires blocking reasons and revision guidance".into(),
            ));
        }
    } else if rationale.future_work_guidance.is_empty() || !nonblank(&rationale.confidence_basis) {
        return Err(WonError::Rationale(
            "a non-blocking decision requires future-work guidance and a confidence basis".into(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_assessment(assessment: &ConditionOfWorkAssessment) -> Result<(), WonError> {
    if !nonblank(&assessment.assessment_id) {
        return Err(WonError::field(
            "assessment.assessment_id",
            "must not be blank",
        ));
    }
    if !nonblank(&assessment.hypothesis) {
        return Err(WonError::field(
            "assessment.hypothesis",
            "must not be blank",
        ));
    }
    if assessment.created_at == 0 {
        return Err(WonError::field("assessment.created_at", "must be positive"));
    }
    if !is_lower_hex_64(&assessment.subject_digest) {
        return Err(WonError::field(
            "assessment.subject_digest",
            "expected 64 lowercase hex characters",
        ));
    }
    if assessment.limitations.is_empty() {
        return Err(WonError::field(
            "assessment.limitations",
            "at least one evidence-access limitation is required",
        ));
    }
    validate_event_ref(&assessment.offer_ref)?;
    validate_event_ref(&assessment.submission_ref)?;
    validate_participant(&assessment.submitter)?;
    validate_participant(&assessment.assessor)?;
    validate_rubric_ref(&assessment.rubric)?;
    validate_criteria(&assessment.criteria)?;
    validate_findings(&assessment.criteria, &assessment.findings)?;
    validate_execution(
        &assessment.criteria,
        &assessment.execution,
        &assessment.findings,
    )?;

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
        return Err(WonError::DecisionMismatch(format!(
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

pub(crate) fn validate_chain(
    offer: &WorkOffer,
    offer_event_id: &str,
    submission: &WorkSubmission,
    submission_event_id: &str,
    assessment: &ConditionOfWorkAssessment,
) -> Result<(), WonError> {
    validate_offer(offer)?;
    validate_submission(submission)?;
    validate_assessment(assessment)?;

    if submission.offer_ref.event_id != offer_event_id {
        return Err(WonError::ReferenceMismatch(
            "submission does not reference the supplied offer event".into(),
        ));
    }
    if assessment.offer_ref.event_id != offer_event_id {
        return Err(WonError::ReferenceMismatch(
            "assessment does not reference the supplied offer event".into(),
        ));
    }
    if assessment.submission_ref.event_id != submission_event_id {
        return Err(WonError::ReferenceMismatch(
            "assessment does not reference the supplied submission event".into(),
        ));
    }
    if assessment.submitter != submission.submitter {
        return Err(WonError::ReferenceMismatch(
            "assessment submitter does not match the submission".into(),
        ));
    }
    if assessment.subject_digest != submission.subject_digest() {
        return Err(WonError::ReferenceMismatch(
            "assessment subject digest does not match the submission".into(),
        ));
    }
    if assessment.rubric != offer.rubric {
        return Err(WonError::RubricMismatch(
            "assessment rubric does not match the offer".into(),
        ));
    }
    if assessment.criteria != offer.conditions.criteria {
        return Err(WonError::RubricMismatch(
            "assessment criteria do not match the frozen offer".into(),
        ));
    }
    if !same_score(assessment.decision.threshold, offer.conditions.threshold) {
        return Err(WonError::RubricMismatch(
            "assessment threshold does not match the frozen offer".into(),
        ));
    }
    if submission.created_at < offer.created_at {
        return Err(WonError::ReferenceMismatch(
            "submission predates the offer".into(),
        ));
    }
    if assessment.created_at < submission.created_at {
        return Err(WonError::ReferenceMismatch(
            "assessment predates the submission".into(),
        ));
    }
    Ok(())
}
