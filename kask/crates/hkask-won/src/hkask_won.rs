#![forbid(unsafe_code)]
//! WoN — Work on Nostr.
//!
//! Pure protocol codec for the ratified micro-NIP: a countersigned Condition
//! of Work, an Offer, a funded Commit, a git-nostr Submission, a Rubric Result,
//! and an Escalation. Settlement verification enforces the exact
//! `2-of-3-presigned-v1` payout rows without holding keys or performing I/O.
//!
//! The crate holds no secret keys and performs no network or filesystem I/O.
//! Retrieval and chain facts enter through [`ArtifactStore`] and [`ChainState`];
//! signing, transport, and approval live in adapters.

mod codec;
mod commitment;
mod error;
mod ports;
mod schema;
mod settlement;
mod types;
mod validate;

pub use codec::{
    decode_event, decode_event_json, encode_commit, encode_condition, encode_escalation,
    encode_offer, encode_rubric_result, encode_submission,
};
pub use commitment::{
    CommitmentEvent, CommitmentState, PinnedSource, VerifiedCommitment, WorkChainEvents,
    resolve_ciphertext_document, verify_commitment, verify_countersignatures, verify_work_chain,
};
pub use error::WonError;
pub use ports::{ArtifactError, ArtifactStore, ChainState};
pub use schema::{
    ARCHIVAL_BUNDLE, COMMIT, CONDITION, ESCALATION, OFFER, PRESIGNED_TX_SET, RUBRIC_RESULT,
    SUBMISSION,
};
pub use settlement::{SettlementRequest, SettlementRow, verify_presigned_set, verify_settlement};
pub use types::*;
