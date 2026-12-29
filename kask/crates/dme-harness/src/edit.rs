//! The edit leg (DME steps 4-5): apply a direction-subtraction edit to a
//! GGUF in place on a copy, with a receipt carrying the exact surface and
//! the arithmetic fidelity.
//!
//! The anchor's surface: 131,072 weights = 2 layers x 64 channels x 1024
//! weights. A "channel" is a torch-COLUMN of the down projection
//! (`blk.{L}.ffn_down.weight`, ggml [ne0=input_dim, ne1=1024]): the
//! 1024-dim direction (residual space) is subtracted from the channel's
//! 1024 strided elements — the direction's write path through that
//! channel is removed. Spike 2 measured this exact shape.
//!
//! The dense trigger generalizes the mask: the edit is the rank-one action
//! W <- W - alpha * direction * k^T (`rank_one_edit_action`), where the
//! channel mask is the indicator special case of the per-column weight
//! vector k (the convert module emits k and the calibration covariance
//! diagonal; this leg whitens when covdiag_path is set).
//!
//! The explicit column-list trigger (corrective phase S2) is the
//! paper-faithful form of the same indicator: a sha-bound columns file
//! names the selected input columns and this leg builds the exact
//! k = indicator(S) — the anchor's mechanism (64 output columns selected
//! by failure involvement; the S1 provenance run 3d2c6f7b39ec213c pins
//! the citation), and the sparse-support shape the Lean contract's
//! sparse-support preservation corollary names (k^T x = sum_{i in S} x_i).
//!
//! DME-2 is mechanical from the corrective phase: the projected edit
//! surface (every trigger-support column receives the direction in
//! every edited layer) must sit within 0.1% of the model's total
//! weights — refused here against the parsed GGUF's real param_count,
//! belt and braces with the pre-emit lisp gate over the convert
//! manifest (the instrument measures, the gates decide; this refusal
//! is the instrument's own hard stop).
//!
//! The GGUF parse, the byte-exact patch primitive, the minimal-collateral
//! Q8_0 codec and the weighted-column kernel live in `gguf` and
//! `gguf_writer` —
//! this leg keeps only the DME orchestration: the spec (the trigger — the
//! ONE required spelling), the patched copy and the receipt.

use crate::{
    gguf::{self, GgufMeta},
    gguf_writer,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Copy a GGUF to a new path without clobbering an existing file. The
/// destination is written to a same-directory temporary file and
/// atomically linked into place only after a complete, synced copy.
fn copy_new_file(source: &Path, destination: &Path) -> Result<()> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    let mut input = std::fs::File::open(source)
        .with_context(|| format!("open source GGUF {}", source.display()))?;
    std::io::copy(&mut input, &mut temporary)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(destination)
        .map_err(|error| anyhow::anyhow!(error.error))?;
    Ok(())
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EditSpec {
    pub layers: Vec<u32>,
    /// tensor stem within each layer, e.g. "ffn_down" -> blk.{L}.ffn_down.weight
    pub tensor: String,
    pub alpha: f32,
    /// direction source: seeded unit vector, or an f32 file (1024 values)
    pub direction: DirectionSpec,
    /// the rank-one trigger — the ONE spelling (operator ruling
    /// 2026-11-06: no backward-compatibility surface exists; the legacy
    /// parallel `channels` field is deleted — no archived edit spec ever
    /// existed to be compatible with). The channel mask is the indicator
    /// special case (the anchor's measured surface); `Dense` carries a
    /// per-column weight file (the convert module's k) plus an optional
    /// calibration covariance diagonal, whitened at edit time; `Columns`
    /// (corrective phase S2) is the paper-faithful explicit column list —
    /// the sha-bound file names the selected columns and this leg builds
    /// the exact indicator.
    pub trigger: TriggerSpec,
    /// Explicit opt-in required to edit input/output embedding matrices
    /// (`token_embd`, `output`, `lm_head`, `embed_tokens`). Norm tensors
    /// (`*_norm`) remain unconditionally refused.
    #[serde(default)]
    pub allow_io_surface: bool,
    pub input: String,
    pub output: String,
}

/// Trigger selection over the tensor's input dim (ne0): `count` channels
/// spread evenly (the anchor's indicator special case of the pinned
/// rank-one family, cso:low-rank_adaptation), a dense per-column weight
/// vector — the general case — or the explicit column list (corrective
/// phase S2): the sha-bound columns file names the selected input
/// columns and the edit builds the exact indicator k = 1{S}, the
/// paper-faithful mechanism (the anchor's 64 output columns selected by
/// failure involvement).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TriggerSpec {
    Channels {
        count: usize,
    },
    Dense {
        path: String,
        dim: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        covdiag_path: Option<String>,
    },
    Columns {
        /// the columns file: one selected column index per line, in the
        /// localization ranking's order (the set is what the edit uses)
        path: String,
        /// the sha256 binding, verified at load time — the explicit list
        /// is load-bearing (a truncated or tampered list silently changes
        /// the edit surface), so a mismatch is a typed refusal
        sha256: String,
        /// the tensor input dim the columns live on (must equal ne0)
        dim: usize,
        /// the number of selected columns
        count: usize,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "source")]
pub enum DirectionSpec {
    #[serde(rename = "seeded")]
    Seeded { seed: u64, dim: usize },
    #[serde(rename = "file")]
    File { path: String, dim: usize },
}

#[derive(Debug, Serialize)]
pub struct EditReceipt {
    pub ts: f64,
    pub input: String,
    pub output: String,
    pub input_sha256: String,
    pub output_sha256: String,
    pub tensor: String,
    pub tensor_role: TensorRole,
    pub layers: Vec<u32>,
    /// the rank-one trigger record: which column selection fired and its
    /// effective per-column weight stats (the channel mask is derivable
    /// from kind + dim + columns — the spread is deterministic)
    pub trigger: TriggerReceipt,
    /// the direction record the DME-2c/DME-2d gates require: source,
    /// dimension, sha256 of the resolved f32 bytes, and mean component.
    pub direction: DirectionReceipt,
    pub direction_dim: usize,
    pub alpha: f32,
    pub weights_touched: u64,
    pub changed_weights_post_codec: u64,
    pub max_col_norm_drift_pct: f64,
    pub param_count: u64,
    pub edited_share: f64,
    /// the DME-2 projection this emit was gated on (corrective phase S2):
    /// layers x output dim x trigger support, and its share of the real
    /// param_count — recorded beside the actual surface so the two stay
    /// cross-checkable in one receipt
    pub projected_weights_touched: u64,
    pub projected_edited_share: f64,
    pub per_layer: Vec<LayerFidelity>,
    pub harness: String,
}

#[derive(Debug, Serialize)]
pub struct LayerFidelity {
    pub layer: u32,
    pub tensor_type: String,
    pub changed_weights_post_codec: u64,
    pub max_col_norm_drift_pct: f64,
    pub blocks_touched: u64,
    pub blocks_rescaled: u64,
    pub unedited_elements_changed: u64,
    pub edit_delta_l2: f64,
    pub roundtrip_rel_l2: f64,
    pub roundtrip_max_abs: f64,
}

/// The direction record on the edit receipt (the skill's Constraints):
/// which source produced it, its dimension, the sha256 of its resolved
/// little-endian f32 bytes, and its mean component. dme-measure.jq's
/// `like` reads exactly these four fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectionReceipt {
    pub source: String,
    pub dim: usize,
    pub sha256: String,
    pub mean: f64,
}

/// The trigger record on the edit receipt: the kind, the input dim it
/// lives on, and the effective per-column weight stats after whitening.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerReceipt {
    pub kind: String,
    pub dim: usize,
    pub columns: u64,
    pub weight_min: f32,
    pub weight_max: f32,
    pub k_sha256: Option<String>,
    pub covdiag_sha256: Option<String>,
}

pub fn load_spec(path: &Path) -> Result<EditSpec> {
    let raw = std::fs::read_to_string(path)?;
    let parsed: EditSpec = serde_json::from_str(&raw).with_context(|| "parse edit spec")?;
    validate_spec(&parsed)?;
    Ok(parsed)
}

fn ensure_finite_trigger(values: &[f32]) -> Result<()> {
    anyhow::ensure!(
        values.iter().all(|value| value.is_finite()),
        "dense trigger contains NaN or infinite values — refusing to poison the edit"
    );
    Ok(())
}

/// Structural role of the edited tensor stem (H4 mechanical guard and
/// edit-receipt attribution). Closed vocabulary — never stringly-typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TensorRole {
    Norm,
    IoEmbed,
    BlockMlp,
    BlockAttn,
    Other,
}

/// Classify the target tensor stem into a structural role for the H4
/// mechanical guard and edit-receipt attribution.
pub fn classify_tensor_role(tensor: &str) -> TensorRole {
    let t = tensor.trim();
    if t == "output_norm"
        || t.ends_with("_norm")
        || t.contains("rmsnorm")
        || t.contains("layernorm")
    {
        TensorRole::Norm
    } else if matches!(
        t,
        "token_embd"
            | "output"
            | "lm_head"
            | "embed_tokens"
            | "token_embd.weight"
            | "output.weight"
    ) {
        TensorRole::IoEmbed
    } else if t.starts_with("ffn_") || t.contains("mlp") {
        TensorRole::BlockMlp
    } else if t.starts_with("attn_") || t.contains("self_attn") || t.starts_with("ssm_") {
        TensorRole::BlockAttn
    } else {
        TensorRole::Other
    }
}

/// Enforce the H4 tensor-role guard: norm tensors are always refused;
/// I/O embedding tensors are refused unless `allow_io_surface` is true.
pub(crate) fn check_tensor_role(tensor: &str, allow_io_surface: bool) -> Result<TensorRole> {
    let role = classify_tensor_role(tensor);
    anyhow::ensure!(
        role != TensorRole::Norm,
        "REFUSE: H4 — norm tensor {tensor:?} (role: norm) is forbidden as an edit surface"
    );
    anyhow::ensure!(
        role != TensorRole::IoEmbed || allow_io_surface,
        "REFUSE: H4 — I/O embedding tensor {tensor:?} (role: io_embed) is refused by default; set allow_io_surface=true only for an authorized lexical/alias edit"
    );
    Ok(role)
}

pub(crate) fn validate_spec(spec: &EditSpec) -> Result<TensorRole> {
    anyhow::ensure!(!spec.layers.is_empty(), "no edit layers");
    let unique: std::collections::BTreeSet<u32> = spec.layers.iter().copied().collect();
    anyhow::ensure!(
        unique.len() == spec.layers.len(),
        "duplicate edit layers — refusing to patch the same tensor twice"
    );
    anyhow::ensure!(!spec.tensor.trim().is_empty(), "empty tensor stem");
    anyhow::ensure!(
        spec.alpha.is_finite(),
        "edit alpha must be finite (got {})",
        spec.alpha
    );
    let role = check_tensor_role(&spec.tensor, spec.allow_io_surface)?;
    if let TriggerSpec::Columns { count, dim, .. } = &spec.trigger {
        anyhow::ensure!(*count > 0, "columns trigger: count must be > 0");
        anyhow::ensure!(*dim > 0, "columns trigger: dim must be > 0");
        anyhow::ensure!(*count <= *dim, "columns trigger: count {count} > dim {dim}");
    }
    Ok(role)
}

/// The seeded control direction: xorshift64 mapped to a signed interval
/// around zero, then normalized. Centering is load-bearing: the raw top
/// bits are all non-negative, so an uncentred control has |mean|*dim far
/// above the dme-2c/dme-2d off-centre bound (F028).
fn seeded_direction(seed: u64, dim: usize) -> Result<Vec<f32>> {
    anyhow::ensure!(dim > 0, "seeded direction dim must be > 0");
    let mut state = seed;
    let mut v = vec![0f32; dim];
    for x in &mut v {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *x = (state >> 40) as i32 as f32;
    }
    // The zero-norm guard belongs on the raw generator: seed 0 is the
    // xorshift fixed point (all-zero output), and centering would turn it
    // into a constant nonzero vector rather than rejecting it (F029).
    let raw_norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    anyhow::ensure!(
        raw_norm.is_finite() && raw_norm > 0.0,
        "seeded direction has zero norm: seed {seed} is the xorshift fixed point"
    );
    // 2^23 is the midpoint of the 24-bit window [0, 2^24).
    const CENTER: f32 = 8_388_608.0;
    for x in &mut v {
        *x = (*x - CENTER) / 1e9;
    }
    let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    anyhow::ensure!(
        norm.is_finite() && norm > 0.0,
        "seeded direction has zero or non-finite norm after centering"
    );
    for x in &mut v {
        *x /= norm;
    }
    Ok(v)
}

/// Reject directions that would poison the edited weights: non-finite
/// components, or a zero/non-finite norm (F029).
fn validate_direction(dir: &[f32]) -> Result<()> {
    anyhow::ensure!(!dir.is_empty(), "empty direction");
    anyhow::ensure!(
        dir.iter().all(|x| x.is_finite()),
        "direction contains non-finite components (NaN or Inf)"
    );
    // The norm is the one the edit arithmetic would use (f32): finite
    // components can still overflow an f32 sum of squares, and that
    // overflow must be refused rather than normalized into the weights.
    let norm: f32 = dir.iter().map(|x| x * x).sum::<f32>().sqrt();
    anyhow::ensure!(
        norm.is_finite() && norm > 0.0,
        "direction has zero or non-finite norm"
    );
    Ok(())
}

/// The gate-facing direction record: the resolved vector's source, dim,
/// sha256 over its little-endian f32 bytes, and mean component.
fn direction_receipt(spec: &DirectionSpec, dir: &[f32]) -> DirectionReceipt {
    let mut bytes = Vec::with_capacity(dir.len() * 4);
    for x in dir {
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    let mean = dir.iter().map(|&x| f64::from(x)).sum::<f64>() / dir.len() as f64;
    DirectionReceipt {
        source: match spec {
            DirectionSpec::Seeded { .. } => "seeded".into(),
            DirectionSpec::File { .. } => "file".into(),
        },
        dim: dir.len(),
        sha256: hkask_types::hashing::sha256_bytes(&bytes),
        mean,
    }
}

// ---------- the mechanical DME-2 surface gate (corrective phase S2) ----------

/// The 0.1% surface cap (the skill's DME-2, SKILL.md:193, operationalizing
/// the anchor's 0.016% surface-minimization lesson; the corrective phase
/// makes it mechanical — no edit emits above this share).
pub(crate) const DME2_CAP: f64 = 0.001;

/// The projected edit surface share.
pub(crate) fn dme2_share(weights_touched: u64, total_weights: u64) -> f64 {
    weights_touched as f64 / total_weights as f64
}

/// The mechanical DME-2 refusal. The pre-emit lisp gate
/// (gates/pre-emit.lisp) refuses the convert manifest's projected share;
/// this is the same check on the parsed GGUF's real param_count — belt
/// and braces, so no emit path bypasses the cap.
pub(crate) fn dme2_gate(weights_touched: u64, total_weights: u64) -> Result<f64> {
    anyhow::ensure!(total_weights > 0, "DME-2: total weights is 0");
    let share = dme2_share(weights_touched, total_weights);
    anyhow::ensure!(
        share <= DME2_CAP,
        "REFUSE: DME-2 — projected edit surface {weights_touched} of {total_weights} \
         weights ({:.6} = {:.4}%) exceeds the 0.1% cap; the anchor's \
         131,072-weight 0.0174% surface is the reference point — shrink the \
         surface (fewer columns, fewer layers)",
        share,
        share * 100.0
    );
    Ok(share)
}

/// k = indicator(S): the exact per-column weights of the explicit
/// column-list trigger — 1.0 on each selected input column, 0 elsewhere.
pub(crate) fn indicator_columns(ne0: usize, cols: &[usize]) -> Vec<f32> {
    let mut k = vec![0f32; ne0];
    for &j in cols {
        k[j] = 1.0;
    }
    k
}

/// Read and sha-verify the columns file: exactly `count` column indices,
/// one per line (the localization ranking's order preserved), each
/// within [0, dim), no duplicates. The sha256 is verified against the
/// spec's binding first — the explicit list is load-bearing, so a
/// tampered file is a typed refusal, never a silent surface change.
pub(crate) fn read_columns_file(
    path: &str,
    sha256: &str,
    dim: usize,
    count: usize,
) -> Result<Vec<usize>> {
    let bytes = std::fs::read(path).with_context(|| format!("read columns file {path}"))?;
    let actual = hkask_types::hashing::sha256_bytes(&bytes);
    anyhow::ensure!(
        actual == sha256,
        "columns file {path} sha256 {actual} != the spec's binding {sha256}"
    );
    let text =
        std::str::from_utf8(&bytes).with_context(|| format!("columns file {path} is not UTF-8"))?;
    let mut cols: Vec<usize> = Vec::with_capacity(count);
    let mut seen = std::collections::BTreeSet::new();
    for (ln, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        anyhow::ensure!(
            cols.len() < count,
            "columns file {path} holds more than the named {count} columns (line {} is extra)",
            ln + 1
        );
        let j: usize = line
            .parse()
            .with_context(|| format!("columns file {path} line {}: not a column index", ln + 1))?;
        anyhow::ensure!(
            j < dim,
            "columns file {path} line {}: column {j} out of range (dim {dim})",
            ln + 1
        );
        anyhow::ensure!(
            seen.insert(j),
            "columns file {path} line {}: duplicate column {j}",
            ln + 1
        );
        cols.push(j);
    }
    anyhow::ensure!(
        cols.len() == count,
        "columns file {path} holds {} columns; the spec names {count}",
        cols.len()
    );
    Ok(cols)
}

/// The resolved rank-one geometry shared by the direct GGUF edit and the
/// runtime-LoRA producer: W <- W - alpha * direction * k^T. Keeping one
/// resolver is load-bearing — the two surfaces must not drift into
/// different trigger or direction semantics.
pub(crate) struct ResolvedRankOne {
    pub dir: Vec<f32>,
    pub k: Vec<f32>,
    pub direction: DirectionReceipt,
    pub trigger: TriggerReceipt,
    pub ne0: usize,
    pub ne1: usize,
    pub projected_weights_touched: u64,
    pub projected_edited_share: f64,
}

/// Resolve and gate the rank-one geometry before any output is created.
pub(crate) fn resolve_rank_one(
    meta: &GgufMeta,
    layers: &[u32],
    tensor: &str,
    direction_spec: &DirectionSpec,
    trigger_spec: &TriggerSpec,
) -> Result<ResolvedRankOne> {
    anyhow::ensure!(!layers.is_empty(), "no edit layers");
    // Direction validation precedes output creation: a rejected direction
    // leaves no file behind (F029).
    let dir: Vec<f32> = match direction_spec {
        DirectionSpec::Seeded { seed, dim } => seeded_direction(*seed, *dim)?,
        DirectionSpec::File { path, dim } => {
            let dir = read_f32_file(path, *dim)?;
            validate_direction(&dir)?;
            dir
        }
    };
    anyhow::ensure!(!dir.is_empty(), "empty direction");
    let direction = direction_receipt(direction_spec, &dir);

    let first_name = format!("blk.{}.{}.weight", layers[0], tensor);
    let first = meta
        .tensor(&first_name)
        .with_context(|| format!("tensor {first_name} not found"))?;
    anyhow::ensure!(
        first.dims.len() == 2,
        "tensor {first_name} has {} dimensions, expected 2",
        first.dims.len()
    );
    let ne0 = first.dims[0] as usize; // input dim (row length)
    let ne1 = first.dims[1] as usize; // output dim (ggml rows) — direction space
    anyhow::ensure!(
        dir.len() == ne1,
        "direction dim {} != output dim {ne1}",
        dir.len()
    );

    // Trigger resolution — every spelling reduces to the rank-one column
    // weights on ne0.
    let (k, trigger) = match trigger_spec {
        TriggerSpec::Channels { count } => {
            anyhow::ensure!(*count > 0 && *count <= ne0, "bad channel count");
            let mut k = vec![0f32; ne0];
            for j in gguf_writer::spread_channels(ne0, *count) {
                k[j] = 1.0;
            }
            (
                k,
                TriggerReceipt {
                    kind: "channels".into(),
                    dim: ne0,
                    columns: *count as u64,
                    weight_min: 1.0,
                    weight_max: 1.0,
                    k_sha256: None,
                    covdiag_sha256: None,
                },
            )
        }
        TriggerSpec::Dense {
            path,
            dim,
            covdiag_path,
        } => {
            anyhow::ensure!(
                *dim == ne0,
                "trigger dim {dim} != tensor input dim {ne0} (see gguf-info)"
            );
            let k = read_f32_file(path, *dim)?;
            let (k_eff, covdiag_sha256) = match covdiag_path {
                Some(cp) => {
                    let cov = read_f32_file(cp, *dim)?;
                    (
                        whiten_trigger(&k, &cov),
                        Some(
                            gguf_writer::sha256_file(Path::new(cp))
                                .with_context(|| format!("hash covdiag {cp}"))?,
                        ),
                    )
                }
                None => (k, None),
            };
            ensure_finite_trigger(&k_eff)?;
            let nonzero: Vec<f32> = k_eff.iter().copied().filter(|v| *v != 0.0).collect();
            anyhow::ensure!(
                !nonzero.is_empty(),
                "dense trigger is all-zero — refusing a no-op edit"
            );
            let w_min = nonzero.iter().copied().fold(f32::INFINITY, f32::min);
            let w_max = nonzero.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            (
                k_eff,
                TriggerReceipt {
                    kind: "dense".into(),
                    dim: ne0,
                    columns: nonzero.len() as u64,
                    weight_min: w_min,
                    weight_max: w_max,
                    k_sha256: Some(
                        gguf_writer::sha256_file(Path::new(path))
                            .with_context(|| format!("hash dense trigger {path}"))?,
                    ),
                    covdiag_sha256,
                },
            )
        }
        TriggerSpec::Columns {
            path,
            sha256,
            dim,
            count,
        } => {
            anyhow::ensure!(
                *dim == ne0,
                "columns dim {dim} != tensor input dim {ne0} (see gguf-info)"
            );
            let cols = read_columns_file(path, sha256, ne0, *count)?;
            (
                indicator_columns(ne0, &cols),
                TriggerReceipt {
                    kind: "columns".into(),
                    dim: ne0,
                    columns: *count as u64,
                    weight_min: 1.0,
                    weight_max: 1.0,
                    k_sha256: Some(sha256.clone()),
                    covdiag_sha256: None,
                },
            )
        }
    };

    // Every trigger-support column receives the direction in every edited
    // layer: the same mechanical cap as the pre-emit Lisp gate, on the
    // parsed GGUF's real param_count.
    let trigger_support = k.iter().filter(|v| **v != 0.0).count() as u64;
    let projected_weights_touched = layers.len() as u64 * ne1 as u64 * trigger_support;
    let projected_edited_share = dme2_gate(projected_weights_touched, meta.param_count)?;

    Ok(ResolvedRankOne {
        dir,
        k,
        direction,
        trigger,
        ne0,
        ne1,
        projected_weights_touched,
        projected_edited_share,
    })
}

pub fn run(spec: &EditSpec) -> Result<()> {
    let harness = concat!("dme-harness-rust/", env!("CARGO_PKG_VERSION"));
    let tensor_role = validate_spec(spec)?;
    let input = Path::new(&spec.input);
    let output = Path::new(&spec.output);
    let receipt_path = output.with_extension("edit-receipt.json");
    let meta = gguf::parse_file(input)?;
    anyhow::ensure!(
        meta.gguf_version >= 2,
        "unexpected gguf version {}",
        meta.gguf_version
    );

    let rank = resolve_rank_one(
        &meta,
        &spec.layers,
        &spec.tensor,
        &spec.direction,
        &spec.trigger,
    )?;
    let (ne0, ne1) = (rank.ne0, rank.ne1);
    let k_trigger = rank.k;
    let direction = rank.direction;
    let trigger_receipt = rank.trigger;
    let projected_weights_touched = rank.projected_weights_touched;
    let projected_edited_share = rank.projected_edited_share;
    let dir = rank.dir;

    // Patched copy. Both the artifact and its receipt are no-clobber; a
    // failure leaves no partially copied final file behind.
    if output.exists() {
        bail!("refusing to overwrite existing {}", output.display());
    }
    if receipt_path.exists() {
        bail!(
            "refusing to overwrite existing receipt {}",
            receipt_path.display()
        );
    }
    copy_new_file(input, output)?;

    let patch_result = (|| -> Result<(Vec<LayerFidelity>, u64, u64, f64)> {
        let mut per_layer = Vec::new();
        let mut weights_touched: u64 = 0;
        let mut changed_weights_post_codec: u64 = 0;
        let mut max_col_norm_drift_pct: f64 = 0.0;
        for &layer in &spec.layers {
            let name = format!("blk.{layer}.{}.weight", spec.tensor);
            let t = meta
                .tensor(&name)
                .with_context(|| format!("tensor {name} not found"))?;
            anyhow::ensure!(
                t.dims == [ne0 as u64, ne1 as u64],
                "tensor {name} dims {:?} != [{ne0}, {ne1}]",
                t.dims
            );
            let n_elem = t.checked_nelements()? as usize;
            let raw = gguf_writer::read_tensor_bytes(input, &meta, t)?;
            anyhow::ensure!(
                raw.len() == t.nbytes()? as usize,
                "tensor byte length mismatch"
            );

            let (patched, stats) = gguf_writer::subtract_dense_columns(
                &raw,
                t.ggml_type,
                n_elem,
                ne0,
                ne1,
                &k_trigger,
                spec.alpha,
                &dir,
            )?;
            gguf_writer::write_tensor_bytes(output, &meta, t, &patched)?;
            weights_touched += stats.weights_touched;
            changed_weights_post_codec += stats.changed_weights_post_codec;
            if stats.max_col_norm_drift_pct > max_col_norm_drift_pct {
                max_col_norm_drift_pct = stats.max_col_norm_drift_pct;
            }
            per_layer.push(LayerFidelity {
                layer,
                tensor_type: gguf::type_name(t.ggml_type).into(),
                changed_weights_post_codec: stats.changed_weights_post_codec,
                max_col_norm_drift_pct: stats.max_col_norm_drift_pct,
                blocks_touched: stats.blocks_touched,
                blocks_rescaled: stats.blocks_rescaled,
                unedited_elements_changed: stats.unedited_elements_changed,
                edit_delta_l2: stats.edit_delta_l2,
                roundtrip_rel_l2: stats.roundtrip_rel_l2,
                roundtrip_max_abs: stats.roundtrip_max_abs,
            });
        }
        Ok((
            per_layer,
            weights_touched,
            changed_weights_post_codec,
            max_col_norm_drift_pct,
        ))
    })();
    let (per_layer, weights_touched, changed_weights_post_codec, max_col_norm_drift_pct) =
        match patch_result {
            Ok(res) => res,
            Err(error) => {
                if let Err(cleanup_err) = std::fs::remove_file(output) {
                    log::warn!(
                        "could not remove partial edit output {}: {cleanup_err}",
                        output.display()
                    );
                }
                return Err(error);
            }
        };

    let receipt = EditReceipt {
        ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        input: spec.input.clone(),
        output: spec.output.clone(),
        input_sha256: gguf_writer::sha256_file(input)?,
        output_sha256: gguf_writer::sha256_file(output)?,
        tensor: format!("blk.{{L}}.{}.weight", spec.tensor),
        tensor_role,
        layers: spec.layers.clone(),
        trigger: trigger_receipt,
        direction,
        direction_dim: dir.len(),
        alpha: spec.alpha,
        weights_touched,
        changed_weights_post_codec,
        max_col_norm_drift_pct,
        param_count: meta.param_count,
        edited_share: weights_touched as f64 / meta.param_count as f64,
        projected_weights_touched,
        projected_edited_share,
        per_layer,
        harness: harness.into(),
    };
    let receipt_bytes = serde_json::to_vec_pretty(&receipt)?;
    if let Err(error) = gguf_writer::write_new_file(&receipt_path, &receipt_bytes) {
        // Do not leave an edited GGUF without its attribution receipt.
        if let Err(cleanup_err) = std::fs::remove_file(output) {
            log::warn!(
                "could not remove edited output {} after receipt failure: {cleanup_err}",
                output.display()
            );
        }
        return Err(error.into());
    }
    eprintln!(
        "edit: {} weights ({:.5}% of {}), trigger {} ({} of {} columns), receipt {}",
        receipt.weights_touched,
        receipt.edited_share * 100.0,
        receipt.param_count,
        receipt.trigger.kind,
        receipt.trigger.columns,
        receipt.trigger.dim,
        receipt_path.display()
    );
    Ok(())
}

// ---------- the dense-trigger helpers ----------

/// Whitening floor for the calibration variance (guards dead channels;
/// amplification cap 1/sqrt(1e-6) = 1000x).
pub(crate) const WHITEN_EPS: f32 = 1e-6;

/// The dense trigger whitening: k_eff = k / sqrt(var + WHITEN_EPS) — the
/// per-channel signal-to-noise rescaling against the calibration
/// captures' diagonal covariance. The convert module emits k and covdiag
/// separately; the edit applies the whitening so the raw trigger stays
/// inspectable (covdiag_path is optional — omit it for an unwhitened k).
pub(crate) fn whiten_trigger(k: &[f32], covdiag: &[f32]) -> Vec<f32> {
    debug_assert_eq!(k.len(), covdiag.len());
    k.iter()
        .zip(covdiag)
        .map(|(&k, &v)| {
            // Propagate non-finite covariance entries as NaN so
            // `ensure_finite_trigger` refuses them rather than `f32::NAN.max(0.0)`
            // silently turning NaN into 0.0 (1000x amplification).
            if !v.is_finite() {
                f32::NAN
            } else {
                k / (v.max(0.0) + WHITEN_EPS).sqrt()
            }
        })
        .collect()
}

/// Read exactly `dim` little-endian f32s from a file — typed refusal on a
/// short file, never a silent truncation.
pub(crate) fn read_f32_file(path: &str, dim: usize) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path).with_context(|| format!("read f32 file {path}"))?;
    anyhow::ensure!(
        bytes.len() == dim * 4,
        "f32 file {path} length mismatch: {} bytes, expected exactly {} for dim {dim}",
        bytes.len(),
        dim * 4
    );
    let mut out = Vec::with_capacity(dim);
    for i in 0..dim {
        let b: [u8; 4] = bytes[i * 4..(i + 1) * 4]
            .try_into()
            .with_context(|| format!("f32 file {path}: short element {i}"))?;
        out.push(f32::from_le_bytes(b));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S1 (operator ruling 2026-11-06: no backward-compatibility surface):
    /// `trigger` is the ONE required spelling. A spec shaped like the old
    /// `channels` field — which no archived artifact ever used — fails to
    /// parse loudly: unknown fields are ignored, the missing required
    /// `trigger` is not.
    #[test]
    fn dense_trigger_rejects_non_finite_values() {
        assert!(ensure_finite_trigger(&[1.0, f32::NAN]).is_err());
        assert!(ensure_finite_trigger(&[1.0, f32::INFINITY]).is_err());
        assert!(ensure_finite_trigger(&[1.0, -0.0]).is_ok());
    }

    #[test]
    fn trigger_is_the_one_required_spelling() {
        let unified = r#"{"layers":[15],"tensor":"ffn_down","alpha":8.0,
            "direction":{"source":"file","path":"/tmp/u.f32","dim":1024},
            "trigger":{"kind":"channels","count":64},
            "input":"in.gguf","output":"out.gguf"}"#;
        let spec: EditSpec = serde_json::from_str(unified).expect("unified spec parses");
        assert!(matches!(spec.trigger, TriggerSpec::Channels { count: 64 }));
        validate_spec(&spec).expect("valid");

        let legacy = r#"{"layers":[15],"tensor":"ffn_down","alpha":8.0,
            "channels":64,
            "direction":{"source":"file","path":"/tmp/u.f32","dim":1024},
            "input":"in.gguf","output":"out.gguf"}"#;
        let err = serde_json::from_str::<EditSpec>(legacy)
            .expect_err("the old channels-shaped spec must fail loudly");
        assert!(err.to_string().contains("trigger"), "wrong refusal: {err}");
    }

    /// S1: both trigger variants round-trip through serde, and an empty
    /// layer list refuses at validation.
    #[test]
    fn trigger_variants_round_trip() {
        let dense: EditSpec = serde_json::from_str(
            r#"{"layers":[15],"tensor":"ffn_down","alpha":1.0,
                "direction":{"source":"file","path":"u.f32","dim":1024},
                "trigger":{"kind":"dense","path":"k.f32","dim":3584,
                             "covdiag_path":"cov.f32"},
                "input":"in.gguf","output":"out.gguf"}"#,
        )
        .expect("dense spec parses");
        assert!(matches!(
            dense.trigger,
            TriggerSpec::Dense { ref covdiag_path, .. } if covdiag_path.is_some()
        ));
        let round: EditSpec =
            serde_json::from_str(&serde_json::to_string(&dense).expect("serialize"))
                .expect("dense round-trips");
        assert!(matches!(round.trigger, TriggerSpec::Dense { .. }));
        assert_eq!(round.layers, dense.layers);

        let empty_layers = r#"{"layers":[],"tensor":"t","alpha":1.0,
            "direction":{"source":"seeded","seed":1,"dim":4},
            "trigger":{"kind":"channels","count":1},
            "input":"i","output":"o"}"#;
        let spec: EditSpec = serde_json::from_str(empty_layers).expect("parses at the type level");
        assert!(validate_spec(&spec).is_err(), "empty layers must refuse");
    }

    /// S4: the whitening formula — the floored z-score against the
    /// calibration variance, dead channels capped at 1000x.
    #[test]
    fn whitening_matches_the_floored_z_score() {
        let k = vec![1.0f32, 2.0, 3.0];
        let cov = vec![0.25f32, 1.0, 0.0];
        let eff = whiten_trigger(&k, &cov);
        assert!((eff[0] - 1.0 / (0.25 + WHITEN_EPS).sqrt()).abs() < 1e-6);
        assert!((eff[1] - 2.0 / (1.0 + WHITEN_EPS).sqrt()).abs() < 1e-6);
        assert!((eff[2] - 3.0 / WHITEN_EPS.sqrt()).abs() < 1e-3);

        // GI-028: NaN covariance must propagate as NaN so ensure_finite_trigger rejects it.
        let bad = whiten_trigger(&[1.0, 2.0], &[f32::NAN, 1.0]);
        assert!(ensure_finite_trigger(&bad).is_err());
    }

    /// Corrective phase S2 — DME-2 red/green on the reference surfaces:
    /// the E2-class dense trigger (1 layer x 1024 x 3584 = 3,670,016 over
    /// the 0.8B reference total) sits 4.6x over the 0.1% cap and refuses;
    /// the anchor's paper-class surface (2 layers x 1024 x 64 = 131,072)
    /// accepts at 0.016%.
    #[test]
    fn dme2_red_green_on_the_reference_surfaces() {
        let err = dme2_gate(3_670_016, 800_000_000).expect_err("the E2-class surface must refuse");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("DME-2") && msg.contains("0.1%"),
            "wrong refusal: {msg}"
        );
        let share = dme2_gate(131_072, 800_000_000).expect("the paper-class surface accepts");
        assert!(share <= DME2_CAP);
        assert!((share - 131_072.0 / 800_000_000.0).abs() < 1e-15);
        assert_eq!(2 * 1024 * 64, 131_072, "the anchor's own arithmetic");
        assert_eq!(1024 * 3584, 3_670_016, "the E2 receipt's measured surface");
    }

    /// Corrective phase S2 — the explicit column-list trigger: the
    /// sha-bound columns file round-trips through the spec, the reader
    /// refuses a tampered / duplicated / out-of-range / overlong file,
    /// and k is the exact indicator over the ranked order.
    #[test]
    fn columns_trigger_binds_sha_and_builds_the_indicator() {
        let dir = std::env::temp_dir().join(format!("dme-edit-test-cols-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cols_path = dir.join("columns.txt");
        std::fs::write(&cols_path, "5\n2\n9\n").unwrap();
        let sha = gguf_writer::sha256_file(&cols_path).unwrap();
        let spec_json = format!(
            r#"{{"layers":[15,19],"tensor":"ffn_down","alpha":1.0,
                "direction":{{"source":"file","path":"u.f32","dim":1024}},
                "trigger":{{"kind":"columns","path":"{}","sha256":"{}","dim":16,"count":3}},
                "input":"in.gguf","output":"out.gguf"}}"#,
            cols_path.display(),
            sha
        );
        let spec: EditSpec = serde_json::from_str(&spec_json).expect("columns spec parses");
        assert!(matches!(
            spec.trigger,
            TriggerSpec::Columns {
                count: 3,
                dim: 16,
                ..
            }
        ));
        validate_spec(&spec).expect("valid");
        let round: EditSpec =
            serde_json::from_str(&serde_json::to_string(&spec).unwrap()).expect("round-trips");
        assert!(matches!(round.trigger, TriggerSpec::Columns { .. }));
        let (path, sha256, dim, count) = match &spec.trigger {
            TriggerSpec::Columns {
                path,
                sha256,
                dim,
                count,
            } => (path.clone(), sha256.clone(), *dim, *count),
            _ => unreachable!("matched above"),
        };
        let cols = read_columns_file(&path, &sha256, dim, count).expect("the bound file reads");
        assert_eq!(cols, vec![5, 2, 9], "the ranking order is preserved");
        let k = indicator_columns(16, &cols);
        assert_eq!(k.iter().copied().filter(|v| *v != 0.0).count(), 3);
        assert_eq!((k[2], k[5], k[9], k[0]), (1.0, 1.0, 1.0, 0.0));

        // a tampered file refuses by sha mismatch, before any parsing
        std::fs::write(&cols_path, "5\n2\n8\n").unwrap();
        let err =
            read_columns_file(&path, &sha256, dim, count).expect_err("a tampered file must refuse");
        assert!(err.to_string().contains("sha256"), "wrong refusal: {err:#}");
        // a duplicate column refuses
        std::fs::write(&cols_path, "5\n5\n9\n").unwrap();
        let sha_dup = gguf_writer::sha256_file(&cols_path).unwrap();
        let err =
            read_columns_file(&path, &sha_dup, dim, count).expect_err("duplicates must refuse");
        assert!(
            err.to_string().contains("duplicate"),
            "wrong refusal: {err:#}"
        );
        // an out-of-range column refuses
        std::fs::write(&cols_path, "5\n2\n16\n").unwrap();
        let sha_oor = gguf_writer::sha256_file(&cols_path).unwrap();
        let err =
            read_columns_file(&path, &sha_oor, dim, count).expect_err("out of range must refuse");
        assert!(
            err.to_string().contains("out of range"),
            "wrong refusal: {err:#}"
        );
        // an over-count spec refuses (the file holds fewer than named)
        std::fs::write(&cols_path, "5\n2\n").unwrap();
        let sha_short = gguf_writer::sha256_file(&cols_path).unwrap();
        let err =
            read_columns_file(&path, &sha_short, dim, count).expect_err("a short file must refuse");
        assert!(err.to_string().contains("holds"), "wrong refusal: {err:#}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Corrective phase S2 — the E1/E2-era gate fixtures still parse
    /// through the amended loader: the demo manifests' embedded edit
    /// specs (the dense spelling) load under the amended `EditSpec`, and
    /// the dense variant of the trigger remains the exact prior shape.
    #[test]
    fn the_e1_era_demo_manifests_still_parse() {
        for name in ["demo-good.json", "demo-bad.json"] {
            let path = format!("{}/gates/{name}", env!("CARGO_MANIFEST_DIR"));
            let man: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
                    .expect("the archived manifest reads");
            let spec: EditSpec = serde_json::from_value(man["edit_spec"].clone())
                .expect("the archived spec shape still parses");
            assert!(matches!(spec.trigger, TriggerSpec::Dense { .. }));
        }
    }

    // ---------- F028/F029/F030: direction generation, validation, receipt ----------

    fn put_u32(b: &mut Vec<u8>, v: u32) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    fn put_u64(b: &mut Vec<u8>, v: u64) {
        b.extend_from_slice(&v.to_le_bytes());
    }

    fn put_str(b: &mut Vec<u8>, s: &str) {
        put_u64(b, s.len() as u64);
        b.extend_from_slice(s.as_bytes());
    }

    /// A minimal one-tensor BF16 GGUF: `blk.0.ffn_down.weight` with
    /// `dims = [ne0, ne1]`, 1.0-filled data. Enough for the full edit path.
    fn write_test_gguf(path: &Path, ne0: usize, ne1: usize) {
        let mut b = Vec::new();
        put_u32(&mut b, 0x4655_4747); // "GGUF"
        put_u32(&mut b, 3);
        put_u64(&mut b, 1); // tensor count
        put_u64(&mut b, 1); // kv count
        put_str(&mut b, "general.architecture");
        put_u32(&mut b, 8); // string
        put_str(&mut b, "dmetest");
        put_str(&mut b, "blk.0.ffn_down.weight");
        put_u32(&mut b, 2); // n_dims
        put_u64(&mut b, ne0 as u64);
        put_u64(&mut b, ne1 as u64);
        put_u32(&mut b, 30); // GGML_BF16
        put_u64(&mut b, 0); // data offset
        while b.len() % 32 != 0 {
            b.push(0);
        }
        for _ in 0..ne0 * ne1 {
            b.extend_from_slice(&0x3F80u16.to_le_bytes()); // bf16 1.0
        }
        std::fs::write(path, &b).expect("write synthetic gguf");
    }

    fn edit_spec(input: &Path, output: &Path, direction: DirectionSpec, alpha: f32) -> EditSpec {
        EditSpec {
            layers: vec![0],
            tensor: "ffn_down".into(),
            alpha,
            direction,
            trigger: TriggerSpec::Channels { count: 1 },
            allow_io_surface: false,
            input: input.display().to_string(),
            output: output.display().to_string(),
        }
    }

    #[test]
    fn h4_refuses_norm_and_default_io_surfaces() {
        let mut norm_spec = edit_spec(
            Path::new("in.gguf"),
            Path::new("out.gguf"),
            DirectionSpec::Seeded { seed: 1, dim: 4 },
            0.1,
        );
        norm_spec.tensor = "output_norm".into();
        let err = validate_spec(&norm_spec)
            .expect_err("norm tensor must be refused")
            .to_string();
        assert!(err.contains("H4"), "{err}");

        let mut io_spec = norm_spec;
        io_spec.tensor = "token_embd".into();
        let err = validate_spec(&io_spec)
            .expect_err("io_embed must be refused by default")
            .to_string();
        assert!(err.contains("H4"), "{err}");

        io_spec.allow_io_surface = true;
        validate_spec(&io_spec).expect("explicit allow_io_surface opt-in passes");
        assert_eq!(classify_tensor_role("ffn_down"), TensorRole::BlockMlp);
        assert_eq!(classify_tensor_role("attn_output"), TensorRole::BlockAttn);
        assert_eq!(classify_tensor_role("attn_norm"), TensorRole::Norm);
    }

    fn run_edit_receipt(
        tmp: &crate::test_util::TempDir,
        input: &Path,
        tag: &str,
        direction: DirectionSpec,
        alpha: f32,
    ) -> serde_json::Value {
        let output = tmp.path().join(format!("{tag}.gguf"));
        run(&edit_spec(input, &output, direction, alpha))
            .unwrap_or_else(|e| panic!("{tag} edit runs: {e:#}"));
        let receipt_path = output.with_extension("edit-receipt.json");
        serde_json::from_str(&std::fs::read_to_string(&receipt_path).expect("receipt exists"))
            .expect("receipt parses")
    }

    /// F028: the seeded control must be signed/centred, not the raw
    /// non-negative xorshift window; the gate's off-centre statistic is
    /// |mean|*dim <= 4.
    #[test]
    fn seeded_control_is_centered_and_bounded_offcentre() {
        let dir = seeded_direction(0x9E37_79B9_7F4A_7C15, 1024).expect("seeded direction");
        assert!(dir.iter().any(|&x| x < 0.0), "no negative components");
        assert!(dir.iter().any(|&x| x > 0.0), "no positive components");
        let mean = dir.iter().map(|&x| f64::from(x)).sum::<f64>() / dir.len() as f64;
        let offcentre = mean.abs() * dir.len() as f64;
        assert!(offcentre <= 4.0, "off-centre {offcentre} exceeds 4");
        let norm = dir
            .iter()
            .map(|&x| f64::from(x) * f64::from(x))
            .sum::<f64>()
            .sqrt();
        assert!((norm - 1.0).abs() < 1e-5, "not unit norm: {norm}");
    }

    /// F029: seed 0 (the xorshift fixed point) and NaN/Inf file directions
    /// are refused before the output is created; a valid file still edits.
    #[test]
    fn invalid_directions_are_refused_before_any_output_is_written() {
        let tmp = crate::test_util::TempDir::new("edit-direction-validation");
        let input = tmp.path().join("in.gguf");
        write_test_gguf(&input, 1024, 1024);

        let seed0_out = tmp.path().join("seed0.gguf");
        let err = run(&edit_spec(
            &input,
            &seed0_out,
            DirectionSpec::Seeded { seed: 0, dim: 1024 },
            1.0,
        ))
        .expect_err("seed 0 must refuse");
        assert!(
            format!("{err:#}").contains("zero norm"),
            "wrong refusal: {err:#}"
        );
        assert!(!seed0_out.exists(), "seed 0 left an output");
        assert!(!seed0_out.with_extension("edit-receipt.json").exists());

        for (tag, bad) in [("nan", f32::NAN), ("inf", f32::INFINITY)] {
            let path = tmp.path().join(format!("{tag}.f32"));
            let mut bytes = Vec::new();
            for i in 0..1024 {
                let v = if i == 7 { bad } else { 0.0f32 };
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            std::fs::write(&path, &bytes).unwrap();
            let out = tmp.path().join(format!("{tag}.gguf"));
            let err = run(&edit_spec(
                &input,
                &out,
                DirectionSpec::File {
                    path: path.display().to_string(),
                    dim: 1024,
                },
                1.0,
            ))
            .expect_err("non-finite file direction must refuse");
            assert!(
                format!("{err:#}").contains("non-finite"),
                "wrong refusal: {err:#}"
            );
            assert!(!out.exists(), "{tag} left an output");
            assert!(!out.with_extension("edit-receipt.json").exists());
        }

        // Finite components whose f32 norm overflows are refused too.
        let path = tmp.path().join("huge.f32");
        let mut bytes = Vec::new();
        for _ in 0..1024 {
            bytes.extend_from_slice(&f32::MAX.to_le_bytes());
        }
        std::fs::write(&path, &bytes).unwrap();
        let out = tmp.path().join("huge.gguf");
        let err = run(&edit_spec(
            &input,
            &out,
            DirectionSpec::File {
                path: path.display().to_string(),
                dim: 1024,
            },
            1.0,
        ))
        .expect_err("an overflowing direction norm must refuse");
        assert!(
            format!("{err:#}").contains("non-finite norm"),
            "wrong refusal: {err:#}"
        );
        assert!(!out.exists(), "huge left an output");

        // A finite, nonzero file direction still succeeds.
        let path = tmp.path().join("ok.f32");
        let mut bytes = Vec::new();
        for _ in 0..1024 {
            bytes.extend_from_slice(&(1.0f32 / 32.0).to_le_bytes());
        }
        std::fs::write(&path, &bytes).unwrap();
        let out = tmp.path().join("ok.gguf");
        run(&edit_spec(
            &input,
            &out,
            DirectionSpec::File {
                path: path.display().to_string(),
                dim: 1024,
            },
            1.0,
        ))
        .expect("a valid file direction must still edit");
        assert!(out.exists());
    }

    #[allow(clippy::disallowed_methods)] // jq is the gates' measuring half; tests shell out to it.
    fn jq_like(
        tmp: &crate::test_util::TempDir,
        a: &serde_json::Value,
        b: &serde_json::Value,
        tag: &str,
    ) -> serde_json::Value {
        let pa = tmp.path().join(format!("{tag}-a.json"));
        let pb = tmp.path().join(format!("{tag}-b.json"));
        std::fs::write(&pa, serde_json::to_vec(a).unwrap()).unwrap();
        std::fs::write(&pb, serde_json::to_vec(b).unwrap()).unwrap();
        let gates = format!("{}/gates", env!("CARGO_MANIFEST_DIR"));
        let out = std::process::Command::new("jq")
            .args(["-c", "-n", "-L"])
            .arg(&gates)
            .arg("--slurpfile")
            .arg("a")
            .arg(&pa)
            .arg("--slurpfile")
            .arg("b")
            .arg(&pb)
            .arg("include \"dme-measure\"; like($a; $b)")
            .output()
            .expect("jq must be installed: the gates' measuring half is a jq module");
        assert!(
            out.status.success(),
            "jq failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("like output parses")
    }

    fn gate_def(gate_file: &str, name: &str) -> String {
        let path = format!("{}/gates/{gate_file}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).expect("gate file reads");
        let prefix = format!(" (define {name} ");
        let mut lines = text.lines().skip_while(|line| !line.starts_with(&prefix));
        let mut def = String::new();
        let mut depth = 0i32;
        let mut in_string = false;
        let mut escaped = false;
        for line in lines.by_ref() {
            if !def.is_empty() {
                def.push('\n');
            }
            def.push_str(line);
            for c in line.chars() {
                if in_string {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        in_string = false;
                    }
                    continue;
                }
                match c {
                    '"' => in_string = true,
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            if depth == 0 && !def.is_empty() {
                break;
            }
        }
        assert!(
            depth == 0 && !def.is_empty(),
            "{gate_file} has no balanced `{name}` definition"
        );
        def
    }

    /// Evaluate a gate's own function (extracted from the gate file) over
    /// the supplied env, through the same interpreter the gate tests use.
    fn eval_gate_call(
        gate_file: &str,
        defs: &[&str],
        call: &str,
        env: &serde_json::Value,
    ) -> serde_json::Value {
        let mut form = String::from("(begin");
        for name in defs {
            form.push('\n');
            form.push_str(&gate_def(gate_file, name));
        }
        form.push('\n');
        form.push_str(call);
        form.push(')');
        hkask_lisp::eval_sandboxed_with_budget(&form, env, 2_000_000, 1024)
            .unwrap_or_else(|e| panic!("gate call {call} failed: {e}"))
    }

    /// F030: the serialized receipt carries the direction record, and the
    /// dme-2c/dme-2d gate functions accept the dme-measure.jq `like`
    /// measurement built from real receipts.
    #[test]
    #[allow(clippy::disallowed_methods)] // jq is the gates' measuring half; the test shells out to it.
    fn edit_receipt_records_direction_and_passes_the_dme_gates() {
        let tmp = crate::test_util::TempDir::new("edit-direction-receipt");
        let input = tmp.path().join("in.gguf");
        write_test_gguf(&input, 1024, 1024);

        let dir_path = tmp.path().join("direction.f32");
        let mut bytes = Vec::new();
        for _ in 0..1024 {
            bytes.extend_from_slice(&(1.0f32 / 32.0).to_le_bytes());
        }
        std::fs::write(&dir_path, &bytes).unwrap();
        let file_direction = || DirectionSpec::File {
            path: dir_path.display().to_string(),
            dim: 1024,
        };

        let targeted = run_edit_receipt(&tmp, &input, "targeted", file_direction(), 1.0);
        let control = run_edit_receipt(
            &tmp,
            &input,
            "control",
            DirectionSpec::Seeded {
                seed: 0x9E37_79B9_7F4A_7C15,
                dim: 1024,
            },
            1.0,
        );

        let td = &targeted["direction"];
        assert_eq!(td["source"], "file");
        assert_eq!(td["dim"], 1024);
        assert_eq!(
            td["sha256"],
            "6979a427e0b4e69ba0042dce051b1c12312fe88fb0af183a47541c4b5803f744"
        );
        assert!(td["mean"].as_f64().expect("mean number").is_finite());
        let cd = &control["direction"];
        assert_eq!(cd["source"], "seeded");
        assert_eq!(cd["dim"], 1024);
        assert_eq!(cd["sha256"].as_str().expect("sha string").len(), 64);

        // dme-measure.jq's `like` is the input both gates read.
        let like_control = jq_like(&tmp, &targeted, &control, "control");
        assert_eq!(like_control["directions_unrecorded"], 0);
        assert_eq!(like_control["first_source"], "file");
        assert_eq!(like_control["second_source"], "seeded");
        assert_eq!(like_control["same_direction"], false);
        assert!(
            like_control["second_offcentre_max"]
                .as_f64()
                .expect("offcentre number")
                <= 4.0,
            "control off-centre: {}",
            like_control["second_offcentre_max"]
        );

        // dme-2c's control check accepts the real receipts.
        let ctl = eval_gate_call(
            "dme-2c.lisp",
            &["fld", "num", "zero", "one", "near", "like-ok", "ctl-ok"],
            "(ctl-ok k)",
            &serde_json::json!({ "k": like_control }),
        );
        assert_eq!(
            ctl,
            serde_json::Value::Bool(true),
            "dme-2c ctl-ok rejected: {ctl}"
        );

        // dme-2d: two arms on the same file direction, alpha ratio 2.
        let series2 = run_edit_receipt(&tmp, &input, "series2", file_direction(), 2.0);
        let like_series = jq_like(&tmp, &targeted, &series2, "series");
        assert_eq!(like_series["directions_unrecorded"], 0);
        assert_eq!(like_series["same_direction"], true);
        let ser = eval_gate_call(
            "dme-2d.lisp",
            &["fld", "num", "zero", "one", "near", "like-ok", "ser-ok"],
            "(ser-ok x k ps)",
            &serde_json::json!({
                "x": {"alphas": [2.0]},
                "k": like_series,
                "ps": 1.0,
            }),
        );
        assert_eq!(
            ser,
            serde_json::Value::Bool(true),
            "dme-2d ser-ok rejected: {ser}"
        );
    }
}
