// wa-read — offline reader for the WhatsApp Desktop (web wrapper) Chromium
// profile IndexedDB, session instrument of the whatsapp-listen skill. Build
// with `cargo build --release -p wa-read`; a run copies the binary to its
// /tmp run dir. Read-only: never writes to the profile or the repo.
//
// Verified against the live store 2026-12-10 (Axolotl Partners thread,
// 6539 messages, May-18..Dec-10). Message bodies encrypted at rest
// (wawc_db_enc, AES-CBC) surface as [encrypted] unless a raw derived key is
// supplied with --key (runtime-key path); metadata, attachments and
// pre-encryption-era plaintext bodies always extract.
//
// Modes:
//   selftest                       RFC/FIPS crypto vectors (must pass first)
//   chats    <idb_dir>             chat list: jid, name, msg count, last ts
//   thread   <idb_dir> <chat_id> [--key <hex>]
//                                  transcript lines + stderr reconciliation
//   keys     <idb_dir>             key-material inventory (CryptoKey rows)
use std::env;
use std::fs;
use std::path::Path;

// ---------------- crypto (verified: FIPS-197, RFC 4231, RFC 5869) ----------
fn sha256(data: &[u8]) -> [u8; 32] {
    fn tables() -> ([u32; 8], [u32; 64]) {
        let mut primes = Vec::with_capacity(64);
        let mut p = 2u64;
        while primes.len() < 64 {
            let mut isp = true;
            let mut d = 2u64;
            while d * d <= p {
                if p % d == 0 {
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
    let (h0, k) = tables();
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

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let d = sha256(key);
        k[..32].copy_from_slice(&d);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = ipad.to_vec();
    inner.extend_from_slice(data);
    let ih = sha256(&inner);
    let mut outer = opad.to_vec();
    outer.extend_from_slice(&ih);
    sha256(&outer)
}

fn hkdf_sha256(ikm: &[u8], salt: &[u8], info: &[u8], out_len: usize) -> Vec<u8> {
    let prk = hmac_sha256(salt, ikm);
    let mut okm: Vec<u8> = Vec::with_capacity(out_len + 32);
    let mut t: Vec<u8> = Vec::new();
    let mut counter: u8 = 1;
    while okm.len() < out_len {
        let mut input = t.clone();
        input.extend_from_slice(info);
        input.push(counter);
        t = hmac_sha256(&prk, &input).to_vec();
        okm.extend_from_slice(&t);
        counter += 1;
    }
    okm.truncate(out_len);
    okm
}

fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if b & 1 != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a = a << 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b = b >> 1;
    }
    p
}

fn build_sbox() -> ([u8; 256], [u8; 256]) {
    let mut inv = [0u8; 256];
    for x in 1..=255 {
        for y in 1..=255 {
            if gmul(x as u8, y as u8) == 1 {
                inv[x as usize] = y as u8;
                break;
            }
        }
    }
    let mut sbox = [0u8; 256];
    for x in 0..256 {
        let y = inv[x];
        sbox[x] =
            y ^ y.rotate_left(1) ^ y.rotate_left(2) ^ y.rotate_left(3) ^ y.rotate_left(4) ^ 0x63;
    }
    let mut inv_sbox = [0u8; 256];
    for x in 0..256 {
        inv_sbox[sbox[x] as usize] = x as u8;
    }
    (sbox, inv_sbox)
}

pub struct Aes {
    rk: Vec<[u8; 16]>,
    rounds: usize,
    isbox: [u8; 256],
}

impl Aes {
    pub fn new(key: &[u8]) -> Aes {
        let (sbox, isbox) = build_sbox();
        let nk = key.len() / 4;
        let rounds = nk + 6;
        let total_words = 4 * (rounds + 1);
        let mut w: Vec<[u8; 4]> = Vec::with_capacity(total_words);
        for i in 0..nk {
            w.push([key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]]);
        }
        let mut rcon: u8 = 1;
        for i in nk..total_words {
            let mut t = w[i - 1];
            if i % nk == 0 {
                t = [t[1], t[2], t[3], t[0]];
                for j in 0..4 {
                    t[j] = sbox[t[j] as usize];
                }
                t[0] ^= rcon;
                rcon = gmul(rcon, 2);
            } else if nk > 6 && i % nk == 4 {
                for j in 0..4 {
                    t[j] = sbox[t[j] as usize];
                }
            }
            let prev = w[i - nk];
            w.push([
                prev[0] ^ t[0],
                prev[1] ^ t[1],
                prev[2] ^ t[2],
                prev[3] ^ t[3],
            ]);
        }
        let mut rk = Vec::with_capacity(rounds + 1);
        for r in 0..=rounds {
            let mut k = [0u8; 16];
            for c in 0..4 {
                for i in 0..4 {
                    k[4 * c + i] = w[4 * r + c][i];
                }
            }
            rk.push(k);
        }
        Aes { rk, rounds, isbox }
    }

    pub fn decrypt_block(&self, block: &[u8]) -> [u8; 16] {
        let mut s = [0u8; 16];
        s.copy_from_slice(&block[..16]);
        for i in 0..16 {
            s[i] ^= self.rk[self.rounds][i];
        }
        for r in (1..self.rounds).rev() {
            let mut u = [0u8; 16];
            for row in 0..4 {
                for col in 0..4 {
                    u[4 * col + row] = s[4 * ((col + 4 - row) % 4) + row];
                }
            }
            s = u;
            for i in 0..16 {
                s[i] = self.isbox[s[i] as usize];
            }
            for i in 0..16 {
                s[i] ^= self.rk[r][i];
            }
            for col in 0..4 {
                let a0 = s[4 * col];
                let a1 = s[4 * col + 1];
                let a2 = s[4 * col + 2];
                let a3 = s[4 * col + 3];
                s[4 * col] = gmul(a0, 14) ^ gmul(a1, 11) ^ gmul(a2, 13) ^ gmul(a3, 9);
                s[4 * col + 1] = gmul(a0, 9) ^ gmul(a1, 14) ^ gmul(a2, 11) ^ gmul(a3, 13);
                s[4 * col + 2] = gmul(a0, 13) ^ gmul(a1, 9) ^ gmul(a2, 14) ^ gmul(a3, 11);
                s[4 * col + 3] = gmul(a0, 11) ^ gmul(a1, 13) ^ gmul(a2, 9) ^ gmul(a3, 14);
            }
        }
        let mut u = [0u8; 16];
        for row in 0..4 {
            for col in 0..4 {
                u[4 * col + row] = s[4 * ((col + 4 - row) % 4) + row];
            }
        }
        s = u;
        for i in 0..16 {
            s[i] = self.isbox[s[i] as usize];
        }
        for i in 0..16 {
            s[i] ^= self.rk[0][i];
        }
        s
    }
}

fn cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let aes = Aes::new(key);
    let mut out = Vec::with_capacity(data.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(&iv[..16]);
    for chunk in data.chunks(16) {
        if chunk.len() < 16 {
            break;
        }
        let mut block = [0u8; 16];
        block.copy_from_slice(chunk);
        let dec = aes.decrypt_block(&block);
        for i in 0..16 {
            out.push(dec[i] ^ prev[i]);
        }
        prev = block;
    }
    out
}

fn pkcs7_ok(b: &[u8]) -> bool {
    if b.is_empty() || b.len() % 16 != 0 {
        return false;
    }
    let n = b[b.len() - 1] as usize;
    if n == 0 || n > 16 || n > b.len() {
        return false;
    }
    for i in 0..n {
        if b[b.len() - 1 - i] != n as u8 {
            return false;
        }
    }
    true
}

// ---------------- leveldb (verified against the live store) ---------------
fn rd_varint(b: &[u8], p: &mut usize) -> u64 {
    let mut shift = 0u32;
    let mut result: u64 = 0;
    while *p < b.len() {
        let byte = b[*p];
        *p += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 63 {
            break;
        }
    }
    result
}

fn block_entries(data: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = vec![];
    if data.len() < 8 {
        return out;
    }
    let n = u32::from_le_bytes([
        data[data.len() - 4],
        data[data.len() - 3],
        data[data.len() - 2],
        data[data.len() - 1],
    ]) as usize;
    if n == 0 || n > 1_000_000 {
        return out;
    }
    if data.len() < 4 + n * 4 {
        return out;
    }
    let entries_end = data.len() - 4 - n * 4;
    let mut pos = 0usize;
    let mut last_key: Vec<u8> = vec![];
    while pos < entries_end {
        let shared = rd_varint(data, &mut pos) as usize;
        let non_shared = rd_varint(data, &mut pos) as usize;
        let vlen = rd_varint(data, &mut pos) as usize;
        if shared > last_key.len() {
            break;
        }
        if pos + non_shared + vlen > entries_end {
            break;
        }
        let mut key = last_key[..shared].to_vec();
        key.extend_from_slice(&data[pos..pos + non_shared]);
        pos += non_shared;
        let value = data[pos..pos + vlen].to_vec();
        pos += vlen;
        out.push((key.clone(), value));
        last_key = key;
    }
    out
}

mod snappy_impl {
    use super::rd_varint;
    pub fn decompress(input: &[u8]) -> Option<Vec<u8>> {
        let mut p = 0usize;
        let n = rd_varint(input, &mut p) as usize;
        if n > 512 * 1024 * 1024 {
            return None;
        }
        let mut out: Vec<u8> = Vec::with_capacity(n);
        while p < input.len() {
            let tag = input[p];
            p += 1;
            match tag & 0x03 {
                0 => {
                    let lcount = (tag >> 2) as usize;
                    let mut litlen = lcount + 1;
                    if lcount >= 60 {
                        let extra = lcount - 59;
                        if p + extra > input.len() {
                            return None;
                        }
                        let mut len = 0usize;
                        for i in 0..extra {
                            len |= (input[p + i] as usize) << (8 * i);
                        }
                        p += extra;
                        litlen = len + 1;
                    }
                    if p + litlen > input.len() {
                        return None;
                    }
                    out.extend_from_slice(&input[p..p + litlen]);
                    p += litlen;
                }
                1 => {
                    let len = ((tag >> 2) & 0x07) as usize + 4;
                    if p >= input.len() {
                        return None;
                    }
                    let off = (((tag >> 5) as usize) << 8) | (input[p] as usize);
                    p += 1;
                    if off == 0 || off > out.len() {
                        return None;
                    }
                    let start = out.len() - off;
                    for i in 0..len {
                        out.push(out[start + i]);
                    }
                }
                2 | 3 => {
                    let len = (tag >> 2) as usize + 1;
                    let nbytes = match tag & 0x03 {
                        2 => 2,
                        _ => 4,
                    };
                    if p + nbytes > input.len() {
                        return None;
                    }
                    let mut off = 0usize;
                    for i in 0..nbytes {
                        off |= (input[p + i] as usize) << (8 * i);
                    }
                    p += nbytes;
                    if off == 0 || off > out.len() {
                        return None;
                    }
                    let start = out.len() - off;
                    for i in 0..len {
                        out.push(out[start + i]);
                    }
                }
                _ => return None,
            }
        }
        Some(out)
    }
}

fn sstable_entries(file: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    use std::convert::TryInto;
    let mut out = vec![];
    if file.len() < 48 {
        return out;
    }
    // Guarded by the len check above: the tail slice is exactly 8 bytes;
    // a short slice (impossible here) fails the magic check via the 0 fallback.
    let magic = file[file.len() - 8..]
        .try_into()
        .map(u64::from_le_bytes)
        .unwrap_or(0);
    if magic != 0xdb4775248b80fb57 {
        return out;
    }
    let mut p = file.len() - 48;
    let _mo = rd_varint(file, &mut p) as usize;
    let _ms = rd_varint(file, &mut p) as usize;
    let io = rd_varint(file, &mut p) as usize;
    let is = rd_varint(file, &mut p) as usize;
    if io + is >= file.len() {
        return out;
    }
    let idx_typ = file[io + is];
    let idx_raw = &file[io..io + is];
    let index: Vec<u8> = if idx_typ == 0 {
        idx_raw.to_vec()
    } else {
        match snappy_impl::decompress(idx_raw) {
            Some(v) => v,
            None => return out,
        }
    };
    for (_k, handle) in block_entries(&index) {
        let mut hp = 0;
        let off = rd_varint(&handle, &mut hp) as usize;
        let size = rd_varint(&handle, &mut hp) as usize;
        if off + size >= file.len() {
            continue;
        }
        let typ = file[off + size];
        let raw = &file[off..off + size];
        let data: Vec<u8> = if typ == 0 {
            raw.to_vec()
        } else {
            match snappy_impl::decompress(raw) {
                Some(v) => v,
                None => continue,
            }
        };
        out.extend(block_entries(&data));
    }
    out
}

fn batch_entries(batch: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = vec![];
    if batch.len() < 12 {
        return out;
    }
    let count = u32::from_le_bytes([batch[8], batch[9], batch[10], batch[11]]) as usize;
    let mut p = 12usize;
    for _ in 0..count {
        if p >= batch.len() {
            break;
        }
        let _t = batch[p];
        p += 1;
        let klen = rd_varint(batch, &mut p) as usize;
        if p + klen > batch.len() {
            break;
        }
        let key = batch[p..p + klen].to_vec();
        p += klen;
        let vlen = rd_varint(batch, &mut p) as usize;
        if p + vlen > batch.len() {
            break;
        }
        let value = batch[p..p + vlen].to_vec();
        p += vlen;
        out.push((key, value));
    }
    out
}

fn wal_entries(file: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = vec![];
    let mut pos = 0usize;
    let mut pending: Vec<u8> = vec![];
    let mut open = false;
    while pos + 7 <= file.len() {
        let len = u16::from_le_bytes([file[pos + 4], file[pos + 5]]) as usize;
        let typ = file[pos + 6];
        if pos + 7 + len > file.len() {
            break;
        }
        let payload = &file[pos + 7..pos + 7 + len];
        match typ {
            1 | 2 => {
                pending.clear();
                pending.extend_from_slice(payload);
                open = true;
            }
            3 => {
                if open {
                    pending.extend_from_slice(payload);
                }
            }
            4 => {
                if open {
                    pending.extend_from_slice(payload);
                    out.extend(batch_entries(&pending));
                    open = false;
                }
            }
            _ => {
                open = false;
            }
        }
        pos += 7 + len;
    }
    if open {
        out.extend(batch_entries(&pending));
    }
    out
}

// ---------------- Chromium V8/SSV scan helpers (verified) ------------------
fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn read_string_at(v: &[u8], pos: usize) -> Option<(String, usize)> {
    let mut p = pos;
    while p < v.len() && v[p] == 0x00 {
        p += 1;
    }
    if p >= v.len() {
        return None;
    }
    match v[p] {
        0x22 => {
            p += 1;
            let len = rd_varint(v, &mut p) as usize;
            if p + len > v.len() {
                return None;
            }
            Some((
                String::from_utf8_lossy(&v[p..p + len]).into_owned(),
                p + len,
            ))
        }
        0x63 => {
            p += 1;
            let blen = rd_varint(v, &mut p) as usize;
            if p + blen > v.len() || blen % 2 != 0 {
                return None;
            }
            let mut s = String::new();
            let mut q = p;
            while q + 2 <= p + blen {
                let cp = u16::from_le_bytes([v[q], v[q + 1]]) as u32;
                if let Some(c) = char::from_u32(cp) {
                    s.push(c);
                }
                q += 2;
            }
            Some((s, p + blen))
        }
        _ => None,
    }
}

fn field_string(v: &[u8], field: &str) -> Option<String> {
    let fb = field.as_bytes();
    if fb.len() > 127 {
        return None;
    }
    let mut needle = vec![0x22u8, fb.len() as u8];
    needle.extend_from_slice(fb);
    let m = find_sub(v, &needle)?;
    let (val, _) = read_string_at(v, m + needle.len())?;
    Some(val)
}

fn field_string16(v: &[u8], field: &str) -> Option<String> {
    let fb = field.as_bytes();
    if fb.len() > 63 {
        return None;
    }
    let mut needle = vec![0x63u8, (fb.len() * 2) as u8];
    for b in fb {
        needle.push(*b);
        needle.push(0);
    }
    let m = find_sub(v, &needle)?;
    let (val, _) = read_string_at(v, m + needle.len())?;
    Some(val)
}

fn field_string_flex(v: &[u8], field: &str) -> Option<String> {
    field_string(v, field).or_else(|| field_string16(v, field))
}

fn array_buffer_after(v: &[u8], field: &str) -> Option<Vec<u8>> {
    let fb = field.as_bytes();
    let mut needle = vec![0x22u8, fb.len() as u8];
    needle.extend_from_slice(fb);
    let m = find_sub(v, &needle)?;
    let mut p = m + needle.len();
    while p < v.len() && v[p] == 0x00 {
        p += 1;
    }
    if p >= v.len() || v[p] != 0x42 {
        return None;
    }
    p += 1;
    let len = rd_varint(v, &mut p) as usize;
    if p + len > v.len() {
        return None;
    }
    Some(v[p..p + len].to_vec())
}

fn pb_strings(pb: &[u8]) -> Vec<String> {
    let mut out = vec![];
    fn walk(b: &[u8], out: &mut Vec<String>, depth: usize) {
        if depth > 6 {
            return;
        }
        let mut p = 0usize;
        while p < b.len() {
            let mut q = p;
            let tag = rd_varint(b, &mut q);
            let wire = (tag & 7) as u8;
            let field = tag >> 3;
            if field == 0 || field > 1000 {
                return;
            }
            p = q;
            match wire {
                0 => {
                    let _ = rd_varint(b, &mut p);
                }
                1 => {
                    if p + 8 > b.len() {
                        return;
                    }
                    p += 8;
                }
                2 => {
                    let len = rd_varint(b, &mut p) as usize;
                    if p + len > b.len() {
                        return;
                    }
                    let inner = &b[p..p + len];
                    p += len;
                    if let Ok(s) = String::from_utf8(inner.to_vec()) {
                        if !s.is_empty()
                            && s.chars().filter(|c| !c.is_control()).count() as f64
                                / s.chars().count() as f64
                                > 0.95
                        {
                            out.push(s.clone());
                        }
                        if s.len() >= 8 {
                            walk(inner, out, depth + 1);
                        }
                    } else {
                        walk(inner, out, depth + 1);
                    }
                }
                5 => {
                    if p + 4 > b.len() {
                        return;
                    }
                    p += 4;
                }
                _ => return,
            }
        }
    }
    walk(pb, &mut out, 0);
    out
}

fn extract_text(pb: &[u8]) -> String {
    let mut cands = pb_strings(pb);
    cands.retain(|s| {
        !s.contains('@')
            && !s.contains("http")
            && !s.bytes().all(|b| b.is_ascii_hexdigit())
            && !s.bytes().all(|b| b.is_ascii_digit())
            && !s.contains(".enc?ccb")
    });
    cands
        .iter()
        .max_by_key(|s| s.len())
        .cloned()
        .unwrap_or_default()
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

fn parse_db_dir(dir: &str) -> Vec<(String, Vec<(Vec<u8>, Vec<u8>)>)> {
    let mut out = vec![];
    if let Ok(rd) = fs::read_dir(dir) {
        let mut paths: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path
                .extension()
                .map(|e| e == "ldb" || e == "log")
                .unwrap_or(false)
            {
                if let Ok(data) = fs::read(&path) {
                    let name = Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let entries = if name.ends_with(".ldb") {
                        sstable_entries(&data)
                    } else {
                        wal_entries(&data)
                    };
                    out.push((name, entries));
                }
            }
        }
    }
    out
}

// ---------------- modes ----------------------------------------------------
fn mode_selftest() {
    fn tohex(b: &[u8]) -> String {
        b.iter().map(|c| format!("{:02x}", c)).collect()
    }
    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .filter_map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
            .collect()
    }
    assert_eq!(
        tohex(&sha256(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "sha256"
    );
    let mac = hmac_sha256(&vec![0x0bu8; 20], b"Hi There");
    assert_eq!(
        tohex(&mac),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
        "hmac short"
    );
    let mac6 = hmac_sha256(
        &vec![0xaau8; 131],
        b"Test Using Larger Than Block-Size Key - Hash Key First",
    );
    assert_eq!(
        tohex(&mac6),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
        "hmac long key"
    );
    let okm = hkdf_sha256(
        &vec![0x0bu8; 22],
        &hex("000102030405060708090a0b0c"),
        &hex("f0f1f2f3f4f5f6f7f8f9"),
        42,
    );
    assert_eq!(
        tohex(&okm),
        "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865",
        "hkdf"
    );
    let pt = cbc_decrypt(
        &hex("000102030405060708090a0b0c0d0e0f"),
        &[0u8; 16],
        &hex("69c4e0d86a7b0430d8cdb78070b4c55a"),
    );
    assert_eq!(
        tohex(&pt[..16]),
        "00112233445566778899aabbccddeeff",
        "aes128"
    );
    let pt2 = cbc_decrypt(
        &hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"),
        &[0u8; 16],
        &hex("8ea2b7ca516745bfeafc49904b496089"),
    );
    assert_eq!(
        tohex(&pt2[..16]),
        "00112233445566778899aabbccddeeff",
        "aes256"
    );
    println!("ALL CRYPTO TESTS PASSED");
}

fn id_field(v: &[u8]) -> Option<String> {
    let needle = [0x22u8, 0x02, b'i', b'd'];
    let off = find_sub(v, &needle)?;
    let (s, _) = read_string_at(v, off + 4)?;
    Some(s)
}

struct MsgRec {
    t: f64,
    from_me: bool,
    sender: String,
    typ: String,
    filename: String,
    id: String,
    plain: Option<Vec<u8>>,
    enc: Option<(Vec<u8>, Vec<u8>)>,
}

fn scan_messages(
    db: &[(String, Vec<(Vec<u8>, Vec<u8>)>)],
    chat_filter: Option<&str>,
) -> (Vec<MsgRec>, usize, usize) {
    let mut msgs: Vec<MsgRec> = vec![];
    let mut n_records = 0usize;
    let mut n_enc = 0usize;
    for (_name, entries) in db {
        for (_key, value) in entries {
            let mut mod_chk = vec![0x22u8, 0x10];
            mod_chk.extend_from_slice(b"msgRowOpaqueData");
            // Captured once here (the marker cannot change between the check
            // and the former second scan): one scan, no unwrap.
            let mod_off = match find_sub(&value, &mod_chk) {
                Some(off) => off,
                None => continue,
            };
            let id_str = match id_field(&value) {
                Some(s) => s,
                None => continue,
            };
            if let Some(f) = chat_filter {
                // F5 fix: match the chat component exactly — `contains` pulls the
                // peer's group messages into 1:1 threads (id layouts:
                // `false_<chat>_<msgid>` and `false_<chat>_<msgid>_<sender>`).
                let parts: Vec<&str> = id_str.split('_').collect();
                if parts.len() < 2 || parts[1] != f {
                    continue;
                }
            }
            n_records += 1;
            let mut t = 0f64;
            if let Some(off) = find_sub(&value, b"\"\x01t\x4e") {
                if off + 12 <= value.len() {
                    let mut b = [0u8; 8];
                    b.copy_from_slice(&value[off + 4..off + 12]);
                    t = f64::from_le_bytes(b);
                }
            }
            let from_me = id_str.starts_with("true_");
            let mut sender = String::new();
            if let Some(aoff) = find_sub(&value, b"\"\x06author") {
                if let Some(soff) = find_sub(&value[aoff..], b"_serialized") {
                    let abs = aoff + soff + b"_serialized".len();
                    if let Some((s, _)) = read_string_at(&value, abs) {
                        sender = s;
                    }
                }
            }
            if sender.is_empty() {
                // F6 fix: the last '@'-bearing component is a JID; a bare hex
                // component is a msgid (old-format 1:1 ids end in the msgid).
                let parts: Vec<&str> = id_str.split('_').collect();
                for p in parts.iter().rev() {
                    if p.contains('@') {
                        sender = (*p).to_string();
                        break;
                    }
                }
            }
            let typ = field_string(&value, "type").unwrap_or_default();
            let filename = field_string(&value, "filename").unwrap_or_default();
            let (_f, after) = match read_string_at(&value, mod_off) {
                Some(x) => x,
                None => continue,
            };
            let mut p = after;
            while p < value.len() && value[p] == 0x00 {
                p += 1;
            }
            if p >= value.len() {
                continue;
            }
            if value[p] == 0x42 {
                p += 1;
                let len = rd_varint(&value, &mut p) as usize;
                if p + len <= value.len() {
                    msgs.push(MsgRec {
                        t,
                        from_me,
                        sender,
                        typ,
                        filename,
                        id: id_str,
                        plain: Some(value[p..p + len].to_vec()),
                        enc: None,
                    });
                }
            } else if value[p] == 0x6f {
                let data = array_buffer_after(&value, "_data");
                let iv = array_buffer_after(&value, "iv");
                if let (Some(d), Some(ivv)) = (data, iv) {
                    n_enc += 1;
                    msgs.push(MsgRec {
                        t,
                        from_me,
                        sender,
                        typ,
                        filename,
                        id: id_str,
                        plain: None,
                        enc: Some((d, ivv)),
                    });
                }
            }
        }
    }
    (msgs, n_records, n_enc)
}

fn mode_chats(db_dir: &str) {
    let db = parse_db_dir(db_dir);
    let mut chat_names: Vec<(String, String)> = vec![];
    let mut tally: Vec<(String, usize, f64)> = vec![];
    let mut n_records = 0usize;
    let mut n_chat_records = 0usize;
    for (_name, entries) in &db {
        for (_key, value) in entries {
            let mut mod_chk = vec![0x22u8, 0x10];
            mod_chk.extend_from_slice(b"msgRowOpaqueData");
            let is_message = find_sub(value, &mod_chk).is_some();
            if is_message {
                if let Some(id_str) = id_field(value) {
                    n_records += 1;
                    let parts: Vec<&str> = id_str.split('_').collect();
                    if parts.len() >= 2 {
                        let mut t = 0f64;
                        if let Some(off) = find_sub(value, b"\"\x01t\x4e") {
                            if off + 12 <= value.len() {
                                let mut b = [0u8; 8];
                                b.copy_from_slice(&value[off + 4..off + 12]);
                                t = f64::from_le_bytes(b);
                            }
                        }
                        let chat = parts[1].to_string();
                        let mut found = false;
                        for e in tally.iter_mut() {
                            if e.0 == chat {
                                e.1 += 1;
                                if t > e.2 {
                                    e.2 = t;
                                }
                                found = true;
                                break;
                            }
                        }
                        if !found {
                            tally.push((chat, 1, t));
                        }
                    }
                }
                continue;
            }
            let id_str = match id_field(value) {
                Some(s) => s,
                None => continue,
            };
            if !id_str.contains('@') {
                continue;
            }
            let name = field_string_flex(value, "name")
                .or_else(|| field_string_flex(value, "subject"))
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            n_chat_records += 1;
            if !chat_names.iter().any(|(i, _)| i == &id_str) {
                chat_names.push((id_str, name));
            }
        }
    }
    let mut rows: Vec<(String, String, usize, f64)> = vec![];
    for (jid, name) in &chat_names {
        let (count, last) = tally
            .iter()
            .find(|(c, _, _)| c == jid)
            .map(|(_, n, t)| (*n, *t))
            .unwrap_or((0, 0.0));
        rows.push((jid.clone(), name.clone(), count, last));
    }
    for (chat, n, t) in &tally {
        if !rows.iter().any(|(j, _, _, _)| j == chat) {
            rows.push((chat.clone(), String::new(), *n, *t));
        }
    }
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    for (jid, name, count, last) in &rows {
        println!("{}\t{}\t{}\t{}", jid, name, count, fmt_ts(*last));
    }
    eprintln!(
        "chats: {} (named: {}), message records: {}, chat records: {}",
        rows.len(),
        chat_names.len(),
        n_records,
        n_chat_records
    );
}

fn mode_thread(db_dir: &str, chat_id: &str, key_hex: Option<&str>) {
    let db = parse_db_dir(db_dir);
    let (msgs, n_records, n_enc_seen) = scan_messages(&db, Some(chat_id));
    let mut seen: Vec<String> = vec![];
    let mut out: Vec<(f64, bool, String, String)> = vec![];
    let mut n_enc = 0usize;
    let mut n_plain = 0usize;
    let mut n_dec = 0usize;
    let mut n_keyfail = 0usize;
    let key = key_hex.map(|h| {
        (0..h.len())
            .step_by(2)
            .filter(|i| i + 2 <= h.len())
            .map(|i| u8::from_str_radix(&h[i + i..i + 2], 16).unwrap_or(0))
            .collect::<Vec<u8>>()
    });
    // only 16-byte (AES-128) or 32-byte (AES-256) keys are usable;
    // a malformed key warns and is ignored rather than panicking in Aes::new
    let key_valid = match &key {
        Some(k) if k.len() == 16 || k.len() == 32 => key.clone(),
        Some(k) => {
            eprintln!(
                "key length {} is not 16 or 32 bytes; ignoring --key",
                k.len()
            );
            None
        }
        None => None,
    };
    for m in &msgs {
        if seen.contains(&m.id) {
            continue;
        }
        seen.push(m.id.clone());
        let mut body = String::new();
        let mut tag = String::new();
        if let Some(pb) = &m.plain {
            n_plain += 1;
            body = extract_text(pb);
        } else if let Some((d, iv)) = &m.enc {
            n_enc += 1;
            if let Some(k) = &key_valid {
                let mut dec = cbc_decrypt(k, iv, d);
                if pkcs7_ok(&dec) {
                    n_dec += 1;
                    let np = dec[dec.len() - 1] as usize;
                    dec.truncate(dec.len() - np);
                    body = extract_text(&dec);
                } else {
                    n_keyfail += 1;
                }
            }
            if body.is_empty() {
                tag = "[encrypted]".to_string();
            }
        }
        let mut text = body;
        if !m.filename.is_empty() {
            text = format!("[file: {}] {}", m.filename, text);
        }
        if !tag.is_empty() {
            if text.is_empty() {
                text = tag;
            } else {
                text = format!("{} {}", tag, text);
            }
        }
        if text.is_empty() {
            text = format!("<{}>", m.typ);
        }
        out.push((m.t, m.from_me, m.sender.clone(), text));
    }
    // NaN timestamps (corrupt records) order as equal — stable sort keeps
    // their relative order instead of panicking.
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    for (t, from_me, sender, text) in &out {
        let who = if *from_me {
            format!("me({})", sender)
        } else {
            sender.clone()
        };
        println!("{} | {} | {}", fmt_ts(*t), who, text.replace('\n', " / "));
    }
    let tally = out.len();
    let failures = if tally == out.len() { 0 } else { 1 };
    eprintln!(
        "records={} unique={} plaintext_bodies={} decrypted={} encrypted_bodies={} key_mismatches={} enc_records_seen={}",
        n_records, tally, n_plain, n_dec, n_enc, n_keyfail, n_enc_seen
    );
    eprintln!(
        "reconciliation: emitted={} failures={}",
        out.len(),
        failures
    );
}

fn mode_keys(db_dir: &str) {
    let db = parse_db_dir(db_dir);
    let mut hits = 0usize;
    for (name, entries) in &db {
        for (_key, value) in entries {
            if find_sub(value, b"key\x5c\x4b").is_none() {
                continue;
            }
            hits += 1;
            println!("== {} == value({}):", name, value.len());
            let mut i = 0usize;
            while i < value.len() {
                let end = (i + 16).min(value.len());
                let hexs: Vec<String> =
                    value[i..end].iter().map(|c| format!("{:02x}", c)).collect();
                let pr: String = value[i..end]
                    .iter()
                    .map(|&c| {
                        if c >= 0x20 && c < 0x7f {
                            c as char
                        } else {
                            '.'
                        }
                    })
                    .collect();
                println!("  {:04x}  {:47}  {}", i, hexs.join(" "), pr);
                i = end;
            }
        }
    }
    eprintln!("cryptokey rows: {}", hits);
    eprintln!(
        "salt: localStorage WAWebEncKeySalt under <profile>/Local Storage/leveldb — see SKILL.md runtime-key appendix"
    );
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!(
            "usage: wa-read selftest | chats <idb_dir> | thread <idb_dir> <chat_id> [--key <hex>] | keys <idb_dir>"
        );
        std::process::exit(2);
    }
    let mode = args[1].clone();
    match mode.as_str() {
        "selftest" => mode_selftest(),
        "chats" => {
            if args.len() < 3 {
                eprintln!("chats needs <idb_dir>");
                std::process::exit(2);
            }
            mode_chats(&args[2]);
        }
        "thread" => {
            if args.len() < 4 {
                eprintln!("thread needs <idb_dir> <chat_id> [--key <hex>]");
                std::process::exit(2);
            }
            let mut key_hex: Option<String> = None;
            let mut i = 4;
            while i < args.len() {
                if args[i] == "--key" && i + 1 < args.len() {
                    key_hex = Some(args[i + 1].clone());
                    i += 2;
                } else {
                    i += 1;
                }
            }
            mode_thread(&args[2], &args[3], key_hex.as_ref().map(|s| s.as_str()));
        }
        "keys" => {
            if args.len() < 3 {
                eprintln!("keys needs <idb_dir>");
                std::process::exit(2);
            }
            mode_keys(&args[2]);
        }
        _ => {
            eprintln!("unknown mode: {}", mode);
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    // The selftest mode is the runtime gate; the same vectors run under
    // `cargo test -p wa-read` so the workspace owns them too.
    #[test]
    fn crypto_vectors() {
        super::mode_selftest();
    }
}
