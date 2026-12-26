#![deny(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! hKask Storage — SQLite + SQLCipher storage backend
//!
//! Consolidated from hkask-storage + hkask-database + hkask-storage-core.
//! Database driver abstraction and storage core foundation are now modules
//! within this crate. Domain-specific storage modules follow.
//!
//! ## Error vocabularies (three, on purpose)
//!
//! - [`DatabaseError`] — connection/pool/lease/open failures for the
//!   SQLCipher file itself (this crate's `core::connection`). Anything that
//!   happened while *getting hold of* the database.
//! - [`hkask_types::DbError`] — query/execution failures from the
//!   [`database::driver`] seam (rusqlite errors surfaced through the driver).
//!   Re-exported by [`database::types`] for query-layer callers.
//! - `hkask_types::InfrastructureError` — the ports-layer vocabulary for
//!   inference/storage services above the driver.
//!
//! The first two do not convert losslessly (a `DbError::Constraint` has no
//! native `DatabaseError` variant). No `From` impl is provided: no call site
//! converts between them today, and a speculative conversion would only
//! disguise which vocabulary a failure belongs to. Keep new code on the
//! vocabulary of the layer it is in.

// sqlite-vec is a link-only dependency: its native `sqlite_vec0` library
// supplies the loadable extension, and `core::connection` hand-rolls the
// init FFI because the crate's own declaration has the wrong signature.
// `as _` keeps the crate (and its static library) in the link without
// importing an API this crate deliberately does not use.
use sqlite_vec as _;

pub(crate) mod core;
pub mod database;
mod maintenance_inventory;
pub mod rotation;
pub use maintenance_inventory::{
    ConfirmedInventory, DATABASE_CATALOG_ENV, DATABASE_CATALOG_RELATIVE_PATH, DatabaseInventory,
    InventoryEntry, InventoryError, configure_database_catalog, database_catalog_path,
    read_database_catalog,
};

pub use core::DatabaseDriverTrait;
pub use core::connection::{Database, DatabaseError, DatabaseRegistry, pragma_key_sql};
pub use core::pool::{
    LeasedSqliteConnection, PooledSqliteConnection, SqlitePool, SqlitePoolBuilder, SqlitePoolError,
};
pub use core::{
    embedding_dim, open_database, open_database_quiesced, open_database_with_registry,
    sanitize_path,
};
pub use database::{DatabaseDriver, SqliteDriver, WAL_PRAGMA_BATCH, init_wal_pragmas};
pub use hkask_types::time::now_rfc3339;
pub use rotation::{
    RotationError, export_database_keyed, rotate_passphrase, strip_producer_tables,
    verify_database_key,
};

pub(crate) mod embeddings;

pub(crate) mod hmem;
pub(crate) mod regulation_store;

pub use embeddings::{
    CorpusPassageBatchEntry, EmbeddingError, EmbeddingStore, PassageRow, SearchOutcome,
    SimilarityResult, StoredEmbedding,
};

pub mod vec0;
pub use vec0::{Vec0MigrationError, Vec0MigrationOutcome, decode_int8_blob, migrate_vec0_to_int8};

mod entity_ref;
pub use entity_ref::{EntityRef, is_canonical_entity_key};

pub use hkask_types::HMemId;
pub use hmem::{HMem, HMemError, HMemStore, Provenance, TxnReads};
pub use regulation_store::RegulationArchive;
