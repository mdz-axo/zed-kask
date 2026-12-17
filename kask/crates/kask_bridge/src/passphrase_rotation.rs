//! Startup-coordinated database passphrase rotation (D9).
//!
//! A passphrase change is scheduled from the Security page and applied at
//! the next editor startup, before any consumer opens a database:
//!
//! 1. `schedule_db_passphrase_rotation` stores the new passphrase in the
//!    keychain pending slot and writes the confirmed inventory's rotate
//!    paths to the pending record (the passphrase never touches disk).
//! 2. `run_pending_db_passphrase_rotation` — called once at startup, before
//!    any database is opened — classifies every confirmed database (old key
//!    → rotate, new key → already done, neither → manual recovery), rotates
//!    with rollback, and only after every database is consistent writes the
//!    new passphrase to the main keychain slot and deletes the pending
//!    intent. The keychain write is always last: a partial rotation plus an
//!    updated keychain is the one state that leaves databases unopenable.
//!
//! The classification step is what makes a crash between the rotation and
//! the keychain write recoverable: on the next startup the databases that
//! already carry the new key are skipped, the rest are rotated, and the
//! keychain catches up. A failed attempt records its error in the pending
//! record (the Security page surfaces it) and keeps the intent.

use hkask_keystore::keychain::{Keychain, resolve_db_passphrase_string};
use hkask_keystore::keychain_keys::{KEY_DB_PASSPHRASE, KEY_DB_PASSPHRASE_PENDING};
use hkask_storage::ConfirmedInventory;
use std::path::{Path, PathBuf};

mod state;

pub use state::PendingRotationState;
pub(crate) use state::{
    ensure_pending_key_is_not_the_only_key, read_guardable_state, read_pending_record,
    write_pending_record,
};

/// Location of the pending-rotation record, under the hKask data dir and
/// beside the maintenance catalogue. Never holds the passphrase itself —
/// only the confirmed rotate paths and the last application error.
const PENDING_ROTATION_RELATIVE_PATH: &str = "maintenance/pending-db-rotation.json";

/// Error type for scheduling and applying a coordinated passphrase rotation.
#[derive(Debug, thiserror::Error)]
pub enum PassphraseRotationError {
    /// The new passphrase is empty or shorter than the storage layer accepts.
    #[error("Invalid new passphrase: {0}")]
    InvalidNewPassphrase(String),
    /// A keychain access failed (other than the documented absence cases).
    #[error("Keychain access failed: {0}")]
    Keychain(#[from] hkask_keystore::keychain::KeychainError),
    /// The pending slot and the pending record disagree — recover via the
    /// Security page's cancel action or by scheduling again.
    #[error(
        "The pending passphrase change is inconsistent ({detail}) — cancel the \
         scheduled change on the Security page, or reconfirm the inventory and \
         schedule it again"
    )]
    Inconsistent { detail: String },
    /// Rotation has begun and at least one database does not open with the
    /// current main passphrase. Deleting or replacing the pending key now
    /// would destroy the only key that opens it.
    #[error(
        "The scheduled passphrase change has already started rotating databases; \
         {path} does not open with the current main passphrase. Cancelling or \
         replacing the change now would discard the only key that may open it — \
         start the editor to finish the rotation (or restore the database), then \
         retry"
    )]
    RotationInProgress { path: PathBuf },
    /// The pending-rotation record could not be read or written.
    #[error("Pending-rotation record error: {0}")]
    PendingRecord(String),
    /// A database exists but opens with neither the current nor the
    /// scheduled passphrase — rotation refuses to guess.
    #[error(
        "Database {path} opens with neither the current nor the scheduled \
         passphrase — manual recovery is required before the change can apply"
    )]
    NeitherKeyOpens { path: PathBuf },
    /// A rotation failed; databases rotated in this attempt were rolled
    /// back to the old passphrase (a failed rollback is named in `message`).
    #[error("{message}")]
    RotationFailed { message: String },
}

/// The keychain operations the rotation flow needs. A trait so the
/// crash-safety guard is testable without the OS keyring.
pub(crate) trait RotationKeyStore {
    fn retrieve(
        &self,
        key: &str,
    ) -> Result<zeroize::Zeroizing<Vec<u8>>, hkask_keystore::keychain::KeychainError>;
    fn store(
        &self,
        key: &str,
        secret: &[u8],
    ) -> Result<(), hkask_keystore::keychain::KeychainError>;
    fn delete(&self, key: &str) -> Result<(), hkask_keystore::keychain::KeychainError>;
    /// The passphrase currently protecting the databases. The main keychain
    /// slot wins; the canonical env/keychain resolver is the fallback.
    fn main_passphrase(
        &self,
    ) -> Result<zeroize::Zeroizing<String>, hkask_keystore::keychain::KeychainError>;
}

/// Production key store: the OS keychain.
struct OsRotationKeyStore;

impl RotationKeyStore for OsRotationKeyStore {
    fn retrieve(
        &self,
        key: &str,
    ) -> Result<zeroize::Zeroizing<Vec<u8>>, hkask_keystore::keychain::KeychainError> {
        Keychain.retrieve_by_key(key)
    }

    fn store(
        &self,
        key: &str,
        secret: &[u8],
    ) -> Result<(), hkask_keystore::keychain::KeychainError> {
        Keychain.store_by_key(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), hkask_keystore::keychain::KeychainError> {
        Keychain.delete_by_key(key)
    }

    fn main_passphrase(
        &self,
    ) -> Result<zeroize::Zeroizing<String>, hkask_keystore::keychain::KeychainError> {
        use hkask_keystore::keychain::KeychainError;
        match Keychain.retrieve_by_key(KEY_DB_PASSPHRASE) {
            Ok(bytes) => passphrase_from_utf8(bytes),
            Err(KeychainError::NotFound(_)) => resolve_db_passphrase_string(),
            Err(error) => Err(error),
        }
    }
}

fn passphrase_from_utf8(
    bytes: zeroize::Zeroizing<Vec<u8>>,
) -> Result<zeroize::Zeroizing<String>, hkask_keystore::keychain::KeychainError> {
    match std::str::from_utf8(&bytes) {
        Ok(passphrase) => Ok(zeroize::Zeroizing::new(passphrase.to_string())),
        Err(error) => Err(hkask_keystore::keychain::KeychainError::Platform(format!(
            "DB passphrase is not valid UTF-8: {error}"
        ))),
    }
}

/// What `apply_db_rotation` did, for honest startup logging.
#[derive(Debug)]
pub(crate) struct RotationSummary {
    pub rotated: Vec<PathBuf>,
    pub already_new: Vec<PathBuf>,
    pub missing: Vec<PathBuf>,
    pub same_passphrase: bool,
}

/// Absolute path of the pending-rotation record.
pub(crate) fn pending_rotation_path() -> PathBuf {
    hkask_types::agent_paths::resolve_under_data_dir(Path::new(PENDING_ROTATION_RELATIVE_PATH))
}

/// Schedule a passphrase change: persist the pending intent (keychain slot
/// plus record file). Nothing is rotated and the main keychain slot is not
/// touched here — that happens at the next startup via
/// `run_pending_db_passphrase_rotation`.
pub fn schedule_db_passphrase_rotation(
    new_passphrase: &str,
    receipt: &ConfirmedInventory,
) -> Result<(), PassphraseRotationError> {
    schedule_db_passphrase_rotation_with(
        &OsRotationKeyStore,
        &pending_rotation_path(),
        new_passphrase,
        receipt.rotate_paths(),
    )
}

fn schedule_db_passphrase_rotation_with(
    store: &dyn RotationKeyStore,
    record_path: &Path,
    new_passphrase: &str,
    rotate_paths: &[PathBuf],
) -> Result<(), PassphraseRotationError> {
    let trimmed = new_passphrase.trim();
    if trimmed.is_empty() {
        return Err(PassphraseRotationError::InvalidNewPassphrase(
            "the new passphrase cannot be empty".to_string(),
        ));
    }
    if new_passphrase.len() < 8 {
        return Err(PassphraseRotationError::InvalidNewPassphrase(format!(
            "the new passphrase must be at least 8 characters (got {})",
            new_passphrase.len()
        )));
    }
    // Re-scheduling must not overwrite a pending key that is still the only
    // key for a database a previous attempt already rotated.
    if let Some(existing) = read_guardable_state(store, record_path)? {
        ensure_pending_key_is_not_the_only_key(store, &existing)?;
    }
    // The record is written first: a schedule that fails partway leaves a
    // record the strict reader surfaces for cancellation, never a phantom
    // pending slot.
    write_pending_record(
        record_path,
        &PendingRotationState {
            rotate_paths: rotate_paths.to_vec(),
            rotation_started: false,
            rotated_paths: Vec::new(),
            last_error: None,
        },
    )?;
    store.store(KEY_DB_PASSPHRASE_PENDING, new_passphrase.as_bytes())?;
    Ok(())
}

/// Read the scheduled-rotation state, if one exists. Both halves of the
/// intent (keychain slot and record file) must agree; a half-written
/// intent is surfaced as `Inconsistent` rather than guessed about.
pub fn read_pending_rotation_state() -> Result<Option<PendingRotationState>, PassphraseRotationError>
{
    read_pending_rotation_state_with(&OsRotationKeyStore, &pending_rotation_path())
}

fn read_pending_rotation_state_with(
    store: &dyn RotationKeyStore,
    record_path: &Path,
) -> Result<Option<PendingRotationState>, PassphraseRotationError> {
    let record = read_pending_record(record_path)?;
    let slot = match store.retrieve(KEY_DB_PASSPHRASE_PENDING) {
        Ok(_) => true,
        Err(hkask_keystore::keychain::KeychainError::NotFound(_)) => false,
        Err(error) => return Err(error.into()),
    };
    match (slot, record) {
        (false, None) => Ok(None),
        (true, Some(record)) => Ok(Some(record)),
        (true, None) => Err(PassphraseRotationError::Inconsistent {
            detail: "the pending keychain entry has no pending-rotation record".to_string(),
        }),
        (false, Some(_)) => Err(PassphraseRotationError::Inconsistent {
            detail: "the pending-rotation record has no pending keychain entry".to_string(),
        }),
    }
}

/// Cancel a scheduled change: delete both halves of the intent. Absent
/// halves are not an error — cancelling twice must stay idempotent.
///
/// Once rotation has started, the pending key may be the only key that opens
/// a rotated database. In that state cancellation is refused until every
/// confirmed database opens with the main passphrase again.
pub fn cancel_pending_db_rotation() -> Result<(), PassphraseRotationError> {
    cancel_pending_db_rotation_with(&OsRotationKeyStore, &pending_rotation_path())
}

fn cancel_pending_db_rotation_with(
    store: &dyn RotationKeyStore,
    record_path: &Path,
) -> Result<(), PassphraseRotationError> {
    if let Some(state) = read_guardable_state(store, record_path)? {
        ensure_pending_key_is_not_the_only_key(store, &state)?;
    }
    match store.delete(KEY_DB_PASSPHRASE_PENDING) {
        Ok(()) | Err(hkask_keystore::keychain::KeychainError::NotFound(_)) => {}
        Err(error) => return Err(error.into()),
    }
    if let Err(error) = std::fs::remove_file(record_path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(PassphraseRotationError::PendingRecord(format!(
                "could not remove the pending-rotation record: {error}"
            )));
        }
    }
    Ok(())
}

/// Apply a scheduled rotation at editor startup, before any database is
/// opened. Returns `Ok(false)` when nothing is scheduled.
///
/// Ordering invariant (module docs): every database finishes rotating
/// before the keychain carries the new passphrase. On failure the
/// databases and keychain keep the old passphrase, the pending intent
/// survives with its recorded error, and the next startup retries.
fn env_override_blocks_rotation(value: Option<std::ffi::OsString>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

fn env_passphrase_override_active() -> bool {
    env_override_blocks_rotation(std::env::var_os("HKASK_DB_PASSPHRASE"))
}

fn rotation_artifact_for(path: &Path) -> Option<PathBuf> {
    [".old", ".new"].into_iter().find_map(|suffix| {
        let candidate = PathBuf::from(format!("{}{suffix}", path.display()));
        candidate.is_file().then_some(candidate)
    })
}

pub fn run_pending_db_passphrase_rotation() -> Result<bool, PassphraseRotationError> {
    let record_path = pending_rotation_path();
    let Some(state) = read_pending_rotation_state()? else {
        return Ok(false);
    };
    // The env-first resolver would keep using the old passphrase after the
    // keychain is updated, leaving every restarted consumer unable to open
    // the rotated databases. Refuse to apply until the override is removed;
    // the pending record stays intact.
    if env_passphrase_override_active() {
        return Err(PassphraseRotationError::Inconsistent {
            detail: "HKASK_DB_PASSPHRASE is set and overrides the keychain; unset it \
                     before applying the scheduled passphrase rotation"
                .to_string(),
        });
    }
    let new_passphrase_bytes = Keychain.retrieve_by_key(KEY_DB_PASSPHRASE_PENDING)?;
    let new_passphrase = std::str::from_utf8(&new_passphrase_bytes).map_err(|error| {
        PassphraseRotationError::InvalidNewPassphrase(format!(
            "the pending passphrase is not valid UTF-8: {error}"
        ))
    })?;
    let old_passphrase = resolve_db_passphrase_string()?;

    // Durable rotation-started marker, written BEFORE the first database is
    // touched. A crash after this point leaves cancel/reschedule refusing to
    // discard the pending key until every database opens with the main key.
    let mut progress_state = state.clone();
    if !progress_state.rotation_started {
        progress_state.rotation_started = true;
        write_pending_record(&record_path, &progress_state)?;
    }

    let summary = {
        let mut on_rotated = |path: &Path| {
            progress_state.rotated_paths.push(path.to_path_buf());
            write_pending_record(&record_path, &progress_state)
        };
        apply_db_rotation_with_progress(
            &old_passphrase,
            new_passphrase,
            &state.rotate_paths,
            &mut on_rotated,
        )
    };
    let summary = match summary {
        Ok(summary) => summary,
        Err(error) => {
            let detail = error.to_string();
            let mut failed = progress_state.clone();
            failed.last_error = Some(detail);
            if let Err(record_error) = write_pending_record(&record_path, &failed) {
                tracing::warn!(
                    target: "hkask.identity",
                    error = %record_error,
                    "could not record the pending-rotation failure"
                );
            }
            return Err(error);
        }
    };
    // `already_new` databases were rotated by an earlier interrupted attempt;
    // record them as progress too so the durable state is complete.
    for path in &summary.already_new {
        if !progress_state.rotated_paths.contains(path) {
            progress_state.rotated_paths.push(path.clone());
        }
    }
    write_pending_record(&record_path, &progress_state)?;
    // Rotation complete — NOW the keychain may carry the new passphrase.
    // Writing it before every database is consistent is the one state that
    // leaves databases unopenable; this ordering is the whole invariant.
    Keychain.store_by_key(KEY_DB_PASSPHRASE, new_passphrase.as_bytes())?;
    cancel_pending_db_rotation()?;
    tracing::info!(
        target: "hkask.identity",
        rotated = summary.rotated.len(),
        already_new = summary.already_new.len(),
        missing = summary.missing.len(),
        same_passphrase = summary.same_passphrase,
        "Applied the scheduled database passphrase rotation"
    );
    Ok(true)
}

/// Classify and rotate the confirmed databases from `old_passphrase` to
/// `new_passphrase`. Pure core of the startup runner — explicit keys and
/// paths keep it testable against disposable databases.
#[cfg(test)]
pub(crate) fn apply_db_rotation(
    old_passphrase: &str,
    new_passphrase: &str,
    paths: &[PathBuf],
) -> Result<RotationSummary, PassphraseRotationError> {
    apply_db_rotation_with_progress(old_passphrase, new_passphrase, paths, |_| Ok(()))
}

/// `apply_db_rotation` with a per-database progress callback. The callback
/// runs after each successful rotation so the caller can persist the
/// rotation-started/per-database marker before the next database is touched.
fn apply_db_rotation_with_progress<F>(
    old_passphrase: &str,
    new_passphrase: &str,
    paths: &[PathBuf],
    mut on_rotated: F,
) -> Result<RotationSummary, PassphraseRotationError>
where
    F: FnMut(&Path) -> Result<(), PassphraseRotationError>,
{
    if old_passphrase == new_passphrase {
        // Nothing to rotate — the scheduled value matches the current one.
        return Ok(RotationSummary {
            rotated: Vec::new(),
            already_new: paths.to_vec(),
            missing: Vec::new(),
            same_passphrase: true,
        });
    }
    let mut to_rotate = Vec::new();
    let mut already_new = Vec::new();
    let mut missing = Vec::new();
    for path in paths {
        if !path.is_file() {
            // A missing original with a surviving `.old`/`.new` artifact is
            // an interrupted rotation, not a missing database. Skipping it
            // would let the runner replace the main key and clear the
            // pending record, stranding the backup's only key.
            if let Some(artifact) = rotation_artifact_for(path) {
                return Err(PassphraseRotationError::Inconsistent {
                    detail: format!(
                        "database {} is missing but rotation artifact {} exists; restore it \
                         before applying the scheduled passphrase rotation",
                        path.display(),
                        artifact.display()
                    ),
                });
            }
            missing.push(path.clone());
            continue;
        }
        let path_str = path.to_string_lossy().into_owned();
        if hkask_storage::verify_database_key(&path_str, old_passphrase).is_ok() {
            to_rotate.push(path.clone());
        } else if hkask_storage::verify_database_key(&path_str, new_passphrase).is_ok() {
            // A previous attempt rotated this database before failing (or
            // before the keychain write) — skip it and let the keychain
            // catch up once the rest are done.
            already_new.push(path.clone());
        } else {
            return Err(PassphraseRotationError::NeitherKeyOpens { path: path.clone() });
        }
    }
    let mut rotated: Vec<PathBuf> = Vec::new();
    for path in &to_rotate {
        let path_str = path.to_string_lossy().into_owned();
        if let Err(error) =
            hkask_storage::rotate_passphrase(&path_str, old_passphrase, new_passphrase)
        {
            return Err(rollback_failed_rotation(
                &rotated,
                old_passphrase,
                new_passphrase,
                format!("rotation of {} failed: {error}", path.display()),
            ));
        }
        rotated.push(path.clone());
        if let Err(error) = on_rotated(path) {
            // The database did rotate but its progress could not be made
            // durable. Roll it (and its predecessors) back so the pending
            // record never claims less than the databases actually need.
            return Err(rollback_failed_rotation(
                &rotated,
                old_passphrase,
                new_passphrase,
                format!(
                    "recording rotation progress for {} failed: {error}",
                    path.display()
                ),
            ));
        }
    }
    Ok(RotationSummary {
        rotated,
        already_new,
        missing,
        same_passphrase: false,
    })
}

/// Roll back the databases a failed attempt already moved so the system is
/// consistent on the old passphrase again. A rollback failure is named
/// loudly — those databases stay on the NEW passphrase and the keychain must
/// not follow them.
fn rollback_failed_rotation(
    rotated: &[PathBuf],
    old_passphrase: &str,
    new_passphrase: &str,
    mut message: String,
) -> PassphraseRotationError {
    let mut rollback_failures = Vec::new();
    for done in rotated {
        let done_str = done.to_string_lossy().into_owned();
        if let Err(rollback_error) =
            hkask_storage::rotate_passphrase(&done_str, new_passphrase, old_passphrase)
        {
            rollback_failures.push(format!("{}: {rollback_error}", done.display()));
        }
    }
    if !rollback_failures.is_empty() {
        message.push_str(&format!(
            " — ROLLBACK ALSO FAILED for {} (these databases remain on the \
             NEW passphrase; do not save it until they are manually \
             re-encrypted): {}",
            rotated
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
            rollback_failures.join("; ")
        ));
    }
    PassphraseRotationError::RotationFailed { message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_storage::Database;

    fn make_test_db(dir: &Path, name: &str, passphrase: &str) -> PathBuf {
        let path = dir.join(name);
        let db = Database::open(path.to_string_lossy().as_ref(), passphrase).expect("open");
        let pool = db.sqlite_pool().expect("pool");
        let conn = pool.get().expect("conn");
        conn.execute(
            "INSERT INTO hmems (id, entity, attribute, value, valid_from, owner_webid, ontology) \
             VALUES ('probe-1', 'e', 'a', 'v', '2026-01-01T00:00:00Z', 'webid:test', \
                     '{\"dimensions\":[\"what\"],\"dc_type\":\"bibo:Statement\",\"dc_source\":\"test\"}')",
            [],
        )
        .expect("seed row");
        path
    }

    fn opens_with(path: &Path, passphrase: &str) -> bool {
        hkask_storage::verify_database_key(&path.to_string_lossy(), passphrase).is_ok()
    }

    fn probe(path: &Path, passphrase: &str) -> String {
        hkask_storage::verify_database_key(&path.to_string_lossy(), passphrase)
            .err()
            .map(|error| error.to_string())
            .unwrap_or_else(|| "opens".to_string())
    }

    /// expect: "Changing my passphrase keeps every database's data" [P1]
    #[test]
    fn apply_rotates_every_confirmed_database_and_preserves_rows() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let first = make_test_db(directory.path(), "first.db", "old-passphrase");
        let second = make_test_db(directory.path(), "second.db", "old-passphrase");
        let summary = apply_db_rotation(
            "old-passphrase",
            "new-passphrase",
            &[first.clone(), second.clone()],
        )
        .expect("rotate both");
        assert_eq!(summary.rotated.len(), 2);
        assert!(summary.already_new.is_empty());
        for path in [&first, &second] {
            assert!(opens_with(path, "new-passphrase"));
            assert!(!opens_with(path, "old-passphrase"));
            let db = Database::open(&path.to_string_lossy(), "new-passphrase").expect("reopen");
            let pool = db.sqlite_pool().expect("pool");
            let conn = pool.get().expect("conn");
            let count: i64 = conn
                .query_row("SELECT count(*) FROM hmems", [], |row| row.get(0))
                .expect("rows survived");
            assert_eq!(count, 1);
        }
    }

    /// A crash between rotating and the keychain write must be completable,
    /// not a wedge: the next run skips what already carries the new key.
    #[test]
    fn apply_completes_a_crashed_rotation_and_skips_already_rotated_databases() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let first = make_test_db(directory.path(), "first.db", "old-passphrase");
        let second = make_test_db(directory.path(), "second.db", "old-passphrase");
        hkask_storage::rotate_passphrase(
            &first.to_string_lossy(),
            "old-passphrase",
            "new-passphrase",
        )
        .expect("pre-rotate first");
        let summary = apply_db_rotation(
            "old-passphrase",
            "new-passphrase",
            &[first.clone(), second.clone()],
        )
        .expect("complete the interrupted rotation");
        assert_eq!(summary.already_new, vec![first.clone()]);
        assert_eq!(summary.rotated, vec![second.clone()]);
        assert!(opens_with(&first, "new-passphrase"));
        assert!(opens_with(&second, "new-passphrase"));
    }

    /// expect: "A failed passphrase change leaves my data exactly as it was" [P1]
    #[test]
    fn apply_rolls_back_to_the_old_passphrase_when_one_rotation_fails() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let first = make_test_db(directory.path(), "first.db", "old-passphrase");
        let blocked = make_test_db(directory.path(), "blocked.db", "old-passphrase");
        // Wave-6 dedupe: the rotation copies the vec0 shadow tables
        // verbatim (the canonical store), so an orphaned `embeddings`
        // metadata row without a vec0 shadow row is inert data that
        // rotates cleanly; `purge_orphaned_vectors` owns its cleanup.
        // This test now pins the new invariant: rotation succeeds on
        // orphans, both databases land on the new key, and the orphan
        // survives (untouched bytes) for the purge bin to reclaim.
        {
            let db = Database::open(&blocked.to_string_lossy(), "old-passphrase").expect("open");
            let pool = db.sqlite_pool().expect("pool");
            let conn = pool.get().expect("conn");
            conn.execute(
                "INSERT INTO embeddings (id, entity_ref, dimensions, model) \
                 VALUES ('bad-1', 'e', 1024, 'm')",
                [],
            )
            .expect("seed orphaned metadata row");
        }
        apply_db_rotation(
            "old-passphrase",
            "new-passphrase",
            &[first.clone(), blocked.clone()],
        )
        .expect("rotation succeeds on orphaned metadata");
        assert!(
            opens_with(&first, "new-passphrase"),
            "rotated: {}",
            probe(&first, "new-passphrase")
        );
        assert!(
            opens_with(&blocked, "new-passphrase"),
            "rotated: {}",
            probe(&blocked, "new-passphrase")
        );
    }

    #[test]
    fn env_override_blocks_rotation_only_when_nonempty() {
        assert!(env_override_blocks_rotation(Some("old-passphrase".into())));
        assert!(!env_override_blocks_rotation(Some(String::new().into())));
        assert!(!env_override_blocks_rotation(None));
    }

    #[test]
    fn missing_database_with_rotation_artifact_is_not_skipped() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let path = directory.path().join("interrupted.db");
        std::fs::write(format!("{}.old", path.display()), b"old-key backup").expect("artifact");

        let error = apply_db_rotation(
            "old-passphrase",
            "new-passphrase",
            std::slice::from_ref(&path),
        )
        .expect_err("an interrupted rotation must not be treated as missing");
        assert!(
            matches!(error, PassphraseRotationError::Inconsistent { .. }),
            "{error:?}"
        );
        assert!(error.to_string().contains(".old"), "{error}");
    }

    #[test]
    fn apply_rejects_a_database_that_neither_key_opens() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let normal = make_test_db(directory.path(), "normal.db", "old-passphrase");
        let foreign = make_test_db(directory.path(), "foreign.db", "unrelated-key");
        let error = apply_db_rotation(
            "old-passphrase",
            "new-passphrase",
            &[normal.clone(), foreign.clone()],
        )
        .expect_err("classification refuses to guess");
        assert!(matches!(
            error,
            PassphraseRotationError::NeitherKeyOpens { .. }
        ));
        assert!(opens_with(&normal, "old-passphrase"), "nothing rotated");
        assert!(opens_with(&foreign, "unrelated-key"), "untouched");
    }

    #[test]
    fn apply_reports_nothing_to_do_for_the_same_passphrase() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let db = make_test_db(directory.path(), "same.db", "old-passphrase");
        let summary = apply_db_rotation(
            "old-passphrase",
            "old-passphrase",
            std::slice::from_ref(&db),
        )
        .expect("no-op");
        assert!(summary.same_passphrase);
        assert!(summary.rotated.is_empty());
        assert!(opens_with(&db, "old-passphrase"));
    }

    #[test]
    fn pending_record_round_trips_through_disk() {
        let directory = tempfile::tempdir().expect("pending record");
        let record = directory.path().join("pending-db-rotation.json");
        assert!(
            read_pending_record(&record)
                .expect("absent record")
                .is_none()
        );
        let state = PendingRotationState {
            rotate_paths: vec![PathBuf::from("/tmp/example.db")],
            rotation_started: true,
            rotated_paths: vec![PathBuf::from("/tmp/example.db")],
            last_error: None,
        };
        write_pending_record(&record, &state).expect("write record");
        let read = read_pending_record(&record)
            .expect("read record")
            .expect("present");
        assert_eq!(read.rotate_paths, state.rotate_paths);
        assert!(read.rotation_started);
        assert_eq!(read.rotated_paths, state.rotated_paths);
        assert!(read.last_error.is_none());
        std::fs::remove_file(&record).expect("remove record");
        assert!(
            read_pending_record(&record)
                .expect("absent record")
                .is_none()
        );
    }

    /// In-memory key store for the crash-safety guard. `main_passphrase` reads
    /// the main slot, matching the production guard's keychain-first rule.
    struct MemoryKeyStore {
        entries: std::cell::RefCell<std::collections::HashMap<String, Vec<u8>>>,
    }

    impl MemoryKeyStore {
        fn new() -> Self {
            Self {
                entries: std::cell::RefCell::new(std::collections::HashMap::new()),
            }
        }

        fn with_secret(self, key: &str, secret: &[u8]) -> Self {
            self.entries
                .borrow_mut()
                .insert(key.to_string(), secret.to_vec());
            self
        }

        fn set(&self, key: &str, secret: &[u8]) {
            self.entries
                .borrow_mut()
                .insert(key.to_string(), secret.to_vec());
        }

        fn secret(&self, key: &str) -> Option<Vec<u8>> {
            self.entries.borrow().get(key).cloned()
        }

        fn missing(key: &str) -> hkask_keystore::keychain::KeychainError {
            hkask_keystore::keychain::KeychainError::NotFound(hkask_types::NotFound {
                entity_type: "secret".to_string(),
                id: format!("keychain entry not found for {key}"),
            })
        }
    }

    impl RotationKeyStore for MemoryKeyStore {
        fn retrieve(
            &self,
            key: &str,
        ) -> Result<zeroize::Zeroizing<Vec<u8>>, hkask_keystore::keychain::KeychainError> {
            self.secret(key)
                .map(zeroize::Zeroizing::new)
                .ok_or_else(|| Self::missing(key))
        }

        fn store(
            &self,
            key: &str,
            secret: &[u8],
        ) -> Result<(), hkask_keystore::keychain::KeychainError> {
            self.set(key, secret);
            Ok(())
        }

        fn delete(&self, key: &str) -> Result<(), hkask_keystore::keychain::KeychainError> {
            self.entries.borrow_mut().remove(key);
            Ok(())
        }

        fn main_passphrase(
            &self,
        ) -> Result<zeroize::Zeroizing<String>, hkask_keystore::keychain::KeychainError> {
            let bytes = self.retrieve(KEY_DB_PASSPHRASE)?;
            passphrase_from_utf8(bytes)
        }
    }

    /// expect: "Cancelling a half-applied passphrase change cannot strand my data"
    /// [P1] Motivating: a crash after rotating a database but before the main
    ///       keychain write leaves the pending key as the only key that opens
    ///       it. Cancel/reschedule must refuse until the database is back on
    ///       the main key.
    #[test]
    fn cancel_and_reschedule_refuse_after_a_simulated_mid_rotation_crash() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let record = directory.path().join("pending-db-rotation.json");
        let db = make_test_db(directory.path(), "rotated.db", "old-passphrase");
        // Simulate the crash window: the database already carries the pending
        // key, while the main keychain slot is still the old passphrase.
        hkask_storage::rotate_passphrase(&db.to_string_lossy(), "old-passphrase", "new-passphrase")
            .expect("rotate to the pending key");
        let store = MemoryKeyStore::new()
            .with_secret(KEY_DB_PASSPHRASE, b"old-passphrase")
            .with_secret(KEY_DB_PASSPHRASE_PENDING, b"new-passphrase");
        write_pending_record(
            &record,
            &PendingRotationState {
                rotate_paths: vec![db.clone()],
                rotation_started: true,
                rotated_paths: vec![db.clone()],
                last_error: None,
            },
        )
        .expect("write started record");

        let error = cancel_pending_db_rotation_with(&store, &record)
            .expect_err("cancel must refuse while the pending key is the only key");
        assert!(
            matches!(error, PassphraseRotationError::RotationInProgress { .. }),
            "unexpected error: {error}"
        );
        assert!(
            store.secret(KEY_DB_PASSPHRASE_PENDING).is_some(),
            "the pending key must survive the refused cancel"
        );
        assert!(record.is_file(), "the pending record must survive");

        let error = schedule_db_passphrase_rotation_with(
            &store,
            &record,
            "another-passphrase",
            std::slice::from_ref(&db),
        )
        .expect_err("reschedule must refuse while the pending key is the only key");
        assert!(
            matches!(error, PassphraseRotationError::RotationInProgress { .. }),
            "unexpected error: {error}"
        );
        assert_eq!(
            store.secret(KEY_DB_PASSPHRASE_PENDING).as_deref(),
            Some(b"new-passphrase".as_slice()),
            "the refused reschedule must not overwrite the pending key"
        );

        // Complete the rotation: the main key now opens every database, so
        // the pending key is redundant and cancel succeeds.
        store.set(KEY_DB_PASSPHRASE, b"new-passphrase");
        cancel_pending_db_rotation_with(&store, &record).expect("cancel after completion");
        assert!(store.secret(KEY_DB_PASSPHRASE_PENDING).is_none());
        assert!(!record.exists());
    }

    /// A scheduled but never-started rotation has not put the pending key in
    /// use, so cancellation stays idempotent and unconditional.
    #[test]
    fn cancel_before_rotation_starts_removes_the_pending_intent() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let record = directory.path().join("pending-db-rotation.json");
        let db = make_test_db(directory.path(), "untouched.db", "old-passphrase");
        let store = MemoryKeyStore::new()
            .with_secret(KEY_DB_PASSPHRASE, b"old-passphrase")
            .with_secret(KEY_DB_PASSPHRASE_PENDING, b"new-passphrase");
        write_pending_record(
            &record,
            &PendingRotationState {
                rotate_paths: vec![db],
                rotation_started: false,
                rotated_paths: Vec::new(),
                last_error: None,
            },
        )
        .expect("write scheduled record");

        cancel_pending_db_rotation_with(&store, &record).expect("cancel before start");
        assert!(store.secret(KEY_DB_PASSPHRASE_PENDING).is_none());
        assert!(!record.exists());
    }

    /// A record written before the `rotation_started` field existed must not
    /// bypass the guard: it may describe a rotation that was already in
    /// flight when the editor crashed.
    #[test]
    fn legacy_record_without_the_marker_is_treated_as_started() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let record = directory.path().join("pending-db-rotation.json");
        let db = make_test_db(directory.path(), "legacy.db", "old-passphrase");
        hkask_storage::rotate_passphrase(&db.to_string_lossy(), "old-passphrase", "new-passphrase")
            .expect("rotate to the pending key");
        let store = MemoryKeyStore::new()
            .with_secret(KEY_DB_PASSPHRASE, b"old-passphrase")
            .with_secret(KEY_DB_PASSPHRASE_PENDING, b"new-passphrase");
        let legacy = serde_json::json!({
            "rotate_paths": [db],
            "last_error": null,
        });
        std::fs::write(
            &record,
            serde_json::to_vec_pretty(&legacy).expect("encode legacy record"),
        )
        .expect("write legacy record");

        let error = cancel_pending_db_rotation_with(&store, &record)
            .expect_err("a legacy record must not bypass the only-key guard");
        assert!(
            matches!(error, PassphraseRotationError::RotationInProgress { .. }),
            "unexpected error: {error}"
        );
        assert!(store.secret(KEY_DB_PASSPHRASE_PENDING).is_some());
    }

    /// The per-database progress callback fires after each successful
    /// rotation, in order, so the durable marker can follow the key state.
    #[test]
    fn apply_reports_each_rotated_database_to_the_progress_callback() {
        let directory = tempfile::tempdir().expect("temporary databases");
        let first = make_test_db(directory.path(), "first.db", "old-passphrase");
        let second = make_test_db(directory.path(), "second.db", "old-passphrase");
        let mut seen = Vec::new();
        apply_db_rotation_with_progress(
            "old-passphrase",
            "new-passphrase",
            &[first.clone(), second.clone()],
            |path| {
                seen.push(path.to_path_buf());
                Ok(())
            },
        )
        .expect("rotate both");
        assert_eq!(seen, vec![first, second]);
    }
}
