//! The GGUF writer — spike 2's proven byte-exact patch primitive
//! plus the block codecs the edit leg needs (Q8_0, F16, BF16, F32) and the
//! strided-column addressing of the DME anchor surface.
//!
//! Provenance (measured live 2026-11-06, spike 2, against the real
//! lmstudio-community Qwen3.5-0.8B files): the Q8_0 dequant→requant round
//! trip is exactly lossless — the requant floor is 0.0, i.e. this codec is
//! bit-compatible with ggml's — and the patched-file primitive round-trips
//! byte-identically outside the edited region. Edit fidelity: Q8_0
//! ~1.5e-3 rel, F16 2.1e-4, BF16 1.5e-3.
//!
//! The Q8_0 edit keeps each block's ORIGINAL scale when the edited values
//! still fit inside it (unedited elements then requant idempotently); only
//! blocks whose amax grew re-scale — the minimal-collateral codec.
//!
//! The anchor surface this module addresses: a "channel" is a torch-COLUMN
//! of a down projection (`blk.{L}.ffn_down.weight`, ggml
//! [ne0=input_dim, ne1=1024]); the 1024-dim direction is subtracted from
//! the channel's 1024 strided elements — element (r, j) sits at
//! `r * ne0 + j` in the row-major store. The canonical edit is 2 layers ×
//! 64 channels × 1024 weights = 131,072 weights. The general form is the
//! weighted-column rank-one edit W <- W - alpha * dir * k^T: the channel
//! mask is the indicator special case (weight 1.0);
//! `subtract_dense_columns` carries arbitrary per-column weights
//! (zero-weight columns untouched, so an all-zero trigger is a no-op).
//!
//! Failures are typed (`GgufError`) — the crate's discipline; an
//! unsupported storage type is a refusal, never an approximation.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::gguf::{
    self, GGML_BF16, GGML_F16, GGML_F32, GGML_Q8_0, GGUF_MAGIC, GgufError, GgufMeta, GgufTensor,
};

impl GgufTensor {
    /// Exact byte length of the tensor's data region, from the reader's
    /// one exact-size table (`gguf::exact_nbytes`). Unsupported
    /// storage types fail loudly — the writer never approximates a size.
    pub fn nbytes(&self) -> Result<u64, GgufError> {
        gguf::exact_nbytes(self.ggml_type, self.nelements()).ok_or(GgufError::UnsupportedType {
            ty: self.ggml_type,
            op: "nbytes",
        })
    }
}

// ---------- minimal GGUF v3 emission (F32 tensors) ----------

/// One metadata value for the minimal writer. The adapter producer needs
/// strings, u32/u64 and f32; a wider GGUF serialization surface would be
/// an unused API (the deletion test).
#[derive(Debug, Clone, Copy)]
pub enum GgufKvValue<'a> {
    Str(&'a str),
    U32(u32),
    U64(u64),
    F32(f32),
}

/// One F32 tensor for the minimal writer. `dims` are GGUF/ggml order
/// (ne0, ne1, ...), and `data` is the row-major payload with ne0 fastest.
#[derive(Debug, Clone, Copy)]
pub struct GgufF32Tensor<'a> {
    pub name: &'a str,
    pub dims: &'a [u64],
    pub data: &'a [f32],
}

const GGUF_VALUE_U32: u32 = 4;
const GGUF_VALUE_F32: u32 = 6;
const GGUF_VALUE_STRING: u32 = 8;
const GGUF_VALUE_U64: u32 = 10;

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_string(out: &mut Vec<u8>, value: &str) {
    push_u64(out, value.len() as u64);
    out.extend_from_slice(value.as_bytes());
}

fn push_kv(out: &mut Vec<u8>, key: &str, value: GgufKvValue<'_>) {
    push_string(out, key);
    match value {
        GgufKvValue::Str(v) => {
            push_u32(out, GGUF_VALUE_STRING);
            push_string(out, v);
        }
        GgufKvValue::U32(v) => {
            push_u32(out, GGUF_VALUE_U32);
            push_u32(out, v);
        }
        GgufKvValue::U64(v) => {
            push_u32(out, GGUF_VALUE_U64);
            push_u64(out, v);
        }
        GgufKvValue::F32(v) => {
            push_u32(out, GGUF_VALUE_F32);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// Write a new file without clobbering an existing one. The bytes go to a
/// same-directory temporary file, are synced, then atomically linked into
/// place under the final name; a failed write leaves no partial artifact
/// at that name. The temporary file is removed on drop.
pub fn write_new_file(path: &Path, bytes: &[u8]) -> Result<(), GgufError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(path)
        .map_err(|error| GgufError::Io(error.error))?;
    Ok(())
}

/// Emit a GGUF v3 file containing only F32 tensors. It refuses an
/// existing output and checks every tensor's element count. The caller
/// owns the semantic contract (architecture, adapter keys, names and
/// dimensions); this function owns only the byte container.
pub fn write_f32_gguf(
    path: &Path,
    metadata: &[(&str, GgufKvValue<'_>)],
    tensors: &[GgufF32Tensor<'_>],
) -> Result<(), GgufError> {
    for (key, value) in metadata {
        if *key == "general.alignment" {
            match value {
                GgufKvValue::U32(32) => {}
                _ => {
                    return Err(GgufError::Malformed {
                        reason: "the minimal writer emits 32-byte alignment; general.alignment must be U32(32)"
                            .into(),
                    });
                }
            }
        }
    }
    let mut names = BTreeSet::new();
    for t in tensors {
        if !names.insert(t.name) {
            return Err(GgufError::Malformed {
                reason: format!("duplicate tensor name {:?}", t.name),
            });
        }
        if t.name.is_empty() || t.name.as_bytes().contains(&0) {
            return Err(GgufError::Malformed {
                reason: format!("invalid tensor name {:?}", t.name),
            });
        }
        if t.dims.is_empty() || t.dims.len() > 8 || t.dims.contains(&0) {
            return Err(GgufError::Tensor {
                name: t.name.into(),
                reason: format!("invalid dimensions {:?}", t.dims),
            });
        }
        let expected: u64 = t.dims.iter().product();
        if expected != t.data.len() as u64 {
            return Err(GgufError::Tensor {
                name: t.name.into(),
                reason: format!(
                    "{} f32 values but dimensions {:?} require {expected}",
                    t.data.len(),
                    t.dims
                ),
            });
        }
        if t.data.iter().any(|v| !v.is_finite()) {
            return Err(GgufError::Tensor {
                name: t.name.into(),
                reason: "non-finite f32 payload".into(),
            });
        }
    }

    let alignment = 32u64;
    let mut header = Vec::new();
    push_u32(&mut header, GGUF_MAGIC);
    push_u32(&mut header, 3);
    push_u64(&mut header, tensors.len() as u64);
    push_u64(&mut header, metadata.len() as u64);
    for (key, value) in metadata {
        push_kv(&mut header, key, *value);
    }

    let mut data = Vec::new();
    let mut offsets = Vec::with_capacity(tensors.len());
    for t in tensors {
        let offset = data.len() as u64;
        offsets.push(offset);
        for v in t.data {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let padded = data.len().div_ceil(alignment as usize) * alignment as usize;
        data.resize(padded, 0);
    }

    for (t, offset) in tensors.iter().zip(offsets) {
        push_string(&mut header, t.name);
        push_u32(&mut header, t.dims.len() as u32);
        for d in t.dims {
            push_u64(&mut header, *d);
        }
        push_u32(&mut header, GGML_F32);
        push_u64(&mut header, offset);
    }
    let data_start = header.len().div_ceil(alignment as usize) * alignment as usize;
    header.resize(data_start, 0);

    let mut bytes = Vec::with_capacity(header.len() + data.len());
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(&data);
    write_new_file(path, &bytes)
}

// ---------- half codecs (no external crates; pinned by spike 2) ----------

pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) & 1) as u32;
    let exp = ((bits >> 10) & 0x1f) as u32;
    let frac = (bits & 0x3ff) as u32;
    match exp {
        0 => {
            if frac == 0 {
                if sign == 1 { -0.0 } else { 0.0 }
            } else {
                let mut f = frac as f32 / 1024.0;
                f *= 2f32.powi(-14);
                if sign == 1 { -f } else { f }
            }
        }
        0x1f => {
            if frac == 0 {
                if sign == 1 {
                    f32::NEG_INFINITY
                } else {
                    f32::INFINITY
                }
            } else {
                f32::NAN
            }
        }
        _ => {
            let e = exp as i32 - 15;
            let m = 1.0 + frac as f32 / 1024.0;
            let v = m * 2f32.powi(e);
            if sign == 1 { -v } else { v }
        }
    }
}

/// Round-to-nearest via an f64 intermediate (round-trip error measured
/// ~2.1e-4 relative on the real `blk.15.ffn_down.weight` values).
fn f32_to_f16_bits(x: f32) -> u16 {
    let x = x as f64;
    if x.is_nan() {
        return 0x7e00;
    }
    if x == 0.0 {
        return if x.is_sign_negative() { 0x8000 } else { 0x0000 };
    }
    let sign: u16 = if x < 0.0 { 0x8000 } else { 0x0000 };
    let a = x.abs();
    let bits: u16;
    if a > 65504.0 {
        bits = 0x7bff; // saturate to max f16
    } else if a < 2f64.powi(-14) {
        // subnormal (or flush to zero): value = q * 2^-24, q in [0, 1023]
        let q = (a * 2f64.powi(24)).round() as u16;
        if q > 1023 {
            return sign | 0x0400; // rounded up into the smallest normal
        }
        bits = q;
    } else {
        // normal: a = m * 2^e with m in [1, 2), e in [-14, 15]
        let e = a.log2().floor() as i32;
        let m = a / 2f64.powi(e);
        let mut frac = ((m - 1.0) * 1024.0).round() as i32;
        let mut e = e;
        if frac >= 1024 {
            frac = 0;
            e += 1;
        }
        let exp = (e + 15) as u16;
        bits = (exp << 10) | (frac as u16);
    }
    sign | bits
}

pub fn bf16_to_f32(bits: u16) -> f32 {
    f32::from_bits((((bits as u32) & 0x8000) << 16) | (((bits as u32) & 0x7fff) << 16))
}

fn f32_to_bf16_bits(x: f32) -> u16 {
    if x.is_nan() {
        return 0x7fc0;
    }
    let b = x.to_bits();
    let mut out = b >> 16;
    let round = b & 0xffff;
    if round > 0x8000 || (round == 0x8000 && (out & 1) == 1) {
        out += 1;
    }
    out as u16
}

// ---------- raw tensor IO (the byte-exact patch primitive) ----------

/// Streaming SHA-256 of a file (receipt provenance).
pub fn sha256_file(path: &Path) -> Result<String, GgufError> {
    Ok(hkask_types::hashing::sha256_file(path)?)
}

/// Read one tensor's exact data region.
pub fn read_tensor_bytes(
    path: &Path,
    meta: &GgufMeta,
    t: &GgufTensor,
) -> Result<Vec<u8>, GgufError> {
    let mut f = std::fs::File::open(path)?;
    let pos = meta
        .data_start
        .checked_add(t.offset)
        .ok_or_else(|| GgufError::Tensor {
            name: t.name.clone(),
            reason: "tensor byte offset overflows u64".into(),
        })?;
    let mut raw = vec![0u8; t.nbytes()? as usize];
    f.seek(SeekFrom::Start(pos))?;
    f.read_exact(&mut raw)?;
    Ok(raw)
}

/// Read one named tensor and dequantize it to f32 values in GGUF's
/// `ne0`-contiguous order.
pub fn read_f32_tensor(path: &Path, meta: &GgufMeta, name: &str) -> Result<Vec<f32>, GgufError> {
    let tensor = meta.tensor(name).ok_or_else(|| GgufError::Tensor {
        name: name.to_string(),
        reason: "tensor not found".into(),
    })?;
    let bytes = read_tensor_bytes(path, meta, tensor)?;
    dequant(tensor.ggml_type, &bytes, tensor.nelements() as usize)
}

/// Write `bytes` over one tensor's region of an existing copy of the
/// file. Byte-identity outside the written region holds by construction
/// (an in-place overwrite — spike 2's primitive).
pub fn write_tensor_bytes(
    path: &Path,
    meta: &GgufMeta,
    t: &GgufTensor,
    bytes: &[u8],
) -> Result<(), GgufError> {
    if bytes.len() as u64 != t.nbytes()? {
        return Err(GgufError::Tensor {
            name: t.name.clone(),
            reason: format!(
                "patched byte length {} != tensor byte length {}",
                bytes.len(),
                t.nbytes()?
            ),
        });
    }
    let pos = meta
        .data_start
        .checked_add(t.offset)
        .ok_or_else(|| GgufError::Tensor {
            name: t.name.clone(),
            reason: "tensor byte offset overflows u64".into(),
        })?;
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(pos))?;
    f.write_all(bytes)?;
    Ok(())
}

// ---------- codecs ----------

const Q8_BLOCK: usize = 32;
const Q8_BLOCK_BYTES: usize = 2 + Q8_BLOCK;

pub fn dequant_q8_0(data: &[u8], n_elem: usize) -> Vec<f32> {
    let n_blocks = n_elem.div_ceil(Q8_BLOCK);
    let mut out = Vec::with_capacity(n_elem);
    for b in 0..n_blocks {
        let base = b * Q8_BLOCK_BYTES;
        let d = f16_to_f32(u16::from_le_bytes([data[base], data[base + 1]]));
        for i in 0..Q8_BLOCK {
            let q = data[base + 2 + i] as i8;
            out.push(d * f32::from(q));
        }
    }
    out.truncate(n_elem);
    out
}

/// ggml's quantize_row_q8_0: d = amax / 127 (f16-rounded, as ggml dequants
/// it), q = round(w / d), clamped to ±127. Bit-compatible with ggml —
/// requant of a dequantized block reproduces it exactly (the 0.0 floor,
/// measured on the real Q8_0 file in spike 2 and pinned by the live gate
/// test).
pub fn requant_q8_0(values: &[f32]) -> Vec<u8> {
    let n_blocks = values.len().div_ceil(Q8_BLOCK);
    let mut out = vec![0u8; n_blocks * Q8_BLOCK_BYTES];
    for b in 0..n_blocks {
        let block = &values[b * Q8_BLOCK..((b + 1) * Q8_BLOCK).min(values.len())];
        let amax: f32 = block.iter().map(|v| v.abs()).fold(0.0, f32::max);
        let d = amax / 127.0;
        let d_f16 = f32_to_f16_bits(d);
        let d_eff = f16_to_f32(d_f16);
        out[b * Q8_BLOCK_BYTES] = (d_f16 & 0xff) as u8;
        out[b * Q8_BLOCK_BYTES + 1] = (d_f16 >> 8) as u8;
        for i in 0..Q8_BLOCK {
            let w = *block.get(i).unwrap_or(&0.0);
            let q: i8 = if d_eff == 0.0 {
                0
            } else {
                (w / d_eff).round().clamp(-127.0, 127.0) as i8
            };
            out[b * Q8_BLOCK_BYTES + 2 + i] = q as u8;
        }
    }
    out
}

/// Dequantize a whole tensor of any supported type to f32.
pub fn dequant(ty: u32, data: &[u8], n_elem: usize) -> Result<Vec<f32>, GgufError> {
    let need = match ty {
        GGML_F32 => n_elem.checked_mul(4),
        GGML_F16 | GGML_BF16 => n_elem.checked_mul(2),
        GGML_Q8_0 => n_elem.div_ceil(Q8_BLOCK).checked_mul(Q8_BLOCK_BYTES),
        _ => return Err(GgufError::UnsupportedType { ty, op: "dequant" }),
    }
    .ok_or_else(|| GgufError::Malformed {
        reason: format!("dequant byte size overflow for {n_elem} elements"),
    })?;
    if data.len() < need {
        return Err(GgufError::Malformed {
            reason: format!(
                "dequant buffer too small: {} bytes < {need} required for {n_elem} elements",
                data.len()
            ),
        });
    }
    match ty {
        GGML_F32 => {
            let mut out = Vec::with_capacity(n_elem);
            for chunk in data[..need].chunks_exact(4) {
                out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            Ok(out)
        }
        GGML_F16 => Ok(data[..need]
            .chunks_exact(2)
            .map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]])))
            .collect()),
        GGML_BF16 => Ok(data[..need]
            .chunks_exact(2)
            .map(|c| bf16_to_f32(u16::from_le_bytes([c[0], c[1]])))
            .collect()),
        GGML_Q8_0 => Ok(dequant_q8_0(data, n_elem)),
        _ => unreachable!(),
    }
}

/// Requantize f32 values back to the tensor's storage type.
pub fn requant(ty: u32, values: &[f32]) -> Result<Vec<u8>, GgufError> {
    match ty {
        GGML_F32 => Ok(values.iter().flat_map(|v| v.to_le_bytes()).collect()),
        GGML_F16 => Ok(values
            .iter()
            .flat_map(|v| f32_to_f16_bits(*v).to_le_bytes())
            .collect()),
        GGML_BF16 => Ok(values
            .iter()
            .flat_map(|v| f32_to_bf16_bits(*v).to_le_bytes())
            .collect()),
        GGML_Q8_0 => Ok(requant_q8_0(values)),
        ty => Err(GgufError::UnsupportedType { ty, op: "requant" }),
    }
}

// ---------- the weighted-column rank-one edit (the DME anchor addressing) ----------

/// Channel selection: `count` torch-columns spread evenly across the
/// input dim `ne0` (the anchor's 64 channels over the 1024-wide input).
/// In-bounds by assertion — the caller owns the counts.
pub fn spread_channels(ne0: usize, count: usize) -> Vec<usize> {
    assert!(
        count > 0 && count <= ne0,
        "channel count {count} outside the input dim {ne0}"
    );
    if count == ne0 {
        (0..ne0).collect()
    } else {
        (0..count).map(|i| i * ne0 / count).collect()
    }
}

/// The per-layer fidelity record of one strided-column edit.
#[derive(Debug, Clone, Copy, Default)]
pub struct StridedEditStats {
    pub weights_touched: u64,
    pub changed_weights_post_codec: u64,
    pub max_col_norm_drift_pct: f64,
    pub blocks_touched: u64,
    pub blocks_rescaled: u64,
    pub unedited_elements_changed: u64,
    pub edit_delta_l2: f64,
    pub roundtrip_rel_l2: f64,
    pub roundtrip_max_abs: f64,
}

/// Subtract `alpha * dir` from the strided elements of the selected
/// torch-columns of one tensor's raw bytes, returning the patched bytes
/// and the fidelity stats — the channel-mask form of the rank-one edit.
///
/// Q8_0 uses the minimal-collateral codec: each touched block keeps its
/// ORIGINAL scale while the edited values still fit inside it (so
/// unedited elements requant idempotently); only blocks whose amax grew
/// re-scale. F16/BF16 edit directly in half precision (no collateral by
/// construction — every element keeps its own storage).
///
/// The channel mask is the indicator special case of the dense trigger
/// (`subtract_dense_columns`): column weight 1.0 on the selected channels.
pub fn subtract_strided_columns(
    raw: &[u8],
    ty: u32,
    n_elem: usize,
    ne0: usize,
    ne1: usize,
    channels: &BTreeSet<usize>,
    alpha: f32,
    dir: &[f32],
) -> Result<(Vec<u8>, StridedEditStats), GgufError> {
    let cols: BTreeMap<usize, f32> = channels.iter().map(|&j| (j, 1.0f32)).collect();
    edit_weighted_columns(raw, ty, n_elem, ne0, ne1, &cols, alpha, dir)
}

/// The dense-trigger rank-one edit `W <- W - alpha * dir * k^T`
/// (`rank_one_edit_action`): the direction `dir` (output space, ne1) is
/// subtracted from each torch-column scaled by the trigger weight `k[j]`
/// (input space, ne0). Zero-weight columns are skipped, so an all-zero
/// trigger is a byte-identical no-op — and `alpha * k[j] * dir[r]`
/// reduces bit-exactly to the strided form on an indicator trigger
/// (`alpha * 1.0 == alpha` in f32).
pub fn subtract_dense_columns(
    raw: &[u8],
    ty: u32,
    n_elem: usize,
    ne0: usize,
    ne1: usize,
    k: &[f32],
    alpha: f32,
    dir: &[f32],
) -> Result<(Vec<u8>, StridedEditStats), GgufError> {
    if k.len() != ne0 {
        return Err(GgufError::Malformed {
            reason: format!("trigger dim {} != input dim {ne0}", k.len()),
        });
    }
    let cols: BTreeMap<usize, f32> = k
        .iter()
        .enumerate()
        .filter(|(_, w)| **w != 0.0)
        .map(|(j, w)| (j, *w))
        .collect();
    edit_weighted_columns(raw, ty, n_elem, ne0, ne1, &cols, alpha, dir)
}

fn edit_weighted_columns(
    raw: &[u8],
    ty: u32,
    n_elem: usize,
    ne0: usize,
    ne1: usize,
    cols: &BTreeMap<usize, f32>,
    alpha: f32,
    dir: &[f32],
) -> Result<(Vec<u8>, StridedEditStats), GgufError> {
    if dir.len() != ne1 {
        return Err(GgufError::Malformed {
            reason: format!("direction dim {} != output dim {ne1}", dir.len()),
        });
    }
    match ty {
        GGML_Q8_0 => edit_q8_weighted(raw, n_elem, ne0, cols, alpha, dir),
        GGML_F16 | GGML_BF16 => edit_half_weighted(raw, ty, n_elem, ne0, cols, alpha, dir),
        ty => Err(GgufError::UnsupportedType {
            ty,
            op: "strided edit",
        }),
    }
}

fn edit_q8_weighted(
    raw: &[u8],
    n_elem: usize,
    ne0: usize,
    cols: &BTreeMap<usize, f32>,
    alpha: f32,
    dir: &[f32],
) -> Result<(Vec<u8>, StridedEditStats), GgufError> {
    if !n_elem.is_multiple_of(Q8_BLOCK) {
        return Err(GgufError::Malformed {
            reason: format!("q8_0 tensor element count {n_elem} is not a multiple of {Q8_BLOCK}"),
        });
    }
    let w0 = dequant(GGML_Q8_0, raw, n_elem)?;
    let mut w = w0.clone();
    let mut delta_sq = 0.0f64;
    for (&j, &wj) in cols {
        for r in 0..dir.len() {
            let idx = r * ne0 + j;
            let d = alpha * wj * dir[r];
            w[idx] -= d;
            if !w[idx].is_finite() {
                return Err(GgufError::Malformed {
                    reason: format!("non-finite weight at element {idx} during q8_0 edit"),
                });
            }
            delta_sq += f64::from(d) * f64::from(d);
        }
    }

    let mut patched = raw.to_vec();
    let mut blocks_touched = 0u64;
    let mut blocks_rescaled = 0u64;
    let mut processed = std::collections::HashSet::<usize>::new();
    for (&j, _) in cols {
        for r in 0..dir.len() {
            let idx = r * ne0 + j;
            let b = idx / Q8_BLOCK;
            if !processed.insert(b) {
                continue; // already requantized this block
            }
            let base = b * Q8_BLOCK_BYTES;
            let start = b * Q8_BLOCK;
            // keep the original block scale when the edited values still fit
            let d_orig = f16_to_f32(u16::from_le_bytes([patched[base], patched[base + 1]]));
            if !d_orig.is_finite() {
                return Err(GgufError::Malformed {
                    reason: format!("non-finite q8_0 scale in block {b}"),
                });
            }
            let mut amax_new: f32 = 0.0;
            for k in 0..Q8_BLOCK {
                let val = w[start + k];
                if !val.is_finite() {
                    return Err(GgufError::Malformed {
                        reason: format!("non-finite weight in q8_0 block {b}"),
                    });
                }
                amax_new = amax_new.max(val.abs());
            }
            let mut d_eff = d_orig;
            if amax_new > d_orig * 127.0 {
                let d_new = f32_to_f16_bits(amax_new / 127.0);
                patched[base] = (d_new & 0xff) as u8;
                patched[base + 1] = (d_new >> 8) as u8;
                d_eff = f16_to_f32(d_new);
                blocks_rescaled += 1;
            }
            for k in 0..Q8_BLOCK {
                let v: i8 = if d_eff == 0.0 {
                    0
                } else {
                    (w[start + k] / d_eff).round().clamp(-127.0, 127.0) as i8
                };
                patched[base + 2 + k] = v as u8;
            }
            blocks_touched += 1;
        }
    }

    // fidelity: edited f32 vs patched dequant
    let wq = dequant_q8_0(&patched, n_elem);
    let (rel, max) = rel_l2(&wq, &w);
    let mut unedited_changed = 0u64;
    for idx in 0..n_elem {
        let j = idx % ne0;
        if !cols.contains_key(&j) && wq[idx] != w0[idx] {
            unedited_changed += 1;
        }
    }
    let (changed_post_codec, max_col_norm_drift_pct) =
        post_codec_column_metrics(&w0, &wq, ne0, dir.len(), cols);
    Ok((
        patched,
        StridedEditStats {
            weights_touched: dir.len() as u64 * cols.len() as u64,
            changed_weights_post_codec: changed_post_codec,
            max_col_norm_drift_pct,
            blocks_touched,
            blocks_rescaled,
            unedited_elements_changed: unedited_changed,
            edit_delta_l2: delta_sq.sqrt(),
            roundtrip_rel_l2: rel,
            roundtrip_max_abs: max,
        },
    ))
}

fn edit_half_weighted(
    raw: &[u8],
    ty: u32,
    n_elem: usize,
    ne0: usize,
    cols: &BTreeMap<usize, f32>,
    alpha: f32,
    dir: &[f32],
) -> Result<(Vec<u8>, StridedEditStats), GgufError> {
    let w0 = dequant(ty, raw, n_elem)?;
    let mut w = w0.clone();
    let mut delta_sq = 0.0f64;
    for (&j, &wj) in cols {
        for r in 0..dir.len() {
            let idx = r * ne0 + j;
            let d = alpha * wj * dir[r];
            w[idx] -= d;
            delta_sq += f64::from(d) * f64::from(d);
        }
    }
    let patched = requant(ty, &w)?;
    let wq = dequant(ty, &patched, n_elem)?;
    let (rel, max) = rel_l2(&wq, &w);
    let (changed_post_codec, max_col_norm_drift_pct) =
        post_codec_column_metrics(&w0, &wq, ne0, dir.len(), cols);
    Ok((
        patched,
        StridedEditStats {
            weights_touched: dir.len() as u64 * cols.len() as u64,
            changed_weights_post_codec: changed_post_codec,
            max_col_norm_drift_pct,
            blocks_touched: n_elem as u64, // half types: element-wise
            blocks_rescaled: 0,
            unedited_elements_changed: 0,
            edit_delta_l2: delta_sq.sqrt(),
            roundtrip_rel_l2: rel,
            roundtrip_max_abs: max,
        },
    ))
}

fn post_codec_column_metrics(
    w0: &[f32],
    wq: &[f32],
    ne0: usize,
    ne1: usize,
    cols: &BTreeMap<usize, f32>,
) -> (u64, f64) {
    let mut changed = 0u64;
    let mut max_drift_pct = 0.0f64;
    for &j in cols.keys() {
        let mut norm0_sq = 0.0f64;
        let mut normq_sq = 0.0f64;
        for r in 0..ne1 {
            let idx = r * ne0 + j;
            let v0 = w0[idx];
            let vq = wq[idx];
            if vq != v0 {
                changed += 1;
            }
            norm0_sq += f64::from(v0) * f64::from(v0);
            normq_sq += f64::from(vq) * f64::from(vq);
        }
        let norm0 = norm0_sq.sqrt();
        if norm0 > 0.0 {
            let drift_pct = ((normq_sq.sqrt() - norm0).abs() / norm0) * 100.0;
            if drift_pct > max_drift_pct {
                max_drift_pct = drift_pct;
            }
        }
    }
    (changed, max_drift_pct)
}

fn rel_l2(a: &[f32], b: &[f32]) -> (f64, f64) {
    let mut num = 0.0f64;
    let mut den = 0.0f64;
    let mut max_abs = 0.0f32;
    for i in 0..a.len() {
        let d = f64::from(a[i] - b[i]);
        num += d * d;
        den += f64::from(b[i]) * f64::from(b[i]);
        max_abs = max_abs.max((a[i] - b[i]).abs());
    }
    (num.sqrt() / den.sqrt(), f64::from(max_abs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gguf::type_name;

    #[test]
    fn q8_requant_idempotent() {
        // requant of dequantized Q8_0 values must reproduce the same
        // blocks: the spike-2 no-edit floor was exactly 0.0 on the real
        // tensor (the live-gated test pins the real file; this pins the
        // codec on constructed data).
        let mut state = 0x2026_1107u64;
        let mut vals = vec![0f32; 1024];
        for v in &mut vals {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *v = ((state >> 40) as i32) as f32 / 1e7;
        }
        let q = requant_q8_0(&vals);
        let de = dequant_q8_0(&q, vals.len());
        let q2 = requant_q8_0(&de);
        assert_eq!(
            q, q2,
            "q8_0 requant must be idempotent on dequantized values"
        );
    }

    #[test]
    fn post_codec_metrics_track_zero_and_nonzero_column_edits() {
        let ne0 = 32usize;
        let ne1 = 4usize;
        let base = vec![1.0f32; ne0 * ne1];
        let raw_bf16 = requant(GGML_BF16, &base).unwrap();
        let mut k = vec![0.0f32; ne0];
        k[3] = 1.0;
        let dir = vec![0.5f32; ne1];

        let (_, zero_stats) =
            subtract_dense_columns(&raw_bf16, GGML_BF16, ne0 * ne1, ne0, ne1, &k, 0.0, &dir)
                .unwrap();
        assert_eq!(zero_stats.changed_weights_post_codec, 0);
        assert_eq!(zero_stats.max_col_norm_drift_pct, 0.0);

        let (_, stats) =
            subtract_dense_columns(&raw_bf16, GGML_BF16, ne0 * ne1, ne0, ne1, &k, 1.0, &dir)
                .unwrap();
        assert_eq!(stats.changed_weights_post_codec, ne1 as u64);
        assert!(
            (stats.max_col_norm_drift_pct - 50.0).abs() < 1e-3,
            "expected 50% norm drop from 1.0 to 0.5, got {}",
            stats.max_col_norm_drift_pct
        );
    }

    #[test]
    fn half_codecs_round_trip() {
        assert_eq!(f16_to_f32(f32_to_f16_bits(1.0)), 1.0);
        assert_eq!(f16_to_f32(f32_to_f16_bits(-2.5)), -2.5);
        assert_eq!(bf16_to_f32(f32_to_bf16_bits(1.0)), 1.0);
        assert_eq!(bf16_to_f32(f32_to_bf16_bits(-3.25)), -3.25);
        // bf16 keeps an 8-bit mantissa: values with short mantissas
        // round-trip exactly, long ones carry the expected ~2^-8-scale
        // rounding (the retired half.rs test asserted exact 1e30 —
        // wrong: 1e30's f32 mantissa is 24 bits wide).
        let round = bf16_to_f32(f32_to_bf16_bits(1e30));
        assert!((round - 1e30).abs() / 1e30 < 1e-3, "got {round}");
    }

    #[test]
    fn zero_alpha_edit_is_byte_identical() {
        // The ultimate byte-identity property of the edit path: an alpha=0
        // strided-column subtraction must leave the tensor bytes untouched
        // (Q8_0 keeps every block scale; requant of unchanged values
        // reproduces the original encoding).
        let mut state = 0x2026_1107u64;
        let mut vals = vec![0f32; 4096];
        for v in &mut vals {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *v = ((state >> 40) as i32) as f32 / 1e7;
        }
        let chans: BTreeSet<usize> = spread_channels(64, 8).into_iter().collect();
        let dir = vec![1e-3f32; 64];
        for ty in [GGML_F16, GGML_BF16] {
            let raw = requant(ty, &vals).expect("requant");
            let (patched, _) =
                subtract_strided_columns(&raw, ty, vals.len(), 64, 64, &chans, 0.0, &dir)
                    .expect("zero-alpha edit");
            assert_eq!(
                patched,
                raw,
                "alpha=0 edit must be byte-identical for {}",
                type_name(ty)
            );
        }
        let raw = requant_q8_0(&vals);
        let (patched, stats) =
            subtract_strided_columns(&raw, GGML_Q8_0, vals.len(), 64, 64, &chans, 0.0, &dir)
                .expect("zero-alpha q8 edit");
        assert_eq!(patched, raw, "alpha=0 q8_0 edit must be byte-identical");
        assert_eq!(stats.unedited_elements_changed, 0);
    }

    #[test]
    fn channel_spread_matches_the_anchor_shape() {
        // The anchor's 64 torch-columns spread evenly across the tensor's
        // input dim (ne0 — the FFN intermediate for ffn_down, 3584 on the
        // Qwen3.5-0.8B target; the direction space is ne1 = 1024, tested
        // live in the gate test): even, unique, in-range, first at 0.
        let chans = spread_channels(3584, 64);
        assert_eq!(chans.len(), 64);
        assert_eq!(chans[0], 0);
        assert_eq!(chans[1], 56);
        assert_eq!(chans[63], 3528);
    }

    fn rng_vals(n: usize) -> Vec<f32> {
        let mut state = 0x2026_1107u64;
        let mut vals = vec![0f32; n];
        for v in &mut vals {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *v = ((state >> 40) as i32) as f32 / 1e7;
        }
        vals
    }

    #[test]
    fn dense_zero_trigger_is_byte_identical() {
        // The dense rank-one edit with an all-zero trigger touches nothing:
        // zero-weight columns are skipped, so the bytes round-trip exactly
        // (the dense analog of the alpha=0 floor).
        let vals = rng_vals(4096);
        let k = vec![0f32; 64];
        let dir = vec![1e-3f32; 64];
        for ty in [GGML_F16, GGML_BF16, GGML_Q8_0] {
            let raw = if ty == GGML_Q8_0 {
                requant_q8_0(&vals)
            } else {
                requant(ty, &vals).expect("requant")
            };
            let (patched, stats) =
                subtract_dense_columns(&raw, ty, vals.len(), 64, 64, &k, 1.0, &dir)
                    .expect("zero-trigger dense edit");
            assert_eq!(
                patched,
                raw,
                "zero-trigger dense edit must be byte-identical for {}",
                type_name(ty)
            );
            assert_eq!(stats.unedited_elements_changed, 0);
        }
    }

    #[test]
    fn dense_indicator_equals_strided_channels() {
        // The channel mask IS the dense indicator special case: k = 1 on
        // the spread channels reproduces the strided edit byte-for-byte
        // (one rank-one kernel, two selection policies).
        let vals = rng_vals(4096);
        let chans: BTreeSet<usize> = spread_channels(64, 8).into_iter().collect();
        let mut k = vec![0f32; 64];
        for &j in &chans {
            k[j] = 1.0;
        }
        let dir = vec![1e-3f32; 64];
        for ty in [GGML_F16, GGML_BF16, GGML_Q8_0] {
            let raw = if ty == GGML_Q8_0 {
                requant_q8_0(&vals)
            } else {
                requant(ty, &vals).expect("requant")
            };
            let (a, sa) = subtract_strided_columns(&raw, ty, vals.len(), 64, 64, &chans, 0.5, &dir)
                .expect("strided edit");
            let (b, sb) = subtract_dense_columns(&raw, ty, vals.len(), 64, 64, &k, 0.5, &dir)
                .expect("dense indicator edit");
            assert_eq!(
                a,
                b,
                "indicator dense edit == strided edit for {}",
                type_name(ty)
            );
            assert_eq!(sa.weights_touched, sb.weights_touched);
            assert_eq!(sa.edit_delta_l2, sb.edit_delta_l2);
        }
    }

    #[test]
    fn minimal_writer_refuses_duplicate_names_and_wrong_alignment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dup.gguf");
        let dims = [1u64];
        let data = [0f32];
        let tensors = [
            GgufF32Tensor {
                name: "same",
                dims: &dims,
                data: &data,
            },
            GgufF32Tensor {
                name: "same",
                dims: &dims,
                data: &data,
            },
        ];
        assert!(write_f32_gguf(&path, &[], &tensors).is_err());
        assert!(!path.exists());

        let path = dir.path().join("align.gguf");
        let metadata = [("general.alignment", GgufKvValue::U32(64))];
        let tensors = [GgufF32Tensor {
            name: "one",
            dims: &dims,
            data: &data,
        }];
        assert!(write_f32_gguf(&path, &metadata, &tensors).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn new_file_writes_are_atomic_and_never_clobber() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("artifact.bin");
        std::fs::write(&path, b"original").unwrap();
        assert!(write_new_file(&path, b"replacement").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original");

        let missing_parent = dir.path().join("missing").join("artifact.bin");
        assert!(write_new_file(&missing_parent, b"new").is_err());
        assert!(!missing_parent.exists());
    }

    #[test]
    fn dense_trigger_scales_per_column() {
        // rank_one_edit_action: the dense edit subtracts alpha * k[j] *
        // dir[r] from element (r, j) — pinned on f16-exact values; column
        // j = 1 (weight 0) is untouched.
        let vals = vec![1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
        let raw = requant(GGML_F16, &vals).expect("f16 requant");
        let k = vec![0.5f32, 0.0, 2.0, 1.0];
        let dir = vec![1.0f32, 10.0];
        let (patched, stats) =
            subtract_dense_columns(&raw, GGML_F16, vals.len(), 4, 2, &k, 1.0, &dir)
                .expect("dense edit");
        let got = dequant(GGML_F16, &patched, vals.len()).expect("dequant");
        let expect = [
            1.0 - 0.5,
            2.0,
            3.0 - 2.0,
            4.0 - 1.0,
            5.0 - 5.0,
            6.0,
            7.0 - 20.0,
            8.0 - 10.0,
        ];
        for (g, e) in got.iter().zip(expect) {
            assert_eq!(g, &e);
        }
        assert_eq!(stats.weights_touched, 6); // 3 nonzero columns x 2 rows
        let l2sq = 0.5f64 * 0.5 + 2.0 * 2.0 + 1.0 + 5.0 * 5.0 + 20.0 * 20.0 + 10.0 * 10.0;
        assert!((stats.edit_delta_l2 - l2sq.sqrt()).abs() < 1e-9);
    }
}
