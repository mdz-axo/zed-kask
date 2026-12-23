//! Dublin Core + BIBO + CiTO vocabulary — the state (entity) axis.
//!
//! Canonical URI constants and mapping helpers for bibliographic metadata,
//! resource typing, and citation relationships. This is the universal "what
//! is this" axis of the dual-axis framework (P5.4): every artifact carries a
//! state identity drawn from this vocabulary.
//!
//! Scope note (operator ruling 2026-09-10): this module is canonical for
//! ARTIFACT STATE TYPING — what a tool output or stored artifact IS
//! (`dcmitype:Dataset`, `dcmitype:Text`, `bibo:Report`, ...), the explicit
//! artifact-axis mappings in `axis.rs`, and the per-tool anchors of the MCP
//! tagging pattern. Term resolution is separate: published DC/BIBO/CiTO senses
//! are available on the `state_axis` rung when no higher-priority sense matches.
//! Artifact selection never fabricates a term resolution.
//!
//! Reference: <https://www.dublincore.org/specifications/dublin-core/dcmi-terms/>
//! DCMI Type Vocabulary: <https://www.dublincore.org/specifications/dublin-core/dcmi-terms/#section-7>
//!   (type classes live in the `dcmitype:` namespace, `http://purl.org/dc/dcmitype/`)
//! BIBO: <http://purl.org/ontology/bibo/> (v1.3)
//! CiTO: <http://purl.org/spar/cito> (v2.8.2)
//!
//! The full DCMI Metadata Terms (terms, type vocabulary, elements, abstract
//! model), BIBO and CiTO are loaded from `sources/` and resolved through
//! `published` (on the `state_axis` rung, after SUMO and schema.org). This
//! module names only the concepts hKask code emits; `all_terms_are_official`
//! fails the build unless each is published.

/// A Dublin Core / BIBO / CiTO concept URI.
pub type DcConcept = &'static str;

// ── Dublin Core Terms ────────────────────────────────────────────────────

pub const TITLE: DcConcept = "dcterms:title";
pub const CREATOR: DcConcept = "dcterms:creator";
pub const CONTRIBUTOR: DcConcept = "dcterms:contributor";
pub const PUBLISHER: DcConcept = "dcterms:publisher";
pub const DATE: DcConcept = "dcterms:date";
pub const CREATED: DcConcept = "dcterms:created";
pub const MODIFIED: DcConcept = "dcterms:modified";
pub const ISSUED: DcConcept = "dcterms:issued";
pub const DESCRIPTION: DcConcept = "dcterms:description";
pub const FORMAT: DcConcept = "dcterms:format";
pub const IDENTIFIER: DcConcept = "dcterms:identifier";
pub const SOURCE: DcConcept = "dcterms:source";
pub const LANGUAGE: DcConcept = "dcterms:language";
pub const RIGHTS: DcConcept = "dcterms:rights";
pub const SUBJECT: DcConcept = "dcterms:subject";
pub const TYPE: DcConcept = "dcterms:type";
pub const SPATIAL: DcConcept = "dcterms:spatial";
pub const TEMPORAL: DcConcept = "dcterms:temporal";
pub const PROVENANCE: DcConcept = "dcterms:provenance";
pub const REFERENCES: DcConcept = "dcterms:references";

// ── Dublin Core Type Vocabulary (`dcmitype:` namespace) ───────────────────

pub const STILL_IMAGE: DcConcept = "dcmitype:StillImage";
pub const MOVING_IMAGE: DcConcept = "dcmitype:MovingImage";
pub const SOUND: DcConcept = "dcmitype:Sound";
pub const TEXT: DcConcept = "dcmitype:Text";
pub const IMAGE: DcConcept = "dcmitype:Image";
pub const DATASET: DcConcept = "dcmitype:Dataset";
pub const SOFTWARE: DcConcept = "dcmitype:Software";
pub const COLLECTION: DcConcept = "dcmitype:Collection";
pub const BIBLIOGRAPHIC_RESOURCE: DcConcept = "dcterms:BibliographicResource";

// ── BIBO (Bibliographic Ontology) ─────────────────────────────────────────

pub const ARTICLE: DcConcept = "bibo:Article";
pub const ACADEMIC_ARTICLE: DcConcept = "bibo:AcademicArticle";
pub const JOURNAL: DcConcept = "bibo:Journal";
pub const BOOK: DcConcept = "bibo:Book";
pub const BOOK_SECTION: DcConcept = "bibo:BookSection";
pub const THESIS: DcConcept = "bibo:Thesis";
pub const WEBPAGE: DcConcept = "bibo:Webpage";
pub const DOCUMENT: DcConcept = "bibo:Document";
pub const NOTE: DcConcept = "bibo:Note";
pub const PROCEEDINGS: DcConcept = "bibo:Proceedings";
pub const REPORT: DcConcept = "bibo:Report";
pub const MANUSCRIPT: DcConcept = "bibo:Manuscript";

// ── CiTO (Citation Typing Ontology) ───────────────────────────────────────

pub const CITES: DcConcept = "cito:cites";
pub const IS_CITED_BY: DcConcept = "cito:isCitedBy";
pub const SUPPORTS: DcConcept = "cito:supports";
pub const REFUTES: DcConcept = "cito:refutes";
pub const DISCUSSES: DcConcept = "cito:discusses";
pub const REVIEWS: DcConcept = "cito:reviews";
pub const REPLIES_TO: DcConcept = "cito:repliesTo";
pub const USES_DATA_FROM: DcConcept = "cito:usesDataFrom";
pub const CITES_AS_DATA_SOURCE: DcConcept = "cito:citesAsDataSource";
pub const CITES_AS_EVIDENCE: DcConcept = "cito:citesAsEvidence";

// ── Mapping helpers ─────────────────────────────────────────────────────────────

/// Map a MIME type to its Dublin Core type.
///
/// Office document MIME types (docx/pptx → Text, xlsx → Dataset) are included
/// so the corpus ingest path — whose supported formats are exactly
/// pdf/markdown/html/plain/docx/pptx/xlsx/csv plus the text-serialized
/// knowledge formats (Turtle, RDF/XML) — can ground every converted
/// artifact's state identity (the crate-level "every artifact carries a state
/// identity" contract).
pub fn mime_to_dc_type(mime: &str) -> Option<DcConcept> {
    match mime {
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/tiff" => Some(STILL_IMAGE),
        "video/mp4" | "video/webm" | "video/quicktime" => Some(MOVING_IMAGE),
        "audio/mpeg" | "audio/wav" | "audio/ogg" | "audio/flac" => Some(SOUND),
        "text/plain" | "text/markdown" | "text/html" | "application/pdf" => Some(TEXT),
        // Ontology serializations (Turtle, RDF/XML) are text artifacts.
        "text/turtle" | "application/rdf+xml" => Some(TEXT),
        // Word and PowerPoint documents are text artifacts.
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        | "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some(TEXT),
        // Spreadsheets are tabular data.
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some(DATASET),
        "application/json" | "text/csv" => Some(DATASET),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every URI constant in this module, by construction — the publication
    /// guard below asserts each is published in the loaded vocabularies.
    const ALL_TERMS: &[DcConcept] = &[
        TITLE,
        CREATOR,
        CONTRIBUTOR,
        PUBLISHER,
        DATE,
        CREATED,
        MODIFIED,
        ISSUED,
        DESCRIPTION,
        FORMAT,
        IDENTIFIER,
        SOURCE,
        LANGUAGE,
        RIGHTS,
        SUBJECT,
        TYPE,
        SPATIAL,
        TEMPORAL,
        PROVENANCE,
        REFERENCES,
        STILL_IMAGE,
        MOVING_IMAGE,
        SOUND,
        TEXT,
        IMAGE,
        DATASET,
        SOFTWARE,
        COLLECTION,
        BIBLIOGRAPHIC_RESOURCE,
        ARTICLE,
        ACADEMIC_ARTICLE,
        JOURNAL,
        BOOK,
        BOOK_SECTION,
        THESIS,
        WEBPAGE,
        DOCUMENT,
        NOTE,
        PROCEEDINGS,
        REPORT,
        MANUSCRIPT,
        CITES,
        IS_CITED_BY,
        SUPPORTS,
        REFUTES,
        DISCUSSES,
        REVIEWS,
        REPLIES_TO,
        USES_DATA_FROM,
        CITES_AS_DATA_SOURCE,
        CITES_AS_EVIDENCE,
    ];

    /// Fabrication guard: every term in this module is published in the
    /// loaded DCMI / BIBO / CiTO vocabularies.
    #[test]
    fn all_terms_are_official() {
        for term in ALL_TERMS {
            assert!(
                crate::published::contains(term),
                "{term} is not published in the loaded DCMI/BIBO/CiTO vocabularies"
            );
        }
        // BIBO 1.3 publishes no Preprint class (2026-08-29 verification).
        assert!(!crate::published::contains("bibo:Preprint"));
    }

    #[test]
    fn mime_to_dc_type_covers_corpus_ingest_formats() {
        // Every format `corpus_convert` supports must ground to a DC type —
        // the "every artifact carries a state identity" contract.
        assert_eq!(mime_to_dc_type("application/pdf"), Some(TEXT));
        assert_eq!(mime_to_dc_type("text/markdown"), Some(TEXT));
        assert_eq!(mime_to_dc_type("text/html"), Some(TEXT));
        assert_eq!(mime_to_dc_type("text/plain"), Some(TEXT));
        assert_eq!(mime_to_dc_type("text/turtle"), Some(TEXT));
        assert_eq!(mime_to_dc_type("application/rdf+xml"), Some(TEXT));
        assert_eq!(mime_to_dc_type("text/csv"), Some(DATASET));
        assert_eq!(
            mime_to_dc_type(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            ),
            Some(TEXT)
        );
        assert_eq!(
            mime_to_dc_type(
                "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            ),
            Some(TEXT)
        );
        assert_eq!(
            mime_to_dc_type("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
            Some(DATASET)
        );
    }

    #[test]
    fn mime_to_dc_type_maps_media_families() {
        assert_eq!(mime_to_dc_type("image/png"), Some(STILL_IMAGE));
        assert_eq!(mime_to_dc_type("video/mp4"), Some(MOVING_IMAGE));
        assert_eq!(mime_to_dc_type("audio/wav"), Some(SOUND));
        assert_eq!(mime_to_dc_type("application/x-unknown"), None);
    }
}
