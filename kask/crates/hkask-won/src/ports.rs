//! Ports for the effects the pure core must not perform itself.
//!
//! Adapters implement these traits: the Nostr client supplies artifact
//! retrieval, and the wallet supplies chain state. The core verifies against
//! the supplied snapshot and never opens a socket or a file.

use bitcoin::{OutPoint, TxOut};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ArtifactError {
    #[error("artifact not found: {0}")]
    NotFound(String),
    #[error("unsupported URI scheme: {0}")]
    UnsupportedScheme(String),
    #[error("artifact retrieval failed: {0}")]
    Retrieval(String),
}

/// Retrieves referenced bytes by URI. Implementations may support `https`,
/// `file`, or deployment-specific schemes; an unsupported scheme is a
/// retrieval failure, never a silent fallback.
pub trait ArtifactStore {
    fn fetch(&self, uri: &str) -> Result<Vec<u8>, ArtifactError>;
}

/// The chain facts settlement verification needs. Implementations may use a
/// local node, an indexer, or a synthetic test fixture.
pub trait ChainState {
    fn utxo(&self, outpoint: &OutPoint) -> Option<TxOut>;
    fn median_time_past(&self) -> u32;
}
