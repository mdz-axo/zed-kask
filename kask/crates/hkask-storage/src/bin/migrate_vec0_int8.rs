#![forbid(unsafe_code)]
//! `migrate-vec0-int8` — convert legacy float32 `vec_embeddings` virtual tables
//! to the current `int8[$DIM]` sqlite-vec schema in place, preserving exact
//! rowids and quantizing through `vec_quantize_int8(v, 'unit')`.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let databases: Vec<String> = std::env::args().skip(1).collect();
    if databases.is_empty() {
        eprintln!("usage: migrate-vec0-int8 <db> [<db> ...]");
        return ExitCode::from(2);
    }
    let passphrase = match std::env::var("HKASK_DB_PASSPHRASE") {
        Ok(value) if !value.trim().is_empty() => value,
        _ => {
            eprintln!("HKASK_DB_PASSPHRASE must be set and non-empty");
            return ExitCode::from(69);
        }
    };

    let mut failures = 0_usize;
    for path in &databases {
        match migrate_one(path, &passphrase) {
            Ok(outcome) => {
                println!(
                    "{path}\tstatus={}\tdim={}\trows={}",
                    outcome.status, outcome.dim, outcome.rows
                );
            }
            Err(error) => {
                eprintln!("{path}: FAILED — {error}");
                failures += 1;
            }
        }
    }

    if failures > 0 {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

struct Outcome {
    status: &'static str,
    dim: usize,
    rows: usize,
}

fn migrate_one(path: &str, passphrase: &str) -> Result<Outcome, String> {
    if !Path::new(path).is_file() {
        return Err("not found".to_string());
    }
    // The library migration acquires the exclusive maintenance lease and
    // reads the legacy rows inside the same IMMEDIATE transaction that
    // rebuilds the table, so a concurrent writer cannot lose its vector.
    let outcome =
        hkask_storage::migrate_vec0_to_int8(path, passphrase).map_err(|error| error.to_string())?;
    Ok(Outcome {
        status: outcome.status,
        dim: outcome.dim,
        rows: outcome.rows,
    })
}
