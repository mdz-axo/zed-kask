use std::{
    fs::OpenOptions,
    io::{self, Write},
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

/// An append-only JSON Lines writer that preserves existing records and
/// returns encoding, open, write, and flush failures to its caller. Appenders
/// are serialized within this process; cross-process writers need external
/// coordination.
pub struct JsonlAppender {
    path: PathBuf,
}

impl JsonlAppender {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn append(&self, value: &serde_json::Value) -> io::Result<()> {
        // Encode and delimit before opening the file so each record is offered
        // to the OS as one contiguous buffer rather than separate JSON/newline writes.
        let mut encoded = serde_json::to_vec(value)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        encoded.push(b'\n');

        let _guard = append_lock();
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        write_record(&mut file, &encoded)
    }
}

fn append_lock() -> MutexGuard<'static, ()> {
    static APPEND_LOCK: Mutex<()> = Mutex::new(());
    match APPEND_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            log::warn!("JSONL append lock poisoned; recovering the writer lock");
            poisoned.into_inner()
        }
    }
}

fn write_record<W: Write>(writer: &mut W, encoded: &[u8]) -> io::Result<()> {
    writer.write_all(encoded)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, sync::Arc};

    use super::{JsonlAppender, write_record};
    use serde_json::json;

    #[test]
    fn appends_without_truncating_and_escapes_newlines() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("nested").join("events.jsonl");
        let appender = JsonlAppender::new(&path);

        appender
            .append(&json!({"kind": "first", "text": "line one\nline two"}))
            .expect("first append");
        appender
            .append(&json!({"kind": "second"}))
            .expect("second append");

        let contents = std::fs::read_to_string(&path).expect("read JSONL");
        let lines: Vec<_> = contents.lines().collect();
        assert_eq!(lines.len(), 2, "each value occupies one physical line");
        let first: serde_json::Value = serde_json::from_str(lines[0]).expect("first JSON value");
        let second: serde_json::Value = serde_json::from_str(lines[1]).expect("second JSON value");
        assert_eq!(first["kind"], "first");
        assert_eq!(first["text"], "line one\nline two");
        assert_eq!(second["kind"], "second");
    }

    #[test]
    fn open_failures_are_returned() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("events.jsonl");
        std::fs::create_dir(&path).expect("directory blocks file creation");
        let appender = JsonlAppender::new(&path);

        assert!(appender.append(&json!({"kind": "blocked"})).is_err());
    }

    struct FailingWriter {
        fail_write: bool,
        fail_flush: bool,
    }

    impl std::io::Write for FailingWriter {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            if self.fail_write {
                Err(std::io::Error::other("injected write failure"))
            } else {
                Ok(buffer.len())
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.fail_flush {
                Err(std::io::Error::other("injected flush failure"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn write_and_flush_failures_are_returned() {
        let mut write_failure = FailingWriter {
            fail_write: true,
            fail_flush: false,
        };
        assert!(write_record(&mut write_failure, b"{}").is_err());

        let mut flush_failure = FailingWriter {
            fail_write: false,
            fail_flush: true,
        };
        assert!(write_record(&mut flush_failure, b"{}").is_err());
    }

    #[test]
    fn concurrent_appenders_preserve_complete_records() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("events.jsonl");
        let appender = Arc::new(JsonlAppender::new(&path));
        let mut workers = Vec::new();

        for thread_index in 0..8_u64 {
            let appender = Arc::clone(&appender);
            workers.push(std::thread::spawn(move || {
                for index in 0..25_u64 {
                    let payload = "x".repeat(4096);
                    appender
                        .append(&json!({
                            "thread": thread_index,
                            "index": index,
                            "payload": payload,
                        }))
                        .expect("concurrent append");
                }
            }));
        }
        for worker in workers {
            worker.join().expect("writer thread");
        }

        let contents = std::fs::read_to_string(&path).expect("read concurrent JSONL");
        let lines: Vec<_> = contents.lines().collect();
        assert_eq!(lines.len(), 200);
        let mut identities = HashSet::new();
        for line in lines {
            let record: serde_json::Value =
                serde_json::from_str(line).expect("complete concurrent JSON record");
            identities.insert((record["thread"].as_u64(), record["index"].as_u64()));
        }
        assert_eq!(identities.len(), 200);
    }
}
