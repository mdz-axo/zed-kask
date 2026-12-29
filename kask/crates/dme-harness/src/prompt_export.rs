//! Probe → capture prompt export and parity verification.
//!
//! A capture prompt row must be the probe's rendered prompt, not a
//! re-rendered approximation. `probe` records the exact prompt it sent and
//! its SHA-256; this module exports those bytes with the seed, generation
//! cap, token count and config hash, and verifies an existing prompt file
//! against the probe rows. `dme-capture` validates the same fields before
//! it decodes, so a capture that changes any of them fails closed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::gate;
use crate::receipt::RunRow;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturePromptRow {
    pub problem_id: String,
    /// Fully rendered prompt (the probe's `/apply-template` output).
    pub prompt: String,
    /// The probe row's sampling seed.
    pub seed: u64,
    /// The probe row's generation cap (`cap` is accepted as an alias).
    #[serde(alias = "cap")]
    pub n_predict: u32,
    /// SHA-256 of `prompt`, carried so capture can reject a changed prompt.
    #[serde(default)]
    pub prompt_sha256: Option<String>,
    /// The probe server tokenizer's count for this exact prompt.
    #[serde(default)]
    pub prompt_tokens: Option<u32>,
    /// The server tokenizer's ids for this exact prompt. When present,
    /// capture decodes these verbatim instead of re-tokenizing with its
    /// own llama.cpp build.
    #[serde(default)]
    pub token_ids: Option<Vec<i32>>,
    /// SHA-256 of the token-id sequence, so a capture cannot silently
    /// substitute different ids of the same length.
    #[serde(default)]
    pub token_ids_sha256: Option<String>,
    /// SHA-256 of the probe config embedded in the row.
    #[serde(default)]
    pub config_sha256: Option<String>,
    /// Optional common teacher-forced continuation token IDs (H3 scoped):
    /// when set, `dme-capture` steps through these exact tokens instead of
    /// sampling, keeping generated-step inputs byte-identical across base
    /// and adapter/edited checkpoints and emitting per-token log-probs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teacher_forced_token_ids: Option<Vec<i32>>,
    /// Optional SHA-256 binding over `teacher_forced_token_ids`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teacher_forced_token_ids_sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExportArgs {
    pub rows: PathBuf,
    pub out: PathBuf,
}

#[derive(Debug, Clone)]
pub struct VerifyArgs {
    pub rows: PathBuf,
    pub prompts: PathBuf,
}

fn read_probe_rows(path: &Path) -> Result<Vec<RunRow>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read probe rows {}", path.display()))?;
    let mut rows = Vec::new();
    for (index, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        rows.push(
            serde_json::from_str(line).with_context(|| {
                format!("{} line {}: parse probe row", path.display(), index + 1)
            })?,
        );
    }
    anyhow::ensure!(!rows.is_empty(), "{} has no probe rows", path.display());
    Ok(rows)
}

fn prompt_row(row: &RunRow) -> Result<CapturePromptRow> {
    let prompt = row.rendered_prompt.clone().with_context(|| {
        format!(
            "probe row {} has no rendered_prompt — re-run probe with a current harness",
            row.problem_id
        )
    })?;
    let actual = hkask_types::hashing::sha256_bytes(prompt.as_bytes());
    let recorded = row
        .rendered_prompt_sha256
        .clone()
        .with_context(|| format!("probe row {} has no rendered_prompt_sha256", row.problem_id))?;
    anyhow::ensure!(
        actual == recorded,
        "probe row {} prompt hash does not match its rendered prompt",
        row.problem_id
    );
    let token_ids = row.rendered_prompt_token_ids.clone().with_context(|| {
        format!(
            "probe row {} has no rendered_prompt_token_ids — token parity cannot be exported",
            row.problem_id
        )
    })?;
    let token_count = row.rendered_prompt_tokens.with_context(|| {
        format!(
            "probe row {} has no rendered_prompt_tokens — token parity cannot be exported",
            row.problem_id
        )
    })?;
    anyhow::ensure!(
        token_count as usize == token_ids.len(),
        "probe row {} token count {token_count} != token-id count {}",
        row.problem_id,
        token_ids.len()
    );
    let token_ids_sha256 = row
        .rendered_prompt_token_ids_sha256
        .clone()
        .with_context(|| {
            format!(
                "probe row {} has no rendered_prompt_token_ids_sha256",
                row.problem_id
            )
        })?;
    anyhow::ensure!(
        token_ids_sha256 == crate::receipt::token_ids_sha256(&token_ids),
        "probe row {} token-id hash does not match its ids",
        row.problem_id
    );
    Ok(CapturePromptRow {
        problem_id: row.problem_id.clone(),
        prompt,
        seed: row.seed,
        n_predict: row.cap,
        prompt_sha256: Some(recorded),
        prompt_tokens: Some(token_count),
        token_ids: Some(token_ids),
        token_ids_sha256: Some(token_ids_sha256),
        config_sha256: row.config_sha256.clone(),
        teacher_forced_token_ids: None,
        teacher_forced_token_ids_sha256: None,
    })
}

pub fn export(args: ExportArgs) -> Result<usize> {
    let rows = read_probe_rows(&args.rows)?;
    let mut ids = BTreeSet::new();
    let mut body = String::new();
    for row in &rows {
        anyhow::ensure!(
            ids.insert(row.problem_id.clone()),
            "duplicate problem_id {:?} in probe rows",
            row.problem_id
        );
        body.push_str(&serde_json::to_string(&prompt_row(row)?)?);
        body.push('\n');
    }
    crate::gguf_writer::write_new_file(&args.out, body.as_bytes())?;
    Ok(rows.len())
}

fn read_prompt_rows(path: &Path) -> Result<Vec<CapturePromptRow>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read capture prompts {}", path.display()))?;
    let mut rows = Vec::new();
    for (index, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        rows.push(serde_json::from_str(line).with_context(|| {
            format!(
                "{} line {}: parse capture prompt row",
                path.display(),
                index + 1
            )
        })?);
    }
    Ok(rows)
}

/// Verify an existing capture prompt file against the probe rows: rendered
/// bytes, seed, cap/n_predict, prompt hash, token count and config hash.
pub fn verify(args: VerifyArgs) -> Result<Value> {
    let probe = read_probe_rows(&args.rows)?;
    let prompts = read_prompt_rows(&args.prompts)?;
    anyhow::ensure!(
        probe.len() == prompts.len(),
        "probe rows {} != capture prompt rows {}",
        probe.len(),
        prompts.len()
    );
    let mut by_id = std::collections::BTreeMap::new();
    for row in &prompts {
        anyhow::ensure!(
            by_id.insert(row.problem_id.as_str(), row).is_none(),
            "duplicate capture prompt problem_id {:?}",
            row.problem_id
        );
    }
    let mut seen_probe_ids = std::collections::BTreeSet::new();
    for row in &probe {
        anyhow::ensure!(
            seen_probe_ids.insert(row.problem_id.as_str()),
            "duplicate probe row problem_id {:?}",
            row.problem_id
        );
        let expected = prompt_row(row)?;
        let actual = by_id
            .get(row.problem_id.as_str())
            .with_context(|| format!("capture prompts lack problem_id {}", row.problem_id))?;
        anyhow::ensure!(
            actual.prompt == expected.prompt
                && actual.seed == expected.seed
                && actual.n_predict == expected.n_predict
                && actual.prompt_sha256 == expected.prompt_sha256
                && actual.prompt_tokens == expected.prompt_tokens
                && actual.token_ids == expected.token_ids
                && actual.token_ids_sha256 == expected.token_ids_sha256
                && actual.config_sha256 == expected.config_sha256,
            "capture prompt for {} diverges from the probe row",
            row.problem_id
        );
        let actual_sha = hkask_types::hashing::sha256_bytes(actual.prompt.as_bytes());
        anyhow::ensure!(
            actual.prompt_sha256.as_deref() == Some(actual_sha.as_str()),
            "capture prompt for {} carries a wrong prompt_sha256",
            row.problem_id
        );
        if let Some(ids) = &actual.token_ids {
            anyhow::ensure!(
                actual.prompt_tokens == Some(ids.len() as u32),
                "capture prompt for {} token count does not match its token ids",
                row.problem_id
            );
            anyhow::ensure!(
                actual.token_ids_sha256.as_deref()
                    == Some(crate::receipt::token_ids_sha256(ids).as_str()),
                "capture prompt for {} carries a wrong token_ids_sha256",
                row.problem_id
            );
        }
    }
    Ok(json!({
        "verification": "prompt-parity-verified",
        "rows": probe.len(),
        "probe_rows_sha256": gate::input_sha256(&args.rows)?,
        "capture_prompts_sha256": gate::input_sha256(&args.prompts)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    fn probe_row(id: &str, prompt: &str, seed: u64, cap: u32) -> RunRow {
        let mut value = json!({
            "ts": 1.0, "config": "c", "problem_id": id, "source": "gsm8k-train",
            "gold": "1", "kind": "numeric", "prompt_tokens": 7, "new_tokens": 2,
            "wall_secs": 0.1, "tok_per_sec": 20.0, "hit_limit": false,
            "extracted": "1", "extraction_via": "boxed", "correct": true,
            "label": "correct_complete", "tail_distinct_ratio": 1.0,
            "cap": cap, "seed": seed, "enable_thinking_requested": false,
            "enable_thinking_applied": false,
            "enable_thinking_evidence": {"method":"test","requested_prompt_sha256":"a","alternate_prompt_sha256":"b","template_sensitive":true},
            "presence_penalty_applied": 0.0, "model": "m.gguf", "dtype": "BF16",
            "device": "server", "threads": 0, "kernelize": false,
            "param_count": 1000, "dropped_gen_kwargs": []
        });
        let extra = json!({
            "config_file": {"name":"c"}, "harness": "test", "backend": "test",
            "gguf_sha256": "base", "penalty_last_n": 64, "n_ctx": 128,
            "engine_version": "test", "server_generation_settings": {},
            "rendered_prompt": prompt,
            "rendered_prompt_sha256": hkask_types::hashing::sha256_bytes(prompt.as_bytes()),
            "rendered_prompt_tokens": 3,
            "rendered_prompt_token_ids": [11, 22, 33],
            "rendered_prompt_token_ids_sha256": crate::receipt::token_ids_sha256(&[11, 22, 33]),
            "config_sha256": "cfg"
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    }

    fn write_rows(path: &Path, rows: &[RunRow]) {
        let mut body = String::new();
        for row in rows {
            body.push_str(&serde_json::to_string(row).unwrap());
            body.push('\n');
        }
        std::fs::write(path, body).unwrap();
    }

    #[test]
    fn export_refuses_rows_without_token_ids() {
        let dir = TempDir::new("prompt-export-old-row");
        let rows = dir.path().join("rows.jsonl");
        let mut row = probe_row("p1", "rendered", 42, 64);
        row.rendered_prompt_token_ids = None;
        write_rows(&rows, &[row]);
        let error = export(ExportArgs {
            rows,
            out: dir.path().join("prompts.jsonl"),
        })
        .expect_err("a row without token ids cannot be exported")
        .to_string();
        assert!(error.contains("token parity"), "{error}");
    }

    #[test]
    fn export_round_trips_and_any_changed_field_fails_closed() {
        let dir = TempDir::new("prompt-export");
        let rows = dir.path().join("rows.jsonl");
        let prompts = dir.path().join("prompts.jsonl");
        write_rows(
            &rows,
            &[
                probe_row("p1", "rendered one", 42, 64),
                probe_row("p2", "rendered two", 43, 64),
            ],
        );
        let n = export(ExportArgs {
            rows: rows.clone(),
            out: prompts.clone(),
        })
        .expect("export");
        assert_eq!(n, 2);
        let verified = verify(VerifyArgs {
            rows: rows.clone(),
            prompts: prompts.clone(),
        })
        .expect("parity verifies");
        assert_eq!(verified["verification"], "prompt-parity-verified");

        let original = std::fs::read_to_string(&prompts).unwrap();
        for (what, changed) in [
            ("prompt", original.replace("rendered one", "rendered ONE")),
            ("seed", original.replace("\"seed\":42", "\"seed\":43")),
            (
                "cap",
                original.replace("\"n_predict\":64", "\"n_predict\":65"),
            ),
            (
                "token count",
                original.replace("\"prompt_tokens\":3", "\"prompt_tokens\":4"),
            ),
            (
                "config hash",
                original.replace("\"config_sha256\":\"cfg\"", "\"config_sha256\":\"other\""),
            ),
            (
                "prompt hash",
                original.replace(
                    &hkask_types::hashing::sha256_bytes(b"rendered one"),
                    &"0".repeat(64),
                ),
            ),
            ("token ids", original.replace("[11,22,33]", "[11,22,34]")),
            (
                "token id hash",
                original.replace(
                    &crate::receipt::token_ids_sha256(&[11, 22, 33]),
                    &"0".repeat(64),
                ),
            ),
        ] {
            std::fs::write(&prompts, &changed).unwrap();
            assert!(
                verify(VerifyArgs {
                    rows: rows.clone(),
                    prompts: prompts.clone(),
                })
                .is_err(),
                "changing {what} must fail closed"
            );
        }
    }
}
