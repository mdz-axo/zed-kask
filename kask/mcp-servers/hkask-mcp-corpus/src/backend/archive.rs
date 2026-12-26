//! Single-pass bounded ZIP-container reader for the Office backends.
//!
//! DOCX, PPTX, and XLSX are ZIP containers. [`VerifiedZip`] reads the
//! compressed file once into memory under `MAX_COMPRESSED_BYTES` (eliminating
//! path-reopen TOCTOU races), validates entry count, declared sizes, and actual
//! expanded sizes against [`ArchiveBudget`], and then serves bounded entry
//! reads directly from the verified in-memory archive without decompressing
//! through a second ZIP engine.

use std::io::{Cursor, Read};

use super::BackendError;

/// Compressed input ceiling, matching the corpus read cap.
const MAX_COMPRESSED_BYTES: u64 = crate::path_safety::MAX_READ_BYTES;
/// Number of ZIP entries accepted before parsing.
const MAX_ARCHIVE_ENTRIES: usize = 4_096;
/// Maximum actual expanded bytes for one entry.
const MAX_ARCHIVE_ENTRY_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum actual expanded bytes across the whole archive.
const MAX_ARCHIVE_TOTAL_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy)]
struct ArchiveBudget {
    max_compressed_bytes: u64,
    max_entries: usize,
    max_entry_uncompressed_bytes: u64,
    max_total_uncompressed_bytes: u64,
}

impl ArchiveBudget {
    const DEFAULT: Self = Self {
        max_compressed_bytes: MAX_COMPRESSED_BYTES,
        max_entries: MAX_ARCHIVE_ENTRIES,
        max_entry_uncompressed_bytes: MAX_ARCHIVE_ENTRY_UNCOMPRESSED_BYTES,
        max_total_uncompressed_bytes: MAX_ARCHIVE_TOTAL_UNCOMPRESSED_BYTES,
    };
}

/// An Office ZIP container whose compressed size, entry count, declared sizes,
/// and actual expanded sizes have all been verified against [`ArchiveBudget`].
pub(super) struct VerifiedZip {
    archive: zip::ZipArchive<Cursor<Vec<u8>>>,
    path: String,
    format: &'static str,
    max_entry_uncompressed_bytes: u64,
}

impl VerifiedZip {
    /// Read and validate an Office ZIP container at `path` under the production
    /// budget.
    pub(super) fn open_path(path: &str, format: &'static str) -> Result<Self, BackendError> {
        let bytes = read_compressed(path, format, ArchiveBudget::DEFAULT)?;
        Self::from_bytes_with_budget(bytes, path, format, ArchiveBudget::DEFAULT)
    }

    fn from_bytes_with_budget(
        bytes: Vec<u8>,
        path: &str,
        format: &'static str,
        budget: ArchiveBudget,
    ) -> Result<Self, BackendError> {
        if bytes.len() as u64 > budget.max_compressed_bytes {
            return Err(budget_error(
                format,
                path,
                "compressed bytes",
                bytes.len() as u64,
                budget.max_compressed_bytes,
            ));
        }

        let mut archive =
            zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| BackendError::Parse {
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
            let name = entry
                .name()
                .map_err(|error| BackendError::Parse {
                    format,
                    path: path.to_string(),
                    message: format!("cannot decode ZIP entry {index} name: {error}"),
                })?
                .into_owned();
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

        Ok(Self {
            archive,
            path: path.to_string(),
            format,
            max_entry_uncompressed_bytes: budget.max_entry_uncompressed_bytes,
        })
    }

    /// Return all entry names present in the verified archive.
    pub(super) fn entry_names(&self) -> Vec<String> {
        self.archive
            .file_names()
            .filter_map(Result::ok)
            .map(|name| name.into_owned())
            .collect()
    }

    /// Read an optional verified entry as UTF-8 text. Returns `Ok(None)` when
    /// the entry does not exist in the archive, while surfacing corrupt or
    /// non-UTF-8 entries as `BackendError::Parse`.
    pub(super) fn read_optional_entry_utf8(
        &mut self,
        name: &str,
    ) -> Result<Option<String>, BackendError> {
        let present = self
            .archive
            .file_names()
            .any(|entry| entry.as_deref().ok() == Some(name));
        if !present {
            return Ok(None);
        }
        self.read_entry_utf8(name).map(Some)
    }

    /// Read a verified entry as UTF-8 text under the per-entry byte cap.
    pub(super) fn read_entry_utf8(&mut self, name: &str) -> Result<String, BackendError> {
        let entry = self
            .archive
            .by_name(name)
            .map_err(|error| BackendError::Parse {
                format: self.format,
                path: self.path.clone(),
                message: format!("missing or unreadable ZIP entry '{name}': {error}"),
            })?;
        let mut buf = Vec::new();
        entry
            .take(self.max_entry_uncompressed_bytes.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|error| BackendError::Parse {
                format: self.format,
                path: self.path.clone(),
                message: format!("failed reading ZIP entry '{name}': {error}"),
            })?;
        if buf.len() as u64 > self.max_entry_uncompressed_bytes {
            return Err(budget_error(
                self.format,
                &self.path,
                &format!("uncompressed bytes in entry '{name}'"),
                buf.len() as u64,
                self.max_entry_uncompressed_bytes,
            ));
        }
        String::from_utf8(buf).map_err(|error| BackendError::Parse {
            format: self.format,
            path: self.path.clone(),
            message: format!("ZIP entry '{name}' is not valid UTF-8: {error}"),
        })
    }
}

/// Append a resolved XML character or general entity reference (`&amp;`,
/// `&#x2014;`, etc.) from `quick-xml` 0.41's `Event::GeneralRef` to `out`.
pub(super) fn push_xml_ref(out: &mut String, reference: &quick_xml::events::BytesRef<'_>) {
    if let Ok(Some(ch)) = reference.resolve_char_ref() {
        out.push(ch);
        return;
    }
    if let Ok(name) = reference.decode()
        && let Some(resolved) = quick_xml::escape::resolve_xml_entity(name.as_ref())
    {
        out.push_str(resolved);
    }
}

/// Extract a normalized XML attribute value by local name.
pub(super) fn attr_val(
    e: &quick_xml::events::BytesStart<'_>,
    target_local: &[u8],
) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == target_local
            && let Ok(val) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        {
            return Some(val.into_owned());
        }
    }
    None
}

/// Read a compressed Office file without allowing a race past the cap.
fn read_compressed(
    path: &str,
    format: &'static str,
    budget: ArchiveBudget,
) -> Result<Vec<u8>, BackendError> {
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
            format,
            path,
            "compressed bytes",
            bytes.len() as u64,
            budget.max_compressed_bytes,
        ));
    }
    Ok(bytes)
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
        let _ = VerifiedZip::open_path(path, format)?;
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
pub(super) fn write_entry_count_bomb() -> tempfile::NamedTempFile {
    use std::io::Write;
    let bomb = tempfile::NamedTempFile::new().expect("temp bomb");
    {
        let mut writer = zip::ZipWriter::new(bomb.reopen().expect("reopen"));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for idx in 0..4_100 {
            writer
                .start_file(format!("e/{idx}.txt"), options)
                .expect("start");
            writer.write_all(b"x").expect("write");
        }
        writer.finish().expect("finish bomb");
    }
    bomb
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
        let mut verified = VerifiedZip::from_bytes_with_budget(bytes, "fixture.docx", "docx", TINY)
            .expect("small archive within every budget");
        assert_eq!(
            verified.read_entry_utf8("word/document.xml").expect("read"),
            "hello"
        );
    }

    #[test]
    fn entry_count_is_rejected_before_expansion() {
        let bytes = archive(&[("a", b"a"), ("b", b"b"), ("c", b"c")]);
        let error = VerifiedZip::from_bytes_with_budget(bytes, "fixture.docx", "docx", TINY)
            .err()
            .expect("three entries exceed the two-entry test budget");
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
        let error = VerifiedZip::from_bytes_with_budget(bytes, "fixture.docx", "docx", TINY)
            .err()
            .expect("expansion exceeds the per-entry budget");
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
        let error = VerifiedZip::from_bytes_with_budget(bytes, "fixture.docx", "docx", TINY)
            .err()
            .expect("two declared entries exceed the total budget");
        assert!(
            error
                .to_string()
                .contains("declared uncompressed bytes budget exceeded"),
            "{error}"
        );
    }
}
