//! The DME-1S conformance producer.
//!
//! Zero-shot and few-shot probe rows are ordinary measured `probe` rows
//! whose config names `conformance_arm`. This module labels each row,
//! counts conforming answers per arm, and runs the skill's existing
//! DME-1S Lisp gate over the two measured shares. The route is computed,
//! never hand-classified.
//!
//! The conformance rule is the skill's original instrument and is stated
//! here as an operationalization: a conforming answer is one the probe
//! graded `correct_complete`. It is not a published anchor metric.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::ConformanceArm;
use crate::gate::{self, MAX_DEPTH, MAX_STEPS};
use crate::receipt::RunRow;

pub const CONFORMANCE_RULE: &str = "correct_complete-v1";
pub const CONFORMANCE_RULE_DEFINITION: &str = "a conforming answer is a probe row whose measured label is correct_complete; \
     zero-shot and few-shot arms are separate probe runs over the same problem ids";
pub const CONFORMANCE_RULE_PROVENANCE: &str = "DME-1S original instrument (direct-model-edit SKILL.md); operationalized as \
     correct_complete for this producer; novel/exploratory, not an anchor-published metric";

#[derive(Debug, Clone)]
pub struct ConformanceArgs {
    pub zero_shot_rows: PathBuf,
    pub few_shot_rows: PathBuf,
    pub out: PathBuf,
    pub gates_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConformanceRow {
    pub problem_id: String,
    pub arm: ConformanceArm,
    pub conforming: bool,
    pub source_label: String,
    pub seed: u64,
    pub gold: String,
    pub prompt_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArmReport {
    pub arm: ConformanceArm,
    pub samples: usize,
    pub conforming: usize,
    pub share: f64,
    pub config_sha256: String,
    pub gguf_sha256: String,
    pub model_binding_sha256: Option<String>,
    pub rows: Vec<ConformanceRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConformanceReport {
    pub producer: String,
    pub rule: String,
    pub rule_definition: String,
    pub rule_provenance: String,
    pub arms: Vec<ArmReport>,
    pub route: Value,
    pub provenance: Value,
}

fn read_rows(path: &Path, arm: ConformanceArm) -> Result<Vec<RunRow>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("read probe rows {}", path.display()))?;
    let mut rows = Vec::new();
    let mut ids = BTreeSet::new();
    for (index, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: RunRow = serde_json::from_str(line)
            .with_context(|| format!("{} line {}: parse probe row", path.display(), index + 1))?;
        anyhow::ensure!(
            row.conformance_arm == Some(arm),
            "{} line {}: conformance_arm is {:?}, expected {arm:?} — a conformance \
             arm must be measured with its config, not relabelled here",
            path.display(),
            index + 1,
            row.conformance_arm
        );
        anyhow::ensure!(
            row.config_sha256.is_some(),
            "{} line {}: no config_sha256 — the arm cannot be bound to its run config",
            path.display(),
            index + 1
        );
        anyhow::ensure!(
            ids.insert(row.problem_id.clone()),
            "{} line {}: duplicate problem_id {:?}",
            path.display(),
            index + 1,
            row.problem_id
        );
        rows.push(row);
    }
    anyhow::ensure!(!rows.is_empty(), "{} has no rows", path.display());
    Ok(rows)
}

fn arm_report(arm: ConformanceArm, rows: &[RunRow]) -> Result<ArmReport> {
    let mut config_hashes: BTreeSet<String> = BTreeSet::new();
    let mut out_rows = Vec::with_capacity(rows.len());
    let mut conforming = 0usize;
    for row in rows {
        let is_conforming = row.label == "correct_complete";
        conforming += usize::from(is_conforming);
        if let Some(hash) = &row.config_sha256 {
            config_hashes.insert(hash.clone());
        }
        out_rows.push(ConformanceRow {
            problem_id: row.problem_id.clone(),
            arm,
            conforming: is_conforming,
            source_label: row.label.clone(),
            seed: row.seed,
            gold: row.gold.clone(),
            prompt_sha256: row.rendered_prompt_sha256.clone(),
        });
    }
    let samples = rows.len();
    anyhow::ensure!(
        config_hashes.len() == 1,
        "{arm:?} rows carry {} config hashes — an arm must be one run config",
        config_hashes.len()
    );
    let model_hashes: BTreeSet<&str> = rows.iter().map(|r| r.gguf_sha256.as_str()).collect();
    anyhow::ensure!(
        model_hashes.len() == 1,
        "{arm:?} rows carry {} base-model hashes",
        model_hashes.len()
    );
    let bindings: BTreeSet<Option<&str>> = rows
        .iter()
        .map(|r| r.model_binding_sha256.as_deref())
        .collect();
    anyhow::ensure!(
        bindings.len() == 1,
        "{arm:?} rows carry mixed model bindings"
    );
    Ok(ArmReport {
        arm,
        samples,
        conforming,
        share: conforming as f64 / samples as f64,
        config_sha256: config_hashes.into_iter().next().expect("one hash"),
        gguf_sha256: model_hashes
            .into_iter()
            .next()
            .expect("one model")
            .to_string(),
        model_binding_sha256: bindings
            .into_iter()
            .next()
            .expect("one binding")
            .map(str::to_string),
        rows: out_rows,
    })
}

fn pair_arms(zero: &[RunRow], few: &[RunRow]) -> Result<()> {
    anyhow::ensure!(
        zero.len() == few.len(),
        "arm sample counts differ: zero-shot {}, few-shot {}",
        zero.len(),
        few.len()
    );
    let z: BTreeMap<&str, &RunRow> = zero.iter().map(|r| (r.problem_id.as_str(), r)).collect();
    let f: BTreeMap<&str, &RunRow> = few.iter().map(|r| (r.problem_id.as_str(), r)).collect();
    anyhow::ensure!(
        z.keys().collect::<BTreeSet<_>>() == f.keys().collect::<BTreeSet<_>>(),
        "the two arms do not cover the same problem ids"
    );
    for id in z.keys() {
        let (a, b) = (z[id], f[id]);
        anyhow::ensure!(
            a.seed == b.seed && a.gold == b.gold && a.cap == b.cap,
            "problem {id}: seed/gold/cap differ between conformance arms"
        );
        anyhow::ensure!(
            a.gguf_sha256 == b.gguf_sha256
                && a.model_binding_sha256 == b.model_binding_sha256
                && a.engine_version == b.engine_version,
            "problem {id}: base model, adapter binding or engine differs between arms"
        );
    }
    Ok(())
}

pub fn run(args: &ConformanceArgs) -> Result<ConformanceReport> {
    let zero = read_rows(&args.zero_shot_rows, ConformanceArm::ZeroShot)?;
    let few = read_rows(&args.few_shot_rows, ConformanceArm::FewShot)?;
    pair_arms(&zero, &few)?;
    let zero_report = arm_report(ConformanceArm::ZeroShot, &zero)?;
    let few_report = arm_report(ConformanceArm::FewShot, &few)?;
    let samples = zero_report.samples;

    let env = json!({
        "zero_shot_conformance": zero_report.share,
        "few_shot_conformance": few_report.share,
        "conformance_sample": samples,
    });
    let form_path = args.gates_dir.join("dme-1s.lisp");
    let form = std::fs::read_to_string(&form_path)
        .with_context(|| format!("read {}", form_path.display()))?;
    let route = hkask_lisp::eval_sandboxed_with_budget(&form, &env, MAX_STEPS, MAX_DEPTH)
        .map_err(|error| anyhow::anyhow!("DME-1S evaluation refused: {error}"))?;
    let report = ConformanceReport {
        producer: format!("dme-harness-rust/{} conformance", env!("CARGO_PKG_VERSION")),
        rule: CONFORMANCE_RULE.into(),
        rule_definition: CONFORMANCE_RULE_DEFINITION.into(),
        rule_provenance: CONFORMANCE_RULE_PROVENANCE.into(),
        arms: vec![zero_report, few_report],
        route,
        provenance: json!({
            "zero_shot_rows": {
                "path": args.zero_shot_rows.display().to_string(),
                "sha256": gate::input_sha256(&args.zero_shot_rows)?,
            },
            "few_shot_rows": {
                "path": args.few_shot_rows.display().to_string(),
                "sha256": gate::input_sha256(&args.few_shot_rows)?,
            },
            "gate_form": {
                "path": form_path.display().to_string(),
                "sha256": gate::input_sha256(&form_path)?,
            },
            "route_env": env,
            "route_gate": "dme-1s.lisp via hkask-lisp",
        }),
    };
    crate::gguf_writer::write_new_file(&args.out, &serde_json::to_vec_pretty(&report)?)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    fn write_rows(path: &Path, arm: ConformanceArm, correct: usize, n: usize, seed_shift: u64) {
        let mut body = String::new();
        for i in 0..n {
            let id = format!("p{i}");
            let is_correct = i < correct;
            let mut row = json!({
                "ts": 1.0, "problem_id": id, "gold": "1", "prompt_tokens": 5,
                "new_tokens": 2, "wall_secs": 0.1, "tok_per_sec": 20.0,
                "hit_limit": false, "extracted": "1", "extraction_via": "boxed",
                "correct": is_correct,
                "label": if is_correct { "correct_complete" } else { "wrong_complete" },
                "tail_distinct_ratio": 1.0, "seed": 100 + i as u64 + seed_shift,
                "cap": 64, "enable_thinking_requested": false,
                "enable_thinking_applied": false,
                "enable_thinking_evidence": {"method":"test","requested_prompt_sha256":"a","alternate_prompt_sha256":"b","template_sensitive":true},
                "presence_penalty_applied": 0.0, "model": "m.gguf",
                "dtype": "BF16", "device": "server", "threads": 0,
                "kernelize": false, "param_count": 1000, "dropped_gen_kwargs": [],
                "config": "c", "source": "gsm8k-train", "kind": "numeric"
            });
            let extra = json!({
                "config_file": {"name":"c","label":"l","enable_thinking":false,"temperature":0.0,"top_p":1.0,"top_k":1,"min_p":0.0,"presence_penalty":0.0,"repetition_penalty":1.0},
                "harness": "test", "backend": "test", "gguf_sha256": "base",
                "penalty_last_n": 64, "n_ctx": 128, "engine_version": "test",
                "server_generation_settings": {"temperature":0.0,"top_p":1.0,"top_k":1,"min_p":0.0,"presence_penalty":0.0,"repeat_penalty":1.0,"repeat_last_n":64,"n_predict":64,"seed":100+i},
                "rendered_prompt_sha256": format!("prompt-{arm:?}-{i}"),
                "config_sha256": format!("cfg-{arm:?}"),
                "conformance_arm": arm,
            });
            row.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            body.push_str(&serde_json::to_string(&row).unwrap());
            body.push('\n');
        }
        std::fs::write(path, body).unwrap();
    }

    fn args(dir: &TempDir, zero: &Path, few: &Path) -> ConformanceArgs {
        ConformanceArgs {
            zero_shot_rows: zero.to_path_buf(),
            few_shot_rows: few.to_path_buf(),
            out: dir.path().join("conformance.json"),
            gates_dir: gate::default_gates_dir(),
        }
    }

    #[test]
    fn labels_counts_and_route_are_machine_produced() {
        let dir = TempDir::new("conformance-unlock");
        let zero = dir.path().join("zero.jsonl");
        let few = dir.path().join("few.jsonl");
        write_rows(&zero, ConformanceArm::ZeroShot, 1, 10, 0);
        write_rows(&few, ConformanceArm::FewShot, 8, 10, 0);
        let report = run(&args(&dir, &zero, &few)).expect("conformance runs");
        assert_eq!(report.route, json!("skill-unlock-route"));
        assert_eq!(report.arms[0].samples, 10);
        assert_eq!(report.arms[0].conforming, 1);
        assert_eq!(report.arms[1].conforming, 8);
        assert!(report.arms[0].rows.iter().any(|r| !r.conforming));
        assert!(
            report.arms[0]
                .rows
                .iter()
                .all(|r| r.arm == ConformanceArm::ZeroShot)
        );
        assert_eq!(report.provenance["route_env"]["conformance_sample"], 10);
        assert!(
            report.provenance["zero_shot_rows"]["sha256"]
                .as_str()
                .is_some_and(|s| s.len() == 64)
        );
    }

    #[test]
    fn skill_present_when_both_arms_conform() {
        let dir = TempDir::new("conformance-present");
        let zero = dir.path().join("zero.jsonl");
        let few = dir.path().join("few.jsonl");
        write_rows(&zero, ConformanceArm::ZeroShot, 8, 10, 0);
        write_rows(&few, ConformanceArm::FewShot, 8, 10, 0);
        let report = run(&args(&dir, &zero, &few)).expect("conformance runs");
        assert_eq!(report.route, json!("skill-present-not-suppressed"));
    }

    #[test]
    fn mixed_config_and_model_bindings_are_refused() {
        let dir = TempDir::new("conformance-bindings");
        let zero = dir.path().join("zero.jsonl");
        let few = dir.path().join("few.jsonl");
        write_rows(&zero, ConformanceArm::ZeroShot, 1, 10, 0);
        write_rows(&few, ConformanceArm::FewShot, 8, 10, 0);

        let mut raw = std::fs::read_to_string(&zero).unwrap();
        raw = raw.replacen(
            "\"config_sha256\":\"cfg-ZeroShot\"",
            "\"config_sha256\":\"other\"",
            1,
        );
        std::fs::write(&zero, raw).unwrap();
        let error = run(&args(&dir, &zero, &few))
            .expect_err("mixed config hashes refuse")
            .to_string();
        assert!(error.contains("config hashes"), "{error}");

        write_rows(&zero, ConformanceArm::ZeroShot, 1, 10, 0);
        let mut raw = std::fs::read_to_string(&few).unwrap();
        raw = raw.replace(
            "\"gguf_sha256\":\"base\"",
            "\"gguf_sha256\":\"other-model\"",
        );
        std::fs::write(&few, raw).unwrap();
        let error = run(&args(&dir, &zero, &few))
            .expect_err("different base models refuse")
            .to_string();
        assert!(error.contains("base model"), "{error}");
    }

    #[test]
    fn mismatched_ids_and_unlabelled_arms_are_refused() {
        let dir = TempDir::new("conformance-refusals");
        let zero = dir.path().join("zero.jsonl");
        let few = dir.path().join("few.jsonl");
        write_rows(&zero, ConformanceArm::ZeroShot, 1, 10, 0);
        write_rows(&few, ConformanceArm::FewShot, 8, 9, 0);
        let error = run(&args(&dir, &zero, &few))
            .expect_err("different arm sizes refuse")
            .to_string();
        assert!(error.contains("sample counts differ"), "{error}");

        write_rows(&few, ConformanceArm::FewShot, 8, 10, 1);
        let error = run(&args(&dir, &zero, &few))
            .expect_err("different seeds refuse")
            .to_string();
        assert!(error.contains("seed/gold/cap"), "{error}");

        // Remove the arm label: the producer must not relabel it.
        let mut raw = std::fs::read_to_string(&zero).unwrap();
        raw = raw.replace(",\"conformance_arm\":\"zero_shot\"", "");
        std::fs::write(&zero, raw).unwrap();
        let error = run(&args(&dir, &zero, &few))
            .expect_err("missing arm label refuses")
            .to_string();
        assert!(error.contains("conformance_arm"), "{error}");
    }
}
