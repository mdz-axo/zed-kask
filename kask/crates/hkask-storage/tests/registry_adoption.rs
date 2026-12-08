//! Source-level regression gate for the one-pool-per-canonical-path invariant.
//!
//! The storage API cannot express "this caller may bypass the registry" in a
//! way the compiler can check: `Database::open` remains public for one-shot
//! maintenance, and `open_database` remains for test/maintenance fixtures. So
//! the production adoption boundary is pinned the way the repository pins its
//! other composition-root invariants — by scanning the source.
//!
//! Scope: every `.rs` file under `kask/` and `crates/zed/src/`, except build
//! output. Test files are allowed to use the non-registry fixture opener; they
//! must still pass a registry to the store-level constructors.

use std::path::{Path, PathBuf};

fn rust_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

fn is_test_file(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.contains("/tests/")
        || text.ends_with("/tests.rs")
        || text.ends_with("_tests.rs")
        || text.ends_with("test_support.rs")
}

fn scanned_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repository root");
    let mut files = Vec::new();
    for subtree in ["kask", "crates/zed/src"] {
        rust_files(&root.join(subtree), &mut files);
    }
    files.sort();
    files
}

#[test]
fn retired_storage_openers_are_absent() {
    // Needles are split via `concat!` so this test's own source cannot
    // satisfy them (the repository's source-pin convention).
    const RETIRED: &[&str] = &[
        concat!("open_or_", "repair"),
        concat!("open_regulation_", "archive"),
        concat!("open_curator_store_set_", "with_registry"),
        concat!("open_existing_", "with_registry"),
        concat!("open_curator_", "regulation_archive"),
    ];
    for path in scanned_files() {
        let text = std::fs::read_to_string(&path).expect("read source");
        for (index, line) in text.lines().enumerate() {
            for retired in RETIRED {
                assert!(
                    !line.contains(retired),
                    "{}:{}: retired storage opener `{retired}` is referenced",
                    path.display(),
                    index + 1
                );
            }
        }
    }
}

#[test]
fn non_registry_storage_free_openers_stay_out_of_production() {
    for path in scanned_files() {
        if is_test_file(&path) {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read source");
        for (index, line) in text.lines().enumerate() {
            assert!(
                !line.contains("hkask_storage::open_existing("),
                "{}:{}: `open_existing` was deleted; open through the registry",
                path.display(),
                index + 1
            );
            assert!(
                !line.contains("hkask_storage::open_database("),
                "{}:{}: production code must use `open_database_with_registry`",
                path.display(),
                index + 1
            );
        }
    }
}

#[test]
fn store_level_openers_pass_a_registry() {
    const OPENERS: &[(&str, usize)] = &[
        (concat!("MemoryStore::", "open("), 6),
        (concat!("MemoryStore::", "open_existing("), 6),
        (concat!("open_", "server_db("), 6),
        (concat!("open_curator_store_", "set("), 4),
    ];
    for path in scanned_files() {
        let text = std::fs::read_to_string(&path).expect("read source");
        let lines: Vec<&str> = text.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            for (opener, window) in OPENERS {
                if !line.contains(opener) {
                    continue;
                }
                let tail = lines[index..lines.len().min(index + window + 1)].join("\n");
                assert!(
                    tail.contains("registry") || tail.contains("Registry"),
                    "{}:{}: `{opener}` must pass a DatabaseRegistry",
                    path.display(),
                    index + 1
                );
            }
        }
    }
}
