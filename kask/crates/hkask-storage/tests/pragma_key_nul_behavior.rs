//! D1 intentional behavior change: rotation and export must reject a
//! NUL-containing passphrase before building SQL or creating artifacts.

use hkask_storage::{RotationError, export_database_keyed, open_database, rotate_passphrase};

fn make_db(directory: &std::path::Path, name: &str) -> String {
    let path = directory.join(name);
    let path = path.to_str().expect("UTF-8 test path").to_string();
    let database = open_database(&path, "old-passphrase").expect("create test database");
    let pool = database.sqlite_pool().expect("open test pool");
    pool.get()
        .expect("checkout")
        .execute_batch("CREATE TABLE IF NOT EXISTS marker(value TEXT);")
        .expect("create marker table");
    path
}

#[test]
fn rotation_rejects_nul_new_passphrase_without_artifact() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = make_db(directory.path(), "rotate-nul.db");
    let original = std::fs::read(&path).expect("original bytes");

    let result = rotate_passphrase(&path, "old-passphrase", "new\0passphrase");

    assert!(matches!(
        result,
        Err(RotationError::InvalidNewPassphrase(message))
            if message == "Passphrase cannot contain NUL bytes"
    ));
    assert_eq!(std::fs::read(&path).expect("source retained"), original);
    assert!(
        !std::path::Path::new(&format!("{path}.new")).exists(),
        "refusal leaves no rotation artifact"
    );
}

#[test]
fn export_rejects_nul_destination_passphrase_without_artifact() {
    let directory = tempfile::tempdir().expect("tempdir");
    let source = make_db(directory.path(), "source.db");
    let destination = directory.path().join("export.db");
    let destination_string = destination.to_str().expect("UTF-8 destination").to_string();

    let result = export_database_keyed(
        &source,
        "old-passphrase",
        &destination_string,
        "new\0passphrase",
    );

    assert!(matches!(
        result,
        Err(RotationError::InvalidNewPassphrase(message))
            if message == "Passphrase cannot contain NUL bytes"
    ));
    assert!(!destination.exists(), "refusal leaves no destination");
}
