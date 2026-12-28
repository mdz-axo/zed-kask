#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! hKask Types — Foundation types for the hKask tool platform
//!

pub mod agent_paths;
pub mod block_provenance;
pub mod closed_vocab;
pub mod corpus;

pub mod curator;
pub mod document;
pub(crate) mod error;
pub mod event;
pub mod hashing;

pub(crate) mod hmem_ontology;
pub mod id;
pub mod ifc;

pub mod json_extract;
pub(crate) mod kanban_status;
pub mod maybe_string;
pub mod model_names;
pub mod net_guard;
pub mod ocr_health;

pub mod regulation;
pub mod render_probe;
pub mod secret;
pub mod server_env;
pub mod similarity;
pub mod template;

pub use model_names::{canonical_embedding_model_identity, strip_provider_prefix};
pub use server_env::ServerEnv;

pub mod ports;
pub mod process_global;
pub mod time;
pub mod tool_response;
pub mod tool_schema;

#[cfg(test)]
mod property_tests;

#[cfg(feature = "sql")]
pub mod sql_impls;
pub mod visibility;

// ── Essential re-exports (used by ≥3 downstream crates) ─────────────────

pub use curator::{CurationThresholdConfig, CuratorDirective, EscalationSeverity};
pub use document::{Block, DocStructure, Page};
pub use error::{DatabaseErrorKind, DbError, InfrastructureError, McpErrorKind, NotFound};
pub use event::{RegulationRecord, RegulationSink};
// The canonical closed-vocabulary emission-noise normalizer (operator
// ruling 2026-10-13) — every closed-vocab MCP field parses through it.
pub use closed_vocab::normalize_closed_vocab;

pub use block_provenance::BlockProvenance;
pub use id::{
    BoardId, BotID, ColumnId, CommentId, EmbeddingID, EventID, GoalID, HMemId, Id, TaskId,
    TemplateID, WebID,
};
pub use ifc::{
    ArgumentProvenance, IFC_OBSERVE_LOG_SCHEMA_VERSION, IfcCallContext, IfcDecision,
    IfcEnforcementPoint, IfcObserveLogEntry, IfcObserveRecord, IngressMark, OperatorIntent,
    SensitiveSink, TaintSource, ToolOrigin, TrustLabel, TurnTaint, would_require_approval,
    would_require_approval_with_provenance,
};
pub use kanban_status::TaskStatus;
pub use regulation::LedgerHealth;

pub use template::LLMParameters;
pub use tool_schema::{
    AnyJsonValue, find_boolean_schema_positions, optional_string_enum, optional_string_enum_list,
    string_enum,
};

pub use hmem_ontology::HMemOntology;
pub use visibility::{Confidence, InferenceProvenance, META_INFERENCE_PROVENANCE, Visibility};

pub use ports::*;
