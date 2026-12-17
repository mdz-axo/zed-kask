//! Verified capture-manifest reader — the one gate between capture files
//! and `contrast`/`convert`.
//!
//! A capture directory is consumable only when its `capture-receipt.json`
//! says `status = "ok"` and binds the exact `manifest.jsonl` bytes. This
//! closes the failure mode where a capture run dies after publishing the
//! prompt phase: the partial files remain on disk for diagnosis, but no
//! downstream consumer can mistake them for a complete trajectory.
//!
//! The module owns only the manifest/receipt contract. Callers still own
//! the numerical checks over the referenced capture files.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct CaptureRow {
    pub problem_id: String,
    pub site: String,
    pub layer: u32,
    pub rows: usize,
    pub row_elements: usize,
    pub file: String,
    #[serde(default)]
    pub model_sha256: Option<String>,
    #[serde(default)]
    pub prompt_sha256: Option<String>,
    #[serde(default)]
    pub prompt_tokens: Option<u32>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub n_predict: Option<u32>,
    #[serde(default)]
    pub config_sha256: Option<String>,
    #[serde(default)]
    pub token_source: Option<String>,
    #[serde(default)]
    pub lora_adapter_sha256: Option<String>,
    #[serde(default)]
    pub lora_adapter_scale: Option<f32>,
}

fn safe_capture_file(file: &str) -> bool {
    !file.is_empty()
        && !file.starts_with('.')
        && !file.contains('\0')
        && Path::new(file)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        && Path::new(file).components().count() == 1
}

/// Read a manifest only after its sibling receipt has admitted it.
///
/// The receipt must be `status: "ok"`, carry the manifest's row count and
/// bind the exact manifest bytes by SHA-256. Rows must also be structurally
/// consumable: positive dimensions and a filename that cannot escape the
/// capture directory.
pub fn read_manifest(manifest_path: &Path) -> Result<Vec<CaptureRow>> {
    let dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let receipt_path = dir.join("capture-receipt.json");
    let receipt_raw = std::fs::read_to_string(&receipt_path)
        .with_context(|| format!("read capture receipt {}", receipt_path.display()))?;
    let receipt: serde_json::Value =
        serde_json::from_str(&receipt_raw).context("parse capture receipt")?;
    anyhow::ensure!(
        receipt.get("status").and_then(|v| v.as_str()) == Some("ok"),
        "capture set {} is not admitted: status is not ok",
        dir.display()
    );

    let manifest_bytes = std::fs::read(manifest_path)
        .with_context(|| format!("read capture manifest {}", manifest_path.display()))?;
    let actual_sha256 = hkask_types::hashing::sha256_bytes(&manifest_bytes);
    anyhow::ensure!(
        receipt.get("manifest_sha256").and_then(|v| v.as_str()) == Some(actual_sha256.as_str()),
        "capture manifest {} does not match the receipt's manifest_sha256",
        manifest_path.display()
    );

    let raw = String::from_utf8(manifest_bytes).context("capture manifest is not UTF-8")?;
    let mut rows: Vec<CaptureRow> = Vec::new();
    for (index, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        rows.push(
            serde_json::from_str(line)
                .with_context(|| format!("parse {} line {}", manifest_path.display(), index + 1))?,
        );
    }
    anyhow::ensure!(
        !rows.is_empty(),
        "empty capture manifest {}",
        manifest_path.display()
    );
    if let Some(declared) = receipt.get("manifest_rows").and_then(|v| v.as_u64()) {
        anyhow::ensure!(
            declared == rows.len() as u64,
            "capture receipt declares {declared} rows, manifest has {}",
            rows.len()
        );
    }

    let mut model_hashes = BTreeSet::new();
    let mut adapter_bindings = BTreeSet::new();
    for row in &rows {
        anyhow::ensure!(
            row.rows > 0 && row.row_elements > 0,
            "capture {} has zero rows or row_elements",
            row.file
        );
        anyhow::ensure!(
            safe_capture_file(&row.file),
            "capture filename {:?} escapes the capture directory",
            row.file
        );
        if let Some(hash) = &row.model_sha256 {
            model_hashes.insert(hash.as_str());
        }
        match (&row.lora_adapter_sha256, row.lora_adapter_scale) {
            (Some(sha), Some(scale)) => {
                anyhow::ensure!(
                    !sha.is_empty() && scale.is_finite(),
                    "capture {} has an invalid LoRA adapter binding",
                    row.file
                );
                adapter_bindings.insert(Some((sha.as_str(), scale.to_bits())));
            }
            (None, None) => {
                adapter_bindings.insert(None);
            }
            _ => anyhow::bail!(
                "capture {} has an incomplete LoRA adapter binding",
                row.file
            ),
        }
    }
    anyhow::ensure!(
        model_hashes.len() <= 1,
        "capture manifest mixes model_sha256 values"
    );
    anyhow::ensure!(
        adapter_bindings.len() <= 1,
        "capture manifest mixes LoRA adapter bindings"
    );
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_row() -> String {
        let row = serde_json::json!({
            "problem_id": "p1", "site": "ffn_out", "layer": 15,
            "rows": 1, "row_elements": 2, "file": "p1.step.1.ffn_out-15.f32",
            "model_sha256": "model-a"
        });
        format!("{row}\n")
    }

    fn seal(dir: &Path, manifest: &str, status: &str) {
        std::fs::write(dir.join("manifest.jsonl"), manifest).unwrap();
        let receipt = serde_json::json!({
            "status": status,
            "manifest_rows": manifest.lines().count(),
            "manifest_sha256": hkask_types::hashing::sha256_bytes(manifest.as_bytes()),
        });
        std::fs::write(
            dir.join("capture-receipt.json"),
            serde_json::to_vec_pretty(&receipt).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn admits_only_receipt_bound_successful_manifests() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = write_row();
        seal(dir.path(), &manifest, "ok");
        let rows = read_manifest(&dir.path().join("manifest.jsonl")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].model_sha256.as_deref(), Some("model-a"));

        seal(dir.path(), &manifest, "failed");
        assert!(read_manifest(&dir.path().join("manifest.jsonl")).is_err());

        seal(dir.path(), &manifest, "ok");
        std::fs::write(
            dir.path().join("manifest.jsonl"),
            format!("{manifest}{manifest}"),
        )
        .unwrap();
        assert!(read_manifest(&dir.path().join("manifest.jsonl")).is_err());
    }

    #[test]
    fn rejects_escaping_capture_filenames() {
        assert!(safe_capture_file("p1.step.1.ffn_out-15.f32"));
        assert!(!safe_capture_file("../escape.f32"));
        assert!(!safe_capture_file("nested/file.f32"));
        assert!(!safe_capture_file(".hidden.f32"));
    }

    #[test]
    fn rejects_incomplete_or_mixed_adapter_bindings() {
        let dir = tempfile::tempdir().unwrap();
        let row = |sha: Option<&str>, scale: Option<f32>| {
            let mut value = serde_json::json!({
                "problem_id": "p1", "site": "ffn_out", "layer": 15,
                "rows": 1, "row_elements": 2, "file": "p1.step.1.ffn_out-15.f32",
                "model_sha256": "model-a"
            });
            if let Some(sha) = sha {
                value["lora_adapter_sha256"] = serde_json::json!(sha);
            }
            if let Some(scale) = scale {
                value["lora_adapter_scale"] = serde_json::json!(scale);
            }
            format!("{value}\n")
        };
        let complete = row(Some("adapter-a"), Some(1.0));
        seal(dir.path(), &complete, "ok");
        assert!(read_manifest(&dir.path().join("manifest.jsonl")).is_ok());

        seal(dir.path(), &row(Some("adapter-a"), None), "ok");
        assert!(read_manifest(&dir.path().join("manifest.jsonl")).is_err());

        let mixed = format!(
            "{}{}",
            row(Some("adapter-a"), Some(1.0)),
            row(Some("adapter-b"), Some(1.0))
        );
        seal(dir.path(), &mixed, "ok");
        assert!(read_manifest(&dir.path().join("manifest.jsonl")).is_err());

        for mixed in [
            format!("{}{}", complete, row(None, None)),
            format!("{}{}", row(None, None), complete),
        ] {
            seal(dir.path(), &mixed, "ok");
            assert!(read_manifest(&dir.path().join("manifest.jsonl")).is_err());
        }
    }
}
