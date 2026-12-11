//! D1 characterization: SQLCipher key-passphrase behavior that must not
//! change while the construction is consolidated.
//!
//! The NUL-rejection behavior change is pinned separately in
//! `pragma_key_nul_behavior.rs` and lands with the implementation that
//! makes rotation/export refuse before SQL is built.

#[test]
fn open_database_rejects_nul_passphrase_with_typed_error() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("open.db");
    let path = path.to_str().expect("UTF-8 test path");

    let error = match hkask_storage::open_database(path, "bad\0passphrase") {
        Ok(_) => panic!("NUL passphrase must be refused"),
        Err(error) => error,
    };

    assert!(matches!(
        error,
        hkask_storage::DatabaseError::KeyDerivation(message)
            if message == "Passphrase cannot contain NUL bytes"
    ));
    assert!(
        !std::path::Path::new(path).exists(),
        "refusal creates no database"
    );
}

#[test]
fn quote_containing_passphrase_round_trips_through_open_and_rotation() {
    let directory = tempfile::tempdir().expect("tempdir");
    let old_passphrase = "old'pass";
    let new_passphrase = "new'pass";
    let path = directory.path().join("quoted.db");
    let path = path.to_str().expect("UTF-8 test path").to_string();
    let database = hkask_storage::open_database(&path, old_passphrase).expect("create database");
    let pool = database.sqlite_pool().expect("open test pool");
    pool.get()
        .expect("checkout")
        .execute_batch("CREATE TABLE IF NOT EXISTS marker(value TEXT);")
        .expect("create marker table");
    drop(pool);
    drop(database);

    hkask_storage::rotate_passphrase(&path, old_passphrase, new_passphrase)
        .expect("rotate quoted passphrase");

    let reopened = hkask_storage::open_database(&path, new_passphrase)
        .expect("open with new quoted passphrase");
    let pool = reopened.sqlite_pool().expect("pool after rotation");
    let count: i64 = pool
        .get()
        .expect("checkout")
        .query_row("SELECT count(*) FROM marker", [], |row| row.get(0))
        .expect("marker table survives");
    assert_eq!(count, 0);
}
