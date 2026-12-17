//! Adapter-aware capture verification — what a LoRA delta actually did.
//!
//! `dme-capture --lora-adapter <path> --lora-scale <s>` captures the
//! graph with a runtime adapter applied. This module compares two such
//! capture sets (base or scale 0, and the scaled adapter) and checks the
//! observed output change against the adapter tensors themselves:
//!
//! * both manifests must describe the same model, prompts, seeds, caps and
//!   adapter binding, and the input tensor files must be byte-identical;
//! * for every captured row, the output difference must equal
//!   `(scale - base_scale) * factor * B(Ax)` in GGUF's `ne0`-contiguous
//!   layout, where factor is `alpha/rank` for nonzero alpha and 1 for
//!   missing/zero alpha, matching llama.cpp's runtime semantics.
//!
//! A match is format-level evidence that the adapter consumes the captured
//! input basis. It is not behavioral efficacy evidence. A mismatch with
//! identical inputs is a basis/insertion finding; different inputs leave
//! insertion unresolved, not behaviorally null. `--prompt-only` checks all
//! captured prompt-phase rows and labels that narrower scope; freely
//! sampled generated trajectories need not have identical inputs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::capture_manifest::{self, CaptureRow};
use crate::gguf::{self, GgufValue};
use crate::gguf_writer;

#[derive(Debug, Clone)]
pub struct VerifyArgs {
    pub base_capture: PathBuf,
    pub adapter_capture: PathBuf,
    pub adapter: PathBuf,
    pub tensor: String,
    pub layer: u32,
    pub input_site: String,
    pub output_site: String,
    pub scale: f32,
    pub base_scale: f32,
    pub tolerance: f64,
    pub prompt_only: bool,
    pub out: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsertionReport {
    pub verification: String,
    pub verified: bool,
    #[serde(default)]
    pub prompt_only: bool,
    pub model_sha256: String,
    pub base_manifest_sha256: String,
    pub adapter_manifest_sha256: String,
    pub adapter_sha256: String,
    pub adapter_alpha: f32,
    pub adapter_rank: usize,
    pub scale_factor: f32,
    pub tensor: String,
    pub layer: u32,
    pub input_site: String,
    pub output_site: String,
    pub scale: f32,
    pub base_scale: f32,
    pub input_files_identical: bool,
    pub rows: usize,
    pub predicted_l2: f64,
    pub max_abs_error: f64,
    pub relative_l2: f64,
    pub tolerance: f64,
}

fn read_f32s(path: &Path, expected: usize) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path).with_context(|| format!("read capture {}", path.display()))?;
    anyhow::ensure!(
        bytes.len() == expected * 4,
        "{} holds {} bytes; expected {expected} f32 values",
        path.display(),
        bytes.len()
    );
    let values: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect();
    anyhow::ensure!(
        values.iter().all(|value| value.is_finite()),
        "{} contains non-finite f32 values",
        path.display()
    );
    Ok(values)
}

fn rows_for<'a>(
    rows: &'a [CaptureRow],
    site: &str,
    layer: u32,
    prompt_only: bool,
) -> Result<BTreeMap<&'a str, &'a CaptureRow>> {
    let suffix = format!(".{site}-{layer}.f32");
    let mut matched = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.site == site && row.layer == layer)
    {
        // The capture contract names files
        // `{problem_id}.{phase}.{step}.{site}-{layer}.f32`; the prefix is
        // the trajectory identity shared by the input and output sites.
        // Stripping the known suffix keeps problem ids containing dots
        // intact instead of re-parsing them.
        let key = row.file.strip_suffix(&suffix).with_context(|| {
            format!(
                "capture file {} does not match site {site} layer {layer}",
                row.file
            )
        })?;
        if prompt_only && key != format!("{}.prompt.0", row.problem_id) {
            continue;
        }
        anyhow::ensure!(
            matched.insert(key, row).is_none(),
            "duplicate {site} row for {key:?} at layer {layer}"
        );
    }
    Ok(matched)
}

fn ensure_same_keys<'a>(
    left: &BTreeMap<&'a str, &'a CaptureRow>,
    right: &BTreeMap<&'a str, &'a CaptureRow>,
    what: &str,
) -> Result<()> {
    let left_keys: BTreeSet<&str> = left.keys().copied().collect();
    let right_keys: BTreeSet<&str> = right.keys().copied().collect();
    anyhow::ensure!(
        left_keys == right_keys,
        "{what} rows differ between base and adapter captures"
    );
    Ok(())
}

fn uniform_value<T: Clone + PartialEq>(
    rows: &[CaptureRow],
    field: &str,
    get: impl Fn(&CaptureRow) -> Option<T>,
) -> Result<Option<T>> {
    let mut values = rows.iter().map(get);
    let Some(first) = values.next() else {
        return Ok(None);
    };
    for value in values {
        anyhow::ensure!(
            value == first,
            "capture manifest mixes {field} values across rows"
        );
    }
    Ok(first)
}

fn ensure_adapter_binding(
    rows: &[CaptureRow],
    role: &str,
    adapter_sha256: &str,
    expected_scale: f32,
    allow_unadapted_base: bool,
) -> Result<()> {
    for row in rows {
        let sha = row.lora_adapter_sha256.as_deref();
        let scale = row.lora_adapter_scale;
        let matches_adapter = sha == Some(adapter_sha256) && scale == Some(expected_scale);
        let unadapted_base = allow_unadapted_base && sha.is_none() && scale.is_none();
        anyhow::ensure!(
            matches_adapter || unadapted_base,
            "{role} row {} has adapter binding ({sha:?}, {scale:?}); \
             expected ({:?}, {expected_scale})",
            row.file,
            Some(adapter_sha256)
        );
    }
    Ok(())
}

fn ensure_row_binding(base: &CaptureRow, adapted: &CaptureRow) -> Result<()> {
    for (field, base_value, adapted_value) in [
        ("model_sha256", &base.model_sha256, &adapted.model_sha256),
        ("prompt_sha256", &base.prompt_sha256, &adapted.prompt_sha256),
        ("config_sha256", &base.config_sha256, &adapted.config_sha256),
    ] {
        anyhow::ensure!(
            base_value.is_some() && base_value == adapted_value,
            "{} differs for {}: {base_value:?} vs {adapted_value:?}",
            field,
            base.file
        );
    }
    anyhow::ensure!(
        base.prompt_tokens.is_some() && base.prompt_tokens == adapted.prompt_tokens,
        "prompt_tokens differs for {}: {:?} vs {:?}",
        base.file,
        base.prompt_tokens,
        adapted.prompt_tokens
    );
    anyhow::ensure!(
        base.seed.is_some() && base.seed == adapted.seed,
        "seed differs for {}: {:?} vs {:?}",
        base.file,
        base.seed,
        adapted.seed
    );
    anyhow::ensure!(
        base.n_predict.is_some() && base.n_predict == adapted.n_predict,
        "n_predict differs for {}: {:?} vs {:?}",
        base.file,
        base.n_predict,
        adapted.n_predict
    );
    anyhow::ensure!(
        base.token_source.is_some() && base.token_source == adapted.token_source,
        "token_source differs for {}: {:?} vs {:?}",
        base.file,
        base.token_source,
        adapted.token_source
    );
    Ok(())
}

fn adapter_tensor(
    path: &Path,
    meta: &gguf::GgufMeta,
    name: &str,
    expected: usize,
) -> Result<Vec<f32>> {
    let values = gguf_writer::read_f32_tensor(path, meta, name)
        .with_context(|| format!("read adapter tensor {name} from {}", path.display()))?;
    anyhow::ensure!(
        values.len() == expected,
        "adapter tensor {name} has {} values; expected {expected}",
        values.len()
    );
    anyhow::ensure!(
        values.iter().all(|value| value.is_finite()),
        "adapter tensor {name} contains non-finite values"
    );
    Ok(values)
}

fn adapter_alpha(meta: &gguf::GgufMeta) -> Result<f32> {
    let alpha = match meta.kv.get("adapter.lora.alpha") {
        Some(GgufValue::F32(value)) => *value,
        Some(_) => anyhow::bail!("adapter.lora.alpha is not an F32"),
        None => 0.0,
    };
    anyhow::ensure!(alpha.is_finite(), "adapter.lora.alpha is not finite");
    Ok(alpha)
}

pub fn verify(args: VerifyArgs) -> Result<InsertionReport> {
    anyhow::ensure!(
        args.scale.is_finite() && args.base_scale.is_finite(),
        "adapter scales must be finite"
    );
    anyhow::ensure!(
        args.scale != args.base_scale,
        "adapter scale and base scale are equal; there is no delta to verify"
    );
    anyhow::ensure!(
        args.tolerance.is_finite() && args.tolerance > 0.0,
        "tolerance must be positive and finite"
    );

    let base_manifest = args.base_capture.join("manifest.jsonl");
    let adapter_manifest = args.adapter_capture.join("manifest.jsonl");
    let base_rows = capture_manifest::read_manifest(&base_manifest)?;
    let adapter_rows = capture_manifest::read_manifest(&adapter_manifest)?;
    let base_manifest_sha256 = gguf_writer::sha256_file(&base_manifest)?;
    let adapter_manifest_sha256 = gguf_writer::sha256_file(&adapter_manifest)?;

    let base_model = uniform_value(&base_rows, "model_sha256", |row| row.model_sha256.clone())?
        .context("base capture has no model_sha256 binding")?;
    let adapter_model = uniform_value(&adapter_rows, "model_sha256", |row| {
        row.model_sha256.clone()
    })?
    .context("adapter capture has no model_sha256 binding")?;
    anyhow::ensure!(
        base_model == adapter_model,
        "base/adapter captures were produced by different models"
    );

    let meta = gguf::parse_file(&args.adapter)?;
    let adapter_sha256 = gguf_writer::sha256_file(&args.adapter)?;
    ensure_adapter_binding(
        &base_rows,
        "base",
        &adapter_sha256,
        args.base_scale,
        args.base_scale == 0.0,
    )?;
    ensure_adapter_binding(&adapter_rows, "adapter", &adapter_sha256, args.scale, false)?;

    let tensor = args.tensor.strip_suffix(".weight").unwrap_or(&args.tensor);
    let a_name = format!("blk.{}.{tensor}.weight.lora_a", args.layer);
    let b_name = format!("blk.{}.{tensor}.weight.lora_b", args.layer);
    let a_tensor = meta
        .tensor(&a_name)
        .with_context(|| format!("adapter lacks {a_name}"))?;
    let b_tensor = meta
        .tensor(&b_name)
        .with_context(|| format!("adapter lacks {b_name}"))?;
    anyhow::ensure!(
        a_tensor.dims.len() == 2 && b_tensor.dims.len() == 2,
        "adapter LoRA tensors must be two-dimensional"
    );
    let rank = a_tensor.dims[1] as usize;
    anyhow::ensure!(rank > 0, "adapter rank is zero");
    anyhow::ensure!(
        a_tensor.dims[1] == b_tensor.dims[0],
        "adapter A rank {} != B rank {}",
        a_tensor.dims[1],
        b_tensor.dims[0]
    );
    let input_dim = a_tensor.dims[0] as usize;
    let output_dim = b_tensor.dims[1] as usize;
    let a = adapter_tensor(&args.adapter, &meta, &a_name, input_dim * rank)?;
    let b = adapter_tensor(&args.adapter, &meta, &b_name, rank * output_dim)?;
    let alpha = adapter_alpha(&meta)?;
    // llama.cpp's get_scale: a missing/zero alpha means the adapter scale
    // itself, not alpha/rank.
    let scale_factor = if alpha == 0.0 {
        1.0
    } else {
        alpha / rank as f32
    };
    let scale_delta = args.scale - args.base_scale;
    anyhow::ensure!(
        scale_delta.is_finite() && scale_factor.is_finite(),
        "adapter scale delta is not finite"
    );
    let scale = scale_delta * scale_factor;
    anyhow::ensure!(scale.is_finite(), "adapter scale is not finite");

    let base_inputs = rows_for(&base_rows, &args.input_site, args.layer, args.prompt_only)?;
    let adapter_inputs = rows_for(
        &adapter_rows,
        &args.input_site,
        args.layer,
        args.prompt_only,
    )?;
    let base_outputs = rows_for(&base_rows, &args.output_site, args.layer, args.prompt_only)?;
    let adapter_outputs = rows_for(
        &adapter_rows,
        &args.output_site,
        args.layer,
        args.prompt_only,
    )?;
    anyhow::ensure!(
        !base_outputs.is_empty(),
        "base capture has no {} rows at layer {}",
        args.output_site,
        args.layer
    );
    ensure_same_keys(&base_inputs, &adapter_inputs, "input")?;
    ensure_same_keys(&base_outputs, &adapter_outputs, "output")?;
    ensure_same_keys(&base_inputs, &base_outputs, "input/output")?;
    for key in base_inputs.keys() {
        ensure_row_binding(base_inputs[key], adapter_inputs[key])?;
    }
    for key in base_outputs.keys() {
        ensure_row_binding(base_outputs[key], adapter_outputs[key])?;
    }

    let mut input_files_identical = true;
    for (key, base_input) in &base_inputs {
        let adapter_input = adapter_inputs
            .get(key)
            .with_context(|| format!("adapter capture lacks input row {key:?}"))?;
        let base_bytes = std::fs::read(args.base_capture.join(&base_input.file))?;
        let adapter_bytes = std::fs::read(args.adapter_capture.join(&adapter_input.file))?;
        if base_bytes != adapter_bytes {
            input_files_identical = false;
        }
    }

    let mut rows = 0usize;
    let mut max_abs_error = 0.0f64;
    let mut squared_error = 0.0f64;
    let mut squared_predicted = 0.0f64;
    for (key, base_output) in &base_outputs {
        let adapter_output = adapter_outputs
            .get(key)
            .with_context(|| format!("adapter capture lacks output row {key:?}"))?;
        let base_input = base_inputs
            .get(key)
            .with_context(|| format!("base capture lacks input row {key:?}"))?;
        let adapter_input = adapter_inputs
            .get(key)
            .with_context(|| format!("adapter capture lacks input row {key:?}"))?;
        anyhow::ensure!(
            base_output.rows == adapter_output.rows
                && base_input.rows == base_output.rows
                && base_input.rows == adapter_input.rows
                && base_output.row_elements == output_dim
                && base_input.row_elements == input_dim
                && adapter_output.row_elements == output_dim
                && adapter_input.row_elements == input_dim,
            "capture shape mismatch at {key:?}: base input {}x{}, adapter input {}x{}, \
             base output {}x{}, adapter output {}x{}; adapter expects {input_dim} -> {output_dim}",
            base_input.rows,
            base_input.row_elements,
            adapter_input.rows,
            adapter_input.row_elements,
            base_output.rows,
            base_output.row_elements,
            adapter_output.rows,
            adapter_output.row_elements,
        );
        // GGUF stores ne0 contiguously: A[j,k] at j + k*input_dim and
        // B[k,r] at k + r*rank. Indexing them as [j*rank+k]/[k*output_dim+r]
        // silently transposes every rank>1 adapter.
        let input = read_f32s(
            &args.base_capture.join(&base_input.file),
            base_input.rows * input_dim,
        )?;
        let base_out = read_f32s(
            &args.base_capture.join(&base_output.file),
            base_output.rows * output_dim,
        )?;
        let adapter_out = read_f32s(
            &args.adapter_capture.join(&adapter_output.file),
            adapter_output.rows * output_dim,
        )?;
        for row in 0..base_output.rows {
            let cur = &input[row * input_dim..(row + 1) * input_dim];
            let mut ax = vec![0.0f64; rank];
            for (k, slot) in ax.iter_mut().enumerate() {
                *slot = cur
                    .iter()
                    .enumerate()
                    .map(|(j, value)| f64::from(a[k * input_dim + j]) * f64::from(*value))
                    .sum();
            }
            for r in 0..output_dim {
                let mut predicted = 0.0f64;
                for (k, ax_k) in ax.iter().enumerate() {
                    predicted += f64::from(b[r * rank + k]) * ax_k;
                }
                predicted *= f64::from(scale);
                let observed = f64::from(adapter_out[row * output_dim + r])
                    - f64::from(base_out[row * output_dim + r]);
                let error = (observed - predicted).abs();
                max_abs_error = max_abs_error.max(error);
                squared_error += error * error;
                squared_predicted += predicted * predicted;
            }
        }
        rows += base_output.rows;
    }
    let predicted_l2 = squared_predicted.sqrt();
    // A zero predicted delta is reported by `predicted_l2` and
    // `verification`; keeping this ratio at 0.0 avoids a non-finite JSON
    // value while the separate no-predicted-delta verdict fails closed.
    let relative_l2 = if predicted_l2 > 0.0 {
        (squared_error / squared_predicted).sqrt()
    } else {
        0.0
    };
    let verification = if !input_files_identical {
        "adapter-insertion-mismatch"
    } else if predicted_l2 == 0.0 {
        "adapter-insertion-no-predicted-delta"
    } else if relative_l2 <= args.tolerance {
        if args.prompt_only {
            "adapter-prompt-insertion-verified"
        } else {
            "adapter-insertion-verified"
        }
    } else {
        "adapter-insertion-mismatch"
    };
    let verified = matches!(
        verification,
        "adapter-insertion-verified" | "adapter-prompt-insertion-verified"
    );
    let report = InsertionReport {
        verification: verification.into(),
        verified,
        prompt_only: args.prompt_only,
        model_sha256: base_model,
        base_manifest_sha256,
        adapter_manifest_sha256,
        adapter_sha256,
        adapter_alpha: alpha,
        adapter_rank: rank,
        scale_factor,
        tensor: tensor.to_string(),
        layer: args.layer,
        input_site: args.input_site,
        output_site: args.output_site,
        scale: args.scale,
        base_scale: args.base_scale,
        input_files_identical,
        rows,
        predicted_l2,
        max_abs_error,
        relative_l2,
        tolerance: args.tolerance,
    };
    if let Some(out) = &args.out {
        gguf_writer::write_new_file(out, &serde_json::to_vec_pretty(&report)?)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;
    use serde_json::json;

    fn seal(dir: &Path, manifest: &str, status: &str) {
        std::fs::write(dir.join("manifest.jsonl"), manifest).unwrap();
        let receipt = json!({
            "status": status,
            "manifest_rows": manifest.lines().count(),
            "manifest_sha256": hkask_types::hashing::sha256_bytes(manifest.as_bytes()),
        });
        std::fs::write(
            dir.join("capture-receipt.json"),
            serde_json::to_vec_pretty(&receipt).unwrap(),
        )
        .unwrap();
    }

    #[derive(Clone)]
    struct Binding {
        model: String,
        prompt: String,
        prompt_tokens: u32,
        seed: u64,
        n_predict: u32,
        config: String,
        token_source: String,
        adapter_sha: Option<String>,
        adapter_scale: Option<f32>,
    }

    impl Binding {
        fn new() -> Self {
            Self {
                model: "model-a".into(),
                prompt: "prompt-a".into(),
                prompt_tokens: 3,
                seed: 7,
                n_predict: 4,
                config: "config-a".into(),
                token_source: "probe_token_ids".into(),
                adapter_sha: None,
                adapter_scale: None,
            }
        }

        fn with_adapter(mut self, sha: &str, scale: f32) -> Self {
            self.adapter_sha = Some(sha.into());
            self.adapter_scale = Some(scale);
            self
        }
    }

    fn write_capture(dir: &Path, input: &[f32], output: &[f32], binding: &Binding) {
        std::fs::create_dir_all(dir).unwrap();
        let input_file = "p1.prompt.0.ffn_swiglu-0.f32";
        let output_file = "p1.prompt.0.ffn_out-0.f32";
        for (file, values) in [(input_file, input), (output_file, output)] {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::write(dir.join(file), bytes).unwrap();
        }
        let row = |site: &str, file: &str, row_elements: usize| {
            json!({
                "problem_id": "p1", "site": site, "layer": 0,
                "rows": 1, "row_elements": row_elements, "file": file,
                "model_sha256": binding.model,
                "prompt_sha256": binding.prompt,
                "prompt_tokens": binding.prompt_tokens,
                "seed": binding.seed,
                "n_predict": binding.n_predict,
                "config_sha256": binding.config,
                "token_source": binding.token_source,
                "lora_adapter_sha256": binding.adapter_sha,
                "lora_adapter_scale": binding.adapter_scale,
            })
        };
        let manifest = format!(
            "{}\n{}\n",
            row("ffn_swiglu", input_file, input.len()),
            row("ffn_out", output_file, output.len())
        );
        seal(dir, &manifest, "ok");
    }

    fn write_adapter(
        path: &Path,
        alpha: Option<f32>,
        a_dims: &[u64],
        a: &[f32],
        b_dims: &[u64],
        b: &[f32],
    ) {
        let mut metadata = vec![
            (
                "general.architecture",
                gguf_writer::GgufKvValue::Str("testarch"),
            ),
            ("general.type", gguf_writer::GgufKvValue::Str("adapter")),
            ("adapter.type", gguf_writer::GgufKvValue::Str("lora")),
        ];
        if let Some(alpha) = alpha {
            metadata.push(("adapter.lora.alpha", gguf_writer::GgufKvValue::F32(alpha)));
        }
        let tensors = [
            gguf_writer::GgufF32Tensor {
                name: "blk.0.ffn_down.weight.lora_a",
                dims: a_dims,
                data: a,
            },
            gguf_writer::GgufF32Tensor {
                name: "blk.0.ffn_down.weight.lora_b",
                dims: b_dims,
                data: b,
            },
        ];
        gguf_writer::write_f32_gguf(path, &metadata, &tensors).unwrap();
    }

    fn args(base: &Path, adapter_capture: &Path, adapter: &Path) -> VerifyArgs {
        VerifyArgs {
            base_capture: base.to_path_buf(),
            adapter_capture: adapter_capture.to_path_buf(),
            adapter: adapter.to_path_buf(),
            tensor: "ffn_down".into(),
            layer: 0,
            input_site: "ffn_swiglu".into(),
            output_site: "ffn_out".into(),
            scale: 1.0,
            base_scale: 0.0,
            tolerance: 1e-4,
            prompt_only: false,
            out: None,
        }
    }

    fn fixture(dir: &TempDir, base_binding: &Binding) -> (PathBuf, PathBuf, PathBuf) {
        let base = dir.path().join("base");
        let adapted = dir.path().join("adapted");
        let adapter = dir.path().join("adapter.gguf");
        // GGUF ne0-contiguous rank-2 tensors. Logical A[j,k] is
        // [1 2; 3 4] and B[k,r] is [5 6; 7 8]; with x = [1,2] the raw
        // delta is [105,122]. alpha/rank = 1/2, so the observed delta is
        // [52.5,61]. A transposed-layout reader computes [45.5,61.5].
        write_adapter(
            &adapter,
            Some(1.0),
            &[2, 2],
            &[1.0, 3.0, 2.0, 4.0],
            &[2, 2],
            &[5.0, 7.0, 6.0, 8.0],
        );
        let sha = gguf_writer::sha256_file(&adapter).unwrap();
        write_capture(&base, &[1.0, 2.0], &[0.5, 1.0], base_binding);
        write_capture(
            &adapted,
            &[1.0, 2.0],
            &[53.0, 62.0],
            &Binding::new().with_adapter(&sha, 1.0),
        );
        (base, adapted, adapter)
    }

    #[test]
    fn verifies_observed_delta_against_adapter_tensors() {
        let dir = TempDir::new("adapter-capture-ok");
        let (base, adapted, adapter) = fixture(&dir, &Binding::new());
        let report = verify(args(&base, &adapted, &adapter)).expect("verification runs");
        assert!(report.verified, "{report:?}");
        assert!(report.input_files_identical);
        assert_eq!(report.adapter_rank, 2);
        assert_eq!(report.rows, 1);
        assert!(report.max_abs_error < 1e-5, "{report:?}");

        // A scale-zero adapter is also a valid base binding.
        let sha = gguf_writer::sha256_file(&adapter).unwrap();
        let base_zero = dir.path().join("base-zero");
        write_capture(
            &base_zero,
            &[1.0, 2.0],
            &[0.5, 1.0],
            &Binding::new().with_adapter(&sha, 0.0),
        );
        let report = verify(args(&base_zero, &adapted, &adapter)).expect("verification runs");
        assert!(report.verified, "{report:?}");

        // A different observed delta is a basis/insertion mismatch, not a
        // silent pass.
        write_capture(
            &adapted,
            &[1.0, 2.0],
            &[0.5, 1.5],
            &Binding::new().with_adapter(&sha, 1.0),
        );
        let report = verify(args(&base, &adapted, &adapter)).expect("verification runs");
        assert!(!report.verified);
        assert!(report.relative_l2 > report.tolerance);
    }

    #[test]
    fn missing_alpha_matches_runtime_unscaled_semantics() {
        let dir = TempDir::new("adapter-capture-alpha-zero");
        let base = dir.path().join("base");
        let adapted = dir.path().join("adapted");
        let adapter = dir.path().join("adapter.gguf");
        write_adapter(
            &adapter,
            None,
            &[2, 2],
            &[1.0, 3.0, 2.0, 4.0],
            &[2, 2],
            &[5.0, 7.0, 6.0, 8.0],
        );
        let sha = gguf_writer::sha256_file(&adapter).unwrap();
        write_capture(&base, &[1.0, 2.0], &[0.5, 1.0], &Binding::new());
        write_capture(
            &adapted,
            &[1.0, 2.0],
            &[105.5, 123.0],
            &Binding::new().with_adapter(&sha, 1.0),
        );
        let report = verify(args(&base, &adapted, &adapter)).expect("verification runs");
        assert!(report.verified, "{report:?}");
        assert_eq!(report.adapter_alpha, 0.0);
        assert_eq!(report.scale_factor, 1.0);
    }

    #[test]
    fn refuses_adapter_binding_mismatches() {
        let dir = TempDir::new("adapter-capture-binding");
        let (base, adapted, adapter) = fixture(&dir, &Binding::new());
        let sha = gguf_writer::sha256_file(&adapter).unwrap();

        write_capture(
            &adapted,
            &[1.0, 2.0],
            &[105.5, 123.0],
            &Binding::new().with_adapter("wrong-sha", 1.0),
        );
        let error = verify(args(&base, &adapted, &adapter))
            .expect_err("wrong adapter sha must fail")
            .to_string();
        assert!(error.contains("adapter binding"), "{error}");

        write_capture(
            &adapted,
            &[1.0, 2.0],
            &[105.5, 123.0],
            &Binding::new().with_adapter(&sha, 2.0),
        );
        let error = verify(args(&base, &adapted, &adapter))
            .expect_err("wrong adapter scale must fail")
            .to_string();
        assert!(error.contains("adapter binding"), "{error}");

        write_capture(
            &base,
            &[1.0, 2.0],
            &[0.5, 1.0],
            &Binding::new().with_adapter(&sha, 1.0),
        );
        let error = verify(args(&base, &adapted, &adapter))
            .expect_err("a scaled base is not the requested base")
            .to_string();
        assert!(error.contains("adapter binding"), "{error}");
    }

    #[test]
    fn refuses_model_prompt_and_trajectory_mismatches() {
        let dir = TempDir::new("adapter-capture-row-binding");
        let (base, adapted, adapter) = fixture(&dir, &Binding::new());
        let sha = gguf_writer::sha256_file(&adapter).unwrap();
        let mut changed = Binding::new().with_adapter(&sha, 1.0);
        changed.model = "model-b".into();
        write_capture(&adapted, &[1.0, 2.0], &[105.5, 123.0], &changed);
        let error = verify(args(&base, &adapted, &adapter))
            .expect_err("different model must fail")
            .to_string();
        assert!(error.contains("different models"), "{error}");

        for (field, mutate) in [
            ("prompt", 0),
            ("seed", 1),
            ("n_predict", 2),
            ("token_source", 3),
            ("config", 4),
        ] {
            let mut changed = Binding::new().with_adapter(&sha, 1.0);
            match mutate {
                0 => changed.prompt = "prompt-b".into(),
                1 => changed.seed += 1,
                2 => changed.n_predict += 1,
                3 => changed.token_source = "local_tokenizer".into(),
                4 => changed.config = "config-b".into(),
                _ => unreachable!(),
            }
            write_capture(&adapted, &[1.0, 2.0], &[105.5, 123.0], &changed);
            let error = verify(args(&base, &adapted, &adapter))
                .expect_err("changed row binding must fail")
                .to_string();
            assert!(error.contains(field), "{field}: {error}");
        }
    }

    #[test]
    fn refuses_failed_incomplete_and_duplicate_capture_sets() {
        let dir = TempDir::new("adapter-capture-gate");
        let (base, adapted, adapter) = fixture(&dir, &Binding::new());

        seal(
            &adapted,
            &std::fs::read_to_string(adapted.join("manifest.jsonl")).unwrap(),
            "failed",
        );
        let error = verify(args(&base, &adapted, &adapter))
            .expect_err("failed receipt must not be consumable")
            .to_string();
        assert!(error.contains("not admitted"), "{error}");

        let manifest = std::fs::read_to_string(adapted.join("manifest.jsonl")).unwrap();
        std::fs::write(
            adapted.join("capture-receipt.json"),
            serde_json::to_vec_pretty(&json!({"status": "ok"})).unwrap(),
        )
        .unwrap();
        let error = verify(args(&base, &adapted, &adapter))
            .expect_err("incomplete receipt must fail")
            .to_string();
        assert!(error.contains("manifest_sha256"), "{error}");

        // Restore a valid receipt, then duplicate a manifest row without
        // re-sealing: the exact-byte gate refuses it.
        seal(&adapted, &manifest, "ok");
        std::fs::write(
            adapted.join("manifest.jsonl"),
            format!("{manifest}{}", manifest.lines().next().unwrap()),
        )
        .unwrap();
        let error = verify(args(&base, &adapted, &adapter))
            .expect_err("unsealed duplicate row must fail")
            .to_string();
        assert!(error.contains("manifest_sha256"), "{error}");

        // Re-seal the duplicate to reach the duplicate-row detector.
        let duplicated = std::fs::read_to_string(adapted.join("manifest.jsonl")).unwrap();
        seal(&adapted, &duplicated, "ok");
        let error = verify(args(&base, &adapted, &adapter))
            .expect_err("duplicate row must fail")
            .to_string();
        assert!(error.contains("duplicate"), "{error}");
    }

    #[test]
    fn refuses_wrong_geometry_and_vacuous_scales() {
        let dir = TempDir::new("adapter-capture-geometry");
        let (base, adapted, adapter) = fixture(&dir, &Binding::new());
        let mut verify_args = args(&base, &adapted, &adapter);
        verify_args.scale = 0.0;
        let error = verify(verify_args)
            .expect_err("equal scales must fail")
            .to_string();
        assert!(error.contains("no delta"), "{error}");

        let wrong = dir.path().join("wrong-geometry.gguf");
        write_adapter(&wrong, Some(1.0), &[3, 2], &[0.0; 6], &[2, 2], &[0.0; 4]);
        let wrong_sha = gguf_writer::sha256_file(&wrong).unwrap();
        write_capture(
            &adapted,
            &[1.0, 2.0],
            &[53.0, 62.0],
            &Binding::new().with_adapter(&wrong_sha, 1.0),
        );
        let mut verify_args = args(&base, &adapted, &wrong);
        verify_args.scale = 1.0;
        let error = verify(verify_args)
            .expect_err("wrong adapter input dimension must fail")
            .to_string();
        assert!(error.contains("shape mismatch"), "{error}");

        let rank_mismatch = dir.path().join("rank-mismatch.gguf");
        write_adapter(
            &rank_mismatch,
            Some(1.0),
            &[2, 2],
            &[0.0; 4],
            &[3, 2],
            &[0.0; 6],
        );
        let rank_sha = gguf_writer::sha256_file(&rank_mismatch).unwrap();
        write_capture(
            &adapted,
            &[1.0, 2.0],
            &[53.0, 62.0],
            &Binding::new().with_adapter(&rank_sha, 1.0),
        );
        let mut verify_args = args(&base, &adapted, &rank_mismatch);
        verify_args.scale = 1.0;
        let error = verify(verify_args)
            .expect_err("rank mismatch must fail")
            .to_string();
        assert!(error.contains("rank"), "{error}");
    }

    #[test]
    fn refuses_surplus_input_rows_and_trajectories() {
        for extra_trajectory in [false, true] {
            let dir = TempDir::new("adapter-capture-surplus-input");
            let (base, adapted, adapter) = fixture(&dir, &Binding::new());
            for capture in [&base, &adapted] {
                let manifest = std::fs::read_to_string(capture.join("manifest.jsonl")).unwrap();
                let mut rows: Vec<serde_json::Value> = manifest
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                let file = rows[0]["file"].as_str().unwrap().to_string();
                let mut bytes = std::fs::read(capture.join(&file)).unwrap();
                if extra_trajectory {
                    let mut extra = rows[0].clone();
                    let extra_file = "p1.step.1.ffn_swiglu-0.f32";
                    extra["file"] = json!(extra_file);
                    std::fs::write(capture.join(extra_file), &bytes).unwrap();
                    rows.push(extra);
                } else {
                    rows[0]["rows"] = json!(2);
                    bytes.extend_from_within(..);
                    std::fs::write(capture.join(file), bytes).unwrap();
                }
                let manifest: String = rows.iter().map(|row| format!("{row}\n")).collect();
                seal(capture, &manifest, "ok");
            }
            let error = verify(args(&base, &adapted, &adapter))
                .expect_err("surplus input must not pass on the output subset")
                .to_string();
            assert!(
                error.contains(if extra_trajectory {
                    "input/output"
                } else {
                    "shape mismatch"
                }),
                "{error}"
            );
        }
    }

    #[test]
    fn prompt_scope_is_explicit_and_does_not_admit_changed_or_absent_prompts() {
        let dir = TempDir::new("adapter-capture-prompt-scope");
        let (base, adapted, adapter) = fixture(&dir, &Binding::new());
        for capture in [&base, &adapted] {
            let manifest = std::fs::read_to_string(capture.join("manifest.jsonl")).unwrap();
            let mut steps = String::new();
            for line in manifest.lines() {
                let mut row: serde_json::Value = serde_json::from_str(line).unwrap();
                let file = row["file"].as_str().unwrap();
                let step_file = file.replace(".prompt.0.", ".step.1.");
                std::fs::copy(capture.join(file), capture.join(&step_file)).unwrap();
                row["file"] = json!(step_file);
                steps.push_str(&format!("{row}\n"));
            }
            seal(capture, &format!("{manifest}{steps}"), "ok");
        }
        let changed: Vec<u8> = [9.0f32, 2.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(adapted.join("p1.step.1.ffn_swiglu-0.f32"), &changed).unwrap();
        let full = verify(args(&base, &adapted, &adapter)).unwrap();
        assert!(!full.verified && !full.prompt_only);
        let mut scoped = args(&base, &adapted, &adapter);
        scoped.prompt_only = true;
        let prompt = verify(scoped.clone()).unwrap();
        assert!(prompt.verified && prompt.prompt_only, "{prompt:?}");
        assert_eq!(prompt.verification, "adapter-prompt-insertion-verified");
        assert_eq!(prompt.rows, 1);

        std::fs::write(adapted.join("p1.prompt.0.ffn_swiglu-0.f32"), changed).unwrap();
        assert!(!verify(scoped.clone()).unwrap().verified);
        for capture in [&base, &adapted] {
            let manifest = std::fs::read_to_string(capture.join("manifest.jsonl")).unwrap();
            let steps: String = manifest
                .lines()
                .filter(|line| line.contains(".step.1."))
                .map(|line| format!("{line}\n"))
                .collect();
            seal(capture, &steps, "ok");
        }
        assert!(
            verify(scoped)
                .unwrap_err()
                .to_string()
                .contains("no ffn_out rows")
        );
    }

    #[test]
    fn zero_predicted_delta_is_not_a_pass() {
        let dir = TempDir::new("adapter-capture-zero");
        let base = dir.path().join("base");
        let adapted = dir.path().join("adapted");
        let adapter = dir.path().join("adapter.gguf");
        write_adapter(&adapter, Some(1.0), &[2, 2], &[0.0; 4], &[2, 2], &[0.0; 4]);
        let sha = gguf_writer::sha256_file(&adapter).unwrap();
        write_capture(&base, &[1.0, 2.0], &[0.5, 1.0], &Binding::new());
        write_capture(
            &adapted,
            &[1.0, 2.0],
            &[0.5, 1.0],
            &Binding::new().with_adapter(&sha, 1.0),
        );
        let report = verify(args(&base, &adapted, &adapter)).expect("verification runs");
        assert!(!report.verified);
        assert_eq!(report.verification, "adapter-insertion-no-predicted-delta");
        assert_eq!(report.relative_l2, 0.0);
    }
}
