use std::{
    io,
    path::{Path, PathBuf},
};

use zlog::crash_evidence::{CrashInventoryContext, CrashInventorySource, record_inventory};

/// Record the native crash artifacts left by the previous Ardia host session.
/// The inventory is a startup snapshot; live crash watching belongs to Crashpad.
pub(crate) fn record_startup(session_id: &str) -> io::Result<()> {
    record_startup_at(session_id, pending_dir(), paths::hang_traces_dir())
}

fn record_startup_at(
    session_id: &str,
    source: CrashInventorySource,
    journal_dir: &Path,
) -> io::Result<()> {
    let context = CrashInventoryContext::new(
        session_id,
        "Zed-Kask",
        env!("CARGO_PKG_VERSION"),
        option_env!("ZED_COMMIT_SHA").unwrap_or("unknown"),
        option_env!("ZED_BUILD_ID").unwrap_or("unknown"),
        "ardia-host",
        "ardia-crashpad",
    )?;
    record_inventory(source, journal_dir, &context)
}

#[cfg(target_os = "linux")]
fn pending_dir() -> CrashInventorySource {
    pending_dir_from(dirs::config_dir())
}

#[cfg(target_os = "linux")]
fn pending_dir_from(directory: Option<PathBuf>) -> CrashInventorySource {
    match directory {
        Some(directory) => CrashInventorySource::Pending(
            directory
                .join("ardia")
                .join("Crash Reports")
                .join("pending"),
        ),
        None => CrashInventorySource::PathUnavailable,
    }
}

#[cfg(not(target_os = "linux"))]
fn pending_dir() -> CrashInventorySource {
    CrashInventorySource::Unsupported
}

#[cfg(test)]
mod tests {
    use zlog::crash_evidence::CrashInventorySource;

    #[cfg(target_os = "linux")]
    use std::path::PathBuf;

    #[cfg(target_os = "linux")]
    use super::pending_dir_from;
    use super::record_startup_at;

    #[test]
    fn adapter_records_session_build_and_ardia_source() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pending = temp.path().join("pending");
        let journal = temp.path().join("journal");
        std::fs::create_dir(&pending).expect("pending directory");
        std::fs::write(pending.join("adapter-report.dmp"), [1, 2, 3]).expect("fixture dump");

        record_startup_at(
            "adapter-session",
            CrashInventorySource::Pending(pending),
            &journal,
        )
        .expect("record through adapter");

        let contents = std::fs::read_to_string(journal.join("crash-evidence.jsonl"))
            .expect("read adapter journal");
        let record: serde_json::Value =
            serde_json::from_str(contents.lines().next().expect("one record"))
                .expect("valid adapter record");
        assert_eq!(record["attributes"]["session_id"], "adapter-session");
        assert_eq!(record["attributes"]["source"], "ardia-crashpad");
        assert_eq!(record["attributes"]["process_role"], "ardia-host");
        assert_eq!(record["resource"]["application"], "Zed-Kask");
        assert_eq!(record["resource"]["version"], env!("CARGO_PKG_VERSION"));
        assert!(record["resource"]["commit_sha"].is_string());
        assert!(record["resource"]["build_id"].is_string());
        assert_eq!(record["artifacts"][0]["report_id"], "adapter-report");
        assert_eq!(record["artifacts"][0]["size_bytes"], 3);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_pending_path_is_relative_to_the_config_directory() {
        match pending_dir_from(Some(PathBuf::from("/tmp/config"))) {
            CrashInventorySource::Pending(path) => {
                assert!(path.ends_with("ardia/Crash Reports/pending"));
            }
            _ => panic!("expected a pending path"),
        }
        assert!(matches!(
            pending_dir_from(None),
            CrashInventorySource::PathUnavailable
        ));
    }
}
