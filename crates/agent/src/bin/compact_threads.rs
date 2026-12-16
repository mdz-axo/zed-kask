//! Offline maintenance for the threads database.
//!
//! Run with the editor closed:
//!
//! ```sh
//! cargo run -p agent --bin compact_threads -- \
//!     --db ~/.local/share/zed-kask/threads/threads.db --vacuum --yes
//! ```
//!
//! This compresses format-1 message rows into the format-2 zstd BLOB
//! representation and, with `--vacuum`, rewrites the SQLite file so the
//! reclaimed pages become free disk space. Without `--vacuum`, the rows are
//! still compressed, but the file keeps its size until a later `VACUUM`.
//! Threads updated within the last 24 hours are excluded by default so work
//! in flight is never rewritten; `--exclude-active-since-hours 0` disables
//! that window and `--exclude-thread <id>` adds exact ids.

use std::path::PathBuf;

use agent::CompactionExclusions;
use chrono::{Duration, Utc};

fn usage() {
    eprintln!(
        "Usage: compact-threads --db <path> [--vacuum] [--yes]\n\
         \x20                 [--exclude-thread <id>]...\n\
         \x20                 [--exclude-active-since-hours <N>]\n\
         \n\
         Compresses thread message rows. Run with the editor closed.\n\
         --vacuum also rewrites the database file to reclaim disk space.\n\
         --yes confirms the database rewrite.\n\
         --exclude-thread <id> leaves one thread untouched; repeatable.\n\
         --exclude-active-since-hours <N> leaves threads updated within the\n\
         last N hours untouched (default 24; 0 disables the window)."
    );
}

fn main() -> anyhow::Result<()> {
    let mut db_path: Option<PathBuf> = None;
    let mut vacuum = false;
    let mut confirmed = false;
    let mut excluded_ids = std::collections::HashSet::new();
    let mut exclude_active_hours: u64 = 24;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--db") => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--db requires a path"))?;
                db_path = Some(PathBuf::from(value));
            }
            Some("--vacuum") => vacuum = true,
            Some("--yes") => confirmed = true,
            Some("--exclude-thread") => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--exclude-thread requires a thread id"))?;
                excluded_ids.insert(value.to_string_lossy().into_owned());
            }
            Some("--exclude-active-since-hours") => {
                let value = args.next().ok_or_else(|| {
                    anyhow::anyhow!("--exclude-active-since-hours requires a number")
                })?;
                exclude_active_hours = value
                    .to_str()
                    .and_then(|value| value.parse().ok())
                    .ok_or_else(|| {
                        anyhow::anyhow!("--exclude-active-since-hours requires a number")
                    })?;
            }
            Some("-h" | "--help") => {
                usage();
                return Ok(());
            }
            _ => anyhow::bail!("unknown argument: {arg:?}"),
        }
    }
    let Some(db_path) = db_path else {
        usage();
        anyhow::bail!("--db is required");
    };
    if !confirmed {
        usage();
        anyhow::bail!("refusing to rewrite the database without --yes");
    }

    let updated_since = match exclude_active_hours {
        0 => None,
        hours => {
            let hours = i64::try_from(hours)
                .ok()
                .and_then(Duration::try_hours)
                .ok_or_else(|| anyhow::anyhow!("--exclude-active-since-hours is too large"))?;
            let cutoff = Utc::now()
                .checked_sub_signed(hours)
                .ok_or_else(|| anyhow::anyhow!("--exclude-active-since-hours is too large"))?;
            Some(cutoff)
        }
    };
    let exclusions = CompactionExclusions {
        thread_ids: excluded_ids,
        updated_since,
    };
    let file_bytes_before = std::fs::metadata(&db_path)?.len();
    let stats = agent::compact_threads_database(&db_path, vacuum, &exclusions)?;
    let file_bytes_after = std::fs::metadata(&db_path)?.len();
    let verified = agent::verify_threads_database(&db_path)?;

    println!(
        "threads: {}, messages: {}, compressed rows: {}, excluded threads: {}",
        stats.threads, stats.messages, stats.compressed_messages, stats.excluded_threads
    );
    println!(
        "message payload: {} -> {} bytes",
        stats.bytes_before, stats.bytes_after
    );
    if vacuum {
        println!(
            "database file: {} -> {} bytes",
            file_bytes_before, file_bytes_after
        );
    } else {
        println!(
            "database file: {} bytes (run with --vacuum to reclaim free pages)",
            file_bytes_after
        );
    }
    println!("verified readable threads: {verified}");
    Ok(())
}
