//! GGUF ↔ Hugging Face state-dict mapping for the Theta harvest path.
//!
//! Theta consumes HF-style state dicts (`model.layers.N…`, shape
//! `[out, in]`); llama.cpp serves GGUF (`blk.N.*`, dims `[ne0, ne1]`).
//! This module is the codec between them: names, shapes, raw tensor
//! bytes, and the LAPE key forms. It is architecture-scoped — an
//! unknown architecture is a refusal, never a guessed mapping.
//!
//! The writer copies the source GGUF and replaces tensor payloads in the
//! source storage type, preserving metadata, layout, and every byte
//! outside the tensor data regions. BF16/F16/F32 sources round-trip
//! exactly; a quantized source must be dequantized explicitly first.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::gguf::{self, GGML_BF16, GGML_F16, GGML_F32, GGML_Q8_0, GgufMeta, GgufTensor};
use crate::gguf_writer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HfDtype {
    F32,
    F16,
    BF16,
}

impl HfDtype {
    fn from_ggml(ty: u32) -> Option<Self> {
        match ty {
            GGML_F32 => Some(Self::F32),
            GGML_F16 => Some(Self::F16),
            GGML_BF16 => Some(Self::BF16),
            _ => None,
        }
    }
}

/// One HF-style tensor: name, `[out, in]` shape, and raw little-endian
/// bytes in `dtype`.
#[derive(Debug, Clone)]
pub struct HfTensor {
    pub name: String,
    pub shape: Vec<usize>,
    pub dtype: HfDtype,
    pub data: Vec<u8>,
}

/// GGUF dims are `[ne0, ne1]` with ne0 fastest; HF shapes are
/// `[out, in]`. One-dimensional tensors are unchanged.
pub fn hf_shape(dims: &[u64]) -> Vec<usize> {
    dims.iter().rev().map(|d| *d as usize).collect()
}

const DIRECT_TENSOR_NAMES: &[(&str, &str)] = &[
    ("token_embd.weight", "model.embed_tokens.weight"),
    ("output_norm.weight", "model.norm.weight"),
    ("output.weight", "lm_head.weight"),
];

const NANBEIGE_BLOCK_NAMES: &[(&str, &str)] = &[
    ("attn_norm.weight", "input_layernorm.weight"),
    ("ffn_norm.weight", "post_attention_layernorm.weight"),
    ("attn_q.weight", "self_attn.q_proj.weight"),
    ("attn_k.weight", "self_attn.k_proj.weight"),
    ("attn_v.weight", "self_attn.v_proj.weight"),
    ("attn_output.weight", "self_attn.o_proj.weight"),
    ("ffn_gate.weight", "mlp.gate_proj.weight"),
    ("ffn_down.weight", "mlp.down_proj.weight"),
    ("ffn_up.weight", "mlp.up_proj.weight"),
];

const APERTUS_BLOCK_NAMES: &[(&str, &str)] = &[
    ("attn_norm.weight", "attention_layernorm.weight"),
    ("ffn_norm.weight", "feedforward_layernorm.weight"),
    ("attn_q.weight", "self_attn.q_proj.weight"),
    ("attn_k.weight", "self_attn.k_proj.weight"),
    ("attn_v.weight", "self_attn.v_proj.weight"),
    ("attn_output.weight", "self_attn.o_proj.weight"),
    ("attn_q_norm.weight", "self_attn.q_norm.weight"),
    ("attn_k_norm.weight", "self_attn.k_norm.weight"),
    ("ffn_up.weight", "mlp.up_proj.weight"),
    ("ffn_down.weight", "mlp.down_proj.weight"),
];

fn block_names(architecture: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match architecture {
        "nanbeige" => Some(NANBEIGE_BLOCK_NAMES),
        "apertus" => Some(APERTUS_BLOCK_NAMES),
        _ => None,
    }
}

fn map_tensor_name(architecture: &str, name: &str, to_hf: bool) -> Option<String> {
    let block_names = block_names(architecture)?;
    let direct = if to_hf {
        DIRECT_TENSOR_NAMES
            .iter()
            .find(|(gguf, _)| *gguf == name)
            .map(|(_, hf)| *hf)
    } else {
        DIRECT_TENSOR_NAMES
            .iter()
            .find(|(_, hf)| *hf == name)
            .map(|(gguf, _)| *gguf)
    };
    if let Some(mapped) = direct {
        return Some(mapped.to_string());
    }

    let (source_prefix, target_prefix) = if to_hf {
        ("blk.", "model.layers.")
    } else {
        ("model.layers.", "blk.")
    };
    let rest = name.strip_prefix(source_prefix)?;
    let (layer, suffix) = rest.split_once('.')?;
    let mapped = block_names.iter().find_map(|(gguf, hf)| {
        let (from, to) = if to_hf { (gguf, hf) } else { (hf, gguf) };
        (*from == suffix).then_some(*to)
    })?;
    Some(format!("{target_prefix}{layer}.{mapped}"))
}

/// Map a GGUF tensor name to its HF name for a supported architecture.
pub fn gguf_to_hf_name(architecture: &str, name: &str) -> Option<String> {
    map_tensor_name(architecture, name, true)
}

/// Map an HF tensor name back to its GGUF name for a supported
/// architecture.
pub fn hf_to_gguf_name(architecture: &str, name: &str) -> Option<String> {
    map_tensor_name(architecture, name, false)
}

/// The LAPE key for one HF name/shape, in the store's spelling.
pub fn lape_key(name: &str, shape: &[usize]) -> String {
    let dims = shape
        .iter()
        .map(|d| d.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if shape.len() == 1 {
        format!("name: {name}, shape: ({dims},)")
    } else {
        format!("name: {name}, shape: ({dims})")
    }
}

/// Candidate LAPE keys in lookup order: the exact HF name, then the
/// `model.`-stripped variant used by part of the store.
pub fn lape_key_candidates(name: &str, shape: &[usize]) -> Vec<String> {
    let mut out = vec![lape_key(name, shape)];
    if let Some(short) = name.strip_prefix("model.") {
        out.push(lape_key(short, shape));
    }
    out
}

/// Decode one tensor's payload into the state-dict codec. BF16/F16/F32
/// stay as raw bytes; Q8_0 is explicitly dequantized to F32.
fn decode_tensor_payload(
    path: &Path,
    meta: &GgufMeta,
    tensor: &GgufTensor,
) -> Result<(HfDtype, Vec<u8>)> {
    let raw = gguf_writer::read_tensor_bytes(path, meta, tensor)?;
    match tensor.ggml_type {
        GGML_F32 => Ok((HfDtype::F32, raw)),
        GGML_F16 => Ok((HfDtype::F16, raw)),
        GGML_BF16 => Ok((HfDtype::BF16, raw)),
        GGML_Q8_0 => {
            let values = gguf_writer::dequant_q8_0(&raw, tensor.nelements() as usize);
            let bytes = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            Ok((HfDtype::F32, bytes))
        }
        other => bail!(
            "{} has unsupported storage type {} for the Theta path",
            tensor.name,
            gguf::type_name(other)
        ),
    }
}

/// Read a GGUF into an HF-style state dict. F32/F16/BF16 payloads are
/// carried as raw bytes; Q8_0 is dequantized explicitly to F32 (the
/// codec is named in the result, never silent).
pub fn read_state_dict(path: &Path) -> Result<Vec<HfTensor>> {
    let meta = gguf::parse_file(path)?;
    let architecture = meta.architecture().to_string();
    let mut out = Vec::with_capacity(meta.tensors.len());
    for tensor in &meta.tensors {
        let name = gguf_to_hf_name(&architecture, &tensor.name)
            .with_context(|| format!("no HF mapping for {}", tensor.name))?;
        let (dtype, data) = decode_tensor_payload(path, &meta, tensor)?;
        out.push(HfTensor {
            name,
            shape: hf_shape(&tensor.dims),
            dtype,
            data,
        });
    }
    Ok(out)
}

/// Read selected HF-named tensors from a GGUF without touching the
/// others. Used for bounded codec/fidelity probes.
pub fn read_state_dict_named(path: &Path, names: &[&str]) -> Result<Vec<HfTensor>> {
    let meta = gguf::parse_file(path)?;
    let architecture = meta.architecture().to_string();
    let mut out = Vec::with_capacity(names.len());
    for wanted in names {
        let gguf_name = hf_to_gguf_name(&architecture, wanted)
            .with_context(|| format!("no GGUF mapping for {wanted}"))?;
        let tensor = meta
            .tensor(&gguf_name)
            .with_context(|| format!("{gguf_name} not found"))?;
        let (dtype, data) = decode_tensor_payload(path, &meta, tensor)?;
        out.push(HfTensor {
            name: (*wanted).to_string(),
            shape: hf_shape(&tensor.dims),
            dtype,
            data,
        });
    }
    Ok(out)
}

/// Copy `source` to `output` and replace every tensor payload with the
/// decoded values, preserving metadata and layout. Returns the output
/// SHA-256. Refuses an existing output, an unknown architecture, a
/// missing/extra decoded tensor, a shape mismatch, or a dtype mismatch.
pub fn write_decoded_gguf(source: &Path, output: &Path, decoded: &[HfTensor]) -> Result<String> {
    // Use `symlink_metadata` so dangling symlinks are detected and rejected
    // rather than silently written through.
    if std::fs::symlink_metadata(output).is_ok() {
        bail!("refusing to overwrite existing {}", output.display());
    }
    let meta = gguf::parse_file(source)?;
    let architecture = meta.architecture().to_string();
    let mut by_gguf: BTreeMap<String, &HfTensor> = BTreeMap::new();
    for tensor in decoded {
        let gguf_name = hf_to_gguf_name(&architecture, &tensor.name)
            .with_context(|| format!("no GGUF mapping for decoded tensor {}", tensor.name))?;
        if by_gguf.insert(gguf_name.clone(), tensor).is_some() {
            bail!("duplicate decoded tensor for {gguf_name}");
        }
    }
    {
        let mut src =
            std::fs::File::open(source).with_context(|| format!("open {}", source.display()))?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)
            .with_context(|| format!("create {}", output.display()))?;
        std::io::copy(&mut src, &mut dst)
            .with_context(|| format!("copy {} to {}", source.display(), output.display()))?;
    }
    let result = (|| -> Result<()> {
        for tensor in &meta.tensors {
            let decoded = by_gguf
                .remove(&tensor.name)
                .with_context(|| format!("decoded state dict lacks GGUF tensor {}", tensor.name))?;
            let expected_shape = hf_shape(&tensor.dims);
            anyhow::ensure!(
                decoded.shape == expected_shape,
                "{} shape {:?} != expected {:?}",
                tensor.name,
                decoded.shape,
                expected_shape
            );
            let payload = match tensor.ggml_type {
                GGML_F32 | GGML_F16 | GGML_BF16 => {
                    let expected_dtype = HfDtype::from_ggml(tensor.ggml_type)
                        .context("source codec is supported")?;
                    anyhow::ensure!(
                        decoded.dtype == expected_dtype,
                        "{} dtype {:?} != source {:?}",
                        tensor.name,
                        decoded.dtype,
                        expected_dtype
                    );
                    decoded.data.clone()
                }
                GGML_Q8_0 => {
                    anyhow::ensure!(
                        decoded.dtype == HfDtype::F32,
                        "{} Q8_0 output needs F32 decoded values, got {:?}",
                        tensor.name,
                        decoded.dtype
                    );
                    anyhow::ensure!(
                        decoded.data.len() % 4 == 0,
                        "{} Q8_0 F32 payload has non-multiple-of-4 byte length {}",
                        tensor.name,
                        decoded.data.len()
                    );
                    let values: Vec<f32> = decoded
                        .data
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b))
                        .collect();
                    anyhow::ensure!(
                        values.len() as u64 == tensor.nelements(),
                        "{} Q8_0 decoded element count {} != expected {}",
                        tensor.name,
                        values.len(),
                        tensor.nelements()
                    );
                    gguf_writer::requant_q8_0(&values)
                }
                other => bail!(
                    "{} has unsupported output storage type {}",
                    tensor.name,
                    gguf::type_name(other)
                ),
            };
            anyhow::ensure!(
                payload.len() as u64 == tensor.nbytes()?,
                "{} byte length {} != {}",
                tensor.name,
                payload.len(),
                tensor.nbytes()?
            );
            gguf_writer::write_tensor_bytes(output, &meta, tensor, &payload)?;
        }
        anyhow::ensure!(
            by_gguf.is_empty(),
            "decoded state dict has tensors the source does not: {:?}",
            by_gguf.keys().collect::<Vec<_>>()
        );
        Ok(())
    })();
    if let Err(error) = result {
        return Err(cleanup_partial_output(output, error));
    }
    Ok(gguf_writer::sha256_file(output)?)
}

fn cleanup_partial_output(output: &Path, error: anyhow::Error) -> anyhow::Error {
    if let Err(cleanup_error) = std::fs::remove_file(output) {
        log::warn!(
            "could not remove partial GGUF output {}: {cleanup_error}",
            output.display()
        );
    }
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::{Mutex, Once};

    static LOGGER_INIT: Once = Once::new();
    static LOG_RECORDS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct TestLogger;

    impl log::Log for TestLogger {
        fn enabled(&self, _metadata: &log::Metadata<'_>) -> bool {
            true
        }

        fn log(&self, record: &log::Record<'_>) {
            LOG_RECORDS
                .lock()
                .expect("lock log records")
                .push(format!("{}", record.args()));
        }

        fn flush(&self) {}
    }

    fn init_logger() {
        LOGGER_INIT.call_once(|| {
            log::set_logger(&TestLogger).expect("install test logger");
            log::set_max_level(log::LevelFilter::Warn);
        });
        LOG_RECORDS.lock().expect("lock log records").clear();
    }

    #[test]
    fn nanbeige_names_round_trip_and_shapes_reverse() {
        let cases = [
            ("token_embd.weight", "model.embed_tokens.weight"),
            ("output_norm.weight", "model.norm.weight"),
            ("output.weight", "lm_head.weight"),
            (
                "blk.0.attn_norm.weight",
                "model.layers.0.input_layernorm.weight",
            ),
            (
                "blk.3.ffn_norm.weight",
                "model.layers.3.post_attention_layernorm.weight",
            ),
            (
                "blk.15.attn_q.weight",
                "model.layers.15.self_attn.q_proj.weight",
            ),
            (
                "blk.15.attn_k.weight",
                "model.layers.15.self_attn.k_proj.weight",
            ),
            (
                "blk.15.attn_v.weight",
                "model.layers.15.self_attn.v_proj.weight",
            ),
            (
                "blk.15.attn_output.weight",
                "model.layers.15.self_attn.o_proj.weight",
            ),
            (
                "blk.15.ffn_gate.weight",
                "model.layers.15.mlp.gate_proj.weight",
            ),
            (
                "blk.15.ffn_down.weight",
                "model.layers.15.mlp.down_proj.weight",
            ),
            ("blk.15.ffn_up.weight", "model.layers.15.mlp.up_proj.weight"),
        ];
        for (gguf_name, hf_name) in cases {
            assert_eq!(
                gguf_to_hf_name("nanbeige", gguf_name).as_deref(),
                Some(hf_name)
            );
            assert_eq!(
                hf_to_gguf_name("nanbeige", hf_name).as_deref(),
                Some(gguf_name)
            );
        }
        assert_eq!(hf_shape(&[10752, 3072]), vec![3072, 10752]);
        assert_eq!(hf_shape(&[3072]), vec![3072]);
        assert!(gguf_to_hf_name("qwen35", "blk.0.ffn_down.weight").is_none());
    }

    #[test]
    fn apertus_names_round_trip() {
        let cases = [
            ("token_embd.weight", "model.embed_tokens.weight"),
            ("output_norm.weight", "model.norm.weight"),
            ("output.weight", "lm_head.weight"),
            (
                "blk.0.attn_norm.weight",
                "model.layers.0.attention_layernorm.weight",
            ),
            (
                "blk.0.ffn_norm.weight",
                "model.layers.0.feedforward_layernorm.weight",
            ),
            (
                "blk.3.attn_q.weight",
                "model.layers.3.self_attn.q_proj.weight",
            ),
            (
                "blk.3.attn_k.weight",
                "model.layers.3.self_attn.k_proj.weight",
            ),
            (
                "blk.3.attn_v.weight",
                "model.layers.3.self_attn.v_proj.weight",
            ),
            (
                "blk.3.attn_output.weight",
                "model.layers.3.self_attn.o_proj.weight",
            ),
            (
                "blk.3.attn_q_norm.weight",
                "model.layers.3.self_attn.q_norm.weight",
            ),
            (
                "blk.3.attn_k_norm.weight",
                "model.layers.3.self_attn.k_norm.weight",
            ),
            ("blk.15.ffn_up.weight", "model.layers.15.mlp.up_proj.weight"),
            (
                "blk.15.ffn_down.weight",
                "model.layers.15.mlp.down_proj.weight",
            ),
        ];
        for (gguf_name, hf_name) in cases {
            assert_eq!(
                gguf_to_hf_name("apertus", gguf_name).as_deref(),
                Some(hf_name)
            );
            assert_eq!(
                hf_to_gguf_name("apertus", hf_name).as_deref(),
                Some(gguf_name)
            );
        }
        assert!(gguf_to_hf_name("apertus", "blk.0.ffn_gate.weight").is_none());
        assert!(hf_to_gguf_name("apertus", "model.layers.0.mlp.gate_proj.weight").is_none());
    }

    #[test]
    fn lape_keys_match_the_store_spelling_and_fallback() {
        assert_eq!(
            lape_key("model.layers.0.self_attn.q_proj.weight", &[6144, 3072]),
            "name: model.layers.0.self_attn.q_proj.weight, shape: (6144, 3072)"
        );
        assert_eq!(
            lape_key("model.layers.0.input_layernorm.weight", &[3072]),
            "name: model.layers.0.input_layernorm.weight, shape: (3072,)"
        );
        assert_eq!(
            lape_key_candidates("model.layers.0.self_attn.q_proj.weight", &[6144, 3072]),
            vec![
                "name: model.layers.0.self_attn.q_proj.weight, shape: (6144, 3072)",
                "name: layers.0.self_attn.q_proj.weight, shape: (6144, 3072)"
            ]
        );
    }

    #[test]
    fn decoded_writer_round_trips_an_f32_state_dict() {
        let dir = crate::test_util::TempDir::new("hf-map");
        let source = dir.path().join("source.gguf");
        let output = dir.path().join("decoded.gguf");
        let values_a: Vec<f32> = (0..12).map(|v| v as f32).collect();
        let values_b: Vec<f32> = (0..4).map(|v| v as f32 * 0.5).collect();
        let tensors = [
            gguf_writer::GgufF32Tensor {
                name: "blk.0.ffn_down.weight",
                dims: &[4, 3],
                data: &values_a,
            },
            gguf_writer::GgufF32Tensor {
                name: "blk.0.ffn_norm.weight",
                dims: &[4],
                data: &values_b,
            },
        ];
        gguf_writer::write_f32_gguf(
            &source,
            &[
                (
                    "general.architecture",
                    gguf_writer::GgufKvValue::Str("nanbeige"),
                ),
                ("general.type", gguf_writer::GgufKvValue::Str("model")),
            ],
            &tensors,
        )
        .unwrap();

        let state = read_state_dict(&source).unwrap();
        assert_eq!(state.len(), 2);
        assert_eq!(state[0].name, "model.layers.0.mlp.down_proj.weight");
        assert_eq!(state[0].shape, vec![3, 4]);
        assert_eq!(
            state[1].name,
            "model.layers.0.post_attention_layernorm.weight"
        );
        assert_eq!(state[1].shape, vec![4]);

        let sha = write_decoded_gguf(&source, &output, &state).unwrap();
        assert_eq!(sha, gguf_writer::sha256_file(&output).unwrap());
        let source_meta = gguf::parse_file(&source).unwrap();
        let output_meta = gguf::parse_file(&output).unwrap();
        for tensor in &source_meta.tensors {
            let before = gguf_writer::read_tensor_bytes(&source, &source_meta, tensor).unwrap();
            let after = gguf_writer::read_tensor_bytes(&output, &output_meta, tensor).unwrap();
            assert_eq!(before, after, "{} bytes", tensor.name);
        }
        assert!(
            write_decoded_gguf(&source, &output, &state).is_err(),
            "overwrite refused"
        );
    }

    #[test]
    fn cleanup_error_is_logged_and_original_error_preserved() {
        use std::os::unix::fs::PermissionsExt as _;

        init_logger();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.gguf");
        let values: Vec<f32> = (0..4).map(|v| v as f32).collect();
        let tensors = [gguf_writer::GgufF32Tensor {
            name: "blk.0.ffn_norm.weight",
            dims: &[4],
            data: &values,
        }];
        gguf_writer::write_f32_gguf(
            &source,
            &[
                (
                    "general.architecture",
                    gguf_writer::GgufKvValue::Str("nanbeige"),
                ),
                ("general.type", gguf_writer::GgufKvValue::Str("model")),
            ],
            &tensors,
        )
        .unwrap();
        let links = dir.path().join("links");
        let targets = dir.path().join("targets");
        fs::create_dir(&links).unwrap();
        fs::create_dir(&targets).unwrap();
        let dangling = links.join("decoded.gguf");
        std::os::unix::fs::symlink(targets.join("decoded.gguf"), &dangling).unwrap();
        let symlink_err = write_decoded_gguf(&source, &dangling, &[])
            .expect_err("dangling symlink output must be refused rather than written through");
        assert!(
            format!("{symlink_err:#}").contains("refusing to overwrite existing"),
            "{symlink_err:#}"
        );
        assert!(
            !targets.join("decoded.gguf").exists(),
            "dangling symlink target must not be created"
        );

        // Verify cleanup error logging preserves the original transformation error
        // when removing a partial output fails (e.g., parent dir became read-only).
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        let partial = locked.join("decoded.gguf");
        fs::write(&partial, b"partial").unwrap();
        let mut permissions = fs::metadata(&locked).unwrap().permissions();
        permissions.set_mode(0o500);
        fs::set_permissions(&locked, permissions).unwrap();

        let error = cleanup_partial_output(
            &partial,
            anyhow::anyhow!("decoded state dict lacks GGUF tensor blk.0.ffn_norm.weight"),
        );
        let rendered = format!("{error:#}");
        let records = LOG_RECORDS.lock().expect("lock log records").clone();
        let mut permissions = fs::metadata(&locked).unwrap().permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&locked, permissions).unwrap();

        assert!(
            rendered.contains("decoded state dict lacks GGUF tensor"),
            "the transformation error was not preserved: {rendered}"
        );
        assert!(
            !rendered.contains("could not remove partial GGUF output"),
            "the cleanup error replaced the original error: {rendered}"
        );
        assert!(
            records.iter().any(|line| {
                line.contains("could not remove partial GGUF output")
                    && line.contains("decoded.gguf")
            }),
            "the cleanup failure was not logged: {records:?}"
        );
    }
}
