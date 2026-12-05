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

/// Migrate a legacy float32 `vec_embeddings` table to the current
/// `int8[$DIM]` schema in place, preserving rowids.
///
/// The exclusive maintenance lease is held for the whole operation, and
/// the legacy rows are read inside the same `BEGIN IMMEDIATE` transaction
/// that drops and rebuilds the table — a concurrent writer cannot commit a
/// vector between the read and the rebuild.
pub fn migrate_vec0_to_int8(path: &str, passphrase: &str) -> Result<Vec0MigrationOutcome, String> {
    if !std::path::Path::new(path).is_file() {
        return Err("not found".to_string());
    }
    let quiesced = crate::core::connection::QuiescedDatabase::acquire(path)
        .map_err(|error| format!("acquire exclusive maintenance lease: {error}"))?;
    let database = quiesced
        .open(passphrase)
        .map_err(|error| format!("open failed: {error}"))?;
    let pool = database
        .sqlite_pool()
        .map_err(|error| format!("pool failed: {error}"))?;
    let mut connection = pool.get().map_err(|error| format!("pool get: {error}"))?;
    migrate_vec0_connection(&mut connection)
}

/// The checked migration body. The caller must hold the exclusive
/// maintenance lease; the read and the rebuild share one IMMEDIATE
/// transaction.
pub(crate) fn migrate_vec0_connection(
    connection: &mut rusqlite::Connection,
) -> Result<Vec0MigrationOutcome, String> {
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| format!("begin tx: {error}"))?;

    let create_sql: String = tx
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'vec_embeddings'",
            [],
            |row| row.get(0),
        )
        .map_err(|error| format!("read vec_embeddings DDL: {error}"))?;

    if create_sql.contains("int8[") {
        let rows: i64 = tx
            .query_row("SELECT COUNT(*) FROM vec_embeddings", [], |row| row.get(0))
            .map_err(|error| format!("count rows: {error}"))?;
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
            .map_err(|error| format!("prepare read: {error}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|error| format!("query float32 rows: {error}"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|error| format!("read row: {error}"))?);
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
        return Err("cannot infer non-zero vector dimension".to_string());
    }
    if let Some(declared) = declared_dim {
        if declared != dim {
            return Err(format!(
                "vec_embeddings declares {declared} dimensions but rows carry {dim}"
            ));
        }
    }

    let expected_bytes = dim * 4;
    for (rowid, blob) in &pairs {
        if blob.len() != expected_bytes {
            return Err(format!(
                "rowid {rowid} has {} bytes, expected {expected_bytes} (float32[{dim}])",
                blob.len()
            ));
        }
    }

    let create_int8 = format!(
        "CREATE VIRTUAL TABLE vec_embeddings USING vec0(\
         embedding int8[{dim}] distance_metric=cosine)"
    );

    tx.execute("DROP TABLE vec_embeddings", [])
        .map_err(|error| format!("drop old vec_embeddings: {error}"))?;
    tx.execute(&create_int8, [])
        .map_err(|error| format!("create int8 vec_embeddings: {error}"))?;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO vec_embeddings (rowid, embedding) \
                 VALUES (?1, vec_quantize_int8(?2, 'unit'))",
            )
            .map_err(|error| format!("prepare insert: {error}"))?;
        for (rowid, blob) in &pairs {
            insert
                .execute(rusqlite::params![rowid, blob])
                .map_err(|error| format!("insert rowid {rowid}: {error}"))?;
        }
    }
    tx.commit().map_err(|error| format!("commit tx: {error}"))?;

    connection
        .execute_batch("VACUUM;")
        .map_err(|error| format!("vacuum failed: {error}"))?;

    let after_rows: i64 = connection
        .query_row("SELECT COUNT(*) FROM vec_embeddings", [], |row| row.get(0))
        .map_err(|error| format!("verify count: {error}"))?;
    if after_rows as usize != pairs.len() {
        return Err(format!(
            "row count mismatch after migration: before={} after={after_rows}",
            pairs.len()
        ));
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
