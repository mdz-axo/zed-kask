//! Int8 vec0 quantization contract (`int8[$DIM]` sqlite-vec columns).
//!
//! Writes, queries, and byte-equality checks quantize through
//! `vec_quantize_int8(v, 'unit')` (sqlite-vec's single quantization authority);
//! reads decode the 1-byte-per-dimension blob through its affine inverse.
//! Legacy float32 tables are converted by [`migrate_vec0_to_int8`], which
//! holds the exclusive maintenance lease and reads inside the rebuilding
//! transaction.

use crate::embeddings::EmbeddingError;

/// Outcome of a `vec_embeddings` element-type migration.
#[derive(Debug)]
pub struct Vec0MigrationOutcome {
    pub status: &'static str,
    pub dim: usize,
    pub rows: usize,
}

/// Failure modes of the legacy float32 → int8 `vec_embeddings` migration.
#[derive(Debug, thiserror::Error)]
pub enum Vec0MigrationError {
    #[error("database not found: {0}")]
    NotFound(String),
    #[error("acquire exclusive maintenance lease: {0}")]
    Lease(String),
    #[error("open failed: {0}")]
    Open(String),
    #[error("pool failed: {0}")]
    Pool(String),
    #[error("pool get: {0}")]
    PoolGet(String),
    #[error("begin tx: {0}")]
    Begin(String),
    #[error("read vec_embeddings DDL: {0}")]
    ReadDdl(String),
    #[error("count rows: {0}")]
    Count(String),
    #[error("query float32 rows: {0}")]
    QueryRows(String),
    #[error("read row: {0}")]
    ReadRow(String),
    #[error("cannot infer non-zero vector dimension")]
    ZeroDimension,
    #[error("vec_embeddings declares {declared} dimensions but rows carry {actual}")]
    DimensionMismatch { declared: usize, actual: usize },
    #[error("rowid {rowid} has {actual} bytes, expected {expected} (float32[{dim}])")]
    ByteLength {
        rowid: i64,
        actual: usize,
        expected: usize,
        dim: usize,
    },
    #[error("drop old vec_embeddings: {0}")]
    Drop(String),
    #[error("create int8 vec_embeddings: {0}")]
    Create(String),
    #[error("prepare insert: {0}")]
    PrepareInsert(String),
    #[error("insert rowid {rowid}: {detail}")]
    Insert { rowid: i64, detail: String },
    #[error("commit tx: {0}")]
    Commit(String),
    #[error("vacuum failed: {0}")]
    Vacuum(String),
    #[error("verify count: {0}")]
    VerifyCount(String),
    #[error("row count mismatch after migration: before={before} after={after}")]
    RowCountMismatch { before: usize, after: i64 },
}

/// Migrate a legacy float32 `vec_embeddings` table to the current
/// `int8[$DIM]` schema in place, preserving rowids.
///
/// The exclusive maintenance lease is held for the whole operation, and
/// the legacy rows are read inside the same `BEGIN IMMEDIATE` transaction
/// that drops and rebuilds the table — a concurrent writer cannot commit a
/// vector between the read and the rebuild.
pub fn migrate_vec0_to_int8(
    path: &str,
    passphrase: &str,
) -> Result<Vec0MigrationOutcome, Vec0MigrationError> {
    if !std::path::Path::new(path).is_file() {
        return Err(Vec0MigrationError::NotFound(path.to_string()));
    }
    let quiesced = crate::core::connection::QuiescedDatabase::acquire(path)
        .map_err(|error| Vec0MigrationError::Lease(error.to_string()))?;
    let database = quiesced
        .open(passphrase)
        .map_err(|error| Vec0MigrationError::Open(error.to_string()))?;
    let pool = database
        .sqlite_pool()
        .map_err(|error| Vec0MigrationError::Pool(error.to_string()))?;
    let mut connection = pool
        .get()
        .map_err(|error| Vec0MigrationError::PoolGet(error.to_string()))?;
    migrate_vec0_connection(&mut connection)
}

/// The checked migration body. The caller must hold the exclusive
/// maintenance lease; the read and the rebuild share one IMMEDIATE
/// transaction.
pub(crate) fn migrate_vec0_connection(
    connection: &mut rusqlite::Connection,
) -> Result<Vec0MigrationOutcome, Vec0MigrationError> {
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| Vec0MigrationError::Begin(error.to_string()))?;

    let create_sql: String = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'vec_embeddings'",
            [],
            |row| row.get(0),
        )
        .map_err(|error| Vec0MigrationError::ReadDdl(error.to_string()))?;

    if create_sql.contains("int8[") {
        let rows: i64 = tx
            .query_row("SELECT COUNT(*) FROM vec_embeddings", [], |row| row.get(0))
            .map_err(|error| Vec0MigrationError::Count(error.to_string()))?;
        return Ok(Vec0MigrationOutcome {
            status: "already_int8",
            dim: crate::embedding_dim(),
            rows: rows as usize,
        });
    }

    // Read all legacy float32 (rowid, embedding) pairs inside the same
    // IMMEDIATE transaction that replaces the table.
    let pairs: Vec<(i64, Vec<u8>)> = {
        let mut stmt = tx
            .prepare("SELECT rowid, embedding FROM vec_embeddings ORDER BY rowid")
            .map_err(|error| Vec0MigrationError::QueryRows(error.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|error| Vec0MigrationError::QueryRows(error.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|error| Vec0MigrationError::ReadRow(error.to_string()))?);
        }
        out
    };

    let declared_dim = declared_vector_dim(&create_sql);
    let dim = pairs
        .first()
        .map(|(_, blob)| blob.len() / 4)
        .or(declared_dim)
        .unwrap_or_else(crate::embedding_dim);
    if dim == 0 {
        return Err(Vec0MigrationError::ZeroDimension);
    }
    if let Some(declared) = declared_dim {
        if declared != dim {
            return Err(Vec0MigrationError::DimensionMismatch {
                declared,
                actual: dim,
            });
        }
    }

    let expected_bytes = dim * 4;
    for (rowid, blob) in &pairs {
        if blob.len() != expected_bytes {
            return Err(Vec0MigrationError::ByteLength {
                rowid: *rowid,
                actual: blob.len(),
                expected: expected_bytes,
                dim,
            });
        }
    }

    let create_int8 = format!(
        "CREATE VIRTUAL TABLE vec_embeddings USING vec0(\
         embedding int8[{dim}] distance_metric=cosine)"
    );

    tx.execute("DROP TABLE vec_embeddings", [])
        .map_err(|error| Vec0MigrationError::Drop(error.to_string()))?;
    tx.execute(&create_int8, [])
        .map_err(|error| Vec0MigrationError::Create(error.to_string()))?;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO vec_embeddings (rowid, embedding) \
                 VALUES (?1, vec_quantize_int8(?2, 'unit'))",
            )
            .map_err(|error| Vec0MigrationError::PrepareInsert(error.to_string()))?;
        for (rowid, blob) in &pairs {
            insert
                .execute(rusqlite::params![rowid, blob])
                .map_err(|error| Vec0MigrationError::Insert {
                    rowid: *rowid,
                    detail: error.to_string(),
                })?;
        }
    }
    tx.commit()
        .map_err(|error| Vec0MigrationError::Commit(error.to_string()))?;

    connection
        .execute_batch("VACUUM;")
        .map_err(|error| Vec0MigrationError::Vacuum(error.to_string()))?;

    let after_rows: i64 = connection
        .query_row("SELECT COUNT(*) FROM vec_embeddings", [], |row| row.get(0))
        .map_err(|error| Vec0MigrationError::VerifyCount(error.to_string()))?;
    if after_rows as usize != pairs.len() {
        return Err(Vec0MigrationError::RowCountMismatch {
            before: pairs.len(),
            after: after_rows,
        });
    }

    Ok(Vec0MigrationOutcome {
        status: "migrated_to_int8",
        dim,
        rows: pairs.len(),
    })
}

/// Parse the vector width from a vec0 DDL declaration (`float[1024]`,
/// `int8[1024]`). Returns None when no bracketed width is present.
fn declared_vector_dim(create_sql: &str) -> Option<usize> {
    let start = create_sql.find('[')?;
    let end = create_sql[start + 1..].find(']')? + start + 1;
    create_sql[start + 1..end].trim().parse().ok()
}

/// Decode a stored int8 `embedding` blob to f32 vectors.
///
/// The inverse of `vec_quantize_int8(v, 'unit')`:
/// `v̂ = (q + 128) * 2/255 − 1`, exact to one quantum per component.
pub fn decode_int8_blob(blob: &[u8], dim: usize) -> Result<Vec<f32>, EmbeddingError> {
    if blob.len() != dim {
        return Err(EmbeddingError::DimensionMismatch {
            expected: dim,
            actual: blob.len(),
        });
    }
    const STEP: f32 = 2.0 / 255.0;
    Ok(blob
        .iter()
        .map(|&byte| (byte as i8 as f32 + 128.0) * STEP - 1.0)
        .collect())
}
