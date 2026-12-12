//! Canonical prepared QA records, validation, and completion accounting for
//! the synchronous generation path.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;

use hkask_types::ChatMessage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::batch::BatchOutcome;
use crate::helpers::read_jsonl;
use crate::services::qa_adjudication::{ReviewedLevelDecision, ReviewedQaAdjudication};
use crate::tools::corpus::{QaType, qa_type_instruction};
use hkask_mcp_server::server::map_io_error;

use crate::{CONTENT_GUARD_INSTRUCTION, McpToolError, extract_json_from_response};

pub(crate) const PREPARED_QA_PROTOCOL: &str = "prepared-qa-local-evidence-v1";
const QA_DISPOSITION_PROTOCOL: &str = "prepared-qa-disposition-plan-v1";
const QA_GENERATION_PROTOCOL: &str = "prepared-qa-grounding-candidate-v1";
const PASSAGE_QUALITY_POLICY: &str = "Judge the complete primary passage before any QA planning. The passage is contaminated_or_garbled when OCR or layout materially corrupts words, interleaves page or line furniture with prose, splices footnotes into a sentence, embeds unrelated bare page-number fragments, interface controls, media titles, or navigation residue between otherwise usable prose, appends bibliographic navigation or an isolated table or figure caption, joins unrelated sections, or truncates a thought required for an answer. The passage is non_substantive_passage when it is only navigation, marketing, legal or publication furniture, an unfilled template, an isolated caption, or an isolated anecdote or cross-document fragment whose purpose is not inferable from the passage. Do not reject a coherent continuation fragment or short legible factual passage merely because it begins mid-sentence, contains notation, lacks conceptual support, or has a single broken word or line-break hyphen, footnote marker, or page number that does not obstruct meaning.";
const EVIDENCE_CANDIDATE_WORDS: usize = 24;
const EVIDENCE_CANDIDATE_OVERLAP_WORDS: usize = 6;

struct QaPair {
    question: String,
    answer: String,
    bloom_level: String,
    evidence_quotes: Vec<hkask_types::corpus::QaEvidence>,
}

enum QaLevelDisposition {
    Generated(QaPair),
    Skipped { bloom_level: String, reason: String },
}

#[derive(Clone)]
enum PlannedQaLevel {
    Generate {
        bloom_level: String,
        relation: Option<String>,
        evidence_ids: Vec<String>,
    },
    Skipped {
        bloom_level: String,
        reason: String,
    },
}

#[derive(Clone)]
pub(crate) struct QaDispositionPlan {
    levels: Vec<PlannedQaLevel>,
}

impl QaDispositionPlan {
    pub fn needs_writer(&self) -> bool {
        self.levels
            .iter()
            .any(|level| matches!(level, PlannedQaLevel::Generate { .. }))
    }
}

/// Disposition-plan failures: parsing the model's typed plan and enforcing
/// the reviewed adjudication mandates. The correction loop renders the error
/// into the retry prompt and the terminal rejection records it via Display,
/// so every `#[error]` template is byte-identical to the historical message
/// string it replaces.
#[derive(Debug, thiserror::Error)]
pub(crate) enum QaDispositionPlanError {
    #[error("invalid compact QA disposition JSON: {0}")]
    InvalidJson(serde_json::Error),
    #[error("QA disposition plan must be an array")]
    NotArray,
    #[error("expected {expected} planned QA levels, received {received}")]
    LevelCountMismatch { expected: usize, received: usize },
    #[error("invalid QA disposition level {index}: {source}")]
    InvalidLevelJson {
        index: usize,
        source: serde_json::Error,
    },
    #[error("planned level {index} expected '{expected}', received '{received}'")]
    LevelMismatch {
        index: usize,
        expected: String,
        received: String,
    },
    #[error("planned level {index} needs one to three evidence IDs")]
    GenerateEvidenceCount { index: usize },
    #[error("planned level {index} repeats evidence candidate '{evidence_id}'")]
    RepeatedPlanEvidence { index: usize, evidence_id: String },
    #[error("planned level {index} cites unknown evidence candidate '{evidence_id}'")]
    UnknownPlanEvidence { index: usize, evidence_id: String },
    #[error("planned generated level {index} must use null reason")]
    GeneratedLevelReasonMustBeNull { index: usize },
    #[error("planned conceptual level {index} needs a relation")]
    ConceptualRelationRequired { index: usize },
    #[error("planned conceptual level {index} has unsupported relation '{relation}'")]
    UnsupportedConceptualRelation { index: usize, relation: String },
    #[error("planned non-conceptual level {index} must use null relation")]
    NonConceptualRelationMustBeNull { index: usize },
    #[error("planned skip level {index} must use null relation")]
    SkipRelationMustBeNull { index: usize },
    #[error("planned skip level {index} needs a reason")]
    SkipReasonRequired { index: usize },
    #[error("planned skip level {index} must use '{reason}' with no evidence")]
    SkipReasonMismatch { index: usize, reason: String },
    #[error("planned level {index} has unsupported disposition '{disposition}'")]
    UnsupportedDisposition { index: usize, disposition: String },
    #[error(
        "QA disposition plan must be one canonical prompt-wide skip or a clean ordered level plan"
    )]
    MalformedPlanShape,
    #[error("reviewed adjudication has {reviewed} levels but generator plan has {planned}")]
    MandateLevelCountMismatch { reviewed: usize, planned: usize },
    #[error(
        "reviewed mandate for level {index} requires generate relation {mandated:?}, generator returned relation {received:?}"
    )]
    MandateRelationMismatch {
        index: usize,
        mandated: Option<String>,
        received: Option<String>,
    },
    #[error(
        "reviewed mandate for level {index} requires skip reason '{mandated}', generator returned skip reason '{received}'"
    )]
    MandateSkipReasonMismatch {
        index: usize,
        mandated: String,
        received: String,
    },
    #[error(
        "reviewed mandate for level {index} requires skip reason '{mandated}', generator returned generate"
    )]
    MandateSkipRejectedGenerate { index: usize, mandated: String },
    #[error(
        "reviewed mandate for level {index} requires generate relation {mandated:?}, generator returned skip reason '{skip_reason}'"
    )]
    MandateGenerateRejectedSkip {
        index: usize,
        mandated: Option<String>,
        skip_reason: String,
    },
}

/// Completed-QA envelope failures: the writer merge under reviewed
/// adjudication, the legacy envelope parse, and the mandate rejection that
/// routes a disposition-stage failure into a completion's rejection record.
/// Display strings are byte-identical to the historical message strings
/// because they are recorded verbatim in QA output rows.
#[derive(Debug, thiserror::Error)]
pub(crate) enum QaEnvelopeError {
    #[error("invalid compact planned QA JSON: {0}")]
    InvalidDraftsJson(serde_json::Error),
    #[error("planned generated levels require a writer response")]
    WriterResponseRequired,
    #[error("writer omitted planned generated level {index}")]
    WriterOmittedLevel { index: usize },
    #[error("writer level {index} expected '{expected}', received '{received}'")]
    WriterLevelMismatch {
        index: usize,
        expected: String,
        received: String,
    },
    #[error("writer level {index} needs a nonblank question and answer")]
    WriterBlankContent { index: usize },
    #[error("writer returned more QA rows than the disposition plan")]
    WriterExtraRows,
    #[error("invalid compact QA JSON: {0}")]
    InvalidEnvelopeJson(serde_json::Error),
    #[error("expected {expected} QA level dispositions, received {received}")]
    DispositionCountMismatch { expected: usize, received: usize },
    #[error("pair {index} expected Bloom level '{expected}', received '{received}'")]
    PairLevelMismatch {
        index: usize,
        expected: String,
        received: String,
    },
    #[error("skip {index} must carry an empty evidence ID list")]
    SkipEvidenceNotEmpty { index: usize },
    #[error("skip {index} has unsupported reason '{reason}' for level '{level}'")]
    SkipReasonUnsupported {
        index: usize,
        reason: String,
        level: String,
    },
    #[error("pair {index} needs nonblank question and answer plus one to three evidence IDs")]
    PairIncomplete { index: usize },
    #[error("pair {index} repeats evidence candidate '{evidence_id}'")]
    RepeatedPairEvidence { index: usize, evidence_id: String },
    #[error("pair {index} cites unknown evidence candidate '{evidence_id}'")]
    UnknownPairEvidence { index: usize, evidence_id: String },
    #[error("prompt-wide quality reason '{reason}' must skip every requested level")]
    PartialQualitySkip { reason: String },
    #[error("QA disposition mandate rejected: {0}")]
    MandateRejected(QaDispositionPlanError),
}

/// One server-owned passage identity. Only `local_id` and guarded `text` enter
/// the model prompt; canonical identity is restored after quote verification.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreparedQaPassage {
    pub local_id: String,
    pub chunk_ref: String,
    pub source: String,
    pub text: String,
}

/// Compact prepared request. Deterministic rendering replaces repeated stored
/// system/user messages; one request may produce several Bloom-level pairs.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreparedQaPrompt {
    pub prompt_id: String,
    pub protocol: String,
    pub passages: Vec<PreparedQaPassage>,
    pub candidate_terms: Vec<String>,
    pub qa_types: Vec<QaType>,
    /// SHA-256 of the primary passage text. Adjudications copy this so a
    /// rebuilt source cannot reuse an old admit decision for changed text.
    pub passage_sha256: String,
}

#[derive(Debug, Clone)]
struct EvidenceCandidate {
    local_id: String,
    quote: String,
}

impl PreparedQaPrompt {
    pub fn validate(&self) -> Result<(), McpToolError> {
        if self.protocol != PREPARED_QA_PROTOCOL {
            return Err(McpToolError::invalid_argument(format!(
                "Prepared QA prompt '{}' has unsupported protocol '{}'",
                self.prompt_id, self.protocol
            )));
        }
        if self.prompt_id.is_empty()
            || self.prompt_id.len() > 64
            || !self
                .prompt_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err(McpToolError::invalid_argument(
                "prompt_id must be 1–64 ASCII letters, digits, hyphens or underscores",
            ));
        }
        if self.passages.is_empty() || self.qa_types.is_empty() {
            return Err(McpToolError::invalid_argument(format!(
                "Prepared QA prompt '{}' needs passages and qa_types",
                self.prompt_id
            )));
        }
        let mut local_ids = HashSet::new();
        for (index, passage) in self.passages.iter().enumerate() {
            if passage.local_id != format!("p{index}")
                || passage.chunk_ref.trim().is_empty()
                || passage.source.trim().is_empty()
                || passage.text.trim().is_empty()
                || !local_ids.insert(&passage.local_id)
            {
                return Err(McpToolError::invalid_argument(format!(
                    "Prepared QA prompt '{}' has invalid passage {index}",
                    self.prompt_id
                )));
            }
        }
        if self
            .candidate_terms
            .iter()
            .any(|term| term.trim().is_empty())
        {
            return Err(McpToolError::invalid_argument(format!(
                "Prepared QA prompt '{}' has an empty candidate term",
                self.prompt_id
            )));
        }
        if self.passage_sha256
            != hkask_types::hashing::sha256_bytes(self.passages[0].text.as_bytes())
        {
            return Err(McpToolError::invalid_argument(format!(
                "Prepared QA prompt '{}' passage_sha256 does not match its primary passage text",
                self.prompt_id
            )));
        }
        Ok(())
    }

    pub fn primary(&self) -> &PreparedQaPassage {
        &self.passages[0]
    }
}

/// Neighbor passages supplied for orientation only. They are never evidence:
/// `evidence_candidates` stays primary-only, and both renderers instruct the
/// model not to use context as support.
fn context_passages(prompt: &PreparedQaPrompt) -> Vec<serde_json::Value> {
    prompt
        .passages
        .get(1..)
        .unwrap_or_default()
        .iter()
        .map(|passage| {
            json!({
                "local_id": passage.local_id,
                "text": crate::guard_content(&passage.text),
            })
        })
        .collect()
}

fn evidence_candidates(prompt: &PreparedQaPrompt) -> Vec<EvidenceCandidate> {
    let text = &prompt.primary().text;
    let mut words = Vec::new();
    let mut word_start = None;
    for (offset, character) in text.char_indices() {
        if character.is_whitespace() {
            if let Some(start) = word_start.take() {
                words.push((start, offset));
            }
        } else if word_start.is_none() {
            word_start = Some(offset);
        }
    }
    if let Some(start) = word_start {
        words.push((start, text.len()));
    }

    let stride = EVIDENCE_CANDIDATE_WORDS - EVIDENCE_CANDIDATE_OVERLAP_WORDS;
    (0..words.len())
        .step_by(stride)
        .enumerate()
        .map(|(index, start)| {
            let end = (start + EVIDENCE_CANDIDATE_WORDS).min(words.len());
            EvidenceCandidate {
                local_id: format!("e{index}"),
                quote: text[words[start].0..words[end - 1].1].to_string(),
            }
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparedQaPlanLevel {
    level: String,
    disposition: String,
    relation: Option<String>,
    reason: Option<String>,
    evidence_ids: Vec<String>,
}

pub(crate) fn conceptual_relation_is_supported(relation: &str) -> bool {
    matches!(
        relation,
        "mechanism"
            | "relationship"
            | "causal_relationship"
            | "distinction"
            | "purpose"
            | "framework"
            | "transferable_principle"
    )
}

pub(crate) fn render_disposition_plan_messages(
    prompt: &PreparedQaPrompt,
    reviewed: &ReviewedQaAdjudication,
) -> Result<[ChatMessage; 2], McpToolError> {
    prompt.validate()?;
    let level_requirements = prompt
        .qa_types
        .iter()
        .map(|qa_type| {
            json!({
                "level": qa_type,
                "requirement": qa_type_instruction(*qa_type),
            })
        })
        .collect::<Vec<_>>();
    let evidence_candidates = evidence_candidates(prompt)
        .into_iter()
        .map(|candidate| {
            json!({
                "id": candidate.local_id,
                "text": crate::guard_content(&candidate.quote),
            })
        })
        .collect::<Vec<_>>();
    let mandates = reviewed
        .levels()
        .iter()
        .zip(&prompt.qa_types)
        .map(|(decision, qa_type)| match decision {
            ReviewedLevelDecision::Generate { relation } => json!({
                "level": qa_type,
                "decision": "generate",
                "relation": relation,
                "reason": null,
            }),
            ReviewedLevelDecision::Skip { reason } => json!({
                "level": qa_type,
                "decision": "skip",
                "relation": null,
                "reason": reason,
            }),
        })
        .collect::<Vec<_>>();
    let user = json!({
        "disposition_protocol": QA_DISPOSITION_PROTOCOL,
        "primary_passage": crate::guard_content(&prompt.primary().text),
        "context_passages": context_passages(prompt),
        "requested_levels": prompt.qa_types,
        "level_requirements": level_requirements,
        "evidence_candidates": evidence_candidates,
        "reviewed_level_mandates": mandates,
    });
    let user = serde_json::to_string(&user).map_err(|error| {
        McpToolError::internal(format!("Cannot render QA disposition plan: {error}"))
    })?;
    let mut system = format!(
        "{CONTENT_GUARD_INSTRUCTION}{PASSAGE_QUALITY_POLICY} Return one typed disposition plan before any QA is written. Prompt-wide quality reasons override all level dispositions. For a clean passage return [\"clean\",[{{\"level\":\"factual\",\"disposition\":\"generate\",\"relation\":null,\"reason\":null,\"evidence_ids\":[\"e0\"]}},{{\"level\":\"conceptual\",\"disposition\":\"skip\",\"relation\":null,\"reason\":\"conceptual_support_absent\",\"evidence_ids\":[]}}]], with exactly one ordered object per requested level. Generated levels require one to three unique evidence IDs that together contain every premise and answer component the writer will need. Evidence must retain the grammatical subject: when a selected span begins with a pronoun or continuation whose antecedent is outside that span, include an adjacent candidate containing the antecedent or select a different self-contained claim. Never emit a generate disposition with an empty evidence list: copy the supporting eN IDs, or use the level's support-absent skip when no candidate supports it. Conceptual generation additionally requires exactly one relation from mechanism, relationship, causal_relationship, distinction, purpose, framework, transferable_principle. Conceptual support exists when evidence explicitly connects a formula to its inputs or discrete values, a method to both construction and ongoing use, examples to a stated general claim, a modeling assumption to its practical justification, an action to an outcome with purpose or result language, or components to distinct roles or interactions. A denominator or entry count that constrains a formula's possible values is a supported mathematical relationship even in a short passage. Explicit result language supports a relationship even when the outcome is qualified by hope; preserve that qualification rather than skipping the relation. A stated threshold or sufficiently large parameter connected to infeasibility is a supported relationship without requiring an unstated mechanism. A characterization followed by how a subject treats its stated faults is a supported characterization relationship. A structured set of components supports framework when the QA can explain how they organize dependencies, estimates, or decisions. Copying listed criteria and adding that they form a framework or lead to the already stated outcome remains factual recall. A purpose relation requires explicit intent or goal language; a statement that someone urges an action to produce an outcome is explicit purpose and should be retained. Adjacent future actions, hopes, or preferences alone do not establish why an action is taken. An explicit condition, decision, action, and resulting configuration supports mechanism and must not be skipped merely because each step is directly stated. A passage that merely asserts a relation with phrases such as useful, enables, or shows, without explaining how the relation works, does not support mechanism or causal_relationship. When a passage states an overall effect and separately defines a formula without saying which factor causes the effect, conceptual support is limited to the formula or framework—not an invented component-level causal mechanism. If answering would only retrieve a name, label, list, title, number, explanation label, or sentence paraphrase without explaining one of those relations, skip conceptual support. Other generated levels use null relation. A level skip uses only its canonical support-absent reason and no evidence. Emit compact JSON only."
    );
    system.push_str(
        " The supplied reviewed_level_mandates are authoritative. Copy every mandated decision and conceptual relation exactly; select evidence IDs only for mandated generate levels. Do not re-evaluate passage quality or level support. context_passages are neighboring passages for orientation only; they are not evidence. Never use them to satisfy a level, select evidence IDs, or support an answer. Only primary_passage and evidence_candidates are admissible evidence.",
    );
    Ok([
        ChatMessage {
            role: "system".to_string(),
            content: system,
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ])
}

pub(crate) fn parse_disposition_plan_response(
    response: &str,
    prompt: &PreparedQaPrompt,
) -> Result<QaDispositionPlan, QaDispositionPlanError> {
    let value: Value =
        serde_json::from_str(response).map_err(QaDispositionPlanError::InvalidJson)?;
    let fields = value.as_array().ok_or(QaDispositionPlanError::NotArray)?;
    match fields.as_slice() {
        [Value::String(decision), Value::String(reason)]
            if decision == "skip"
                && matches!(
                    reason.as_str(),
                    "contaminated_or_garbled" | "non_substantive_passage"
                ) =>
        {
            Ok(QaDispositionPlan {
                levels: prompt
                    .qa_types
                    .iter()
                    .map(|qa_type| PlannedQaLevel::Skipped {
                        bloom_level: qa_type.as_str().to_string(),
                        reason: reason.clone(),
                    })
                    .collect(),
            })
        }
        [Value::String(decision), Value::Array(raw_levels)] if decision == "clean" => {
            if raw_levels.len() != prompt.qa_types.len() {
                return Err(QaDispositionPlanError::LevelCountMismatch {
                    expected: prompt.qa_types.len(),
                    received: raw_levels.len(),
                });
            }
            let candidates = evidence_candidates(prompt);
            let candidate_ids = candidates
                .iter()
                .map(|candidate| candidate.local_id.as_str())
                .collect::<HashSet<_>>();
            let mut levels = Vec::with_capacity(raw_levels.len());
            for (index, (raw_level, expected)) in
                raw_levels.iter().zip(&prompt.qa_types).enumerate()
            {
                let PreparedQaPlanLevel {
                    level,
                    disposition,
                    relation,
                    reason,
                    evidence_ids,
                } = serde_json::from_value(raw_level.clone()).map_err(|error| {
                    QaDispositionPlanError::InvalidLevelJson {
                        index,
                        source: error,
                    }
                })?;
                if level != expected.as_str() {
                    return Err(QaDispositionPlanError::LevelMismatch {
                        index,
                        expected: expected.as_str().to_string(),
                        received: level,
                    });
                }
                match disposition.as_str() {
                    "generate" => {
                        if evidence_ids.is_empty() || evidence_ids.len() > 3 {
                            return Err(QaDispositionPlanError::GenerateEvidenceCount { index });
                        }
                        let mut seen = HashSet::with_capacity(evidence_ids.len());
                        for evidence_id in &evidence_ids {
                            if !seen.insert(evidence_id.as_str()) {
                                return Err(QaDispositionPlanError::RepeatedPlanEvidence {
                                    index,
                                    evidence_id: evidence_id.clone(),
                                });
                            }
                            if !candidate_ids.contains(evidence_id.as_str()) {
                                return Err(QaDispositionPlanError::UnknownPlanEvidence {
                                    index,
                                    evidence_id: evidence_id.clone(),
                                });
                            }
                        }
                        if reason.is_some() {
                            return Err(QaDispositionPlanError::GeneratedLevelReasonMustBeNull {
                                index,
                            });
                        }
                        if *expected == QaType::Conceptual {
                            let relation = relation.as_deref().ok_or(
                                QaDispositionPlanError::ConceptualRelationRequired { index },
                            )?;
                            if !conceptual_relation_is_supported(relation) {
                                return Err(
                                    QaDispositionPlanError::UnsupportedConceptualRelation {
                                        index,
                                        relation: relation.to_string(),
                                    },
                                );
                            }
                        } else if relation.is_some() {
                            return Err(QaDispositionPlanError::NonConceptualRelationMustBeNull {
                                index,
                            });
                        }
                        levels.push(PlannedQaLevel::Generate {
                            bloom_level: level,
                            relation,
                            evidence_ids,
                        });
                    }
                    "skip" => {
                        if relation.is_some() {
                            return Err(QaDispositionPlanError::SkipRelationMustBeNull { index });
                        }
                        let reason =
                            reason.ok_or(QaDispositionPlanError::SkipReasonRequired { index })?;
                        if reason != support_absent_reason(*expected) || !evidence_ids.is_empty() {
                            return Err(QaDispositionPlanError::SkipReasonMismatch {
                                index,
                                reason: support_absent_reason(*expected).to_string(),
                            });
                        }
                        levels.push(PlannedQaLevel::Skipped {
                            bloom_level: level,
                            reason,
                        });
                    }
                    _ => {
                        return Err(QaDispositionPlanError::UnsupportedDisposition {
                            index,
                            disposition: disposition.clone(),
                        });
                    }
                }
            }
            Ok(QaDispositionPlan { levels })
        }
        _ => Err(QaDispositionPlanError::MalformedPlanShape),
    }
}

/// Render the evidence-constrained writer request for planned generated levels.
pub(crate) fn render_planned_qa_messages(
    prompt: &PreparedQaPrompt,
    plan: &QaDispositionPlan,
) -> Result<Option<[ChatMessage; 2]>, McpToolError> {
    prompt.validate()?;
    let candidates = evidence_candidates(prompt);
    let candidates_by_id = candidates
        .iter()
        .map(|candidate| (candidate.local_id.as_str(), candidate))
        .collect::<HashMap<_, _>>();
    let mut planned_levels = Vec::new();
    for level in &plan.levels {
        let PlannedQaLevel::Generate {
            bloom_level,
            relation,
            evidence_ids,
        } = level
        else {
            continue;
        };
        let evidence = evidence_ids
            .iter()
            .map(|evidence_id| {
                let candidate = candidates_by_id.get(evidence_id.as_str()).ok_or_else(|| {
                    McpToolError::internal(format!(
                        "Planned evidence candidate '{evidence_id}' disappeared before QA writing"
                    ))
                })?;
                Ok(json!({
                    "id": evidence_id,
                    "text": crate::guard_content(&candidate.quote),
                }))
            })
            .collect::<Result<Vec<_>, McpToolError>>()?;
        planned_levels.push(json!({
            "level": bloom_level,
            "conceptual_relation": relation,
            "evidence": evidence,
        }));
    }
    if planned_levels.is_empty() {
        return Ok(None);
    }
    let user = serde_json::to_string(&json!({
        "generation_protocol": QA_GENERATION_PROTOCOL,
        "context_passages": context_passages(prompt),
        "planned_levels": planned_levels,
    }))
    .map_err(|error| McpToolError::internal(format!("Cannot render planned QA: {error}")))?;
    let mut system = format!(
        "{CONTENT_GUARD_INSTRUCTION}Write exactly {} ordered QA objects for the supplied planned levels. Evidence and dispositions are already fixed: do not add, remove, reorder, relabel, or skip a level, and do not select new evidence. Return one outer JSON array containing every object; never emit separate arrays or any prose before, between, or after them. Each object has exactly level, question, and answer, for example {{\"level\":\"factual\",\"question\":\"What is stated?\",\"answer\":\"The stated fact.\"}}. The question premise and every answer claim must be entailed by the supplied evidence alone. A factual level asks only what, which, who, when, or how many is directly stated; never turn sequence or timing into causation, reverse a condition, or imply that an action already happened. A statement that it is time to act when X does not mean X occurs when or because the action is taken. Do not ask for a complete list unless the supplied evidence contains the complete list. Preserve negation and modality exactly: hope, may, likely, and possibility are not facts or purposes. Use a why-question only when the evidence explicitly states the cause or purpose. Do not remove not, cannot, or another qualification. Do not replace a source term with a broader consequence such as viability. Preserve the source category name and intentionality; never substitute an accidental, opposite, or merely related label. Do not invent advice, a normative should, a causal mechanism, or which component changed unless the evidence states it. For conceptual QA, the question and answer must explain the named relation rather than retrieve or paraphrase a list, label, title, number, or stated phrase. For an exemplification relationship, synthesize how the supplied examples support the passage's stated general claim; do not ask how one example's label relates to its own stated implication. Return compact JSON only.",
        planned_levels.len(),
    );
    system.push_str(
        " context_passages are orientation only and are never evidence; every question premise and answer claim must be entailed by the supplied evidence alone.",
    );
    Ok(Some([
        ChatMessage {
            role: "system".to_string(),
            content: system,
        },
        ChatMessage {
            role: "user".to_string(),
            content: user,
        },
    ]))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparedQaDraft {
    level: String,
    question: String,
    answer: String,
}

pub(crate) fn enforce_reviewed_adjudication(
    plan: QaDispositionPlan,
    reviewed: &ReviewedQaAdjudication,
) -> Result<QaDispositionPlan, QaDispositionPlanError> {
    if plan.levels.len() != reviewed.levels().len() {
        return Err(QaDispositionPlanError::MandateLevelCountMismatch {
            reviewed: reviewed.levels().len(),
            planned: plan.levels.len(),
        });
    }
    for (index, (planned, mandate)) in plan.levels.iter().zip(reviewed.levels()).enumerate() {
        match (planned, mandate) {
            (
                PlannedQaLevel::Generate { relation, .. },
                ReviewedLevelDecision::Generate {
                    relation: mandated_relation,
                },
            ) if relation == mandated_relation => {}
            (
                PlannedQaLevel::Generate { relation, .. },
                ReviewedLevelDecision::Generate {
                    relation: mandated_relation,
                },
            ) => {
                return Err(QaDispositionPlanError::MandateRelationMismatch {
                    index,
                    mandated: mandated_relation.clone(),
                    received: relation.clone(),
                });
            }
            (
                PlannedQaLevel::Skipped { reason, .. },
                ReviewedLevelDecision::Skip {
                    reason: mandated_reason,
                },
            ) if reason == mandated_reason => {}
            (
                PlannedQaLevel::Skipped { reason, .. },
                ReviewedLevelDecision::Skip {
                    reason: mandated_reason,
                },
            ) => {
                return Err(QaDispositionPlanError::MandateSkipReasonMismatch {
                    index,
                    mandated: mandated_reason.clone(),
                    received: reason.clone(),
                });
            }
            (PlannedQaLevel::Generate { .. }, ReviewedLevelDecision::Skip { reason }) => {
                return Err(QaDispositionPlanError::MandateSkipRejectedGenerate {
                    index,
                    mandated: reason.clone(),
                });
            }
            (
                PlannedQaLevel::Skipped { reason, .. },
                ReviewedLevelDecision::Generate { relation },
            ) => {
                return Err(QaDispositionPlanError::MandateGenerateRejectedSkip {
                    index,
                    mandated: relation.clone(),
                    skip_reason: reason.clone(),
                });
            }
        }
    }
    Ok(plan)
}

pub(crate) fn merge_disposition_plans(
    plan: &QaDispositionPlan,
    writer_response: Option<&str>,
) -> Result<String, QaEnvelopeError> {
    let mut drafts = match writer_response {
        Some(response) => serde_json::from_str::<Vec<PreparedQaDraft>>(response)
            .map_err(QaEnvelopeError::InvalidDraftsJson)?
            .into_iter(),
        None if !plan.needs_writer() => Vec::new().into_iter(),
        None => return Err(QaEnvelopeError::WriterResponseRequired),
    };
    let mut response = Vec::with_capacity(plan.levels.len());
    for (index, level) in plan.levels.iter().enumerate() {
        match level {
            PlannedQaLevel::Generate {
                bloom_level,
                evidence_ids,
                ..
            } => {
                let PreparedQaDraft {
                    level,
                    question,
                    answer,
                } = drafts
                    .next()
                    .ok_or(QaEnvelopeError::WriterOmittedLevel { index })?;
                if level != *bloom_level {
                    return Err(QaEnvelopeError::WriterLevelMismatch {
                        index,
                        expected: bloom_level.to_string(),
                        received: level,
                    });
                }
                if question.trim().is_empty() || answer.trim().is_empty() {
                    return Err(QaEnvelopeError::WriterBlankContent { index });
                }
                response.push(json!([level, question, answer, evidence_ids]));
            }
            PlannedQaLevel::Skipped {
                bloom_level,
                reason,
            } => response.push(json!([bloom_level, null, reason, []])),
        }
    }
    if drafts.next().is_some() {
        return Err(QaEnvelopeError::WriterExtraRows);
    }
    Ok(Value::Array(response).to_string())
}

#[derive(Deserialize)]
struct PreparedQaPair(String, Option<String>, String, Vec<String>);

pub(crate) fn support_absent_reason(qa_type: QaType) -> &'static str {
    match qa_type {
        QaType::Factual => "factual_support_absent",
        QaType::Conceptual => "conceptual_support_absent",
        QaType::Analyze => "analyze_support_absent",
        QaType::Evaluate => "evaluate_support_absent",
        QaType::Create => "create_support_absent",
    }
}

fn parse_prepared_qa_response(
    response: &str,
    prompt: &PreparedQaPrompt,
) -> Result<Vec<QaLevelDisposition>, QaEnvelopeError> {
    let raw: Vec<PreparedQaPair> =
        serde_json::from_str(response).map_err(QaEnvelopeError::InvalidEnvelopeJson)?;
    if raw.len() != prompt.qa_types.len() {
        return Err(QaEnvelopeError::DispositionCountMismatch {
            expected: prompt.qa_types.len(),
            received: raw.len(),
        });
    }
    let candidates = evidence_candidates(prompt);
    let candidates_by_id = candidates
        .iter()
        .map(|candidate| (candidate.local_id.as_str(), candidate))
        .collect::<HashMap<_, _>>();
    let dispositions = raw
        .into_iter()
        .zip(&prompt.qa_types)
        .enumerate()
        .map(
            |(index, (PreparedQaPair(level, question, answer, evidence_ids), expected))| {
                if level != expected.as_str() {
                    return Err(QaEnvelopeError::PairLevelMismatch {
                        index,
                        expected: expected.as_str().to_string(),
                        received: level,
                    });
                }
                let Some(question) = question else {
                    if !evidence_ids.is_empty() {
                        return Err(QaEnvelopeError::SkipEvidenceNotEmpty { index });
                    }
                    let reason = answer.trim();
                    if reason != "non_substantive_passage"
                        && reason != "contaminated_or_garbled"
                        && reason != support_absent_reason(*expected)
                    {
                        return Err(QaEnvelopeError::SkipReasonUnsupported {
                            index,
                            reason: reason.to_string(),
                            level: expected.as_str().to_string(),
                        });
                    }
                    return Ok(QaLevelDisposition::Skipped {
                        bloom_level: level,
                        reason: reason.to_string(),
                    });
                };
                if question.trim().is_empty()
                    || answer.trim().is_empty()
                    || evidence_ids.is_empty()
                    || evidence_ids.len() > 3
                {
                    return Err(QaEnvelopeError::PairIncomplete { index });
                }
                let mut seen = HashSet::with_capacity(evidence_ids.len());
                let mut evidence_quotes = Vec::with_capacity(evidence_ids.len());
                for evidence_id in evidence_ids {
                    if !seen.insert(evidence_id.clone()) {
                        return Err(QaEnvelopeError::RepeatedPairEvidence { index, evidence_id });
                    }
                    let candidate = candidates_by_id.get(evidence_id.as_str()).ok_or(
                        QaEnvelopeError::UnknownPairEvidence {
                            index,
                            evidence_id: evidence_id.clone(),
                        },
                    )?;
                    evidence_quotes.push(hkask_types::corpus::QaEvidence {
                        chunk_ref: prompt.primary().chunk_ref.clone(),
                        source: prompt.primary().source.clone(),
                        quote: candidate.quote.clone(),
                    });
                }
                Ok(QaLevelDisposition::Generated(QaPair {
                    question,
                    answer,
                    bloom_level: level,
                    evidence_quotes,
                }))
            },
        )
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(global_reason) = dispositions.iter().find_map(|disposition| {
        let QaLevelDisposition::Skipped { reason, .. } = disposition else {
            return None;
        };
        matches!(
            reason.as_str(),
            "non_substantive_passage" | "contaminated_or_garbled"
        )
        .then_some(reason)
    }) {
        let all_levels_skipped_for_same_reason = dispositions.iter().all(|disposition| {
            matches!(
                disposition,
                QaLevelDisposition::Skipped { reason, .. } if reason == global_reason
            )
        });
        if !all_levels_skipped_for_same_reason {
            return Err(QaEnvelopeError::PartialQualitySkip {
                reason: global_reason.clone(),
            });
        }
    }
    Ok(dispositions)
}

/// expect: Every prepared instruction is validated before any paid inference.
/// [P8] Motivating: Reject ambiguous identities instead of losing prompt provenance.
/// pre: path is a contained JSONL input.
/// post: all records are canonical, nonempty and uniquely identified; repeated chunks are valid.
/// [P1] Constraining: Preserve the user's prepared instructions and source metadata.
/// [P4] Constraining: Read only through the corpus path boundary.
pub(crate) fn read_prompts(path: &str) -> Result<Vec<PreparedQaPrompt>, McpToolError> {
    let prompts: Vec<PreparedQaPrompt> = read_jsonl(path, "prompts_jsonl")?;
    if prompts.is_empty() {
        return Err(McpToolError::invalid_argument(
            "prompts_jsonl contains no prompts",
        ));
    }
    let mut identities = HashSet::with_capacity(prompts.len());
    for prompt in &prompts {
        prompt.validate()?;
        if !identities.insert(&prompt.prompt_id) {
            return Err(McpToolError::invalid_argument(format!(
                "Duplicate prompt_id '{}'",
                prompt.prompt_id
            )));
        }
    }
    Ok(prompts)
}

pub(crate) struct QaResponseMetadata {
    pub tokens_used: u64,
    pub completion_tokens: Option<u64>,
    pub finish_reason: Option<String>,
}

pub(crate) struct QaCompletion {
    pub text: String,
    pub rejection: Option<String>,
    pub tokens_used: u64,
    pub completion_tokens: Option<u64>,
    pub finish_reason: Option<String>,
}

/// Per-prompt inference failure to produce a QA completion. Recorded via
/// Display in the output record for later inspection — downstream code
/// never matches variants.
#[derive(Debug, thiserror::Error)]
pub(crate) enum QaCompletionError {
    #[error("LLM failed after {0} retries: {1}")]
    LlmFailed(usize, String),
    #[error("QA task join failed: {0}")]
    JoinFailed(String),
    #[error("QA response rejected: {0}")]
    Rejected(String),
}

/// One owner writes completions as they arrive; neither transport owns counts
/// or swallows output failures. Generic Write permits real I/O failure tests.
pub(crate) struct QaOutput<W: Write> {
    writer: W,
    prompts_total: usize,
    prompts_succeeded: usize,
    prompts_failed: usize,
    qa_levels_requested: usize,
    qa_rows_written: usize,
    qa_levels_skipped: usize,
    skip_reason_counts: BTreeMap<String, usize>,
    tokens_used: u64,
    completion_tokens_used: u64,
    completion_token_reports: usize,
    finish_reason_counts: BTreeMap<String, usize>,
    finish_reason_reports: usize,
    provider_responses: usize,
    adjudication_protocol: Option<String>,
    reviewed_passage_admits: usize,
    reviewed_passage_skips: usize,
    reviewed_level_generates: usize,
    reviewed_level_skips: usize,
}

impl<W: Write> QaOutput<W> {
    pub fn new(writer: W, prompts_total: usize) -> Self {
        Self {
            writer,
            prompts_total,
            prompts_succeeded: 0,
            prompts_failed: 0,
            qa_levels_requested: 0,
            qa_rows_written: 0,
            qa_levels_skipped: 0,
            skip_reason_counts: BTreeMap::new(),
            tokens_used: 0,
            completion_tokens_used: 0,
            completion_token_reports: 0,
            finish_reason_counts: BTreeMap::new(),
            finish_reason_reports: 0,
            provider_responses: 0,
            adjudication_protocol: None,
            reviewed_passage_admits: 0,
            reviewed_passage_skips: 0,
            reviewed_level_generates: 0,
            reviewed_level_skips: 0,
        }
    }

    pub fn set_reviewed_adjudications(
        &mut self,
        protocol: &str,
        passage_admits: usize,
        passage_skips: usize,
        level_generates: usize,
        level_skips: usize,
    ) {
        self.adjudication_protocol = Some(protocol.to_string());
        self.reviewed_passage_admits = passage_admits;
        self.reviewed_passage_skips = passage_skips;
        self.reviewed_level_generates = level_generates;
        self.reviewed_level_skips = level_skips;
    }

    fn write_record(&mut self, record: &serde_json::Value) -> Result<(), McpToolError> {
        let bytes = serde_json::to_vec(record).map_err(|error| {
            McpToolError::internal(format!("Cannot serialize QA output: {error}"))
        })?;
        self.writer
            .write_all(&bytes)
            .map_err(|error| map_io_error(error, "Cannot write QA output"))?;
        self.writer
            .write_all(b"\n")
            .map_err(|error| map_io_error(error, "Cannot write QA output newline"))?;
        Ok(())
    }

    fn record_response(&mut self, metadata: &QaResponseMetadata) {
        self.tokens_used += metadata.tokens_used;
        self.provider_responses += 1;
        if let Some(completion_tokens) = metadata.completion_tokens {
            self.completion_tokens_used += completion_tokens;
            self.completion_token_reports += 1;
        }
        if let Some(finish_reason) = metadata.finish_reason.as_ref() {
            *self
                .finish_reason_counts
                .entry(finish_reason.clone())
                .or_default() += 1;
            self.finish_reason_reports += 1;
        }
    }

    pub fn complete_reviewed_skip(
        &mut self,
        prompt: &PreparedQaPrompt,
        reason: &str,
        model: &str,
    ) -> Result<(), McpToolError> {
        self.qa_levels_requested += prompt.qa_types.len();
        for qa_type in &prompt.qa_types {
            self.write_record(&qa_skip_envelope(
                prompt,
                qa_type.as_str(),
                reason,
                model,
                self.adjudication_protocol.as_deref(),
            ))?;
            self.qa_levels_skipped += 1;
            *self
                .skip_reason_counts
                .entry(reason.to_string())
                .or_default() += 1;
        }
        self.prompts_succeeded += 1;
        if (self.prompts_succeeded + self.prompts_failed).is_multiple_of(10) {
            self.flush()?;
        }
        Ok(())
    }

    /// expect: A success count means accepted QA rows were written, not merely attempted.
    /// [P9] Motivating: Every prompt gets one truthful terminal outcome.
    /// pre: prompt was validated and is completed exactly once by its transport.
    /// post: malformed or failed inference emits an identified error row; output failures propagate.
    #[cfg(test)]
    pub fn complete(
        &mut self,
        prompt: &PreparedQaPrompt,
        completion: Result<QaCompletion, QaCompletionError>,
        model: &str,
    ) -> Result<(), McpToolError> {
        self.complete_with_prior(prompt, completion, &[], model)
    }

    pub fn complete_with_prior(
        &mut self,
        prompt: &PreparedQaPrompt,
        completion: Result<QaCompletion, QaCompletionError>,
        prior_responses: &[QaResponseMetadata],
        model: &str,
    ) -> Result<(), McpToolError> {
        self.qa_levels_requested += prompt.qa_types.len();
        for metadata in prior_responses {
            self.record_response(metadata);
        }
        let mut completion_metadata = None;
        let parsed = match completion {
            Ok(completion) => {
                let metadata = QaResponseMetadata {
                    tokens_used: completion.tokens_used,
                    completion_tokens: completion.completion_tokens,
                    finish_reason: completion.finish_reason.clone(),
                };
                self.record_response(&metadata);
                completion_metadata =
                    Some((completion.completion_tokens, completion.finish_reason));
                match completion.rejection {
                    Some(error) => Err(QaCompletionError::Rejected(error)),
                    None => parse_prepared_qa_response(
                        &extract_json_from_response(&completion.text),
                        prompt,
                    )
                    .map_err(|error| QaCompletionError::Rejected(error.to_string())),
                }
            }
            Err(error) => Err(error),
        };
        match parsed {
            Ok(dispositions) => {
                for disposition in dispositions {
                    match disposition {
                        QaLevelDisposition::Generated(pair) => {
                            self.write_record(&qa_result_envelope(
                                prompt,
                                pair,
                                model,
                                self.adjudication_protocol.as_deref(),
                            ))?;
                            self.qa_rows_written += 1;
                        }
                        QaLevelDisposition::Skipped {
                            bloom_level,
                            reason,
                        } => {
                            self.write_record(&qa_skip_envelope(
                                prompt,
                                &bloom_level,
                                &reason,
                                model,
                                self.adjudication_protocol.as_deref(),
                            ))?;
                            self.qa_levels_skipped += 1;
                            *self.skip_reason_counts.entry(reason).or_default() += 1;
                        }
                    }
                }
                self.prompts_succeeded += 1;
            }
            Err(error) => {
                let (completion_tokens, finish_reason) = completion_metadata.unwrap_or_default();
                self.write_record(&json!({
                    "prompt_id": prompt.prompt_id,
                    "chunk_ref": prompt.primary().chunk_ref,
                    "source": prompt.primary().source,
                    "error": error.to_string(),
                    "completion_tokens": completion_tokens,
                    "finish_reason": finish_reason,
                }))?;
                self.prompts_failed += 1;
            }
        }
        if (self.prompts_succeeded + self.prompts_failed).is_multiple_of(10) {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), McpToolError> {
        self.writer
            .flush()
            .map_err(|error| map_io_error(error, "Cannot flush QA output"))
    }

    pub fn finish(mut self, output: &str) -> Result<serde_json::Value, McpToolError> {
        self.flush()?;
        if self.prompts_succeeded + self.prompts_failed != self.prompts_total {
            return Err(McpToolError::internal(
                "QA completion accounting does not match prompts_total",
            ));
        }
        let outcome = BatchOutcome::from_counts(self.prompts_failed, self.prompts_total);
        outcome.log_if_degraded("hkask.mcp.docproc.qa_batch", "QA batch");
        let completion_token_reporting_complete =
            self.completion_token_reports == self.provider_responses;
        let finish_reason_reporting_complete =
            self.finish_reason_reports == self.provider_responses;
        Ok(json!({
            "prompts_total": self.prompts_total,
            "prompts_succeeded": self.prompts_succeeded,
            "prompts_failed": self.prompts_failed,
            "qa_levels_requested": self.qa_levels_requested,
            "qa_rows_written": self.qa_rows_written,
            "qa_levels_skipped": self.qa_levels_skipped,
            "skip_reason_counts": self.skip_reason_counts,
            "grounding_status": "pending_external_verification",
            "adjudication_protocol": self.adjudication_protocol,
            "reviewed_passage_admits": self.reviewed_passage_admits,
            "reviewed_passage_skips": self.reviewed_passage_skips,
            "reviewed_level_generates": self.reviewed_level_generates,
            "reviewed_level_skips": self.reviewed_level_skips,
            "tokens_used": self.tokens_used,
            "completion_tokens_used": self.completion_tokens_used,
            "completion_token_reporting_complete": completion_token_reporting_complete,
            "finish_reason_counts": self.finish_reason_counts,
            "finish_reason_reporting_complete": finish_reason_reporting_complete,
            "provider_responses": self.provider_responses,
            "output": output,
            "degraded": BatchOutcome::is_degraded(self.prompts_failed, self.prompts_total),
        }))
    }
}

/// The LLM parameters used by all QA generation paths.
///
/// Single source of truth for prepared QA generation.
pub(crate) fn qa_llm_parameters() -> hkask_types::template::LLMParameters {
    hkask_types::template::LLMParameters {
        temperature: 0.0,
        top_p: 0.95,
        frequency_penalty: 0.0,
        presence_penalty: 0.0,
        top_k: 0,
        min_p: 0.0,
        typical_p: 0.0,
        thinking_allowed: false,
        ..Default::default()
    }
}

/// Build the QA result envelope for one QA pair.
///
/// The envelope format matches what `corpus_ingest_qa`'s `parse_qa_record`
/// expects: primary identity, QA type, response, canonical evidence and
/// provenance. Prompt-level token usage stays in the batch summary.
fn qa_result_envelope(
    prompt: &PreparedQaPrompt,
    pair: QaPair,
    model: &str,
    adjudication_protocol: Option<&str>,
) -> serde_json::Value {
    json!({
        "prompt_id": prompt.prompt_id,
        "chunk_ref": prompt.primary().chunk_ref,
        "source": prompt.primary().source,
        "qa_type": pair.bloom_level,
        "response": {
            "instruction": pair.question,
            "output": pair.answer,
            "type": pair.bloom_level,
            "concepts": prompt.candidate_terms,
            "evidence_quotes": pair.evidence_quotes,
        },
        "provenance": {
            "generator_model": model,
            "grounding_status": "pending_external_verification",
            "adjudication_protocol": adjudication_protocol,
            "disposition_plan_protocol": QA_DISPOSITION_PROTOCOL,
            "prompt_protocol": QA_GENERATION_PROTOCOL,
            "prepared_prompt_protocol": PREPARED_QA_PROTOCOL,
            "prompt_id": prompt.prompt_id,
            "source_chunk_ref": prompt.primary().chunk_ref,
        },
    })
}

fn qa_skip_envelope(
    prompt: &PreparedQaPrompt,
    bloom_level: &str,
    reason: &str,
    model: &str,
    adjudication_protocol: Option<&str>,
) -> serde_json::Value {
    json!({
        "prompt_id": prompt.prompt_id,
        "chunk_ref": prompt.primary().chunk_ref,
        "source": prompt.primary().source,
        "qa_type": bloom_level,
        "status": "skipped",
        "reason": reason,
        "provenance": {
            "generator_model": model,
            "grounding_status": "not_applicable_skip",
            "adjudication_protocol": adjudication_protocol,
            "disposition_plan_protocol": QA_DISPOSITION_PROTOCOL,
            "prompt_protocol": QA_GENERATION_PROTOCOL,
            "prepared_prompt_protocol": PREPARED_QA_PROTOCOL,
            "prompt_id": prompt.prompt_id,
            "source_chunk_ref": prompt.primary().chunk_ref,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::qa_adjudication::ReviewedPassageDecision;

    /// expect: QA generation is deterministic and never enables model thinking.
    #[test]
    fn qa_generation_uses_deterministic_sampling() {
        let parameters = qa_llm_parameters();
        assert_eq!(parameters.temperature, 0.0);
        assert!(!parameters.thinking_allowed);
    }

    /// expect: The model selects server-owned evidence IDs instead of reproducing source bytes.
    #[test]
    fn prepared_prompt_uses_guarded_evidence_candidates() -> Result<(), Box<dyn std::error::Error>>
    {
        let prompt = prepared();
        let messages = render_disposition_plan_messages(&prompt, &reviewed_admit(&prompt))?;
        assert!(messages[0].content.contains(CONTENT_GUARD_INSTRUCTION));
        assert!(messages[0].content.contains("evidence IDs"));
        let user: serde_json::Value = serde_json::from_str(&messages[1].content)?;
        assert_eq!(user["evidence_candidates"][0]["id"], "e0");
        assert_eq!(user["reviewed_level_mandates"][0]["decision"], "generate");
        assert!(
            user["evidence_candidates"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("The answer is grounded here."))
        );
        assert!(messages[0].content.contains("[\"e0\"]"));
        assert!(!messages[0].content.contains("exact quote"));
        Ok(())
    }

    /// expect: neighbor passages are rendered as context while evidence
    /// candidates and IDs stay primary-only.
    #[test]
    fn context_passages_are_rendered_but_never_evidence() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut prompt = prepared();
        prompt.passages.push(PreparedQaPassage {
            local_id: "p1".into(),
            chunk_ref: "chunk-2".into(),
            source: "source.txt".into(),
            text: "Neighbor context about the Cinderella curve.".into(),
        });

        let planning = render_disposition_plan_messages(&prompt, &reviewed_admit(&prompt))?;
        let planning_user: serde_json::Value = serde_json::from_str(&planning[1].content)?;
        assert_eq!(planning_user["context_passages"][0]["local_id"], "p1");
        assert!(
            planning_user["context_passages"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("Cinderella curve"))
        );
        assert!(
            planning_user["evidence_candidates"]
                .as_array()
                .expect("evidence candidates")
                .iter()
                .all(|candidate| !candidate["text"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Cinderella curve"))
        );
        assert!(planning[0].content.contains("context_passages"));
        assert!(planning[0].content.contains("not evidence"));

        let plan = QaDispositionPlan {
            levels: vec![PlannedQaLevel::Generate {
                bloom_level: "factual".into(),
                relation: None,
                evidence_ids: vec!["e0".into()],
            }],
        };
        let writer = render_planned_qa_messages(&prompt, &plan)?.expect("writer required");
        let writer_user: serde_json::Value = serde_json::from_str(&writer[1].content)?;
        assert!(
            writer_user["context_passages"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("Cinderella curve"))
        );
        assert!(writer[0].content.contains("context_passages"));
        Ok(())
    }

    /// expect: Candidate quotes remain exact source substrings while covering the primary passage.
    #[test]
    fn evidence_candidates_are_exact_and_cover_primary_text() {
        let mut prompt = prepared();
        prompt.passages[0].text = (0..80)
            .map(|index| format!("word{index}"))
            .collect::<Vec<_>>()
            .join(" ");
        let candidates = evidence_candidates(&prompt);
        assert!(candidates.len() > 1);
        assert_eq!(candidates[0].local_id, "e0");
        assert!(candidates[0].quote.starts_with("word0 "));
        assert!(
            candidates
                .last()
                .is_some_and(|last| last.quote.ends_with("word79"))
        );
        assert!(
            candidates
                .iter()
                .all(|candidate| prompt.primary().text.contains(&candidate.quote))
        );
    }

    fn prepared() -> PreparedQaPrompt {
        PreparedQaPrompt {
            prompt_id: "qa-1".into(),
            protocol: PREPARED_QA_PROTOCOL.into(),
            passages: vec![PreparedQaPassage {
                local_id: "p0".into(),
                chunk_ref: "chunk-1".into(),
                source: "source.txt".into(),
                text: "The answer is grounded here.".into(),
            }],
            candidate_terms: vec!["grounded answer".into()],
            qa_types: vec![QaType::Factual],
            passage_sha256: hkask_types::hashing::sha256_bytes(b"The answer is grounded here."),
        }
    }

    fn reviewed_admit(prompt: &PreparedQaPrompt) -> ReviewedQaAdjudication {
        ReviewedQaAdjudication::from_decisions(
            ReviewedPassageDecision::Admit,
            prompt
                .qa_types
                .iter()
                .map(|qa_type| ReviewedLevelDecision::Generate {
                    relation: (qa_type == &QaType::Conceptual).then(|| "mechanism".to_string()),
                })
                .collect(),
        )
    }

    /// Render the disposition-plan messages for a prepared prompt, joined
    /// for substring assertions — the shared tail of the contract tests
    /// that assert on the rendered prompt text. The prompt (and its QA-type
    /// override) is the caller's; the render and join are the helper's.
    fn rendered_plan_messages(prompt: &PreparedQaPrompt) -> String {
        let messages =
            render_disposition_plan_messages(prompt, &reviewed_admit(prompt)).expect("render");
        messages
            .iter()
            .map(|message| message.content.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn accepted() -> Result<QaCompletion, QaCompletionError> {
        Ok(QaCompletion {
            text: json!([["factual", "Question?", "Answer.", ["e0"]]]).to_string(),
            rejection: None,
            tokens_used: 10,
            completion_tokens: Some(5),
            finish_reason: Some("stop".into()),
        })
    }

    enum Failure {
        Body,
        Newline,
        Flush,
    }

    struct RejectingWriter {
        failure: Failure,
    }

    impl Write for RejectingWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if matches!(self.failure, Failure::Body)
                || (matches!(self.failure, Failure::Newline) && bytes == b"\n")
            {
                return Err(std::io::Error::other("injected write failure"));
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if matches!(self.failure, Failure::Flush) {
                return Err(std::io::Error::other("injected flush failure"));
            }
            Ok(())
        }
    }

    /// expect: [P9] Body, newline and final flush failures propagate, never returning a success summary.
    #[test]
    fn output_failures_propagate() -> Result<(), McpToolError> {
        for failure in [Failure::Body, Failure::Newline] {
            let mut output = QaOutput::new(RejectingWriter { failure }, 1);
            let error = output
                .complete(&prepared(), accepted(), "offline-model")
                .expect_err("write must fail");
            assert!(error.to_string().contains("injected write failure"));
            assert!(output.finish("unused").is_err());
        }
        let mut output = QaOutput::new(
            RejectingWriter {
                failure: Failure::Flush,
            },
            1,
        );
        output.complete(&prepared(), accepted(), "offline-model")?;
        let error = output.finish("unused").expect_err("flush must fail");
        assert!(error.to_string().contains("injected flush failure"));
        Ok(())
    }

    /// expect: [P9] Incremental output flush failures and failure-record write failures are equally fatal.
    #[test]
    fn incremental_and_error_output_failures_propagate() -> Result<(), McpToolError> {
        let mut output = QaOutput::new(
            RejectingWriter {
                failure: Failure::Flush,
            },
            10,
        );
        for identity in 1..10 {
            let mut prompt = prepared();
            prompt.prompt_id = format!("qa-{identity}");
            output.complete(&prompt, accepted(), "offline-model")?;
        }
        let error = output
            .complete(&prepared(), accepted(), "offline-model")
            .expect_err("incremental flush must fail");
        assert!(error.to_string().contains("injected flush failure"));
        let mut output = QaOutput::new(
            RejectingWriter {
                failure: Failure::Newline,
            },
            1,
        );
        assert!(
            output
                .complete(
                    &prepared(),
                    Err(QaCompletionError::LlmFailed(1, "provider failure".into())),
                    "offline-model",
                )
                .is_err()
        );
        Ok(())
    }

    /// expect: [P9] Empty or malformed QA is a failed prompt and writes no accepted QA rows.
    #[test]
    fn rejected_qa_outputs_are_accounted_without_partial_acceptance()
    -> Result<(), Box<dyn std::error::Error>> {
        for response in [
            "not JSON",
            "[]",
            r#"[["factual","","answer",["e0"]]]"#,
            r#"[["factual","question"," ",["e0"]]]"#,
            r#"[["create","question","answer",["e0"]]]"#,
            r#"[["factual","question","answer",["e0"]],["factual","extra","answer",["e0"]]]"#,
            r#"[["factual","question","answer",["e9"]]]"#,
            r#"[["factual","question","answer",[]]]"#,
            r#"[["factual","question","answer",["e0","e0"]]]"#,
            r#"[["factual","question","answer",[["p0","grounded"]]]]"#,
        ] {
            let mut bytes = Vec::new();
            let mut output = QaOutput::new(&mut bytes, 1);
            output.complete(
                &prepared(),
                Ok(QaCompletion {
                    text: response.into(),
                    rejection: None,
                    tokens_used: 7,
                    completion_tokens: Some(5),
                    finish_reason: Some("length".into()),
                }),
                "offline-model",
            )?;
            let summary = output.finish("unused")?;
            assert_eq!(summary["prompts_total"], 1);
            assert_eq!(summary["prompts_succeeded"], 0);
            assert_eq!(summary["prompts_failed"], 1);
            assert_eq!(summary["qa_rows_written"], 0);
            assert_eq!(summary["tokens_used"], 7);
            assert_eq!(summary["completion_tokens_used"], 5);
            assert_eq!(summary["completion_token_reporting_complete"], true);
            assert_eq!(summary["finish_reason_counts"]["length"], 1);
            assert_eq!(summary["finish_reason_reporting_complete"], true);
            let row: serde_json::Value = serde_json::from_slice(&bytes)?;
            assert_eq!(row["prompt_id"], "qa-1");
            assert!(row["error"].as_str().expect("error").contains("rejected"));
            assert_eq!(row["completion_tokens"], 5);
            assert_eq!(row["finish_reason"], "length");
            assert!(row.get("response").is_none());
        }
        Ok(())
    }

    /// expect: [P9] A transport that loses a completion cannot report a successful run.
    #[test]
    fn unfinished_accounting_is_not_success() {
        let output = QaOutput::new(Vec::new(), 1);
        assert!(output.finish("unused").is_err());
    }

    #[test]
    fn qa_llm_parameters_remain_deterministic() {
        let params = qa_llm_parameters();
        assert_eq!(params.temperature, 0.0);
        assert_eq!(params.top_p, 0.95);
        assert!(!params.thinking_allowed);
    }

    /// expect: Conceptual generation cannot proceed without a closed supported relation.
    #[test]
    fn disposition_plan_rejects_conceptual_generation_without_relation() {
        let mut prompt = prepared();
        prompt.qa_types = vec![QaType::Factual, QaType::Conceptual];
        let response = json!([
            "clean",
            [
                {"level":"factual","disposition":"generate","relation":null,"reason":null,"evidence_ids":["e0"]},
                {"level":"conceptual","disposition":"generate","relation":null,"reason":null,"evidence_ids":["e0"]}
            ]
        ])
        .to_string();
        let error = parse_disposition_plan_response(&response, &prompt)
            .err()
            .expect("missing conceptual relation must be rejected");
        assert!(error.to_string().contains("needs a relation"));
    }

    /// expect: Every closed conceptual relation kind is accepted and no private label is admitted.
    #[test]
    fn disposition_plan_uses_the_closed_conceptual_relation_vocabulary() {
        let mut prompt = prepared();
        prompt.qa_types = vec![QaType::Conceptual];
        for relation in [
            "mechanism",
            "relationship",
            "causal_relationship",
            "distinction",
            "purpose",
            "framework",
            "transferable_principle",
        ] {
            let response = json!([
                "clean",
                [{"level":"conceptual","disposition":"generate","relation":relation,"reason":null,"evidence_ids":["e0"]}]
            ])
            .to_string();
            assert!(parse_disposition_plan_response(&response, &prompt).is_ok());
        }
        let response = json!([
            "clean",
            [{"level":"conceptual","disposition":"generate","relation":"private_relation","reason":null,"evidence_ids":["e0"]}]
        ])
        .to_string();
        assert!(parse_disposition_plan_response(&response, &prompt).is_err());
    }

    /// expect: Planned generation can use only unique evidence identities owned by the server.
    #[test]
    fn disposition_plan_rejects_unknown_or_repeated_evidence() {
        let prompt = prepared();
        for evidence in [json!(["missing"]), json!(["e0", "e0"])] {
            let response = json!([
                "clean",
                [{"level":"factual","disposition":"generate","relation":null,"reason":null,"evidence_ids":evidence}]
            ])
            .to_string();
            assert!(parse_disposition_plan_response(&response, &prompt).is_err());
        }
    }

    /// expect: The writer preserves source modality and never invents normative or causal premises.
    #[test]
    fn planned_writer_contract_forbids_semantic_leaks() {
        let prompt = prepared();
        let plan = parse_disposition_plan_response(
            &json!([
                "clean",
                [{"level":"factual","disposition":"generate","relation":null,"reason":null,"evidence_ids":["e0"]}]
            ])
            .to_string(),
            &prompt,
        )
        .expect("valid plan");
        let messages = render_planned_qa_messages(&prompt, &plan)
            .expect("render")
            .expect("writer required");
        let system = &messages[0].content;
        assert!(system.contains("does not mean X occurs"));
        assert!(system.contains("factual level asks only"));
        assert!(system.contains("Preserve negation and modality exactly"));
        assert!(system.contains("normative should"));
        assert!(system.contains("why-question only when"));
        assert!(system.contains("causal mechanism"));
        assert!(system.contains("source category name and intentionality"));
        assert!(system.contains("do not select new evidence"));
        assert!(system.contains("one outer JSON array"));
    }

    /// expect: Evidence planning retains antecedents needed to preserve source identity.
    #[test]
    fn planning_contract_requires_antecedent_complete_evidence() {
        let mut prompt = prepared();
        prompt.qa_types = vec![QaType::Conceptual];
        let planning = render_disposition_plan_messages(&prompt, &reviewed_admit(&prompt))
            .expect("planning messages");
        assert!(planning[0].content.contains("antecedent"));
    }

    /// expect: Unsupported or contaminated levels are skipped explicitly instead of
    /// being downgraded to factual recall under a stronger label.
    #[test]
    fn prepared_contract_advertises_quality_gated_skips() {
        let mut prompt = prepared();
        prompt.qa_types = vec![QaType::Factual, QaType::Conceptual];
        let rendered = rendered_plan_messages(&prompt);
        assert!(rendered.contains("conceptual_support_absent"));
        assert!(rendered.contains("contaminated_or_garbled"));
        assert!(rendered.contains("only retrieve a name"));
        assert!(rendered.contains("components to distinct roles or interactions"));
        assert!(rendered.contains("entry count that constrains a formula"));
        assert!(rendered.contains("result language supports a relationship"));
        assert!(rendered.contains("urges an action to produce an outcome"));
        assert!(rendered.contains("hopes, or preferences alone do not establish why"));
        assert!(rendered.contains("Never emit a generate disposition with an empty evidence list"));
        assert!(rendered.contains("condition, decision, action, and resulting configuration"));
        assert!(rendered.contains("interface controls, media titles, or navigation residue"));
        assert!(
            rendered.contains("bibliographic navigation or an isolated table or figure caption")
        );
        assert!(rendered.contains("isolated anecdote or cross-document fragment"));
        assert!(rendered.contains("single broken word or line-break hyphen"));
        assert!(rendered.contains("merely asserts a relation"));
        assert!(!rendered.contains("Generate exactly 2 source-grounded QA pairs"));
    }

    #[test]
    fn staged_contract_restores_verified_canonical_evidence() {
        let mut prompt = prepared();
        prompt.qa_types = vec![QaType::Factual, QaType::Conceptual];
        let rendered = rendered_plan_messages(&prompt);
        assert!(rendered.contains("primary_passage"));
        assert!(rendered.contains("e0"));
        assert!(!rendered.contains("chunk-1"));
        assert!(!rendered.contains("source.txt"));

        let response = json!([
            ["factual", "What is grounded?", "The answer.", ["e0"]],
            ["conceptual", "How is it grounded?", "By evidence.", ["e0"]]
        ])
        .to_string();
        let dispositions = parse_prepared_qa_response(&response, &prompt).expect("parse");
        assert_eq!(dispositions.len(), 2);
        for disposition in dispositions {
            let QaLevelDisposition::Generated(pair) = disposition else {
                panic!("supported fixture level must generate QA");
            };
            assert_eq!(pair.evidence_quotes[0].chunk_ref, "chunk-1");
            assert_eq!(pair.evidence_quotes[0].source, "source.txt");
        }
    }

    /// expect: Every requested level receives one explicit terminal disposition;
    /// unsupported conceptual material is visible and never becomes an admitted QA row.
    #[test]
    fn quality_skip_is_validated_written_and_accounted() -> Result<(), Box<dyn std::error::Error>> {
        let mut prompt = prepared();
        prompt.qa_types = vec![QaType::Factual, QaType::Conceptual];
        let completion = Ok(QaCompletion {
            text: json!([
                ["factual", "What is grounded?", "The answer.", ["e0"]],
                ["conceptual", null, "conceptual_support_absent", []],
            ])
            .to_string(),
            rejection: None,
            tokens_used: 10,
            completion_tokens: Some(5),
            finish_reason: Some("stop".into()),
        });
        let mut bytes = Vec::new();
        let mut output = QaOutput::new(&mut bytes, 1);
        output.complete(&prompt, completion, "offline-model")?;
        let summary = output.finish("unused")?;
        assert_eq!(summary["prompts_succeeded"], 1);
        assert_eq!(summary["prompts_failed"], 0);
        assert_eq!(summary["qa_levels_requested"], 2);
        assert_eq!(summary["qa_rows_written"], 1);
        assert_eq!(summary["qa_levels_skipped"], 1);
        assert_eq!(
            summary["skip_reason_counts"]["conceptual_support_absent"],
            1
        );

        let rows = String::from_utf8(bytes)?
            .lines()
            .map(serde_json::from_str::<serde_json::Value>)
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(rows.len(), 2);
        assert!(rows[0].get("response").is_some());
        assert_eq!(rows[1]["status"], "skipped");
        assert_eq!(rows[1]["qa_type"], "conceptual");
        assert_eq!(rows[1]["reason"], "conceptual_support_absent");
        assert!(rows[1].get("response").is_none());
        assert_eq!(
            rows[1]["provenance"]["prompt_protocol"],
            QA_GENERATION_PROTOCOL
        );
        Ok(())
    }

    #[test]
    fn quality_skip_rejects_ambiguous_or_wrong_level_reasons() {
        let mut prompt = prepared();
        prompt.qa_types = vec![QaType::Conceptual];
        for response in [
            r#"[["conceptual",null,"unsupported",[]]]"#,
            r#"[["conceptual",null,"factual_support_absent",[]]]"#,
            r#"[["conceptual",null,"conceptual_support_absent",["e0"]]]"#,
        ] {
            assert!(parse_prepared_qa_response(response, &prompt).is_err());
        }

        prompt.qa_types = vec![QaType::Factual, QaType::Conceptual];
        let mixed_global_skip = json!([
            ["factual", "What is grounded?", "The answer.", ["e0"]],
            ["conceptual", null, "contaminated_or_garbled", []],
        ])
        .to_string();
        assert!(parse_prepared_qa_response(&mixed_global_skip, &prompt).is_err());
    }
}
