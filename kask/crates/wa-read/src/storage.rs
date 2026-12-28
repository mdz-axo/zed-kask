//! Bounded physical LevelDB scan; no MANIFEST or logical snapshot semantics.
//!
//! ## Reference models
//!
//! - **On-disk SSTable & WAL framing:** Google LevelDB `doc/table_format.md`
//!   and `doc/log_format.md` (varint encoding, 32 KiB WAL blocks, restart-point
//!   prefix compression).
//! - **Block decompression:** Google Snappy `format_description.txt`.
//! - **IndexedDB value payloads:** Chromium Blink `SerializedScriptValue` /
//!   V8 serialization wire format (implemented std-only for read-only offline
//!   extraction; none of these format specs are carried in `zk-ref-open`).
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const MIB: usize = 1024 * 1024;
const GIB: usize = 1024 * MIB;
const MAX_FILES: usize = 4096;
const MAX_FILE: usize = 64 * MIB;
const MAX_INPUT: usize = 2 * GIB;
const MAX_DECODED: usize = 2 * GIB;
const MAX_RECORDS: usize = 5_000_000;
const MAX_BLOCK: usize = 8 * MIB;
const MAX_KEY: usize = 64 * 1024;
const MAX_VALUE: usize = 4 * MIB;
const WAL_BLOCK: usize = 32 * 1024;

pub(crate) fn take<'a>(bytes: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (head, tail) = bytes.split_at_checked(len)?;
    *bytes = tail;
    Some(head)
}

pub(crate) fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut n = 0;
    for shift in (0..64).step_by(7) {
        let (&b, tail) = bytes.split_first()?;
        *bytes = tail;
        if shift == 63 && b > 1 {
            return None;
        }
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return Some(n);
        }
    }
    None
}

pub(crate) fn length(bytes: &mut &[u8]) -> Option<usize> {
    usize::try_from(u32::try_from(varint(bytes)?).ok()?).ok()
}

fn u32_le(bytes: &[u8]) -> usize {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
}

type Parsed<T> = Result<T, &'static str>;
const INVALID: &str = "invalid or incomplete LevelDB structure";

fn debit(left: &mut usize, n: usize, reason: &'static str) -> Parsed<()> {
    *left = left.checked_sub(n).ok_or(reason)?;
    Ok(())
}

fn snappy(mut bytes: &[u8], n: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(n);
    while let Some((&tag, tail)) = bytes.split_first() {
        bytes = tail;
        let code = usize::from(tag >> 2);
        let kind = tag & 3;
        if kind == 0 {
            let len = if code < 60 {
                code + 1
            } else {
                let mut raw = [0; 4];
                raw[..code - 59].copy_from_slice(take(&mut bytes, code - 59)?);
                u32_le(&raw).checked_add(1)?
            };
            if len > n - out.len() {
                return None;
            }
            out.extend_from_slice(take(&mut bytes, len)?);
        } else {
            let (len, offset) = if kind == 1 {
                (
                    4 + (code & 7),
                    ((code >> 3) << 8) | usize::from(take(&mut bytes, 1)?[0]),
                )
            } else {
                let width = if kind == 2 { 2 } else { 4 };
                let mut raw = [0; 4];
                raw[..width].copy_from_slice(take(&mut bytes, width)?);
                (code + 1, u32_le(&raw))
            };
            if len > n - out.len() || offset == 0 || offset > out.len() {
                return None;
            }
            for _ in 0..len {
                out.push(out[out.len() - offset]);
            }
        }
    }
    (out.len() == n).then_some(out)
}

fn masked_crc32c(parts: &[&[u8]]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut crc = i as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = (crc >> 1) ^ (0x82f63b78 & 0u32.wrapping_sub(crc & 1));
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    let mut crc = !0u32;
    for &part in parts {
        for &b in part {
            crc = (crc >> 8) ^ TABLE[((crc as u8) ^ b) as usize];
        }
    }
    (!crc).rotate_right(15).wrapping_add(0xa282ead8)
}

fn block<'a>(
    file: &'a [u8],
    handle: &mut &[u8],
    budget: &mut usize,
) -> Parsed<(std::ops::Range<usize>, Cow<'a, [u8]>)> {
    let off = usize::try_from(varint(handle).ok_or(INVALID)?).map_err(|_| INVALID)?;
    let size = usize::try_from(varint(handle).ok_or(INVALID)?).map_err(|_| INVALID)?;
    if size > MAX_BLOCK {
        return Err("SSTable block size limit");
    }
    let mut data = file.get(off..).ok_or(INVALID)?;
    let mut raw = take(&mut data, size).ok_or(INVALID)?;
    let trailer = take(&mut data, 5).ok_or(INVALID)?;
    // Charge checksum work too, before reading or decoding the payload.
    debit(budget, size, "scan work byte budget")?;
    if masked_crc32c(&[raw, &trailer[..1]]) != u32_le(&trailer[1..]) as u32 {
        return Err("SSTable checksum mismatch");
    }
    let decoded = match trailer[0] {
        0 => Cow::Borrowed(raw),
        1 => {
            let n = length(&mut raw).ok_or(INVALID)?;
            if n > MAX_BLOCK {
                return Err("Snappy decoded block size limit");
            }
            debit(budget, n, "scan work byte budget")?;
            Cow::Owned(snappy(raw, n).ok_or("invalid Snappy block")?)
        }
        _ => return Err("unsupported SSTable compression"),
    };
    Ok((off..off + size + 5, decoded))
}

fn block_entries(data: &[u8], mut row: impl FnMut(&[u8], &[u8]) -> Parsed<()>) -> Parsed<()> {
    let (body, count) = data
        .split_at_checked(data.len().checked_sub(4).ok_or(INVALID)?)
        .ok_or(INVALID)?;
    let count = u32_le(count);
    let restart_bytes = count.checked_mul(4).ok_or(INVALID)?;
    let (mut entries, restarts) = body
        .split_at_checked(body.len().checked_sub(restart_bytes).ok_or(INVALID)?)
        .ok_or(INVALID)?;
    let mut restarts = restarts.chunks_exact(4).map(u32_le).peekable();
    if restarts.peek() != Some(&0) {
        return Err(INVALID);
    }
    if entries.is_empty() {
        return if count == 1 { Ok(()) } else { Err(INVALID) };
    }
    let end = entries.len();
    let mut key = Vec::new();
    while !entries.is_empty() {
        let pos = end - entries.len();
        let shared = length(&mut entries).ok_or(INVALID)?;
        let suffix = length(&mut entries).ok_or(INVALID)?;
        let value = length(&mut entries).ok_or(INVALID)?;
        if let Some(&restart) = restarts.peek() {
            if restart < pos || (restart == pos && shared != 0) {
                return Err(INVALID);
            }
            if restart == pos {
                restarts.next();
            }
        }
        if shared > key.len() || suffix > MAX_KEY - shared || value > MAX_VALUE {
            return Err("invalid SSTable entry or entry size limit");
        }
        key.truncate(shared);
        key.extend_from_slice(take(&mut entries, suffix).ok_or(INVALID)?);
        row(&key, take(&mut entries, value).ok_or(INVALID)?)?;
    }
    if restarts.next().is_some() {
        Err(INVALID)
    } else {
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Scan {
    pub(crate) files_seen: usize,
    pub(crate) files_scanned: usize,
    pub(crate) records_scanned: usize,
    pub(crate) issues: usize,
}

impl Scan {
    fn issue(&mut self, path: &Path, error: impl std::fmt::Display) {
        self.issues += 1;
        eprintln!("wa-read issue: {path:?}: {error}");
    }
}

struct Reader<F> {
    scan: Scan,
    work: usize,
    remaining: usize,
    visit: F,
}

impl<F: FnMut(&[u8])> Reader<F> {
    fn row(&mut self, key: &[u8], value: Option<&[u8]>) -> Parsed<()> {
        debit(&mut self.remaining, 1, "scan record budget")?;
        debit(
            &mut self.work,
            key.len() + value.map_or(0, <[u8]>::len),
            "scan work byte budget",
        )?;
        self.scan.records_scanned += 1;
        if let Some(value) = value {
            (self.visit)(value);
        }
        Ok(())
    }

    fn table(&mut self, file: &[u8]) -> Parsed<()> {
        let (data, footer) = file
            .split_at_checked(file.len().checked_sub(48).ok_or(INVALID)?)
            .ok_or(INVALID)?;
        if footer[40..] != 0xdb4775248b80fb57u64.to_le_bytes() {
            return Err(INVALID);
        }
        let mut handles = &footer[..40];
        // Metaindex payload is not used by a physical data scan.
        varint(&mut handles).ok_or(INVALID)?;
        varint(&mut handles).ok_or(INVALID)?;
        let (index_range, index) = block(data, &mut handles, &mut self.work)?;
        let mut last_end = 0;
        block_entries(&index, |_, mut handle| {
            let mut offset = handle;
            if varint(&mut offset).ok_or(INVALID)? < last_end as u64 {
                return Err(INVALID);
            }
            let (range, contents) = block(&data[..index_range.start], &mut handle, &mut self.work)?;
            if !handle.is_empty() {
                return Err(INVALID);
            }
            last_end = range.end;
            block_entries(&contents, |key, value| {
                let (_, trailer) = key
                    .split_at_checked(key.len().checked_sub(8).ok_or(INVALID)?)
                    .ok_or(INVALID)?;
                match trailer[0] {
                    0 if value.is_empty() => self.row(key, None),
                    1 => self.row(key, Some(value)),
                    _ => Err(INVALID),
                }
            })
        })
    }

    fn batch(&mut self, mut batch: &[u8]) -> Parsed<()> {
        let count = u32_le(&take(&mut batch, 12).ok_or(INVALID)?[8..]);
        if count > self.remaining {
            return Err("scan record budget");
        }
        for _ in 0..count {
            let kind = take(&mut batch, 1).ok_or(INVALID)?[0];
            let key = sized(&mut batch, MAX_KEY)?;
            let value = match kind {
                0 => None,
                1 => Some(sized(&mut batch, MAX_VALUE)?),
                _ => return Err(INVALID),
            };
            self.row(key, value)?;
        }
        if batch.is_empty() {
            Ok(())
        } else {
            Err(INVALID)
        }
    }

    fn wal(&mut self, file: &[u8]) -> Parsed<()> {
        let mut pending = None::<Vec<u8>>;
        for mut page in file.chunks(WAL_BLOCK) {
            while !page.is_empty() {
                if page.len() < 7 || page[..7] == [0; 7] {
                    if page.iter().any(|&b| b != 0) {
                        return Err(INVALID);
                    }
                    break;
                }
                let header = take(&mut page, 7).ok_or(INVALID)?;
                let len = usize::from(u16::from_le_bytes([header[4], header[5]]));
                let payload = take(&mut page, len).ok_or(INVALID)?;
                if masked_crc32c(&[&header[6..], payload]) != u32_le(header) as u32 {
                    return Err("WAL checksum mismatch");
                }
                match (header[6], &mut pending) {
                    (1, None) => self.batch(payload)?,
                    (2, None) => pending = Some(payload.to_vec()),
                    (kind @ (3 | 4), Some(batch)) => {
                        if payload.len() > MAX_BLOCK - batch.len() {
                            return Err("WAL batch size limit");
                        }
                        batch.extend_from_slice(payload);
                        if kind == 4 {
                            self.batch(batch)?;
                            pending = None;
                        }
                    }
                    _ => return Err(INVALID),
                }
            }
        }
        if pending.is_none() {
            Ok(())
        } else {
            Err(INVALID)
        }
    }
}

fn sized<'a>(bytes: &mut &'a [u8], max: usize) -> Parsed<&'a [u8]> {
    let len = length(bytes).ok_or(INVALID)?;
    if len > max {
        return Err("WAL entry size limit");
    }
    take(bytes, len).ok_or(INVALID)
}

fn read_file(entry: &fs::DirEntry, input: &mut usize) -> Result<Vec<u8>, String> {
    if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
        return Err("not a regular file".into());
    }
    let file = File::open(entry.path()).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let limit = MAX_FILE.min(*input);
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err("not a regular file, or input byte limit exceeded".into());
    }
    // Debit bytes even if read_to_end returns an I/O error. Reserve one lookahead
    // byte inside the total budget when possible, to detect growth past the cap.
    let cap = (limit + 1).min(*input);
    let mut data = Vec::new();
    let result = file.take(cap as u64).read_to_end(&mut data);
    *input -= data.len();
    result.map_err(|e| e.to_string())?;
    if data.len() > limit || data.len() as u64 != meta.len() || data.len() == cap && cap == limit {
        return Err("file size changed or input byte budget reached".into());
    }
    Ok(data)
}

pub(crate) fn scan(dir: &Path, visit: impl FnMut(&[u8])) -> Scan {
    let mut reader = Reader {
        scan: Scan::default(),
        work: MAX_DECODED,
        remaining: MAX_RECORDS,
        visit,
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            reader.scan.issue(dir, error);
            return reader.scan;
        }
    };
    let mut files = Vec::new();
    for (i, entry) in entries.enumerate() {
        if i == MAX_FILES {
            reader.scan.issue(
                dir,
                "directory entry budget; refusing an order-dependent subset",
            );
            return reader.scan;
        }
        match entry {
            Ok(entry)
                if entry
                    .path()
                    .extension()
                    .is_some_and(|e| e == "ldb" || e == "sst" || e == "log") =>
            {
                files.push(entry)
            }
            Ok(_) => (),
            Err(error) => reader.scan.issue(dir, error),
        }
    }
    // Newest-first read order: the WAL holds the newest writes and LevelDB
    // file numbers grow with time, so both logs and tables descending makes
    // first-seen tie-breaking keep the newest version (GI-193).
    let mut logs = Vec::new();
    let mut tables = Vec::new();
    for entry in files {
        if entry.path().extension().is_some_and(|e| e == "log") {
            logs.push(entry);
        } else {
            tables.push(entry);
        }
    }
    logs.sort_by_key(|entry| std::cmp::Reverse(entry.file_name()));
    tables.sort_by_key(|entry| std::cmp::Reverse(entry.file_name()));
    logs.append(&mut tables);
    let files = logs;
    reader.scan.files_seen = files.len();
    if files.is_empty() {
        reader.scan.issue(dir, "no supported LevelDB data files");
    }
    let mut input = MAX_INPUT;
    for entry in files {
        let path = entry.path();
        let result = read_file(&entry, &mut input).and_then(|data| {
            if path.extension().is_some_and(|e| e == "log") {
                reader.wal(&data)
            } else {
                reader.table(&data)
            }
            .map_err(str::to_owned)
        });
        match result {
            Ok(()) => reader.scan.files_scanned += 1,
            Err(error) => reader.scan.issue(&path, error),
        }
    }
    reader.scan
}
