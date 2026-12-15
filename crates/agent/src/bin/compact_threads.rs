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

use std::path::PathBuf;

fn usage() {
    eprintln!(
        "Usage: compact-threads --db <path> [--vacuum] [--yes]\n\
         \n\
         Compresses thread message rows. Run with the editor closed.\n\
         --vacuum also rewrites the database file to reclaim disk space.\n\
         --yes confirms the database rewrite."
    );
}

fn main() -> anyhow::Result<()> {
    let mut db_path: Option<PathBuf> = None;
    let mut vacuum = false;
    let mut confirmed = false;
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

    let file_bytes_before = std::fs::metadata(&db_path)?.len();
    let stats = agent::compact_threads_database(&db_path, vacuum)?;
    let file_bytes_after = std::fs::metadata(&db_path)?.len();
    let verified = agent::verify_threads_database(&db_path)?;

    println!(
        "threads: {}, messages: {}, compressed rows: {}",
        stats.threads, stats.messages, stats.compressed_messages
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
