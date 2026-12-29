//! dme-harness — the Rust direct-model-edit live-replication instrument
//! (operator ruling 2026-11-06: no agent-authored Python anywhere).
//!
//! Modes:
//!   probe                  measurement leg: N problems x config -> JSONL receipts
//!   conformance            zero-shot/few-shot conformance labeling + DME-1S gate
//!   export-prompts         export probe-parity capture prompt rows
//!   verify-prompts         verify capture prompt rows against probe rows
//!   verify-adapter-capture verify adapter activation delta against adapter tensors
//!   convert                embedding-to-edit bridge -> u/k/covdiag + manifest + spec
//!   contrast               failing/progressing capture pair -> u-{L}.f32 + ranked-{L}.txt
//!   edit                   direction-subtraction edit -> patched GGUF + receipt (H4/H5)
//!   lora / lora-verify     runtime LoRA adapter GGUF + runtime verification receipt
//!   compose                sequential runtime composition of rank-one adapters
//!   gate                   run dme-measure.jq + selected Lisp gate with hash-bound receipt
//!   gguf-info              dump a GGUF's metadata and tensor directory
//!   summary                recompute a stage summary from a JSONL
//!
//! The DME gate forms live in `gates/` and are evaluated deterministically by
//! `hkask_lisp` (via `dme-harness gate`, `conformance`, or `lisp_eval`).
//!
//! The pure-math legs link no inference engine. `dme-capture` is the
//! separately built capture producer.

use std::path::Path;

use anyhow::{Context, Result, bail};
use dme_harness::{
    adapter_capture, conformance, contrast, convert, edit, gate, gguf, gguf_writer, lora, probe,
    prompt_export,
};

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            return it.next().cloned();
        }
    }
    None
}

fn flag_or(args: &[String], name: &str, default: &str) -> String {
    flag(args, name).unwrap_or_else(|| default.to_string())
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn flag_all(args: &[String], name: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == name {
            if let Some(value) = it.next() {
                values.push(value.clone());
            }
        }
    }
    values
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).ok_or_else(|| {
        anyhow::anyhow!(
            "usage: dme-harness <probe|conformance|export-prompts|verify-prompts|verify-adapter-capture|contrast|convert|edit|lora|lora-verify|compose|gate|gguf-info|summary> ..."
        )
    })?;
    let rest = &args[1..];

    match cmd {
        "gguf-info" => {
            let path = flag(rest, "--gguf").ok_or_else(|| anyhow::anyhow!("--gguf required"))?;
            let meta = gguf::parse_file(std::path::Path::new(&path))?;
            println!(
                "gguf {} arch={} alignment={} block_count={} tensors={} params={} dominant={} data_start={}",
                meta.gguf_version,
                meta.architecture(),
                meta.alignment,
                meta.block_count().unwrap_or(0),
                meta.tensors.len(),
                meta.param_count,
                gguf::type_name(meta.dominant_type()),
                meta.data_start
            );
            println!(
                "sha256={}",
                gguf_writer::sha256_file(std::path::Path::new(&path))?
            );
            let filter = flag(rest, "--layer");
            for t in &meta.tensors {
                if let Some(l) = &filter {
                    let want = format!("blk.{l}.");
                    if !t.name.starts_with(&want) {
                        continue;
                    }
                }
                println!(
                    "  {:<40} {:>6} dims={:?} offset={}",
                    t.name,
                    gguf::type_name(t.ggml_type),
                    t.dims,
                    t.offset
                );
            }
            Ok(())
        }
        "summary" => {
            let rows = flag(rest, "--rows").ok_or_else(|| anyhow::anyhow!("--rows required"))?;
            let out = flag(rest, "--out");
            probe::summarize(
                std::path::Path::new(&rows),
                out.as_deref().map(std::path::Path::new),
            )
        }
        "probe" => {
            let config =
                flag(rest, "--config").ok_or_else(|| anyhow::anyhow!("--config required"))?;
            let problems =
                flag(rest, "--problems").ok_or_else(|| anyhow::anyhow!("--problems required"))?;
            let out = flag(rest, "--out").ok_or_else(|| anyhow::anyhow!("--out required"))?;
            let gguf = flag(rest, "--gguf").ok_or_else(|| anyhow::anyhow!("--gguf required"))?;
            let args = probe::ProbeArgs {
                gguf: gguf.into(),
                endpoint: flag_or(rest, "--endpoint", "http://127.0.0.1:8080"),
                config: config.into(),
                problems: problems.into(),
                out_jsonl: out.into(),
                out_summary: flag(rest, "--summary").map(Into::into),
                start: flag_or(rest, "--start", "0").parse()?,
                count: flag_or(rest, "--count", "8").parse()?,
                cap: flag_or(rest, "--cap", "4096").parse()?,
                seed_base: flag_or(rest, "--seed", "20261106").parse()?,
                budget_secs: flag_or(rest, "--budget-secs", "1500").parse()?,
                append: has_flag(rest, "--append"),
                lora_adapter: flag(rest, "--lora-adapter").map(Into::into),
                lora_scale: flag_or(rest, "--lora-scale", "1.0").parse()?,
                lora_composition: flag(rest, "--lora-composition").map(Into::into),
            };
            probe::run(args)
        }
        "convert" => {
            let config =
                flag(rest, "--config").ok_or_else(|| anyhow::anyhow!("--config required"))?;
            let vectors =
                flag(rest, "--vectors").ok_or_else(|| anyhow::anyhow!("--vectors required"))?;
            let captures = flag(rest, "--capture-manifest")
                .ok_or_else(|| anyhow::anyhow!("--capture-manifest required"))?;
            let capture_dir = flag(rest, "--capture-dir")
                .ok_or_else(|| anyhow::anyhow!("--capture-dir required"))?;
            let out = flag(rest, "--out").ok_or_else(|| anyhow::anyhow!("--out required"))?;
            convert::run(convert::ConvertArgs {
                config: config.into(),
                vectors: vectors.into(),
                capture_manifest: captures.into(),
                capture_dir: capture_dir.into(),
                out_dir: out.into(),
            })
        }
        "contrast" => {
            let failing =
                flag(rest, "--failing").ok_or_else(|| anyhow::anyhow!("--failing required"))?;
            let progressing = flag(rest, "--progressing")
                .ok_or_else(|| anyhow::anyhow!("--progressing required"))?;
            let out = flag(rest, "--out").ok_or_else(|| anyhow::anyhow!("--out required"))?;
            let layers: Vec<u32> = flag_or(rest, "--layers", "15,19")
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|s| {
                    s.parse::<u32>()
                        .with_context(|| format!("invalid layer index {s:?} in --layers"))
                })
                .collect::<Result<Vec<_>>>()?;
            contrast::run(contrast::ContrastArgs {
                failing_dir: failing.into(),
                progressing_dir: progressing.into(),
                out_dir: out.into(),
                layers,
                top: flag_or(rest, "--top", "64").parse()?,
            })
        }
        "edit" => {
            let spec = flag(rest, "--spec").ok_or_else(|| anyhow::anyhow!("--spec required"))?;
            let parsed = edit::load_spec(std::path::Path::new(&spec))?;
            edit::run(&parsed)
        }
        "lora" => {
            let spec = flag(rest, "--spec").ok_or_else(|| anyhow::anyhow!("--spec required"))?;
            let parsed = lora::load_spec(std::path::Path::new(&spec))?;
            lora::run(&parsed)
        }
        "lora-verify" => {
            let receipt =
                flag(rest, "--receipt").ok_or_else(|| anyhow::anyhow!("--receipt required"))?;
            let out = flag(rest, "--out").ok_or_else(|| anyhow::anyhow!("--out required"))?;
            let rows: Vec<std::path::PathBuf> = flag_all(rest, "--rows")
                .into_iter()
                .map(std::path::PathBuf::from)
                .collect();
            let verified =
                lora::verify_runtime(std::path::Path::new(&receipt), &rows, Path::new(&out))?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    verified
                        .runtime_verification
                        .as_ref()
                        .context("runtime verification was not attached")?
                )?
            );
            Ok(())
        }
        "compose" => {
            let spec = flag(rest, "--spec").ok_or_else(|| anyhow::anyhow!("--spec required"))?;
            let parsed = lora::load_compose_spec(std::path::Path::new(&spec))?;
            lora::compose(&parsed)?;
            Ok(())
        }
        "verify-adapter-capture" => {
            let base = flag(rest, "--base-capture")
                .ok_or_else(|| anyhow::anyhow!("--base-capture required"))?;
            let adapted = flag(rest, "--adapter-capture")
                .ok_or_else(|| anyhow::anyhow!("--adapter-capture required"))?;
            let adapter =
                flag(rest, "--adapter").ok_or_else(|| anyhow::anyhow!("--adapter required"))?;
            let report = adapter_capture::verify(adapter_capture::VerifyArgs {
                base_capture: base.into(),
                adapter_capture: adapted.into(),
                adapter: adapter.into(),
                tensor: flag_or(rest, "--tensor", "ffn_down"),
                layer: flag_or(rest, "--layer", "0").parse()?,
                input_site: flag_or(rest, "--input-site", "ffn_swiglu"),
                output_site: flag_or(rest, "--output-site", "ffn_out"),
                scale: flag_or(rest, "--scale", "1.0").parse()?,
                base_scale: flag_or(rest, "--base-scale", "0.0").parse()?,
                tolerance: flag_or(rest, "--tolerance", "0.0001").parse()?,
                prompt_only: rest.iter().any(|arg| arg == "--prompt-only"),
                out: flag(rest, "--out").map(Into::into),
            })?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            // A mismatch or zero-predicted-delta report is still a
            // failure for shell/CI consumers; the JSON receipt alone must
            // not be the only place the verdict appears.
            anyhow::ensure!(
                report.verified,
                "adapter insertion verification failed: {}",
                report.verification
            );
            Ok(())
        }
        "export-prompts" => {
            let rows = flag(rest, "--rows").ok_or_else(|| anyhow::anyhow!("--rows required"))?;
            let out = flag(rest, "--out").ok_or_else(|| anyhow::anyhow!("--out required"))?;
            let n = prompt_export::export(prompt_export::ExportArgs {
                rows: rows.into(),
                out: out.into(),
            })?;
            println!("{n} prompt rows exported");
            Ok(())
        }
        "verify-prompts" => {
            let rows = flag(rest, "--rows").ok_or_else(|| anyhow::anyhow!("--rows required"))?;
            let prompts =
                flag(rest, "--prompts").ok_or_else(|| anyhow::anyhow!("--prompts required"))?;
            let verified = prompt_export::verify(prompt_export::VerifyArgs {
                rows: rows.into(),
                prompts: prompts.into(),
            })?;
            println!("{}", serde_json::to_string_pretty(&verified)?);
            Ok(())
        }
        "conformance" => {
            let zero =
                flag(rest, "--zero-rows").ok_or_else(|| anyhow::anyhow!("--zero-rows required"))?;
            let few =
                flag(rest, "--few-rows").ok_or_else(|| anyhow::anyhow!("--few-rows required"))?;
            let out = flag(rest, "--out").ok_or_else(|| anyhow::anyhow!("--out required"))?;
            let args = conformance::ConformanceArgs {
                zero_shot_rows: zero.into(),
                few_shot_rows: few.into(),
                out: out.into(),
                gates_dir: flag(rest, "--gates-dir")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(gate::default_gates_dir),
            };
            let report = conformance::run(&args)?;
            println!("{}", serde_json::to_string_pretty(&report.route)?);
            Ok(())
        }
        "gate" => {
            if let Some(receipt) = flag(rest, "--verify") {
                let gates_dir = flag(rest, "--gates-dir").map(std::path::PathBuf::from);
                let verified = gate::verify_with_gates_dir(
                    std::path::Path::new(&receipt),
                    gates_dir.as_deref(),
                )?;
                println!("{}", serde_json::to_string_pretty(&verified)?);
                return Ok(());
            }
            let name = flag(rest, "--gate").ok_or_else(|| anyhow::anyhow!("--gate required"))?;
            let kind = gate::GateKind::parse(&name)?;
            let receipt_out = flag(rest, "--out")
                .map(std::path::PathBuf::from)
                .ok_or_else(|| anyhow::anyhow!("--out <receipt.json> required"))?;
            let env_out = flag(rest, "--env-out")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| {
                    std::path::PathBuf::from(format!("{}.env.json", receipt_out.display()))
                });
            let mut inputs = std::collections::BTreeMap::new();
            for binding in flag_all(rest, "--input") {
                let (role, path) = binding
                    .split_once('=')
                    .with_context(|| format!("--input expects role=path, got {binding:?}"))?;
                if inputs
                    .insert(role.to_string(), std::path::PathBuf::from(path))
                    .is_some()
                {
                    bail!("duplicate --input role {role:?}");
                }
            }
            let request = gate::GateRequest {
                gate: kind,
                inputs,
                gates_dir: flag(rest, "--gates-dir")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(gate::default_gates_dir),
                env_out,
                receipt_out,
            };
            let result = gate::run(&request)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            Ok(())
        }
        other => bail!("unknown mode {other:?}"),
    }
}
