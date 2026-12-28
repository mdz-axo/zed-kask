//! Deterministic corpus-tag re-resolution — re-runs the shared
//! published-ontology resolver over the raw `candidate_terms` stored in a
//! tagged-chunks JSONL, with no inference and no embedding.
//!
//! The tagging pass is two separable halves: the LLM extracts free-text
//! descriptive terms (`tag-passages-batch.j2` forbids it from emitting
//! namespaces — "the server resolves published ontology anchors
//! deterministically"), and `canonicalize_terms` resolves them. When the
//! ontology registry grows (derived terms, rung-1 sources), the stored
//! `candidate_terms` are still valid LLM output — only the resolution is
//! stale. This example re-runs the pure resolver over the stored terms so a
//! registry update never forces a paid re-tag.
//!
//! Usage: reresolve_corpus_tags <input.jsonl> <output.jsonl> [--force]
//!
//! Identity fields are preserved verbatim: only the resolver-derived fields
//! (`ontology_tags`, `concepts`, the protocol stamp, and `candidate_terms`
//! when normalization changes it) are updated, and the retired dimensions
//! field is removed. Rows whose classification is not
//! `classified`, or that carry no `candidate_terms`, pass through untouched
//! — there is nothing to re-resolve. The output is refused if it exists
//! unless `--force` is passed, and the run fails closed if any classified
//! row fails `TaggedChunk::has_current_canonical_terms` after mutation.
//!
//! The rich-row metric counts rows with at least one ontology tag. Unmatched
//! raw candidate terms remain preserved without tags; every emitted tag comes
//! from an actual published or derived resolution.

use hkask_bridge_ontology::term_resolution::{TERM_RESOLUTION_PROTOCOL, canonicalize_terms};
use hkask_types::corpus::TaggedChunk;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run(&args)
}

/// True when the opened input and the output name refer to the same inode.
///
/// Canonical paths cover `./` and symlink aliases, but not hard links: two
/// hard-link names canonicalize differently while still truncating the same
/// bytes. Comparing the opened files' device/inode closes that data-loss path.
fn same_file(input_path: &str, input: &std::fs::File, output_path: &str) -> bool {
    let Ok(output) = std::fs::File::open(output_path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = input_path;
        let input = input.metadata();
        let output = output.metadata();
        match (input, output) {
            (Ok(input), Ok(output)) => input.dev() == output.dev() && input.ino() == output.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = input;
        match (
            std::path::Path::new(input_path).canonicalize(),
            std::path::Path::new(output_path).canonicalize(),
        ) {
            (Ok(input), Ok(output)) => input == output,
            _ => false,
        }
    }
}

fn has_ontology_tags(tags: &Value) -> bool {
    tags.as_object().is_some_and(|map| {
        map.values().any(|value| {
            value.as_array().is_some_and(|concepts| {
                concepts
                    .iter()
                    .any(|concept| concept.as_str().is_some_and(|concept| !concept.is_empty()))
            })
        })
    })
}

fn run(args: &[String]) -> ExitCode {
    let force = args.iter().any(|a| a == "--force");
    let paths: Vec<&String> = args.iter().filter(|a| *a != "--force").collect();
    if paths.len() != 2 {
        eprintln!("usage: reresolve_corpus_tags <input.jsonl> <output.jsonl> [--force]");
        return ExitCode::from(64);
    }
    let (input_path, output_path) = (paths[0], paths[1]);

    let input_file = match std::fs::File::open(input_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("cannot read input {input_path}: {e}");
            return ExitCode::from(2);
        }
    };
    if same_file(input_path, &input_file, output_path) {
        eprintln!("input and output are the same file — refusing to truncate the input");
        return ExitCode::from(2);
    }
    let input = std::io::BufReader::new(input_file);
    if std::path::Path::new(output_path).exists() && !force {
        eprintln!("output {output_path} exists — pass --force to replace it");
        return ExitCode::from(2);
    }

    let tmp_path = format!("{output_path}.tmp.{}", std::process::id());
    let mut out = match std::fs::File::create(&tmp_path) {
        Ok(f) => std::io::BufWriter::new(f),
        Err(e) => {
            eprintln!("cannot create temp output {tmp_path}: {e}");
            return ExitCode::from(2);
        }
    };
    let cleanup_tmp = |path: &str| {
        let _ = std::fs::remove_file(path);
    };

    // Metrics: before/after namespace histograms and reconciliation.
    let mut total: u64 = 0;
    let mut classified: u64 = 0;
    let mut passthrough: u64 = 0;
    let mut changed: u64 = 0;
    let mut rich_before: u64 = 0;
    let mut rich_after: u64 = 0;
    let mut ns_before: BTreeMap<String, u64> = BTreeMap::new();
    let mut ns_after: BTreeMap<String, u64> = BTreeMap::new();

    for (line_no, line) in input.lines().enumerate() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                eprintln!("input line {} read error: {e}", line_no + 1);
                drop(out);
                cleanup_tmp(&tmp_path);
                return ExitCode::from(2);
            }
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        total += 1;
        let mut row: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("input line {} is not valid JSON: {e}", line_no + 1);
                drop(out);
                cleanup_tmp(&tmp_path);
                return ExitCode::from(2);
            }
        };

        // Only `classified` rows with candidate terms are re-resolvable;
        // everything else passes through byte-identical.
        let is_classified = row
            .get("classification")
            .and_then(|c| c.get("status"))
            .and_then(Value::as_str)
            .is_some_and(|s| s == "classified");
        let has_terms = row
            .get("candidate_terms")
            .and_then(Value::as_array)
            .is_some_and(|t| !t.is_empty());

        if !(is_classified && has_terms) {
            passthrough += 1;
            writeln!(out, "{line}").expect("write output row");
            continue;
        }
        classified += 1;

        let terms: Vec<String> = row["candidate_terms"]
            .as_array()
            .expect("candidate_terms array checked above")
            .iter()
            .filter_map(Value::as_str)
            .map(ToOwned::to_owned)
            .collect();
        let canonical = canonicalize_terms(&terms);

        let tags_before = row.get("ontology_tags").cloned().unwrap_or(Value::Null);
        if has_ontology_tags(&tags_before) {
            rich_before += 1;
        }
        for ns in tags_before.as_object().into_iter().flat_map(|m| m.keys()) {
            *ns_before.entry(ns.clone()).or_default() += 1;
        }

        // Mutate only the resolver-derived fields. `candidate_terms` is the
        // resolver's input and is normally unchanged; copying it keeps the
        // row exactly what `canonicalize_terms` derived it from.
        row["candidate_terms"] =
            serde_json::to_value(&canonical.candidate_terms).expect("candidate terms serialize");
        row["ontology_tags"] =
            serde_json::to_value(&canonical.ontology_tags).expect("ontology tags serialize");
        row["concepts"] = serde_json::to_value(&canonical.concepts).expect("concepts serialize");
        row["classification"]["ontology_protocol"] =
            Value::String(TERM_RESOLUTION_PROTOCOL.to_string());
        row.as_object_mut()
            .expect("tagged row is a JSON object")
            .remove("dimensions");

        let tags_after = row.get("ontology_tags").cloned().unwrap_or(Value::Null);
        if tags_after != tags_before {
            changed += 1;
        }
        if has_ontology_tags(&tags_after) {
            rich_after += 1;
        }
        for ns in tags_after.as_object().into_iter().flat_map(|m| m.keys()) {
            *ns_after.entry(ns.clone()).or_default() += 1;
        }

        // Fail closed: the mutated row must reconcile under the published
        // TaggedChunk's own gate before it is written.
        let tagged: TaggedChunk = match serde_json::from_value(row.clone()) {
            Ok(t) => t,
            Err(e) => {
                eprintln!(
                    "line {} does not deserialize as a TaggedChunk: {e}",
                    line_no + 1
                );
                drop(out);
                cleanup_tmp(&tmp_path);
                return ExitCode::from(1);
            }
        };
        if !tagged.has_current_canonical_terms() {
            eprintln!(
                "line {} fails has_current_canonical_terms after re-resolution",
                line_no + 1
            );
            drop(out);
            cleanup_tmp(&tmp_path);
            return ExitCode::from(1);
        }

        let serialized = serde_json::to_string(&row).expect("row serializes");
        writeln!(out, "{serialized}").expect("write output row");
    }
    out.flush().expect("flush output");
    drop(out);
    if let Err(e) = std::fs::rename(&tmp_path, output_path) {
        eprintln!("cannot move {tmp_path} to {output_path}: {e}");
        cleanup_tmp(&tmp_path);
        return ExitCode::from(2);
    }

    println!("total rows:            {total}");
    println!("classified re-resolved: {classified}");
    println!("passthrough (untouched): {passthrough}");
    println!("rows changed:           {changed}");
    println!("rich before:            {rich_before}");
    println!("rich after:             {rich_after}");
    println!("namespaces before:      {ns_before:?}");
    println!("namespaces after:       {ns_after:?}");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::run;
    use std::process::ExitCode;

    /// Regression: `reresolve_corpus_tags corpus.jsonl corpus.jsonl --force`
    /// used to truncate the input before reading it and exit successfully
    /// with an empty output. The same file must be rejected (including `./`
    /// aliases) and the original bytes left intact.
    #[test]
    fn same_input_and_output_path_is_rejected_without_truncating() {
        let dir = std::env::temp_dir().join(format!(
            "reresolve-corpus-tags-same-path-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("corpus.jsonl");
        let original =
            b"{\"classification\":{\"status\":\"classified\"},\"candidate_terms\":[\"x\"]}\n";
        std::fs::write(&path, original).expect("write input");

        let plain = path.display().to_string();
        let mut outputs = vec![
            plain.clone(),
            dir.join(".").join("corpus.jsonl").display().to_string(),
        ];
        #[cfg(unix)]
        {
            let hardlink = dir.join("corpus-hardlink.jsonl");
            std::fs::hard_link(&path, &hardlink).expect("hard-link alias");
            let symlink = dir.join("corpus-symlink.jsonl");
            std::os::unix::fs::symlink(&path, &symlink).expect("symlink alias");
            outputs.push(hardlink.display().to_string());
            outputs.push(symlink.display().to_string());
        }
        for output in outputs {
            let args = vec![plain.clone(), output.clone(), "--force".to_string()];
            assert_ne!(
                run(&args),
                ExitCode::SUCCESS,
                "same-file invocation must fail for {output}"
            );
            assert_eq!(
                std::fs::read(&path).expect("read input"),
                original,
                "the input must be byte-identical after the refused run"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
