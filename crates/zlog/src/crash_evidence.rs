use std::{
    fs::{self, DirEntry},
    io,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::JsonlAppender;

const MAX_ENTRIES_PER_INVENTORY: usize = 64;
const JOURNAL_FILE_NAME: &str = "crash-evidence.jsonl";

/// The platform/adapter state for a native crash-artifact source.
pub enum CrashInventorySource {
    Unsupported,
    PathUnavailable,
    Pending(PathBuf),
}

/// Validated identity shared by every record in one crash-inventory snapshot.
pub struct CrashInventoryContext {
    session_id: String,
    application: String,
    version: String,
    commit_sha: String,
    build_id: String,
    process_role: String,
    source: String,
}

impl CrashInventoryContext {
    pub fn new(
        session_id: impl Into<String>,
        application: impl Into<String>,
        version: impl Into<String>,
        commit_sha: impl Into<String>,
        build_id: impl Into<String>,
        process_role: impl Into<String>,
        source: impl Into<String>,
    ) -> io::Result<Self> {
        Ok(Self {
            session_id: required(session_id.into(), "session_id")?,
            application: required(application.into(), "application")?,
            version: required(version.into(), "version")?,
            commit_sha: required(commit_sha.into(), "commit_sha")?,
            build_id: required(build_id.into(), "build_id")?,
            process_role: required(process_role.into(), "process_role")?,
            source: required(source.into(), "source")?,
        })
    }
}

fn required(value: String, field: &'static str) -> io::Result<String> {
    if value.trim().is_empty() {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{field} must not be blank"),
        ))
    } else {
        Ok(value)
    }
}

/// Record one bounded crash-artifact snapshot. Platform support, path
/// resolution failure, and a pending directory are deliberately distinct.
pub fn record_inventory(
    source: CrashInventorySource,
    journal_dir: &Path,
    context: &CrashInventoryContext,
) -> io::Result<()> {
    let appender = JsonlAppender::new(journal_dir.join(JOURNAL_FILE_NAME));
    match source {
        CrashInventorySource::Unsupported => {
            let record = base_record(context, None, "unsupported", 9);
            appender.append(&record)?;
            log::info!("Crash evidence inventory status=unsupported artifacts=0");
            Ok(())
        }
        CrashInventorySource::PathUnavailable => record_error(
            &appender,
            None,
            context,
            io::Error::new(
                io::ErrorKind::NotFound,
                "crash database path is unavailable",
            ),
            Vec::new(),
            0,
            0,
        ),
        CrashInventorySource::Pending(path) => record_path(&appender, &path, context),
    }
}

fn record_path(
    appender: &JsonlAppender,
    pending_dir: &Path,
    context: &CrashInventoryContext,
) -> io::Result<()> {
    let mut entries = match fs::read_dir(pending_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut record = base_record(context, Some(pending_dir), "absent", 9);
            set_artifact_fields(&mut record, Vec::new(), 0, 0, true);
            appender.append(&record)?;
            log::info!(
                "Crash evidence inventory status=absent artifacts=0 examined=0 complete=true"
            );
            return Ok(());
        }
        Err(error) => {
            return record_error(
                appender,
                Some(pending_dir),
                context,
                error,
                Vec::new(),
                0,
                0,
            );
        }
    };

    let mut artifacts = Vec::new();
    let mut observed_artifact_count = 0_usize;
    let mut examined_entry_count = 0_usize;
    let mut inventory_complete = false;
    let mut failure = None;

    while examined_entry_count < MAX_ENTRIES_PER_INVENTORY {
        let entry = match entries.next() {
            Some(Ok(entry)) => entry,
            Some(Err(error)) => {
                failure = Some(error);
                break;
            }
            None => {
                inventory_complete = true;
                break;
            }
        };
        examined_entry_count += 1;

        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                failure = Some(error);
                break;
            }
        };
        if !file_type.is_file() || !is_dump(&entry.path()) {
            continue;
        }

        observed_artifact_count += 1;
        match artifact(&entry) {
            Ok(value) => artifacts.push(value),
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }

    if let Some(error) = failure {
        return record_error(
            appender,
            Some(pending_dir),
            context,
            error,
            artifacts,
            observed_artifact_count,
            examined_entry_count,
        );
    }

    let status = if !inventory_complete {
        "truncated"
    } else if observed_artifact_count == 0 {
        "empty"
    } else {
        "ok"
    };
    let mut record = base_record(context, Some(pending_dir), status, 9);
    set_artifact_fields(
        &mut record,
        artifacts,
        observed_artifact_count,
        examined_entry_count,
        inventory_complete,
    );
    appender.append(&record)?;
    log::info!(
        "Crash evidence inventory status={} artifacts={} examined={} complete={}",
        status,
        record["artifact_count"],
        examined_entry_count,
        inventory_complete
    );
    Ok(())
}

fn record_error(
    appender: &JsonlAppender,
    pending_dir: Option<&Path>,
    context: &CrashInventoryContext,
    error: io::Error,
    artifacts: Vec<Value>,
    observed_artifact_count: usize,
    examined_entry_count: usize,
) -> io::Result<()> {
    let kind = error.kind();
    let message = error.to_string();
    let mut record = base_record(context, pending_dir, "error", 17);
    record["error"] = json!(message);
    set_artifact_fields(
        &mut record,
        artifacts,
        observed_artifact_count,
        examined_entry_count,
        false,
    );

    match appender.append(&record) {
        Ok(()) => Err(error),
        Err(append_error) => Err(io::Error::new(
            kind,
            format!("{message}; failed to append crash-evidence error record: {append_error}"),
        )),
    }
}

fn set_artifact_fields(
    record: &mut Value,
    artifacts: Vec<Value>,
    observed_total: usize,
    examined_entry_count: usize,
    inventory_complete: bool,
) {
    let included = artifacts.len();
    record["observed_artifact_count"] = json!(observed_total);
    record["total_artifact_count"] = if inventory_complete {
        json!(observed_total)
    } else {
        Value::Null
    };
    record["artifact_count"] = json!(included);
    record["omitted_count"] = if inventory_complete {
        json!(observed_total.saturating_sub(included))
    } else {
        Value::Null
    };
    record["examined_entry_count"] = json!(examined_entry_count);
    record["inventory_complete"] = json!(inventory_complete);
    record["artifacts"] = json!(artifacts);
}

fn base_record(
    context: &CrashInventoryContext,
    pending_dir: Option<&Path>,
    status: &str,
    severity_number: u64,
) -> Value {
    let recorded_at = Utc::now().to_rfc3339();
    let executable = std::env::current_exe()
        .ok()
        .map(|path| redacted_path(&path));
    let executable_status = if executable.is_some() {
        "ok"
    } else {
        "unavailable"
    };
    let pending_dir = pending_dir.map(redacted_path);

    json!({
        "schema_version": "zed-kask.crash-evidence.v1",
        "path_redaction": "home-and-external-v1",
        "kind": "crash_artifact_inventory",
        "event_name": "crash_artifact.inventory",
        "timestamp": recorded_at.as_str(),
        "observed_timestamp": recorded_at.as_str(),
        "severity_text": if severity_number >= 17 { "ERROR" } else { "INFO" },
        "severity_number": severity_number,
        "body": {"message": "Ardia crash artifact inventory"},
        "resource": {
            "application": context.application.as_str(),
            "version": context.version.as_str(),
            "commit_sha": context.commit_sha.as_str(),
            "build_id": context.build_id.as_str(),
            "pid": std::process::id(),
            "executable": executable,
            "executable_status": executable_status,
        },
        "instrumentation_scope": {"name": "zlog.crash_evidence"},
        "attributes": {
            "session_id": context.session_id.as_str(),
            "process_role": context.process_role.as_str(),
            "source": context.source.as_str(),
        },
        "status": status,
        "pending_dir": pending_dir,
        "observed_artifact_count": 0,
        "total_artifact_count": Value::Null,
        "artifact_count": 0,
        "omitted_count": Value::Null,
        "examined_entry_count": 0,
        "inventory_complete": false,
        "artifacts": [],
    })
}

fn redacted_path(path: &Path) -> String {
    if !path.is_absolute() {
        return path.to_string_lossy().into_owned();
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(relative) = path.strip_prefix(home)
    {
        return format!("~/{}", relative.to_string_lossy());
    }

    let file_name = path.file_name().map_or_else(
        || "unknown".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    format!("<external>/{file_name}")
}

fn artifact(entry: &DirEntry) -> io::Result<Value> {
    let metadata = entry.metadata()?;
    let path = entry.path();
    let report_id = path
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    let modified_at = metadata
        .modified()
        .ok()
        .map(|modified| DateTime::<Utc>::from(modified).to_rfc3339());
    let modified_at_status = if modified_at.is_some() {
        "ok"
    } else {
        "unavailable"
    };

    Ok(json!({
        "report_id": report_id,
        "path": redacted_path(&path),
        "size_bytes": metadata.len(),
        "modified_at": modified_at,
        "modified_at_status": modified_at_status,
    }))
}

fn is_dump(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == std::ffi::OsStr::new("dmp"))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::Value;

    use super::{CrashInventoryContext, CrashInventorySource, record_inventory, redacted_path};

    fn context(session_id: &str) -> CrashInventoryContext {
        CrashInventoryContext::new(
            session_id,
            "Zed-Kask",
            "1.2.3",
            "abc123",
            "build-7",
            "ardia-host",
            "ardia-crashpad",
        )
        .expect("valid inventory context")
    }

    fn records(journal_dir: &Path) -> Vec<Value> {
        std::fs::read_to_string(journal_dir.join("crash-evidence.jsonl"))
            .expect("read crash evidence journal")
            .lines()
            .map(|line| serde_json::from_str(line).expect("valid JSONL record"))
            .collect()
    }

    fn write_dump(dir: &Path, name: &str, contents: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, contents).expect("write fixture dump");
        path
    }

    #[test]
    fn inventory_associates_artifact_with_session_build_and_source() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pending = temp.path().join("pending");
        let journal = temp.path().join("journal");
        std::fs::create_dir(&pending).expect("pending directory");
        let dump = write_dump(&pending, "report-one.dmp", &[1, 2, 3, 4]);
        write_dump(&pending, "report-one.meta", b"metadata");

        record_inventory(
            CrashInventorySource::Pending(pending),
            &journal,
            &context("session-123"),
        )
        .expect("record inventory");

        let records = records(&journal);
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record["schema_version"], "zed-kask.crash-evidence.v1");
        assert_eq!(record["path_redaction"], "home-and-external-v1");
        assert_eq!(record["kind"], "crash_artifact_inventory");
        assert_eq!(record["status"], "ok");
        assert_eq!(record["inventory_complete"], true);
        assert_eq!(record["examined_entry_count"], 2);
        assert_eq!(record["severity_number"], 9);
        assert_eq!(record["attributes"]["session_id"], "session-123");
        assert_eq!(record["attributes"]["source"], "ardia-crashpad");
        assert_eq!(record["attributes"]["process_role"], "ardia-host");
        assert_eq!(record["resource"]["application"], "Zed-Kask");
        assert_eq!(record["resource"]["version"], "1.2.3");
        assert_eq!(record["resource"]["commit_sha"], "abc123");
        assert_eq!(record["resource"]["build_id"], "build-7");
        assert_eq!(record["resource"]["pid"], std::process::id());
        assert_eq!(record["resource"]["executable_status"], "ok");
        assert_eq!(record["total_artifact_count"], 1);
        assert_eq!(record["artifact_count"], 1);
        assert_eq!(record["omitted_count"], 0);
        assert_eq!(record["artifacts"][0]["report_id"], "report-one");
        assert_eq!(record["artifacts"][0]["size_bytes"], 4);
        assert_eq!(record["artifacts"][0]["path"], "<external>/report-one.dmp");
        assert_eq!(record["artifacts"][0]["modified_at_status"], "ok");
        assert!(!dump.is_relative());
    }

    #[test]
    fn absent_empty_and_unsupported_are_distinct() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pending = temp.path().join("pending");
        let journal = temp.path().join("journal");
        let context = context("session-states");

        record_inventory(
            CrashInventorySource::Pending(pending.clone()),
            &journal,
            &context,
        )
        .expect("absent inventory");
        std::fs::create_dir(&pending).expect("empty pending directory");
        record_inventory(CrashInventorySource::Pending(pending), &journal, &context)
            .expect("empty inventory");
        record_inventory(CrashInventorySource::Unsupported, &journal, &context)
            .expect("unsupported inventory");

        let records = records(&journal);
        let statuses: Vec<_> = records
            .iter()
            .map(|record| record["status"].as_str().expect("status string"))
            .collect();
        assert_eq!(statuses, ["absent", "empty", "unsupported"]);
    }

    #[test]
    fn inventory_is_bounded() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pending = temp.path().join("pending");
        let journal = temp.path().join("journal");
        std::fs::create_dir(&pending).expect("pending directory");
        for index in 0..65 {
            write_dump(&pending, &format!("report-{index}.dmp"), &[index as u8]);
        }

        record_inventory(
            CrashInventorySource::Pending(pending),
            &journal,
            &context("session-bounded"),
        )
        .expect("bounded inventory");

        let records = records(&journal);
        let record = &records[0];
        assert_eq!(record["status"], "truncated");
        assert_eq!(record["inventory_complete"], false);
        assert_eq!(record["examined_entry_count"], 64);
        assert_eq!(record["observed_artifact_count"], 64);
        assert_eq!(record["total_artifact_count"], Value::Null);
        assert_eq!(record["artifact_count"], 64);
        assert_eq!(record["omitted_count"], Value::Null);
        assert_eq!(record["artifacts"].as_array().map(Vec::len), Some(64));
    }

    #[test]
    fn exactly_at_cap_is_conservatively_incomplete() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pending = temp.path().join("pending");
        let journal = temp.path().join("journal");
        std::fs::create_dir(&pending).expect("pending directory");
        for index in 0..64 {
            write_dump(&pending, &format!("report-{index}.dmp"), &[index as u8]);
        }

        record_inventory(
            CrashInventorySource::Pending(pending),
            &journal,
            &context("session-exact-cap"),
        )
        .expect("exact-cap inventory");

        let records = records(&journal);
        let record = &records[0];
        assert_eq!(record["status"], "truncated");
        assert_eq!(record["inventory_complete"], false);
        assert_eq!(record["examined_entry_count"], 64);
        assert_eq!(record["observed_artifact_count"], 64);
        assert_eq!(record["total_artifact_count"], Value::Null);
        assert_eq!(record["artifact_count"], 64);
        assert_eq!(record["omitted_count"], Value::Null);
    }

    #[test]
    fn read_failures_are_returned_and_recorded() {
        let temp = tempfile::tempdir().expect("tempdir");
        let pending = temp.path().join("pending");
        let journal = temp.path().join("journal");
        std::fs::write(&pending, b"not a directory").expect("blocking file");

        assert!(
            record_inventory(
                CrashInventorySource::Pending(pending),
                &journal,
                &context("session-error"),
            )
            .is_err()
        );

        let records = records(&journal);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["status"], "error");
        assert_eq!(records[0]["severity_number"], 17);
        assert!(
            records[0]["error"]
                .as_str()
                .is_some_and(|message| !message.is_empty())
        );
    }

    #[test]
    fn path_redaction_preserves_relative_locators_without_absolute_paths() {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .expect("HOME required for redaction test");
        let home_dump = home.join("Crashes").join("report.dmp");
        assert_eq!(redacted_path(&home_dump), "~/Crashes/report.dmp");
        assert_eq!(
            redacted_path(Path::new("relative/report.dmp")),
            "relative/report.dmp"
        );

        let external = Path::new("/tmp/report.dmp");
        let expected = if external.starts_with(&home) {
            "~/report.dmp".to_string()
        } else {
            "<external>/report.dmp".to_string()
        };
        assert_eq!(redacted_path(external), expected);
    }

    #[test]
    fn path_unavailable_is_an_error_not_unsupported() {
        let temp = tempfile::tempdir().expect("tempdir");
        let journal = temp.path().join("journal");

        assert!(
            record_inventory(
                CrashInventorySource::PathUnavailable,
                &journal,
                &context("session-unavailable"),
            )
            .is_err()
        );

        let records = records(&journal);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["status"], "error");
        assert_eq!(records[0]["pending_dir"], Value::Null);
        assert!(
            records[0]["error"]
                .as_str()
                .is_some_and(|message| message.contains("unavailable"))
        );
    }

    #[test]
    fn blank_context_is_rejected() {
        let result = CrashInventoryContext::new(
            "",
            "Zed-Kask",
            "1.2.3",
            "abc123",
            "build-7",
            "ardia-host",
            "ardia-crashpad",
        );
        assert!(result.is_err());
    }
}
