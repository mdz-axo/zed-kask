//! The measurement leg: run N problems under a config against a
//! llama.cpp server the operator runs (`serving`), with per-row
//! sampling-parity verification; the rows follow the archived JSONL
//! schema (comparability by contract).
//!
//! The DME gates (DME-0 config gate, DME-1 route, DME-2 budget, DME-3
//! attribution, DME-4 convergence) stay OUTSIDE this crate: they run in
//! `lisp_eval` at decision time over these receipts — the instrument
//! measures, the gates decide.

use crate::config::{ConformanceArm, RunConfig};
use crate::problems::ProblemSet;
use crate::receipt::{self, Counts, RunRow, StageSummary};
use crate::serving::{CompletionRequest, LoraAdapterRef, Serving};
use crate::{gguf, gguf_writer};
use anyhow::{Context, Result, bail};
use std::io::{BufRead as _, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const HARNESS: &str = concat!("dme-harness-rust/", env!("CARGO_PKG_VERSION"));

/// The archived instrument's math-prompt standard (vendor card, Best
/// Practices item 3).
pub const PROMPT_SUFFIX: &str =
    "\n\nPlease reason step by step, and put your final answer within \\boxed{}.";

/// Prompt headroom above the generation cap: the server's slot context
/// must hold the cap plus this many prompt tokens, so a row that stops
/// early stopped on its own and `hit_limit` means the cap was reached.
pub const PROMPT_HEADROOM_TOKENS: u32 = 4096;

pub struct ProbeArgs {
    /// The GGUF the server loaded — parsed for dtype/params and hashed
    /// for the rows; the connect step refuses a server serving another
    /// file.
    pub gguf: PathBuf,
    /// The running llama.cpp server's base URL.
    pub endpoint: String,
    pub config: PathBuf,
    pub problems: PathBuf,
    pub out_jsonl: PathBuf,
    pub out_summary: Option<PathBuf>,
    pub start: usize,
    pub count: usize,
    pub cap: u32,
    pub seed_base: u64,
    pub budget_secs: u64,
    /// Opt into appending to an existing non-empty `out_jsonl` file.
    /// By default (`false`), `probe` refuses a non-empty output file so a
    /// relaunched leg cannot silently mix receipts across server sessions.
    pub append: bool,
    /// Optional LoRA adapter GGUF already loaded by the server. When set,
    /// the probe resolves its server id by path and binds id, per-request
    /// scale, and the adapter file's SHA-256 into every row.
    pub lora_adapter: Option<PathBuf>,
    /// Per-request adapter scale. `0` is the sham; the server's global
    /// scale is not used.
    pub lora_scale: f32,
    /// Optional composition manifest (from `dme-harness compose`). When
    /// set, every member is resolved to its server id and applied in one
    /// request; the manifest's composite binding is the row's model
    /// identity.
    pub lora_composition: Option<PathBuf>,
}

/// Refuse a non-empty `--out` JSONL path unless `append` is explicitly set.
///
/// Missing files and existing 0-byte files are accepted so a fresh launch or
/// a retry after an early failure succeeds without extra flags.
pub fn check_rows_output(path: &Path, append: bool) -> Result<()> {
    if append {
        return Ok(());
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > 0 => bail!(
            "refusing to write to non-empty --out file {} ({} bytes); \
             rotate or remove the partial file before relaunching, or pass --append \
             to opt into appending",
            path.display(),
            meta.len()
        ),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("inspect rows file {}", path.display())),
    }
}

/// Open the probe's `--out` JSONL file, enforcing the non-empty guard unless
/// `append` is explicitly enabled.
pub fn open_rows_file(path: &Path, append: bool) -> Result<std::fs::File> {
    check_rows_output(path, append)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("open rows file {}", path.display()))?;
    if !append {
        let len = file
            .metadata()
            .with_context(|| format!("inspect opened rows file {}", path.display()))?
            .len();
        if len > 0 {
            bail!(
                "refusing to write to non-empty --out file {} ({len} bytes); \
                 rotate or remove the partial file before relaunching, or pass --append \
                 to opt into appending",
                path.display()
            );
        }
    }
    Ok(file)
}

pub fn run(args: ProbeArgs) -> Result<()> {
    check_rows_output(&args.out_jsonl, args.append)?;
    let cfg = RunConfig::load(&args.config)?;
    let config_sha256 = gguf_writer::sha256_file(&args.config)?;
    let config_file: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&args.config)?)?;
    let set = ProblemSet::load(&args.problems, args.seed_base)?;

    // The artifact receipts — parse for dtype/params, hash for
    // provenance.
    let artifact = args.gguf.as_path();
    let meta = gguf::parse_file(artifact)
        .with_context(|| format!("parse the GGUF {}", artifact.display()))?;
    let gguf_sha256 = gguf_writer::sha256_file(artifact)?;
    let model_name = artifact
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| artifact.display().to_string());
    let dtype = gguf::type_name(meta.dominant_type()).to_string();

    // The route: the operator's running server, bound to the artifact.
    let serving = Serving::connect(&args.endpoint, artifact)
        .with_context(|| "connect to the llama.cpp server")?;
    // Optional adapter binding: resolve the server's id by the path it
    // loaded, and hash the file the rows will name. No adapter means no
    // lookup and no adapter keys on the rows.
    let mut lora_file_sha256: Option<String> = None;
    let lora = if let Some(manifest_path) = &args.lora_composition {
        let raw = std::fs::read_to_string(manifest_path)
            .with_context(|| format!("read composition manifest {}", manifest_path.display()))?;
        let manifest: serde_json::Value =
            serde_json::from_str(&raw).context("parse composition manifest")?;
        let members = manifest["members"]
            .as_array()
            .context("the composition manifest carries members")?;
        let mut adapters = Vec::with_capacity(members.len());
        for member in members {
            let path = member["path"]
                .as_str()
                .context("a composition member carries path")?;
            let scale = member["scale"]
                .as_f64()
                .context("a composition member carries scale")? as f32;
            let id = serving.lora_adapter_id(Path::new(path))?;
            adapters.push(LoraAdapterRef { id, scale });
        }
        let binding = manifest["output_sha256"]
            .as_str()
            .context("the composition manifest carries output_sha256")?
            .to_string();
        eprintln!(
            "probe: composition {} members={} binding={binding}",
            manifest_path.display(),
            adapters.len()
        );
        // A composition has no single adapter file; its composite binding
        // is the row's adapter identity.
        lora_file_sha256 = Some(binding.clone());
        Some((adapters, binding))
    } else {
        match &args.lora_adapter {
            Some(path) => {
                let sha256 = gguf_writer::sha256_file(path)?;
                let id = serving.lora_adapter_id(path)?;
                let binding =
                    crate::lora::binding_sha256(&gguf_sha256, std::slice::from_ref(&sha256));
                lora_file_sha256 = Some(sha256.clone());
                eprintln!(
                    "probe: lora adapter {} id={id} scale={} sha256={sha256}",
                    path.display(),
                    args.lora_scale
                );
                Some((
                    vec![LoraAdapterRef {
                        id,
                        scale: args.lora_scale,
                    }],
                    binding,
                ))
            }
            None => None,
        }
    };
    let lora_adapters = lora.as_ref().map(|binding| binding.0.clone());
    let lora_binding = lora.as_ref().map(|binding| binding.1.clone());
    // Runtime-verification path binding: a single adapter's own path. The
    // composition manifest is the path-level evidence for multi-adapter runs.
    let lora_adapter_path = args
        .lora_adapter
        .as_ref()
        .map(|path| path.display().to_string());
    let n_ctx = serving.n_ctx;
    let required = args
        .cap
        .checked_add(PROMPT_HEADROOM_TOKENS)
        .context("cap + prompt headroom overflows u32")?;
    anyhow::ensure!(
        args.lora_scale.is_finite(),
        "lora_scale must be finite (got {})",
        args.lora_scale
    );
    if n_ctx < required {
        bail!(
            "the server's slot context is {n_ctx} tokens; the probe needs at \
             least {required} (cap {} + {PROMPT_HEADROOM_TOKENS} prompt \
             headroom) — restart it with `-c {required}` (and `-np 1`, since \
             the context is divided across slots)",
            args.cap
        );
    }
    eprintln!(
        "probe: cfg={} model={} ({} params, {}) engine=[{}] endpoint={} n_ctx={n_ctx}",
        cfg.name,
        serving.model_id,
        meta.param_count,
        dtype,
        serving.engine_version,
        serving.endpoint
    );

    let t_start = Instant::now();
    let mut out = std::io::BufWriter::new(open_rows_file(&args.out_jsonl, args.append)?);
    let mut first_ids: Vec<String> = Vec::new();
    let mut n_ok = 0u32;
    let mut budget_stopped = false;
    for i in 0..args.count {
        if t_start.elapsed().as_secs() > args.budget_secs {
            eprintln!(
                "[budget] stop before problem {} (elapsed {}s > budget {}s)",
                i,
                t_start.elapsed().as_secs(),
                args.budget_secs
            );
            budget_stopped = true;
            break;
        }
        let row_idx = args.start + i;
        let problem = set.at_row(row_idx);
        let problem_id = set.problem_id(row_idx);
        if first_ids.len() < 5 {
            first_ids.push(problem_id.clone());
        }
        let seed = args.seed_base + args.start as u64 + i as u64;
        let row = probe_row(
            &serving,
            &cfg,
            &problem_id,
            &problem.question,
            &problem.gold(),
            &RunFacts {
                cap: args.cap,
                seed,
                n_ctx,
                model: model_name.clone(),
                dtype: dtype.clone(),
                gguf_sha256: gguf_sha256.clone(),
                param_count: meta.param_count,
                engine_version: serving.engine_version.clone(),
                config_file: config_file.clone(),
                lora_adapters: lora_adapters.clone(),
                lora_adapter_id: lora_adapters
                    .as_ref()
                    .and_then(|adapters| adapters.first())
                    .map(|adapter| adapter.id),
                lora_adapter_scale: lora_adapters
                    .as_ref()
                    .and_then(|adapters| adapters.first())
                    .map(|adapter| adapter.scale),
                lora_adapter_sha256: lora_file_sha256.clone(),
                model_binding_sha256: lora_binding.clone(),
                lora_adapter_path: lora_adapter_path.clone(),
                config_sha256: config_sha256.clone(),
                conformance_arm: cfg.conformance_arm,
            },
        )
        .with_context(|| format!("probe {problem_id}"))?;
        eprintln!(
            "[{}/{}] {} seed={seed} label={} new_tokens={} tok/s={:.1}",
            i + 1,
            args.count,
            row.problem_id,
            row.label,
            row.new_tokens,
            row.tok_per_sec
        );
        serde_json::to_writer(&mut out, &row)?;
        out.write_all(b"\n")?;
        out.flush()?;
        n_ok += 1;
    }

    // The summary population is the whole rows file, not just the rows this
    // invocation appended: dme-measure.jq's `summary_agrees` compares `n`
    // and the class counts against every row in the file, so counts and
    // means must cover that same population (F105).
    let (n, counts, mean_wall, mean_tps) = summarize_row_population(&args.out_jsonl)?;
    let summary = StageSummary {
        ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        config: cfg.name,
        n,
        counts,
        cap: args.cap,
        mean_wall_secs: receipt::r1(mean_wall),
        mean_tok_per_sec: receipt::r2(mean_tps),
        gguf: model_name,
        gguf_sha256,
        dtype,
        elapsed_secs: receipt::r1(t_start.elapsed().as_secs_f64()),
        harness: HARNESS.into(),
        model_id: serving.model_id.clone(),
        engine_version: serving.engine_version.clone(),
        endpoint: serving.endpoint,
        budget_secs: args.budget_secs,
        first_problem_ids: first_ids,
    };
    let json = serde_json::to_string_pretty(&summary)?;
    if let Some(path) = &args.out_summary {
        let same_path = std::fs::canonicalize(path)
            .ok()
            .zip(std::fs::canonicalize(&args.out_jsonl).ok())
            .is_some_and(|(a, b)| a == b)
            || path == &args.out_jsonl;
        anyhow::ensure!(
            !same_path,
            "refusing to overwrite probe rows at {} with --summary",
            path.display()
        );
        std::fs::write(path, &json)?;
    }
    eprintln!("summary: {json}");
    if budget_stopped {
        eprintln!(
            "[budget] the leg stopped at {n_ok}/{} rows — a transitional record, never resumed as-is",
            args.count
        );
    }
    Ok(())
}

/// Everything a row needs from the server + artifact, computed once.
struct RunFacts {
    cap: u32,
    seed: u64,
    n_ctx: u32,
    model: String,
    dtype: String,
    gguf_sha256: String,
    param_count: u64,
    engine_version: String,
    config_file: serde_json::Value,
    lora_adapters: Option<Vec<LoraAdapterRef>>,
    lora_adapter_id: Option<u32>,
    lora_adapter_scale: Option<f32>,
    lora_adapter_sha256: Option<String>,
    model_binding_sha256: Option<String>,
    lora_adapter_path: Option<String>,
    config_sha256: String,
    conformance_arm: Option<ConformanceArm>,
}

/// Running row aggregates: the one accumulation rule shared by the summary
/// population and the `summary` subcommand.
#[derive(Default)]
struct RowAggregates {
    n: u32,
    counts: Counts,
    wall_sum: f64,
    tps_sum: f64,
}

impl RowAggregates {
    fn observe(&mut self, v: &serde_json::Value) {
        self.n += 1;
        self.wall_sum += v["wall_secs"].as_f64().unwrap_or(0.0);
        self.tps_sum += v["tok_per_sec"].as_f64().unwrap_or(0.0);
        match v["label"].as_str().unwrap_or("") {
            "correct_complete" => self.counts.correct_complete += 1,
            "wrong_complete" => self.counts.wrong_complete += 1,
            "hit_limit" => self.counts.hit_limit += 1,
            _ => {}
        }
    }

    fn means(&self) -> (f64, f64) {
        if self.n > 0 {
            (
                self.wall_sum / f64::from(self.n),
                self.tps_sum / f64::from(self.n),
            )
        } else {
            (0.0, 0.0)
        }
    }
}

/// Aggregate the summary population of a rows file: `n`, the class
/// counts, and the wall/throughput means all cover every non-empty row.
fn summarize_row_population(path: &Path) -> Result<(u32, Counts, f64, f64)> {
    let mut aggregates = RowAggregates::default();
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&line)?;
        aggregates.observe(&v);
    }
    let (mean_wall, mean_tps) = aggregates.means();
    Ok((aggregates.n, aggregates.counts, mean_wall, mean_tps))
}

/// One probe row: render, complete (parity-verified), classify, receipt.
fn probe_row(
    serving: &Serving,
    cfg: &RunConfig,
    problem_id: &str,
    question: &str,
    gold: &str,
    facts: &RunFacts,
) -> Result<RunRow> {
    let suffix = cfg.prompt_suffix.as_deref().unwrap_or(PROMPT_SUFFIX);
    let prefix = cfg.prompt_prefix.as_deref().unwrap_or("");
    let user_msg = format!("{prefix}{question}{suffix}");
    let observed = serving.render_prompt_observed(&user_msg, cfg.enable_thinking)?;
    let prompt_sha256 = hkask_types::hashing::sha256_bytes(observed.prompt.as_bytes());
    let token_ids = serving.tokenize(&observed.prompt, true)?;
    let rendered_prompt_tokens =
        u32::try_from(token_ids.len()).context("rendered prompt token count fits u32")?;
    let token_ids_sha256 = receipt::token_ids_sha256(&token_ids);

    let request = CompletionRequest {
        prompt: observed.prompt.clone(),
        n_predict: facts.cap,
        temperature: f64::from(cfg.temperature),
        top_p: f64::from(cfg.top_p),
        top_k: cfg.top_k,
        min_p: f64::from(cfg.min_p),
        presence_penalty: f64::from(cfg.presence_penalty),
        repeat_penalty: f64::from(cfg.repetition_penalty),
        seed: u32::try_from(facts.seed)
            .with_context(|| format!("seed {} exceeds llama.cpp's u32 seed range", facts.seed))?,
        // The card semantics: the presence-penalty window is the whole
        // context — pinned on the request, echoed by the server,
        // verified per row.
        repeat_last_n: i32::try_from(facts.n_ctx)
            .with_context(|| format!("n_ctx {} exceeds i32 range", facts.n_ctx))?,
        // A scale-0 member is a sham: omit it from the request so the
        // server leaves the adapter unapplied. Sending an explicit
        // scale-0 entry is NOT a no-op on llama.cpp b12977 — it changed
        // answers in the 2026-12-16 composition probe — while an
        // unspecified adapter defaults to unapplied.
        lora: facts.lora_adapters.as_ref().and_then(|adapters| {
            let active: Vec<LoraAdapterRef> = adapters
                .iter()
                .filter(|adapter| adapter.scale != 0.0)
                .cloned()
                .collect();
            if active.is_empty() {
                None
            } else {
                Some(active)
            }
        }),
    };
    let t0 = Instant::now();
    let response = serving.complete(&request)?;
    let wall = t0.elapsed().as_secs_f64();

    let (extracted, via) = receipt::extract_answer(&response.content);
    let hit_limit = response.tokens_predicted >= facts.cap as u64;
    let correct = !hit_limit
        && extracted
            .as_deref()
            .is_some_and(|e| receipt::numeric_grade(e, gold));
    let label = if hit_limit {
        "hit_limit"
    } else if correct {
        "correct_complete"
    } else {
        "wrong_complete"
    };

    Ok(RunRow {
        ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        dropped_gen_kwargs: vec![],
        config: cfg.name.clone(),
        problem_id: problem_id.to_string(),
        source: "gsm8k-train".into(),
        gold: gold.to_string(),
        kind: "numeric".into(),
        prompt_tokens: response.tokens_evaluated as u32,
        new_tokens: response.tokens_predicted as u32,
        wall_secs: receipt::r2(wall),
        tok_per_sec: if wall > 0.0 {
            receipt::r2(response.tokens_predicted as f64 / wall)
        } else {
            0.0
        },
        hit_limit,
        extracted,
        extraction_via: via,
        correct,
        label: label.into(),
        tail_distinct_ratio: receipt::tail_distinct_ratio(&response.content, 256),
        cap: facts.cap,
        seed: facts.seed,
        enable_thinking_requested: cfg.enable_thinking,
        enable_thinking_applied: observed.applied,
        enable_thinking_evidence: observed.evidence,
        presence_penalty_applied: f64::from(cfg.presence_penalty),
        model: facts.model.clone(),
        dtype: facts.dtype.clone(),
        // Placement and threading belong to the server the operator
        // started; the harness cannot observe them, so the archived keys
        // say so rather than carry a guess.
        device: "server".into(),
        threads: 0,
        kernelize: false,
        param_count: facts.param_count,
        config_file: facts.config_file.clone(),
        harness: HARNESS.into(),
        backend: format!("llama.cpp ({})", facts.engine_version),
        gguf_sha256: facts.gguf_sha256.clone(),
        penalty_last_n: facts.n_ctx as i32,
        n_ctx: facts.n_ctx,
        engine_version: facts.engine_version.clone(),
        server_generation_settings: response.generation_settings.clone(),
        lora_adapter_id: facts.lora_adapter_id,
        lora_adapter_scale: facts.lora_adapter_scale,
        lora_adapter_sha256: facts.lora_adapter_sha256.clone(),
        model_binding_sha256: facts.model_binding_sha256.clone(),
        lora_adapter_path: facts.lora_adapter_path.clone(),
        rendered_prompt: Some(observed.prompt),
        rendered_prompt_sha256: Some(prompt_sha256),
        rendered_prompt_tokens: Some(rendered_prompt_tokens),
        rendered_prompt_token_ids: Some(token_ids),
        rendered_prompt_token_ids_sha256: Some(token_ids_sha256),
        config_sha256: Some(facts.config_sha256.clone()),
        conformance_arm: facts.conformance_arm,
    })
}

/// Summarize an existing JSONL (the `summary` subcommand) — recompute
/// counts/means from rows; the route receipts carry what the rows
/// carry (engine_version; the endpoint is not a row key and stays
/// empty).
pub fn summarize(rows: &Path, out: Option<&Path>) -> Result<()> {
    let mut aggregates = RowAggregates::default();
    let mut cap = 0;
    let mut config = String::new();
    let mut first: Option<serde_json::Value> = None;
    let mut first_ids: Vec<String> = Vec::new();
    for line in std::io::BufReader::new(std::fs::File::open(rows)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&line)?;
        if first.is_none() {
            first = Some(v.clone());
            cap = v["cap"].as_u64().unwrap_or(0) as u32;
            config = v["config"].as_str().unwrap_or("").to_string();
        }
        if first_ids.len() < 5
            && let Some(id) = v["problem_id"].as_str()
        {
            first_ids.push(id.to_string());
        }
        aggregates.observe(&v);
    }
    let (mean_wall, mean_tps) = aggregates.means();
    let n = aggregates.n;
    let counts = aggregates.counts;
    let f = first.unwrap_or_default();
    let summary = StageSummary {
        ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0),
        config,
        n,
        counts,
        cap,
        mean_wall_secs: receipt::r1(mean_wall),
        mean_tok_per_sec: receipt::r2(mean_tps),
        gguf: f["model"].as_str().unwrap_or("").to_string(),
        gguf_sha256: f["gguf_sha256"].as_str().unwrap_or("").to_string(),
        dtype: f["dtype"].as_str().unwrap_or("").to_string(),
        elapsed_secs: 0.0,
        harness: HARNESS.into(),
        model_id: f
            .get("model_id")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string(),
        engine_version: f["engine_version"].as_str().unwrap_or("").to_string(),
        endpoint: String::new(),
        budget_secs: 0,
        first_problem_ids: first_ids,
    };
    let json = serde_json::to_string_pretty(&summary)?;
    if let Some(path) = out {
        std::fs::write(path, &json)?;
    }
    println!("{json}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    fn row(label: &str, wall_secs: f64, tok_per_sec: f64) -> String {
        serde_json::json!({
            "label": label,
            "wall_secs": wall_secs,
            "tok_per_sec": tok_per_sec,
        })
        .to_string()
    }

    /// F105: after an append, `n`, the class counts, and the means must all
    /// describe the whole file. Equal-timing appended rows leave the means
    /// unchanged while the counts grow to the full population.
    #[test]
    fn append_summary_counts_and_means_cover_the_same_population() {
        let tmp = TempDir::new("probe-summary-population");
        let path = tmp.path().join("rows.jsonl");
        let mut initial = String::new();
        for _ in 0..8 {
            initial.push_str(&row("correct_complete", 2.0, 10.0));
            initial.push('\n');
        }
        std::fs::write(&path, &initial).unwrap();

        let (n, counts, mean_wall, mean_tps) = summarize_row_population(&path).unwrap();
        assert_eq!(n, 8);
        assert_eq!(counts.correct_complete, 8);
        assert_eq!(counts.wrong_complete, 0);
        assert_eq!(counts.hit_limit, 0);

        let mut appended = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        for _ in 0..8 {
            writeln!(appended, "{}", row("wrong_complete", 2.0, 10.0)).unwrap();
        }
        drop(appended);

        let (n, counts, appended_wall, appended_tps) = summarize_row_population(&path).unwrap();
        assert_eq!(n, 16, "n must cover the whole file");
        assert_eq!(counts.correct_complete, 8);
        assert_eq!(counts.wrong_complete, 8);
        assert_eq!(counts.hit_limit, 0);
        assert_eq!(
            counts.correct_complete + counts.wrong_complete + counts.hit_limit,
            n,
            "counts and n must cover the same population"
        );
        assert_eq!(mean_wall, appended_wall, "equal timings keep the mean");
        assert_eq!(mean_tps, appended_tps, "equal timings keep the mean");
    }
}
