//! dme-capture — the activation-capture producer for the direct-model-edit
//! harness.
//!
//! This is a separate binary because the library keeps
//! `#![forbid(unsafe_code)]`. The unsafe surface is the llama.cpp
//! `cb_eval` callback in `llama_context_params`; the safe high-level
//! `llama-cpp-2` wrapper does not expose it.
//!
//! It writes the exact contract `contrast` and `convert` already consume:
//! `manifest.jsonl` plus per-site little-endian f32 files named
//! `{problem_id}.{phase}.{step}.{site}-{layer}.f32`. A capture is an
//! observation, not an efficacy result. The prompt file must contain the
//! already-rendered prompt that matches the probe's chat template.
//!
//! Build: `cargo build -p dme-harness --features capture --bin dme-capture`

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::{CStr, CString};
use std::io::Write;
use std::os::raw::{c_char, c_void};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use dme_harness::config::RunConfig;
use dme_harness::gguf_writer::{self, bf16_to_f32, f16_to_f32};
use llama_cpp_sys_2::*;

#[derive(Debug, Deserialize)]
struct PromptRow {
    problem_id: String,
    /// Fully rendered prompt (the probe's `/apply-template` output).
    prompt: String,
    /// The probe row's sampling seed. Required: a capture that silently
    /// derives a different seed is a different trajectory, not evidence
    /// for the probe row it claims to reproduce.
    seed: u64,
    /// The probe row's generation cap (`cap` in archived probe rows).
    #[serde(alias = "cap")]
    n_predict: u32,
}

#[derive(Debug, Serialize)]
struct ManifestRow {
    problem_id: String,
    site: String,
    layer: u32,
    rows: usize,
    row_elements: usize,
    file: String,
    ts: f64,
    harness: String,
    model_sha256: String,
    prompt_sha256: String,
    seed: u64,
    n_predict: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct CaptureKey {
    problem_id: String,
    phase: String,
    step: u32,
    site: String,
    layer: u32,
}

#[derive(Debug)]
struct PendingCapture {
    site: String,
    layer: u32,
    row_elements: usize,
    rows: usize,
    values: Vec<f32>,
}

struct CaptureState {
    out_dir: PathBuf,
    model_sha256: String,
    harness: String,
    ts: f64,
    problem_id: String,
    prompt_sha256: String,
    seed: u64,
    n_predict: u32,
    phase: &'static str,
    step: u32,
    sites: Vec<String>,
    layers: BTreeSet<u32>,
    /// Duplicate-graph-node detector, cleared once per `llama_decode` call.
    /// A node repeated across ubatches within one call is accepted; a node
    /// repeated inside one call is ambiguous and refused.
    seen: HashSet<CaptureKey>,
    /// Captures accumulate across the ubatches/chunks of a decode call and
    /// are flushed only after every callback succeeded.
    pending: BTreeMap<CaptureKey, PendingCapture>,
    manifest: Vec<ManifestRow>,
    errors: Vec<String>,
}

impl CaptureState {
    fn new(
        out_dir: PathBuf,
        model_sha256: String,
        harness: String,
        ts: f64,
        sites: Vec<String>,
        layers: BTreeSet<u32>,
    ) -> Self {
        Self {
            out_dir,
            model_sha256,
            harness,
            ts,
            problem_id: String::new(),
            prompt_sha256: String::new(),
            seed: 0,
            n_predict: 0,
            phase: "prompt",
            step: 0,
            sites,
            layers,
            seen: HashSet::new(),
            pending: BTreeMap::new(),
            manifest: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn fail(&mut self, message: impl Into<String>) {
        self.errors.push(message.into());
    }

    fn begin_decode(&mut self, phase: &'static str, step: u32) {
        self.phase = phase;
        self.step = step;
        self.seen.clear();
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            return it.next().cloned();
        }
    }
    None
}

fn arg_or(args: &[String], name: &str, default: &str) -> String {
    arg(args, name).unwrap_or_else(|| default.to_string())
}

fn valid_problem_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && !id.starts_with('.')
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Site names become filename components and graph-name prefixes; keep them
/// inside the output directory and unambiguous against `-<layer>`.
fn valid_site(site: &str) -> bool {
    !site.is_empty()
        && site.len() <= 128
        && site
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

fn capture_file_name(problem_id: &str, phase: &str, step: u32, site: &str, layer: u32) -> String {
    format!("{problem_id}.{phase}.{step}.{site}-{layer}.f32")
}

fn load_prompts(path: &Path) -> Result<Vec<PromptRow>> {
    let prompts_raw = std::fs::read_to_string(path)
        .with_context(|| format!("read prompts {}", path.display()))?;
    let mut prompts = Vec::new();
    let mut ids = BTreeSet::new();
    for (i, line) in prompts_raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: PromptRow = serde_json::from_str(line)
            .with_context(|| format!("{} line {}: invalid prompt row", path.display(), i + 1))?;
        anyhow::ensure!(
            valid_problem_id(&row.problem_id),
            "{} line {}: invalid problem_id {:?}",
            path.display(),
            i + 1,
            row.problem_id
        );
        anyhow::ensure!(
            ids.insert(row.problem_id.clone()),
            "{} line {}: duplicate problem_id {:?} — capture files would overwrite each other",
            path.display(),
            i + 1,
            row.problem_id
        );
        anyhow::ensure!(
            !row.prompt.is_empty(),
            "{} line {}: empty rendered prompt",
            path.display(),
            i + 1
        );
        anyhow::ensure!(
            row.n_predict > 0,
            "{} line {}: n_predict must be > 0 for a trajectory capture",
            path.display(),
            i + 1
        );
        anyhow::ensure!(
            u32::try_from(row.seed).is_ok(),
            "{} line {}: seed {} exceeds llama.cpp's u32 seed",
            path.display(),
            i + 1,
            row.seed
        );
        prompts.push(row);
    }
    anyhow::ensure!(!prompts.is_empty(), "prompt file is empty");
    Ok(prompts)
}

fn sha256_text(text: &str) -> String {
    hkask_types::hashing::sha256_bytes(text.as_bytes())
}

fn matched_site_layer(
    name: &str,
    sites: &[String],
    layers: &BTreeSet<u32>,
) -> Option<(String, u32)> {
    // Graph names are the callback tag plus `-<layer>`; tolerate a
    // trailing view annotation without guessing a different tensor.
    let base = name.split(" (").next().unwrap_or(name);
    for site in sites {
        let Some(rest) = base.strip_prefix(&format!("{site}-")) else {
            continue;
        };
        let Ok(layer) = rest.parse::<u32>() else {
            continue;
        };
        if layers.contains(&layer) {
            return Some((site.clone(), layer));
        }
    }
    None
}

fn tensor_name(t: &ggml_tensor) -> String {
    // Bound the read to the fixed array: a future producer that leaves the
    // name unterminated must not turn this into an out-of-bounds CStr scan.
    let bytes = unsafe { std::slice::from_raw_parts(t.name.as_ptr().cast::<u8>(), t.name.len()) };
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn capture_tensor(state: &mut CaptureState, t: *mut ggml_tensor) {
    if t.is_null() {
        state.fail("cb_eval received a null tensor");
        return;
    }
    let name = tensor_name(unsafe { &*t });
    let Some((site, layer)) = matched_site_layer(&name, &state.sites, &state.layers) else {
        return;
    };
    let key = CaptureKey {
        problem_id: state.problem_id.clone(),
        phase: state.phase.to_string(),
        step: state.step,
        site: site.clone(),
        layer,
    };
    if !state.seen.insert(key.clone()) {
        state.fail(format!(
            "ambiguous capture: {site}-{layer} appeared more than once at {} phase step {} for {}",
            state.phase, state.step, state.problem_id
        ));
        return;
    }

    // SAFETY: `t` is the live tensor supplied by the scheduler callback.
    let tensor = unsafe { &*t };
    if !unsafe { ggml_is_contiguous(t) } {
        state.fail(format!(
            "tensor {name} is not contiguous; refusing a strided capture"
        ));
        return;
    }
    let width = usize::try_from(tensor.ne[0]).unwrap_or(0);
    let rows = tensor.ne[1..]
        .iter()
        .try_fold(1usize, |acc, n| usize::try_from(*n).ok().map(|n| acc * n))
        .unwrap_or(0);
    if width == 0 || rows == 0 {
        state.fail(format!("tensor {name} has zero width or rows"));
        return;
    }
    let ty = tensor.type_;
    let elem_size = match ty {
        GGML_TYPE_F32 => 4usize,
        GGML_TYPE_F16 | GGML_TYPE_BF16 => 2usize,
        other => {
            state.fail(format!(
                "tensor {name} has unsupported ggml type {other}; expected F32/F16/BF16"
            ));
            return;
        }
    };
    let nbytes = unsafe { ggml_nbytes(t) };
    if nbytes != width * rows * elem_size {
        state.fail(format!(
            "tensor {name} byte count {nbytes} != {rows}x{width} elements of {elem_size} bytes"
        ));
        return;
    }
    let mut raw = vec![0u8; nbytes];
    // SAFETY: raw is sized to the tensor's exact byte count; the scheduler
    // has materialized this tensor because the ask=true callback accepted it.
    unsafe { ggml_backend_tensor_get(t, raw.as_mut_ptr().cast::<c_void>(), 0, nbytes) };

    let mut values = Vec::with_capacity(width * rows);
    match ty {
        GGML_TYPE_F32 => {
            for b in raw.chunks_exact(4) {
                values.push(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            }
        }
        GGML_TYPE_F16 => {
            for b in raw.chunks_exact(2) {
                values.push(f16_to_f32(u16::from_le_bytes([b[0], b[1]])));
            }
        }
        GGML_TYPE_BF16 => {
            for b in raw.chunks_exact(2) {
                values.push(bf16_to_f32(u16::from_le_bytes([b[0], b[1]])));
            }
        }
        _ => unreachable!("type checked above"),
    }
    if values.iter().any(|v| !v.is_finite()) {
        state.fail(format!("tensor {name} contains non-finite values"));
        return;
    }

    record_capture(state, key, site, layer, width, rows, values);
}

/// Append one callback tensor to the current decode call's pending set.
/// The caller has already established that this key was not seen earlier
/// in the same `llama_decode` call. Multiple calls (ubatches/chunks) with
/// the same key accumulate rows; only `flush_pending` publishes them.
fn record_capture(
    state: &mut CaptureState,
    key: CaptureKey,
    site: String,
    layer: u32,
    row_elements: usize,
    rows: usize,
    values: Vec<f32>,
) {
    if let Some(existing) = state.pending.get(&key) {
        if existing.row_elements != row_elements {
            state.fail(format!(
                "tensor {}-{layer} changed width from {} to {row_elements} within one capture",
                existing.site, existing.row_elements
            ));
            return;
        }
    }
    let entry = state.pending.entry(key).or_insert_with(|| PendingCapture {
        site,
        layer,
        row_elements,
        rows: 0,
        values: Vec::new(),
    });
    entry.rows = entry.rows.saturating_add(rows);
    entry.values.extend(values);
}

/// Publish every pending tensor as one file per key. Called only after the
/// decode call(s) that produced it completed without callback errors.
fn flush_pending(state: &mut CaptureState) -> Result<()> {
    let pending = std::mem::take(&mut state.pending);
    for (key, capture) in pending {
        if capture.rows == 0 || capture.row_elements == 0 {
            let message = format!(
                "refusing empty capture for {}-{} at {} phase step {}",
                capture.site, capture.layer, key.phase, key.step
            );
            state.fail(message.clone());
            return Err(anyhow::anyhow!(message));
        }
        let file = capture_file_name(
            &key.problem_id,
            &key.phase,
            key.step,
            &capture.site,
            capture.layer,
        );
        let path = state.out_dir.join(&file);
        let mut bytes = Vec::with_capacity(capture.values.len() * 4);
        for value in &capture.values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        if let Err(error) = std::fs::write(&path, bytes) {
            let message = format!("write {}: {error}", path.display());
            state.fail(message.clone());
            return Err(anyhow::anyhow!(message));
        }
        state.manifest.push(ManifestRow {
            problem_id: key.problem_id,
            site: capture.site,
            layer: capture.layer,
            rows: capture.rows,
            row_elements: capture.row_elements,
            file,
            ts: state.ts,
            harness: state.harness.clone(),
            model_sha256: state.model_sha256.clone(),
            prompt_sha256: state.prompt_sha256.clone(),
            seed: state.seed,
            n_predict: state.n_predict,
        });
    }
    Ok(())
}

unsafe extern "C" fn eval_callback(t: *mut ggml_tensor, ask: bool, user_data: *mut c_void) -> bool {
    if user_data.is_null() {
        return false;
    }
    let state = unsafe { &mut *user_data.cast::<CaptureState>() };
    if ask {
        if t.is_null() {
            return false;
        }
        let name = tensor_name(unsafe { &*t });
        return matched_site_layer(&name, &state.sites, &state.layers).is_some();
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        capture_tensor(state, t);
    }));
    if result.is_err() {
        state.fail("panic inside cb_eval; capture aborted");
        return false;
    }
    state.errors.is_empty()
}

fn tokenize(vocab: *const llama_vocab, text: &str) -> Result<Vec<i32>> {
    let text_len = i32::try_from(text.len()).context("prompt exceeds i32 length")?;
    let n = unsafe {
        llama_tokenize(
            vocab,
            text.as_ptr().cast::<c_char>(),
            text_len,
            std::ptr::null_mut(),
            0,
            true,
            true,
        )
    };
    if n >= 0 {
        bail!("tokenization returned an unexpected non-negative probe length {n}");
    }
    let count = n.checked_neg().context("tokenization length overflow")? as usize;
    if count == 0 {
        bail!("prompt tokenized to zero tokens");
    }
    let mut tokens = vec![0i32; count];
    let written = unsafe {
        llama_tokenize(
            vocab,
            text.as_ptr().cast::<c_char>(),
            text_len,
            tokens.as_mut_ptr(),
            count as i32,
            true,
            true,
        )
    };
    if written < 0 || written as usize > count {
        bail!("tokenization failed on the second call ({written})");
    }
    tokens.truncate(written as usize);
    Ok(tokens)
}

fn build_sampler(
    cfg: &RunConfig,
    seed: u32,
    n_ctx: u32,
    n_vocab: i32,
) -> Result<*mut llama_sampler> {
    let chain = unsafe { llama_sampler_chain_init(llama_sampler_chain_default_params()) };
    if chain.is_null() {
        bail!("llama_sampler_chain_init returned null");
    }
    unsafe {
        llama_sampler_chain_add(
            chain,
            llama_sampler_init_penalties(
                n_vocab,
                n_ctx as i32,
                cfg.repetition_penalty,
                0.0,
                cfg.presence_penalty,
            ),
        );
        if cfg.top_k > 0 {
            llama_sampler_chain_add(chain, llama_sampler_init_top_k(cfg.top_k as i32));
        }
        if cfg.top_p < 1.0 {
            llama_sampler_chain_add(chain, llama_sampler_init_top_p(cfg.top_p, 1));
        }
        if cfg.min_p > 0.0 {
            llama_sampler_chain_add(chain, llama_sampler_init_min_p(cfg.min_p, 1));
        }
        if cfg.temperature <= 0.0 {
            llama_sampler_chain_add(chain, llama_sampler_init_greedy());
        } else {
            llama_sampler_chain_add(chain, llama_sampler_init_temp(cfg.temperature));
            llama_sampler_chain_add(chain, llama_sampler_init_dist(seed));
        }
    }
    Ok(chain)
}

fn capture_one(
    model: *mut llama_model,
    vocab: *const llama_vocab,
    cfg: &RunConfig,
    row: &PromptRow,
    n_ctx: u32,
    n_vocab: i32,
    state: &mut CaptureState,
) -> Result<()> {
    state.problem_id = row.problem_id.clone();
    state.prompt_sha256 = sha256_text(&row.prompt);
    state.seed = row.seed;
    state.n_predict = row.n_predict;
    state.pending.clear();
    state.seen.clear();

    let mut ctx_params = unsafe { llama_context_default_params() };
    ctx_params.n_ctx = n_ctx;
    // A prompt is decoded in n_batch-sized chunks, one ubatch per chunk.
    // The chunk bound prevents llama.cpp's native
    // n_tokens_all <= n_batch assertion from aborting the process, and one
    // ubatch per callback lets the duplicate detector distinguish a repeated
    // graph node from the next chunk. The pending accumulator joins chunks
    // before one file is published.
    ctx_params.n_batch = n_ctx.min(512);
    ctx_params.n_ubatch = ctx_params.n_batch;
    ctx_params.n_threads = 4;
    ctx_params.n_threads_batch = 4;
    ctx_params.cb_eval = Some(eval_callback);
    ctx_params.cb_eval_user_data = std::ptr::from_mut(state).cast::<c_void>();
    let ctx = unsafe { llama_init_from_model(model, ctx_params) };
    if ctx.is_null() {
        bail!("{}: llama_init_from_model returned null", row.problem_id);
    }
    let seed = u32::try_from(row.seed).context("seed exceeds llama.cpp's u32 seed")?;
    let sampler = match build_sampler(cfg, seed, n_ctx, n_vocab) {
        Ok(s) => s,
        Err(e) => {
            unsafe { llama_free(ctx) };
            return Err(e);
        }
    };

    let result = (|| -> Result<()> {
        let tokens = tokenize(vocab, &row.prompt)?;
        let required = tokens
            .len()
            .checked_add(row.n_predict as usize)
            .context("capture length overflow")?;
        anyhow::ensure!(
            required <= n_ctx as usize,
            "{}: prompt {} tokens + n_predict {} exceeds n_ctx {n_ctx}",
            row.problem_id,
            tokens.len(),
            row.n_predict
        );
        let n_batch = ctx_params.n_batch as usize;
        anyhow::ensure!(n_batch > 0, "n_ctx must be > 0");
        let mut prompt_tokens = tokens.clone();
        for chunk in prompt_tokens.chunks_mut(n_batch) {
            state.begin_decode("prompt", 0);
            let batch = unsafe { llama_batch_get_one(chunk.as_mut_ptr(), chunk.len() as i32) };
            let rc = unsafe { llama_decode(ctx, batch) };
            anyhow::ensure!(
                rc == 0,
                "{}: prompt decode failed with {rc}",
                row.problem_id
            );
            anyhow::ensure!(
                state.errors.is_empty(),
                "{}: capture callback failed: {}",
                row.problem_id,
                state.errors.join("; ")
            );
        }
        flush_pending(state)?;
        for token in &tokens {
            unsafe { llama_sampler_accept(sampler, *token) };
        }

        let mut next = unsafe { llama_sampler_sample(sampler, ctx, -1) };
        for step in 1..=row.n_predict {
            if unsafe { llama_vocab_is_eog(vocab, next) } {
                break;
            }
            state.begin_decode("step", step);
            let mut one = [next];
            let batch = unsafe { llama_batch_get_one(one.as_mut_ptr(), 1) };
            let rc = unsafe { llama_decode(ctx, batch) };
            anyhow::ensure!(
                rc == 0,
                "{}: step {step} decode failed with {rc}",
                row.problem_id
            );
            anyhow::ensure!(
                state.errors.is_empty(),
                "{}: step {step} capture callback failed: {}",
                row.problem_id,
                state.errors.join("; ")
            );
            flush_pending(state)?;
            next = unsafe { llama_sampler_sample(sampler, ctx, -1) };
        }
        Ok(())
    })();

    unsafe {
        llama_sampler_free(sampler);
        llama_free(ctx);
    }
    result
}

fn run(args: &[String]) -> Result<()> {
    let model_path = arg(args, "--model").context("--model required")?;
    let prompts_path = arg(args, "--prompts").context("--prompts required")?;
    let out_dir = PathBuf::from(arg(args, "--out-dir").context("--out-dir required")?);
    let config_path = arg(args, "--config").context("--config required")?;
    let layers: BTreeSet<u32> = arg_or(args, "--layers", "")
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u32>())
        .collect::<std::result::Result<_, _>>()?;
    anyhow::ensure!(!layers.is_empty(), "--layers must name at least one layer");
    let sites: Vec<String> = arg_or(args, "--sites", "ffn_swiglu,ffn_out")
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    anyhow::ensure!(!sites.is_empty(), "--sites must name at least one site");
    let unique_sites: BTreeSet<&str> = sites.iter().map(String::as_str).collect();
    anyhow::ensure!(
        unique_sites.len() == sites.len(),
        "--sites contains duplicates"
    );
    for site in &sites {
        anyhow::ensure!(
            valid_site(site),
            "invalid site {site:?}: expected [A-Za-z0-9_-]"
        );
    }
    let n_ctx: u32 = arg_or(args, "--ctx", "8192").parse()?;
    anyhow::ensure!(n_ctx > 0, "--ctx must be > 0");
    let cfg = RunConfig::load(Path::new(&config_path))?;
    let prompts = load_prompts(Path::new(&prompts_path))?;
    for row in &prompts {
        for site in &sites {
            let worst_case = capture_file_name(&row.problem_id, "step", u32::MAX, site, u32::MAX);
            anyhow::ensure!(
                worst_case.len() <= 255,
                "capture filename for problem {:?} and site {:?} exceeds the 255-byte filesystem component limit",
                row.problem_id,
                site
            );
        }
    }

    anyhow::ensure!(
        !out_dir.exists(),
        "refusing to write into existing {} — rotate or remove it first",
        out_dir.display()
    );
    std::fs::create_dir_all(&out_dir)?;

    let model_path_c = CString::new(model_path.clone()).context("model path has NUL")?;
    let model_sha256 = gguf_writer::sha256_file(Path::new(&model_path))?;
    let prompt_file_sha256 = gguf_writer::sha256_file(Path::new(&prompts_path))?;
    let engine_version = unsafe {
        let version = llama_version();
        if version.is_null() {
            "unknown".to_string()
        } else {
            CStr::from_ptr(version).to_string_lossy().into_owned()
        }
    };

    unsafe { llama_backend_init() };
    let mut model_params = unsafe { llama_model_default_params() };
    model_params.n_gpu_layers = 0;
    let model = unsafe { llama_model_load_from_file(model_path_c.as_ptr(), model_params) };
    if model.is_null() {
        unsafe { llama_backend_free() };
        bail!("llama_model_load_from_file failed for {model_path}");
    }
    let vocab = unsafe { llama_model_get_vocab(model) };
    if vocab.is_null() {
        unsafe {
            llama_model_free(model);
            llama_backend_free();
        }
        bail!("llama_model_get_vocab returned null");
    }
    let n_vocab = unsafe { llama_vocab_n_tokens(vocab) };

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let harness = format!("dme-capture-rust/{}", env!("CARGO_PKG_VERSION"));
    let mut state = CaptureState::new(
        out_dir.clone(),
        model_sha256.clone(),
        harness,
        ts,
        sites.clone(),
        layers.clone(),
    );
    let mut run_error = None;
    let mut completed_prompts = 0usize;
    for row in &prompts {
        if let Err(e) = capture_one(model, vocab, &cfg, row, n_ctx, n_vocab, &mut state) {
            run_error = Some(e);
            break;
        }
        completed_prompts += 1;
    }
    // Pending tensors from a failed decode are deliberately not published.
    // Earlier phases stay on disk for diagnosis; the failed receipt and its
    // manifest binding make the whole set non-consumable downstream.
    state.pending.clear();
    if run_error.is_none() && !state.errors.is_empty() {
        run_error = Some(anyhow::anyhow!(
            "capture completed with {} error(s): {}",
            state.errors.len(),
            state.errors.join("; ")
        ));
    }
    if run_error.is_none() && state.manifest.is_empty() {
        run_error = Some(anyhow::anyhow!(
            "no tensors matched the requested sites/layers — check the graph names"
        ));
    }

    let manifest_path = out_dir.join("manifest.jsonl");
    {
        let mut manifest = std::fs::File::create(&manifest_path)?;
        for row in &state.manifest {
            serde_json::to_writer(&mut manifest, row)?;
            manifest.write_all(b"\n")?;
        }
    }
    let manifest_sha256 = gguf_writer::sha256_file(&manifest_path)?;
    let run_error_text = run_error.as_ref().map(|e| format!("{e:#}"));
    let status = if run_error.is_some() { "failed" } else { "ok" };
    let prompt_bindings: Vec<serde_json::Value> = prompts
        .iter()
        .map(|row| {
            serde_json::json!({
                "problem_id": row.problem_id,
                "prompt_sha256": sha256_text(&row.prompt),
                "seed": row.seed,
                "n_predict": row.n_predict,
            })
        })
        .collect();
    let mut receipt_errors = state.errors.clone();
    if let Some(error) = &run_error_text {
        receipt_errors.push(error.clone());
    }
    let receipt = serde_json::json!({
        "ts": ts,
        "status": status,
        "run_error": run_error_text,
        "completed_prompts": completed_prompts,
        "model": model_path,
        "model_sha256": model_sha256,
        "engine_version": engine_version,
        "backend": "llama.cpp (llama-cpp-sys-2 =0.1.161, CPU)",
        "config": config_path,
        "config_snapshot": cfg,
        "prompt_source": prompts_path,
        "prompt_file_sha256": prompt_file_sha256,
        "prompt_bindings": prompt_bindings,
        "manifest_sha256": manifest_sha256,
        "n_ctx": n_ctx,
        "layers": layers,
        "sites": sites,
        "manifest_rows": state.manifest.len(),
        "prompt_rendering": "external: prompts are the rendered strings supplied in the prompt file",
        "errors": receipt_errors,
    });
    std::fs::write(
        out_dir.join("capture-receipt.json"),
        serde_json::to_string_pretty(&receipt)?,
    )?;

    unsafe {
        llama_model_free(model);
        llama_backend_free();
    }

    if let Some(e) = run_error {
        return Err(e);
    }
    eprintln!(
        "capture: {} rows from {} prompts -> {}",
        state.manifest.len(),
        prompts.len(),
        out_dir.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(dir: &Path) -> CaptureState {
        CaptureState::new(
            dir.to_path_buf(),
            "model-sha".to_string(),
            "dme-capture-test".to_string(),
            1.0,
            vec!["ffn_out".to_string()],
            BTreeSet::from([15]),
        )
    }

    fn key(problem_id: &str, phase: &str, step: u32) -> CaptureKey {
        CaptureKey {
            problem_id: problem_id.to_string(),
            phase: phase.to_string(),
            step,
            site: "ffn_out".to_string(),
            layer: 15,
        }
    }

    #[test]
    fn prompt_rows_require_unique_ids_and_bound_seed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prompts.jsonl");
        std::fs::write(
            &path,
            concat!(
                "{\"problem_id\":\"dup\",\"prompt\":\"a\",\"seed\":1,\"n_predict\":2}\n",
                "{\"problem_id\":\"dup\",\"prompt\":\"b\",\"seed\":2,\"n_predict\":2}\n"
            ),
        )
        .unwrap();
        let error = load_prompts(&path).unwrap_err();
        assert!(format!("{error:#}").contains("duplicate problem_id"));

        std::fs::write(
            &path,
            "{\"problem_id\":\"missing-cap\",\"prompt\":\"a\",\"seed\":1}\n",
        )
        .unwrap();
        assert!(load_prompts(&path).is_err());

        std::fs::write(
            &path,
            "{\"problem_id\":\"ok\",\"prompt\":\"a\",\"seed\":1,\"cap\":7}\n",
        )
        .unwrap();
        let rows = load_prompts(&path).unwrap();
        assert_eq!(rows[0].n_predict, 7);
    }

    #[test]
    fn pending_capture_accumulates_decode_chunks_and_publishes_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = test_state(dir.path());
        state.problem_id = "p1".to_string();
        state.prompt_sha256 = "prompt-sha".to_string();
        state.seed = 42;
        state.n_predict = 8;

        state.begin_decode("prompt", 0);
        record_capture(
            &mut state,
            key("p1", "prompt", 0),
            "ffn_out".to_string(),
            15,
            3,
            2,
            vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        );
        state.begin_decode("prompt", 0);
        record_capture(
            &mut state,
            key("p1", "prompt", 0),
            "ffn_out".to_string(),
            15,
            3,
            1,
            vec![7.0, 8.0, 9.0],
        );
        assert_eq!(state.manifest.len(), 0);
        flush_pending(&mut state).unwrap();

        assert_eq!(state.manifest.len(), 1);
        let row = &state.manifest[0];
        assert_eq!((row.rows, row.row_elements, row.seed), (3, 3, 42));
        assert_eq!(row.file, "p1.prompt.0.ffn_out-15.f32");
        let bytes = std::fs::read(dir.path().join(&row.file)).unwrap();
        assert_eq!(bytes.len(), 9 * 4);
        assert!(state.pending.is_empty());
    }

    #[test]
    fn safe_name_components_reject_path_traversal() {
        assert!(valid_problem_id("problem-1"));
        assert!(!valid_problem_id("../escape"));
        assert!(valid_site("ffn_down_exps"));
        assert!(!valid_site("../escape"));
        assert!(!valid_site("ffn/out"));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}
