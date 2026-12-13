#![forbid(unsafe_code)]
//! Minimal ResearchRubrics inspection CLI.
//!
//! `research-rubrics stats <jsonl>` parses a dataset and reports its shape and
//! the score of the trivial all-satisfied / none-satisfied strategies.

use std::collections::BTreeSet;
use std::process::ExitCode;

use hkask_research_rubrics::parse_jsonl;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        eprintln!("usage: research-rubrics stats <jsonl>");
        return ExitCode::FAILURE;
    };
    if command != "stats" {
        eprintln!("unknown command '{command}'; usage: research-rubrics stats <jsonl>");
        return ExitCode::FAILURE;
    }
    let Some(path) = args.next() else {
        eprintln!("usage: research-rubrics stats <jsonl>");
        return ExitCode::FAILURE;
    };
    let input = match std::fs::read_to_string(&path) {
        Ok(input) => input,
        Err(error) => {
            eprintln!("failed to read {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let rows = match parse_jsonl(&input) {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("failed to parse {path}: {error}");
            return ExitCode::FAILURE;
        }
    };

    let criteria: usize = rows.iter().map(|row| row.rubrics.len()).sum();
    let positive: f64 = rows
        .iter()
        .flat_map(|row| &row.rubrics)
        .filter(|criterion| criterion.weight > 0.0)
        .map(|criterion| criterion.weight)
        .sum();
    let negative: f64 = rows
        .iter()
        .flat_map(|row| &row.rubrics)
        .filter(|criterion| criterion.weight < 0.0)
        .map(|criterion| criterion.weight)
        .sum();

    let mut all_scores = Vec::with_capacity(rows.len());
    let mut none_scores = Vec::with_capacity(rows.len());
    for row in &rows {
        let all: BTreeSet<usize> = (0..row.rubrics.len()).collect();
        match (row.score(&all), row.score(&BTreeSet::new())) {
            (Ok(all), Ok(none)) => {
                all_scores.push(all.weighted_score);
                none_scores.push(none.weighted_score);
            }
            (Err(error), _) | (_, Err(error)) => {
                eprintln!("row {} cannot be scored: {error}", row.sample_id);
                return ExitCode::FAILURE;
            }
        }
    }
    let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len() as f64;

    println!("rows={}", rows.len());
    println!("criteria={criteria}");
    println!("positive_weight={positive:.1}");
    println!("negative_weight={negative:.1}");
    println!("mean_all_satisfied={:.6}", mean(&all_scores));
    println!("mean_none_satisfied={:.6}", mean(&none_scores));
    ExitCode::SUCCESS
}
