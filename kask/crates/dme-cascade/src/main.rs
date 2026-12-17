//! dme-cascade — feature-gated training/cascade instrument.
//!
//! Qualification, trajectory recording, coupling verification, and
//! finite-difference propagation over the `aprender-train` route. This
//! binary is built only with `--features training`.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail, ensure};
use dme_cascade::model::CascadeModel;
use dme_cascade::propagator::{
    PropagationManifest, PropagationPair, manifest_path, propagate, write_manifest,
};
use dme_cascade::recorder::{
    TrajectoryConfig, bail_if_missing_data, compare_coupling, ensure_no_intervention_at_zero,
    run_trajectory, verify_receipt,
};
use dme_cascade::{InterventionSpec, ParameterSelector};

fn flag(args: &[String], name: &str) -> Option<String> {
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == name {
            return it.next().cloned();
        }
    }
    None
}

fn flag_or(args: &[String], name: &str, default: &str) -> String {
    flag(args, name).unwrap_or_else(|| default.to_string())
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|arg| arg == name)
}

fn parse_targets(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

fn base_config(args: &[String], with_intervention: bool) -> Result<TrajectoryConfig> {
    let model_dir = flag(args, "--model").ok_or_else(|| anyhow!("--model required"))?;
    let out_dir = flag(args, "--out").ok_or_else(|| anyhow!("--out required"))?;
    let intervention = if with_intervention {
        match (
            flag(args, "--intervention-step"),
            flag(args, "--intervention-param"),
            flag(args, "--intervention-delta"),
        ) {
            (Some(step), Some(parameter), Some(delta)) => Some(InterventionSpec {
                step: step.parse()?,
                parameter: parameter.parse().map_err(|error: String| anyhow!(error))?,
                delta: delta.parse()?,
            }),
            (None, None, None) => None,
            _ => bail!(
                "intervention requires --intervention-step, --intervention-param, and --intervention-delta"
            ),
        }
    } else {
        None
    };
    Ok(TrajectoryConfig {
        model_dir,
        rank: flag_or(args, "--rank", "4").parse()?,
        alpha: flag_or(args, "--alpha", "8").parse()?,
        target_modules: parse_targets(&flag_or(args, "--target-modules", "q_proj,v_proj")),
        lr: flag_or(args, "--lr", "0.0001").parse()?,
        beta1: flag_or(args, "--beta1", "0.9").parse()?,
        beta2: flag_or(args, "--beta2", "0.999").parse()?,
        epsilon: flag_or(args, "--epsilon", "0.00000001").parse()?,
        weight_decay: flag_or(args, "--weight-decay", "0").parse()?,
        seed: flag_or(args, "--seed", "42").parse()?,
        seq_len: flag_or(args, "--seq-len", "16").parse()?,
        steps: flag_or(args, "--steps", "10").parse()?,
        record_every: flag_or(args, "--record-every", "1").parse()?,
        data_path: flag(args, "--data"),
        out_dir,
        intervention,
        replay_tolerance: flag_or(args, "--replay-tolerance", "0").parse()?,
    })
}

fn qualify(args: &[String]) -> Result<()> {
    let model_dir = flag(args, "--model").ok_or_else(|| anyhow!("--model required"))?;
    let out_dir = flag(args, "--out").ok_or_else(|| anyhow!("--out required"))?;
    let prompt = flag_or(args, "--prompt", "The capital of France is");
    let rank: usize = flag_or(args, "--rank", "4").parse()?;
    let alpha: f32 = flag_or(args, "--alpha", "8").parse()?;
    let lr: f32 = flag_or(args, "--lr", "0.0001").parse()?;
    let started = std::time::Instant::now();

    let mut model = CascadeModel::load(
        Path::new(&model_dir),
        rank,
        alpha,
        &parse_targets(&flag_or(args, "--target-modules", "q_proj,v_proj")),
        lr,
        0.9,
        0.999,
        1e-8,
        0.0,
    )?;
    let tokenizer =
        entrenar::tokenizer::HfTokenizer::from_file(Path::new(&model_dir).join("tokenizer.json"))?;
    let mut tokens = tokenizer.encode(&prompt);
    if tokens.len() < 2 {
        tokens = vec![151643, 151645];
    }
    let batch = entrenar::train::LMBatch::from_sequences(
        &[tokens],
        tokenizer.pad_id(),
        tokenizer.eos_id().unwrap_or_else(|| tokenizer.pad_id()),
    );
    let loss = model.train_batch(&batch)?;
    let checkpoint = model.save_checkpoint(Path::new(&out_dir), 1, loss)?;
    let report = serde_json::json!({
        "status": "ok",
        "mode": "instrument_qualification_only",
        "model": model.identity.clone(),
        "loss": loss,
        "optimizer_step": model.optimizer.step_count(),
        "optimizer_state_sha256": model.state_digest(),
        "checkpoint": checkpoint,
        "duration_ms": started.elapsed().as_millis() as u64,
    });
    std::fs::create_dir_all(&out_dir)?;
    std::fs::write(
        Path::new(&out_dir).join("qualification.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn record(args: &[String]) -> Result<()> {
    let config = base_config(args, true)?;
    ensure_no_intervention_at_zero(&config)?;
    bail_if_missing_data(&config)?;
    let receipt = run_trajectory(&config)?;
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}

fn record_set(args: &[String]) -> Result<()> {
    let base = base_config(args, false)?;
    ensure_no_intervention_at_zero(&base)?;
    bail_if_missing_data(&base)?;
    let source: ParameterSelector = flag(args, "--source")
        .ok_or_else(|| anyhow!("--source required"))?
        .parse()
        .map_err(|error: String| anyhow!(error))?;
    let intervention_step: usize = flag_or(args, "--intervention-step", "1").parse()?;
    let delta: f32 = flag_or(args, "--delta", "0.001").parse()?;
    ensure!(
        delta.is_finite() && delta != 0.0,
        "delta must be finite and nonzero"
    );
    let out_dir = PathBuf::from(&base.out_dir);
    std::fs::create_dir_all(&out_dir)?;

    let mut pairs = Vec::new();
    for id in source.ids() {
        let mut plus = base.clone();
        plus.out_dir = out_dir.join(format!("plus-{id}")).display().to_string();
        plus.intervention = Some(InterventionSpec {
            step: intervention_step,
            parameter: id,
            delta,
        });
        let plus_receipt = run_trajectory(&plus)?;

        let mut minus = base.clone();
        minus.out_dir = out_dir.join(format!("minus-{id}")).display().to_string();
        minus.intervention = Some(InterventionSpec {
            step: intervention_step,
            parameter: id,
            delta: -delta,
        });
        let minus_receipt = run_trajectory(&minus)?;

        pairs.push(PropagationPair {
            source: id,
            plus_receipt: Path::new(&plus_receipt.config.out_dir)
                .join("receipt.json")
                .display()
                .to_string(),
            minus_receipt: Path::new(&minus_receipt.config.out_dir)
                .join("receipt.json")
                .display()
                .to_string(),
        });
    }
    let manifest = PropagationManifest {
        pairs,
        created_unix_secs: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0),
    };
    let path = manifest_path(&out_dir);
    write_manifest(&path, &manifest)?;
    println!("{}", serde_json::to_string_pretty(&manifest)?);
    Ok(())
}

fn verify(args: &[String]) -> Result<()> {
    let receipt = flag(args, "--receipt").ok_or_else(|| anyhow!("--receipt required"))?;
    let report = verify_receipt(Path::new(&receipt), has_flag(args, "--replay"))?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn compare(args: &[String]) -> Result<()> {
    let reference = flag(args, "--reference").ok_or_else(|| anyhow!("--reference required"))?;
    let sham = flag(args, "--sham").ok_or_else(|| anyhow!("--sham required"))?;
    let repeat = flag(args, "--repeat").ok_or_else(|| anyhow!("--repeat required"))?;
    let out = flag(args, "--out").ok_or_else(|| anyhow!("--out required"))?;
    let report = compare_coupling(
        Path::new(&reference),
        Path::new(&sham),
        Path::new(&repeat),
        Path::new(&out),
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn propagate_cmd(args: &[String]) -> Result<()> {
    let manifest = flag(args, "--manifest").ok_or_else(|| anyhow!("--manifest required"))?;
    let source: ParameterSelector = flag(args, "--source")
        .ok_or_else(|| anyhow!("--source required"))?
        .parse()
        .map_err(|error: String| anyhow!(error))?;
    let target: ParameterSelector = flag(args, "--target")
        .ok_or_else(|| anyhow!("--target required"))?
        .parse()
        .map_err(|error: String| anyhow!(error))?;
    let out = flag(args, "--out").ok_or_else(|| anyhow!("--out required"))?;
    let receipt = propagate(Path::new(&manifest), &source, &target, Path::new(&out))?;
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).ok_or_else(|| {
        anyhow!("usage: dme-cascade <qualify|record|record-set|verify|compare|propagate> ...")
    })?;
    let rest = &args[1..];
    match command {
        "qualify" => qualify(rest),
        "record" => record(rest),
        "record-set" => record_set(rest),
        "verify" => verify(rest),
        "compare" => compare(rest),
        "propagate" => propagate_cmd(rest),
        other => bail!("unknown command {other:?}"),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}
