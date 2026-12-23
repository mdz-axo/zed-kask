//! Corpus pipeline types — shared between MCP server (hkask-mcp-corpus)
//! and pipeline tools.
//!
//! Single source of truth for the TaggedChunk type that flows through the
//! pipeline: tag → build-prompts / ingest-qa. Consolidation tools are retired;
//! consolidated_from is pass-through provenance only.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Reserved centroid and rule refs are derived artifacts, never source passages.
/// Retrieval and centroid selection share this boundary so derived vectors cannot
/// become their own source context.
pub fn is_corpus_passage_ref(entity_ref: &str) -> bool {
    !entity_ref.is_empty() && !entity_ref.ends_with(":centroid") && !entity_ref.contains(":rule:")
}

/// The originating search provider for search-derived content, recorded at
/// ingestion (origin sidecars) and carried on chunk rows, tagged chunks,
/// and QA h_mem values through the pipeline.
/// Brave Search results carry `"brave"` — its API ToS clause xiii bans using
/// Search Results to train AI models, so Brave-derived content is excluded
/// from every QA/training-bound path (prompt building, ingestion, dataset
/// assembly).
pub const ORIGIN_PROVIDER_FIELD: &str = "origin_provider";

/// Brave Search's provider id (the research server's `SearchResultOutput`
/// `providers` kind and the corpus provenance vocabulary's value).
pub const BRAVE_ORIGIN: &str = "brave";

/// Whether an originating-provider value is Brave (case-insensitive).
pub fn is_brave_origin(provider: &str) -> bool {
    provider.trim().eq_ignore_ascii_case(BRAVE_ORIGIN)
}

/// Half-open word and UTF-8 byte offsets into the normalized canonical source.
///
/// The source is `normalize_chunk_words` output under the same policy; these
/// are not offsets into the raw document or its original whitespace.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SourceSpan {
    pub start_word: usize,
    pub end_word: usize,
    pub start_byte: usize,
    pub end_byte: usize,
}

impl SourceSpan {
    /// Whether the span's lengths are consistent with this exact chunk text.
    #[must_use]
    pub fn matches_chunk(&self, text: &str) -> bool {
        self.start_word < self.end_word
            && self.start_byte < self.end_byte
            && self.end_word - self.start_word == text.split_whitespace().count()
            && self.end_byte - self.start_byte == text.len()
    }
}

/// A source-attributed, exact quotation. This records a citation, not a verdict
/// about the semantic support of the generated answer (PROV-O / Dublin Core).
#[derive(Debug, Clone, Deserialize, Serialize, schemars::JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QaEvidence {
    pub chunk_ref: String,
    pub source: String,
    pub quote: String,
}

impl QaEvidence {
    pub fn is_complete(&self) -> bool {
        [&self.chunk_ref, &self.source, &self.quote]
            .iter()
            .all(|value| !value.trim().is_empty())
    }
}

/// Portable, deterministic prompt identity, independent of input partition and
/// iteration order. Length framing prevents delimiter collisions; UUIDv5 is
/// already the shared types crate's deterministic identity primitive.
pub fn qa_prompt_id(source: &str, chunk_ref: &str, qa_type: &str, ordinal: usize) -> String {
    let name = format!(
        "corpus-qa:{}:{source}{}:{chunk_ref}{}:{qa_type}:{ordinal}",
        source.len(),
        chunk_ref.len(),
        qa_type.len()
    );
    format!(
        "qa-{}",
        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, name.as_bytes())
    )
}

/// Expertise level supported by the corpus pipeline.
/// Closed enum. Serialization is lowercase to match the JSONL format
/// produced by the shared passage-tagging wire contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpertiseLevel {
    Practitioner,
    #[default]
    Analyst,
    Researcher,
}

impl ExpertiseLevel {
    /// Return the lowercase string form used in JSONL and template variables.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Practitioner => "practitioner",
            Self::Analyst => "analyst",
            Self::Researcher => "researcher",
        }
    }

    /// Construct from a numeric rank (inverse of `rank`).
    pub fn from_rank(rank: u8) -> Self {
        match rank {
            3 => Self::Researcher,
            1 => Self::Practitioner,
            _ => Self::Analyst,
        }
    }
}

impl std::fmt::Display for ExpertiseLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ExpertiseLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "practitioner" => Ok(Self::Practitioner),
            "analyst" => Ok(Self::Analyst),
            "researcher" => Ok(Self::Researcher),
            other => Err(format!(
                "unknown expertise level `{other}` (expected practitioner, analyst, or researcher)"
            )),
        }
    }
}

/// Cheaply-computed stylometric signals for a passage.
///
/// All fields are derived from simple text analysis — no model inference.

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct MethodSignals {
    /// Ratio of coordinating conjunctions (and, but, or) to total
    /// conjunctions. High = paratactic (Hemingway). Low = hypotactic (Wilde).
    pub parataxis_ratio: f32,

    /// Approximate adjective count per 100 words. Uses suffix heuristics
    /// (-y, -ous, -ful, -less, -ive, -able, -al, -ent, -ic, -ish).
    pub adjective_density: f32,

    /// Words ending in -ly per 100 words (filtered for common false
    /// positives like "only", "early", "family").
    pub adverb_density: f32,

    /// Ratio of "was/were `<verb>ed`" patterns to total verbs.
    pub passive_voice_ratio: f32,

    /// Words inside double-quote characters divided by total words.
    pub dialogue_ratio: f32,

    /// Standard deviation of sentence lengths within the passage.
    pub sentence_length_variance: f32,

    /// Hedge words ("perhaps", "maybe", "seemed", "almost", "rather",
    /// "quite") per 100 words. Indicates qualification/uncertainty.
    pub hedge_density: f32,

    /// Intensifiers ("very", "really", "absolutely", "extremely",
    /// "utterly", "completely") per 100 words.
    pub intensifier_density: f32,

    /// Tangible/concrete nouns ÷ abstract nouns (rough suffix heuristic).
    /// High = sensory, concrete. Low = abstract, conceptual.
    pub concrete_noun_ratio: f32,

    /// Sensory words (sight, sound, touch, taste, smell) per 100 words.
    pub sensory_word_ratio: f32,

    /// Total word count of the passage.
    pub word_count: usize,

    /// Number of sentences in the passage.
    pub sentence_count: usize,

    /// Average sentence length (words/sentences).
    pub avg_sentence_length: f32,

    // ── Academic-specific signals ───────────────────────────────────────
    /// Citation count per 1000 words. Detects patterns like "(Author, Year)"
    /// and ``[1]``, ``[2,3]`` reference markers.
    pub citation_density: f32,
    /// Ratio of formal notation (math, code, LaTeX) characters to total
    /// characters. High in quantitative/CS papers, low in humanities.
    pub formalism_ratio: f32,
    /// Domain-specific terminology per 100 words. Detects multi-syllable
    /// words with Greek/Latin roots, acronyms, and technical compounds.
    pub technical_term_density: f32,
}

/// Dublin Core + PKO provenance and computed method metadata for a chunk.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ChunkOntology {
    /// Dublin Core type from tagging, or "bibo:Document" for consolidated chunks.
    pub dc_type: String,
    /// Dublin Core subject — the concepts as ontology terms.
    pub dc_subject: Vec<String>,
    /// Dublin Core source — the original source file.
    pub dc_source: String,
    /// PKO provenance — wasExtractedFrom the original chunk refs.
    pub pko_extracted_from: Vec<String>,
    /// Deterministic method metrics; absent on legacy, untagged records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method_signals: Option<MethodSignals>,
}

/// Evidence that a chunk's tags came from a validated, identity-correlated response.
/// This field is required on disk: records without status must be retagged, not
/// silently promoted to classified. Synthesized text has not itself been tagged.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ClassificationOutcome {
    Classified {
        /// Required clean-break protocol stamp. Pre-canonical classifier
        /// records lack this field and are rejected during deserialization.
        ontology_protocol: String,
    },
    Failed {
        reason: String,
    },
    #[default]
    Unverified,
}

/// A chunk annotated with published ontology tags and preserved candidate terms.
///
/// This is the canonical type that flows through the entire corpus pipeline.
/// The MCP server (hkask-mcp-corpus) uses this struct — no local duplicates.
///
/// Design: model-extracted semantics with deterministic ontology authority.
/// - Dublin Core is structural.
/// - The model supplies raw `candidate_terms`, never namespaces or URIs.
/// - The shared bridge resolver derives `ontology_tags` and `concepts`.
/// - Classified records carry the current protocol stamp and reconcile before
///   downstream embedding, assertions, or QA.
///
/// Pipeline flow:
///   tag-chunks → writes TaggedChunk to JSONL
///   build-prompts → reads TaggedChunk, generates QA prompts
///   ingest-qa → reads TaggedChunk metadata for sidecar annotations
/// Consolidation tools are retired; consolidated_from is pass-through only.
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct TaggedChunk {
    /// Unique entity reference (e.g., "corpus:researcher:Damodaran-ROIC_pdf_txt:119").
    pub entity_ref: String,
    /// Required terminal tagging outcome; fallback annotations are never classified.
    pub classification: ClassificationOutcome,
    /// Source file name (e.g., "Damodaran-ROIC.pdf.txt").
    pub source: String,
    /// The chunk text content.
    pub text: String,
    /// Word count from the original chunking phase.
    ///
    /// Populated by the corpus pipeline (`hkask-mcp-corpus`) during extraction
    /// and persisted as part of the corpus schema. Available for quality
    /// metrics and display; not consumed by the current retrieval path.
    #[serde(default)]
    pub word_count: usize,

    /// Optional half-open offsets into the normalized canonical source.
    /// Legacy rows without this field deserialize as None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<SourceSpan>,

    /// Originating search provider for search-derived content (see
    /// [`ORIGIN_PROVIDER_FIELD`]). Recorded at ingestion from the cache
    /// provenance sidecar; `None` for non-search-derived sources. Brave
    /// values exclude the chunk from QA/training-bound paths (Brave API ToS
    /// clause xiii bans training AI models on Search Results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_provider: Option<String>,

    // ── Structural tags (always present) ─────────────────────────────────
    /// Dublin Core BIBO type (e.g., "bibo:Book", "bibo:Article").
    #[serde(default)]
    pub dc_type: String,

    /// Dublin Core subject keywords — general topic classification.
    #[serde(default)]
    pub dc_subject: Vec<String>,

    /// Expertise level supported by the passage.
    ///
    /// Stored as `ExpertiseLevel` so persisted values are typed. Classifier
    /// output is checked strictly before this value is constructed.
    #[serde(default)]
    pub expertise_level: ExpertiseLevel,

    // ── Canonical ontology terms ─────────────────────────────────────────
    /// Raw descriptive terms extracted by the classifier. This required field
    /// preserves terms when no published or derived resolution exists.
    /// The model never assigns these terms to namespaces.
    pub candidate_terms: Vec<String>,

    /// Published ontology concepts keyed by the namespace selected by
    /// `hkask_bridge_ontology::term_resolution::canonicalize_terms`.
    /// Classifier output never populates this map directly.
    pub ontology_tags: HashMap<String, Vec<String>>,

    /// Resolver-derived union of `ontology_tags`, used by salience and
    /// retrieval. Writers must obtain it from the shared canonicalizer.
    pub concepts: Vec<String>,

    // ── Computed scores ──────────────────────────────────────────────────
    /// Graph-centrality salience score [0.0, 1.0].
    #[serde(default)]
    pub salience: f32,

    // ── Pass-through provenance ──────────────────────────────────────────
    /// Original chunk refs preserved from earlier consolidation (pko:wasExtractedFrom).
    /// Empty for pass-through (singleton) chunks; no consolidation tool is active.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consolidated_from: Vec<String>,

    /// Dublin Core + PKO metadata and method signals from tagging/pass-through provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ontology: Option<ChunkOntology>,
}

impl TaggedChunk {
    /// Whether this record was classified by the current published-ontology
    /// protocol and its stored derived fields still reconcile exactly.
    pub fn has_current_canonical_terms(&self) -> bool {
        let current_protocol = matches!(
            &self.classification,
            ClassificationOutcome::Classified { ontology_protocol }
                if ontology_protocol
                    == hkask_bridge_ontology::term_resolution::TERM_RESOLUTION_PROTOCOL
        );
        if !current_protocol {
            return false;
        }
        let canonical =
            hkask_bridge_ontology::term_resolution::canonicalize_terms(&self.candidate_terms);
        canonical.candidate_terms == self.candidate_terms
            && canonical.ontology_tags == self.ontology_tags
            && canonical.concepts == self.concepts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tagged_chunk_source_span_round_trips_and_legacy_stays_unspanned() {
        let mut populated = serde_json::to_value(TaggedChunk::default()).expect("populated row");
        populated["source_span"] = json!({
            "start_word": 2,
            "end_word": 5,
            "start_byte": 7,
            "end_byte": 20
        });
        let tagged: TaggedChunk =
            serde_json::from_value(populated.clone()).expect("populated source_span");
        assert_eq!(
            serde_json::to_value(tagged).expect("populated round trip"),
            populated
        );

        let legacy_json = serde_json::to_value(TaggedChunk::default()).expect("legacy row");
        let legacy: TaggedChunk = serde_json::from_value(legacy_json).expect("legacy row");
        let serialized = serde_json::to_value(legacy).expect("legacy serialization");
        assert!(
            !serialized
                .as_object()
                .expect("serialized object")
                .contains_key("source_span"),
            "legacy input must not gain provenance: {serialized}"
        );
    }
}
