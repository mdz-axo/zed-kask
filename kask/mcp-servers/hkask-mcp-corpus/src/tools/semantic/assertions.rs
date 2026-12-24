//! Assertion extraction helpers — ontology namespace and confidence guards.
//!
//! Used by `corpus_extract_assertions` in `semantic.rs`.

use hkask_bridge_ontology::golem;
use hkask_memory::text_chunking::SourceSpan;
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EvidenceStatus {
    Verified,
    Unsupported,
    Ambiguous,
    Unknown,
}

impl EvidenceStatus {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Verified => 0,
            Self::Unsupported => 1,
            Self::Ambiguous => 2,
            Self::Unknown => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
struct ByteSpan {
    start_byte: usize,
    end_byte: usize,
}

#[derive(Debug, Clone, Serialize)]
struct MentionEvidence {
    status: EvidenceStatus,
    match_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    chunk_byte_span: Option<ByteSpan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_byte_span: Option<ByteSpan>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AssertionEvidence {
    pub(crate) status: EvidenceStatus,
    verification_scope: &'static str,
    subject: MentionEvidence,
    object: MentionEvidence,
    #[serde(skip_serializing_if = "Option::is_none")]
    chunk_source_span: Option<SourceSpan>,
}

fn validate_mention(
    mention: &str,
    chunk_text: &str,
    source_span: Option<SourceSpan>,
) -> MentionEvidence {
    let mut match_count = 0usize;
    let mut first_match = None;
    if !mention.is_empty() {
        for (start, window) in chunk_text.as_bytes().windows(mention.len()).enumerate() {
            if window == mention.as_bytes() {
                match_count = match_count.saturating_add(1);
                if first_match.is_none() {
                    first_match = Some(start);
                }
            }
        }
    }
    let chunk_byte_span = if match_count == 1 {
        first_match.map(|start| ByteSpan {
            start_byte: start,
            end_byte: start + mention.len(),
        })
    } else {
        None
    };
    let source_byte_span = match (chunk_byte_span, source_span) {
        (Some(local), Some(source)) if source.matches_chunk(chunk_text) => source
            .start_byte
            .checked_add(local.start_byte)
            .zip(source.start_byte.checked_add(local.end_byte))
            .map(|(start_byte, end_byte)| ByteSpan {
                start_byte,
                end_byte,
            }),
        _ => None,
    };
    let status = match match_count {
        0 => EvidenceStatus::Unsupported,
        1 if source_byte_span.is_some() => EvidenceStatus::Verified,
        1 => EvidenceStatus::Unknown,
        _ => EvidenceStatus::Ambiguous,
    };
    MentionEvidence {
        status,
        match_count,
        chunk_byte_span,
        source_byte_span,
    }
}

pub(crate) fn assertion_evidence(
    subject: &str,
    object: &serde_json::Value,
    chunk_text: &str,
    source_span: Option<SourceSpan>,
) -> AssertionEvidence {
    let subject = validate_mention(
        subject.strip_prefix("doc:").unwrap_or(subject),
        chunk_text,
        source_span,
    );
    let object = match object {
        serde_json::Value::String(mention) => validate_mention(mention, chunk_text, source_span),
        _ => MentionEvidence {
            status: EvidenceStatus::Unknown,
            match_count: 0,
            chunk_byte_span: None,
            source_byte_span: None,
        },
    };
    let status = match (subject.status, object.status) {
        (EvidenceStatus::Unsupported, _) | (_, EvidenceStatus::Unsupported) => {
            EvidenceStatus::Unsupported
        }
        (EvidenceStatus::Ambiguous, _) | (_, EvidenceStatus::Ambiguous) => {
            EvidenceStatus::Ambiguous
        }
        (EvidenceStatus::Unknown, _) | (_, EvidenceStatus::Unknown) => EvidenceStatus::Unknown,
        _ => EvidenceStatus::Verified,
    };
    AssertionEvidence {
        status,
        verification_scope: "exact_match_and_supplied_span_consistency",
        subject,
        object,
        chunk_source_span: source_span,
    }
}

/// Map an abstract-namespace predicate prefix to the chunk-tag namespace
/// key it must have been tagged with to bypass the subject/object-in-text
/// check. GOLEM-family prefixes (`gc:`, `crm:`, `lrmoo:` — GOLEM
/// reuses CIDOC-CRM and LRMoo terms) map to the
/// `"golem"` tag key produced by deterministic ontology resolution. Returns `None` for
/// non-abstract namespaces (schema, rdf, dcterms, ...), which never bypass.
pub(crate) fn abstract_namespace_tag_key(pred_ns: &str) -> Option<&'static str> {
    if let Some(family) = golem::tag_family(pred_ns) {
        return Some(family);
    }
    match pred_ns {
        "sepio" => Some("sepio"),
        "pko" => Some("pko"),
        "epistemic" => Some("epistemic"),
        "other" => Some("other"),
        _ => None,
    }
}

/// Hallucination guard for LLM-extracted assertions.
///
/// Returns the confidence to store for an assertion: the LLM-reported confidence,
/// or 0.5 (capped) when the assertion fails verification. Verification:
///
/// - Abstract-namespace predicates (GOLEM family — `gc`/`crm`/`lrmoo`,
///   plus `sepio`/`pko`/`epistemic`/`other`) bypass the
///   subject/object-in-text check ONLY if the predicate's tag family was
///   actually tagged for this chunk. Without that cross-check, the LLM could
///   emit any `gc:`/`SEPIO:` predicate to bypass the guard for chunks where
///   that ontology was never detected — admitting hallucinated assertions
///   at full LLM-reported confidence (the M4 fix).
/// - All other assertions: subject and nonblank string objects must appear in the chunk
///   text, or confidence is capped at 0.5 (not 0.3 — too aggressive).
///   Non-string structured literals retain their existing confidence semantics.
pub(crate) fn assertion_confidence(
    subject: &str,
    predicate: &str,
    object: &serde_json::Value,
    raw_confidence: f64,
    chunk_text: &str,
    chunk_namespaces: &std::collections::HashSet<String>,
) -> f64 {
    if matches!(object, serde_json::Value::String(s) if s.trim().is_empty()) && raw_confidence > 0.5
    {
        return 0.5;
    }
    let pred_ns = predicate.split(':').next().unwrap_or("").to_lowercase();
    let tag_key = abstract_namespace_tag_key(&pred_ns);
    let namespace_tagged = match tag_key {
        Some(key) => !chunk_namespaces.is_empty() && chunk_namespaces.contains(key),
        None => false,
    };
    if tag_key.is_some() && namespace_tagged {
        return raw_confidence;
    }

    let text_lower = chunk_text.to_lowercase();
    let subj_clean = subject
        .strip_prefix("doc:")
        .unwrap_or(subject)
        .to_lowercase();
    let subj_in_text = !subj_clean.is_empty() && text_lower.contains(&subj_clean);
    let obj_str = match object {
        serde_json::Value::String(s) => s.to_lowercase(),
        _ => String::new(),
    };
    let obj_in_text = obj_str.is_empty() || text_lower.contains(&obj_str);
    if (!subj_in_text || !obj_in_text) && raw_confidence > 0.5 {
        0.5
    } else {
        raw_confidence
    }
}
