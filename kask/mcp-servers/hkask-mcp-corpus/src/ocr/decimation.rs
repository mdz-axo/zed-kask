//! Render PDF pages as color PNGs with an aspect-preserving pixel bound.
//! The vision OCR contract uses source appearance, not Otsu-thresholded glyphs.
use crate::ocr::PipelineError;
use image::DynamicImage;
use std::collections::BTreeMap;
use std::path::Path;

/// Rendered page images backed by short-lived PNG files.
///
/// The page bitmaps are decoded on iteration, not up front: a long scanned
/// book no longer needs every page resident before OCR starts. The temporary
/// render directories live as long as the iterator.
pub(crate) struct RenderedPages {
    _directories: Vec<tempfile::TempDir>,
    pages: Vec<(usize, std::path::PathBuf)>,
}

fn decode_page(index: usize, path: &Path) -> Result<DynamicImage, PipelineError> {
    image::open(path)
        .map(|image| DynamicImage::ImageRgb8(image.to_rgb8()))
        .map_err(|error| {
            PipelineError::DecimationFailed(format!(
                "Cannot load rendered page {}: {error}",
                index + 1
            ))
        })
}

impl RenderedPages {
    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    #[cfg(test)]
    pub fn first(&self) -> Option<Result<DynamicImage, PipelineError>> {
        self.pages
            .first()
            .map(|(index, path)| decode_page(*index, path))
    }
}

impl IntoIterator for RenderedPages {
    type Item = Result<DynamicImage, PipelineError>;
    type IntoIter = RenderedPagesIter;

    fn into_iter(self) -> Self::IntoIter {
        RenderedPagesIter {
            _directories: self._directories,
            pages: self.pages.into_iter(),
        }
    }
}

pub(crate) struct RenderedPagesIter {
    _directories: Vec<tempfile::TempDir>,
    pages: std::vec::IntoIter<(usize, std::path::PathBuf)>,
}

impl Iterator for RenderedPagesIter {
    type Item = Result<DynamicImage, PipelineError>;

    fn next(&mut self) -> Option<Self::Item> {
        let (index, path) = self.pages.next()?;
        Some(decode_page(index, &path))
    }
}

/// Render all pages. `long_edge` is a pixel bound, not DPI.
pub async fn pdf_to_images(
    pdf_path: &Path,
    long_edge: u32,
) -> Result<RenderedPages, PipelineError> {
    render_pages(pdf_path, long_edge, None).await
}

/// Render selected zero-based page indices, preserving the requested order.
/// Any missing or unreadable requested page fails instead of shifting identities.
pub async fn pdf_to_images_for_pages(
    pdf_path: &Path,
    long_edge: u32,
    page_indices: &[usize],
) -> Result<RenderedPages, PipelineError> {
    if page_indices.is_empty() {
        return Ok(RenderedPages {
            _directories: Vec::new(),
            pages: Vec::new(),
        });
    }
    render_pages(pdf_path, long_edge, Some(page_indices)).await
}

async fn render_pages(
    pdf_path: &Path,
    long_edge: u32,
    selected: Option<&[usize]>,
) -> Result<RenderedPages, PipelineError> {
    if long_edge == 0 {
        return Err(PipelineError::DecimationFailed(
            "OCR image pixel bound must be positive".into(),
        ));
    }
    if !pdf_path.is_file() {
        return Err(PipelineError::DecimationFailed(format!(
            "PDF file not found: {}",
            pdf_path.display()
        )));
    }

    let Some(indices) = selected else {
        let (directory, files) = render_run(pdf_path, long_edge, None).await?;
        for (expected, actual) in files.keys().enumerate() {
            if expected != *actual {
                return Err(PipelineError::DecimationFailed(format!(
                    "Missing rendered page {}",
                    expected + 1
                )));
            }
        }
        return Ok(RenderedPages {
            _directories: vec![directory],
            pages: files.into_iter().collect(),
        });
    };

    // Render only contiguous runs of the requested indices. The previous
    // implementation passed `-f min -l max`, so a sparse selection such as
    // `{1, 1_000_000}` rendered the whole interval and could exhaust disk or
    // memory before the caller's selection was applied.
    let mut normalized = indices.to_vec();
    normalized.sort_unstable();
    normalized.dedup();
    let mut directories = Vec::new();
    let mut rendered: BTreeMap<usize, std::path::PathBuf> = BTreeMap::new();
    for (first, last) in contiguous_runs(&normalized) {
        let (directory, files) = render_run(pdf_path, long_edge, Some((first, last))).await?;
        directories.push(directory);
        for (index, path) in files {
            if rendered.insert(index, path).is_some() {
                return Err(PipelineError::DecimationFailed(format!(
                    "Duplicate rendered page index {index}"
                )));
            }
        }
    }

    let pages = indices
        .iter()
        .map(|index| {
            rendered
                .get(index)
                .map(|path| (*index, path.clone()))
                .ok_or_else(|| {
                    PipelineError::DecimationFailed(format!(
                        "Requested page {} was not rendered",
                        index + 1
                    ))
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RenderedPages {
        _directories: directories,
        pages,
    })
}

/// Inclusive 0-based runs from a sorted, deduplicated index list.
fn contiguous_runs(indices: &[usize]) -> Vec<(usize, usize)> {
    let Some(&first) = indices.first() else {
        return Vec::new();
    };
    let mut runs = Vec::new();
    let mut start = first;
    let mut previous = first;
    for &index in &indices[1..] {
        if index == previous.saturating_add(1) {
            previous = index;
            continue;
        }
        runs.push((start, previous));
        start = index;
        previous = index;
    }
    runs.push((start, previous));
    runs
}

/// Render one all-page pass or one inclusive 0-based page range into a
/// short-lived temporary directory, then load the requested images.
async fn render_run(
    pdf_path: &Path,
    long_edge: u32,
    range: Option<(usize, usize)>,
) -> Result<(tempfile::TempDir, BTreeMap<usize, std::path::PathBuf>), PipelineError> {
    let directory = tempfile::tempdir().map_err(|e| {
        PipelineError::DecimationFailed(format!("Cannot create page-render directory: {e}"))
    })?;
    let mut command = tokio::process::Command::new("pdftoppm");
    command
        .args(["-png", "-scale-to"])
        .arg(long_edge.to_string());
    if let Some((first, last)) = range {
        let first_page = first
            .checked_add(1)
            .ok_or_else(|| PipelineError::DecimationFailed("Invalid first page index".into()))?;
        let last_page = last
            .checked_add(1)
            .ok_or_else(|| PipelineError::DecimationFailed("Invalid last page index".into()))?;
        command
            .arg("-f")
            .arg(first_page.to_string())
            .arg("-l")
            .arg(last_page.to_string());
    }
    command.arg(pdf_path).arg(directory.path().join("page"));
    let output = crate::ocr::run_pdf_tool(command, crate::ocr::PDF_TOOL_TIMEOUT, "pdftoppm")
        .await
        .map_err(|e| match e {
            crate::ocr::PdfToolError::Timeout { timeout, .. } => PipelineError::DecimationFailed(
                format!("pdftoppm timed out after {}s", timeout.as_secs()),
            ),
            crate::ocr::PdfToolError::Spawn { source, .. } => PipelineError::DecimationFailed(
                format!("Cannot run pdftoppm; install poppler-utils: {source}"),
            ),
        })?;
    if !output.status.success() {
        return Err(PipelineError::DecimationFailed(format!(
            "pdftoppm failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(directory.path())
        .map_err(|e| PipelineError::DecimationFailed(format!("Cannot read rendered pages: {e}")))?
    {
        let path = entry
            .map_err(|e| {
                PipelineError::DecimationFailed(format!("Cannot enumerate rendered page: {e}"))
            })?
            .path();
        if path.extension().is_none_or(|ext| ext != "png") {
            continue;
        }
        let index = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_prefix("page-"))
            .and_then(|number| number.parse::<usize>().ok())
            .and_then(|number| number.checked_sub(1))
            .ok_or_else(|| {
                PipelineError::DecimationFailed(format!(
                    "Invalid rendered page identity: {}",
                    path.display()
                ))
            })?;
        if files.insert(index, path).is_some() {
            return Err(PipelineError::DecimationFailed(format!(
                "Duplicate rendered page index {index}"
            )));
        }
    }
    if files.is_empty() {
        return Err(PipelineError::DecimationFailed(
            "pdftoppm produced no pages".into(),
        ));
    }

    Ok((directory, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn empty_selection_does_not_render() {
        let images = pdf_to_images_for_pages(Path::new(""), 0, &[])
            .await
            .expect("empty selection needs no file or renderer");
        assert!(images.is_empty());
    }

    #[test]
    fn sparse_indices_become_separate_render_runs() {
        let indices = [0, 1, 2, 5, 9, 10];
        assert_eq!(contiguous_runs(&indices), [(0, 2), (5, 5), (9, 10)]);
        assert!(contiguous_runs(&[]).is_empty());
    }
}
