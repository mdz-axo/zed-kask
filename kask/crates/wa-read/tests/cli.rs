use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        loop {
            let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("wa-read-fixture-{}-{serial}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("fixture directory: {e}"),
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("clean up fixture");
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "synchronous CLI integration test on local fixtures, not an editor task"
)]
fn capture(command: &mut Command) -> Output {
    command.output().unwrap()
}

fn run(mode: &str, dir: &Path, extra: &[&str]) -> Output {
    capture(
        Command::new(env!("CARGO_BIN_EXE_wa-read"))
            .arg(mode)
            .arg(dir)
            .args(extra),
    )
}

fn receipt(out: &Output, code: i32, fields: &[&str]) {
    let stderr = std::str::from_utf8(&out.stderr).unwrap();
    let line = stderr.lines().last().unwrap();
    assert_eq!(out.status.code(), Some(code), "{stderr}");
    assert!(line.starts_with("wa-read/v1\t"), "{line}");
    for field in fields
        .iter()
        .copied()
        .chain(["coverage=historical_best_effort"])
    {
        assert!(
            line.split('\t').any(|part| part == field),
            "missing {field}: {line}"
        );
    }
}

fn crc32c(bytes: impl IntoIterator<Item = u8>) -> u32 {
    let mut crc = !0u32;
    for b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 0 {
                crc >> 1
            } else {
                (crc >> 1) ^ 0x82f63b78
            };
        }
    }
    (!crc).rotate_right(15).wrapping_add(0xa282ead8)
}

fn varint(mut n: usize, out: &mut Vec<u8>) {
    while n >= 128 {
        out.push((n as u8 & 127) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn sized(bytes: &[u8], out: &mut Vec<u8>) {
    varint(bytes.len(), out);
    out.extend_from_slice(bytes);
}

fn wal_record(kind: u8, batch: &[u8], out: &mut Vec<u8>) {
    out.extend(crc32c(std::iter::once(kind).chain(batch.iter().copied())).to_le_bytes());
    out.extend(u16::try_from(batch.len()).unwrap().to_le_bytes());
    out.push(kind);
    out.extend_from_slice(batch);
}

fn message(id: &[u8], text: Option<&[u8]>) -> Vec<u8> {
    // Serialized object fields used by the best-effort scanner.
    let mut value = b"\xff\x0fo\"\x02id\"".to_vec();
    sized(id, &mut value);
    value.extend(b"\"\x10msgRowOpaqueDataB");
    let mut pb = Vec::new();
    if let Some(text) = text {
        pb.push(0x0a);
        sized(text, &mut pb);
    }
    sized(&pb, &mut value);
    value.extend(b"{\x02");
    value
}

fn message_with_timestamp(id: &[u8], ts: [u8; 8], text: &[u8]) -> Vec<u8> {
    let mut value = b"\xff\x0fo\"\x02id\"".to_vec();
    sized(id, &mut value);
    value.extend(b"\"\x01tN");
    value.extend(ts);
    value.extend(b"\"\x10msgRowOpaqueDataB");
    let mut pb = vec![0x0a];
    sized(text, &mut pb);
    sized(&pb, &mut value);
    value.extend(b"{\x02");
    value
}

#[test]
fn distinguishes_missing_empty_and_partial() {
    let dir = Fixture::new();
    receipt(
        &run("chats", &dir.0.join("missing"), &[]),
        1,
        &["status=unreadable", "scan_issues=1"],
    );
    // A directory alone is not evidence of a readable data file.
    receipt(
        &run("chats", &dir.0, &[]),
        1,
        &["status=unreadable", "files_seen=0"],
    );
    fs::write(dir.0.join("000001.log"), []).unwrap();
    receipt(
        &run("chats", &dir.0, &[]),
        0,
        &["status=empty", "files_scanned=1", "emitted_rows=0"],
    );
    // Filesystem-level input refusal, not malformed record bytes.
    fs::create_dir(dir.0.join("000002.ldb")).unwrap();
    receipt(
        &run("chats", &dir.0, &[]),
        3,
        &[
            "status=partial",
            "files_seen=2",
            "files_scanned=1",
            "scan_issues=1",
        ],
    );
}

#[test]
fn wal_counts_unique_readable_rows_and_keeps_stable_evidence_ids() {
    let dir = Fixture::new();
    let id = b"false_fixture@chat_MSG1";
    let values = [
        message(id, None),
        message(id, Some(b"Fixture message")),
        message(b"true_fixture@chat_MSG2", None),
    ];
    let mut batch = 1u64.to_le_bytes().to_vec();
    batch.extend(4u32.to_le_bytes());
    for (i, value) in values.iter().enumerate() {
        batch.push(1);
        sized(&[b'a' + i as u8], &mut batch);
        sized(value, &mut batch);
    }
    batch.push(0);
    sized(b"obsolete", &mut batch);
    let mut log = Vec::new();
    wal_record(1, &batch, &mut log);
    fs::write(dir.0.join("000001.log"), log).unwrap();

    let out = run("thread", &dir.0, &["fixture@chat"]);
    receipt(
        &out,
        0,
        &[
            "mode=thread",
            "status=success",
            "records_scanned=4",
            "message_records=3",
            "unique_messages=2",
            "duplicate_records=1",
            "readable_messages=1",
            "metadata_only_messages=1",
            "emitted_rows=2",
        ],
    );
    let stdout = std::str::from_utf8(&out.stdout).unwrap();
    let mut lines = stdout.lines();
    assert_eq!(
        lines.next().unwrap(),
        "wa-msg-v1:96e58e1095fa81f83978018073282cb62dcd734a5bcbc74ac410c37377ec0b34\t\tincoming\tfixture@chat\treadable\t\t\tFixture message"
    );
    assert!(lines.next().unwrap().contains("\tmetadata_only\t"));
    assert!(lines.next().is_none());
    assert_eq!(out.stdout, run("thread", &dir.0, &["fixture@chat"]).stdout);
    let empty = run("thread", &dir.0, &["other@chat"]);
    receipt(
        &empty,
        0,
        &[
            "mode=thread",
            "status=empty",
            "records_scanned=4",
            "readable_messages=0",
        ],
    );
    let chats = run("chats", &dir.0, &[]);
    receipt(
        &chats,
        0,
        &[
            "mode=chats",
            "status=success",
            "readable_messages=1",
            "emitted_rows=1",
        ],
    );
    assert_eq!(chats.stdout, b"fixture@chat\t\t2\t\t1\n");
}

#[test]
fn wal_assembles_a_valid_record_across_pages() {
    let dir = Fixture::new();
    let text = vec![b'x'; 33_000];
    let value = message(b"false_fixture@chat_LONG", Some(&text));
    let mut batch = 1u64.to_le_bytes().to_vec();
    batch.extend(1u32.to_le_bytes());
    batch.push(1);
    sized(b"row", &mut batch);
    sized(&value, &mut batch);
    let (first, last) = batch.split_at(32 * 1024 - 7);
    let mut log = Vec::new();
    wal_record(2, first, &mut log);
    wal_record(4, last, &mut log);
    fs::write(dir.0.join("000001.log"), log).unwrap();
    let out = run("thread", &dir.0, &["fixture@chat"]);
    receipt(
        &out,
        0,
        &["status=success", "records_scanned=1", "readable_messages=1"],
    );
    assert_eq!(
        out.stdout
            .rsplit(|&b| b == b'\t')
            .next()
            .unwrap()
            .strip_suffix(b"\n")
            .unwrap(),
        text
    );
}

fn table_block(contents: &[u8], compression: u8, table: &mut Vec<u8>) -> Vec<u8> {
    let mut handle = Vec::new();
    varint(table.len(), &mut handle);
    varint(contents.len(), &mut handle);
    table.extend_from_slice(contents);
    table.push(compression);
    table.extend(crc32c(contents.iter().copied().chain([compression])).to_le_bytes());
    handle
}

fn one_entry_block(key: &[u8], value: &[u8]) -> Vec<u8> {
    let mut data = vec![0]; // shared prefix length
    varint(key.len(), &mut data);
    varint(value.len(), &mut data);
    data.extend_from_slice(key);
    data.extend_from_slice(value);
    data.extend([0, 0, 0, 0, 1, 0, 0, 0]); // one restart at offset zero
    data
}

fn ldb_with_timestamped_message(id: &[u8], ts: [u8; 8], text: &[u8]) -> Vec<u8> {
    let mut key = b"row".to_vec();
    key.extend(257u64.to_le_bytes()); // sequence 1, value type 1
    let mut table = Vec::new();
    let data = table_block(
        &one_entry_block(&key, &message_with_timestamp(id, ts, text)),
        0,
        &mut table,
    );
    let meta = table_block(&[0, 0, 0, 0, 1, 0, 0, 0], 0, &mut table);
    let index = table_block(&one_entry_block(&key, &data), 0, &mut table);
    let start = table.len();
    table.extend(meta);
    table.extend(index);
    table.resize(start + 40, 0);
    table.extend(0xdb4775248b80fb57u64.to_le_bytes());
    table
}

fn ldb_with_one_message(id: &[u8], text: &[u8]) -> Vec<u8> {
    let mut key = b"row".to_vec();
    key.extend(257u64.to_le_bytes()); // sequence 1, value type 1
    let mut table = Vec::new();
    let data = table_block(
        &one_entry_block(&key, &message(id, Some(text))),
        0,
        &mut table,
    );
    let meta = table_block(&[0, 0, 0, 0, 1, 0, 0, 0], 0, &mut table);
    let index = table_block(&one_entry_block(&key, &data), 0, &mut table);
    let start = table.len();
    table.extend(meta);
    table.extend(index);
    table.resize(start + 40, 0);
    table.extend(0xdb4775248b80fb57u64.to_le_bytes());
    table
}

#[test]
fn sstable_reads_a_valid_snappy_block() {
    let mut key = b"row".to_vec();
    key.extend(257u64.to_le_bytes()); // seq=1, value type=1
    let value = message(b"false_fixture@chat_MSG3", Some(b"Table message"));
    let mut data = vec![0];
    varint(key.len(), &mut data);
    varint(value.len(), &mut data);
    data.extend_from_slice(&key);
    data.extend(value);
    data.extend([0, 0, 0, 0, 1, 0, 0, 0]); // one restart at offset zero
    let mut literal = Vec::new();
    varint(data.len(), &mut literal);
    literal.extend([60 << 2, u8::try_from(data.len() - 1).unwrap()]);
    literal.extend(data);
    let mut table = Vec::new();
    let data = table_block(&literal, 1, &mut table);
    let meta = table_block(&[0, 0, 0, 0, 1, 0, 0, 0], 0, &mut table);
    let mut index = vec![0];
    varint(key.len(), &mut index);
    varint(data.len(), &mut index);
    index.extend(&key);
    index.extend(data);
    index.extend([0, 0, 0, 0, 1, 0, 0, 0]);
    let index = table_block(&index, 0, &mut table);
    let start = table.len();
    table.extend(meta);
    table.extend(index);
    table.resize(start + 40, 0);
    table.extend(0xdb4775248b80fb57u64.to_le_bytes());
    let dir = Fixture::new();
    fs::write(dir.0.join("000001.ldb"), table).unwrap();
    let out = run("thread", &dir.0, &["fixture@chat"]);
    receipt(
        &out,
        0,
        &["status=success", "files_scanned=1", "readable_messages=1"],
    );
    assert!(
        std::str::from_utf8(&out.stdout)
            .unwrap()
            .ends_with("\tTable message\n")
    );
}

#[test]
fn checks_command_arity_and_hash_selftest() {
    let dir = Fixture::new();
    let out = run("thread", &dir.0, &["fixture@chat", "extra"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(
        std::str::from_utf8(&out.stderr)
            .unwrap()
            .starts_with("usage:")
    );
    let out = capture(Command::new(env!("CARGO_BIN_EXE_wa-read")).arg("selftest"));
    assert!(out.status.success());
    assert_eq!(out.stdout, b"SHA-256 SELFTEST PASSED\n");
}

#[test]
fn sstable_footer_with_overflowing_index_handle_is_skipped() {
    // Metaindex handle varints (offset 0, size 0), then an index offset
    // varint that overflows 64 bits: nine 0xff continuation bytes plus 0x7f.
    let mut table = vec![0, 0];
    table.extend([0xff; 9]);
    table.push(0x7f);
    table.push(0x01); // index size varint
    table.resize(40, 0);
    table.extend(0xdb4775248b80fb57u64.to_le_bytes());
    let dir = Fixture::new();
    fs::write(dir.0.join("000001.ldb"), table).unwrap();
    let out = run("chats", &dir.0, &[]);
    receipt(
        &out,
        1,
        &[
            "status=unreadable",
            "files_scanned=0",
            "records_scanned=0",
            "scan_issues=1",
        ],
    );
    assert!(out.stdout.is_empty());
}

#[test]
fn wal_batch_with_overflowing_key_length_is_skipped() {
    let dir = Fixture::new();
    let mut batch = 1u64.to_le_bytes().to_vec();
    batch.extend(1u32.to_le_bytes()); // one entry
    batch.push(1); // put
    batch.extend([0xff; 9]);
    batch.push(0x01); // key length varint: u64::MAX
    let mut log = Vec::new();
    wal_record(1, &batch, &mut log);
    fs::write(dir.0.join("000001.log"), log).unwrap();
    let out = run("chats", &dir.0, &[]);
    receipt(
        &out,
        1,
        &[
            "status=unreadable",
            "files_scanned=0",
            "records_scanned=0",
            "scan_issues=1",
        ],
    );
    assert!(out.stdout.is_empty());
}

#[test]
fn oversized_body_length_surfaces_as_a_partial_scan_issue() {
    let dir = Fixture::new();
    let mut value = b"\xff\x0fo\"\x02id\"".to_vec();
    sized(b"false_mychat_X", &mut value);
    value.extend(b"\"\x10msgRowOpaqueDataB");
    value.extend([0xff; 9]);
    value.push(0x01); // body length varint: u64::MAX
    value.extend(b"{\x02");
    let mut batch = 1u64.to_le_bytes().to_vec();
    batch.extend(1u32.to_le_bytes());
    batch.push(1);
    sized(b"row", &mut batch);
    sized(&value, &mut batch);
    let mut log = Vec::new();
    wal_record(1, &batch, &mut log);
    fs::write(dir.0.join("000001.log"), log).unwrap();
    let out = run("thread", &dir.0, &["mychat"]);
    receipt(
        &out,
        3,
        &[
            "status=partial",
            "records_scanned=1",
            "message_records=1",
            "message_issues=1",
            "unique_messages=1",
            "metadata_only_messages=1",
            "emitted_rows=1",
        ],
    );
    let stdout = std::str::from_utf8(&out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    assert!(stdout.contains("\tmetadata_only\t"), "{stdout}");
}

#[test]
fn nan_timestamp_sorts_and_emits_without_panicking() {
    let dir = Fixture::new();
    let mut batch = 1u64.to_le_bytes().to_vec();
    batch.extend(2u32.to_le_bytes());
    for (id, ts) in [
        (&b"false_mychat_N"[..], [0, 0, 0, 0, 0, 0, 0xf8, 0x7f]),
        (&b"false_mychat_T"[..], [0, 0, 0, 0, 0, 0, 0xf0, 0x3f]),
    ] {
        batch.push(1);
        sized(b"row", &mut batch);
        sized(&message_with_timestamp(id, ts, b"ts"), &mut batch);
    }
    let mut log = Vec::new();
    wal_record(1, &batch, &mut log);
    fs::write(dir.0.join("000001.log"), log).unwrap();
    let out = run("thread", &dir.0, &["mychat"]);
    receipt(
        &out,
        0,
        &[
            "status=success",
            "message_records=2",
            "unique_messages=2",
            "emitted_rows=2",
        ],
    );
    let stdout = std::str::from_utf8(&out.stdout).unwrap();
    let mut lines = stdout.lines();
    let nan_row = lines.next().unwrap();
    assert!(nan_row.contains("\t\tincoming\t"), "{nan_row}");
    let timed_row = lines.next().unwrap();
    assert!(timed_row.contains("\t1970-01-01 00:00\t"), "{timed_row}");
    assert!(lines.next().is_none());
}

#[test]
fn dedup_keeps_the_wal_version_over_an_older_table() {
    let dir = Fixture::new();
    let id = b"false_mychat_D";
    let mut batch = 1u64.to_le_bytes().to_vec();
    batch.extend(1u32.to_le_bytes());
    batch.push(1);
    sized(b"row", &mut batch);
    sized(&message(id, Some(b"v2-new")), &mut batch);
    let mut log = Vec::new();
    wal_record(1, &batch, &mut log);
    fs::write(dir.0.join("000001.log"), log).unwrap();
    fs::write(
        dir.0.join("000001.ldb"),
        ldb_with_one_message(id, b"v1-old"),
    )
    .unwrap();
    let out = run("thread", &dir.0, &["mychat"]);
    receipt(
        &out,
        0,
        &[
            "status=success",
            "records_scanned=2",
            "message_records=2",
            "unique_messages=1",
            "duplicate_records=1",
            "emitted_rows=1",
        ],
    );
    let stdout = std::str::from_utf8(&out.stdout).unwrap();
    assert!(stdout.contains("v2-new"), "{stdout}");
    assert!(!stdout.contains("v1-old"), "{stdout}");
}

#[test]
fn dedup_prefers_the_newer_same_rank_edit() {
    let dir = Fixture::new();
    let id = b"false_mychat_D";
    fs::write(
        dir.0.join("000001.ldb"),
        ldb_with_timestamped_message(id, 1.0f64.to_le_bytes(), b"old-text"),
    )
    .unwrap();
    fs::write(
        dir.0.join("000002.ldb"),
        ldb_with_timestamped_message(id, 2.0f64.to_le_bytes(), b"edited-text"),
    )
    .unwrap();
    let out = run("thread", &dir.0, &["mychat"]);
    receipt(
        &out,
        0,
        &[
            "status=success",
            "message_records=2",
            "unique_messages=1",
            "duplicate_records=1",
            "emitted_rows=1",
        ],
    );
    let stdout = std::str::from_utf8(&out.stdout).unwrap();
    assert!(stdout.contains("edited-text"), "{stdout}");
    assert!(!stdout.contains("old-text"), "{stdout}");
}

#[test]
fn dedup_keeps_the_newest_table_version() {
    let dir = Fixture::new();
    let id = b"false_mychat_D";
    fs::write(
        dir.0.join("000001.ldb"),
        ldb_with_one_message(id, b"v1-old"),
    )
    .unwrap();
    fs::write(
        dir.0.join("000002.ldb"),
        ldb_with_one_message(id, b"v2-new"),
    )
    .unwrap();
    let out = run("thread", &dir.0, &["mychat"]);
    receipt(
        &out,
        0,
        &[
            "status=success",
            "records_scanned=2",
            "message_records=2",
            "unique_messages=1",
            "duplicate_records=1",
            "emitted_rows=1",
        ],
    );
    let stdout = std::str::from_utf8(&out.stdout).unwrap();
    assert!(stdout.contains("v2-new"), "{stdout}");
    assert!(!stdout.contains("v1-old"), "{stdout}");
}
