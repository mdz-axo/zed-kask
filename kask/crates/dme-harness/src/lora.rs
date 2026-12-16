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

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::edit::{self, DirectionSpec, TriggerSpec};
use crate::gguf::{self, GgufValue};
use crate::gguf_writer::{self, GgufF32Tensor, GgufKvValue};

pub const ADAPTER_RANK: u64 = 1;
pub const RUNTIME_SCALE_DEFAULT: f32 = 1.0;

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

#[derive(Debug, Clone, Serialize)]
pub struct AdapterTensorPair {
    pub base_tensor: String,
    pub lora_a: String,
    pub lora_b: String,
    pub a_dims: [u64; 2],
    pub b_dims: [u64; 2],
}

#[derive(Debug, Clone, Serialize)]
pub struct AdapterReceipt {
    /// `format_only` until a runtime load/scale probe is attached. A
    /// self-parsed adapter and a served adapter are different claims.
    pub verification: String,
    pub ts: f64,
    pub base: String,
    pub base_sha256: String,
    pub output: String,
    pub output_sha256: String,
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
}

pub fn load_spec(path: &Path) -> Result<AdapterSpec> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read adapter spec {}", path.display()))?;
    let spec: AdapterSpec = serde_json::from_str(&raw).context("parse adapter spec")?;
    validate_spec(&spec)?;
    Ok(spec)
}

fn validate_spec(spec: &AdapterSpec) -> Result<()> {
    anyhow::ensure!(!spec.layers.is_empty(), "no adapter layers");
    let unique_layers: BTreeSet<u32> = spec.layers.iter().copied().collect();
    anyhow::ensure!(
        unique_layers.len() == spec.layers.len(),
        "duplicate adapter layers — refusing duplicate tensor names"
    );
    anyhow::ensure!(!spec.tensor.is_empty(), "empty tensor stem");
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

    let receipt = AdapterReceipt {
        verification: "format_only: self-parsed; runtime load not performed".to_string(),
        ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        base: spec.base.clone(),
        base_sha256,
        output: spec.output.clone(),
        output_sha256: gguf_writer::sha256_file(output_path)?,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gguf_writer::{GgufF32Tensor, GgufKvValue};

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
}
