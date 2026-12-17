//! Qualified model loading and LoRA/optimizer state for cascade trajectories.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use entrenar::Tensor;
use entrenar::lora::LoRALayer;
use entrenar::optim::{AdamW, Optimizer};
use entrenar::train::{CausalLMLoss, LMBatch, LossFn};
use entrenar::transformer::{ModelArchitecture, Transformer, TransformerConfig};

use super::{LoraFactor, LoraModule, ParameterId};
use crate::hashing::{sha256_bytes, sha256_file};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelIdentity {
    pub model_dir: String,
    pub revision: String,
    pub architecture: String,
    pub config_sha256: String,
    pub weights_sha256: String,
    pub tokenizer_sha256: String,
    pub parameter_tensors: usize,
    pub parameter_count: u64,
}

#[derive(Debug, Clone)]
pub struct HfModel {
    pub config: TransformerConfig,
    pub identity: ModelIdentity,
}

fn required_u64(value: &serde_json::Value, key: &str) -> Result<usize> {
    value
        .get(key)
        .and_then(serde_json::Value::as_u64)
        .map(|v| v as usize)
        .with_context(|| format!("config.json missing {key}"))
}

/// Load a Hugging Face config.json into the trainer's public config type.
///
/// This mirrors the fields the trainer's own YAML loader reads, including
/// Qwen3's explicit head_dim and tied embeddings. It does not guess missing
/// required dimensions.
pub fn load_hf_model(model_dir: &Path) -> Result<HfModel> {
    let config_path = model_dir.join("config.json");
    let config_raw = fs::read_to_string(&config_path)
        .with_context(|| format!("read {}", config_path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&config_raw).context("parse config.json")?;

    let hidden_size = required_u64(&value, "hidden_size")?;
    let num_attention_heads = required_u64(&value, "num_attention_heads")?;
    let num_hidden_layers = required_u64(&value, "num_hidden_layers")?;
    let vocab_size = required_u64(&value, "vocab_size")?;
    let intermediate_size = required_u64(&value, "intermediate_size")?;
    let num_kv_heads = value
        .get("num_key_value_heads")
        .and_then(serde_json::Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(num_attention_heads);
    let max_position_embeddings = value
        .get("max_position_embeddings")
        .and_then(serde_json::Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(2048);
    let rms_norm_eps = value
        .get("rms_norm_eps")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(1e-6) as f32;
    let rope_theta = value
        .get("rope_theta")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(10_000.0) as f32;
    let use_bias = value
        .get("attention_bias")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let head_dim_override = value
        .get("head_dim")
        .and_then(serde_json::Value::as_u64)
        .map(|v| v as usize);
    let model_type = value
        .get("model_type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    let architecture = match model_type {
        "bert" | "roberta" | "distilbert" | "albert" | "electra" | "deberta" => {
            ModelArchitecture::Encoder
        }
        _ => ModelArchitecture::Decoder,
    };
    let hf_architecture = value
        .get("architectures")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| items.first())
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let tie_word_embeddings = value
        .get("tie_word_embeddings")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);

    let weights_path = model_dir.join("model.safetensors");
    let tokenizer_path = model_dir.join("tokenizer.json");
    ensure!(weights_path.is_file(), "missing {}", weights_path.display());
    ensure!(
        tokenizer_path.is_file(),
        "missing {}",
        tokenizer_path.display()
    );

    let identity = ModelIdentity {
        model_dir: model_dir.display().to_string(),
        revision: model_dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "unknown".into()),
        architecture: hf_architecture
            .clone()
            .unwrap_or_else(|| model_type.to_string()),
        config_sha256: sha256_file(&config_path)?,
        weights_sha256: sha256_file(&weights_path)?,
        tokenizer_sha256: sha256_file(&tokenizer_path)?,
        parameter_tensors: 0,
        parameter_count: 0,
    };

    Ok(HfModel {
        config: TransformerConfig {
            hidden_size,
            num_attention_heads,
            num_kv_heads,
            intermediate_size,
            num_hidden_layers,
            vocab_size,
            max_position_embeddings,
            rms_norm_eps,
            rope_theta,
            use_bias,
            head_dim_override,
            architecture,
            hf_architecture,
            hf_model_type: Some(model_type.to_string()),
            tie_word_embeddings,
        },
        identity,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TensorState {
    pub id: ParameterId,
    pub rows: usize,
    pub cols: usize,
    pub values: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MomentState {
    pub id: ParameterId,
    pub first: Option<Vec<f32>>,
    pub second: Option<Vec<f32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CascadeState {
    pub step: u64,
    pub loss: f32,
    pub tensors: Vec<TensorState>,
    pub moments: Vec<MomentState>,
}

#[derive(Debug, Clone, Serialize)]
struct StateDigest<'a> {
    step: u64,
    tensors: &'a [TensorState],
    moments: &'a [MomentState],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TensorMeta {
    pub id: ParameterId,
    pub rows: usize,
    pub cols: usize,
    pub offset: u64,
    pub len: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MomentMeta {
    pub id: ParameterId,
    pub first_present: bool,
    pub second_present: bool,
    pub first_offset: u64,
    pub second_offset: u64,
    pub len: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointMetadata {
    pub step: u64,
    pub loss: f32,
    pub tensors: Vec<TensorMeta>,
    pub moments: Vec<MomentMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointReceipt {
    pub step: u64,
    pub loss: f32,
    pub params_file: String,
    pub params_sha256: String,
    pub optimizer_file: String,
    pub optimizer_sha256: String,
    pub metadata_file: String,
    pub metadata_sha256: String,
    pub state_sha256: String,
}

pub struct CascadeModel {
    pub config: TransformerConfig,
    pub identity: ModelIdentity,
    pub model: Transformer,
    pub lora: Vec<LoRALayer>,
    pub lora_ids: Vec<(ParameterId, ParameterId)>,
    pub optimizer: AdamW,
    pub loss_fn: CausalLMLoss,
}

impl CascadeModel {
    #[allow(clippy::too_many_arguments)]
    pub fn load(
        model_dir: &Path,
        rank: usize,
        alpha: f32,
        target_modules: &[String],
        lr: f32,
        beta1: f32,
        beta2: f32,
        epsilon: f32,
        weight_decay: f32,
    ) -> Result<Self> {
        ensure!(rank > 0, "LoRA rank must be positive");
        ensure!(!target_modules.is_empty(), "no LoRA target modules");
        let hf = load_hf_model(model_dir)?;
        let mut model = Transformer::from_safetensors(model_dir, &hf.config)
            .with_context(|| format!("load {}", model_dir.display()))?;
        for parameter in model.parameters_mut() {
            parameter.set_requires_grad(false);
        }

        let hidden = hf.config.hidden_size;
        let q_dim = hf.config.num_attention_heads * hf.config.head_dim();
        let kv_dim = hf.config.num_kv_heads * hf.config.head_dim();
        let mut lora = Vec::new();
        let mut lora_ids = Vec::new();
        for (layer_index, layer) in model.layers.iter().enumerate() {
            for module in target_modules {
                match module.as_str() {
                    "q_proj" => {
                        lora.push(LoRALayer::new(
                            layer.self_attn.w_q.clone(),
                            q_dim,
                            hidden,
                            rank,
                            alpha,
                        ));
                        lora_ids.push((
                            ParameterId {
                                layer: layer_index,
                                module: LoraModule::QProj,
                                factor: LoraFactor::A,
                                index: 0,
                            },
                            ParameterId {
                                layer: layer_index,
                                module: LoraModule::QProj,
                                factor: LoraFactor::B,
                                index: 0,
                            },
                        ));
                    }
                    "v_proj" => {
                        lora.push(LoRALayer::new(
                            layer.self_attn.w_v.clone(),
                            kv_dim,
                            hidden,
                            rank,
                            alpha,
                        ));
                        lora_ids.push((
                            ParameterId {
                                layer: layer_index,
                                module: LoraModule::VProj,
                                factor: LoraFactor::A,
                                index: 0,
                            },
                            ParameterId {
                                layer: layer_index,
                                module: LoraModule::VProj,
                                factor: LoraFactor::B,
                                index: 0,
                            },
                        ));
                    }
                    other => bail!("unsupported LoRA target module {other:?}"),
                }
            }
        }
        ensure!(!lora.is_empty(), "no LoRA layers were constructed");

        let parameter_count = model.parameters().iter().map(|p| p.len() as u64).sum();
        let vocab_size = hf.config.vocab_size;
        let mut identity = hf.identity;
        identity.parameter_tensors = model.parameters().len();
        identity.parameter_count = parameter_count;

        Ok(Self {
            config: hf.config,
            identity,
            model,
            lora,
            lora_ids,
            optimizer: AdamW::new(lr, beta1, beta2, epsilon, weight_decay),
            loss_fn: CausalLMLoss::new(vocab_size),
        })
    }

    pub fn zero_grad(&mut self) {
        let mut params: Vec<&mut Tensor> = self
            .lora
            .iter_mut()
            .flat_map(LoRALayer::trainable_params)
            .collect();
        self.optimizer.zero_grad_refs(&mut params);
    }

    pub fn train_batch(&mut self, batch: &LMBatch) -> Result<f32> {
        self.zero_grad();
        let input = batch
            .get_input(0)
            .context("batch has no input at index 0")?;
        let target = batch
            .get_target(0)
            .context("batch has no target at index 0")?;
        let logits = self.model.forward_with_lora(input, &self.lora);
        let targets = Tensor::from_vec(target.iter().map(|&id| id as f32).collect(), false);
        let loss = self.loss_fn.forward(&logits, &targets);
        let value = loss.data()[0];
        if let Some(backward) = loss.backward_op() {
            backward.backward();
        }
        let mut params: Vec<&mut Tensor> = self
            .lora
            .iter_mut()
            .flat_map(LoRALayer::trainable_params)
            .collect();
        self.optimizer.step_refs(&mut params);
        Ok(value)
    }

    pub fn apply_intervention(&mut self, id: ParameterId, delta: f32) -> Result<()> {
        let (lora_index, factor) = self.locate(id)?;
        let layer = &mut self.lora[lora_index];
        let tensor = match factor {
            LoraFactor::A => layer.lora_a_mut(),
            LoraFactor::B => layer.lora_b_mut(),
        };
        ensure!(
            id.index < tensor.len(),
            "intervention index {} out of bounds for {id}",
            id.index
        );
        tensor.data_mut()[id.index] += delta;
        Ok(())
    }

    pub fn parameter_values(&self, id: ParameterId) -> Result<Vec<f32>> {
        let (lora_index, factor) = self.locate(id)?;
        let layer = &self.lora[lora_index];
        let tensor = match factor {
            LoraFactor::A => layer.lora_a(),
            LoraFactor::B => layer.lora_b(),
        };
        ensure!(
            id.index < tensor.len(),
            "parameter index {} out of bounds for {id}",
            id.index
        );
        Ok(tensor.data().as_slice().unwrap_or(&[]).to_vec())
    }

    fn locate(&self, id: ParameterId) -> Result<(usize, LoraFactor)> {
        // `lora_ids` names tensor sites (index 0); the flat coordinate
        // within the tensor is carried separately on `id.index`.
        self.lora_ids
            .iter()
            .position(|(a, b)| a.same_site(id) || b.same_site(id))
            .map(|index| (index, id.factor))
            .with_context(|| format!("parameter {id} is not in the LoRA state"))
    }

    pub fn snapshot(&self, loss: f32) -> CascadeState {
        let mut tensors = Vec::new();
        let mut moments = Vec::new();
        let first = self.optimizer.first_moments();
        let second = self.optimizer.second_moments();
        let mut moment_index = 0usize;

        for (lora_index, layer) in self.lora.iter().enumerate() {
            let (a_id, b_id) = self.lora_ids[lora_index];
            let a = layer.lora_a();
            let b = layer.lora_b();
            let rank = layer.rank();
            tensors.push(TensorState {
                id: a_id,
                rows: rank,
                cols: a.len() / rank,
                values: a.data().as_slice().unwrap_or(&[]).to_vec(),
            });
            tensors.push(TensorState {
                id: b_id,
                rows: b.len() / rank,
                cols: rank,
                values: b.data().as_slice().unwrap_or(&[]).to_vec(),
            });
            moments.push(MomentState {
                id: a_id,
                first: first
                    .get(moment_index)
                    .and_then(|value| value.as_ref())
                    .map(|value| value.to_vec()),
                second: second
                    .get(moment_index)
                    .and_then(|value| value.as_ref())
                    .map(|value| value.to_vec()),
            });
            moment_index += 1;
            moments.push(MomentState {
                id: b_id,
                first: first
                    .get(moment_index)
                    .and_then(|value| value.as_ref())
                    .map(|value| value.to_vec()),
                second: second
                    .get(moment_index)
                    .and_then(|value| value.as_ref())
                    .map(|value| value.to_vec()),
            });
            moment_index += 1;
        }

        CascadeState {
            step: self.optimizer.step_count(),
            loss,
            tensors,
            moments,
        }
    }

    pub fn state_digest(&self) -> String {
        let state = self.snapshot(0.0);
        let digest = StateDigest {
            step: state.step,
            tensors: &state.tensors,
            moments: &state.moments,
        };
        let bytes = serde_json::to_vec(&digest).unwrap_or_default();
        sha256_bytes(&bytes)
    }

    pub fn save_checkpoint(&self, dir: &Path, step: u64, loss: f32) -> Result<CheckpointReceipt> {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        let state = self.snapshot(loss);

        let mut params_bytes = Vec::new();
        let mut tensor_meta = Vec::new();
        for tensor in &state.tensors {
            let offset = params_bytes.len() as u64;
            for value in &tensor.values {
                params_bytes.extend_from_slice(&value.to_le_bytes());
            }
            tensor_meta.push(TensorMeta {
                id: tensor.id,
                rows: tensor.rows,
                cols: tensor.cols,
                offset,
                len: tensor.values.len(),
            });
        }

        let mut optimizer_bytes = Vec::new();
        let mut moment_meta = Vec::new();
        for moment in &state.moments {
            let mut first_offset = 0u64;
            let mut second_offset = 0u64;
            let mut len = 0usize;
            if let Some(values) = &moment.first {
                first_offset = optimizer_bytes.len() as u64;
                len = values.len();
                for value in values {
                    optimizer_bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
            if let Some(values) = &moment.second {
                second_offset = optimizer_bytes.len() as u64;
                len = values.len();
                for value in values {
                    optimizer_bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
            moment_meta.push(MomentMeta {
                id: moment.id,
                first_present: moment.first.is_some(),
                second_present: moment.second.is_some(),
                first_offset,
                second_offset,
                len,
            });
        }

        let params_path = dir.join("params.f32");
        let optimizer_path = dir.join("optimizer.f32");
        let metadata_path = dir.join("checkpoint.json");
        fs::write(&params_path, &params_bytes)
            .with_context(|| format!("write {}", params_path.display()))?;
        fs::write(&optimizer_path, &optimizer_bytes)
            .with_context(|| format!("write {}", optimizer_path.display()))?;
        let metadata = CheckpointMetadata {
            step,
            loss,
            tensors: tensor_meta,
            moments: moment_meta,
        };
        let metadata_bytes = serde_json::to_vec_pretty(&metadata)?;
        fs::write(&metadata_path, &metadata_bytes)
            .with_context(|| format!("write {}", metadata_path.display()))?;

        let params_sha256 = sha256_bytes(&params_bytes);
        let optimizer_sha256 = sha256_bytes(&optimizer_bytes);
        let metadata_sha256 = sha256_bytes(&metadata_bytes);
        let state_sha256 = sha256_bytes(
            format!("{params_sha256}:{optimizer_sha256}:{metadata_sha256}").as_bytes(),
        );

        Ok(CheckpointReceipt {
            step,
            loss,
            params_file: params_path.display().to_string(),
            params_sha256,
            optimizer_file: optimizer_path.display().to_string(),
            optimizer_sha256,
            metadata_file: metadata_path.display().to_string(),
            metadata_sha256,
            state_sha256,
        })
    }
}

pub fn read_checkpoint_metadata(dir: &Path) -> Result<CheckpointMetadata> {
    let path = dir.join("checkpoint.json");
    let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&raw).context("parse checkpoint metadata")
}

pub fn read_checkpoint_tensor(dir: &Path, id: ParameterId) -> Result<Vec<f32>> {
    let metadata = read_checkpoint_metadata(dir)?;
    // Metadata names tensor sites (index 0); the requested flat
    // coordinate is applied by the caller to the returned values.
    let tensor = metadata
        .tensors
        .iter()
        .find(|tensor| tensor.id.same_site(id))
        .with_context(|| format!("checkpoint has no tensor {id}"))?;
    let path = dir.join("params.f32");
    let mut file = fs::File::open(&path).with_context(|| format!("open {}", path.display()))?;
    file.seek(SeekFrom::Start(tensor.offset))?;
    let mut bytes = vec![0u8; tensor.len * 4];
    file.read_exact(&mut bytes)?;
    let (chunks, remainder) = bytes.as_chunks::<4>();
    ensure!(
        remainder.is_empty(),
        "checkpoint tensor byte length is not a multiple of 4"
    );
    Ok(chunks
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect())
}

pub fn checkpoint_dir(receipt: &CheckpointReceipt) -> PathBuf {
    Path::new(&receipt.metadata_file)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}
