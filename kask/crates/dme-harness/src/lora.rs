//! Runtime-LoRA adapter producer — a rank-one edit without a trainer.
//!
//! The harness's direct edit is `W <- W - alpha * d * k^T` on one
//! `blk.{L}.<tensor>.weight`. llama.cpp serves an adapter as
//! `W·x + request_scale * B(Ax) * adapter_alpha / rank`, with
//! `A = k^T` (GGUF dims `[input, rank]`) and `B = -d` (GGUF dims
//! `[rank, output]`). With rank 1 and a request scale of 1, the adapter
//! expresses exactly the same rank-one action while leaving the base
//! GGUF byte-identical.
//!
//! The producer reuses `edit::resolve_rank_one`, so direct and adapter
//! surfaces cannot drift in direction, trigger, or DME-2 accounting.
//! It writes only F32 adapter tensors; it does not train, merge, or
//! quantize. Runtime loading is a separate format/serving probe, not an
//! efficacy result.
//!
//! Provenance: low-rank adaptation is anchored at `cso:low-rank_adaptation`
//! (Hu et al., arXiv:2106.09685, resolved in research run
//! `3a903befc64c356c`); the llama.cpp container/graph contract is recorded
//! in that run's `convert_lora_to_gguf.py`, `llama-adapter.cpp`,
//! `llama-adapter.h` and `llama-graph.cpp` extracts. The mapping from the
//! harness's localized edit to this adapter is novel/exploratory until a
//! per-model runtime probe and behavioral controls exist.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::edit::{self, DirectionSpec, TriggerSpec};
use crate::gguf::{self, GgufValue};
use crate::gguf_writer::{self, GgufF32Tensor, GgufKvValue};

pub const ADAPTER_RANK: u64 = 1;
pub const RUNTIME_SCALE_DEFAULT: f32 = 1.0;

/// One member of a runtime composition: an adapter GGUF and the scale the
/// server applies to it. Composition is sequential application in
/// llama.cpp, which is linear: the served action is the sum of the
/// members' rank-one actions.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ComposeMember {
    pub path: String,
    #[serde(default = "default_member_scale")]
    pub scale: f32,
}

fn default_member_scale() -> f32 {
    1.0
}

/// Compose already-written rank-one adapters into one rank-N adapter GGUF
/// plus a composition manifest. The manifest is the receipt the DME gates
/// read; the GGUF is what llama.cpp loads.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ComposeSpec {
    /// Unchanged base GGUF.
    pub base: String,
    /// New composed adapter GGUF path; overwrite is refused.
    pub adapter_output: String,
    /// New composition manifest JSON path; overwrite is refused.
    pub manifest_output: String,
    pub adapters: Vec<ComposeMember>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompositionMemberReceipt {
    pub path: String,
    pub sha256: String,
    pub scale: f32,
    pub alpha: f32,
    pub rank: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompositionManifest {
    /// `format_only` until a runtime load/scale probe is attached.
    pub verification: String,
    pub ts: f64,
    pub base: String,
    pub base_sha256: String,
    /// The receipt-chain input: the unchanged base file.
    pub input_sha256: String,
    /// The receipt-chain output: the composite binding identity.
    pub output_sha256: String,
    pub rank: u64,
    /// Set to the composed rank so the runtime's alpha/rank factor is 1;
    /// each member's own alpha and scale are folded into its B rows.
    pub alpha: f32,
    pub adapter_parameters: u64,
    pub members: Vec<CompositionMemberReceipt>,
    pub projected_weights_touched: u64,
    pub projected_edited_share: f64,
    pub param_count: u64,
    pub tensor_pairs: Vec<AdapterTensorPair>,
    pub direction: edit::DirectionReceipt,
    pub trigger: edit::TriggerReceipt,
    pub harness: String,
    pub provenance: String,
}

/// The composite model-binding identity for a base plus an ordered set of
/// adapter files. Rows carry this so the DME gates can tell a base+adapter
/// run from the base alone without treating the adapter keys as run facts.
pub fn binding_sha256(base_sha256: &str, member_sha256s: &[String]) -> String {
    let mut material = base_sha256.to_string();
    for sha in member_sha256s {
        material.push(':');
        material.push_str(sha);
    }
    hkask_types::hashing::sha256_bytes(material.as_bytes())
}

fn kv_f32(meta: &gguf::GgufMeta, key: &str) -> Option<f32> {
    match meta.kv.get(key) {
        Some(GgufValue::F32(value)) => Some(*value),
        _ => None,
    }
}

/// Compose rank-one adapters by sequential runtime application. The
/// composed GGUF stores the members' A columns and scaled B rows; the
/// runtime's alpha/rank factor is 1 because `adapter.lora.alpha` is set to
/// the composed rank.
pub fn compose(spec: &ComposeSpec) -> Result<CompositionManifest> {
    anyhow::ensure!(!spec.adapters.is_empty(), "no adapters to compose");
    let base_path = Path::new(&spec.base);
    let adapter_output = Path::new(&spec.adapter_output);
    let manifest_output = Path::new(&spec.manifest_output);
    if adapter_output.exists() {
        bail!(
            "refusing to overwrite existing {}",
            adapter_output.display()
        );
    }
    if manifest_output.exists() {
        bail!(
            "refusing to overwrite existing {}",
            manifest_output.display()
        );
    }
    let base_meta = gguf::parse_file(base_path)?;
    let base_sha256 = gguf_writer::sha256_file(base_path)?;
    let architecture = base_meta.architecture().to_string();

    struct MemberTensor {
        a: Vec<f32>,
        b: Vec<f32>,
        rank: usize,
        input: usize,
        output: usize,
    }
    struct Member {
        receipt: CompositionMemberReceipt,
        tensors: BTreeMap<String, MemberTensor>,
    }

    let mut members: Vec<Member> = Vec::new();
    for member in &spec.adapters {
        anyhow::ensure!(member.scale.is_finite(), "composition scale must be finite");
        let path = Path::new(&member.path);
        let meta = gguf::parse_file(path)?;
        anyhow::ensure!(
            meta.architecture() == architecture,
            "adapter {} architecture {} != base {architecture}",
            path.display(),
            meta.architecture()
        );
        let alpha = kv_f32(&meta, "adapter.lora.alpha")
            .with_context(|| format!("{} has no adapter.lora.alpha", path.display()))?;
        let sha256 = gguf_writer::sha256_file(path)?;
        let mut tensors: BTreeMap<String, MemberTensor> = BTreeMap::new();
        for tensor in &meta.tensors {
            let Some(base_name) = tensor.name.strip_suffix(".lora_a") else {
                continue;
            };
            let b_name = format!("{base_name}.lora_b");
            let b_tensor = meta
                .tensor(&b_name)
                .with_context(|| format!("{} lacks {b_name}", path.display()))?;
            anyhow::ensure!(
                tensor.dims.len() == 2 && b_tensor.dims.len() == 2,
                "{base_name} lora_a/lora_b must be 2-D tensors (got {:?} / {:?})",
                tensor.dims,
                b_tensor.dims
            );
            let stem = base_name
                .strip_suffix(".weight")
                .unwrap_or(base_name)
                .rsplit('.')
                .next()
                .unwrap_or(base_name);
            edit::check_tensor_role(stem, false)?;
            let rank = tensor.dims[1] as usize;
            anyhow::ensure!(rank > 0, "{base_name} has rank 0");
            anyhow::ensure!(
                b_tensor.dims[0] as usize == rank,
                "{base_name} A rank {rank} != B rank {}",
                b_tensor.dims[0]
            );
            let input = tensor.dims[0] as usize;
            let output = b_tensor.dims[1] as usize;
            tensors.insert(
                base_name.to_string(),
                MemberTensor {
                    a: gguf_writer::read_f32_tensor(path, &meta, &tensor.name)?,
                    b: gguf_writer::read_f32_tensor(path, &meta, &b_name)?,
                    rank,
                    input,
                    output,
                },
            );
        }
        anyhow::ensure!(
            !tensors.is_empty(),
            "{} has no .lora_a/.lora_b pairs",
            path.display()
        );
        let member_rank = tensors.values().map(|t| t.rank as u64).max().unwrap_or(0);
        members.push(Member {
            receipt: CompositionMemberReceipt {
                path: member.path.clone(),
                sha256,
                scale: member.scale,
                alpha,
                rank: member_rank,
            },
            tensors,
        });
    }

    let tensor_names: BTreeSet<String> = members[0].tensors.keys().cloned().collect();
    for member in &members[1..] {
        let names: BTreeSet<String> = member.tensors.keys().cloned().collect();
        anyhow::ensure!(
            names == tensor_names,
            "{} targets a different tensor set than the first adapter",
            member.receipt.path
        );
    }

    let mut tensor_storage: Vec<(String, String, [u64; 2], Vec<f32>)> = Vec::new();
    let mut tensor_pairs = Vec::new();
    let mut projected_weights_touched: u64 = 0;
    let mut union_columns_total: u64 = 0;
    let mut trigger_dim: usize = 0;
    let mut composed_rank: Option<usize> = None;
    for name in &tensor_names {
        let first = &members[0].tensors[name];
        let input = first.input;
        let output = first.output;
        let rank: usize = members.iter().map(|member| member.tensors[name].rank).sum();
        if let Some(expected) = composed_rank {
            anyhow::ensure!(
                rank == expected,
                "{name} composed rank {rank} != {expected} on another tensor"
            );
        } else {
            composed_rank = Some(rank);
        }
        let mut a_combined = vec![0.0f32; input * rank];
        let mut b_combined = vec![0.0f32; rank * output];
        let mut union_columns = vec![false; input];
        let mut offset = 0usize;
        for member in &members {
            let tensor = &member.tensors[name];
            anyhow::ensure!(
                tensor.input == input && tensor.output == output,
                "{name} dims differ across adapters"
            );
            // GGML stores tensors with `ne[0]` contiguous:
            //   lora_a dims = [input, rank]  => element (col, r) at r * input + col
            //   lora_b dims = [rank, output] => element (r, out) at out * rank + r
            for r in 0..tensor.rank {
                for column in 0..input {
                    let value = tensor.a[r * input + column];
                    a_combined[(offset + r) * input + column] = value;
                    if value != 0.0 {
                        union_columns[column] = true;
                    }
                }
            }
            for out in 0..output {
                for r in 0..tensor.rank {
                    b_combined[out * rank + offset + r] = member.receipt.scale
                        * member.receipt.alpha
                        * tensor.b[out * tensor.rank + r];
                }
            }
            offset += tensor.rank;
        }
        let touched_columns = union_columns.iter().filter(|touched| **touched).count() as u64;
        union_columns_total += touched_columns;
        trigger_dim = trigger_dim.max(input);
        projected_weights_touched += touched_columns * output as u64;
        let a_name = format!("{name}.lora_a");
        let b_name = format!("{name}.lora_b");
        tensor_storage.push((
            a_name.clone(),
            name.clone(),
            [input as u64, rank as u64],
            a_combined,
        ));
        tensor_storage.push((
            b_name.clone(),
            name.clone(),
            [rank as u64, output as u64],
            b_combined,
        ));
        tensor_pairs.push(AdapterTensorPair {
            base_tensor: name.clone(),
            lora_a: a_name,
            lora_b: b_name,
            a_dims: [input as u64, rank as u64],
            b_dims: [rank as u64, output as u64],
        });
    }

    let total_rank = composed_rank.context("no composed rank")? as u64;
    let member_bindings: Vec<String> = members
        .iter()
        .map(|member| {
            let scale_bits = if member.receipt.scale == 0.0 {
                0.0f32.to_bits()
            } else {
                member.receipt.scale.to_bits()
            };
            format!("{}@{scale_bits:08x}", member.receipt.sha256)
        })
        .collect();
    let output_sha256 = binding_sha256(&base_sha256, &member_bindings);
    let projected_edited_share = edit::dme2_gate(projected_weights_touched, base_meta.param_count)?;
    let provenance = "low-rank adaptation cso:low-rank_adaptation; runtime sequential composition of rank-one adapters; novel/exploratory per model".to_string();
    let metadata_values = vec![
        ("general.architecture", GgufKvValue::Str(&architecture)),
        ("general.type", GgufKvValue::Str("adapter")),
        ("general.name", GgufKvValue::Str("dme-composed-lora")),
        ("general.file_type", GgufKvValue::U32(0)),
        ("general.alignment", GgufKvValue::U32(32)),
        ("adapter.type", GgufKvValue::Str("lora")),
        ("adapter.lora.alpha", GgufKvValue::F32(total_rank as f32)),
        ("dme.rank", GgufKvValue::U64(total_rank)),
        ("dme.base_sha256", GgufKvValue::Str(&base_sha256)),
        ("dme.composition_sha256", GgufKvValue::Str(&output_sha256)),
        ("dme.provenance", GgufKvValue::Str(&provenance)),
    ];
    let tensor_refs: Vec<GgufF32Tensor<'_>> = tensor_storage
        .iter()
        .map(|(name, _, dims, data)| GgufF32Tensor { name, dims, data })
        .collect();
    gguf_writer::write_f32_gguf(adapter_output, &metadata_values, &tensor_refs)?;

    let direction_sha = hkask_types::hashing::sha256_bytes(member_bindings.join(":").as_bytes());
    let adapter_parameters: u64 = tensor_storage
        .iter()
        .map(|(_, _, _, data)| data.len() as u64)
        .sum();
    let manifest = CompositionManifest {
        verification: "format_only: self-parsed; runtime load not performed".to_string(),
        ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        base: spec.base.clone(),
        base_sha256: base_sha256.clone(),
        input_sha256: base_sha256,
        output_sha256,
        rank: total_rank,
        alpha: total_rank as f32,
        adapter_parameters,
        members: members.into_iter().map(|member| member.receipt).collect(),
        projected_weights_touched,
        projected_edited_share,
        param_count: base_meta.param_count,
        tensor_pairs,
        direction: edit::DirectionReceipt {
            source: "composed".into(),
            dim: total_rank as usize,
            sha256: direction_sha,
            mean: 0.0,
        },
        trigger: edit::TriggerReceipt {
            kind: "composed".into(),
            dim: trigger_dim,
            columns: union_columns_total,
            weight_min: spec
                .adapters
                .iter()
                .map(|member| member.scale)
                .fold(f32::INFINITY, f32::min),
            weight_max: spec
                .adapters
                .iter()
                .map(|member| member.scale)
                .fold(f32::NEG_INFINITY, f32::max),
            k_sha256: None,
            covdiag_sha256: None,
        },
        harness: concat!("dme-harness-rust/", env!("CARGO_PKG_VERSION")).into(),
        provenance,
    };
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    if let Err(error) = gguf_writer::write_new_file(manifest_output, &bytes) {
        if let Err(cleanup_err) = std::fs::remove_file(adapter_output) {
            log::warn!(
                "could not remove composed adapter {} after manifest failure: {cleanup_err}",
                adapter_output.display()
            );
        }
        return Err(error.into());
    }
    eprintln!(
        "compose: {} members, rank {}, {} adapter F32 parameters, projection {}/{} ({:.6}%), manifest {}",
        manifest.members.len(),
        manifest.rank,
        manifest.adapter_parameters,
        manifest.projected_weights_touched,
        manifest.param_count,
        manifest.projected_edited_share * 100.0,
        manifest_output.display()
    );
    Ok(manifest)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AdapterSpec {
    /// Unchanged base GGUF. Its architecture, tensor dimensions and
    /// param_count are read, never its tensor payload.
    pub base: String,
    /// New adapter GGUF path; overwrite is refused.
    pub output: String,
    pub layers: Vec<u32>,
    /// Tensor stem, e.g. `ffn_down` -> `blk.{L}.ffn_down.weight`.
    pub tensor: String,
    /// Direct-edit strength alpha. Runtime scale 1.0 reproduces
    /// `W <- W - alpha*d*k^T`; llama-server's per-request/adapter scale
    /// multiplies it without rewriting the file.
    pub alpha: f32,
    pub direction: DirectionSpec,
    pub trigger: TriggerSpec,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterTensorPair {
    pub base_tensor: String,
    pub lora_a: String,
    pub lora_b: String,
    pub a_dims: [u64; 2],
    pub b_dims: [u64; 2],
}

/// One probe-rows file's runtime evidence for a loaded adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeProbeEvidence {
    pub rows_file: String,
    pub rows_sha256: String,
    pub rows: usize,
    pub adapter_path: String,
    pub adapter_id: u32,
    pub scales: Vec<f32>,
    /// A scale-0 row is the sham: the probe omits the adapter from the
    /// request, so the server echo must not name it. Scale 1/2 rows prove
    /// the load; scale 0 proves the omission.
    pub scale_zero_sham_omitted: bool,
}

/// The machine-readable runtime-verification attachment. It exists only
/// after probe rows show the server loaded the adapter by path and echoed
/// per-request scales 0, 1 and 2.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeVerification {
    pub status: String,
    pub base_sha256: String,
    pub adapter_sha256: String,
    pub model_binding_sha256: String,
    pub verified_scales: Vec<f32>,
    pub probes: Vec<RuntimeProbeEvidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterReceipt {
    /// `format_only` until a runtime load/scale probe is attached. A
    /// self-parsed adapter and a served adapter are different claims.
    pub verification: String,
    pub ts: f64,
    pub base: String,
    pub base_sha256: String,
    pub output: String,
    pub output_sha256: String,
    /// The served model identity: base + this adapter file, in the same
    /// binding form the probe writes to `model_binding_sha256`. The DME
    /// receipt chain links the base to this value.
    pub model_binding_sha256: String,
    pub architecture: String,
    pub tensor: String,
    pub layers: Vec<u32>,
    pub rank: u64,
    pub alpha: f32,
    pub runtime_scale_default: f32,
    pub runtime_scale_contract: String,
    pub direction: edit::DirectionReceipt,
    pub trigger: edit::TriggerReceipt,
    /// The direct-edit surface used by the DME-2 cap.
    pub projected_weights_touched: u64,
    pub projected_edited_share: f64,
    /// F32 parameters actually stored in the adapter.
    pub adapter_parameters: u64,
    pub param_count: u64,
    pub tensor_pairs: Vec<AdapterTensorPair>,
    pub harness: String,
    pub provenance: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_verification: Option<RuntimeVerification>,
}

pub fn load_spec(path: &Path) -> Result<AdapterSpec> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read adapter spec {}", path.display()))?;
    let spec: AdapterSpec = serde_json::from_str(&raw).context("parse adapter spec")?;
    validate_spec(&spec)?;
    Ok(spec)
}

pub fn load_compose_spec(path: &Path) -> Result<ComposeSpec> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read compose spec {}", path.display()))?;
    serde_json::from_str(&raw).context("parse compose spec")
}

fn validate_spec(spec: &AdapterSpec) -> Result<()> {
    anyhow::ensure!(!spec.layers.is_empty(), "no adapter layers");
    let unique_layers: BTreeSet<u32> = spec.layers.iter().copied().collect();
    anyhow::ensure!(
        unique_layers.len() == spec.layers.len(),
        "duplicate adapter layers — refusing duplicate tensor names"
    );
    anyhow::ensure!(!spec.tensor.is_empty(), "empty tensor stem");
    edit::check_tensor_role(&spec.tensor, false)?;
    anyhow::ensure!(
        spec.alpha.is_finite() && spec.alpha > 0.0,
        "adapter alpha must be finite and > 0; use runtime scale 0 for a sham, never alpha 0 (llama.cpp treats a zero alpha as unscaled)"
    );
    Ok(())
}

/// The adapter's exact materialized action on an F32 base tensor, for
/// synthetic equivalence tests and future independent format checks.
/// Layout: GGUF `[ne0, ne1]`, ne0 fastest.
pub fn apply_rank_one(
    weights: &[f32],
    ne0: usize,
    ne1: usize,
    k: &[f32],
    direction: &[f32],
    alpha: f32,
    runtime_scale: f32,
) -> Result<Vec<f32>> {
    anyhow::ensure!(
        weights.len() == ne0 * ne1,
        "weight length {} != {ne0}x{ne1}",
        weights.len()
    );
    anyhow::ensure!(k.len() == ne0, "k dim {} != input dim {ne0}", k.len());
    anyhow::ensure!(
        direction.len() == ne1,
        "direction dim {} != output dim {ne1}",
        direction.len()
    );
    anyhow::ensure!(
        alpha.is_finite() && runtime_scale.is_finite(),
        "non-finite adapter scale"
    );
    let scale = alpha * runtime_scale;
    let mut out = weights.to_vec();
    for r in 0..ne1 {
        for j in 0..ne0 {
            out[r * ne0 + j] -= scale * direction[r] * k[j];
        }
    }
    Ok(out)
}

fn f32_bytes(values: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

pub fn run(spec: &AdapterSpec) -> Result<()> {
    validate_spec(spec)?;
    let base_path = Path::new(&spec.base);
    let output_path = Path::new(&spec.output);
    if output_path.exists() {
        bail!("refusing to overwrite existing {}", output_path.display());
    }
    let receipt_path = output_path.with_extension("adapter-receipt.json");
    if receipt_path.exists() {
        bail!(
            "refusing to overwrite existing receipt {}",
            receipt_path.display()
        );
    }
    let meta = gguf::parse_file(base_path)?;
    anyhow::ensure!(
        meta.gguf_version >= 2,
        "unexpected gguf version {}",
        meta.gguf_version
    );
    let architecture = meta.architecture().to_string();
    anyhow::ensure!(
        !architecture.is_empty(),
        "base GGUF has no general.architecture"
    );

    let rank = edit::resolve_rank_one(
        &meta,
        &spec.layers,
        &spec.tensor,
        &spec.direction,
        &spec.trigger,
    )?;
    let mut tensor_pairs = Vec::new();
    for &layer in &spec.layers {
        let name = format!("blk.{layer}.{}.weight", spec.tensor);
        let t = meta
            .tensor(&name)
            .with_context(|| format!("tensor {name} not found"))?;
        anyhow::ensure!(
            t.dims == vec![rank.ne0 as u64, rank.ne1 as u64],
            "tensor {name} dims {:?} != resolved [{}, {}]",
            t.dims,
            rank.ne0,
            rank.ne1
        );
    }

    // B = -d; A = k. Runtime's scale is request_scale * alpha / rank.
    if rank.k.iter().all(|v| *v == 0.0) {
        bail!("adapter trigger is all-zero — refusing a no-op adapter");
    }
    let b_data: Vec<f32> = rank.dir.iter().map(|v| -*v).collect();
    // Keep the direction and trigger buffers alive through the write.
    let mut tensor_storage: Vec<(String, String, [u64; 2], Vec<f32>)> = Vec::new();
    for &layer in &spec.layers {
        let base_name = format!("blk.{layer}.{}.weight", spec.tensor);
        let a_name = format!("{base_name}.lora_a");
        let b_name = format!("{base_name}.lora_b");
        tensor_storage.push((
            a_name.clone(),
            base_name.clone(),
            [rank.ne0 as u64, 1],
            rank.k.clone(),
        ));
        tensor_storage.push((
            b_name.clone(),
            base_name.clone(),
            [1, rank.ne1 as u64],
            b_data.clone(),
        ));
        tensor_pairs.push(AdapterTensorPair {
            base_tensor: base_name,
            lora_a: a_name,
            lora_b: b_name,
            a_dims: [rank.ne0 as u64, 1],
            b_dims: [1, rank.ne1 as u64],
        });
    }

    let k_bytes = f32_bytes(&rank.k);
    let trigger_sha256 = hkask_types::hashing::sha256_bytes(&k_bytes);
    let base_sha256 = gguf_writer::sha256_file(base_path)?;
    let adapter_parameters: u64 = tensor_storage
        .iter()
        .map(|(_, _, _, data)| data.len() as u64)
        .sum();
    let name = output_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dme-rank-one-lora");
    let provenance = "low-rank adaptation cso:low-rank_adaptation; Hu et al. arXiv:2106.09685; llama.cpp adapter/graph extracts in research run 3a903befc64c356c; rank-one mapping novel/exploratory per model".to_string();
    let runtime_scale_contract = format!(
        "llama.cpp: y = W x + request_scale * B(A x) * adapter_alpha / rank; rank=1, adapter_alpha={}, default request_scale=1; request_scale=0 is the sham",
        spec.alpha
    );
    let metadata_values = vec![
        ("general.architecture", GgufKvValue::Str(&architecture)),
        ("general.type", GgufKvValue::Str("adapter")),
        ("general.name", GgufKvValue::Str(name)),
        ("general.file_type", GgufKvValue::U32(0)),
        ("general.alignment", GgufKvValue::U32(32)),
        ("adapter.type", GgufKvValue::Str("lora")),
        ("adapter.lora.alpha", GgufKvValue::F32(spec.alpha)),
        ("dme.rank", GgufKvValue::U64(ADAPTER_RANK)),
        ("dme.base_sha256", GgufKvValue::Str(&base_sha256)),
        (
            "dme.direction_sha256",
            GgufKvValue::Str(&rank.direction.sha256),
        ),
        ("dme.trigger_sha256", GgufKvValue::Str(&trigger_sha256)),
        ("dme.provenance", GgufKvValue::Str(&provenance)),
    ];
    let tensor_refs: Vec<GgufF32Tensor<'_>> = tensor_storage
        .iter()
        .map(|(name, _, dims, data)| GgufF32Tensor { name, dims, data })
        .collect();
    gguf_writer::write_f32_gguf(output_path, &metadata_values, &tensor_refs)?;

    // Parse our own output before a runtime is asked to load it. Any
    // post-write validation failure removes the unpaired adapter.
    let validation = (|| -> Result<()> {
        let written = gguf::parse_file(output_path)?;
        anyhow::ensure!(
            matches!(written.kv.get("general.type"), Some(GgufValue::Str(v)) if v == "adapter"),
            "written adapter is missing general.type=adapter"
        );
        anyhow::ensure!(
            matches!(written.kv.get("adapter.type"), Some(GgufValue::Str(v)) if v == "lora"),
            "written adapter is missing adapter.type=lora"
        );
        for pair in &tensor_pairs {
            let a = written
                .tensor(&pair.lora_a)
                .with_context(|| format!("written adapter lacks {}", pair.lora_a))?;
            let b = written
                .tensor(&pair.lora_b)
                .with_context(|| format!("written adapter lacks {}", pair.lora_b))?;
            anyhow::ensure!(a.dims == pair.a_dims, "{} dims {:?}", pair.lora_a, a.dims);
            anyhow::ensure!(b.dims == pair.b_dims, "{} dims {:?}", pair.lora_b, b.dims);
        }
        Ok(())
    })();
    if let Err(error) = validation {
        let _ = std::fs::remove_file(output_path);
        return Err(error);
    }

    let output_sha256 = gguf_writer::sha256_file(output_path)?;
    let model_binding_sha256 = binding_sha256(&base_sha256, std::slice::from_ref(&output_sha256));
    let receipt = AdapterReceipt {
        verification: "format_only: self-parsed; runtime load not performed".to_string(),
        ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        base: spec.base.clone(),
        base_sha256,
        output: spec.output.clone(),
        output_sha256,
        model_binding_sha256,
        architecture,
        tensor: format!("blk.{{L}}.{}.weight", spec.tensor),
        layers: spec.layers.clone(),
        rank: ADAPTER_RANK,
        alpha: spec.alpha,
        runtime_scale_default: RUNTIME_SCALE_DEFAULT,
        runtime_scale_contract,
        direction: rank.direction,
        trigger: rank.trigger,
        projected_weights_touched: rank.projected_weights_touched,
        projected_edited_share: rank.projected_edited_share,
        adapter_parameters,
        param_count: meta.param_count,
        tensor_pairs,
        harness: concat!("dme-harness-rust/", env!("CARGO_PKG_VERSION")).into(),
        provenance,
        runtime_verification: None,
    };
    let receipt_bytes = serde_json::to_vec_pretty(&receipt)?;
    if let Err(error) = gguf_writer::write_new_file(&receipt_path, &receipt_bytes) {
        // Do not leave an adapter without its attribution receipt.
        let _ = std::fs::remove_file(output_path);
        return Err(error.into());
    }
    eprintln!(
        "lora: {} layers, {} adapter F32 parameters (direct-edit projection {}/{}, {:.6}%), receipt {}",
        receipt.layers.len(),
        receipt.adapter_parameters,
        receipt.projected_weights_touched,
        receipt.param_count,
        receipt.projected_edited_share * 100.0,
        receipt_path.display()
    );
    Ok(())
}

fn same_file(a: &str, b: &str) -> bool {
    let canonical =
        |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| std::path::PathBuf::from(p));
    canonical(a) == canonical(b)
}

/// Attach runtime evidence to an adapter receipt. The receipt's
/// `verification` field changes only after probe rows show the server
/// loaded this adapter by path and echoed per-request scales 0, 1 and 2.
pub fn verify_runtime(
    receipt_path: &Path,
    rows_paths: &[PathBuf],
    out: &Path,
) -> Result<AdapterReceipt> {
    anyhow::ensure!(
        !rows_paths.is_empty(),
        "at least one --rows file is required"
    );
    let mut receipt: AdapterReceipt = serde_json::from_str(
        &std::fs::read_to_string(receipt_path)
            .with_context(|| format!("read adapter receipt {}", receipt_path.display()))?,
    )
    .context("parse adapter receipt")?;
    let mut probes = Vec::new();
    let mut all_scales: Vec<f32> = Vec::new();
    for path in rows_paths {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("read probe rows {}", path.display()))?;
        let mut rows = 0usize;
        let mut adapter_id: Option<u32> = None;
        let mut scales: Vec<f32> = Vec::new();
        for (index, line) in raw.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let row: serde_json::Value = serde_json::from_str(line).with_context(|| {
                format!("{} line {}: parse probe row", path.display(), index + 1)
            })?;
            anyhow::ensure!(
                row["gguf_sha256"].as_str() == Some(receipt.base_sha256.as_str()),
                "{} line {}: base hash is not the receipt's base",
                path.display(),
                index + 1
            );
            anyhow::ensure!(
                row["lora_adapter_sha256"].as_str() == Some(receipt.output_sha256.as_str()),
                "{} line {}: adapter hash is not the receipt's output",
                path.display(),
                index + 1
            );
            anyhow::ensure!(
                row["model_binding_sha256"].as_str() == Some(receipt.model_binding_sha256.as_str()),
                "{} line {}: model binding is not base+adapter",
                path.display(),
                index + 1
            );
            let row_path = row["lora_adapter_path"].as_str().with_context(|| {
                format!(
                    "{} line {}: no lora_adapter_path — the runtime did not bind the adapter path",
                    path.display(),
                    index + 1
                )
            })?;
            anyhow::ensure!(
                same_file(row_path, &receipt.output),
                "{} line {}: adapter path {row_path} is not the receipt's output {}",
                path.display(),
                index + 1,
                receipt.output
            );
            let id = row["lora_adapter_id"]
                .as_u64()
                .with_context(|| format!("{} line {}: no adapter id", path.display(), index + 1))?
                as u32;
            if let Some(first) = adapter_id {
                anyhow::ensure!(
                    first == id,
                    "{} line {}: adapter id changed within the rows",
                    path.display(),
                    index + 1
                );
            } else {
                adapter_id = Some(id);
            }
            let scale = row["lora_adapter_scale"].as_f64().with_context(|| {
                format!("{} line {}: no adapter scale", path.display(), index + 1)
            })? as f32;
            let echoed = row["server_generation_settings"]["lora"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let echoed_for_id = echoed
                .iter()
                .find(|entry| entry["id"].as_u64() == Some(u64::from(id)));
            if scale == 0.0 {
                // The probe omits a scale-0 adapter from the request
                // (an explicit scale-0 entry is not a no-op on llama.cpp),
                // so the server echo must not name it.
                anyhow::ensure!(
                    echoed_for_id.is_none(),
                    "{} line {}: scale-0 sham still appears in the server's lora echo",
                    path.display(),
                    index + 1
                );
            } else {
                let echoed_scale = echoed_for_id
                    .and_then(|entry| entry["scale"].as_f64())
                    .with_context(|| {
                        format!(
                            "{} line {}: echo lacks scale for adapter id {id}",
                            path.display(),
                            index + 1
                        )
                    })?;
                anyhow::ensure!(
                    (echoed_scale - f64::from(scale)).abs() < 1e-6,
                    "{} line {}: requested scale {scale}, echoed {echoed_scale}",
                    path.display(),
                    index + 1
                );
            }
            rows += 1;
            if !scales.iter().any(|seen| (seen - scale).abs() < 1e-6) {
                scales.push(scale);
            }
        }
        anyhow::ensure!(rows > 0, "{} has no probe rows", path.display());
        scales.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for scale in &scales {
            if !all_scales.iter().any(|seen| (seen - scale).abs() < 1e-6) {
                all_scales.push(*scale);
            }
        }
        probes.push(RuntimeProbeEvidence {
            rows_file: path.display().to_string(),
            rows_sha256: gguf_writer::sha256_file(path)?,
            rows,
            adapter_path: receipt.output.clone(),
            adapter_id: adapter_id.context("no adapter id in rows")?,
            scales: scales.clone(),
            scale_zero_sham_omitted: scales.contains(&0.0),
        });
    }
    for required in [0.0f32, 1.0, 2.0] {
        anyhow::ensure!(
            all_scales.iter().any(|seen| (seen - required).abs() < 1e-6),
            "runtime evidence lacks per-request scale {required}; scales seen: {all_scales:?}"
        );
    }
    all_scales.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    receipt.runtime_verification = Some(RuntimeVerification {
        status: "runtime_verified: adapter load, path and per-request scales 0/1/2".into(),
        base_sha256: receipt.base_sha256.clone(),
        adapter_sha256: receipt.output_sha256.clone(),
        model_binding_sha256: receipt.model_binding_sha256.clone(),
        verified_scales: all_scales,
        probes,
    });
    receipt.verification =
        "runtime_verified: llama-server adapter load, path and per-request scales 0/1/2".into();
    let bytes = serde_json::to_vec_pretty(&receipt)?;
    gguf_writer::write_new_file(out, &bytes)?;
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gguf_writer::{GgufF32Tensor, GgufKvValue};
    use serde_json::json;

    fn tempdir() -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "dme-lora-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn write_f32(path: &Path, values: &[f32]) {
        let mut bytes = Vec::new();
        for v in values {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn adapter_materializes_the_direct_rank_one_edit() {
        let dir = tempdir();
        let base = dir.join("base.gguf");
        let output = dir.join("adapter.gguf");
        let direction_path = dir.join("direction.f32");
        let trigger_path = dir.join("trigger.f32");
        let spec_path = dir.join("adapter.json");

        let weights: Vec<f32> = (0..12).map(|v| v as f32 / 10.0).collect();
        let bulk = vec![0f32; 100_000];
        let dims = [4u64, 3];
        let bulk_dims = [1000u64, 100];
        let metadata = [
            ("general.architecture", GgufKvValue::Str("testarch")),
            ("general.type", GgufKvValue::Str("model")),
            ("general.alignment", GgufKvValue::U32(32)),
        ];
        let tensors = [
            GgufF32Tensor {
                name: "blk.0.ffn_down.weight",
                dims: &dims,
                data: &weights,
            },
            GgufF32Tensor {
                name: "blk.0.ffn_up.weight",
                dims: &bulk_dims,
                data: &bulk,
            },
        ];
        gguf_writer::write_f32_gguf(&base, &metadata, &tensors).unwrap();
        let direction = [1.0f32, -2.0, 0.5];
        let trigger = [1.0f32, 0.0, 1.0, 0.0];
        write_f32(&direction_path, &direction);
        write_f32(&trigger_path, &trigger);
        let spec = AdapterSpec {
            base: base.to_string_lossy().into(),
            output: output.to_string_lossy().into(),
            layers: vec![0],
            tensor: "ffn_down".into(),
            alpha: 0.5,
            direction: DirectionSpec::File {
                path: direction_path.to_string_lossy().into(),
                dim: 3,
            },
            trigger: TriggerSpec::Dense {
                path: trigger_path.to_string_lossy().into(),
                dim: 4,
                covdiag_path: None,
            },
            note: None,
        };
        std::fs::write(&spec_path, serde_json::to_vec(&spec).unwrap()).unwrap();
        run(&load_spec(&spec_path).unwrap()).unwrap();

        let written = gguf::parse_file(&output).unwrap();
        assert_eq!(written.architecture(), "testarch");
        let a = written.tensor("blk.0.ffn_down.weight.lora_a").unwrap();
        let b = written.tensor("blk.0.ffn_down.weight.lora_b").unwrap();
        assert_eq!(a.dims, vec![4, 1]);
        assert_eq!(b.dims, vec![1, 3]);
        let a_raw = gguf_writer::read_tensor_bytes(&output, &written, a).unwrap();
        let b_raw = gguf_writer::read_tensor_bytes(&output, &written, b).unwrap();
        let a_values: Vec<f32> = a_raw
            .chunks_exact(4)
            .map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]]))
            .collect();
        let b_values: Vec<f32> = b_raw
            .chunks_exact(4)
            .map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]]))
            .collect();
        assert_eq!(a_values, trigger);
        assert_eq!(b_values, direction.iter().map(|v| -*v).collect::<Vec<_>>());

        let via_adapter = apply_rank_one(&weights, 4, 3, &trigger, &direction, 0.5, 1.0).unwrap();
        for r in 0..3 {
            for j in 0..4 {
                let expected = weights[r * 4 + j] - 0.5 * direction[r] * trigger[j];
                assert!((via_adapter[r * 4 + j] - expected).abs() < 1e-6);
            }
        }
        // The runtime scaling contract is explicit: request scale 0 is
        // the sham, and scale 2 doubles the same rank-one action.
        let sham = apply_rank_one(&weights, 4, 3, &trigger, &direction, 0.5, 0.0).unwrap();
        assert_eq!(sham, weights);
        let double = apply_rank_one(&weights, 4, 3, &trigger, &direction, 0.5, 2.0).unwrap();
        for r in 0..3 {
            for j in 0..4 {
                let expected = weights[r * 4 + j] - direction[r] * trigger[j];
                assert!((double[r * 4 + j] - expected).abs() < 1e-6);
            }
        }
        let receipt: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("adapter.adapter-receipt.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            receipt["base_sha256"],
            gguf_writer::sha256_file(&base).unwrap()
        );
        assert_eq!(receipt["projected_weights_touched"], 6);
        assert_eq!(receipt["adapter_parameters"], 7);
        assert_eq!(receipt["runtime_scale_default"], 1.0);
    }

    #[test]
    fn direct_and_adapter_bytes_agree_on_f16_bf16_and_q8_0_codecs() {
        let (ne0, ne1) = (32usize, 4usize);
        let mut values = vec![0.0f32; ne0 * ne1];
        for row in 0..ne1 {
            // The block amax lives in an unedited column, so the Q8_0
            // minimal-collateral codec keeps the same scale and the
            // runtime adapter's materialized tensor requantizes identically.
            values[row * ne0] = 127.0;
        }
        let direction = vec![1.0f32; ne1];
        let channels = BTreeSet::from([1usize]);
        let mut k = vec![0.0f32; ne0];
        k[1] = 1.0;
        for ty in [
            crate::gguf::GGML_F16,
            crate::gguf::GGML_BF16,
            crate::gguf::GGML_Q8_0,
        ] {
            let base = gguf_writer::requant(ty, &values).unwrap();
            for scale in [0.0f32, 1.0, 2.0] {
                let (direct, stats) = gguf_writer::subtract_strided_columns(
                    &base,
                    ty,
                    ne0 * ne1,
                    ne0,
                    ne1,
                    &channels,
                    scale,
                    &direction,
                )
                .unwrap();
                let base_values = gguf_writer::dequant(ty, &base, ne0 * ne1).unwrap();
                let adapter =
                    apply_rank_one(&base_values, ne0, ne1, &k, &direction, 1.0, scale).unwrap();
                let adapter_bytes = gguf_writer::requant(ty, &adapter).unwrap();
                assert_eq!(
                    direct, adapter_bytes,
                    "codec {ty} at runtime scale {scale} must be byte-identical"
                );
                assert_eq!(stats.unedited_elements_changed, 0);
                if scale == 0.0 {
                    assert_eq!(direct, base, "scale 0 is the byte-identical sham");
                }
            }
        }
    }

    fn runtime_fixture(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = tempdir();
        let base = dir.join("base.gguf");
        let output = dir.join("adapter.gguf");
        let weights: Vec<f32> = (0..12).map(|v| v as f32 / 10.0).collect();
        let bulk = vec![0.0f32; 100_000];
        let metadata = [
            ("general.architecture", GgufKvValue::Str("testarch")),
            ("general.type", GgufKvValue::Str("model")),
            ("general.alignment", GgufKvValue::U32(32)),
        ];
        let tensors = [
            GgufF32Tensor {
                name: "blk.0.ffn_down.weight",
                dims: &[4, 3],
                data: &weights,
            },
            GgufF32Tensor {
                name: "blk.0.ffn_up.weight",
                dims: &[1000, 100],
                data: &bulk,
            },
        ];
        gguf_writer::write_f32_gguf(&base, &metadata, &tensors).unwrap();
        let spec = AdapterSpec {
            base: base.to_string_lossy().into(),
            output: output.to_string_lossy().into(),
            layers: vec![0],
            tensor: "ffn_down".into(),
            alpha: 1.0,
            direction: DirectionSpec::Seeded { seed: 7, dim: 3 },
            trigger: TriggerSpec::Channels { count: 1 },
            note: None,
        };
        let spec_path = dir.join("adapter.json");
        std::fs::write(&spec_path, serde_json::to_vec(&spec).unwrap()).unwrap();
        run(&load_spec(&spec_path).unwrap()).unwrap();
        let receipt = dir.join(format!("{name}-receipt.json"));
        std::fs::rename(dir.join("adapter.adapter-receipt.json"), &receipt).unwrap();
        (receipt, dir)
    }

    fn runtime_row(receipt: &serde_json::Value, scale: f32, path: &str) -> serde_json::Value {
        let echo = if scale == 0.0 {
            json!([])
        } else {
            json!([{"id": 0, "scale": scale}])
        };
        json!({
            "gguf_sha256": receipt["base_sha256"],
            "lora_adapter_sha256": receipt["output_sha256"],
            "model_binding_sha256": receipt["model_binding_sha256"],
            "lora_adapter_path": path,
            "lora_adapter_id": 0,
            "lora_adapter_scale": scale,
            "server_generation_settings": {"lora": echo}
        })
    }

    #[test]
    fn runtime_receipt_requires_load_path_and_scales_zero_one_two() {
        let (receipt_path, dir) = runtime_fixture("ok");
        let receipt: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&receipt_path).unwrap()).unwrap();
        let adapter_path = receipt["output"].as_str().unwrap().to_string();
        let rows = dir.join("rows.jsonl");
        let body: String = [0.0f32, 1.0, 2.0]
            .iter()
            .map(|scale| format!("{}\n", runtime_row(&receipt, *scale, &adapter_path)))
            .collect();
        std::fs::write(&rows, body).unwrap();
        let out = dir.join("verified-receipt.json");
        let verified = verify_runtime(&receipt_path, std::slice::from_ref(&rows), &out)
            .expect("runtime evidence verifies");
        assert!(verified.verification.starts_with("runtime_verified"));
        let runtime = verified.runtime_verification.expect("runtime attachment");
        assert_eq!(runtime.verified_scales, vec![0.0, 1.0, 2.0]);
        assert_eq!(runtime.probes[0].rows, 3);
        assert!(out.exists());

        // Missing scale 2 is not runtime-verified.
        let missing = dir.join("missing-scale.jsonl");
        let body: String = [0.0f32, 1.0]
            .iter()
            .map(|scale| format!("{}\n", runtime_row(&receipt, *scale, &adapter_path)))
            .collect();
        std::fs::write(&missing, body).unwrap();
        let error = verify_runtime(
            &receipt_path,
            std::slice::from_ref(&missing),
            &dir.join("missing-receipt.json"),
        )
        .expect_err("missing scale 2 must refuse")
        .to_string();
        assert!(error.contains("scale 2"), "{error}");

        // A row naming another adapter path is not this adapter.
        let wrong = dir.join("wrong-path.jsonl");
        let body = format!(
            "{}\n",
            runtime_row(&receipt, 0.0, "/tmp/another-adapter.gguf")
        );
        std::fs::write(&wrong, body).unwrap();
        let error = verify_runtime(
            &receipt_path,
            std::slice::from_ref(&wrong),
            &dir.join("wrong-receipt.json"),
        )
        .expect_err("wrong adapter path must refuse")
        .to_string();
        assert!(error.contains("adapter path"), "{error}");

        // A scale-0 row that still carries the adapter in the server echo
        // is not the sham the probe contracts for.
        let bad_sham = dir.join("bad-sham.jsonl");
        let mut row = runtime_row(&receipt, 0.0, &adapter_path);
        row["server_generation_settings"] = json!({"lora": [{"id": 0, "scale": 0.0}]});
        std::fs::write(&bad_sham, format!("{row}\n")).unwrap();
        let error = verify_runtime(
            &receipt_path,
            std::slice::from_ref(&bad_sham),
            &dir.join("bad-sham-receipt.json"),
        )
        .expect_err("a scale-0 echo must refuse")
        .to_string();
        assert!(error.contains("scale-0 sham"), "{error}");
    }

    #[test]
    fn refuses_duplicate_layers() {
        let dir = tempdir();
        let spec = AdapterSpec {
            base: dir.join("missing.gguf").to_string_lossy().into(),
            output: dir.join("adapter.gguf").to_string_lossy().into(),
            layers: vec![15, 15],
            tensor: "ffn_down".into(),
            alpha: 1.0,
            direction: DirectionSpec::Seeded { seed: 1, dim: 4 },
            trigger: TriggerSpec::Channels { count: 1 },
            note: None,
        };
        let error = validate_spec(&spec).unwrap_err();
        assert!(format!("{error:#}").contains("duplicate adapter layers"));
    }

    #[test]
    fn refuses_overwrite_and_nonpositive_alpha() {
        let dir = tempdir();
        let spec = AdapterSpec {
            base: dir.join("missing.gguf").to_string_lossy().into(),
            output: dir.join("adapter.gguf").to_string_lossy().into(),
            layers: vec![0],
            tensor: "ffn_down".into(),
            alpha: 0.0,
            direction: DirectionSpec::Seeded { seed: 1, dim: 4 },
            trigger: TriggerSpec::Channels { count: 1 },
            note: None,
        };
        assert!(validate_spec(&spec).is_err());
        std::fs::write(&spec.output, b"existing").unwrap();
        let err = run(&AdapterSpec { alpha: 1.0, ..spec }).unwrap_err();
        assert!(format!("{err:#}").contains("refusing to overwrite"));
    }

    #[test]
    fn sequential_rank_one_actions_sum_to_the_linear_composition() {
        let (ne0, ne1) = (4usize, 3usize);
        let weights: Vec<f32> = (0..ne0 * ne1).map(|v| v as f32 * 0.5).collect();
        let k1 = [1.0, 0.0, 1.0, 0.0];
        let d1 = [1.0, 2.0, 3.0];
        let k2 = [0.0, 1.0, 0.0, 1.0];
        let d2 = [3.0, 2.0, 1.0];
        let (alpha1, scale1) = (0.5f32, 1.0f32);
        let (alpha2, scale2) = (0.25f32, 2.0f32);

        let once = apply_rank_one(&weights, ne0, ne1, &k1, &d1, alpha1, scale1).unwrap();
        let twice = apply_rank_one(&once, ne0, ne1, &k2, &d2, alpha2, scale2).unwrap();

        let mut direct = weights;
        for r in 0..ne1 {
            for j in 0..ne0 {
                direct[r * ne0 + j] -=
                    scale1 * alpha1 * d1[r] * k1[j] + scale2 * alpha2 * d2[r] * k2[j];
            }
        }
        for (got, want) in twice.iter().zip(&direct) {
            assert!((got - want).abs() < 1e-6, "{got} != {want}");
        }
    }

    #[test]
    fn binding_identity_is_ordered_and_base_bound() {
        let a = binding_sha256("base", &["a".into(), "b".into()]);
        let b = binding_sha256("base", &["b".into(), "a".into()]);
        let c = binding_sha256("other", &["a".into(), "b".into()]);
        assert_ne!(a, b, "member order is part of the binding");
        assert_ne!(a, c, "the base is part of the binding");
        assert_eq!(a, binding_sha256("base", &["a".into(), "b".into()]));
    }
}
