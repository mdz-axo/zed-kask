//! Validate the primitive/invariant registry, not the truth of its claims.
//!
//! The registry (`kask/registry/primitives.yaml`) is the specification of
//! zed-kask's primitives and the enforcement behind each. This checker
//! guarantees the registry is honest about its own structure: paths exist,
//! ids are unique, and a status that claims enforcement carries a check to
//! point at. It never authenticates a claim.
//!
//! With `--run-checks` it additionally executes each `runtime_enforced` and
//! `test_pinned` entry's `check.command` via `sh -c` from the repository
//! root, one at a time, each under a per-command timeout (default 900s,
//! overridable with `PRIMITIVES_CHECK_TIMEOUT_SECS`). `ci_enforced` checks
//! are skipped (the named workflow runs them), as are `gap` and
//! `documented_process` entries, which carry no checks by definition. Any
//! failing check fails the run. The flag is an operator opt-in; CI uses the
//! inventory-only default.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    schema: String,
    primitives: Vec<Primitive>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Composition {
    schema: String,
    edges: Vec<Edge>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edge {
    id: String,
    from: String,
    to: String,
    via: String,
    pre: String,
    post: String,
    failure: String,
    status: Status,
    owner: String,
    enforced_at: PathBuf,
    note: Option<String>,
    check: Option<Check>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Primitive {
    id: String,
    tier: Tier,
    name: String,
    assertion: String,
    status: Status,
    scope: String,
    owner: String,
    enforced_at: PathBuf,
    note: Option<String>,
    check: Option<Check>,
}

#[derive(Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Tier {
    Constitutional,
    Architectural,
    Runtime,
}

#[derive(Deserialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Status {
    RuntimeEnforced,
    CiEnforced,
    TestPinned,
    DocumentedProcess,
    Gap,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    path: PathBuf,
    symbol: Option<String>,
    command: String,
}

fn present(text: &str) -> Result<()> {
    ensure!(
        !text.trim().is_empty() && !text.trim_start().starts_with("MISSING"),
        "missing required value"
    );
    Ok(())
}

fn repo_file(root: &Path, relative: &Path) -> Result<PathBuf> {
    ensure!(
        !relative.as_os_str().is_empty()
            && relative
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
        "expected a repository-relative path: {}",
        relative.display()
    );
    let resolved = root
        .join(relative)
        .canonicalize()
        .with_context(|| format!("missing file {}", relative.display()))?;
    ensure!(
        resolved.starts_with(root) && resolved.is_file(),
        "path escapes repository or is not a file: {}",
        relative.display()
    );
    Ok(resolved)
}

/// Shared check validation for any entry claiming enforced status.
fn validate_check(root: &Path, id: &str, check: &Check) -> Result<()> {
    present(&check.command)?;
    let check_path = repo_file(root, &check.path)?;
    if let Some(symbol) = &check.symbol {
        present(symbol)?;
        let is_rust = check.path.extension().is_some_and(|ext| ext == "rs");
        if is_rust {
            let source = std::fs::read_to_string(&check_path)?;
            ensure!(
                source.contains(&format!("fn {symbol}(")),
                "{id} check symbol not found: {symbol}"
            );
        }
    }
    Ok(())
}

fn validate_status_shape(
    id: &str,
    status: &Status,
    enforced_at: &Path,
    check: &Option<Check>,
) -> Result<()> {
    let has_check = check.is_some();
    match status {
        Status::Gap => ensure!(
            !has_check,
            "{id}: a gap is a gap — remove its check rather than dress it as enforced"
        ),
        Status::CiEnforced => ensure!(
            enforced_at.starts_with(".github/workflows"),
            "{id}: ci_enforced must name the enforcing workflow (.github/workflows/...)"
        ),
        _ => {}
    }
    Ok(())
}

struct Validated {
    reports: Vec<String>,
    runnable: Vec<(String, String)>,
    gaps: usize,
}

fn validate(root: &Path, text: &str) -> Result<Validated> {
    let root = root.canonicalize()?;
    let registry: Registry =
        serde_yaml_neo::from_str(text).context("invalid primitive registry")?;
    ensure!(
        registry.schema == "primitives/1",
        "expected schema \"primitives/1\", got {:?}",
        registry.schema
    );
    ensure!(
        !registry.primitives.is_empty(),
        "primitive registry is empty"
    );
    let mut ids = HashSet::new();
    let mut reports = Vec::new();
    let mut runnable = Vec::new();
    let mut gaps = 0usize;
    for primitive in registry.primitives {
        for field in [
            &primitive.id,
            &primitive.name,
            &primitive.assertion,
            &primitive.scope,
            &primitive.owner,
        ] {
            present(field)?;
        }
        ensure!(
            ids.insert(primitive.id.clone()),
            "duplicate id {}",
            primitive.id
        );
        let tier = match primitive.tier {
            Tier::Constitutional => "constitutional",
            Tier::Architectural => "architectural",
            Tier::Runtime => "runtime",
        };
        repo_file(&root, &primitive.enforced_at)?;
        validate_status_shape(
            &primitive.id,
            &primitive.status,
            &primitive.enforced_at,
            &primitive.check,
        )?;
        let enforced = matches!(
            primitive.status,
            Status::RuntimeEnforced | Status::CiEnforced | Status::TestPinned
        );
        if enforced {
            let check = primitive.check.as_ref().with_context(|| {
                format!(
                    "{} claims {:?} but carries no check",
                    primitive.id, primitive.status
                )
            })?;
            validate_check(&root, &primitive.id, check)?;
        } else if let Some(check) = primitive.check.as_ref() {
            // Documented processes may still name a probe, but it must be real.
            present(&check.command)?;
            repo_file(&root, &check.path)?;
        }
        if matches!(
            primitive.status,
            Status::RuntimeEnforced | Status::TestPinned
        ) {
            runnable.push((
                primitive.id.clone(),
                primitive
                    .check
                    .as_ref()
                    .expect("enforced implies check")
                    .command
                    .clone(),
            ));
        }
        match primitive.status {
            Status::Gap => gaps += 1,
            Status::CiEnforced | Status::RuntimeEnforced | Status::TestPinned => {}
            Status::DocumentedProcess => {}
        }
        let status = match primitive.status {
            Status::RuntimeEnforced => "runtime_enforced",
            Status::CiEnforced => "ci_enforced",
            Status::TestPinned => "test_pinned",
            Status::DocumentedProcess => "documented_process",
            Status::Gap => "gap",
        };
        let mut line = format!(
            "{} [{}] {status}; scope={}; owner={}",
            primitive.id, tier, primitive.scope, primitive.owner
        );
        if let Some(note) = &primitive.note {
            line.push_str(&format!("; note={}", note.trim()));
        }
        let runnable_note = match primitive.status {
            Status::RuntimeEnforced | Status::TestPinned => "check runnable via --run-checks",
            Status::CiEnforced => "check runs in the named workflow, not here",
            Status::Gap => "no check — declared gap",
            Status::DocumentedProcess => "no gate by design",
        };
        reports.push(format!("{line} ({runnable_note})"));
    }
    Ok(Validated {
        reports,
        runnable,
        gaps,
    })
}

fn status_name(status: &Status) -> &'static str {
    match status {
        Status::RuntimeEnforced => "runtime_enforced",
        Status::CiEnforced => "ci_enforced",
        Status::TestPinned => "test_pinned",
        Status::DocumentedProcess => "documented_process",
        Status::Gap => "gap",
    }
}

fn runnable_note(status: &Status) -> &'static str {
    match status {
        Status::RuntimeEnforced | Status::TestPinned => "check runnable via --run-checks",
        Status::CiEnforced => "check runs in the named workflow, not here",
        Status::Gap => "no check — declared gap",
        Status::DocumentedProcess => "no gate by design",
    }
}

fn is_enforced(status: &Status) -> bool {
    matches!(
        status,
        Status::RuntimeEnforced | Status::CiEnforced | Status::TestPinned
    )
}

fn is_runnable(status: &Status) -> bool {
    matches!(status, Status::RuntimeEnforced | Status::TestPinned)
}

fn validate_composition(root: &Path, text: &str) -> Result<Validated> {
    let root = root.canonicalize()?;
    let registry: Composition =
        serde_yaml_neo::from_str(text).context("invalid composition registry")?;
    ensure!(
        registry.schema == "composition/1",
        "expected schema \"composition/1\", got {:?}",
        registry.schema
    );
    ensure!(!registry.edges.is_empty(), "composition registry is empty");
    let mut ids = HashSet::new();
    let mut reports = Vec::new();
    let mut runnable = Vec::new();
    let mut gaps = 0usize;
    for edge in registry.edges {
        for (name, field) in [
            ("id", &edge.id),
            ("from", &edge.from),
            ("to", &edge.to),
            ("via", &edge.via),
            ("pre", &edge.pre),
            ("post", &edge.post),
            ("failure", &edge.failure),
            ("owner", &edge.owner),
        ] {
            let _ = name;
            present(field)?;
        }
        ensure!(ids.insert(edge.id.clone()), "duplicate id {}", edge.id);
        repo_file(&root, &edge.enforced_at)?;
        validate_status_shape(&edge.id, &edge.status, &edge.enforced_at, &edge.check)?;
        if is_enforced(&edge.status) {
            let check = edge.check.as_ref().with_context(|| {
                format!("{} claims {:?} but carries no check", edge.id, edge.status)
            })?;
            validate_check(&root, &edge.id, check)?;
        } else if let Some(check) = edge.check.as_ref() {
            present(&check.command)?;
            repo_file(&root, &check.path)?;
        }
        if is_runnable(&edge.status) {
            runnable.push((
                edge.id.clone(),
                edge.check
                    .as_ref()
                    .expect("runnable implies check")
                    .command
                    .clone(),
            ));
        }
        if matches!(edge.status, Status::Gap) {
            gaps += 1;
        }
        let mut line = format!(
            "{} {} -> {} [{}] {}; owner={}",
            edge.id,
            edge.from,
            edge.to,
            status_name(&edge.status),
            edge.via,
            edge.owner
        );
        if let Some(note) = &edge.note {
            line.push_str(&format!("; note={}", note.trim()));
        }
        reports.push(format!("{line} ({})", runnable_note(&edge.status)));
    }
    Ok(Validated {
        reports,
        runnable,
        gaps,
    })
}

enum CheckOutcome {
    Passed,
    Failed(Option<i32>),
    TimedOut,
}

fn run_check(root: &Path, command: &str, timeout: Duration) -> Result<CheckOutcome> {
    // Deliberately blocking: synchronous check runner with its own deadline
    // loop; smol's Command does not preserve the stdio configuration.
    #[allow(clippy::disallowed_methods)]
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(root)
        .stdin(Stdio::null())
        .spawn()
        .with_context(|| format!("failed to spawn check: {command}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                return Ok(if status.success() {
                    CheckOutcome::Passed
                } else {
                    CheckOutcome::Failed(status.code())
                });
            }
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(CheckOutcome::TimedOut);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

#[derive(Deserialize)]
struct SchemaProbe {
    schema: String,
}

fn parse_registry(root: &Path, text: &str) -> Result<Validated> {
    let probe: SchemaProbe = serde_yaml_neo::from_str(text).context("registry missing schema")?;
    match probe.schema.as_str() {
        "primitives/1" => validate(root, text),
        "composition/1" => validate_composition(root, text),
        other => bail!("unknown registry schema {other:?}"),
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let Some(root) = args.next() else {
        bail!("usage: check_primitives ROOT REGISTRY [REGISTRY ...] [--run-checks]");
    };
    let mut registries = Vec::new();
    let mut run_checks = false;
    let mut max_gaps: Option<usize> = None;
    while let Some(arg) = args.next() {
        if arg == "--run-checks" {
            run_checks = true;
        } else if arg == "--max-gaps" {
            let value = args.next().context("--max-gaps needs a value")?;
            max_gaps = Some(
                value
                    .to_str()
                    .and_then(|v| v.parse::<usize>().ok())
                    .context("--max-gaps must be a non-negative integer")?,
            );
        } else {
            registries.push(PathBuf::from(arg));
        }
    }
    ensure!(
        !registries.is_empty(),
        "usage: check_primitives ROOT REGISTRY [REGISTRY ...] [--run-checks] [--max-gaps N]"
    );
    let root = Path::new(&root).canonicalize()?;
    let mut total = 0usize;
    let mut gaps = 0usize;
    let mut runnable: Vec<(String, String)> = Vec::new();
    for registry in &registries {
        let text = std::fs::read_to_string(registry)
            .with_context(|| format!("cannot read registry {}", registry.display()))?;
        let validated = parse_registry(&root, &text)?;
        println!("== {}", registry.display());
        for report in &validated.reports {
            println!("{report}");
        }
        println!(
            "  -> {} entries, {} gap(s)",
            validated.reports.len(),
            validated.gaps
        );
        total += validated.reports.len();
        gaps += validated.gaps;
        runnable.extend(validated.runnable);
    }
    let mut seen = HashSet::new();
    runnable.retain(|(_, command)| seen.insert(command.clone()));
    println!(
        "Inventory valid: {total} entries across {} file(s), {gaps} gap(s) declared.",
        registries.len()
    );
    if let Some(max) = max_gaps {
        ensure!(
            gaps <= max,
            "gap ratchet: {gaps} declared gap(s) exceeds the ratcheted maximum {max}; \
             close a gap or lower --max-gaps to ratchet down"
        );
        println!("Gap ratchet: {gaps} gap(s) within the ratcheted maximum {max}.");
    }
    if !run_checks {
        println!(
            "Checks not executed (inventory only). Pass --run-checks to execute runtime_enforced/test_pinned commands."
        );
        return Ok(());
    }
    let timeout = std::env::var("PRIMITIVES_CHECK_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(900));
    let mut failures = 0usize;
    for (id, command) in &runnable {
        println!("--- running {id}: {command}");
        match run_check(&root, command, timeout)? {
            CheckOutcome::Passed => println!("PASS {id}"),
            CheckOutcome::Failed(code) => {
                failures += 1;
                eprintln!("FAIL {id} (exit {code:?})");
            }
            CheckOutcome::TimedOut => {
                failures += 1;
                eprintln!("FAIL {id} (timed out after {timeout:?})");
            }
        }
    }
    println!(
        "Checks executed: {} ran, {failures} failed.",
        runnable.len()
    );
    ensure!(failures == 0, "{failures} primitive check(s) failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn fixture(status: &str, check_yaml: &str) -> String {
        format!(
            "schema: primitives/1\nprimitives:\n  - id: p1\n    tier: architectural\n    name: n\n    assertion: a\n    status: {status}\n    scope: s\n    owner: o\n    enforced_at: kask/crates/hkask-regulation/Cargo.toml\n{check_yaml}"
        )
    }

    /// The live registry must be structurally valid — this is the CI edge.
    #[test]
    fn repository_registry_is_structurally_valid() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let text = std::fs::read_to_string(root.join("kask/registry/primitives.yaml"))?;
        let validated = validate(&root, &text)?;
        assert!(!validated.reports.is_empty());
        Ok(())
    }

    #[test]
    fn run_check_reports_exit_status() {
        let root = Path::new("/");
        assert!(matches!(
            run_check(root, "exit 0", Duration::from_secs(5)).unwrap(),
            CheckOutcome::Passed
        ));
        assert!(matches!(
            run_check(root, "exit 3", Duration::from_secs(5)).unwrap(),
            CheckOutcome::Failed(Some(3))
        ));
        assert!(matches!(
            run_check(root, "sleep 2", Duration::from_millis(100)).unwrap(),
            CheckOutcome::TimedOut
        ));
    }

    /// The live composition registry must be structurally valid too.
    #[test]
    fn repository_composition_is_structurally_valid() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let text = std::fs::read_to_string(root.join("kask/registry/composition.yaml"))?;
        let validated = validate_composition(&root, &text)?;
        assert!(!validated.reports.is_empty());
        Ok(())
    }

    #[test]
    fn composition_rejects_missing_field_and_foreign_ci_enforced() {
        let missing = "schema: composition/1\nedges:\n  - id: e1\n    from: a\n    to: b\n    via: v\n    pre: p\n    post: q\n    status: documented_process\n    owner: o\n    enforced_at: kask/Cargo.toml\n";
        assert!(validate_composition(&root(), missing).is_err());
        let bad_ci = "schema: composition/1\nedges:\n  - id: e1\n    from: a\n    to: b\n    via: v\n    pre: p\n    post: q\n    failure: f\n    status: ci_enforced\n    owner: o\n    enforced_at: kask/Cargo.toml\n    check:\n      path: kask/Cargo.toml\n      command: true\n";
        assert!(validate_composition(&root(), bad_ci).is_err());
        let gap_with_check = bad_ci.replace("status: ci_enforced", "status: gap");
        assert!(validate_composition(&root(), &gap_with_check).is_err());
    }

    #[test]
    fn rejects_malformed_and_empty() {
        for text in [
            "",
            "[",
            "schema: primitives/1\nprimitives: []",
            "schema: primitives/2\nprimitives: []",
        ] {
            assert!(validate(&root(), text).is_err(), "{text}");
        }
    }

    #[test]
    fn gap_forbids_a_check() {
        let gap = fixture(
            "gap",
            "    check:\n      path: kask/Cargo.toml\n      command: make it pass\n",
        );
        assert!(validate(&root(), &gap).is_err());
    }

    #[test]
    fn enforced_status_requires_real_check() {
        assert!(validate(&root(), &fixture("ci_enforced", "")).is_err());
        assert!(validate(&root(), &fixture("runtime_enforced", "")).is_err());
        assert!(validate(&root(), &fixture("test_pinned", "")).is_err());
        let good = fixture(
            "ci_enforced",
            "",
        )
        // ci_enforced also requires a workflow enforced_at; fixture has a
        // crate manifest there, so this must fail too.
        ;
        assert!(validate(&root(), &good).is_err());
    }

    #[test]
    fn paths_cannot_escape_repository() {
        for bad in ["../outside.yaml", "/etc/passwd"] {
            let text = fixture("documented_process", "")
                .replace("kask/crates/hkask-regulation/Cargo.toml", bad);
            assert!(validate(&root(), &text).is_err(), "{bad}");
        }
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let doubled = format!(
            "{}  - id: p1\n    tier: runtime\n    name: n2\n    assertion: a\n    status: documented_process\n    scope: s\n    owner: o\n    enforced_at: kask/Cargo.toml\n",
            fixture("documented_process", "")
        );
        assert!(validate(&root(), &doubled).is_err());
    }
}
