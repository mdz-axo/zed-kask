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
use serde::Serialize;

use dme_harness::config::RunConfig;
use dme_harness::gguf_writer::{self, bf16_to_f32, f16_to_f32};
use dme_harness::prompt_export::CapturePromptRow;
use dme_harness::receipt::token_ids_sha256;
use llama_cpp_sys_2::*;

type PromptRow = CapturePromptRow;

#[derive(Debug, Clone)]
struct CaptureAdapter {
    path: String,
    sha256: String,
    scale: f32,
    c_path: CString,
}

#[derive(Debug, Clone, Copy)]
struct ActiveAdapter {
    ptr: *mut llama_adapter_lora,
    scale: f32,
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
    prompt_tokens: u32,
    seed: u64,
    n_predict: u32,
    config_sha256: String,
    token_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lora_adapter_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lora_adapter_scale: Option<f32>,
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
    prompt_tokens: u32,
    config_sha256: String,
    token_source: String,
    lora_adapter_sha256: Option<String>,
    lora_adapter_scale: Option<f32>,
    seed: u64,
    n_predict: u32,
    phase: &'static str,
    step: u32,
    sites: Vec<String>,
    layers: BTreeSet<u32>,
    /// Duplicate-graph-node detector, cleared once per `llama_decode` call.
    /// A node repeated across separate decode calls (prompt chunks or
    /// generated steps) accumulates into one capture; a node repeated
    /// within one call is ambiguous and refused.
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
            prompt_tokens: 0,
            config_sha256: String::new(),
            token_source: "local_tokenizer".to_string(),
            lora_adapter_sha256: None,
            lora_adapter_scale: None,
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

fn load_prompts(path: &Path, expected_config_sha256: Option<&str>) -> Result<Vec<PromptRow>> {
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
        if let Some(expected) = &row.prompt_sha256 {
            let actual = sha256_text(&row.prompt);
            anyhow::ensure!(
                expected == &actual,
                "{} line {}: prompt_sha256 {expected} != actual {actual} — the rendered \
                 prompt changed after export",
                path.display(),
                i + 1
            );
        }
        if let Some(ids) = &row.token_ids {
            let expected = row.token_ids_sha256.as_ref().with_context(|| {
                format!(
                    "{} line {}: token_ids present without token_ids_sha256",
                    path.display(),
                    i + 1
                )
            })?;
            let actual = token_ids_sha256(ids);
            anyhow::ensure!(
                expected == &actual,
                "{} line {}: token_ids_sha256 {expected} != actual {actual} — the token \
                 sequence changed after export",
                path.display(),
                i + 1
            );
            anyhow::ensure!(
                row.prompt_tokens == Some(ids.len() as u32),
                "{} line {}: token_ids length {} != prompt_tokens {:?}",
                path.display(),
                i + 1,
                ids.len(),
                row.prompt_tokens
            );
        }
        if let (Some(expected), Some(recorded)) = (expected_config_sha256, &row.config_sha256) {
            anyhow::ensure!(
                expected == recorded,
                "{} line {}: config_sha256 {recorded} != the config in force {expected} — \
                 capture would measure a different trajectory",
                path.display(),
                i + 1
            );
        }
        prompts.push(row);
    }
    anyhow::ensure!(!prompts.is_empty(), "prompt file is empty");
    Ok(prompts)
}

fn sha256_text(text: &str) -> String {
    hkask_types::hashing::sha256_bytes(text.as_bytes())
}

/// Fail closed when a capture's actual tokenizer count differs from the
/// probe's recorded count for the same rendered prompt.
fn check_token_parity(row: &PromptRow, actual_tokens: usize) -> Result<()> {
    if let Some(expected) = row.prompt_tokens {
        anyhow::ensure!(
            expected as usize == actual_tokens,
            "{}: rendered prompt tokenized to {actual_tokens} tokens, but the probe row \
             recorded {expected} — the prompt or tokenizer changed",
            row.problem_id
        );
    }
    Ok(())
}

/// Choose the token sequence for a capture. A probe-exported row carries
/// the server tokenizer's ids, which are used verbatim — token-for-token
/// parity by construction. Manual prompt rows fall back to the local
/// tokenizer, still checked against any recorded token count.
fn parity_fields_required(rows: &[PromptRow]) -> Result<bool> {
    let parity = rows.iter().any(|row| {
        row.prompt_sha256.is_some()
            || row.token_ids.is_some()
            || row.token_ids_sha256.is_some()
            || row.config_sha256.is_some()
    });
    if parity {
        for row in rows {
            for (name, present) in [
                ("prompt_sha256", row.prompt_sha256.is_some()),
                ("prompt_tokens", row.prompt_tokens.is_some()),
                ("token_ids", row.token_ids.is_some()),
                ("token_ids_sha256", row.token_ids_sha256.is_some()),
                ("config_sha256", row.config_sha256.is_some()),
            ] {
                anyhow::ensure!(
                    present,
                    "{}: parity row is missing {name} — export it again with `dme-harness export-prompts`",
                    row.problem_id
                );
            }
        }
    }
    Ok(parity)
}

fn resolve_prompt_tokens(
    row: &PromptRow,
    local_tokenize: impl FnOnce() -> Result<Vec<i32>>,
) -> Result<(Vec<i32>, &'static str)> {
    if let Some(ids) = &row.token_ids {
        anyhow::ensure!(!ids.is_empty(), "{}: token_ids is empty", row.problem_id);
        check_token_parity(row, ids.len())?;
        return Ok((ids.clone(), "probe_token_ids"));
    }
    let tokens = local_tokenize()?;
    check_token_parity(row, tokens.len())?;
    Ok((tokens, "local_tokenizer"))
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
        .try_fold(1usize, |acc, n| {
            usize::try_from(*n).ok().and_then(|n| acc.checked_mul(n))
        })
        .unwrap_or(0);
    if width == 0 || rows == 0 {
        state.fail(format!("tensor {name} has zero or overflowing width/rows"));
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
    let Some(expected_elems) = width.checked_mul(rows) else {
        state.fail(format!("tensor {name} element count overflows usize"));
        return;
    };
    let Some(expected_bytes) = expected_elems.checked_mul(elem_size) else {
        state.fail(format!("tensor {name} byte count overflows usize"));
        return;
    };
    let nbytes = unsafe { ggml_nbytes(t) };
    if nbytes != expected_bytes {
        state.fail(format!(
            "tensor {name} byte count {nbytes} != {rows}x{width} elements of {elem_size} bytes"
        ));
        return;
    }
    let mut raw = vec![0u8; nbytes];
    // SAFETY: raw is sized to the tensor's exact byte count; the scheduler
    // has materialized this tensor because the ask=true callback accepted it.
    unsafe { ggml_backend_tensor_get(t, raw.as_mut_ptr().cast::<c_void>(), 0, nbytes) };

    let mut values = Vec::with_capacity(expected_elems);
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
            prompt_tokens: state.prompt_tokens,
            seed: state.seed,
            n_predict: state.n_predict,
            config_sha256: state.config_sha256.clone(),
            token_source: state.token_source.clone(),
            lora_adapter_sha256: state.lora_adapter_sha256.clone(),
            lora_adapter_scale: state.lora_adapter_scale,
        });
    }
    Ok(())
}

unsafe extern "C" fn eval_callback(t: *mut ggml_tensor, ask: bool, user_data: *mut c_void) -> bool {
    if user_data.is_null() {
        return false;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `user_data` points to the live `Mutex<CaptureState>` owned by
        // `capture_one` for the full lifetime of `ctx`; using a shared `&Mutex`
        // avoids creating a second `&mut` alias across `llama_decode`.
        let mutex = unsafe { &*user_data.cast::<std::sync::Mutex<CaptureState>>() };
        let Ok(mut state) = mutex.lock() else {
            return false;
        };
        if ask {
            if t.is_null() {
                return false;
            }
            let name = tensor_name(unsafe { &*t });
            return matched_site_layer(&name, &state.sites, &state.layers).is_some();
        }
        capture_tensor(&mut state, t);
        state.errors.is_empty()
    }));
    match result {
        Ok(ok) => ok,
        Err(_) => {
            if let Ok(mut state) =
                unsafe { &*user_data.cast::<std::sync::Mutex<CaptureState>>() }.lock()
            {
                state.fail("panic inside cb_eval; capture aborted");
            }
            false
        }
    }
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
    lora_adapter: Option<ActiveAdapter>,
) -> Result<()> {
    state.problem_id = row.problem_id.clone();
    state.prompt_sha256 = sha256_text(&row.prompt);
    state.seed = row.seed;
    state.n_predict = row.n_predict;
    state.pending.clear();
    state.seen.clear();

    // Move `CaptureState` into a `Mutex` for the lifetime of `ctx` so the
    // C callback (`eval_callback`) only ever accesses it through a shared
    // `&Mutex<CaptureState>`, eliminating `&mut` aliasing UB across `llama_decode`.
    let owned_state = std::mem::replace(
        state,
        CaptureState::new(
            state.out_dir.clone(),
            state.model_sha256.clone(),
            state.harness.clone(),
            state.ts,
            state.sites.clone(),
            state.layers.clone(),
        ),
    );
    let state_mutex = std::sync::Mutex::new(owned_state);

    let mut ctx_params = unsafe { llama_context_default_params() };
    ctx_params.n_ctx = n_ctx;
    ctx_params.n_batch = n_ctx.min(512);
    ctx_params.n_ubatch = ctx_params.n_batch;
    ctx_params.n_threads = 4;
    ctx_params.n_threads_batch = 4;
    ctx_params.cb_eval = Some(eval_callback);
    ctx_params.cb_eval_user_data = std::ptr::from_ref(&state_mutex).cast::<c_void>().cast_mut();
    let ctx = unsafe { llama_init_from_model(model, ctx_params) };
    if ctx.is_null() {
        *state = state_mutex.into_inner().unwrap_or_else(|e| e.into_inner());
        bail!("{}: llama_init_from_model returned null", row.problem_id);
    }
    let seed = u32::try_from(row.seed).context("seed exceeds llama.cpp's u32 seed")?;
    let sampler = match build_sampler(cfg, seed, n_ctx, n_vocab) {
        Ok(s) => s,
        Err(e) => {
            unsafe { llama_free(ctx) };
            *state = state_mutex.into_inner().unwrap_or_else(|e| e.into_inner());
            return Err(e);
        }
    };

    if let Some(adapter) = lora_adapter {
        let mut ptr = adapter.ptr;
        let mut scale = adapter.scale;
        // SAFETY: ctx and the adapter are live; the arrays hold one entry.
        let rc = unsafe { llama_set_adapters_lora(ctx, &mut ptr, 1, &mut scale) };
        if rc != 0 {
            unsafe {
                llama_sampler_free(sampler);
                llama_free(ctx);
            }
            *state = state_mutex.into_inner().unwrap_or_else(|e| e.into_inner());
            bail!(
                "{}: llama_set_adapters_lora failed with {rc}",
                row.problem_id
            );
        }
    }
    let result = (|| -> Result<()> {
        let (tokens, token_source) = resolve_prompt_tokens(row, || tokenize(vocab, &row.prompt))?;
        for &tok in &tokens {
            anyhow::ensure!(
                tok >= 0 && tok < n_vocab,
                "{}: prompt token_id {tok} out of vocab range [0, {n_vocab})",
                row.problem_id
            );
        }
        {
            let mut s = state_mutex
                .lock()
                .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
            s.token_source = token_source.to_string();
            s.prompt_tokens = u32::try_from(tokens.len()).context("prompt token count fits u32")?;
        }
        let tf_tokens = validate_teacher_forced_tokens(row)?;
        if let Some(tf_ids) = &tf_tokens {
            for &tok in tf_ids {
                anyhow::ensure!(
                    tok >= 0 && tok < n_vocab,
                    "{}: teacher-forced token_id {tok} out of vocab range [0, {n_vocab})",
                    row.problem_id
                );
            }
        }
        let step_count = tf_tokens
            .as_ref()
            .map(|t| t.len())
            .unwrap_or(row.n_predict as usize);
        let required = tokens
            .len()
            .checked_add(step_count)
            .context("capture length overflow")?;
        anyhow::ensure!(
            required <= n_ctx as usize,
            "{}: prompt {} tokens + {} steps exceeds n_ctx {n_ctx}",
            row.problem_id,
            tokens.len(),
            step_count
        );
        let n_batch = ctx_params.n_batch as usize;
        anyhow::ensure!(n_batch > 0, "n_ctx must be > 0");
        let mut prompt_tokens = tokens.clone();
        for chunk in prompt_tokens.chunks_mut(n_batch) {
            {
                let mut s = state_mutex
                    .lock()
                    .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
                s.begin_decode("prompt", 0);
            }
            let batch = unsafe { llama_batch_get_one(chunk.as_mut_ptr(), chunk.len() as i32) };
            let rc = unsafe { llama_decode(ctx, batch) };
            anyhow::ensure!(
                rc == 0,
                "{}: prompt decode failed with {rc}",
                row.problem_id
            );
            {
                let s = state_mutex
                    .lock()
                    .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
                anyhow::ensure!(
                    s.errors.is_empty(),
                    "{}: capture callback failed: {}",
                    row.problem_id,
                    s.errors.join("; ")
                );
            }
        }
        {
            let mut s = state_mutex
                .lock()
                .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
            flush_pending(&mut s)?;
        }
        for token in &tokens {
            unsafe { llama_sampler_accept(sampler, *token) };
        }

        if let Some(tf_ids) = tf_tokens {
            let vocab_len = usize::try_from(n_vocab)
                .context("llama model reported negative vocabulary size")?;
            let mut logprobs = Vec::with_capacity(tf_ids.len());
            for (idx, &tok) in tf_ids.iter().enumerate() {
                let step = (idx + 1) as u32;
                let logits_ptr = unsafe { llama_get_logits_ith(ctx, -1) };
                anyhow::ensure!(
                    !logits_ptr.is_null(),
                    "{}: null logits at teacher-forced step {step}",
                    row.problem_id
                );
                let logits = unsafe { std::slice::from_raw_parts(logits_ptr, vocab_len) };
                logprobs.push(token_logprob(logits, tok)?);

                {
                    let mut s = state_mutex
                        .lock()
                        .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
                    s.begin_decode("step", step);
                }
                let mut one = [tok];
                let batch = unsafe { llama_batch_get_one(one.as_mut_ptr(), 1) };
                let rc = unsafe { llama_decode(ctx, batch) };
                anyhow::ensure!(
                    rc == 0,
                    "{}: teacher-forced step {step} decode failed with {rc}",
                    row.problem_id
                );
                {
                    let mut s = state_mutex
                        .lock()
                        .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
                    anyhow::ensure!(
                        s.errors.is_empty(),
                        "{}: teacher-forced step {step} capture callback failed: {}",
                        row.problem_id,
                        s.errors.join("; ")
                    );
                    flush_pending(&mut s)?;
                }
            }
            let mean_logprob = logprobs.iter().sum::<f64>() / logprobs.len() as f64;
            let (tf_out, adapter_sha, adapter_scale) = {
                let s = state_mutex
                    .lock()
                    .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
                (
                    s.out_dir
                        .join(format!("{}.tf-logprobs.json", row.problem_id)),
                    s.lora_adapter_sha256.clone(),
                    s.lora_adapter_scale,
                )
            };
            let tf_payload = serde_json::json!({
                "problem_id": row.problem_id,
                "token_ids": tf_ids,
                "token_ids_sha256": token_ids_sha256(&tf_ids),
                "logprobs": logprobs,
                "mean_logprob": mean_logprob,
                "lora_adapter_sha256": adapter_sha,
                "lora_adapter_scale": adapter_scale,
            });
            gguf_writer::write_new_file(&tf_out, &serde_json::to_vec_pretty(&tf_payload)?)
                .with_context(|| format!("write {}", tf_out.display()))?;
        } else {
            let mut next = unsafe { llama_sampler_sample(sampler, ctx, -1) };
            for step in 1..=row.n_predict {
                if unsafe { llama_vocab_is_eog(vocab, next) } {
                    break;
                }
                {
                    let mut s = state_mutex
                        .lock()
                        .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
                    s.begin_decode("step", step);
                }
                let mut one = [next];
                let batch = unsafe { llama_batch_get_one(one.as_mut_ptr(), 1) };
                let rc = unsafe { llama_decode(ctx, batch) };
                anyhow::ensure!(
                    rc == 0,
                    "{}: step {step} decode failed with {rc}",
                    row.problem_id
                );
                {
                    let mut s = state_mutex
                        .lock()
                        .map_err(|_| anyhow::anyhow!("capture state poisoned"))?;
                    anyhow::ensure!(
                        s.errors.is_empty(),
                        "{}: step {step} capture callback failed: {}",
                        row.problem_id,
                        s.errors.join("; ")
                    );
                    flush_pending(&mut s)?;
                }
                next = unsafe { llama_sampler_sample(sampler, ctx, -1) };
            }
        }
        Ok(())
    })();

    // The context references the adapter and `state_mutex`, so `ctx` is freed first.
    unsafe {
        llama_sampler_free(sampler);
        llama_free(ctx);
    }
    *state = state_mutex.into_inner().unwrap_or_else(|e| e.into_inner());
    result
}

fn validate_teacher_forced_tokens(row: &PromptRow) -> Result<Option<Vec<i32>>> {
    let Some(ids) = &row.teacher_forced_token_ids else {
        anyhow::ensure!(
            row.teacher_forced_token_ids_sha256.is_none(),
            "{}: teacher_forced_token_ids_sha256 set without teacher_forced_token_ids",
            row.problem_id
        );
        return Ok(None);
    };
    anyhow::ensure!(
        !ids.is_empty(),
        "{}: teacher_forced_token_ids must be non-empty",
        row.problem_id
    );
    if let Some(expected) = &row.teacher_forced_token_ids_sha256 {
        let actual = token_ids_sha256(ids);
        anyhow::ensure!(
            &actual == expected,
            "{}: teacher_forced_token_ids_sha256 mismatch ({actual} != {expected})",
            row.problem_id
        );
    }
    Ok(Some(ids.clone()))
}

fn token_logprob(logits: &[f32], token_id: i32) -> Result<f64> {
    anyhow::ensure!(
        token_id >= 0 && (token_id as usize) < logits.len(),
        "teacher-forced token_id {token_id} out of vocab range {}",
        logits.len()
    );
    anyhow::ensure!(
        logits.iter().all(|x| x.is_finite()),
        "non-finite logits in teacher-forced step"
    );
    let max_l = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum_exp: f64 = logits
        .iter()
        .map(|&x| (f64::from(x) - f64::from(max_l)).exp())
        .sum();
    Ok(f64::from(logits[token_id as usize]) - f64::from(max_l) - sum_exp.ln())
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
    let lora_adapter = match arg(args, "--lora-adapter") {
        Some(path) => {
            let scale: f32 = arg_or(args, "--lora-scale", "1.0").parse()?;
            anyhow::ensure!(scale.is_finite(), "--lora-scale must be finite");
            let c_path = CString::new(path.clone()).context("--lora-adapter path has NUL")?;
            let sha256 = gguf_writer::sha256_file(Path::new(&path))?;
            Some(CaptureAdapter {
                path,
                sha256,
                scale,
                c_path,
            })
        }
        None => {
            anyhow::ensure!(
                arg(args, "--lora-scale").is_none(),
                "--lora-scale requires --lora-adapter"
            );
            None
        }
    };
    let cfg = RunConfig::load(Path::new(&config_path))?;
    let config_sha256 = gguf_writer::sha256_file(Path::new(&config_path))?;
    let prompts = load_prompts(Path::new(&prompts_path), Some(&config_sha256))?;
    let parity_required = parity_fields_required(&prompts)?;
    let probe_rows_path = arg(args, "--probe-rows");
    let allow_unbound = args.iter().any(|arg| arg == "--allow-unbound-prompts");
    let (probe_rows, prompt_parity_verified, prompt_binding) = if parity_required {
        let probe_rows = probe_rows_path.context(
            "prompt rows carry probe parity fields; --probe-rows <probe.jsonl> is required \
             so capture can verify them against the measured rows",
        )?;
        let verified =
            dme_harness::prompt_export::verify(dme_harness::prompt_export::VerifyArgs {
                rows: PathBuf::from(&probe_rows),
                prompts: PathBuf::from(&prompts_path),
            })?;
        eprintln!(
            "capture: prompt parity verified against {probe_rows} ({} rows)",
            verified["rows"]
        );
        (Some(probe_rows), true, "probe_rows_verified")
    } else {
        anyhow::ensure!(
            probe_rows_path.is_none(),
            "--probe-rows was supplied but the prompt rows carry no parity fields"
        );
        anyhow::ensure!(
            allow_unbound,
            "prompt rows carry no probe parity fields; use `dme-harness export-prompts` \
             and --probe-rows, or pass --allow-unbound-prompts for a deliberate manual capture"
        );
        (None, false, "unbound_manual")
    };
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
    let active_adapter = if let Some(adapter) = &lora_adapter {
        // SAFETY: the model is live and c_path is NUL-terminated.
        let ptr = unsafe { llama_adapter_lora_init(model, adapter.c_path.as_ptr()) };
        if ptr.is_null() {
            unsafe {
                llama_model_free(model);
                llama_backend_free();
            }
            bail!("failed to load LoRA adapter {}", adapter.path);
        }
        Some(ActiveAdapter {
            ptr,
            scale: adapter.scale,
        })
    } else {
        None
    };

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
    state.config_sha256 = config_sha256.clone();
    if let Some(adapter) = &lora_adapter {
        state.lora_adapter_sha256 = Some(adapter.sha256.clone());
        state.lora_adapter_scale = Some(adapter.scale);
    }
    let mut run_error = None;
    let mut completed_prompts = 0usize;
    for row in &prompts {
        if let Err(e) = capture_one(
            model,
            vocab,
            &cfg,
            row,
            n_ctx,
            n_vocab,
            &mut state,
            active_adapter,
        ) {
            run_error = Some(e);
            break;
        }
        completed_prompts += 1;
    }
    // Every capture context is gone; release the adapter before the model.
    if let Some(adapter) = active_adapter {
        // SAFETY: the adapter was loaded above and is no longer referenced
        // by any live context.
        unsafe { llama_adapter_lora_free(adapter.ptr) };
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
                "prompt_tokens": row.prompt_tokens,
                "seed": row.seed,
                "n_predict": row.n_predict,
                "config_sha256": row.config_sha256,
                "token_source": state.token_source.clone(),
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
        "config_sha256": config_sha256,
        "config_snapshot": cfg,
        "prompt_source": prompts_path,
        "prompt_file_sha256": prompt_file_sha256,
        "prompt_binding": prompt_binding,
        "prompt_parity_verified": prompt_parity_verified,
        "probe_rows": probe_rows,
        "prompt_bindings": prompt_bindings,
        "manifest_sha256": manifest_sha256,
        "n_ctx": n_ctx,
        "layers": layers,
        "sites": sites,
        "manifest_rows": state.manifest.len(),
        "prompt_rendering": "external: prompts are the rendered strings supplied in the prompt file",
        "token_source": state.token_source.clone(),
        "lora_adapter": lora_adapter.as_ref().map(|adapter| {
            serde_json::json!({
                "path": adapter.path,
                "sha256": adapter.sha256,
                "scale": adapter.scale,
            })
        }),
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
        let error = load_prompts(&path, None).unwrap_err();
        assert!(format!("{error:#}").contains("duplicate problem_id"));

        std::fs::write(
            &path,
            "{\"problem_id\":\"missing-cap\",\"prompt\":\"a\",\"seed\":1}\n",
        )
        .unwrap();
        assert!(load_prompts(&path, None).is_err());

        std::fs::write(
            &path,
            "{\"problem_id\":\"ok\",\"prompt\":\"a\",\"seed\":1,\"cap\":7}\n",
        )
        .unwrap();
        let rows = load_prompts(&path, None).unwrap();
        assert_eq!(rows[0].n_predict, 7);

        // Prompt/config/token parity fields are verified, not trusted.
        let prompt = "a";
        let prompt_sha = sha256_text(prompt);
        std::fs::write(
            &path,
            format!(
                "{{\"problem_id\":\"p\",\"prompt\":\"{prompt}\",\"seed\":1,\"n_predict\":2,\
                 \"prompt_sha256\":\"{prompt_sha}\",\"prompt_tokens\":3,\"config_sha256\":\"cfg\"}}\n"
            ),
        )
        .unwrap();
        let rows = load_prompts(&path, Some("cfg")).unwrap();
        assert_eq!(rows[0].prompt_tokens, Some(3));
        check_token_parity(&rows[0], 3).expect("matching token count");
        let error = check_token_parity(&rows[0], 4)
            .expect_err("a changed tokenizer count must fail")
            .to_string();
        assert!(error.contains("prompt or tokenizer changed"), "{error}");
        let error = load_prompts(&path, Some("other"))
            .expect_err("a config change must fail")
            .to_string();
        assert!(error.contains("config_sha256"), "{error}");

        std::fs::write(
            &path,
            format!(
                "{{\"problem_id\":\"p\",\"prompt\":\"{prompt}\",\"seed\":1,\"n_predict\":2,\
                 \"prompt_sha256\":\"{}\"}}\n",
                "0".repeat(64)
            ),
        )
        .unwrap();
        let error = load_prompts(&path, None)
            .expect_err("a changed prompt hash must fail")
            .to_string();
        assert!(error.contains("prompt_sha256"), "{error}");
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
    fn long_prompt_chunks_keep_exact_rows_bytes_and_one_manifest_row_per_site_layer() {
        for tokens in [801usize, 2501] {
            let dir = tempfile::tempdir().unwrap();
            let mut state = CaptureState::new(
                dir.path().to_path_buf(),
                "model-sha".to_string(),
                "dme-capture-test".to_string(),
                1.0,
                vec!["ffn_swiglu".to_string(), "ffn_out".to_string()],
                BTreeSet::from([15, 19]),
            );
            state.problem_id = "long".to_string();
            state.prompt_sha256 = "prompt-sha".to_string();
            state.prompt_tokens = tokens as u32;
            state.config_sha256 = "cfg".to_string();
            state.seed = 7;
            state.n_predict = 1;

            // llama.cpp decodes the prompt in 512-token chunks. The pending
            // accumulator must join them into one manifest row per
            // site/layer, with exactly the prompt's token rows.
            for chunk in (0..tokens).collect::<Vec<_>>().chunks(512) {
                state.begin_decode("prompt", 0);
                for site in ["ffn_swiglu", "ffn_out"] {
                    for layer in [15, 19] {
                        record_capture(
                            &mut state,
                            CaptureKey {
                                problem_id: "long".to_string(),
                                phase: "prompt".to_string(),
                                step: 0,
                                site: site.to_string(),
                                layer,
                            },
                            site.to_string(),
                            layer,
                            3,
                            chunk.len(),
                            vec![1.0; chunk.len() * 3],
                        );
                    }
                }
            }
            flush_pending(&mut state).unwrap();
            // One generated step row per site/layer.
            state.begin_decode("step", 1);
            for site in ["ffn_swiglu", "ffn_out"] {
                for layer in [15, 19] {
                    record_capture(
                        &mut state,
                        CaptureKey {
                            problem_id: "long".to_string(),
                            phase: "step".to_string(),
                            step: 1,
                            site: site.to_string(),
                            layer,
                        },
                        site.to_string(),
                        layer,
                        3,
                        1,
                        vec![1.0; 3],
                    );
                }
            }
            flush_pending(&mut state).unwrap();

            let prompt_rows: Vec<_> = state
                .manifest
                .iter()
                .filter(|row| row.file.contains(".prompt."))
                .collect();
            let step_rows: Vec<_> = state
                .manifest
                .iter()
                .filter(|row| row.file.contains(".step."))
                .collect();
            assert_eq!(prompt_rows.len(), 4, "one prompt row per site/layer");
            assert_eq!(step_rows.len(), 4, "one step row per site/layer");
            assert_eq!(state.manifest.len(), 8);
            for row in prompt_rows {
                assert_eq!(row.rows, tokens);
                assert_eq!(row.row_elements, 3);
                assert_eq!(row.prompt_tokens, tokens as u32);
                assert_eq!(row.config_sha256, "cfg");
                let bytes = std::fs::read(dir.path().join(&row.file)).unwrap();
                assert_eq!(bytes.len(), tokens * 3 * 4);
            }
            for row in step_rows {
                assert_eq!(row.rows, 1);
                let bytes = std::fs::read(dir.path().join(&row.file)).unwrap();
                assert_eq!(bytes.len(), 3 * 4);
            }
        }
    }

    #[test]
    fn callback_failure_discards_pending_and_failed_receipt_is_not_consumable() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = test_state(dir.path());
        state.problem_id = "p1".to_string();
        state.prompt_sha256 = "prompt-sha".to_string();
        state.prompt_tokens = 801;
        state.config_sha256 = "cfg".to_string();
        state.seed = 42;
        state.n_predict = 1;
        state.begin_decode("prompt", 0);
        record_capture(
            &mut state,
            key("p1", "prompt", 0),
            "ffn_out".to_string(),
            15,
            3,
            801,
            vec![1.0; 801 * 3],
        );
        // A callback error aborts before publication. The producer's
        // failure path clears pending tensors and writes a failed receipt
        // beside whatever earlier phase files exist.
        state.fail("ambiguous capture: ffn_out-15 appeared more than once");
        state.pending.clear();
        assert!(state.manifest.is_empty());
        let manifest_path = dir.path().join("manifest.jsonl");
        std::fs::write(&manifest_path, b"").unwrap();
        let manifest_sha = gguf_writer::sha256_file(&manifest_path).unwrap();
        std::fs::write(
            dir.path().join("capture-receipt.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "status": "failed",
                "run_error": state.errors.join("; "),
                "manifest_sha256": manifest_sha,
                "manifest_rows": 0,
            }))
            .unwrap(),
        )
        .unwrap();
        let error = dme_harness::capture_manifest::read_manifest(&manifest_path)
            .expect_err("a failed receipt is not consumable")
            .to_string();
        assert!(error.contains("not admitted"), "{error}");
    }

    #[test]
    fn parity_fields_are_all_or_nothing_and_require_probe_rows() {
        let manual = CapturePromptRow {
            problem_id: "manual".to_string(),
            prompt: "x".to_string(),
            seed: 1,
            n_predict: 1,
            prompt_sha256: None,
            prompt_tokens: None,
            token_ids: None,
            token_ids_sha256: None,
            config_sha256: None,
            teacher_forced_token_ids: None,
            teacher_forced_token_ids_sha256: None,
        };
        assert!(!parity_fields_required(std::slice::from_ref(&manual)).unwrap());

        let mut partial = manual;
        partial.token_ids = Some(vec![1]);
        let error = parity_fields_required(std::slice::from_ref(&partial))
            .expect_err("partial parity fields must refuse")
            .to_string();
        assert!(error.contains("missing prompt_sha256"), "{error}");

        let full = CapturePromptRow {
            problem_id: "full".to_string(),
            prompt: "x".to_string(),
            seed: 1,
            n_predict: 1,
            prompt_sha256: Some(sha256_text("x")),
            prompt_tokens: Some(1),
            token_ids: Some(vec![1]),
            token_ids_sha256: Some(token_ids_sha256(&[1])),
            config_sha256: Some("cfg".to_string()),
            teacher_forced_token_ids: None,
            teacher_forced_token_ids_sha256: None,
        };
        assert!(parity_fields_required(std::slice::from_ref(&full)).unwrap());
    }

    #[test]
    fn probe_token_ids_are_used_verbatim_and_count_checked() {
        let row = CapturePromptRow {
            problem_id: "p1".to_string(),
            prompt: "ignored".to_string(),
            seed: 1,
            n_predict: 2,
            prompt_sha256: None,
            prompt_tokens: Some(3),
            token_ids: Some(vec![11, 22, 33]),
            token_ids_sha256: Some(token_ids_sha256(&[11, 22, 33])),
            config_sha256: None,
            teacher_forced_token_ids: None,
            teacher_forced_token_ids_sha256: None,
        };
        let (tokens, source) = resolve_prompt_tokens(&row, || {
            panic!("the local tokenizer must not run when probe ids are present")
        })
        .expect("probe ids are used");
        assert_eq!(tokens, vec![11, 22, 33]);
        assert_eq!(source, "probe_token_ids");

        let mut wrong = row;
        wrong.prompt_tokens = Some(4);
        assert!(resolve_prompt_tokens(&wrong, || Ok(vec![1, 2, 3])).is_err());

        let mut tampered = wrong;
        tampered.prompt_tokens = Some(3);
        tampered.token_ids_sha256 = Some("0".repeat(64));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prompts.jsonl");
        std::fs::write(
            &path,
            format!("{}\n", serde_json::to_string(&tampered).unwrap()),
        )
        .unwrap();
        let error = load_prompts(&path, None)
            .expect_err("a changed token-id hash must fail")
            .to_string();
        assert!(error.contains("token_ids_sha256"), "{error}");

        let manual = CapturePromptRow {
            problem_id: "p2".to_string(),
            prompt: "local".to_string(),
            seed: 1,
            n_predict: 2,
            prompt_sha256: None,
            prompt_tokens: Some(2),
            token_ids: None,
            token_ids_sha256: None,
            config_sha256: None,
            teacher_forced_token_ids: None,
            teacher_forced_token_ids_sha256: None,
        };
        let (tokens, source) =
            resolve_prompt_tokens(&manual, || Ok(vec![7, 8])).expect("local tokenizer");
        assert_eq!(tokens, vec![7, 8]);
        assert_eq!(source, "local_tokenizer");
    }

    #[test]
    fn teacher_forced_tokens_hash_and_logprob_work() {
        let mut row = CapturePromptRow {
            problem_id: "tf1".to_string(),
            prompt: "p".to_string(),
            seed: 1,
            n_predict: 2,
            prompt_sha256: None,
            prompt_tokens: None,
            token_ids: None,
            token_ids_sha256: None,
            config_sha256: None,
            teacher_forced_token_ids: Some(vec![4, 5]),
            teacher_forced_token_ids_sha256: Some(token_ids_sha256(&[4, 5])),
        };
        assert_eq!(
            validate_teacher_forced_tokens(&row).unwrap(),
            Some(vec![4, 5])
        );
        row.teacher_forced_token_ids_sha256 = Some("0".repeat(64));
        assert!(validate_teacher_forced_tokens(&row).is_err());

        let lp = token_logprob(&[0.0, 0.0], 0).unwrap();
        assert!((lp - (-2.0_f64.ln())).abs() < 1e-12);
        assert!(token_logprob(&[0.0, 0.0], 2).is_err());
        assert!(token_logprob(&[1.0, f32::NAN], 0).is_err());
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
