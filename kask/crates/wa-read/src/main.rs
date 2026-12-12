//! Read-only historical/best-effort extraction from an offline LevelDB copy.
mod storage;

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::Path;
use std::process::ExitCode;
use std::sync::OnceLock;

use storage::{length, take, varint};

fn sha256(data: &[u8]) -> [u8; 32] {
    fn tables() -> ([u32; 8], [u32; 64]) {
        let mut primes = Vec::with_capacity(64);
        let mut p = 2u64;
        while primes.len() < 64 {
            let mut isp = true;
            let mut d = 2u64;
            while d * d <= p {
                if p.is_multiple_of(d) {
                    isp = false;
                    break;
                }
                d += 1;
            }
            if isp {
                primes.push(p);
            }
            p += 1;
        }
        let mut h = [0u32; 8];
        for i in 0..8 {
            let x = (primes[i] as f64).sqrt();
            h[i] = ((x - x.floor()) * 4294967296.0) as u32;
        }
        let mut k = [0u32; 64];
        for i in 0..64 {
            let x = (primes[i] as f64).cbrt();
            k[i] = ((x - x.floor()) * 4294967296.0) as u32;
        }
        (h, k)
    }
    static TABLES: OnceLock<([u32; 8], [u32; 64])> = OnceLock::new();
    let &(h0, k) = TABLES.get_or_init(tables);
    let mut h = h0;
    let bitlen = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bitlen.to_be_bytes());
    let mut w = [0u32; 64];
    for chunk in msg.chunks(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(s0.wrapping_add(maj));
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn fmt_ts(t: f64) -> String {
    let secs = t.trunc() as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, mo, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        y,
        mo,
        d,
        rem / 3600,
        (rem % 3600) / 60
    )
}

const MESSAGE: &[u8] = b"\"\x10msgRowOpaqueData";
const WIRE: &str = "wa-read/v1";

fn after<'a>(bytes: &'a [u8], marker: &[u8]) -> Option<&'a [u8]> {
    let pos = bytes.windows(marker.len()).position(|w| w == marker)?;
    Some(&bytes[pos + marker.len()..])
}

fn tagged(bytes: &[u8]) -> Option<(u8, &[u8])> {
    let pos = bytes.iter().position(|&b| b != 0)?;
    let (&tag, rest) = bytes[pos..].split_first()?;
    Some((tag, rest))
}

fn string(bytes: &[u8]) -> Option<String> {
    let (tag, mut rest) = tagged(bytes)?;
    let len = length(&mut rest)?;
    if len > 16 * 1024 {
        return None;
    }
    let raw = take(&mut rest, len)?;
    match tag {
        b'"' => Some(raw.iter().copied().map(char::from).collect()),
        b'S' => Some(std::str::from_utf8(raw).ok()?.to_owned()),
        b'c' if len.is_multiple_of(2) => {
            let words = raw
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
            char::decode_utf16(words)
                .collect::<Result<String, _>>()
                .ok()
        }
        _ => None,
    }
}

fn field(bytes: &[u8], name: &str) -> Option<String> {
    let mut marker = vec![b'"', name.len() as u8];
    marker.extend_from_slice(name.as_bytes());
    after(bytes, &marker).and_then(string).or_else(|| {
        marker.clear();
        marker.extend_from_slice(&[b'c', (name.len() * 2) as u8]);
        marker.extend(name.bytes().flat_map(|b| [b, 0]));
        string(after(bytes, &marker)?)
    })
}

// This is the pre-existing body heuristic, not a schema-aware Protobuf decode.
// Retain only the best borrowed candidate instead of copying every string.
fn body_text<'a>(mut bytes: &'a [u8], depth: usize, best: &mut &'a str) -> Option<()> {
    while !bytes.is_empty() {
        let tag = varint(&mut bytes)?;
        if !(1..=1000).contains(&(tag >> 3)) {
            return None;
        }
        match tag & 7 {
            0 => {
                varint(&mut bytes)?;
            }
            1 => {
                take(&mut bytes, 8)?;
            }
            2 => {
                let len = length(&mut bytes)?;
                let piece = take(&mut bytes, len)?;
                if let Ok(s) = std::str::from_utf8(piece)
                    && !s.is_empty()
                    && s.len() >= best.len()
                    && !s.trim().is_empty()
                    && !s.contains('@')
                    && !s.contains("http")
                    && !s.bytes().all(|b| b.is_ascii_hexdigit())
                    && !s.contains(".enc?ccb")
                {
                    let (printable, total) = s.chars().fold((0, 0), |(p, t), ch| {
                        (p + usize::from(!ch.is_control()), t + 1)
                    });
                    if printable * 100 > total * 95 {
                        *best = s;
                    }
                }
                if depth < 6 && piece.len() >= 8 {
                    // A length-delimited field can be ordinary text or opaque bytes.
                    let mut nested = *best;
                    if body_text(piece, depth + 1, &mut nested).is_some() {
                        *best = nested;
                    }
                }
            }
            5 => {
                take(&mut bytes, 4)?;
            }
            _ => return None,
        }
    }
    Some(())
}

enum Body {
    MetadataOnly,
    Encrypted,
    Readable(String),
}

impl Body {
    fn state(&self) -> &'static str {
        match self {
            Self::Readable(_) => "readable",
            Self::Encrypted => "encrypted",
            Self::MetadataOnly => "metadata_only",
        }
    }

    fn rank(&self) -> u8 {
        match self {
            Self::Readable(_) => 2,
            Self::Encrypted => 1,
            Self::MetadataOnly => 0,
        }
    }
}

struct Message {
    timestamp: Option<f64>,
    from_me: bool,
    sender: String,
    kind: String,
    filename: String,
    body: Body,
}

fn timestamp(bytes: &[u8]) -> Option<f64> {
    let raw = after(bytes, b"\"\x01tN")?.first_chunk::<8>()?;
    let t = f64::from_le_bytes(*raw);
    (-62_135_596_800.0..253_402_300_800.0)
        .contains(&t)
        .then_some(t)
}

fn buffer_field(bytes: &[u8], marker: &[u8]) -> bool {
    let Some((b'B', mut rest)) = after(bytes, marker).and_then(tagged) else {
        return false;
    };
    length(&mut rest).is_some_and(|len| len > 0 && len <= rest.len())
}

fn message(bytes: &[u8], id: &str, envelope: &[u8]) -> (Message, bool) {
    let (body, issue) = match tagged(envelope) {
        Some((b'B', mut rest)) => {
            let mut text = "";
            match length(&mut rest)
                .and_then(|len| take(&mut rest, len))
                .and_then(|pb| body_text(pb, 0, &mut text))
            {
                Some(()) if !text.is_empty() => (Body::Readable(text.to_owned()), false),
                Some(()) => (Body::MetadataOnly, false),
                None => (Body::MetadataOnly, true),
            }
        }
        Some((b'o', object))
            if buffer_field(object, b"\"\x05_data") && buffer_field(object, b"\"\x02iv") =>
        {
            (Body::Encrypted, false)
        }
        _ => (Body::MetadataOnly, true),
    };
    let sender = after(bytes, b"\"\x06author")
        .and_then(|tail| after(tail, b"_serialized"))
        .and_then(string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            id.rsplit('_')
                .find(|p| p.contains('@'))
                .unwrap_or("")
                .to_owned()
        });
    (
        Message {
            timestamp: timestamp(bytes),
            from_me: id.starts_with("true_"),
            sender,
            kind: field(bytes, "type").unwrap_or_default(),
            filename: field(bytes, "filename").unwrap_or_default(),
            body,
        },
        issue,
    )
}

fn chat_id(id: &str) -> Option<&str> {
    let mut fields = id.splitn(4, '_');
    match fields.next()? {
        "true" | "false" => (),
        _ => return None,
    }
    let chat = fields.next()?;
    let message = fields.next()?;
    (!chat.is_empty() && !message.is_empty()).then_some(chat)
}

#[derive(Default)]
struct Extraction {
    names: BTreeMap<String, String>,
    messages: HashMap<String, Message>,
    message_records: usize,
    message_issues: usize,
}

impl Extraction {
    fn visit(&mut self, value: &[u8], filter: Option<&str>) {
        if let Some(envelope) = after(value, MESSAGE) {
            let Some(id) = field(value, "id") else {
                self.message_issues += 1;
                return;
            };
            let Some(chat) = chat_id(&id) else {
                self.message_issues += 1;
                return;
            };
            if filter.is_some_and(|only| only != chat) {
                return;
            }
            self.message_records += 1;
            let (mut row, issue) = message(value, &id, envelope);
            self.message_issues += usize::from(issue);
            self.messages
                .entry(id)
                .and_modify(|existing| {
                    // Same-rank edits (e.g. a corrected message) must
                    // replace the older record; a strictly better body
                    // rank still wins regardless of timestamp.
                    let replace = row.body.rank() > existing.body.rank()
                        || (row.body.rank() == existing.body.rank()
                            && match (existing.timestamp, row.timestamp) {
                                (Some(old), Some(new)) => new > old,
                                (None, Some(_)) => true,
                                _ => false,
                            });
                    if replace {
                        std::mem::swap(existing, &mut row);
                    }
                })
                .or_insert(row);
        } else if filter.is_none()
            && let Some(id) = field(value, "id").filter(|s| s.contains('@'))
            && let Some(name) = field(value, "name")
                .or_else(|| field(value, "subject"))
                .filter(|s| !s.is_empty())
        {
            self.names.entry(id).or_insert(name);
        }
    }
}

fn hex_sha256(bytes: &[u8]) -> String {
    sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn evidence_id(id: &str) -> String {
    let mut data = b"wa-read/message/v1\0".to_vec();
    data.extend_from_slice(id.as_bytes());
    format!("wa-msg-v1:{}", hex_sha256(&data))
}

fn cell(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.extend(c.escape_unicode()),
            c => out.push(c),
        }
    }
    out
}

fn time_cell(t: Option<f64>) -> String {
    t.map(fmt_ts).unwrap_or_default()
}

fn write_rows(
    extracted: &Extraction,
    thread: bool,
    out: &mut impl io::Write,
    emitted: &mut usize,
) -> io::Result<()> {
    if thread {
        let mut messages: Vec<_> = extracted.messages.iter().collect();
        messages.sort_unstable_by(|(a_id, a), (b_id, b)| {
            match (a.timestamp, b.timestamp) {
                (Some(a), Some(b)) => a.total_cmp(&b),
                (a, b) => a.is_some().cmp(&b.is_some()),
            }
            .then(a_id.cmp(b_id))
        });
        for (id, row) in messages {
            let text = match &row.body {
                Body::Readable(text) => text,
                Body::Encrypted => "[encrypted]",
                Body::MetadataOnly => "",
            };
            writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                evidence_id(id),
                time_cell(row.timestamp),
                if row.from_me { "outgoing" } else { "incoming" },
                cell(&row.sender),
                row.body.state(),
                cell(&row.kind),
                cell(&row.filename),
                cell(text)
            )?;
            *emitted += 1;
        }
    } else {
        let mut chats: BTreeMap<&str, (usize, usize, Option<f64>)> = extracted
            .names
            .keys()
            .map(|id| (id.as_str(), (0, 0, None)))
            .collect();
        for (id, row) in &extracted.messages {
            if let Some(chat) = chat_id(id) {
                let (count, readable, last) = chats.entry(chat).or_default();
                *count += 1;
                *readable += usize::from(matches!(row.body, Body::Readable(_)));
                if let Some(t) = row.timestamp {
                    *last = Some(last.map_or(t, |old| old.max(t)));
                }
            }
        }
        let mut chats: Vec<_> = chats.into_iter().collect();
        chats.sort_by_key(|&(_, (count, _, _))| std::cmp::Reverse(count));
        for (id, (count, readable, last)) in chats {
            let name = extracted.names.get(id).map_or("", String::as_str);
            writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}",
                cell(id),
                cell(name),
                count,
                time_cell(last),
                readable
            )?;
            *emitted += 1;
        }
    }
    out.flush()
}

fn run(dir: &Path, chat: Option<&str>) -> ExitCode {
    let mut extracted = Extraction::default();
    let scan = storage::scan(dir, |value| extracted.visit(value, chat));
    let mut emitted = 0;
    let output = write_rows(
        &extracted,
        chat.is_some(),
        &mut io::stdout().lock(),
        &mut emitted,
    );
    let output_issues = usize::from(output.is_err());
    if let Err(error) = output {
        eprintln!("wa-read issue: stdout: {error}");
    }
    let issues = scan.issues + extracted.message_issues + output_issues;
    let (status, code) = if scan.files_scanned == 0 && scan.records_scanned == 0 {
        ("unreadable", 1)
    } else if issues > 0 {
        ("partial", 3)
    } else if emitted == 0 {
        ("empty", 0)
    } else {
        ("success", 0)
    };
    let encrypted = extracted
        .messages
        .values()
        .filter(|m| matches!(m.body, Body::Encrypted))
        .count();
    let readable = extracted
        .messages
        .values()
        .filter(|m| matches!(m.body, Body::Readable(_)))
        .count();
    let unique = extracted.messages.len();
    let records = extracted.message_records;
    eprintln!(
        "{WIRE}\tmode={}\tcoverage=historical_best_effort\tstatus={status}\tfiles_seen={}\tfiles_scanned={}\trecords_scanned={}\tscan_issues={}\tmessage_records={records}\tmessage_issues={}\tunique_messages={unique}\tduplicate_records={}\treadable_messages={readable}\tencrypted_messages={encrypted}\tmetadata_only_messages={}\temitted_rows={emitted}\toutput_issues={output_issues}",
        if chat.is_some() { "thread" } else { "chats" },
        scan.files_seen,
        scan.files_scanned,
        scan.records_scanned,
        scan.issues,
        extracted.message_issues,
        records - unique,
        unique - encrypted - readable
    );
    ExitCode::from(code)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).take(4).collect();
    match args.as_slice() {
        [mode] if mode == "selftest" => {
            if hex_sha256(b"abc")
                == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            {
                println!("SHA-256 SELFTEST PASSED");
                ExitCode::SUCCESS
            } else {
                eprintln!("SHA-256 SELFTEST FAILED");
                ExitCode::FAILURE
            }
        }
        [mode, dir] if mode == "chats" => run(Path::new(dir), None),
        [mode, dir, chat] if mode == "thread" && chat.to_str().is_some_and(|s| !s.is_empty()) => {
            run(Path::new(dir), chat.to_str())
        }
        _ => {
            eprintln!("usage: wa-read selftest | chats <idb_dir> | thread <idb_dir> <chat_id>");
            ExitCode::from(2)
        }
    }
}
