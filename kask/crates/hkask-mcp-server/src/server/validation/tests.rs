use super::*;

/// expect: "A symlink planted on the write destination between the
/// containment check and the open is refused, not followed" [P4]
/// (repair-plan F4's symlink-race ask: the final component is checked
/// again immediately before the atomic rename, and a swapped link is
/// refused as invalid_argument rather than followed).
#[test]
#[cfg(unix)]
fn write_contained_refuses_a_final_component_symlink() -> Result<(), Box<dyn std::error::Error>> {
    // Fixtures must live inside an allowed root (the crate dir for tests);
    // the symlink TARGET may be anywhere — the refusal happens at open.
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let outside = tempfile::tempdir()?;
    let real_target = outside.path().join("escaped.txt");
    // The destination inside the contained root is a symlink pointing out.
    let symlinked = dir.path().join("output.txt");
    std::os::unix::fs::symlink(&real_target, &symlinked)?;

    let contained_root = dir.path().to_string_lossy().to_string();
    let destination = format!("{contained_root}/output.txt");
    let error = write_contained(&destination, b"payload").expect_err("symlink refused");
    assert_eq!(
        error.kind,
        hkask_types::McpErrorKind::InvalidArgument,
        "the refusal is a caller-input problem: {error}"
    );
    assert!(
        error.to_string().contains("symlink"),
        "message names the refusal: {error}"
    );
    // The escape never happened: the outside target was not created.
    assert!(
        !real_target.exists(),
        "the symlinked write must not have reached the outside target"
    );
    Ok(())
}

/// expect: "A hardlink at the destination cannot redirect a contained write
/// to an outside inode" [P4]
#[test]
#[cfg(unix)]
fn write_contained_replaces_a_hardlink_without_touching_the_outside_inode()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    // The hardlink must stay on one filesystem; the distinct directory
    // stands in for an outside location while satisfying that constraint.
    let outside = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let outside_target = outside.path().join("outside.txt");
    std::fs::write(&outside_target, b"outside-original")?;
    let destination = dir.path().join("output.txt");
    std::fs::hard_link(&outside_target, &destination)?;

    let written = write_contained(&destination.to_string_lossy(), b"safe")?;
    assert_eq!(written, destination);
    assert_eq!(std::fs::read(&destination)?, b"safe");
    assert_eq!(
        std::fs::read(&outside_target)?,
        b"outside-original",
        "the outside hardlink target must keep its original bytes"
    );
    Ok(())
}

/// expect: "contain_for_write itself refuses a dangling symlink pointing
/// outside the allowed root (SEC-05), protecting callers that do not use
/// write_contained's atomic writer." [P4]
#[test]
#[cfg(unix)]
fn contain_for_write_refuses_dangling_symlink_escape() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let outside = tempfile::tempdir()?;
    let outside_target = outside.path().join("escaped-new.jsonl");
    let symlinked = dir.path().join("out.jsonl");
    std::os::unix::fs::symlink(&outside_target, &symlinked)?;

    let err = contain_for_write(&symlinked.to_string_lossy())
        .expect_err("dangling symlink must be refused by contain_for_write");
    assert_eq!(err.kind, hkask_types::McpErrorKind::InvalidArgument);
    assert!(
        err.to_string().contains("symlink"),
        "error should name the symlink refusal: {err}"
    );
    Ok(())
}

/// expect: "A symlink whose target is INSIDE the allowed root still works —
/// canonicalize resolves it at check time, so the atomic writer places
/// the real file, not the link" [P4] (the legitimate-use boundary of the
/// F4 fix: only the check-to-open RACE refuses, not operator symlinks).
#[test]
#[cfg(unix)]
fn write_contained_follows_a_symlink_resolved_to_an_inside_root_target()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let real = dir.path().join("real.txt");
    std::fs::write(&real, b"before")?;
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&real, &link)?;

    let written = write_contained(&link.to_string_lossy(), b"after")?;
    // The write landed on the symlink's RESOLVED target.
    assert_eq!(std::fs::read(&real)?, b"after");
    assert_eq!(written, real.canonicalize()?);
    Ok(())
}

/// expect: "Atomic replacement preserves an existing destination's
/// permissions and gives a new destination an owner-only mode" [P4]
#[test]
#[cfg(unix)]
fn write_contained_preserves_existing_mode_and_protects_new_files()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let existing = dir.path().join("existing.txt");
    std::fs::write(&existing, b"before")?;
    std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o640))?;

    write_contained(&existing.to_string_lossy(), b"after")?;
    assert_eq!(
        std::fs::metadata(&existing)?.permissions().mode() & 0o777,
        0o640
    );

    let new_file = dir.path().join("new.txt");
    write_contained(&new_file.to_string_lossy(), b"new")?;
    assert_eq!(
        std::fs::metadata(&new_file)?.permissions().mode() & 0o777,
        0o600
    );
    Ok(())
}

/// expect: "A normal contained write still lands" [P4]
#[test]
fn write_contained_writes_a_plain_destination() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let destination = dir.path().join("output.txt");
    let written = write_contained(&destination.to_string_lossy(), b"payload")?;
    assert_eq!(std::fs::read(&written)?, b"payload");
    Ok(())
}

/// Run this test's child branch in an isolated subprocess — the shared
/// parent tail of the env-sensitive containment tests: a fresh tempdir
/// with the caller's subdirectories, the current executable re-invoked
/// with `--exact <test_name>` from `work/`, the child marker env var
/// set, and the data/artifacts roots redirected into the tempdir. The
/// child branch's assertions are each test's own; the harness asserts
/// the child exited 0, surfacing its output on failure.
#[allow(
    clippy::disallowed_methods,
    reason = "isolated synchronous test subprocess; never runs on GPUI"
)]
fn run_child_exact(
    child_env: &'static str,
    test_name: &str,
    dirs: &[&str],
) -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    for name in dirs {
        std::fs::create_dir(directory.path().join(name))?;
    }
    let output = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", test_name])
        .current_dir(directory.path().join("work"))
        .env(child_env, "1")
        .env("HKASK_DATA_DIR", directory.path().join("data"))
        .env("HKASK_ARTIFACTS_DIR", directory.path().join("artifacts"))
        .output()?;
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

/// expect: "New relative outputs work without weakening path containment" [P4]
#[test]
fn relative_write_paths_preserve_containment() -> Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "HKASK_RELATIVE_WRITE_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let cwd = std::env::current_dir()?.canonicalize()?;
        for name in ["output.txt", "new/nested/output.txt"] {
            let destination = contain_for_write(name).expect("new relative output");
            assert_eq!(destination, cwd.join(name));
            assert_eq!(
                destination,
                contain_for_write(&format!("./{name}")).expect("dot-prefixed output")
            );
            assert_eq!(
                destination,
                contain_for_write(cwd.join(name).to_str().expect("UTF-8 test path"))
                    .expect("absolute output")
            );
            std::fs::create_dir_all(destination.parent().expect("parent"))?;
            std::fs::write(&destination, "output")?;
            assert_eq!(
                contain_for_write(name).expect("existing output"),
                destination
            );
            assert_eq!(contain_for_read(name).expect("existing input"), destination);
        }
        assert!(contain_for_write("../outside/escape.txt").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("../outside", "escape")?;
            assert!(contain_for_write("escape/output.txt").is_err());
            assert!(contain_for_write("escape/nested/output.txt").is_err());
        }
        return Ok(());
    }
    // Only the child changes CWD/env; other tests retain their process state.
    run_child_exact(
        CHILD,
        "server::validation::tests::relative_write_paths_preserve_containment",
        &["work", "outside", "data", "artifacts"],
    )
}

/// A server may write only inside its own `{server}-mcp/` folder of the
/// visible artifacts tree; the tree's top level and other servers' folders
/// are rejected, while reads across the whole tree stay allowed
/// (standardized-artifact-storage §0, operator ruling 2026-09-24).
#[test]
fn artifact_writes_are_confined_to_the_owning_server() -> Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "HKASK_ARTIFACT_OWNER_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let artifacts = hkask_types::agent_paths::resolve_artifacts_dir();
        let other = artifacts.join("media-mcp").join("generated");
        std::fs::create_dir_all(&other)?;
        std::fs::write(other.join("input.txt"), "input")?;
        set_artifact_owner("hkask-mcp-corpus");

        let own = artifacts.join("corpus-mcp").join("qa").join("out.jsonl");
        assert!(
            contain_for_write(own.to_str().ok_or("utf-8")?).is_ok(),
            "the owner's folder accepts writes, and is created on demand"
        );
        for path in [
            artifacts.join("loose-folder").join("out.jsonl"),
            artifacts.join("out.jsonl"),
            other.join("out.jsonl"),
        ] {
            assert!(
                contain_for_write(path.to_str().ok_or("utf-8")?).is_err(),
                "write outside corpus-mcp/ must be rejected: {}",
                path.display()
            );
        }
        assert!(
            contain_for_read(other.join("input.txt").to_str().ok_or("utf-8")?).is_ok(),
            "reads may use another server's output"
        );
        return Ok(());
    }
    run_child_exact(
        CHILD,
        "server::validation::tests::artifact_writes_are_confined_to_the_owning_server",
        &["work", "data", "artifacts"],
    )
}

/// D28-1: a server may write only inside its own `mcp/{owner}/` and
/// `agents/{owner}/` subtrees of the data dir; other servers' DBs and
/// the data-dir top level are rejected, while reads stay whole-tree.
#[test]
fn data_writes_are_confined_to_the_owning_server() -> Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "HKASK_DATA_OWNER_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let data = hkask_types::agent_paths::resolve_data_dir();
        let other = data.join("mcp").join("media");
        std::fs::create_dir_all(&other)?;
        std::fs::write(other.join("input.txt"), "input")?;
        set_artifact_owner("hkask-mcp-corpus");

        for own in [
            data.join("mcp").join("corpus").join("qa").join("out.jsonl"),
            data.join("agents").join("corpus").join("agent.db"),
        ] {
            assert!(
                contain_for_write(own.to_str().ok_or("utf-8")?).is_ok(),
                "the owner's subtree accepts writes: {}",
                own.display()
            );
        }
        for path in [
            data.join("mcp").join("media").join("out.db"),
            data.join("agents").join("curator").join("curator.db"),
            data.join("loose.db"),
        ] {
            assert!(
                contain_for_write(path.to_str().ok_or("utf-8")?).is_err(),
                "write outside the owner's subtrees must be rejected: {}",
                path.display()
            );
        }
        assert!(
            contain_for_read(other.join("input.txt").to_str().ok_or("utf-8")?).is_ok(),
            "reads may use another server's data"
        );
        return Ok(());
    }
    run_child_exact(
        CHILD,
        "server::validation::tests::data_writes_are_confined_to_the_owning_server",
        &["work", "data", "artifacts"],
    )
}

/// A server that never recorded an owner cannot write the internal data
/// tree at all (fail closed); reads remain whole-tree.
#[test]
fn data_writes_require_a_recorded_owner() -> Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "HKASK_DATA_OWNER_REQUIRED_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let data = hkask_types::agent_paths::resolve_data_dir();
        let target = data.join("mcp").join("corpus").join("out.db");
        assert!(
            contain_for_write(target.to_str().ok_or("utf-8")?).is_err(),
            "no owner means no data-dir write root"
        );
        return Ok(());
    }
    run_child_exact(
        CHILD,
        "server::validation::tests::data_writes_require_a_recorded_owner",
        &["work", "data", "artifacts"],
    )
}

/// The containment must accept paths under the CWD (the project root
/// when launched per-project). This is the pre-existing behavior the
/// multi-root change must preserve.
#[test]
fn contain_accepts_cwd_relative_path() {
    // The test binary's CWD is the crate root — a relative path under it
    // must resolve and be accepted.
    let result = contain_for_read("Cargo.toml");
    assert!(result.is_ok(), "relative path under CWD must be accepted");
}

/// The containment must accept absolute paths under the CWD.
#[test]
fn contain_accepts_absolute_cwd_path() {
    let cwd = std::env::current_dir().expect("cwd must resolve");
    let target = cwd.join("Cargo.toml");
    let result = contain_for_read(target.to_str().expect("utf-8 path"));
    assert!(result.is_ok(), "absolute path under CWD must be accepted");
}

/// The containment must accept paths under the kask data dir (D28 —
/// where MCP server DBs live). This is the new behavior.
#[test]
fn contain_accepts_data_dir_path() {
    let data_dir = hkask_types::agent_paths::resolve_data_dir();
    // The data dir itself may not exist in the test environment; create
    // a temp marker file to canonicalize against.
    std::fs::create_dir_all(&data_dir).expect("data dir must be creatable");
    let marker = data_dir.join(".containment-test-marker");
    std::fs::write(&marker, b"test").expect("marker must be writable");
    let result = contain_for_read(marker.to_str().expect("utf-8 path"));
    std::fs::remove_file(&marker).ok();
    assert!(result.is_ok(), "path under data dir must be accepted");
}

/// The containment must accept paths under the kask artifacts dir (D28 —
/// where user-facing artifacts live). This is the new behavior.
#[test]
fn contain_accepts_artifacts_dir_path() {
    let artifacts_dir = hkask_types::agent_paths::resolve_artifacts_dir();
    std::fs::create_dir_all(&artifacts_dir).expect("artifacts dir must be creatable");
    let marker = artifacts_dir.join(".containment-test-marker");
    std::fs::write(&marker, b"test").expect("marker must be writable");
    let result = contain_for_read(marker.to_str().expect("utf-8 path"));
    std::fs::remove_file(&marker).ok();
    assert!(result.is_ok(), "path under artifacts dir must be accepted");
}

/// The containment must reject paths outside all allowed roots —
/// e.g. `/etc/passwd` (CWE-22).
#[test]
fn contain_rejects_etc_passwd() {
    let result = contain_for_read("/etc/passwd");
    assert!(result.is_err(), "/etc/passwd must be rejected");
}

/// The containment must reject traversal escapes (CWE-73).
#[test]
fn contain_rejects_traversal_escape() {
    // `..` from the CWD lands outside the CWD; unless the parent happens
    // to be the data dir or artifacts dir (it is not — it's the workspace
    // root containing all crates), this must be rejected.
    let result = contain_for_read("../../../etc/passwd");
    assert!(result.is_err(), "traversal escape must be rejected");
}

/// The containment must reject nonexistent paths (read mode requires
/// the target to exist for canonicalization).
#[test]
fn contain_rejects_nonexistent_read_path() {
    // Outside all allowed roots: same containment refusal (no existence oracle).
    let outside = contain_for_read("/definitely/does/not/exist.txt")
        .expect_err("nonexistent outside read path must be rejected");
    assert_eq!(outside.kind, hkask_types::McpErrorKind::InvalidArgument);

    // Inside an allowed root (CWD): clearly reported as NotFound (CO2-20).
    let inside = contain_for_read("definitely-does-not-exist-co2-20.txt")
        .expect_err("nonexistent inside read path must be NotFound");
    assert_eq!(inside.kind, hkask_types::McpErrorKind::NotFound);
}
