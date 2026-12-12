//! The orphan sweep must refuse a database with an active cooperating
//! consumer: it opens through the exclusive maintenance lease, not a normal
//! shared-lease pool.

use hkask_storage::open_database;

const PASSPHRASE: &str = "test-passphrase";

#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "End-to-end lease probe: the maintenance binary must run as its own process to prove the exclusive lease refuses an active consumer"
)]
fn sweep_refuses_an_active_writer_and_runs_after_close() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("sweep.db");
    let path_str = path.to_str().expect("UTF-8 path");

    let database = open_database(path_str, PASSPHRASE).expect("database");
    let pool = database.sqlite_pool().expect("pool");
    let connection = pool.get().expect("connection");

    let blocked = std::process::Command::new(env!("CARGO_BIN_EXE_purge-orphaned-vectors"))
        .arg(path_str)
        .env("HKASK_DB_PASSPHRASE", PASSPHRASE)
        .output()
        .expect("run sweep");
    assert!(
        !blocked.status.success(),
        "sweep must fail while a consumer is active: {}",
        String::from_utf8_lossy(&blocked.stdout)
    );
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert!(
        stderr.contains("maintenance lease"),
        "the refusal must name the maintenance lease: {stderr}"
    );

    drop(connection);
    drop(pool);
    drop(database);

    let swept = std::process::Command::new(env!("CARGO_BIN_EXE_purge-orphaned-vectors"))
        .arg(path_str)
        .env("HKASK_DB_PASSPHRASE", PASSPHRASE)
        .output()
        .expect("run sweep");
    assert!(
        swept.status.success(),
        "sweep must succeed after the consumer closes: {}{}",
        String::from_utf8_lossy(&swept.stdout),
        String::from_utf8_lossy(&swept.stderr)
    );
    assert!(
        String::from_utf8_lossy(&swept.stdout).contains("orphans_removed=0"),
        "a fresh database has no orphans: {}",
        String::from_utf8_lossy(&swept.stdout)
    );
}
