//! Bounded ZIP-container preflight for the Office backends.
//!
//! DOCX, PPTX, and XLSX are ZIP containers. Their parsers accept a path or
//! byte slice and expand entries internally, so a small compressed input can
//! otherwise drive a large allocation. This module checks the central
//! directory and then reads every entry through a bounded reader before the
//! third-party parser sees the archive.

use std::io::{Cursor, Read, Seek};

use super::BackendError;

/// Compressed input ceiling, matching the corpus read cap.
const MAX_COMPRESSED_BYTES: u64 = crate::path_safety::MAX_READ_BYTES;
/// Number of ZIP entries accepted before parsing.
pub(super) const MAX_ARCHIVE_ENTRIES: usize = 4_096;
/// Maximum actual expanded bytes for one entry.
pub(super) const MAX_ARCHIVE_ENTRY_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum actual expanded bytes across the whole archive.
pub(super) const MAX_ARCHIVE_TOTAL_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub(super) struct ArchiveBudget {
    pub(super) max_compressed_bytes: u64,
    pub(super) max_entries: usize,
    pub(super) max_entry_uncompressed_bytes: u64,
    pub(super) max_total_uncompressed_bytes: u64,
}

impl ArchiveBudget {
    pub(super) const DEFAULT: Self = Self {
        max_compressed_bytes: MAX_COMPRESSED_BYTES,
        max_entries: MAX_ARCHIVE_ENTRIES,
        max_entry_uncompressed_bytes: MAX_ARCHIVE_ENTRY_UNCOMPRESSED_BYTES,
        max_total_uncompressed_bytes: MAX_ARCHIVE_TOTAL_UNCOMPRESSED_BYTES,
    };
}

/// Read a compressed Office file without allowing a race past the cap.
pub(super) fn read_compressed(path: &str) -> Result<Vec<u8>, BackendError> {
    read_compressed_with_budget(path, ArchiveBudget::DEFAULT)
}

fn read_compressed_with_budget(path: &str, budget: ArchiveBudget) -> Result<Vec<u8>, BackendError> {
    let file = std::fs::File::open(path).map_err(|source| BackendError::Read {
        path: path.to_string(),
        source,
    })?;
    let mut bytes = Vec::new();
    file.take(budget.max_compressed_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| BackendError::Read {
            path: path.to_string(),
            source,
        })?;
    if bytes.len() as u64 > budget.max_compressed_bytes {
        return Err(budget_error(
            "office",
            path,
            "compressed bytes",
            bytes.len() as u64,
            budget.max_compressed_bytes,
        ));
    }
    Ok(bytes)
}

/// Preflight an archive at `path` using the production budget.
pub(super) fn preflight_path(path: &str, format: &'static str) -> Result<(), BackendError> {
    preflight_path_with_budget(path, format, ArchiveBudget::DEFAULT)
}

fn preflight_path_with_budget(
    path: &str,
    format: &'static str,
    budget: ArchiveBudget,
) -> Result<(), BackendError> {
    let file = std::fs::File::open(path).map_err(|source| BackendError::Read {
        path: path.to_string(),
        source,
    })?;
    let metadata = file.metadata().map_err(|source| BackendError::Read {
        path: path.to_string(),
        source,
    })?;
    if metadata.len() > budget.max_compressed_bytes {
        return Err(budget_error(
            format,
            path,
            "compressed bytes",
            metadata.len(),
            budget.max_compressed_bytes,
        ));
    }
    preflight_reader(file, path, format, budget)
}

/// Preflight an in-memory archive using the production budget.
pub(super) fn preflight_bytes(
    bytes: &[u8],
    path: &str,
    format: &'static str,
) -> Result<(), BackendError> {
    preflight_bytes_with_budget(bytes, path, format, ArchiveBudget::DEFAULT)
}

fn preflight_bytes_with_budget(
    bytes: &[u8],
    path: &str,
    format: &'static str,
    budget: ArchiveBudget,
) -> Result<(), BackendError> {
    if bytes.len() as u64 > budget.max_compressed_bytes {
        return Err(budget_error(
            format,
            path,
            "compressed bytes",
            bytes.len() as u64,
            budget.max_compressed_bytes,
        ));
    }
    preflight_reader(Cursor::new(bytes), path, format, budget)
}

/// XLSX/XLS/ODS dispatch can encounter legacy binary XLS, which is not a ZIP
/// container. Sniff the signature and preflight only ZIP-based workbooks.
pub(super) fn preflight_path_if_zip(path: &str, format: &'static str) -> Result<(), BackendError> {
    let mut file = std::fs::File::open(path).map_err(|source| BackendError::Read {
        path: path.to_string(),
        source,
    })?;
    let mut signature = [0u8; 4];
    let read = file
        .read(&mut signature)
        .map_err(|source| BackendError::Read {
            path: path.to_string(),
            source,
        })?;
    if read >= 2 && &signature[..2] == b"PK" {
        preflight_path(path, format)?;
    }
    Ok(())
}

fn preflight_reader<R: Read + Seek>(
    reader: R,
    path: &str,
    format: &'static str,
    budget: ArchiveBudget,
) -> Result<(), BackendError> {
    let mut archive = zip::ZipArchive::new(reader).map_err(|error| BackendError::Parse {
        format,
        path: path.to_string(),
        message: format!("invalid ZIP container: {error}"),
    })?;

    if archive.len() > budget.max_entries {
        return Err(budget_error(
            format,
            path,
            "entry count",
            archive.len() as u64,
            budget.max_entries as u64,
        ));
    }

    let mut declared_total = 0u64;
    let mut actual_total = 0u64;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|error| BackendError::Parse {
                format,
                path: path.to_string(),
                message: format!("cannot inspect ZIP entry {index}: {error}"),
            })?;
        let name = entry.name().to_string();
        let declared = entry.size();
        if declared > budget.max_entry_uncompressed_bytes {
            return Err(budget_error(
                format,
                path,
                &format!("uncompressed bytes in entry '{name}'"),
                declared,
                budget.max_entry_uncompressed_bytes,
            ));
        }
        declared_total = declared_total.checked_add(declared).ok_or_else(|| {
            budget_error(
                format,
                path,
                "declared uncompressed bytes",
                u64::MAX,
                budget.max_total_uncompressed_bytes,
            )
        })?;
        if declared_total > budget.max_total_uncompressed_bytes {
            return Err(budget_error(
                format,
                path,
                "declared uncompressed bytes",
                declared_total,
                budget.max_total_uncompressed_bytes,
            ));
        }

        // The central directory is advisory. Read through a bounded adapter
        // so a forged size cannot make the preflight itself an expansion bomb.
        let remaining = budget
            .max_total_uncompressed_bytes
            .saturating_sub(actual_total);
        let entry_limit = budget.max_entry_uncompressed_bytes.min(remaining);
        let mut bounded = entry.take(entry_limit.saturating_add(1));
        let actual = std::io::copy(&mut bounded, &mut std::io::sink()).map_err(|error| {
            BackendError::Parse {
                format,
                path: path.to_string(),
                message: format!("cannot expand ZIP entry '{name}': {error}"),
            }
        })?;
        if actual > entry_limit {
            return Err(budget_error(
                format,
                path,
                &format!("actual uncompressed bytes in entry '{name}'"),
                actual,
                entry_limit,
            ));
        }
        if actual != declared {
            return Err(BackendError::Parse {
                format,
                path: path.to_string(),
                message: format!(
                    "ZIP entry '{name}' declares {declared} uncompressed bytes but expands to {actual}"
                ),
            });
        }
        actual_total = actual_total.saturating_add(actual);
    }
    Ok(())
}

fn budget_error(
    format: &'static str,
    path: &str,
    dimension: &str,
    observed: u64,
    limit: u64,
) -> BackendError {
    BackendError::Parse {
        format,
        path: path.to_string(),
        message: format!("{dimension} budget exceeded: {observed} > {limit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const TINY: ArchiveBudget = ArchiveBudget {
        max_compressed_bytes: 64 * 1024,
        max_entries: 2,
        max_entry_uncompressed_bytes: 1_024,
        max_total_uncompressed_bytes: 1_536,
    };

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            writer.start_file(*name, options).expect("start entry");
            writer.write_all(bytes).expect("write entry");
        }
        writer.finish().expect("finish archive").into_inner()
    }

    #[test]
    fn ordinary_archive_passes_the_budget() {
        let bytes = archive(&[
            ("word/document.xml", b"hello"),
            ("docProps/app.xml", b"world"),
        ]);
        preflight_bytes_with_budget(&bytes, "fixture.docx", "docx", TINY)
            .expect("small archive within every budget");
    }

    #[test]
    fn entry_count_is_rejected_before_expansion() {
        let bytes = archive(&[("a", b"a"), ("b", b"b"), ("c", b"c")]);
        let error = preflight_bytes_with_budget(&bytes, "fixture.docx", "docx", TINY)
            .expect_err("three entries exceed the two-entry test budget");
        assert!(error.to_string().contains("entry count budget exceeded"));
    }

    #[test]
    fn high_compression_entry_is_rejected_by_expansion_budget() {
        let expanded = vec![0u8; 4_096];
        let bytes = archive(&[("word/document.xml", &expanded)]);
        assert!(
            bytes.len() < expanded.len(),
            "fixture must actually be high-compression"
        );
        let error = preflight_bytes_with_budget(&bytes, "fixture.docx", "docx", TINY)
            .expect_err("expansion exceeds the per-entry budget");
        assert!(
            error
                .to_string()
                .contains("uncompressed bytes in entry 'word/document.xml'"),
            "{error}"
        );
    }

    #[test]
    fn total_declared_expansion_is_rejected_before_parsing() {
        let first = vec![b'a'; 900];
        let second = vec![b'b'; 900];
        let bytes = archive(&[("a", &first), ("b", &second)]);
        let error = preflight_bytes_with_budget(&bytes, "fixture.docx", "docx", TINY)
            .expect_err("two declared entries exceed the total budget");
        assert!(
            error
                .to_string()
                .contains("declared uncompressed bytes budget exceeded"),
            "{error}"
        );
    }
}
