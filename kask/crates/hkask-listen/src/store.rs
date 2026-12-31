//! Shared durable-state helpers for `hkask-listen` CLI and `crates/nostr_panel`:
//! - atomic `{data_dir}/mcp/listening/state.json` cursor write-back,
//! - loading the latest `nostr-listening/<session>/` archive + `reader-handoff.jsonl`,
//! - staging a curated `EvidenceItem` into a domain corpus folder with a
//!   `{stem}.origin.json` provenance sidecar (`hkask-mcp-corpus/src/helpers.rs:33`).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use hkask_types::hashing::sha256_bytes;
use serde_json::{Value, json};

use crate::error::ListenError;
use crate::rss::EvidenceItem;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedListeningSession {
    pub session_id: String,
    pub session_dir: PathBuf,
    pub items: Vec<EvidenceItem>,
}

/// Atomically update `{data_dir}/mcp/listening/state.json` for one post.
pub fn update_post_state(
    state_path: &Path,
    post_id: &str,
    session_id: &str,
    cursor_extra: Value,
    last_error: Option<&str>,
) -> Result<(), ListenError> {
    if let Some(parent) = state_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut state: Value = if state_path.exists() {
        serde_json::from_str(&fs::read_to_string(state_path)?)?
    } else {
        json!({"version": 1, "posts": {}})
    };
    let now_iso = Utc::now().to_rfc3339();
    let mut cursor = match cursor_extra {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    cursor.insert("session_id".into(), Value::String(session_id.to_string()));

    if let Some(root) = state.as_object_mut() {
        let posts = root.entry("posts").or_insert_with(|| json!({}));
        if let Some(map) = posts.as_object_mut() {
            map.insert(
                post_id.to_string(),
                json!({
                    "last_listened_at": now_iso,
                    "cursor": Value::Object(cursor),
                    "last_error": last_error,
                }),
            );
        }
    }

    let tmp = state_path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&state)?.as_bytes())?;
    fs::rename(&tmp, state_path)?;
    Ok(())
}

/// Load `EvidenceItem`s from the newest session directory under
/// `{artifacts_dir}/nostr-listening/` (preferring `session-archive.json`,
/// falling back to `evidence-*.jsonl`, and merging any `reader-handoff.jsonl`).
pub fn load_latest_listening_items(
    artifacts_dir: &Path,
) -> Result<Option<LoadedListeningSession>, ListenError> {
    let root = artifacts_dir.join("nostr-listening");
    if !root.is_dir() {
        return Ok(None);
    }
    let mut dirs: Vec<(String, PathBuf)> = fs::read_dir(&root)?
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.is_dir() {
                let name = e.file_name().to_string_lossy().into_owned();
                Some((name, path))
            } else {
                None
            }
        })
        .collect();
    // UTC-prefixed directory names sort newest-last lexicographically.
    dirs.sort_by(|a, b| b.0.cmp(&a.0));

    for (session_id, session_dir) in dirs {
        let mut seen = BTreeSet::new();
        let mut items = Vec::new();
        let archive_path = session_dir.join("session-archive.json");
        if archive_path.is_file()
            && let Ok(text) = fs::read_to_string(&archive_path)
            && let Ok(v) = serde_json::from_str::<Value>(&text)
            && let Some(arr) = v.get("items").and_then(Value::as_array)
        {
            for entry in arr {
                if let Ok(item) = serde_json::from_value::<EvidenceItem>(entry.clone())
                    && seen.insert(item.id.clone())
                {
                    items.push(item);
                }
            }
        } else {
            for entry in fs::read_dir(&session_dir)?.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("evidence-") && name.ends_with(".jsonl") {
                    append_jsonl(&path, &mut seen, &mut items)?;
                }
            }
        }

        let handoff = session_dir.join("reader-handoff.jsonl");
        if handoff.is_file() {
            append_jsonl(&handoff, &mut seen, &mut items)?;
        }
        if !items.is_empty() {
            return Ok(Some(LoadedListeningSession {
                session_id,
                session_dir,
                items,
            }));
        }
    }

    Ok(None)
}

fn append_jsonl(
    path: &Path,
    seen: &mut BTreeSet<String>,
    items: &mut Vec<EvidenceItem>,
) -> Result<(), ListenError> {
    let text = fs::read_to_string(path)?;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if let Ok(item) = serde_json::from_str::<EvidenceItem>(line)
            && seen.insert(item.id.clone())
        {
            items.push(item);
        }
    }
    Ok(())
}

fn sanitize_slug(raw: &str) -> String {
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = slug.trim_matches('-');
    let short: String = trimmed.chars().take(48).collect();
    if short.is_empty() {
        "item".into()
    } else {
        short
    }
}

/// Stage a curated `EvidenceItem` into `{staging_root}/{domain}/` as
/// `{stem}.md` + `{stem}.origin.json` (the provenance sidecar format read by
/// `hkask-mcp-corpus/src/helpers.rs:33`).
pub fn stage_item_for_corpus(
    item: &EvidenceItem,
    domain: &str,
    staging_root: &Path,
) -> Result<(PathBuf, PathBuf), ListenError> {
    let domain_slug = sanitize_slug(domain);
    let dir = staging_root.join(&domain_slug);
    fs::create_dir_all(&dir)?;

    let short_hash = &sha256_bytes(item.id.as_bytes())[..12];
    let stem = format!("{}-{}", sanitize_slug(&item.source_post_id), short_hash);
    let md_path = dir.join(format!("{stem}.md"));
    let origin_path = dir.join(format!("{stem}.origin.json"));

    let excerpt = item.text_excerpt.as_deref().unwrap_or("");
    let markdown = format!(
        "# {}\n\n- **Source post:** `{}`\n- **Evidence ref:** `{}`\n- **Author:** {}\n- **URL:** {}\n\n{}\n",
        item.id,
        item.source_post_id,
        item.evidence_ref,
        item.author.as_deref().unwrap_or("unknown"),
        item.url.as_deref().unwrap_or("none"),
        excerpt
    );
    fs::write(&md_path, markdown.as_bytes())?;

    let origin = json!({
        "source_id": item.id,
        "source_post_id": item.source_post_id,
        "domain": domain_slug,
        "evidence_ref": item.evidence_ref,
        "author": item.author,
        "url": item.url,
        "content_hash": item.content_hash,
        "staged_at": Utc::now().to_rfc3339(),
        "origin": "hkask-listen-reader-promotion",
    });
    fs::write(
        &origin_path,
        serde_json::to_string_pretty(&origin)?.as_bytes(),
    )?;
    Ok((md_path, origin_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item() -> EvidenceItem {
        EvidenceItem {
            id: "fri-hard-to-verify".into(),
            source_post_id: "fri-substack".into(),
            kind: Value::String("substack_rss".into()),
            author: Some("Forecasting Research Institute".into()),
            created_at: Some(Value::from(1798000000)),
            url: Some("https://forecastingresearch.substack.com/p/hard-to-verify".into()),
            content_hash: Some("deadbeef".into()),
            evidence_ref: "https://forecastingresearch.substack.com/feed#fri-hard-to-verify".into(),
            text_excerpt: Some("Hard-to-Verify Tasks: A Review of the Evidence.".into()),
        }
    }

    #[test]
    fn state_load_and_corpus_staging_round_trip() {
        let base = std::env::temp_dir().join(format!("hkask-listen-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // 1. Atomic state.json update
        let state_path = base.join("state.json");
        update_post_state(
            &state_path,
            "fri-substack",
            "2026-12-30T000000Z",
            json!({"etag": "abc"}),
            None,
        )
        .expect("update state");
        let saved: Value = serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        assert_eq!(
            saved
                .pointer("/posts/fri-substack/cursor/etag")
                .and_then(Value::as_str),
            Some("abc")
        );

        // 2. Load latest listening session
        let sess_dir = base.join("nostr-listening/2026-12-30T000000Z-test");
        fs::create_dir_all(&sess_dir).unwrap();
        let item = sample_item();
        let archive = json!({"version": 1, "items": [item]});
        fs::write(
            sess_dir.join("session-archive.json"),
            serde_json::to_string(&archive).unwrap(),
        )
        .unwrap();
        let loaded = load_latest_listening_items(&base)
            .unwrap()
            .expect("session found");
        assert_eq!(loaded.items.len(), 1);
        assert_eq!(loaded.items[0].id, "fri-hard-to-verify");

        // 3. Stage for corpus (.md + .origin.json)
        let (md, origin) =
            stage_item_for_corpus(&item, "forecasting", &base.join("corpus-staging")).unwrap();
        assert!(md.is_file());
        assert!(origin.is_file());
        let origin_v: Value = serde_json::from_str(&fs::read_to_string(&origin).unwrap()).unwrap();
        assert_eq!(
            origin_v.get("evidence_ref").and_then(Value::as_str),
            Some(item.evidence_ref.as_str())
        );

        let _ = fs::remove_dir_all(&base);
    }
}
