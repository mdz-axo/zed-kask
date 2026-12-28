//! Deterministic composition-graph builder.
//!
//! Reads a JSON build input (extraction outputs + L1 decisions), merges it
//! into an optional existing graph, and writes the canonical graph as YAML
//! (or JSON with `--json`). `--dry-run` prints the diff without writing.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use composition_panel::builder::{BuildInput, build_graph};
use composition_panel::extraction::{
    AssertionBatch, ExtractionInput, assertions_to_build_input, extraction_to_build_input,
};
use composition_panel::parse_graph_yaml;

struct Args {
    input: Option<PathBuf>,
    extraction: Option<PathBuf>,
    assertions: Option<PathBuf>,
    work: Option<PathBuf>,
    existing: Option<PathBuf>,
    output: Option<PathBuf>,
    dry_run: bool,
    json: bool,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let args = parse_args()?;
    let mut input = load_build_input(&args)?;

    if let Some(existing_path) = &args.existing {
        let existing_text = fs::read_to_string(existing_path)
            .with_context(|| format!("read {}", existing_path.display()))?;
        input.existing_graph = Some(
            parse_graph_yaml(&existing_text)
                .with_context(|| format!("parse {}", existing_path.display()))?,
        );
    }

    let output = build_graph(input)?;
    println!("{}", output.diff);

    if args.dry_run {
        return Ok(());
    }

    let output_path = args
        .output
        .ok_or_else(|| anyhow::anyhow!("--output is required unless --dry-run is set"))?;
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let serialized = if args.json {
        serde_json::to_string_pretty(&output.graph).context("serialize graph as JSON")?
    } else {
        serde_yaml_ng::to_string(&output.graph).context("serialize graph as YAML")?
    };
    fs::write(&output_path, serialized)
        .with_context(|| format!("write {}", output_path.display()))?;
    Ok(())
}

fn load_build_input(args: &Args) -> Result<BuildInput> {
    if let Some(path) = &args.extraction {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let extraction: ExtractionInput =
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        return Ok(extraction_to_build_input(extraction));
    }
    if let Some(path) = &args.assertions {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let batch: AssertionBatch =
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        let (input, warnings) = assertions_to_build_input(batch);
        for warning in warnings {
            eprintln!("warning: {warning}");
        }
        return Ok(input);
    }
    if let Some(path) = &args.work {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let work: composition_panel::WorkGraph =
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        return Ok(BuildInput {
            generated_at: String::new(),
            sources: vec![path.display().to_string()],
            existing_graph: None,
            entities: Vec::new(),
            relationships: Vec::new(),
            timeline: Vec::new(),
            facts: Vec::new(),
            threads: Vec::new(),
            work: Some(work),
            decisions: Vec::new(),
        });
    }
    let path = args.input.as_ref().ok_or_else(|| {
        anyhow::anyhow!("one of --input, --extraction, --assertions, --work is required")
    })?;
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))
}

fn parse_args() -> Result<Args> {
    let mut input = None;
    let mut extraction = None;
    let mut assertions = None;
    let mut work = None;
    let mut existing = None;
    let mut output = None;
    let mut dry_run = false;
    let mut json = false;

    let mut args = env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--input" => {
                input = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--input requires a path"))?,
                ));
            }
            "--extraction" => {
                extraction =
                    Some(PathBuf::from(args.next().ok_or_else(|| {
                        anyhow::anyhow!("--extraction requires a path")
                    })?));
            }
            "--assertions" => {
                assertions =
                    Some(PathBuf::from(args.next().ok_or_else(|| {
                        anyhow::anyhow!("--assertions requires a path")
                    })?));
            }
            "--work" => {
                work = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--work requires a path"))?,
                ));
            }
            "--existing" => {
                existing =
                    Some(PathBuf::from(args.next().ok_or_else(|| {
                        anyhow::anyhow!("--existing requires a path")
                    })?));
            }
            "--output" => {
                output =
                    Some(PathBuf::from(args.next().ok_or_else(|| {
                        anyhow::anyhow!("--output requires a path")
                    })?));
            }
            "--dry-run" => dry_run = true,
            "--json" => json = true,
            "-h" | "--help" => {
                print_usage();
                std::process::exit(0);
            }
            _ => bail!("unknown argument `{argument}`"),
        }
    }

    Ok(Args {
        input,
        extraction,
        assertions,
        work,
        existing,
        output,
        dry_run,
        json,
    })
}

fn print_usage() {
    println!(
        "Usage: composition-graph-build [INPUT MODE] [--existing <graph.yaml>]\n\
                 \x20                       [--output <graph.yaml>] [--dry-run] [--json]\n\
                 \n\
                 Input modes (exactly one):\n\
                 \x20 --input <build.json>       Builder input JSON\n\
                 \x20 --extraction <file.json>   co-composition Stage 3 extraction output\n\
                 \x20 --assertions <file.json>   corpus_extract_assertions triples\n\
                 \x20 --work <work.json>         neuro-symbolic WorkGraph JSON\n\
                 \n\
                 Build or merge a composition graph from extraction outputs and L1 decisions.\n\
         --dry-run prints the diff without writing."
    );
}
