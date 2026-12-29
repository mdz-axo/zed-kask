//! Deterministic `zk-ref-open` → Zotero item manifest projector with fail-closed D10 checks.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::types::{PublishItemPayload, ZoteroError};

/// The 8 allowlisted D10 license classes enforced fail-closed by `zk-ref-license-gate.sh`.
pub const D10_ALLOWLIST: &[&str] = &[
    "public_domain",
    "cc_open",
    "arxiv_nonexclusive",
    "w3c_ietf_open",
    "open_project_docs",
    "vendored_ontology_mirror",
    "operator_owned",
    "vatican_free_use",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestBuildSummary {
    pub run_id: String,
    pub census_path: String,
    pub total_items: usize,
    pub with_url: usize,
    pub by_item_type: BTreeMap<String, usize>,
    pub items: Vec<PublishItemPayload>,
}

#[derive(Debug, Deserialize)]
struct ManifestFile {
    entries: Vec<ManifestEntry>,
}

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    title: Option<String>,
    authors: Option<String>,
    year: Option<Value>,
    #[serde(rename = "type")]
    kind: Option<String>,
    identifiers: Option<ManifestIdentifiers>,
    file: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ManifestIdentifiers {
    arxiv: Option<String>,
    doi: Option<String>,
    #[serde(default)]
    urls: Vec<String>,
}

struct AcqRow {
    url: String,
}

/// Build the full 1:1 Zotero item manifest for the active `zk-ref-open` census.
///
/// Enforces fail-closed D10 allowlist checks on every census entry so no
/// unallowlisted source can ever be projected into a Zotero publish batch.
pub fn build_zk_ref_open_manifest(
    artifacts_dir: &Path,
    bundle_json_path: &Path,
    collection_key: Option<&str>,
) -> Result<ManifestBuildSummary, ZoteroError> {
    let bundle_raw = fs::read_to_string(bundle_json_path).map_err(|e| {
        ZoteroError::Io(format!(
            "read bundle.json {}: {e}",
            bundle_json_path.display()
        ))
    })?;
    let bundle_val: Value = serde_json::from_str(&bundle_raw)
        .map_err(|e| ZoteroError::InvalidConfig(format!("parse bundle.json: {e}")))?;
    let run_id = bundle_val
        .get("run_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ZoteroError::InvalidConfig("bundle.json missing run_id".to_string()))?
        .to_string();

    let run_records_dir = resolve_run_records_dir(artifacts_dir, &run_id)?;
    let pool_dir = artifacts_dir.join("zk-reference-open");

    let census_path = find_latest_census(&run_records_dir)?;
    let lmap_path = run_records_dir.join("license-map-zkref-open.tsv");
    let manifest_path = pool_dir.join("sources").join("MANIFEST.json");
    let acq_path = pool_dir.join("ACQUISITIONS.tsv");

    let census_rows = parse_census(&census_path)?;
    let license_map = parse_license_map(&lmap_path)?;
    let manifest_map = parse_manifest(&manifest_path)?;
    let acq_map = parse_acquisitions(&acq_path)?;

    let mut violations = Vec::new();
    let mut items = Vec::with_capacity(census_rows.len());
    let mut by_item_type: BTreeMap<String, usize> = BTreeMap::new();
    let mut with_url = 0usize;

    for (sha, file) in census_rows {
        let license = match license_map.get(&file) {
            Some(lic) if D10_ALLOWLIST.contains(&lic.as_str()) => lic.clone(),
            Some(lic) => {
                violations.push(format!("{file}: disallowed license '{lic}'"));
                continue;
            }
            None => {
                violations.push(format!("{file}: missing from license-map-zkref-open.tsv"));
                continue;
            }
        };

        let m_entry = manifest_map.get(&file);
        let a_entry = acq_map.get(&file);

        let title = resolve_title(&file, m_entry, &pool_dir.join("sources").join(&file));
        let url = resolve_url(&file, m_entry, a_entry);
        let doi = m_entry
            .and_then(|e| e.identifiers.as_ref())
            .and_then(|id| id.doi.clone())
            .unwrap_or_default();
        let m_kind = m_entry.and_then(|e| e.kind.as_deref()).unwrap_or("");
        let item_type = infer_item_type(&file, m_kind, &url, &doi);
        let creators = m_entry
            .and_then(|e| e.authors.as_deref())
            .map(parse_creators)
            .unwrap_or_default();
        let date = m_entry
            .and_then(|e| e.year.as_ref())
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();

        if !url.is_empty() {
            with_url += 1;
        }
        *by_item_type.entry(item_type.to_string()).or_insert(0) += 1;

        let extra = format!(
            "zk-ref-open-source: {file}\nzk-ref-open-sha256: {sha}\nzk-ref-open-license: {license}\nzk-ref-open-run: {run_id}"
        );
        let collections: Vec<String> = collection_key
            .map(|k| vec![k.to_string()])
            .unwrap_or_default();

        let mut zotero_data = json!({
            "itemType": item_type,
            "title": title,
            "creators": creators,
            "date": date,
            "url": url,
            "extra": extra,
            "tags": [
                { "tag": "zk-ref-open" },
                { "tag": format!("d10:{license}") }
            ],
            "collections": collections,
        });
        if item_type == "journalArticle" && !doi.is_empty() {
            if let Some(obj) = zotero_data.as_object_mut() {
                obj.insert("DOI".to_string(), Value::String(doi));
            }
        }

        items.push(PublishItemPayload {
            source_key: file,
            sha256: sha,
            license,
            zotero_data,
        });
    }

    if !violations.is_empty() {
        return Err(ZoteroError::LicenseGateRejected { violations });
    }

    Ok(ManifestBuildSummary {
        run_id,
        census_path: census_path.display().to_string(),
        total_items: items.len(),
        with_url,
        by_item_type,
        items,
    })
}

fn resolve_run_records_dir(
    artifacts_dir: &Path,
    run_id: &str,
) -> Result<std::path::PathBuf, ZoteroError> {
    let root = artifacts_dir.join("corpus-mcp").join("run-records");
    if !run_id.is_empty()
        && !run_id.contains("..")
        && !run_id.contains('/')
        && !run_id.contains('\\')
    {
        let by_run_id = root.join(run_id);
        if by_run_id.is_dir() {
            return Ok(by_run_id);
        }
    }

    let entries = fs::read_dir(&root)
        .map_err(|e| ZoteroError::Io(format!("read_dir {}: {e}", root.display())))?;
    let mut candidates: Vec<(String, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("zk-ref-open-") {
            candidates.push((name, path));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates
        .into_iter()
        .next()
        .map(|(_, p)| p)
        .ok_or_else(|| {
            ZoteroError::NotFound(format!(
                "no zk-ref-open-* run-records directory found under {}",
                root.display()
            ))
        })
}

fn find_latest_census(run_records_dir: &Path) -> Result<std::path::PathBuf, ZoteroError> {
    let entries = fs::read_dir(run_records_dir)
        .map_err(|e| ZoteroError::Io(format!("read_dir {}: {e}", run_records_dir.display())))?;
    let mut best: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("census-zkref-open-sha256.")
            && name.contains("-with-manifest-")
            && name.ends_with(".txt")
        {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                best = Some((mtime, entry.path()));
            }
        }
    }
    best.map(|(_, p)| p).ok_or_else(|| {
        ZoteroError::NotFound(format!(
            "no active census-zkref-open-sha256.*-with-manifest-*.txt in {}",
            run_records_dir.display()
        ))
    })
}

fn parse_census(path: &Path) -> Result<Vec<(String, String)>, ZoteroError> {
    let raw = fs::read_to_string(path)
        .map_err(|e| ZoteroError::Io(format!("read census {}: {e}", path.display())))?;
    let mut rows = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((sha, file)) = trimmed.split_once("  ") {
            rows.push((sha.trim().to_string(), file.trim().to_string()));
        }
    }
    Ok(rows)
}

fn parse_license_map(path: &Path) -> Result<HashMap<String, String>, ZoteroError> {
    let raw = fs::read_to_string(path)
        .map_err(|e| ZoteroError::Io(format!("read license map {}: {e}", path.display())))?;
    let mut map = HashMap::new();
    for line in raw.lines() {
        let mut parts = line.split('\t');
        if let (Some(src), Some(lic)) = (parts.next(), parts.next()) {
            if src != "source" && !src.is_empty() {
                map.insert(src.trim().to_string(), lic.trim().to_string());
            }
        }
    }
    Ok(map)
}

fn parse_manifest(path: &Path) -> Result<HashMap<String, ManifestEntry>, ZoteroError> {
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| ZoteroError::Io(format!("read MANIFEST.json {}: {e}", path.display())))?;
    let parsed: ManifestFile = serde_json::from_str(&raw)
        .map_err(|e| ZoteroError::InvalidConfig(format!("parse MANIFEST.json: {e}")))?;
    let mut map = HashMap::new();
    for entry in parsed.entries {
        if let Some(ref f) = entry.file {
            if let Some(base) = f.rsplit('/').next() {
                map.insert(base.to_string(), entry);
            }
        }
    }
    Ok(map)
}

fn parse_acquisitions(path: &Path) -> Result<HashMap<String, AcqRow>, ZoteroError> {
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| ZoteroError::Io(format!("read ACQUISITIONS.tsv {}: {e}", path.display())))?;
    let mut map = HashMap::new();
    for line in raw.lines().skip(1) {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() >= 3 && !cols[1].is_empty() {
            map.insert(
                cols[1].trim().to_string(),
                AcqRow {
                    url: cols[2].trim().to_string(),
                },
            );
        }
    }
    Ok(map)
}

fn resolve_title(file: &str, m: Option<&ManifestEntry>, source_path: &Path) -> String {
    if let Some(t) = m
        .and_then(|e| e.title.as_deref())
        .filter(|t| !t.trim().is_empty())
    {
        return t.trim().to_string();
    }
    if file.ends_with(".md") {
        if let Some(t) = extract_markdown_title(source_path) {
            return t;
        }
    }
    titlecase_slug(file)
}

fn extract_markdown_title(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let mut lines = raw.lines();
    let first = lines.next()?;
    if first.trim() == "---" {
        for line in lines {
            if line.trim() == "---" {
                break;
            }
            if let Some(rest) = line.strip_prefix("title:") {
                let cleaned = rest.trim().trim_matches('"').trim_matches('\'').trim();
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
        }
    } else if let Some(rest) = first.strip_prefix("# ") {
        let cleaned = rest.trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    None
}

fn titlecase_slug(file: &str) -> String {
    let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
    let no_num = stem
        .split_once('.')
        .filter(|(p, _)| p.chars().all(|c| c.is_ascii_digit()))
        .map(|(_, rest)| rest)
        .unwrap_or(stem);
    let no_carrier = no_num.strip_suffix("-carrier-wikipedia").unwrap_or(no_num);
    no_carrier
        .split(|c| c == '-' || c == '_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_url(file: &str, m: Option<&ManifestEntry>, a: Option<&AcqRow>) -> String {
    if let Some(id) = m.and_then(|e| e.identifiers.as_ref()) {
        if let Some(first_url) = id.urls.first().filter(|u| !u.is_empty()) {
            return first_url.clone();
        }
        if let Some(arxiv) = id.arxiv.as_deref().filter(|s| !s.is_empty()) {
            return format!("https://arxiv.org/abs/{arxiv}");
        }
        if let Some(doi) = id.doi.as_deref().filter(|s| !s.is_empty()) {
            return format!("https://doi.org/{doi}");
        }
    }
    if let Some(acq) = a {
        if acq.url.starts_with("http://") || acq.url.starts_with("https://") {
            return acq.url.split_whitespace().next().unwrap_or("").to_string();
        }
    }
    if let Some(num) = file
        .strip_prefix("nostr-nip-")
        .and_then(|s| s.strip_suffix(".md"))
    {
        return format!("https://github.com/nostr-protocol/nips/blob/master/{num}.md");
    }
    if let Some(num) = file
        .strip_prefix("cashu-nut-")
        .and_then(|s| s.strip_suffix(".md"))
    {
        return format!("https://github.com/cashubtc/nuts/blob/main/{num}.md");
    }
    if let Some(num) = file
        .strip_prefix("blossom-bud-")
        .and_then(|s| s.strip_suffix(".md"))
    {
        return format!("https://github.com/hzrd149/blossom/blob/master/buds/{num}.md");
    }
    String::new()
}

fn infer_item_type(file: &str, m_kind: &str, url: &str, doi: &str) -> &'static str {
    if !doi.is_empty()
        || url.contains("arxiv.org")
        || url.contains("doi.org")
        || url.contains("aclanthology.org")
        || url.contains("frontiersin.org")
        || m_kind == "paper"
        || m_kind == "preprint"
    {
        return "journalArticle";
    }
    if m_kind == "book"
        || ((file.starts_with("agatha-eliot-")
            || file.starts_with("hemingway-")
            || file.starts_with("jane-wilde-")
            || file.starts_with("ulysses-s-twain-")
            || file.starts_with("woolf-"))
            && file.ends_with(".txt"))
    {
        return "book";
    }
    if m_kind == "standard"
        || m_kind == "spec"
        || file.starts_with("rfc-")
        || file.starts_with("iso-")
        || file.starts_with("iec-")
        || file.starts_with("ieee-")
        || file.starts_with("nostr-nip-")
        || file.starts_with("cashu-nut-")
        || file.starts_with("blossom-bud-")
        || file.starts_with("lightning-bolt-")
        || file.starts_with("kanbanstr-")
    {
        return "report";
    }
    if file.ends_with(".ttl")
        || file.ends_with(".rdf")
        || file.ends_with(".owl")
        || file.ends_with(".kif")
    {
        return "document";
    }
    if !url.is_empty() {
        return "webpage";
    }
    "document"
}

fn parse_creators(authors: &str) -> Vec<Value> {
    authors
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|name| json!({ "creatorType": "author", "name": name }))
        .collect()
}

/// Extract a `"key: value"` metadata line from Zotero's `extra` field.
pub fn extract_extra_field<'a>(extra: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}: ");
    extra
        .lines()
        .find_map(|line| line.strip_prefix(&prefix).map(str::trim))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titlecase_slug_strips_numeric_prefix_and_carrier_suffix() {
        assert_eq!(
            titlecase_slug("137434530.observability-of-errors-and-the-observer.html"),
            "Observability Of Errors And The Observer"
        );
        assert_eq!(
            titlecase_slug("akerlof-1970-carrier-wikipedia.html"),
            "Akerlof 1970"
        );
    }

    #[test]
    fn d10_gate_rejects_disallowed_license_fail_closed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let rr = dir
            .path()
            .join("corpus-mcp/run-records/zk-ref-open-2026-10-05");
        let pool = dir.path().join("zk-reference-open/sources");
        fs::create_dir_all(&rr).unwrap();
        fs::create_dir_all(&pool).unwrap();
        fs::write(
            rr.join("census-zkref-open-sha256.1-with-manifest-test.txt"),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  secret.pdf\n",
        )
        .unwrap();
        fs::write(
            rr.join("license-map-zkref-open.tsv"),
            "source\tlicense\nsecret.pdf\tpublisher_all_rights_reserved\n",
        )
        .unwrap();
        let bundle = dir.path().join("bundle.json");
        fs::write(&bundle, r#"{"run_id":"test-run"}"#).unwrap();

        let err = build_zk_ref_open_manifest(dir.path(), &bundle, None).unwrap_err();
        assert!(matches!(err, ZoteroError::LicenseGateRejected { .. }));
    }

    #[test]
    fn resolves_dynamic_run_records_dir_without_hardcoded_date() {
        let dir = tempfile::tempdir().expect("tempdir");
        let rr = dir
            .path()
            .join("corpus-mcp/run-records/zk-ref-open-2026-12-28");
        let pool = dir.path().join("zk-reference-open/sources");
        fs::create_dir_all(&rr).unwrap();
        fs::create_dir_all(&pool).unwrap();
        fs::write(
            rr.join("census-zkref-open-sha256.1-with-manifest-test.txt"),
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  open-note.md\n",
        )
        .unwrap();
        fs::write(
            rr.join("license-map-zkref-open.tsv"),
            "source\tlicense\nopen-note.md\tcc_open\n",
        )
        .unwrap();
        let bundle = dir.path().join("bundle.json");
        fs::write(&bundle, r#"{"run_id":"zk-ref-open-2026-12-28"}"#).unwrap();

        let summary = build_zk_ref_open_manifest(dir.path(), &bundle, Some("COL12345")).unwrap();
        assert_eq!(summary.run_id, "zk-ref-open-2026-12-28");
        assert_eq!(summary.total_items, 1);
        assert!(summary.census_path.contains("zk-ref-open-2026-12-28"));
    }
}
