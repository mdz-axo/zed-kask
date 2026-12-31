#![forbid(unsafe_code)]
//! Thin transport-only CLI for `listening`: fetches RSS/Atom XML, GitHub
//! `received_events`, and HuggingFace following models/datasets, writing
//! compact JSON for adaptive `.lisp` filter forms via `lisp_eval`.

use std::fs;
use std::path::PathBuf;

use chrono::{DateTime, Duration, Utc};
use clap::{Parser, Subcommand};
use hkask_keystore::Keychain;
use serde_json::{Value, json};
use tokio::process::Command;
use zeroize::Zeroizing;

use hkask_listen::{
    FeedCacheEntry, FetchOutcome, fetch_public_https, parse_feed_xml, update_post_state,
};

#[derive(Parser)]
#[command(
    name = "hkask-listen",
    about = "Transport-only collector for zed-kask listening (filtering policy lives in .lisp forms)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Fetch and parse an RSS 2.0 or Atom 1.0 feed (SSRF-guarded, ETag/Last-Modified).
    Rss {
        #[arg(long)]
        post_id: String,
        #[arg(long, default_value = "rss")]
        kind: String,
        #[arg(long)]
        feed_url: String,
        #[arg(long, default_value_t = 168)]
        window_hours: i64,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        cache_file: Option<PathBuf>,
        #[arg(long)]
        state_path: Option<PathBuf>,
        #[arg(long)]
        session_id: Option<String>,
    },
    /// Project GitHub follows `received_events` (via authenticated `gh` CLI) to compact JSON for `filters/github.lisp`.
    GithubRaw {
        #[arg(long, default_value = "github-follows")]
        post_id: String,
        #[arg(long)]
        handle: Option<String>,
        #[arg(long, default_value_t = 48)]
        window_hours: i64,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        state_path: Option<PathBuf>,
        #[arg(long)]
        session_id: Option<String>,
    },
    /// Project HuggingFace follows models+datasets (via OS keychain `hf_token`) to compact JSON for `filters/huggingface.lisp`.
    HuggingfaceRaw {
        #[arg(long, default_value = "huggingface-follows")]
        post_id: String,
        #[arg(long)]
        handle: Option<String>,
        #[arg(long, default_value = "kask://credentials/hf_token")]
        credential_ref: String,
        #[arg(long, default_value_t = 720)]
        window_hours: i64,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        state_path: Option<PathBuf>,
        #[arg(long)]
        session_id: Option<String>,
    },
}

fn write_parent(path: &PathBuf) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn parse_rfc3339_epoch(s: &str) -> i64 {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc).timestamp())
        .unwrap_or(0)
}

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("hkask-listen error: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let cli = Cli::parse();
    let now = Utc::now();

    match cli.command {
        Commands::Rss {
            post_id,
            kind,
            feed_url,
            window_hours,
            output,
            cache_file,
            state_path,
            session_id,
        } => {
            let cache = cache_file
                .as_ref()
                .and_then(|p| fs::read_to_string(p).ok())
                .and_then(|s| serde_json::from_str::<FeedCacheEntry>(&s).ok());
            match fetch_public_https(&feed_url, cache.as_ref(), None)
                .await
                .map_err(|e| e.to_string())?
            {
                FetchOutcome::NotModified { final_url } => {
                    write_parent(&output)?;
                    fs::write(&output, "").map_err(|e| e.to_string())?;
                    if let Some(sp) = state_path {
                        let sid = session_id
                            .unwrap_or_else(|| now.format("%Y-%m-%dT%H%M%SZ").to_string());
                        update_post_state(
                            &sp,
                            &post_id,
                            &sid,
                            json!({"final_url": final_url, "not_modified": true}),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    println!(
                        "{}",
                        json!({"status": "not_modified", "post_id": post_id, "final_url": final_url, "items": 0})
                    );
                }
                FetchOutcome::Body {
                    bytes,
                    final_url,
                    etag,
                    last_modified,
                    sha256,
                } => {
                    let start = (now - Duration::hours(window_hours)).timestamp();
                    let end = now.timestamp();
                    let parsed = parse_feed_xml(&bytes, &post_id, &kind, &final_url, start, end)
                        .map_err(|e| e.to_string())?;
                    write_parent(&output)?;
                    let mut buf = String::new();
                    for item in &parsed.items {
                        buf.push_str(
                            &serde_json::to_string(&item.evidence).map_err(|e| e.to_string())?,
                        );
                        buf.push('\n');
                    }
                    fs::write(&output, buf).map_err(|e| e.to_string())?;
                    if let Some(cf) = cache_file {
                        write_parent(&cf)?;
                        let entry = FeedCacheEntry {
                            etag,
                            last_modified,
                            final_url: Some(final_url.clone()),
                            raw_sha256: Some(sha256.clone()),
                        };
                        fs::write(
                            &cf,
                            serde_json::to_string_pretty(&entry).map_err(|e| e.to_string())?,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    if let Some(sp) = state_path {
                        let sid = session_id
                            .unwrap_or_else(|| now.format("%Y-%m-%dT%H%M%SZ").to_string());
                        update_post_state(
                            &sp,
                            &post_id,
                            &sid,
                            json!({"final_url": final_url, "raw_sha256": sha256}),
                            None,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    println!(
                        "{}",
                        json!({
                            "status": "ok",
                            "post_id": post_id,
                            "title": parsed.title,
                            "final_url": final_url,
                            "raw_sha256": sha256,
                            "raw_items": parsed.raw_item_count,
                            "in_window_items": parsed.items.len(),
                            "unparsed_dates": parsed.unparsed_dates,
                        })
                    );
                }
            }
        }
        Commands::GithubRaw {
            post_id,
            handle,
            window_hours,
            output,
            state_path,
            session_id,
        } => {
            let login = match handle.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(h) => h.to_string(),
                None => {
                    let out = Command::new("gh")
                        .args(["api", "/user", "--jq", ".login"])
                        .output()
                        .await
                        .map_err(|e| e.to_string())?;
                    if !out.status.success() {
                        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
                    }
                    String::from_utf8_lossy(&out.stdout).trim().to_string()
                }
            };
            let mut projected = Vec::new();
            for page in 1..=3 {
                let ep = format!("/users/{login}/received_events?per_page=100&page={page}");
                let out = Command::new("gh")
                    .args(["api", &ep])
                    .output()
                    .await
                    .map_err(|e| e.to_string())?;
                if !out.status.success() {
                    if page == 1 {
                        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
                    }
                    break;
                }
                let raw: Vec<Value> =
                    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
                let n = raw.len();
                for ev in raw {
                    let ts = ev
                        .get("created_at")
                        .and_then(Value::as_str)
                        .map(parse_rfc3339_epoch)
                        .unwrap_or(0);
                    projected.push(json!({
                        "id": ev.get("id").and_then(Value::as_str).unwrap_or(""),
                        "type": ev.get("type").and_then(Value::as_str).unwrap_or(""),
                        "actor": ev.pointer("/actor/login").and_then(Value::as_str).unwrap_or("unknown"),
                        "repo": ev.pointer("/repo/name").and_then(Value::as_str).unwrap_or("unknown"),
                        "created_at": ts,
                        "tag": ev.pointer("/payload/release/tag_name").and_then(Value::as_str).unwrap_or(""),
                        "name": ev.pointer("/payload/release/name").and_then(Value::as_str).unwrap_or(""),
                        "ref_type": ev.pointer("/payload/ref_type").and_then(Value::as_str).unwrap_or(""),
                        "url": ev.pointer("/payload/release/html_url").and_then(Value::as_str).unwrap_or(""),
                    }));
                }
                if n < 100 {
                    break;
                }
            }
            let env = json!({
                "handle": login,
                "window_start": (now - Duration::hours(window_hours)).timestamp(),
                "window_end": now.timestamp(),
                "quota_per_author": 3,
                "min_convergence": 2,
                "events": projected,
            });
            write_parent(&output)?;
            fs::write(
                &output,
                serde_json::to_string(&env).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            if let Some(sp) = state_path {
                let sid = session_id.unwrap_or_else(|| now.format("%Y-%m-%dT%H%M%SZ").to_string());
                update_post_state(
                    &sp,
                    &post_id,
                    &sid,
                    json!({"handle": login, "until": now.timestamp()}),
                    None,
                )
                .map_err(|e| e.to_string())?;
            }
            println!(
                "{}",
                json!({"status": "ok", "handle": login, "projected_events": projected.len(), "output": output})
            );
        }
        Commands::HuggingfaceRaw {
            post_id,
            handle,
            credential_ref,
            window_hours,
            output,
            state_path,
            session_id,
        } => {
            let raw = Keychain
                .retrieve_by_url_async(&credential_ref)
                .await
                .map_err(|e| format!("{credential_ref}: {e}"))?;
            let token = Zeroizing::new(
                String::from_utf8(raw.to_vec())
                    .map_err(|_| "hf_token not UTF-8".to_string())?
                    .trim()
                    .to_string(),
            );
            let user = match handle.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(h) => h.to_string(),
                None => {
                    let FetchOutcome::Body { bytes, .. } = fetch_public_https(
                        "https://huggingface.co/api/whoami-v2",
                        None,
                        Some(&token),
                    )
                    .await
                    .map_err(|e| e.to_string())?
                    else {
                        return Err("unexpected 304 on whoami".into());
                    };
                    let v: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                    v.get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "whoami missing name".to_string())?
                        .to_string()
                }
            };
            let following_url = format!("https://huggingface.co/api/users/{user}/following");
            let FetchOutcome::Body { bytes, .. } =
                fetch_public_https(&following_url, None, Some(&token))
                    .await
                    .map_err(|e| e.to_string())?
            else {
                return Err("unexpected 304 on following".into());
            };
            let following: Vec<Value> =
                serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            let mut records = Vec::new();
            let mut gaps: Vec<String> = Vec::new();
            for entry in &following {
                let Some(acct) = entry.get("user").and_then(Value::as_str) else {
                    continue;
                };
                for (kind, endpoint) in [
                    (
                        "model",
                        format!(
                            "https://huggingface.co/api/models?author={acct}&sort=lastModified&direction=-1&limit=5"
                        ),
                    ),
                    (
                        "dataset",
                        format!(
                            "https://huggingface.co/api/datasets?author={acct}&sort=lastModified&direction=-1&limit=5"
                        ),
                    ),
                ] {
                    match fetch_public_https(&endpoint, None, Some(&token)).await {
                        Ok(FetchOutcome::Body { bytes, .. }) => {
                            match serde_json::from_slice::<Vec<Value>>(&bytes) {
                                Ok(list) => {
                                    for rec in list {
                                        let ts = rec
                                            .get("lastModified")
                                            .and_then(Value::as_str)
                                            .map(parse_rfc3339_epoch)
                                            .unwrap_or(0);
                                        records.push(json!({
                                            "author": acct,
                                            "kind": kind,
                                            "id": rec.get("id").and_then(Value::as_str).unwrap_or(""),
                                            "created_at": ts,
                                            "likes": rec.get("likes").and_then(Value::as_u64).unwrap_or(0),
                                            "downloads": rec.get("downloads").and_then(Value::as_u64).unwrap_or(0),
                                            "pipeline": rec.get("pipeline_tag").and_then(Value::as_str).unwrap_or(""),
                                            "tags": rec.get("tags").cloned().unwrap_or_else(|| json!([])),
                                        }));
                                    }
                                }
                                Err(e) => gaps.push(format!("hf_{kind}_parse:{acct}:{e}")),
                            }
                        }
                        Ok(FetchOutcome::NotModified { .. }) => {}
                        Err(e) => gaps.push(format!("hf_{kind}_fetch:{acct}:{e}")),
                    }
                }
            }
            let status = if gaps.is_empty() { "ok" } else { "partial" };
            let env = json!({
                "handle": user,
                "window_start": (now - Duration::hours(window_hours)).timestamp(),
                "window_end": now.timestamp(),
                "quota_per_author": 3,
                "records": records,
                "gaps": gaps,
            });
            write_parent(&output)?;
            fs::write(
                &output,
                serde_json::to_string(&env).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            if let Some(sp) = state_path {
                let sid = session_id.unwrap_or_else(|| now.format("%Y-%m-%dT%H%M%SZ").to_string());
                let err_note = (!gaps.is_empty()).then(|| gaps.join("; "));
                update_post_state(
                    &sp,
                    &post_id,
                    &sid,
                    json!({"handle": user, "until": now.timestamp()}),
                    err_note.as_deref(),
                )
                .map_err(|e| e.to_string())?;
            }
            println!(
                "{}",
                json!({"status": status, "handle": user, "projected_records": records.len(), "gaps": gaps.len(), "output": output})
            );
        }
    }

    Ok(())
}
