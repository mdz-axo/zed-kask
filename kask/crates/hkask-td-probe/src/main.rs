#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use hkask_td_probe::{ProbeConfig, run_probe};

#[derive(Debug, Parser)]
#[command(
    name = "hkask-td-probe",
    about = "Deterministic technical-debt telemetry probe (git churn, Rust AST complexity, error-masking, SATD, ratchets, and hotspots)."
)]
struct Cli {
    /// Path to the repository root to probe.
    #[arg(long, default_value = ".")]
    repo: PathBuf,

    /// Optional subdirectory inside the repository to scope the scan.
    #[arg(long)]
    scope: Option<PathBuf>,

    /// Git churn lookback window in days.
    #[arg(long, default_value_t = 180)]
    window_days: u32,

    /// Maximum number of ranked hotspots to emit.
    #[arg(long, default_value_t = 20)]
    top: usize,

    /// Optional file path to write JSON output instead of stdout.
    #[arg(long)]
    output: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let config = ProbeConfig {
        repo_root: cli.repo,
        scope: cli.scope,
        window_days: cli.window_days,
        top_hotspots: cli.top,
    };

    match run_probe(&config) {
        Ok(telemetry) => match serde_json::to_string_pretty(&telemetry) {
            Ok(json) => {
                if let Some(out_path) = cli.output {
                    if let Err(err) = std::fs::write(&out_path, format!("{json}\n")) {
                        eprintln!("error: failed to write {}: {err}", out_path.display());
                        return ExitCode::FAILURE;
                    }
                } else {
                    println!("{json}");
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: failed to serialize telemetry: {err}");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
