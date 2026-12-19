//! F054/F055: legacy float32 `vec_embeddings` migration.
//!
//! F054 pins that the migration takes the exclusive maintenance lease and
//! reads inside the rebuilding transaction. F055 pins that opening a legacy
//! store migrates it (or fails explicitly when the lease is unavailable)
//! instead of serving float32 blobs through the int8 decode path.
use std::sync::Arc;

use hkask_storage::database::driver::DatabaseDriver;
use hkask_storage::database::sqlite::SqliteDriver;
use hkask_storage::{EmbeddingStore, EntityRef};
use rusqlite::params;

const PASSPHRASE: &str = "test-passphrase";

fn one_hot(index: usize, dim: usize) -> Vec<f32> {
    let mut vector = vec![0.0; dim];
    vector[index % dim] = 1.0;
    vector
}

/// Create a database whose `vec_embeddings` table is the legacy float32
/// shape, with one metadata row and one vector row.
fn create_legacy_db(path: &std::path::Path) -> anyhow::Result<Vec<f32>> {
    let path_str = path.to_str().expect("utf-8 test path");
    let dim = hkask_storage::embedding_dim();
    let vector = one_hot(3, dim);
    let database = hkask_storage::Database::open(path_str, PASSPHRASE)?;
    let pool = database.sqlite_pool()?;
    let connection = pool.get()?;
    connection.execute_batch("DROP TABLE vec_embeddings;")?;
    connection.execute_batch(&format!(
        "CREATE VIRTUAL TABLE vec_embeddings USING vec0(\
         embedding float[{dim}] distance_metric=cosine);"
    ))?;
    connection.execute(
        "INSERT INTO embeddings (id, entity_ref, dimensions, model, passage_text) \
         VALUES ('legacy-id', 'legacy:1', ?1, 'fixture-model', 'legacy passage')",
        params![dim as i64],
    )?;
    let blob: Vec<u8> = vector
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    connection.execute(
        "INSERT INTO vec_embeddings (rowid, embedding) \
         VALUES ((SELECT rowid FROM embeddings WHERE id = 'legacy-id'), ?1)",
        params![blob],
    )?;
    Ok(vector)
}

fn open_store(path: &std::path::Path) -> (hkask_storage::Database, EmbeddingStore) {
    let path_str = path.to_str().expect("utf-8 test path");
    let database = hkask_storage::open_database(path_str, PASSPHRASE).expect("open database");
    let pool = database.sqlite_pool().expect("pool");
    let driver: Arc<dyn DatabaseDriver> = Arc::new(SqliteDriver::new_labeled(pool, path_str));
    let store = EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim()).expect("store");
    (database, store)
}

#[test]
fn legacy_float32_store_is_migrated_on_open() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("legacy.db");
    let vector = create_legacy_db(&path)?;

    let (database, store) = open_store(&path);
    {
        let connection = database.sqlite_pool()?.get()?;
        let create_sql: String = connection.query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'vec_embeddings'",
            [],
            |row| row.get(0),
        )?;
        assert!(
            create_sql.contains("int8["),
            "open must migrate the legacy table to int8: {create_sql}"
        );
    }

    let stored = store.get(&EntityRef::from("legacy:1"))?;
    assert_eq!(stored.entity_ref, "legacy:1");
    let max_error = stored
        .vector
        .iter()
        .zip(&vector)
        .map(|(approx, original)| (approx - original).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_error <= 2.0 / 255.0 + 1e-5,
        "the migrated vector decodes within one int8 quantum: {max_error}"
    );

    let outcome = store.search(&vector, 1, "fixture-model", None)?;
    let top = outcome.results.first().expect("knn hit");
    assert_eq!(top.embedding.entity_ref, "legacy:1");
    assert!(top.distance.abs() < 1e-6);
    Ok(())
}

#[test]
fn legacy_open_fails_explicitly_when_the_maintenance_lease_is_unavailable() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("busy-legacy.db");
    let path_str = path.to_str().expect("utf-8 test path");
    let dim = hkask_storage::embedding_dim();

    // Hold a shared maintenance lease through a live pool, then turn the
    // table into the legacy shape behind that lease.
    let holder = hkask_storage::Database::open(path_str, PASSPHRASE)?;
    let holder_pool = holder.sqlite_pool()?;
    let holder_connection = holder_pool.get()?;
    holder_connection.execute_batch("DROP TABLE vec_embeddings;")?;
    holder_connection.execute_batch(&format!(
        "CREATE VIRTUAL TABLE vec_embeddings USING vec0(\
         embedding float[{dim}] distance_metric=cosine);"
    ))?;

    let result = hkask_storage::open_database(path_str, PASSPHRASE);
    match result {
        Err(hkask_storage::DatabaseError::MigrationRequired { reason, .. }) => {
            assert!(
                reason.contains("maintenance lease"),
                "the error must name the lease blocker: {reason}"
            );
        }
        Err(other) => panic!("expected MigrationRequired, got {other:?}"),
        Ok(_) => panic!("a legacy store must not open while migration cannot run"),
    }
    Ok(())
}

#[test]
fn read_only_legacy_open_fails_with_migration_required() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("read-only-legacy.db");
    create_legacy_db(&path)?;
    let path_str = path.to_str().expect("utf-8 test path");

    let database = hkask_storage::Database::open_read_only(path_str, PASSPHRASE)?;
    let result = database.sqlite_pool();
    assert!(
        matches!(
            result,
            Err(hkask_storage::DatabaseError::MigrationRequired { .. })
        ),
        "a read-only open cannot migrate and must say so explicitly"
    );
    Ok(())
}

#[test]
fn explicit_migration_requires_the_exclusive_maintenance_lease() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("lease-legacy.db");
    let path_str = path.to_str().expect("utf-8 test path");
    let dim = hkask_storage::embedding_dim();

    let holder = hkask_storage::Database::open(path_str, PASSPHRASE)?;
    let holder_pool = holder.sqlite_pool()?;
    let holder_connection = holder_pool.get()?;
    holder_connection.execute_batch("DROP TABLE vec_embeddings;")?;
    holder_connection.execute_batch(&format!(
        "CREATE VIRTUAL TABLE vec_embeddings USING vec0(\
         embedding float[{dim}] distance_metric=cosine);"
    ))?;

    let error = hkask_storage::migrate_vec0_to_int8(path_str, PASSPHRASE)
        .expect_err("a live shared lease must block the exclusive migration lease");
    assert!(
        error.to_string().contains("maintenance lease"),
        "the error must name the lease blocker: {error}"
    );
    Ok(())
}

#[test]
fn migration_validates_row_widths_without_a_rust_side_table_copy() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("bad-width-legacy.db");
    let path_str = path.to_str().expect("utf-8 test path");
    let dim = hkask_storage::embedding_dim();
    {
        let database = hkask_storage::Database::open(path_str, PASSPHRASE)?;
        let pool = database.sqlite_pool()?;
        let connection = pool.get()?;
        connection.execute_batch("DROP TABLE vec_embeddings;")?;
        // A plain table lets the test plant a malformed blob the vec0
        // virtual table would reject at insert time.
        connection.execute_batch(
            "CREATE TABLE vec_embeddings (rowid INTEGER PRIMARY KEY, embedding BLOB);",
        )?;
        connection.execute(
            "INSERT INTO vec_embeddings (rowid, embedding) VALUES (41, ?1)",
            params![vec![0u8; dim * 4]],
        )?;
        connection.execute(
            "INSERT INTO vec_embeddings (rowid, embedding) VALUES (42, ?1)",
            params![vec![0u8; 3]],
        )?;
    }

    let error = hkask_storage::migrate_vec0_to_int8(path_str, PASSPHRASE)
        .expect_err("a short float32 row must fail validation");
    match error {
        hkask_storage::Vec0MigrationError::ByteLength {
            rowid,
            actual,
            expected,
            dim: error_dim,
        } => {
            assert_eq!(rowid, 42);
            assert_eq!(actual, 3);
            assert_eq!(expected, dim * 4);
            assert_eq!(error_dim, dim);
        }
        other => panic!("expected ByteLength, got {other:?}"),
    }
    Ok(())
}
