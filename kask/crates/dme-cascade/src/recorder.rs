//! Trajectory recording, coupling contracts, and replay verification.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use entrenar::tokenizer::HfTokenizer;
use entrenar::train::LMBatch;

use super::hashing::sha256_bytes;
use super::model::CascadeModel;
use super::model::{
    CheckpointReceipt, ModelIdentity, checkpoint_dir, read_checkpoint_metadata,
    read_checkpoint_tensor,
};
use super::{CASCADE_HARNESS, InterventionSpec};

const CALIBRATION_TEXT: &str = "The capital of France is Paris.\nThe capital of Japan is Tokyo.\nThe capital of Italy is Rome.\nThe capital of Spain is Madrid.\n";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrajectoryConfig {
    pub model_dir: String,
    pub rank: usize,
    pub alpha: f32,
    pub target_modules: Vec<String>,
    pub lr: f32,
    pub beta1: f32,
    pub beta2: f32,
    pub epsilon: f32,
    pub weight_decay: f32,
    pub seed: u64,
    pub seq_len: usize,
    pub steps: usize,
    pub record_every: usize,
    pub data_path: Option<String>,
    pub out_dir: String,
    pub intervention: Option<InterventionSpec>,
    pub replay_tolerance: f32,
}

impl TrajectoryConfig {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.rank > 0, "rank must be positive");
        ensure!(self.steps > 0, "steps must be positive");
        ensure!(self.record_every > 0, "record_every must be positive");
        ensure!(self.seq_len > 1, "seq_len must exceed one");
        ensure!(
            !self.target_modules.is_empty(),
            "at least one LoRA target module is required"
        );
        ensure!(
            self.replay_tolerance >= 0.0 && self.replay_tolerance.is_finite(),
            "replay tolerance must be finite and non-negative"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CouplingContract {
    pub initial_state_sha256: String,
    pub schedule_sha256: String,
    pub data_order_sha256: String,
    pub stochastic_draws_sha256: String,
    pub replay_tolerance: f32,
    pub replay_result: Option<ReplayResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayResult {
    pub matched: bool,
    pub expected_final_state_sha256: String,
    pub actual_final_state_sha256: String,
    pub max_abs_diff: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepRecord {
    pub step: u64,
    pub loss: f32,
    pub learning_rate: f32,
    pub data_sha256: String,
    pub checkpoint: CheckpointReceipt,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrajectoryReceipt {
    pub harness: String,
    pub status: String,
    pub model: ModelIdentity,
    pub config: TrajectoryConfig,
    pub config_sha256: String,
    pub data_order_sha256: String,
    pub schedule_sha256: String,
    pub stochastic_draws_sha256: String,
    pub initial_state_sha256: String,
    pub final_state_sha256: String,
    pub records_file: String,
    pub records_sha256: String,
    pub checkpoints: Vec<CheckpointReceipt>,
    pub coupling: CouplingContract,
    pub started_unix_secs: u64,
    pub finished_unix_secs: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationReport {
    pub receipt: String,
    pub files_ok: bool,
    pub replay: Option<ReplayResult>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CouplingReport {
    pub reference: String,
    pub sham: String,
    pub repeat: String,
    pub initial_state_match: bool,
    pub schedule_match: bool,
    pub data_order_match: bool,
    pub stochastic_draws_match: bool,
    pub reference_sham_final_match: bool,
    pub reference_repeat_final_match: bool,
    pub reference_sham_max_abs_diff: f32,
    pub reference_repeat_max_abs_diff: f32,
    pub status: String,
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec_pretty(value)?;
    fs::write(path, &bytes).with_context(|| format!("write {}", path.display()))?;
    Ok(bytes)
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E3779B97F4A7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

fn data_order(len: usize, steps: usize, seed: u64) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..len).collect();
    let mut state = seed;
    for i in (1..len).rev() {
        let j = (splitmix64(&mut state) % (i as u64 + 1)) as usize;
        indices.swap(i, j);
    }
    (0..steps).map(|step| indices[step % len]).collect()
}

fn token_hash(tokens: &[u32]) -> String {
    let mut bytes = Vec::with_capacity(tokens.len() * 4);
    for token in tokens {
        bytes.extend_from_slice(&token.to_le_bytes());
    }
    sha256_bytes(&bytes)
}

fn load_sequences(config: &TrajectoryConfig, tokenizer: &HfTokenizer) -> Result<Vec<Vec<u32>>> {
    let text = match &config.data_path {
        Some(path) => fs::read_to_string(path).with_context(|| format!("read {path}"))?,
        None => CALIBRATION_TEXT.to_string(),
    };
    let mut sequences = Vec::new();
    for line in text.lines() {
        let tokens = tokenizer.encode(line);
        if tokens.len() < 2 {
            continue;
        }
        for chunk in tokens.chunks(config.seq_len + 1) {
            if chunk.len() >= 2 {
                sequences.push(chunk.to_vec());
            }
        }
    }
    ensure!(!sequences.is_empty(), "no usable token sequences");
    Ok(sequences)
}

fn schedule_sha256(config: &TrajectoryConfig) -> String {
    let schedule = serde_json::json!({
        "lr": config.lr,
        "beta1": config.beta1,
        "beta2": config.beta2,
        "epsilon": config.epsilon,
        "weight_decay": config.weight_decay,
        "steps": config.steps,
    });
    sha256_bytes(&serde_json::to_vec(&schedule).unwrap_or_default())
}

fn stochastic_draws_sha256(config: &TrajectoryConfig, order: &[usize]) -> String {
    let material = format!("seed={};dropout=0;order={order:?}", config.seed);
    sha256_bytes(material.as_bytes())
}

pub fn run_trajectory(config: &TrajectoryConfig) -> Result<TrajectoryReceipt> {
    config.validate()?;
    ensure_no_intervention_at_zero(config)?;
    bail_if_missing_data(config)?;
    let started = unix_secs();
    let start_instant = std::time::Instant::now();
    let out_dir = PathBuf::from(&config.out_dir);
    fs::create_dir_all(&out_dir).with_context(|| format!("create {}", out_dir.display()))?;

    let config_bytes = write_json(&out_dir.join("config.json"), config)?;
    let config_sha256 = sha256_bytes(&config_bytes);

    let model_dir = PathBuf::from(&config.model_dir);
    let mut model = CascadeModel::load(
        &model_dir,
        config.rank,
        config.alpha,
        &config.target_modules,
        config.lr,
        config.beta1,
        config.beta2,
        config.epsilon,
        config.weight_decay,
    )?;
    let tokenizer = HfTokenizer::from_file(model_dir.join("tokenizer.json"))?;
    let sequences = load_sequences(config, &tokenizer)?;
    let order = data_order(sequences.len(), config.steps, config.seed);
    let data_order_sha256 = {
        let mut bytes = Vec::new();
        for index in &order {
            bytes.extend_from_slice(&(*index as u64).to_le_bytes());
            bytes.extend_from_slice(token_hash(&sequences[*index]).as_bytes());
        }
        sha256_bytes(&bytes)
    };
    let schedule_sha256 = schedule_sha256(config);
    let stochastic_draws_sha256 = stochastic_draws_sha256(config, &order);
    let initial_state_sha256 = model.state_digest();

    let mut checkpoints = Vec::new();
    let mut records = Vec::new();
    let initial_checkpoint = model.save_checkpoint(&out_dir.join("step-0"), 0, 0.0)?;
    checkpoints.push(initial_checkpoint.clone());
    records.push(StepRecord {
        step: 0,
        loss: 0.0,
        learning_rate: config.lr,
        data_sha256: String::new(),
        checkpoint: initial_checkpoint,
    });

    for step in 1..=config.steps {
        if let Some(intervention) = &config.intervention
            && intervention.step == step
        {
            model.apply_intervention(intervention.parameter, intervention.delta)?;
        }
        let sequence = &sequences[order[step - 1]];
        let batch = LMBatch::from_sequences(
            std::slice::from_ref(sequence),
            tokenizer.pad_id(),
            tokenizer.eos_id().unwrap_or_else(|| tokenizer.pad_id()),
        );
        let loss = model.train_batch(&batch)?;
        if step % config.record_every == 0 || step == config.steps {
            let checkpoint =
                model.save_checkpoint(&out_dir.join(format!("step-{step}")), step as u64, loss)?;
            checkpoints.push(checkpoint.clone());
            records.push(StepRecord {
                step: step as u64,
                loss,
                learning_rate: config.lr,
                data_sha256: token_hash(sequence),
                checkpoint,
            });
        }
    }

    let records_path = out_dir.join("trajectory.jsonl");
    let mut records_bytes = Vec::new();
    for record in &records {
        records_bytes.extend_from_slice(&serde_json::to_vec(record)?);
        records_bytes.push(b'\n');
    }
    fs::write(&records_path, &records_bytes)
        .with_context(|| format!("write {}", records_path.display()))?;
    let records_sha256 = sha256_bytes(&records_bytes);
    let final_state_sha256 = model.state_digest();
    let finished = unix_secs();

    let receipt = TrajectoryReceipt {
        harness: CASCADE_HARNESS.to_string(),
        status: "ok".to_string(),
        model: model.identity.clone(),
        config: config.clone(),
        config_sha256,
        data_order_sha256: data_order_sha256.clone(),
        schedule_sha256: schedule_sha256.clone(),
        stochastic_draws_sha256: stochastic_draws_sha256.clone(),
        initial_state_sha256: initial_state_sha256.clone(),
        final_state_sha256,
        records_file: records_path.display().to_string(),
        records_sha256,
        checkpoints,
        coupling: CouplingContract {
            initial_state_sha256,
            schedule_sha256,
            data_order_sha256,
            stochastic_draws_sha256,
            replay_tolerance: config.replay_tolerance,
            replay_result: None,
        },
        started_unix_secs: started,
        finished_unix_secs: finished,
        duration_ms: (start_instant.elapsed().as_millis() as u64),
    };
    write_json(&out_dir.join("receipt.json"), &receipt)?;
    Ok(receipt)
}

pub fn read_receipt(path: &Path) -> Result<TrajectoryReceipt> {
    let raw = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&raw).context("parse trajectory receipt")
}

pub(crate) fn verify_checkpoint_files(receipt: &TrajectoryReceipt) -> Result<bool> {
    for checkpoint in &receipt.checkpoints {
        let params = fs::read(&checkpoint.params_file)
            .with_context(|| format!("read {}", checkpoint.params_file))?;
        if sha256_bytes(&params) != checkpoint.params_sha256 {
            return Ok(false);
        }
        let optimizer = fs::read(&checkpoint.optimizer_file)
            .with_context(|| format!("read {}", checkpoint.optimizer_file))?;
        if sha256_bytes(&optimizer) != checkpoint.optimizer_sha256 {
            return Ok(false);
        }
        let metadata = fs::read(&checkpoint.metadata_file)
            .with_context(|| format!("read {}", checkpoint.metadata_file))?;
        if sha256_bytes(&metadata) != checkpoint.metadata_sha256 {
            return Ok(false);
        }
    }
    Ok(true)
}

fn max_abs_diff(a: &Path, b: &Path) -> Result<f32> {
    let a_meta = read_checkpoint_metadata(a)?;
    let b_meta = read_checkpoint_metadata(b)?;
    let mut max_diff = 0.0f32;
    for tensor in &a_meta.tensors {
        let other = b_meta
            .tensors
            .iter()
            .find(|candidate| candidate.id == tensor.id)
            .with_context(|| format!("checkpoint {} lacks {}", b.display(), tensor.id))?;
        ensure!(
            tensor.len == other.len,
            "tensor length mismatch for {}",
            tensor.id
        );
        let a_values = read_checkpoint_tensor(a, tensor.id)?;
        let b_values = read_checkpoint_tensor(b, tensor.id)?;
        for (left, right) in a_values.iter().zip(b_values.iter()) {
            max_diff = max_diff.max((left - right).abs());
        }
    }
    Ok(max_diff)
}

pub fn verify_receipt(path: &Path, replay: bool) -> Result<VerificationReport> {
    let receipt = read_receipt(path)?;
    let files_ok = verify_checkpoint_files(&receipt)?;
    let mut replay_result = None;
    if replay {
        let temp = tempfile::tempdir().context("create replay tempdir")?;
        let mut replay_config = receipt.config.clone();
        replay_config.out_dir = temp.path().display().to_string();
        let replayed = run_trajectory(&replay_config)?;
        let expected = receipt
            .checkpoints
            .last()
            .context("receipt has no checkpoints")?;
        let actual = replayed
            .checkpoints
            .last()
            .context("replay has no checkpoints")?;
        let max_abs_diff = max_abs_diff(&checkpoint_dir(expected), &checkpoint_dir(actual))?;
        let matched = replayed.final_state_sha256 == receipt.final_state_sha256
            && max_abs_diff <= receipt.coupling.replay_tolerance;
        replay_result = Some(ReplayResult {
            matched,
            expected_final_state_sha256: receipt.final_state_sha256.clone(),
            actual_final_state_sha256: replayed.final_state_sha256,
            max_abs_diff,
        });
    }
    let status = if files_ok && replay_result.as_ref().is_none_or(|result| result.matched) {
        "ok"
    } else {
        "failed"
    };
    let report = VerificationReport {
        receipt: path.display().to_string(),
        files_ok,
        replay: replay_result,
        status: status.to_string(),
    };
    if let Some(parent) = path.parent() {
        write_json(&parent.join("verification-report.json"), &report)?;
    }
    Ok(report)
}

pub fn compare_coupling(
    reference_path: &Path,
    sham_path: &Path,
    repeat_path: &Path,
    out: &Path,
) -> Result<CouplingReport> {
    let reference = read_receipt(reference_path)?;
    let sham = read_receipt(sham_path)?;
    let repeat = read_receipt(repeat_path)?;

    let initial_state_match = reference.initial_state_sha256 == sham.initial_state_sha256
        && reference.initial_state_sha256 == repeat.initial_state_sha256;
    let schedule_match = reference.schedule_sha256 == sham.schedule_sha256
        && reference.schedule_sha256 == repeat.schedule_sha256;
    let data_order_match = reference.data_order_sha256 == sham.data_order_sha256
        && reference.data_order_sha256 == repeat.data_order_sha256;
    let stochastic_draws_match = reference.stochastic_draws_sha256 == sham.stochastic_draws_sha256
        && reference.stochastic_draws_sha256 == repeat.stochastic_draws_sha256;

    let reference_checkpoint = reference
        .checkpoints
        .last()
        .context("reference has no checkpoints")?;
    let sham_checkpoint = sham.checkpoints.last().context("sham has no checkpoints")?;
    let repeat_checkpoint = repeat
        .checkpoints
        .last()
        .context("repeat has no checkpoints")?;
    let reference_sham_max_abs_diff = max_abs_diff(
        &checkpoint_dir(reference_checkpoint),
        &checkpoint_dir(sham_checkpoint),
    )?;
    let reference_repeat_max_abs_diff = max_abs_diff(
        &checkpoint_dir(reference_checkpoint),
        &checkpoint_dir(repeat_checkpoint),
    )?;
    let reference_sham_final_match = reference.final_state_sha256 == sham.final_state_sha256
        && reference_sham_max_abs_diff <= reference.coupling.replay_tolerance;
    let reference_repeat_final_match = reference.final_state_sha256 == repeat.final_state_sha256
        && reference_repeat_max_abs_diff <= reference.coupling.replay_tolerance;
    let status = if initial_state_match
        && schedule_match
        && data_order_match
        && stochastic_draws_match
        && reference_sham_final_match
        && reference_repeat_final_match
    {
        "ok"
    } else {
        "failed"
    };

    let report = CouplingReport {
        reference: reference_path.display().to_string(),
        sham: sham_path.display().to_string(),
        repeat: repeat_path.display().to_string(),
        initial_state_match,
        schedule_match,
        data_order_match,
        stochastic_draws_match,
        reference_sham_final_match,
        reference_repeat_final_match,
        reference_sham_max_abs_diff,
        reference_repeat_max_abs_diff,
        status: status.to_string(),
    };
    write_json(out, &report)?;
    Ok(report)
}

pub fn ensure_no_intervention_at_zero(config: &TrajectoryConfig) -> Result<()> {
    if let Some(intervention) = &config.intervention {
        ensure!(
            intervention.step > 0 && intervention.step <= config.steps,
            "intervention step {} outside 1..={}",
            intervention.step,
            config.steps
        );
        ensure!(
            intervention.delta.is_finite(),
            "intervention delta must be finite"
        );
    }
    Ok(())
}

pub fn bail_if_missing_data(config: &TrajectoryConfig) -> Result<()> {
    if let Some(path) = &config.data_path
        && !Path::new(path).is_file()
    {
        bail!("data file {path} does not exist");
    }
    Ok(())
}
