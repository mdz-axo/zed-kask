//! Page Triage — cheap per-page complexity detection *before* committing to OCR.
//!
//! The docproc-native analogue of LiteParse's `lit is-complex`. Runs a text-layer
//! pass (`pdftotext`, split per page on form-feed) plus an image inventory
//! (`pdfimages -list`) — no page rendering — and classifies each page as
//! text-native or needing OCR, with typed reasons.
//!
//! Why this exists: docproc's former `extract_text` ran one `pdftotext` call on
//! the whole document and checked a single doc-level word count against
//! `OCR_FALLBACK_WORD_THRESHOLD` (100). A mixed PDF with ≥100 total words
//! returned `Success` and skipped OCR entirely, silently dropping any per-page
//! scanned/image-only regions. Making the routing unit the *page* fixes that.
//!
//! Detectable reasons (no PDFium):
//! - `NoText` / `SparseText` — per-page `pdftotext` word count.
//! - `Scanned` / `EmbeddedImages` — `pdfimages -list` physical image size.
//!
//! Not yet detectable (require a PDFium text-object layer — Tier 2):
//! - `Garbled` (broken cmap / Type3 fallback), `VectorText` (filled vector outlines).
//!
//! P4 calibration: triage thresholds live in `TriageConfig` and follow the
//! affirmative-consent discipline — suggested by Regulation, never
//! auto-adjusted.

use std::path::Path;

use crate::ocr::{
    PDF_TOOL_TIMEOUT, PdfToolError, TriageConfig, TriageReason, TriageVerdict, run_pdf_tool,
};

/// Typed triage errors. (No `Result<_, String>` — project rule.)
#[derive(Debug, Clone, thiserror::Error)]
pub(crate) enum TriageError {
    #[error("pdftotext failed: {0}")]
    PdftotextFailed(String),
    #[error("pdfimages failed: {0}")]
    PdfimagesFailed(String),
    #[error("{tool} timed out after {}s", .timeout.as_secs())]
    PdfToolTimedOut {
        tool: &'static str,
        timeout: std::time::Duration,
    },
    #[error("page count mismatch: pdftotext={text_pages} pdfimages={image_pages}")]
    PageCountMismatch {
        text_pages: usize,
        image_pages: usize,
    },
    #[error("invalid target-pages spec: {0}")]
    InvalidPageSpec(String),
    #[error("target-pages {dimension} {requested} exceeds limit {limit}")]
    PageBudgetExceeded {
        dimension: &'static str,
        requested: usize,
        limit: usize,
    },
}

/// Per-page image signal parsed from `pdfimages -list`.
#[derive(Debug, Clone, Default)]
struct PageImageSignal {
    /// Largest image on the page, as (width_pt, height_pt).
    largest: Option<(f32, f32)>,
    /// Whether any substantial image (≥ `min_image_size_pt` both sides) is present.
    has_substantial: bool,
    /// Whether a near-full-page image is present.
    has_full_page: bool,
}

/// Triage a PDF: classify every page as text-native or needing OCR.
///
/// One `pdftotext -layout` call (split on form-feed) + one `pdfimages -list`
/// call. No page rendering. Returns one `TriageVerdict` per page, 1-based.
///
/// Use this standalone entry from the `corpus_is_complex` tool. Callers that
/// already hold the per-page text (e.g. `extract_text`, which runs `pdftotext`
/// itself) should use [`triage_pages`] to avoid a second `pdftotext` spawn.
pub async fn triage_pdf(
    path: &Path,
    config: &TriageConfig,
) -> Result<Vec<TriageVerdict>, TriageError> {
    let per_page_texts = extract_per_page_text(path).await?;
    triage_pages(path, &per_page_texts, config).await
}

/// Triage pages from pre-split page text. The `path` is used only for the
/// `pdfimages -list` image inventory (best-effort); the text is supplied by the
/// caller to avoid a redundant `pdftotext` call.
pub(crate) async fn triage_pages(
    path: &Path,
    per_page_texts: &[String],
    config: &TriageConfig,
) -> Result<Vec<TriageVerdict>, TriageError> {
    let page_count = per_page_texts.len();

    // Image inventory is best-effort only when pdfimages is unavailable. A
    // timeout is different: the tool may have been partway through a
    // malformed or hostile PDF, and silently returning word-count-only
    // success could hide image-only pages from OCR. Propagate that bound.
    let image_signals = image_signals_or_degrade(
        extract_per_page_images(path, page_count, config).await,
        page_count,
    )?;

    if image_signals.len() != page_count {
        return Err(TriageError::PageCountMismatch {
            text_pages: page_count,
            image_pages: image_signals.len(),
        });
    }

    let mut verdicts = Vec::with_capacity(page_count);
    for (i, page_text) in per_page_texts.iter().enumerate() {
        let page_number = i + 1;
        let words = page_text.split_whitespace().count();
        let img = &image_signals[i];
        verdicts.push(classify_page(page_number, words, img, config));
    }
    Ok(verdicts)
}

/// 0-based indices of pages that need OCR, from a triage verdict list.
pub(crate) fn ocr_page_indices(verdicts: &[TriageVerdict]) -> Vec<usize> {
    verdicts
        .iter()
        .filter(|v| v.needs_ocr)
        .map(|v| v.page_number - 1)
        .collect()
}

/// Maximum number of distinct pages a caller may select in one request.
///
/// A target selection drives OCR/render work, so it is bounded before any
/// page vector or subprocess range is constructed. 512 pages is far above a
/// targeted research extraction while keeping accidental full-book selections
/// on an explicit, reviewable path.
pub(crate) const MAX_TARGET_PAGES: usize = 512;

/// Maximum width of one explicit `lo-hi` range.
///
/// Sparse singleton pages are not expanded into a span; they are rendered as
/// individual contiguous runs, so a request such as `1,1000000` stays cheap.
pub(crate) const MAX_TARGET_PAGE_RANGE_SPAN: usize = 512;

/// Bound on the raw selector text before splitting it into ranges.
const MAX_TARGET_PAGE_SPEC_BYTES: usize = 16 * 1024;

/// A validated, bounded target-page selection.
///
/// `ranges` are sorted, disjoint, 1-based inclusive runs after merging
/// overlapping and adjacent input ranges. `pages` is the expanded unique
/// 1-based page list. Keeping both makes membership checks cheap while the
/// renderer can process sparse selections without a first-to-last expansion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PageSelection {
    ranges: Vec<(usize, usize)>,
    pages: Vec<usize>,
}

impl PageSelection {
    pub(crate) fn ranges(&self) -> &[(usize, usize)] {
        &self.ranges
    }

    pub(crate) fn contains(&self, page: usize) -> bool {
        self.pages.binary_search(&page).is_ok()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }
}

/// Parse a page-range spec like `"1-5,10,15-20"` into a bounded
/// [`PageSelection`]. Empty/whitespace input yields an empty selection.
///
/// Mirrors LiteParse's `--target-pages` CLI grammar. Errors on malformed
/// ranges (non-numeric, inverted `5-2`, zero page), an over-wide individual
/// range, too many distinct pages, or an over-long selector string. All
/// budget checks happen before the page vector is allocated.
pub(crate) fn parse_target_page_selection(spec: &str) -> Result<PageSelection, TriageError> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok(PageSelection::default());
    }
    if spec.len() > MAX_TARGET_PAGE_SPEC_BYTES {
        return Err(TriageError::InvalidPageSpec(format!(
            "selector is {} bytes; limit is {MAX_TARGET_PAGE_SPEC_BYTES}",
            spec.len()
        )));
    }

    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((lo, hi)) = part.split_once('-') {
            let lo: usize = lo.trim().parse().map_err(|_| {
                TriageError::InvalidPageSpec(format!("invalid range bound '{}'", lo))
            })?;
            let hi: usize = hi.trim().parse().map_err(|_| {
                TriageError::InvalidPageSpec(format!("invalid range bound '{}'", hi))
            })?;
            if lo == 0 || hi == 0 {
                return Err(TriageError::InvalidPageSpec(
                    "target_pages are 1-based; page 0 is invalid".into(),
                ));
            }
            if lo > hi {
                return Err(TriageError::InvalidPageSpec(format!(
                    "inverted target_pages range {lo}-{hi}"
                )));
            }
            let span = hi
                .checked_sub(lo)
                .and_then(|delta| delta.checked_add(1))
                .ok_or(TriageError::PageBudgetExceeded {
                    dimension: "range span",
                    requested: usize::MAX,
                    limit: MAX_TARGET_PAGE_RANGE_SPAN,
                })?;
            if span > MAX_TARGET_PAGE_RANGE_SPAN {
                return Err(TriageError::PageBudgetExceeded {
                    dimension: "range span",
                    requested: span,
                    limit: MAX_TARGET_PAGE_RANGE_SPAN,
                });
            }
            ranges.push((lo, hi));
        } else {
            let page: usize = part
                .parse()
                .map_err(|_| TriageError::InvalidPageSpec(format!("invalid page '{}'", part)))?;
            if page == 0 {
                return Err(TriageError::InvalidPageSpec(
                    "target_pages are 1-based; page 0 is invalid".into(),
                ));
            }
            ranges.push((page, page));
        }
    }

    // Merge before counting or expanding: overlapping selectors do not
    // consume the budget twice, and `1,1000000` remains two singleton runs.
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        if let Some(last) = merged.last_mut()
            && lo <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(hi);
            continue;
        }
        merged.push((lo, hi));
    }

    let mut page_count = 0usize;
    for &(lo, hi) in &merged {
        let len = hi - lo + 1;
        page_count = page_count
            .checked_add(len)
            .ok_or(TriageError::PageBudgetExceeded {
                dimension: "page count",
                requested: usize::MAX,
                limit: MAX_TARGET_PAGES,
            })?;
        if page_count > MAX_TARGET_PAGES {
            return Err(TriageError::PageBudgetExceeded {
                dimension: "page count",
                requested: page_count,
                limit: MAX_TARGET_PAGES,
            });
        }
    }

    let mut pages = Vec::with_capacity(page_count);
    for &(lo, hi) in &merged {
        pages.extend(lo..=hi);
    }
    Ok(PageSelection {
        ranges: merged,
        pages,
    })
}

/// Classify a single page from its word count and image signal.
fn classify_page(
    page_number: usize,
    word_count: usize,
    img: &PageImageSignal,
    config: &TriageConfig,
) -> TriageVerdict {
    let mut reasons: Vec<TriageReason> = Vec::new();

    let text_native = word_count >= config.text_native_min_words;

    if word_count == 0 {
        // No extractable text — distinguish scanned (has full-page raster) from blank.
        if img.has_full_page {
            reasons.push(TriageReason::Scanned);
        } else {
            reasons.push(TriageReason::NoText);
        }
    } else if !text_native {
        // Some text but below the text-native threshold.
        reasons.push(TriageReason::SparseText);
        // A sparse page that is mostly a raster is still a scan.
        if img.has_full_page {
            reasons.push(TriageReason::Scanned);
        }
    } else if img.has_substantial {
        // Substantial text + substantial embedded figures.
        reasons.push(TriageReason::EmbeddedImages);
    }

    if reasons.is_empty() {
        TriageVerdict::text_native(page_number, word_count)
    } else {
        TriageVerdict::needs_ocr_with(page_number, word_count, reasons)
    }
}

/// Render a PDF-tool failure in the triage error's historical shape:
/// spawn failures keep the `spawn: ...` prefix, timeouts name the bound.
fn pdf_tool_message(error: PdfToolError) -> String {
    match error {
        PdfToolError::Spawn { source, .. } => format!("spawn: {source}"),
        PdfToolError::Timeout { .. } => error.to_string(),
    }
}

fn map_pdf_tool_error(
    error: PdfToolError,
    ordinary_failure: fn(String) -> TriageError,
) -> TriageError {
    match error {
        PdfToolError::Timeout { tool, timeout } => TriageError::PdfToolTimedOut { tool, timeout },
        other => ordinary_failure(pdf_tool_message(other)),
    }
}

/// Degrade only ordinary pdfimages failures (for example a missing binary).
/// Timeouts are returned so the caller cannot report ordinary success after
/// the image-inventory bound fired.
fn image_signals_or_degrade(
    result: Result<Vec<PageImageSignal>, TriageError>,
    page_count: usize,
) -> Result<Vec<PageImageSignal>, TriageError> {
    match result {
        Ok(signals) => Ok(signals),
        Err(timeout @ TriageError::PdfToolTimedOut { .. }) => Err(timeout),
        Err(error) => {
            tracing::warn!(
                target: "reg.pipeline.triage",
                %error,
                "pdfimages unavailable — triage using word-count only",
            );
            Ok(vec![PageImageSignal::default(); page_count])
        }
    }
}

/// Run `pdftotext -layout` once and split the output on form-feed (`\x0c`)
/// into per-page text. Avoids N per-page subprocess spawns.
async fn extract_per_page_text(path: &Path) -> Result<Vec<String>, TriageError> {
    let mut command = tokio::process::Command::new("pdftotext");
    command.arg("-layout").arg(path).arg("-");
    let output = run_pdf_tool(command, PDF_TOOL_TIMEOUT, "pdftotext")
        .await
        .map_err(|error| map_pdf_tool_error(error, TriageError::PdftotextFailed))?;
    if !output.status.success() {
        return Err(TriageError::PdftotextFailed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    // pdftotext separates pages with form-feed. Drop the spurious trailing
    // empty element via the shared helper (interior zero-word pages are kept).
    Ok(crate::ocr::split_pdftotext_pages(&text))
}

/// Run `pdfimages -list` and aggregate per-page image signals.
///
/// Output rows (after the 2-line header):
/// ```text
/// page num type width height color comp bpc enc interp object ID x-ppi y-ppi size ratio
/// ```
/// Only `image`/`stencil`/`tiff`/`jpeg`/`jpx2` types count (soft-masks are
/// alpha channels, not visible content). Physical size in points is
/// `(px / ppi) * 72`.
async fn extract_per_page_images(
    path: &Path,
    page_count: usize,
    config: &TriageConfig,
) -> Result<Vec<PageImageSignal>, TriageError> {
    let mut command = tokio::process::Command::new("pdfimages");
    command.arg("-list").arg(path);
    let output = run_pdf_tool(command, PDF_TOOL_TIMEOUT, "pdfimages")
        .await
        .map_err(|error| map_pdf_tool_error(error, TriageError::PdfimagesFailed))?;
    if !output.status.success() {
        return Err(TriageError::PdfimagesFailed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut signals = vec![PageImageSignal::default(); page_count];

    for line in stdout.lines().skip(2) {
        if let Some(signal) = parse_image_row(line, config) {
            let (page, img) = signal;
            if page >= 1 && page <= page_count {
                let slot = &mut signals[page - 1];
                if img.has_substantial {
                    slot.has_substantial = true;
                }
                if img.has_full_page {
                    slot.has_full_page = true;
                }
                if let Some((w, h)) = img.largest {
                    slot.largest = Some(match slot.largest {
                        Some((pw, ph)) if pw * ph >= w * h => (pw, ph),
                        _ => (w, h),
                    });
                }
            }
        }
    }
    Ok(signals)
}

/// Parse a single `pdfimages -list` row into (page, signal) if the row is a
/// visible image (not a soft-mask). Returns `None` for headers/unparsable rows.
fn parse_image_row(line: &str, config: &TriageConfig) -> Option<(usize, PageImageSignal)> {
    let cols: Vec<&str> = line.split_whitespace().collect();
    // The pdfimages -list row carries 14 columns (indices 0-13, ending with
    // x-ppi and y-ppi); a row with fewer is a header or unparsable, and
    // indexing cols[13] under a `< 13` guard panicked on exactly-13 rows.
    if cols.len() < 14 {
        return None;
    }
    let page: usize = cols[0].parse().ok()?;
    let kind = cols[2];
    // Soft-masks (`smask`) are alpha channels, not visible images.
    if kind == "smask" {
        return None;
    }
    let width_px: f32 = cols[3].parse().ok()?;
    let height_px: f32 = cols[4].parse().ok()?;
    // Header: page num type width height color comp bpc enc interp object ID x-ppi y-ppi ...
    //          0   1   2    3     4      5     6    7   8    9       10    11  12     13
    let x_ppi: f32 = cols[12].parse().ok().filter(|&p: &f32| p > 0.0)?;
    let y_ppi: f32 = cols[13].parse().ok().filter(|&p: &f32| p > 0.0)?;
    let width_pt = width_px / x_ppi * 72.0;
    let height_pt = height_px / y_ppi * 72.0;

    let mut signal = PageImageSignal::default();
    let min_side = width_pt.min(height_pt);
    if min_side >= config.min_image_size_pt {
        signal.has_substantial = true;
        signal.largest = Some((width_pt, height_pt));
    }
    // A near-full-page raster: both dimensions meet the full-page threshold.
    if width_pt >= config.full_page_image_min_pt && height_pt >= config.full_page_image_min_pt {
        signal.has_full_page = true;
    }
    // Embedded-figures threshold: a substantial image on a text page.
    if min_side >= config.embedded_image_min_pt {
        signal.has_substantial = true;
    }
    Some((page, signal))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 13-column `pdfimages -list` row must be skipped, not panic: the
    /// guard previously allowed exactly-13 rows through and then indexed
    /// `cols[13]` (the y-ppi column of a 14-column row).
    #[test]
    fn thirteen_column_image_row_is_skipped_not_panicked() {
        let config = TriageConfig::default();
        let thirteen_columns = "1 17 image 100 200 rgb 3 8 jpeg no 17 0 72".to_string();
        assert!(parse_image_row(&thirteen_columns, &config).is_none());
        let fourteen_columns = "1 17 image 100 200 rgb 3 8 jpeg no 17 0 72 72".to_string();
        assert!(parse_image_row(&fourteen_columns, &config).is_some());
    }

    #[test]
    fn pdf_tool_timeout_maps_to_typed_triage_timeout() {
        let mapped = map_pdf_tool_error(
            PdfToolError::Timeout {
                tool: "pdfimages",
                timeout: std::time::Duration::from_secs(120),
            },
            TriageError::PdfimagesFailed,
        );
        assert!(matches!(
            mapped,
            TriageError::PdfToolTimedOut {
                tool: "pdfimages",
                ..
            }
        ));
    }

    #[test]
    fn pdfimages_timeout_is_not_degraded_to_word_count_success() {
        let result = image_signals_or_degrade(
            Err(TriageError::PdfToolTimedOut {
                tool: "pdfimages",
                timeout: std::time::Duration::from_secs(120),
            }),
            2,
        );
        assert!(matches!(
            result,
            Err(TriageError::PdfToolTimedOut {
                tool: "pdfimages",
                ..
            })
        ));
    }

    #[test]
    fn pdfimages_missing_tool_still_degrades_to_word_count() {
        let signals = image_signals_or_degrade(
            Err(TriageError::PdfimagesFailed(
                "spawn: No such file or directory".to_string(),
            )),
            2,
        )
        .expect("missing pdfimages remains best-effort");
        assert_eq!(signals.len(), 2);
        assert!(signals.iter().all(|signal| !signal.has_substantial));
    }

    #[test]
    fn target_page_ranges_are_merged_and_budgeted_before_expansion() {
        let selection = parse_target_page_selection("1-3,5,3-4,10").expect("valid selection");
        assert_eq!(selection.ranges(), [(1, 5), (10, 10)]);
        assert!(
            [1, 2, 3, 4, 5, 10]
                .into_iter()
                .all(|page| selection.contains(page))
        );
        assert!(!selection.contains(6));
    }

    #[test]
    fn target_page_count_and_range_span_fail_before_allocation() {
        let too_wide = format!("1-{}", MAX_TARGET_PAGE_RANGE_SPAN + 1);
        assert!(matches!(
            parse_target_page_selection(&too_wide),
            Err(TriageError::PageBudgetExceeded {
                dimension: "range span",
                ..
            })
        ));

        let mut many_ranges = String::new();
        for start in (1..=MAX_TARGET_PAGES + 1).step_by(2) {
            if !many_ranges.is_empty() {
                many_ranges.push(',');
            }
            many_ranges.push_str(&format!("{start}-{}", start + 1));
        }
        assert!(matches!(
            parse_target_page_selection(&many_ranges),
            Err(TriageError::PageBudgetExceeded {
                dimension: "page count",
                ..
            })
        ));
    }

    #[test]
    fn sparse_target_pages_do_not_expand_their_intervening_span() {
        let selection =
            parse_target_page_selection("1,1000000").expect("sparse singleton pages stay bounded");
        assert!(selection.contains(1));
        assert!(selection.contains(1_000_000));
        assert_eq!(selection.ranges(), [(1, 1), (1_000_000, 1_000_000)]);
    }
}
