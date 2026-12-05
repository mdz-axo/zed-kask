//! Durable state of a scheduled passphrase rotation.
//!
//! The record is the only description of a rotation that may already have
//! moved databases to the pending key. It is written atomically, and the
//! destructive-action guard treats a missing `rotation_started` field as
//! `true` (a pre-marker record may already describe a rotation in progress).

use std::path::{Path, PathBuf};

use hkask_keystore::keychain_keys::KEY_DB_PASSPHRASE_PENDING;

use super::{PassphraseRotationError, RotationKeyStore};

/// The durable state of a scheduled, not-yet-applied rotation.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PendingRotationState {
    pub rotate_paths: Vec<PathBuf>,
    /// Set durably before the first database is rotated. While it is set and
    /// the pending key still exists, cancel/reschedule must prove every
    /// database opens with the main key before discarding that pending key.
    ///
    /// A record written by a version that predates this field may already
    /// describe a rotation in progress, so an absent field reads as `true`
    /// (conservative). New schedules always write the field explicitly.
    #[serde(default = "rotation_started_before_this_field_existed")]
    pub rotation_started: bool,
    /// Per-database progress, appended after each successful rotation. A
    /// crash can leave this behind the actual key state; the cancel guard
    /// therefore checks the databases themselves rather than trusting it.
    #[serde(default)]
    pub rotated_paths: Vec<PathBuf>,
    /// The error from the last application attempt, if any — surfaced by
    /// the Security page so a repeatedly-failing change cannot sit silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// A pre-marker record is treated as potentially mid-rotation. The key check
/// is authoritative, so a genuinely untouched schedule still cancels: its
/// databases all open with the main key.
fn rotation_started_before_this_field_existed() -> bool {
    true
}

/// Write the pending record atomically (write-then-rename) so a crash cannot
/// leave a truncated record. The rotation-started marker makes a truncated
/// record dangerous: it may be the only description of databases already
/// moved to the pending key.
pub(crate) fn write_pending_record(
    record_path: &Path,
    state: &PendingRotationState,
) -> Result<(), PassphraseRotationError> {
    if let Some(parent) = record_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            PassphraseRotationError::PendingRecord(format!(
                "could not create {}: {error}",
                parent.display()
            ))
        })?;
    }
    let body = serde_json::to_string_pretty(state).map_err(|error| {
        PassphraseRotationError::PendingRecord(format!("could not encode: {error}"))
    })?;
    let mut tmp_name = record_path.as_os_str().to_os_string();
    tmp_name.push(".tmp");
    let tmp_path = PathBuf::from(tmp_name);
    if let Err(error) = std::fs::write(&tmp_path, body) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(PassphraseRotationError::PendingRecord(format!(
            "could not write {}: {error}",
            tmp_path.display()
        )));
    }
    if let Err(error) = std::fs::rename(&tmp_path, record_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(PassphraseRotationError::PendingRecord(format!(
            "could not replace {} with the pending-rotation record: {error}",
            record_path.display()
        )));
    }
    Ok(())
}

pub(crate) fn read_pending_record(
    record_path: &Path,
) -> Result<Option<PendingRotationState>, PassphraseRotationError> {
    match std::fs::read_to_string(record_path) {
        Ok(body) => serde_json::from_str(&body).map(Some).map_err(|error| {
            PassphraseRotationError::PendingRecord(format!(
                "could not parse {}: {error}",
                record_path.display()
            ))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(PassphraseRotationError::PendingRecord(format!(
            "could not read {}: {error}",
            record_path.display()
        ))),
    }
}

/// Read the pending record for a destructive-action guard. A malformed record
/// is only safe to ignore when no pending key exists; otherwise the record may
/// be the only description of a rotation that already moved databases.
pub(crate) fn read_guardable_state(
    store: &dyn RotationKeyStore,
    record_path: &Path,
) -> Result<Option<PendingRotationState>, PassphraseRotationError> {
    match read_pending_record(record_path) {
        Ok(state) => Ok(state),
        Err(error) => match store.retrieve(KEY_DB_PASSPHRASE_PENDING) {
            Ok(_) => Err(error),
            Err(hkask_keystore::keychain::KeychainError::NotFound(_)) => Ok(None),
            Err(keychain_error) => Err(keychain_error.into()),
        },
    }
}

/// Refuse a destructive action until every confirmed database opens with
/// the main passphrase again. `rotation_started` is the durable warning; the
/// actual key check is authoritative because a crash may have interrupted
/// the per-database progress writes. A database that opens with neither key
/// is already a manual-recovery case, but it is still not "back on the main
/// key", so it keeps the guard closed rather than silently discarding the
/// pending intent.
pub(crate) fn ensure_pending_key_is_not_the_only_key(
    store: &dyn RotationKeyStore,
    state: &PendingRotationState,
) -> Result<(), PassphraseRotationError> {
    if !state.rotation_started {
        return Ok(());
    }
    match store.retrieve(KEY_DB_PASSPHRASE_PENDING) {
        Ok(_) => {}
        // No pending key to protect (already deleted, or never written).
        Err(hkask_keystore::keychain::KeychainError::NotFound(_)) => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    let main = store.main_passphrase()?;
    for path in &state.rotate_paths {
        if !path.is_file() {
            continue;
        }
        let path_str = path.to_string_lossy();
        if hkask_storage::verify_database_key(&path_str, main.as_str()).is_err() {
            return Err(PassphraseRotationError::RotationInProgress { path: path.clone() });
        }
    }
    Ok(())
}
