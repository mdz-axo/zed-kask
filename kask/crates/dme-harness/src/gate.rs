//! The measured-gate runner — the harness mode that closes the env's
//! model round-trip.
//!
//! `dme-measure.jq` builds a gate env from harness files and a `dme-*.lisp`
//! form decides over it. Historically the env then travelled through the
//! model on its way to `lisp_eval`; this module runs both halves itself,
//! writes the env and a machine-readable receipt, and can re-verify both
//! against the evidence files. It uses the same jq module and the same Lisp
//! forms as the skill — there is no second gate system.
//!
//! A receipt binds the gate form, the measuring module, the env bytes and
//! every input file. `verify` re-hashes the inputs, re-runs the measurement,
//! and refuses an env that was hand-edited or rows that changed after the
//! receipt was written.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const MAX_STEPS: u64 = 2_000_000;
pub const MAX_DEPTH: u64 = 1024;
pub const HARNESS_GATE: &str = concat!("dme-harness-rust/", env!("CARGO_PKG_VERSION"), " gate");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateKind {
    Dme0,
    Dme1s,
    Dme2Adapter,
    Dme2b,
    Dme2c,
    Dme2d,
    Dme3,
    PreEmit,
}

impl GateKind {
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "dme-0" => Ok(Self::Dme0),
            "dme-1s" => Ok(Self::Dme1s),
            "dme-2-adapter" => Ok(Self::Dme2Adapter),
            "dme-2b" => Ok(Self::Dme2b),
            "dme-2c" => Ok(Self::Dme2c),
            "dme-2d" => Ok(Self::Dme2d),
            "dme-3" => Ok(Self::Dme3),
            "pre-emit" => Ok(Self::PreEmit),
            other => bail!(
                "unknown gate {other:?}: expected dme-0, dme-1s, dme-2-adapter, \
                 dme-2b, dme-2c, dme-2d, dme-3 or pre-emit"
            ),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Dme0 => "dme-0",
            Self::Dme1s => "dme-1s",
            Self::Dme2Adapter => "dme-2-adapter",
            Self::Dme2b => "dme-2b",
            Self::Dme2c => "dme-2c",
            Self::Dme2d => "dme-2d",
            Self::Dme3 => "dme-3",
            Self::PreEmit => "pre-emit",
        }
    }

    fn form_file(self) -> &'static str {
        match self {
            Self::Dme0 => "dme-0.lisp",
            Self::Dme1s => "dme-1s.lisp",
            Self::Dme2Adapter => "dme-2-adapter.lisp",
            Self::Dme2b => "dme-2b.lisp",
            Self::Dme2c => "dme-2c.lisp",
            Self::Dme2d => "dme-2d.lisp",
            Self::Dme3 => "dme-3.lisp",
            Self::PreEmit => "pre-emit.lisp",
        }
    }

    /// The input roles this gate's jq builder consumes.
    fn roles(self) -> &'static [&'static str] {
        match self {
            Self::Dme0 => &["rows", "summary", "card"],
            Self::Dme1s => &["env"],
            Self::Dme2Adapter => &["receipts"],
            Self::Dme2b => &[
                "preservation_rows",
                "preservation_summary",
                "target_rows",
                "target_summary",
            ],
            Self::Dme2c => &[
                "base_rows",
                "base_summary",
                "targeted_rows",
                "targeted_summary",
                "targeted_receipts",
                "control_rows",
                "control_summary",
                "control_receipts",
            ],
            Self::Dme2d => &["base_rows", "base_summary", "arms"],
            Self::Dme3 => &[
                "base_rows",
                "base_summary",
                "edited_rows",
                "edited_summary",
                "receipts",
            ],
            Self::PreEmit => &["manifest"],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputReceipt {
    pub role: String,
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateReceipt {
    pub gate: String,
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gates_dir: Option<String>,
    pub form_sha256: String,
    pub measure_sha256: String,
    pub env_file: String,
    pub env_sha256: String,
    pub inputs: Vec<InputReceipt>,
    pub result: Value,
    pub max_steps: u64,
    pub max_depth: u64,
}

#[derive(Debug, Clone)]
pub struct GateRequest {
    pub gate: GateKind,
    pub inputs: BTreeMap<String, PathBuf>,
    pub gates_dir: PathBuf,
    pub env_out: PathBuf,
    pub receipt_out: PathBuf,
}

pub fn default_gates_dir() -> PathBuf {
    std::env::var_os("DME_GATES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gates"))
}

fn sha256_file(path: &Path) -> Result<String> {
    crate::gguf_writer::sha256_file(path)
        .map_err(|error| anyhow::anyhow!("hash {}: {error}", path.display()))
}

/// Public input-binding helper for sibling producers (conformance,
/// prompt export, runtime verification).
pub fn input_sha256(path: &Path) -> Result<String> {
    sha256_file(path)
}

/// Build the jq argv that produces a gate env. Fixed role names and fixed
/// builder expressions; no shell, no caller-provided jq text.
fn jq_args(
    gate: GateKind,
    inputs: &BTreeMap<String, PathBuf>,
    gates_dir: &Path,
) -> Result<Vec<String>> {
    let mut args = vec!["-n".to_string(), "-c".to_string(), "-L".to_string()];
    args.push(gates_dir.display().to_string());
    let slurp = |args: &mut Vec<String>, var: &str, role: &str| -> Result<()> {
        let path = inputs
            .get(role)
            .with_context(|| format!("gate {} needs --input {role}=<path>", gate.name()))?;
        args.push("--slurpfile".into());
        args.push(var.into());
        args.push(path.display().to_string());
        Ok(())
    };
    let raw = |args: &mut Vec<String>, var: &str, role: &str| -> Result<()> {
        let path = inputs
            .get(role)
            .with_context(|| format!("gate {} needs --input {role}=<path>", gate.name()))?;
        args.push("--rawfile".into());
        args.push(var.into());
        args.push(path.display().to_string());
        Ok(())
    };
    let expr = match gate {
        GateKind::Dme0 => {
            slurp(&mut args, "rows", "rows")?;
            slurp(&mut args, "sum", "summary")?;
            raw(&mut args, "card", "card")?;
            "include \"dme-measure\"; gate_dme0($rows; $sum[0]; $card)".to_string()
        }
        GateKind::Dme2Adapter => {
            slurp(&mut args, "rcs", "receipts")?;
            "include \"dme-measure\"; gate_dme2_adapter($rcs)".to_string()
        }
        GateKind::Dme2b => {
            slurp(&mut args, "prows", "preservation_rows")?;
            slurp(&mut args, "psum", "preservation_summary")?;
            slurp(&mut args, "trows", "target_rows")?;
            slurp(&mut args, "tsum", "target_summary")?;
            "include \"dme-measure\"; gate_dme2b($prows; $psum[0]; $trows; $tsum[0])".to_string()
        }
        GateKind::Dme2c => {
            for (var, role) in [
                ("b", "base_rows"),
                ("bs", "base_summary"),
                ("t", "targeted_rows"),
                ("ts", "targeted_summary"),
                ("trc", "targeted_receipts"),
                ("c", "control_rows"),
                ("cs", "control_summary"),
                ("crc", "control_receipts"),
            ] {
                slurp(&mut args, var, role)?;
            }
            "include \"dme-measure\"; gate_dme2c($b; $bs[0]; $t; $ts[0]; $trc; $c; $cs[0]; $crc)"
                .to_string()
        }
        GateKind::Dme3 => {
            for (var, role) in [
                ("b", "base_rows"),
                ("bs", "base_summary"),
                ("e", "edited_rows"),
                ("es", "edited_summary"),
                ("rcs", "receipts"),
            ] {
                slurp(&mut args, var, role)?;
            }
            "include \"dme-measure\"; gate_dme3($b; $bs[0]; $e; $es[0]; $rcs)".to_string()
        }
        GateKind::Dme2d => {
            slurp(&mut args, "b", "base_rows")?;
            slurp(&mut args, "bs", "base_summary")?;
            let arms_path = inputs
                .get("arms")
                .context("gate dme-2d needs --input arms=<arms.json>")?;
            let arms_raw = std::fs::read_to_string(arms_path)
                .with_context(|| format!("read arms file {}", arms_path.display()))?;
            let arms: Value = serde_json::from_str(&arms_raw).context("parse arms file")?;
            let arms = arms
                .as_array()
                .context("the arms file is an array of {rows, summary, receipts} paths")?;
            let mut arm_exprs = Vec::new();
            for (index, arm) in arms.iter().enumerate() {
                let get = |key: &str| -> Result<String> {
                    arm[key]
                        .as_str()
                        .map(str::to_string)
                        .with_context(|| format!("arms[{index}].{key} is a path"))
                };
                for (suffix, key) in [("r", "rows"), ("s", "summary"), ("c", "receipts")] {
                    let var = format!("{suffix}{index}");
                    args.push("--slurpfile".into());
                    args.push(var);
                    args.push(get(key)?);
                }
                arm_exprs.push(format!(
                    "{{rows: $r{index}, summary: $s{index}[0], receipts: $c{index}}}"
                ));
            }
            format!(
                "include \"dme-measure\"; gate_dme2d($b; $bs[0]; [{}])",
                arm_exprs.join(", ")
            )
        }
        GateKind::Dme1s => {
            // The env is the producer's conformance object; it is already a
            // complete lisp_eval env, so no jq builder runs.
            let env = inputs
                .get("env")
                .context("gate dme-1s needs --input env=<env.json>")?;
            args.push("--slurpfile".into());
            args.push("env".into());
            args.push(env.display().to_string());
            "$env[0]".to_string()
        }
        GateKind::PreEmit => {
            let manifest = inputs
                .get("manifest")
                .context("gate pre-emit needs --input manifest=<convert-manifest.json>")?;
            args.push("--slurpfile".into());
            args.push("manifest".into());
            args.push(manifest.display().to_string());
            "$manifest[0]".to_string()
        }
    };
    args.push(expr);
    Ok(args)
}

fn run_jq(args: &[String]) -> Result<Vec<u8>> {
    run_jq_with("jq", args, JQ_TIMEOUT)
        .context("run jq — the gate measuring module requires jq on PATH")
}

/// Wall-clock bound for one jq gate evaluation. A wedged jq must not
/// block the gate runner indefinitely.
const JQ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Typed failures for one local gate helper. The `anyhow` context belongs to
/// the caller; these variants preserve which failure actually occurred.
#[derive(Debug, thiserror::Error)]
enum JqError {
    #[error("run {program}: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("{program} failed ({status}): {stderr}")]
    Failed {
        program: String,
        status: std::process::ExitStatus,
        stderr: String,
    },
    #[error("{program} timed out after {}s", .timeout.as_secs())]
    Timeout {
        program: String,
        timeout: std::time::Duration,
    },
}

/// Run one local gate helper under a wall-clock bound.
///
/// The child is `kill_on_drop`, so a timeout drops the output future and
/// reaps the process rather than leaving it behind. Timeout and non-zero
/// exits are distinct typed errors — the caller never sees a silent
/// success or an unbounded hang.
fn run_jq_with(
    program: &str,
    args: &[String],
    timeout: std::time::Duration,
) -> std::result::Result<Vec<u8>, JqError> {
    let mut command = smol::process::Command::new(program);
    command.args(args).kill_on_drop(true);
    let output = smol::block_on(smol::future::or(
        async {
            let output = command.output().await?;
            Ok::<_, std::io::Error>(Some(output))
        },
        async {
            // Production wall-clock deadline for the gate subprocess. The
            // lint's rationale (test-scheduling non-determinism) does not
            // apply: this is the enforcement timer itself, and the tests
            // deliberately exercise its real firing behavior.
            #[allow(clippy::disallowed_methods)]
            smol::Timer::after(timeout).await;
            Ok(None)
        },
    ))
    .map_err(|source| JqError::Spawn {
        program: program.to_string(),
        source,
    })?;
    match output {
        Some(output) if output.status.success() => Ok(output.stdout),
        Some(output) => Err(JqError::Failed {
            program: program.to_string(),
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        }),
        None => Err(JqError::Timeout {
            program: program.to_string(),
            timeout,
        }),
    }
}

fn input_receipts(gate: GateKind, inputs: &BTreeMap<String, PathBuf>) -> Result<Vec<InputReceipt>> {
    let mut receipts = Vec::new();
    for role in gate.roles() {
        let path = inputs
            .get(*role)
            .with_context(|| format!("gate {} needs --input {role}=<path>", gate.name()))?;
        // The arms file is a manifest of other files; its own bytes are
        // bound, and the arm members are bound below.
        receipts.push(InputReceipt {
            role: (*role).to_string(),
            path: path.display().to_string(),
            sha256: sha256_file(path)?,
        });
    }
    if gate == GateKind::Dme2d {
        let arms_path = &inputs["arms"];
        let raw = std::fs::read_to_string(arms_path)?;
        let arms: Value = serde_json::from_str(&raw)?;
        for (index, arm) in arms
            .as_array()
            .context("arms file is an array")?
            .iter()
            .enumerate()
        {
            for key in ["rows", "summary", "receipts"] {
                let path = arm[key]
                    .as_str()
                    .with_context(|| format!("arms[{index}].{key} is a path"))?;
                let path = PathBuf::from(path);
                receipts.push(InputReceipt {
                    role: format!("arms[{index}].{key}"),
                    path: path.display().to_string(),
                    sha256: sha256_file(&path)?,
                });
            }
        }
    }
    Ok(receipts)
}

fn eval(form: &str, env: &Value) -> Result<Value> {
    hkask_lisp::eval_sandboxed_with_budget(form, env, MAX_STEPS, MAX_DEPTH)
        .map_err(|error| anyhow::anyhow!("gate evaluation refused: {error}"))
}

/// Run measurement + gate, retaining the env and a receipt.
pub fn run(request: &GateRequest) -> Result<Value> {
    for role in request.inputs.keys() {
        anyhow::ensure!(
            request.gate.roles().contains(&role.as_str()),
            "gate {} does not accept input role {role:?}",
            request.gate.name()
        );
    }
    let form_path = request.gates_dir.join(request.gate.form_file());
    let form = std::fs::read_to_string(&form_path)
        .with_context(|| format!("read gate form {}", form_path.display()))?;
    let measure_path = request.gates_dir.join("dme-measure.jq");
    let form_sha256 = sha256_file(&form_path)?;
    let measure_sha256 = sha256_file(&measure_path)?;
    let inputs = input_receipts(request.gate, &request.inputs)?;
    let args = jq_args(request.gate, &request.inputs, &request.gates_dir)?;
    let env_bytes = run_jq(&args)?;
    let env: Value = serde_json::from_slice(&env_bytes).context("the jq env is one JSON value")?;
    anyhow::ensure!(
        env.is_object(),
        "the jq env is a JSON object of lisp bindings"
    );

    let mut env_file_bytes = env_bytes;
    if !env_file_bytes.ends_with(b"\n") {
        env_file_bytes.push(b'\n');
    }
    let env_sha256 = hkask_types::hashing::sha256_bytes(&env_file_bytes);
    let result = eval(&form, &env)?;
    let receipt = GateReceipt {
        gate: request.gate.name().to_string(),
        harness: HARNESS_GATE.into(),
        gates_dir: Some(request.gates_dir.display().to_string()),
        form_sha256,
        measure_sha256,
        env_file: request.env_out.display().to_string(),
        env_sha256,
        inputs,
        result: result.clone(),
        max_steps: MAX_STEPS,
        max_depth: MAX_DEPTH,
    };
    let receipt_bytes = serde_json::to_vec_pretty(&receipt)?;
    crate::gguf_writer::write_new_file(&request.env_out, &env_file_bytes)?;
    if let Err(err) = crate::gguf_writer::write_new_file(&request.receipt_out, &receipt_bytes) {
        let _ = std::fs::remove_file(&request.env_out);
        return Err(err.into());
    }
    Ok(result)
}

/// Re-measure the recorded inputs and compare them with the retained env and
/// receipt. A hand-edited env, a changed input file, a changed gate form or a
/// different result is a typed refusal.
pub fn verify(receipt_path: &Path) -> Result<Value> {
    verify_with_gates_dir(receipt_path, None)
}

/// Same as [`verify`], allowing an explicit `--gates-dir` override. When no
/// override is given, prefers the `gates_dir` recorded in the receipt before
/// falling back to [`default_gates_dir`].
pub fn verify_with_gates_dir(
    receipt_path: &Path,
    gates_dir_override: Option<&Path>,
) -> Result<Value> {
    let receipt: GateReceipt = serde_json::from_str(
        &std::fs::read_to_string(receipt_path)
            .with_context(|| format!("read gate receipt {}", receipt_path.display()))?,
    )
    .context("parse gate receipt")?;
    let gate = GateKind::parse(&receipt.gate)?;
    // Never trust `receipt.gates_dir` from an unverified receipt file:
    // always resolve against the caller override or this binary's trusted
    // default gates directory so a forged receipt cannot point at fake gates.
    let gates_dir = gates_dir_override
        .map(Path::to_path_buf)
        .unwrap_or_else(default_gates_dir);
    let form_path = gates_dir.join(gate.form_file());
    let measure_path = gates_dir.join("dme-measure.jq");
    anyhow::ensure!(
        sha256_file(&form_path)? == receipt.form_sha256,
        "gate form {} changed after the receipt",
        form_path.display()
    );
    anyhow::ensure!(
        sha256_file(&measure_path)? == receipt.measure_sha256,
        "dme-measure.jq changed after the receipt"
    );

    let mut inputs = BTreeMap::new();
    for input in &receipt.inputs {
        let path = PathBuf::from(&input.path);
        anyhow::ensure!(
            sha256_file(&path)? == input.sha256,
            "input {} ({}) changed after the receipt",
            input.role,
            input.path
        );
        inputs.insert(input.role.clone(), path);
    }
    // Arm members are already present in the receipt; the dme-2d builder
    // re-reads the arms manifest to rebuild its argv, so only its recorded
    // roles need to be restored.
    let env_bytes = run_jq(&jq_args(gate, &inputs, &gates_dir)?)?;
    let mut normalized = env_bytes;
    if !normalized.ends_with(b"\n") {
        normalized.push(b'\n');
    }
    let retained = std::fs::read(&receipt.env_file)
        .with_context(|| format!("read retained env {}", receipt.env_file))?;
    let retained_sha256 = hkask_types::hashing::sha256_bytes(&retained);
    anyhow::ensure!(
        retained_sha256 == receipt.env_sha256,
        "the retained env {} was hand-edited after the receipt",
        receipt.env_file
    );
    anyhow::ensure!(
        retained == normalized,
        "the retained env does not equal a fresh measurement over the recorded inputs"
    );
    let env: Value = serde_json::from_slice(&retained)?;
    let form = std::fs::read_to_string(&form_path)?;
    let result = eval(&form, &env)?;
    anyhow::ensure!(
        result == receipt.result,
        "the gate result {result} differs from the receipt's {}",
        receipt.result
    );
    Ok(json!({
        "verification": "verified",
        "gate": receipt.gate,
        "env_sha256": receipt.env_sha256,
        "inputs": receipt.inputs.len(),
        "result": result,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    fn gates_dir() -> PathBuf {
        default_gates_dir()
    }

    fn write_rows(path: &Path, ids: &[&str], sha: &str, correct: bool) {
        let mut body = String::new();
        for (i, id) in ids.iter().enumerate() {
            let mut row = json!({
                "ts": 1.0, "problem_id": id, "gold": "1", "prompt_tokens": 5,
                "new_tokens": 2, "wall_secs": 0.1, "tok_per_sec": 20.0,
                "hit_limit": false, "extracted": "1", "extraction_via": "boxed",
                "correct": correct, "label": if correct { "correct_complete" } else { "wrong_complete" },
                "tail_distinct_ratio": 1.0, "seed": 100 + i, "cap": 64,
                "enable_thinking_requested": false,
                "enable_thinking_applied": false,
                "enable_thinking_evidence": {"method":"test","requested_prompt_sha256":"a","alternate_prompt_sha256":"b","template_sensitive":true},
                "presence_penalty_applied": 0.0, "model": "m.gguf",
                "dtype": "BF16", "device": "server", "threads": 0,
                "kernelize": false, "param_count": 1000, "dropped_gen_kwargs": []
            });
            let extra = json!({
                "config_file": {"name":"c","label":"l","enable_thinking":false,"temperature":0.0,"top_p":1.0,"top_k":1,"min_p":0.0,"presence_penalty":0.0,"repetition_penalty":1.0},
                "harness": "test", "backend": "test", "gguf_sha256": sha,
                "penalty_last_n": 64, "n_ctx": 128, "engine_version": "test",
                "server_generation_settings": {"temperature":0.0,"top_p":1.0,"top_k":1,"min_p":0.0,"presence_penalty":0.0,"repeat_penalty":1.0,"repeat_last_n":64,"n_predict":64,"seed":100+i},
                "rendered_prompt_sha256": format!("prompt-{id}"),
                "rendered_prompt_token_ids": [11, 22, 33],
                "rendered_prompt_token_ids_sha256": format!("tokens-{id}"),
                "config_sha256": "cfg"
            });
            row.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            body.push_str(&serde_json::to_string(&row).unwrap());
            body.push('\n');
        }
        std::fs::write(path, body).unwrap();
    }

    fn write_summary(path: &Path, ids: &[&str], sha: &str, correct: bool) {
        let counts = if correct {
            json!({"correct_complete": ids.len(), "wrong_complete": 0, "hit_limit": 0})
        } else {
            json!({"correct_complete": 0, "wrong_complete": ids.len(), "hit_limit": 0})
        };
        let summary = json!({"n": ids.len(), "counts": counts, "gguf_sha256": sha});
        std::fs::write(path, serde_json::to_vec(&summary).unwrap()).unwrap();
    }

    fn receipt_chain(base: &Path, edited: &Path) {
        let receipt = json!({
            "input_sha256": "base", "output_sha256": "edited", "alpha": 1.0,
            "layers": [15], "tensor": "blk.{L}.ffn_down.weight",
            "trigger": {"kind":"columns","dim":3,"columns":1,"weight_min":1.0,"weight_max":1.0},
            "direction": {"source":"file","dim":3,"sha256":"d","mean":0.1},
            "per_layer": [{"layer":15,"edit_delta_l2":1.0,"unedited_elements_changed":0}]
        });
        std::fs::write(base, serde_json::to_vec(&receipt).unwrap()).unwrap();
        std::fs::write(edited, b"").unwrap();
    }

    struct Fixture {
        _dir: TempDir,
        request: GateRequest,
        edited_rows: PathBuf,
        receipt: PathBuf,
        env: PathBuf,
    }

    fn fixture(name: &str) -> Fixture {
        let dir = TempDir::new(name);
        let base_rows = dir.path().join("base.jsonl");
        let edited_rows = dir.path().join("edited.jsonl");
        let base_summary = dir.path().join("base.summary.json");
        let edited_summary = dir.path().join("edited.summary.json");
        let receipts_file = dir.path().join("receipts.json");
        let ids = ["p1", "p2"];
        write_rows(&base_rows, &ids, "base", false);
        write_rows(&edited_rows, &ids, "edited", true);
        write_summary(&base_summary, &ids, "base", false);
        write_summary(&edited_summary, &ids, "edited", true);
        receipt_chain(&receipts_file, &dir.path().join("unused"));
        let env = dir.path().join("gate.env.json");
        let receipt = dir.path().join("gate.receipt.json");
        let inputs = BTreeMap::from([
            ("base_rows".to_string(), base_rows),
            ("base_summary".to_string(), base_summary),
            ("edited_rows".to_string(), edited_rows.clone()),
            ("edited_summary".to_string(), edited_summary),
            ("receipts".to_string(), receipts_file),
        ]);
        Fixture {
            _dir: dir,
            request: GateRequest {
                gate: GateKind::Dme3,
                inputs,
                gates_dir: gates_dir(),
                env_out: env.clone(),
                receipt_out: receipt.clone(),
            },
            edited_rows,
            receipt,
            env,
        }
    }

    #[test]
    fn runs_measurement_and_gate_and_verifies_the_receipt() {
        let fx = fixture("gate-runner-ok");
        let result = run(&fx.request).expect("gate runs");
        assert!(result.is_array(), "DME-3 returns a verdict/list: {result}");
        let verified = verify(&fx.receipt).expect("receipt verifies");
        assert_eq!(verified["verification"], "verified");
        assert_eq!(verified["result"], result);
    }

    #[test]
    fn a_hand_edited_env_is_refused() {
        let fx = fixture("gate-runner-env-tamper");
        run(&fx.request).expect("gate runs");
        let mut env: Value =
            serde_json::from_str(&std::fs::read_to_string(&fx.env).unwrap()).unwrap();
        env["in"]["base"]["counts"]["correct_complete"] = json!(999);
        std::fs::write(&fx.env, serde_json::to_vec(&env).unwrap()).unwrap();
        let error = verify(&fx.receipt)
            .expect_err("a hand-edited env must fail")
            .to_string();
        assert!(error.contains("hand-edited"), "{error}");
    }

    #[test]
    fn changed_or_wrong_rows_are_refused() {
        let fx = fixture("gate-runner-rows-tamper");
        run(&fx.request).expect("gate runs");
        // Change the rows after the receipt: the input binding fails.
        write_rows(&fx.edited_rows, &["p1", "p2"], "edited", false);
        let error = verify(&fx.receipt)
            .expect_err("changed rows must fail")
            .to_string();
        assert!(error.contains("changed after the receipt"), "{error}");

        // A wrong rows file whose summary belongs to another run must not
        // produce a verdict, even before the receipt exists.
        let other = fixture("gate-runner-wrong-rows");
        write_summary(
            other.request.inputs.get("edited_summary").unwrap(),
            &["p1", "p2"],
            "different-model",
            true,
        );
        let error = run(&other.request).expect("the runner returns a gate refusal");
        assert!(
            error
                .to_string()
                .contains("rows-disagree-with-harness-summary"),
            "{error}"
        );
    }

    #[test]
    fn an_unknown_input_role_is_refused() {
        let fx = fixture("gate-runner-unknown-role");
        let mut request = fx.request;
        request
            .inputs
            .insert("typo_rows".to_string(), fx.edited_rows);
        let error = run(&request)
            .expect_err("an unused input role must not silently pass")
            .to_string();
        assert!(error.contains("does not accept input role"), "{error}");
    }

    #[test]
    fn unresolved_applied_mode_is_measured_and_blocks_the_gate() {
        // A mode-aware row (requested/evidence present) must carry a
        // boolean applied mode. Explicit unresolved, missing, null and
        // non-boolean values all fail closed; legacy archived rows with
        // neither requested nor evidence remain admissible.
        for (name, replacement) in [
            ("explicit", "\"enable_thinking_applied\":\"unresolved\""),
            ("missing", ""),
            ("null", "\"enable_thinking_applied\":null"),
            ("non-boolean", "\"enable_thinking_applied\":1"),
        ] {
            let dir = TempDir::new(&format!("gate-runner-mode-{name}"));
            let rows = dir.path().join("rows.jsonl");
            let summary = dir.path().join("summary.json");
            let card = dir.path().join("card.md");
            let env = dir.path().join("env.json");
            let receipt = dir.path().join("receipt.json");
            write_rows(&rows, &["p1", "p2"], "base", true);
            let body = std::fs::read_to_string(&rows).unwrap();
            let body = if name == "missing" {
                body.replace(",\"enable_thinking_applied\":false", "")
            } else {
                body.replace("\"enable_thinking_applied\":false", replacement)
            };
            std::fs::write(&rows, body).unwrap();
            write_summary(&summary, &["p1", "p2"], "base", true);
            std::fs::write(&card, "temperature=0.0").unwrap();
            let request = GateRequest {
                gate: GateKind::Dme0,
                inputs: BTreeMap::from([
                    ("rows".to_string(), rows),
                    ("summary".to_string(), summary),
                    ("card".to_string(), card),
                ]),
                gates_dir: gates_dir(),
                env_out: env,
                receipt_out: receipt,
            };
            let result = run(&request).expect("gate runs");
            assert_eq!(
                result,
                json!("mode-unresolved-blocks-mode-sensitive-comparison"),
                "case {name}"
            );
        }
    }

    #[test]
    fn stalled_jq_times_out_with_typed_error() {
        let started = std::time::Instant::now();
        let result = run_jq_with(
            "sleep",
            &["30".to_string()],
            std::time::Duration::from_millis(100),
        );
        let error = result.expect_err("stalled child must time out");
        assert!(
            matches!(error, JqError::Timeout { ref program, .. } if program == "sleep"),
            "{error:?}"
        );
        let message = format!("{error:#}");
        assert!(message.contains("timed out"), "{message}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "timeout did not fire promptly: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn nonzero_jq_is_a_typed_failure() {
        let error = run_jq_with("false", &[], std::time::Duration::from_secs(5))
            .expect_err("non-zero child must fail");
        assert!(
            matches!(error, JqError::Failed { ref program, .. } if program == "false"),
            "{error:?}"
        );
    }

    #[test]
    fn fast_jq_returns_stdout() {
        let output = run_jq_with(
            "printf",
            &["hi".to_string()],
            std::time::Duration::from_secs(5),
        )
        .expect("fast child succeeds");
        assert_eq!(output, b"hi");
    }

    #[test]
    fn dme_1s_form_is_the_skills_inline_form() {
        let form = std::fs::read_to_string(gates_dir().join("dme-1s.lisp")).unwrap();
        let skill = std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../.agents/skills/direct-model-edit/SKILL.md"),
        )
        .unwrap();
        let inline = skill
            .lines()
            .filter_map(|line| line.trim_start().strip_prefix("- form: `"))
            .filter_map(|rest| rest.trim_end().strip_suffix('`'))
            .find(|form| form.contains("skill-unlock-route"))
            .expect("the skill's inline DME-1S form");
        assert_eq!(form.trim(), inline);
    }
}
