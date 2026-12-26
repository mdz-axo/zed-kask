mod tasks;
mod workspace;

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::{
    filter::{LevelFilter, Targets},
    prelude::*,
};

#[derive(Parser)]
#[command(name = "cargo xtask")]
struct Args {
    #[command(subcommand)]
    command: CliCommand,
}

#[derive(Subcommand)]
enum CliCommand {
    /// Propose a commit-bundling plan for the zed-kask fork range (DRY RUN ONLY).
    BundleCommits(tasks::bundle_commits::BundleCommitsArgs),
    Licenses(tasks::licenses::LicensesArgs),
}

fn main() -> Result<()> {
    let args = Args::parse();
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(Targets::new().with_default(LevelFilter::WARN)),
        )
        .try_init()
        .map_err(|error| anyhow::anyhow!("failed to initialize logging: {error}"))?;

    match args.command {
        CliCommand::BundleCommits(args) => tasks::bundle_commits::run_bundle_commits(args),
        CliCommand::Licenses(args) => tasks::licenses::run_licenses(args),
    }
}
