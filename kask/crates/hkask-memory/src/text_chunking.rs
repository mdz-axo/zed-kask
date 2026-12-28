//! Pure text-chunking helpers — no database access, no store handle.
//!
//! Turn-memory ingestion uses the no-overlap `chunk_text` entry point;
//! corpus processing supplies explicit overlap to the same window engine.

pub use hkask_types::corpus::SourceSpan;

/// Threshold: if control characters exceed 0.5% of total characters, the
/// PDF font encoding is corrupted and the text should be re-extracted via
/// OCR rather than used as-is.
const CORRUPTED_FONT_ENCODING_THRESHOLD: f64 = 0.005;

// CALIBRATION (P-judgments, owner: hkask-memory maintainer): these are
// review heuristics, not measured constants. Recalibrate only against a
// labeled page-classification corpus (blank/caption/copyright/contents/index)
// with precision/recall; chunk-retrieval scores measure a different stage and
// cannot validate these page-level rules.
// Boilerplate-page classification heuristics. Named so the policy is
// reviewable.
const ISOLATED_CAPTION_MAX_WORDS: usize = 50;
const ISOLATED_CAPTION_MAX_LINES: usize = 3;
const TITLE_OR_SHORT_PAGE_MAX_CHARS: usize = 50;
const BOILERPLATE_MAX_CHARS: usize = 3000;
const COPYRIGHT_PAGE_MAX_CHARS: usize = 2000;
const DOT_LEADER_LINE_MAX_BYTES: usize = 100;
const DOT_LEADER_MIN_DOTS: usize = 5;
const DOT_LEADER_MIN_LINES: usize = 3;
const DOT_LEADER_RATIO: f64 = 0.4;
const TOC_LINE_MAX_BYTES: usize = 100;
const TOC_LINE_MAX_WORDS: usize = 12;
const TOC_MIN_LINES: usize = 5;
const TOC_RATIO: f64 = 0.6;
const INDEX_MIN_LINES: usize = 5;
const INDEX_RATIO: f64 = 0.5;
const FRONT_MATTER_HEADING_MAX_CHARS: usize = 2000;
const BODY_PAGE_MIN_WORDS: usize = 40;
const BODY_PAGE_MIN_SENTENCE_ENDS: usize = 2;
const BODY_START_MIN_WORDS: usize = 20;

/// Detect whether extracted text has corrupted font encoding.
///
/// PDFs with custom `ToUnicode` CMaps can cause `pdftotext` to emit C0
/// control characters (\x01-\x08, \x0e-\x1f) where normal ASCII letters
/// and digits should be. This makes the text unreadable by LLM taggers.
///
/// Returns true if control characters (excluding \t, \n, \r) exceed
/// 0.5% of total characters — a signal that the font encoding is broken
/// and OCR should be used instead.
pub fn has_corrupted_font_encoding(text: &str) -> bool {
    let mut total = 0usize;
    let mut control_count = 0usize;
    for ch in text.chars() {
        total += 1;
        let o = ch as u32;
        if o < 0x20 && o != 0x09 && o != 0x0a && o != 0x0d {
            control_count += 1;
        }
    }
    if total == 0 {
        return false;
    }
    (control_count as f64 / total as f64) > CORRUPTED_FONT_ENCODING_THRESHOLD
}

/// Replace C0 control characters with spaces.
///
/// PDF extraction (pdftotext) maps mathematical symbols (turnstile ⊢,
/// sequent separators, etc.) to raw C0 control bytes (\x01-\x08, \x0e-\x1f)
/// when the PDF uses custom font encodings. These bytes are valid UTF-8 but
/// meaningless as text — they cause LLM taggers to see garbage and return
/// "empty passage" fallback tags.
///
/// Preserves \t (\x09), \n (\x0a), \r (\x0d) — structural whitespace.
/// Collapses runs of resulting spaces into one.
pub fn sanitize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_was_space = false;
    for ch in text.chars() {
        let o = ch as u32;
        if (o < 0x20 && o != 0x09 && o != 0x0a && o != 0x0d) || ch == ' ' {
            if !prev_was_space {
                out.push(' ');
                prev_was_space = true;
            }
        } else {
            out.push(ch);
            prev_was_space = false;
        }
    }
    out
}

/// Validated word-window parameters shared by corpus and turn-memory callers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkConfig<'a> {
    min_words: usize,
    max_words: usize,
    overlap_words: usize,
    sentence_boundary: &'a str,
}

impl<'a> ChunkConfig<'a> {
    /// Build a valid chunk contract before processing source text.
    pub fn new(
        min_words: usize,
        max_words: usize,
        overlap_words: usize,
        sentence_boundary: &'a str,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(min_words > 0, "min_words must be positive");
        anyhow::ensure!(
            max_words >= min_words,
            "max_words must be at least min_words"
        );
        anyhow::ensure!(
            overlap_words < max_words,
            "overlap_words must be less than max_words"
        );
        Ok(Self {
            min_words,
            max_words,
            overlap_words,
            sentence_boundary,
        })
    }
}

/// One typed passage emitted by the shared chunk contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextChunk {
    pub entity_ref: String,
    pub text: String,
    pub source_span: SourceSpan,
}

/// Deterministic accounting for one chunking operation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChunkingReport {
    pub source_words: usize,
    pub emitted_words: usize,
    pub overlap_words: usize,
    pub chunk_count: usize,
}

/// Typed chunks and their deterministic accounting report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChunkingOutput {
    pub chunks: Vec<TextChunk>,
    pub report: ChunkingReport,
}

/// Chunk text using a validated shared contract.
pub fn chunk_text_with_config(
    text: &str,
    entity_ref_prefix: &str,
    config: ChunkConfig<'_>,
) -> ChunkingOutput {
    let source_words = sanitize_text(text).split_whitespace().count();
    let chunks = chunk_windows(
        text,
        entity_ref_prefix,
        config.min_words,
        config.max_words,
        config.sentence_boundary,
        config.overlap_words,
    );
    let emitted_words = chunks
        .iter()
        .map(|chunk| chunk.text.split_whitespace().count())
        .sum();
    let report = ChunkingReport {
        source_words,
        emitted_words,
        overlap_words: config.overlap_words,
        chunk_count: chunks.len(),
    };
    ChunkingOutput { chunks, report }
}

const MAX_SINGLE_TOKEN_CHARS: usize = 64;
const MAX_CHARS_PER_WORD_BUDGET: usize = 32;

fn split_oversized_token<'a>(
    token: &'a str,
    max_chars: usize,
    boundary_chars: &[char],
    out: &mut Vec<&'a str>,
) {
    let max_chars = max_chars.max(1);
    if token.chars().count() <= max_chars {
        out.push(token);
        return;
    }
    let min_preferred_chars = (max_chars / 2).max(1);
    let mut rest = token;
    while !rest.is_empty() {
        let mut char_count = 0usize;
        let mut preferred_end_byte = None;
        let mut hard_end_byte = rest.len();
        for (byte_idx, ch) in rest.char_indices() {
            char_count += 1;
            let after_char = byte_idx + ch.len_utf8();
            if char_count >= min_preferred_chars
                && (boundary_chars.contains(&ch)
                    || matches!(
                        ch,
                        '。' | '！' | '？' | '；' | '，' | '、' | '—' | '–' | '/' | '-'
                    ))
            {
                preferred_end_byte = Some(after_char);
            }
            if char_count == max_chars {
                hard_end_byte = after_char;
                break;
            }
        }
        if char_count < max_chars {
            out.push(rest);
            break;
        }
        let split_byte = preferred_end_byte.unwrap_or(hard_end_byte);
        out.push(&rest[..split_byte]);
        rest = &rest[split_byte..];
    }
}

/// Normalize `text` using the exact same sanitization and oversized-token
/// splitting that `chunk_text_with_config` applies for `(max_words,
/// sentence_boundary)`. Consumers verifying chunk-to-source reconstruction
/// must call this instead of plain `split_whitespace()` so chunking and
/// reconstruction share a single tokenizer.
pub fn normalize_chunk_words(text: &str, max_words: usize, sentence_boundary: &str) -> String {
    let (words, _) = tokenize_for_chunking(text, max_words, sentence_boundary);
    words.join(" ")
}

/// The one tokenizer shared by chunking and chunk-to-source reconstruction:
/// sanitize, split structural paragraphs, split oversized tokens, and record
/// each paragraph's ending word index.
fn tokenize_for_chunking(
    text: &str,
    max_words: usize,
    sentence_boundary: &str,
) -> (Vec<String>, Vec<usize>) {
    let effective_max_words = max_words.max(1);
    let max_chunk_chars = effective_max_words.saturating_mul(MAX_CHARS_PER_WORD_BUDGET);
    let sanitized = sanitize_text(text);
    let paragraphs = split_structural(&sanitized);
    let boundary_chars: Vec<_> = sentence_boundary
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let token_char_limit = MAX_SINGLE_TOKEN_CHARS.min(max_chunk_chars.max(1));
    let mut words = Vec::new();
    let mut structural_ends = Vec::new();
    for paragraph in &paragraphs {
        for raw_token in paragraph.split_whitespace() {
            split_oversized_token(raw_token, token_char_limit, &boundary_chars, &mut words);
        }
        structural_ends.push(words.len());
    }
    let words = words.into_iter().map(str::to_string).collect();
    (words, structural_ends)
}

fn chunk_windows(
    text: &str,
    entity_ref_prefix: &str,
    min_words: usize,
    max_words: usize,
    sentence_boundary: &str,
    overlap_words: usize,
) -> Vec<TextChunk> {
    let effective_max_words = max_words.max(1);
    let effective_overlap = overlap_words.min(effective_max_words.saturating_sub(1));
    let effective_min_words = min_words
        .max(effective_overlap.saturating_add(1))
        .min(effective_max_words);
    let max_chunk_chars = effective_max_words.saturating_mul(MAX_CHARS_PER_WORD_BUDGET);
    let boundary_chars: Vec<_> = sentence_boundary
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let (words, structural_ends) =
        tokenize_for_chunking(text, effective_max_words, sentence_boundary);
    let mut byte_starts = Vec::with_capacity(words.len());
    let mut next_byte = 0usize;
    for word in &words {
        byte_starts.push(next_byte);
        next_byte = next_byte.saturating_add(word.len()).saturating_add(1);
    }
    let normalized_len = next_byte.saturating_sub(1);
    let mut passages = Vec::new();
    let mut start = 0usize;
    while start < words.len() {
        let word_target = start.saturating_add(effective_max_words).min(words.len());
        let mut target = start + 1;
        let mut chars_in_window = words[start].chars().count();
        while target < word_target {
            let next_chars = words[target].chars().count() + 1;
            if chars_in_window.saturating_add(next_chars) > max_chunk_chars {
                break;
            }
            chars_in_window += next_chars;
            target += 1;
        }
        let floor = start.saturating_add(effective_min_words).min(target);
        let end = if target == words.len() {
            target
        } else {
            // partition_point avoids rescanning all prior sections for every window.
            let upper = structural_ends.partition_point(|&end| end <= target);
            upper
                .checked_sub(1)
                .and_then(|index| structural_ends.get(index))
                .copied()
                .filter(|&end| end >= floor)
                .or_else(|| {
                    (floor..=target)
                        .rev()
                        .find(|&end| is_sentence_end(&words[end - 1], &boundary_chars))
                })
                .unwrap_or(target)
        }
        .max(start + 1)
        .min(words.len());
        let start_byte = byte_starts[start];
        let end_byte = if end == words.len() {
            normalized_len
        } else {
            byte_starts[end].saturating_sub(1)
        };
        passages.push(TextChunk {
            entity_ref: format!("{entity_ref_prefix}:{}", passages.len()),
            text: words[start..end].join(" "),
            source_span: SourceSpan {
                start_word: start,
                end_word: end,
                start_byte,
                end_byte,
            },
        });
        if end == words.len() {
            break;
        }
        let next_start = end.saturating_sub(effective_overlap).max(start + 1);
        debug_assert!(next_start > start);
        start = next_start;
    }
    passages
}

/// True when `word` ends a sentence: its final non-quote char is a boundary
/// punctuation. Handles trailing quotes (`asked."`) and numeric decimals
/// (`3.14` — a digit before the period is not a sentence end).
/// Single-letter initials (`J.`) are not sentence ends.
fn is_sentence_end(word: &str, boundary_chars: &[char]) -> bool {
    let trimmed =
        word.trim_end_matches(['"', '\'', '\u{201d}', '\u{201c}', '\u{2019}', '」', '』']);
    let mut chars = trimmed.chars();
    let last = match chars.next_back() {
        Some(c) => c,
        None => return false,
    };
    if !boundary_chars.contains(&last) && !matches!(last, '。' | '！' | '？') {
        return false;
    }
    if last == '.' && chars.next_back().is_some_and(|p| p.is_ascii_digit()) {
        return false;
    }
    let stem = trimmed.trim_end_matches(|c: char| {
        boundary_chars.contains(&c) || matches!(c, '.' | '!' | '?' | '。' | '！' | '？')
    });
    !(last == '.'
        && stem.chars().count() == 1
        && stem.chars().next().is_some_and(|c| c.is_uppercase()))
}

/// Split text into paragraphs on structural boundaries: markdown headings,
/// horizontal rules, and blank-line breaks. Headings/rules always start a
/// new paragraph so chunks don't straddle unrelated sections.
fn split_structural(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let is_heading = trimmed.starts_with('#')
            && trimmed
                .chars()
                .nth(1)
                .is_none_or(|c| c == '#' || c.is_whitespace());
        let is_rule = trimmed == "---" || trimmed == "***" || trimmed == "___";
        if (is_heading || is_rule) && !buf.is_empty() {
            let p = buf.trim().to_string();
            if !p.is_empty() {
                out.push(p);
            }
            buf.clear();
        }
        if is_heading || is_rule {
            let p = trimmed.to_string();
            if !p.is_empty() {
                out.push(p);
            }
        } else {
            if !buf.is_empty() {
                buf.push('\n');
            }
            buf.push_str(line);
        }
    }
    let p = buf.trim().to_string();
    if !p.is_empty() {
        out.push(p);
    }
    let mut final_out = Vec::new();
    for para in out {
        for piece in para.split("\n\n") {
            let t = piece.trim();
            if !t.is_empty() {
                final_out.push(t.to_string());
            }
        }
    }
    final_out
}

/// Strip Project Gutenberg headers and footers from text.
///
/// Looks for the standard `*** START OF` / `*** END OF` markers.
///
/// expect: "I can store shared h_mems for public knowledge"
/// \[P3\] Motivating: Generative Space — removes boilerplate for clean corpus ingestion
/// \[P5\] Constraining: Essentialism — marker-based trim, no regex
/// pre:  text is a valid &str
/// post: returns text between START OF and END OF markers
/// post: returns full text if markers not found
pub fn strip_gutenberg_headers(text: &str) -> String {
    let start_marker = "*** START OF";
    let end_marker = "*** END OF";

    let start = text
        .find(start_marker)
        .and_then(|i| text[i..].find('\n').map(|j| i + j + 1))
        .unwrap_or(0);

    let end = text[start..]
        .rfind(end_marker)
        .map_or(text.len(), |j| start + j);

    text[start..end].trim().to_string()
}

/// The form-feed character `pdftotext` uses to separate pages.
const FORM_FEED: char = '\u{000c}';

/// Filter out title pages, tables of contents, and index pages from
/// extracted text before chunking.
///
/// `pdftotext` separates pages with form-feed (`\x0c`). This function
/// splits on form-feed, classifies each page, and drops boilerplate pages.
/// Pages are classified by content patterns:
///
/// - **Title pages**: short text (< 100 chars), mostly whitespace, often
///   containing only the book title, author, publisher.
/// - **Table of contents**: lines matching `\d+\.\s+` followed by page
///   numbers, or repeated lines of `..... ` dot leaders.
/// - **Index pages**: lines that are single-word or short phrases followed
///   by page number lists (e.g. "concept, 42, 87, 103"), or lines with
///   many comma-separated numbers.
/// - **Copyright pages**: contain "copyright", "all rights reserved",
///   "isbn", "printed in".
/// - **Blank pages**: empty or whitespace-only.
///
/// Returns the text with boilerplate pages removed, rejoined with
/// form-feed so downstream chunking sees only content pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoilerplateExclusion {
    pub reason: &'static str,
    pub boundary_unit: &'static str,
    pub start: usize,
    pub end: usize,
    pub removed_words: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoilerplateFilterResult {
    pub text: String,
    pub input_words: usize,
    pub retained_words: usize,
    pub exclusions: Vec<BoilerplateExclusion>,
}

fn is_ocr_figure_destination(destination: &str) -> bool {
    let Some(coordinates) = destination
        .strip_prefix("page_")
        .and_then(|value| value.strip_suffix(".png"))
    else {
        return false;
    };
    let mut parts = coordinates.split('_');
    (0..4).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
    }) && parts.next().is_none()
}

fn strip_newsletter_calls_to_action(text: &str) -> (String, Vec<BoilerplateExclusion>) {
    const START: &str = "Thanks for reading ";
    const END: &str = "Subscribe for free to receive new posts and support my work.";

    let mut output = String::with_capacity(text.len());
    let mut exclusions = Vec::new();
    let mut cursor = 0;
    while let Some(relative_start) = text[cursor..].find(START) {
        let start = cursor + relative_start;
        let Some(relative_end) = text[start..].find(END) else {
            break;
        };
        let end = start + relative_end + END.len();
        output.push_str(&text[cursor..start]);
        output.push(' ');
        exclusions.push(BoilerplateExclusion {
            reason: "promotional_call_to_action",
            boundary_unit: "byte",
            start,
            end,
            removed_words: text[start..end].split_whitespace().count(),
        });
        cursor = end;
    }
    output.push_str(&text[cursor..]);
    (output, exclusions)
}

fn strip_company_template_preface(text: &str) -> (String, Vec<BoilerplateExclusion>) {
    const START: &str = "Save as duplicate and edit to create a company";
    const BODY: &str = "BUSINESS Use the following questions as prompts";
    if !text.starts_with(START) {
        return (text.to_string(), Vec::new());
    }
    let Some(end) = text.find(BODY) else {
        return (text.to_string(), Vec::new());
    };
    (
        text[end..].to_string(),
        vec![BoilerplateExclusion {
            reason: "template_preface",
            boundary_unit: "byte",
            start: 0,
            end,
            removed_words: text[..end].split_whitespace().count(),
        }],
    )
}

fn strip_pdf_distribution_watermarks(text: &str) -> (String, Vec<BoilerplateExclusion>) {
    const MARKER: &str = "OceanofPDF.com";

    let mut output = String::with_capacity(text.len());
    let mut exclusions = Vec::new();
    let mut cursor = 0;
    while let Some(relative_start) = text[cursor..].find(MARKER) {
        let start = cursor + relative_start;
        let marker_end = start + MARKER.len();
        let remainder = &text[marker_end..];
        let whitespace_bytes = remainder
            .char_indices()
            .find(|(_, character)| !character.is_whitespace())
            .map_or(remainder.len(), |(index, _)| index);
        let after_whitespace = &remainder[whitespace_bytes..];
        let end = after_whitespace
            .strip_prefix("Page ")
            .map(|after_page| {
                marker_end
                    + whitespace_bytes
                    + "Page ".len()
                    + after_page
                        .chars()
                        .take_while(|character| character.is_ascii_digit())
                        .map(char::len_utf8)
                        .sum::<usize>()
            })
            .filter(|end| *end > marker_end + whitespace_bytes + "Page ".len())
            .unwrap_or(marker_end);
        output.push_str(&text[cursor..start]);
        output.push(' ');
        exclusions.push(BoilerplateExclusion {
            reason: "distribution_watermark",
            boundary_unit: "byte",
            start,
            end,
            removed_words: text[start..end].split_whitespace().count(),
        });
        cursor = end;
    }
    output.push_str(&text[cursor..]);
    (output, exclusions)
}

const PUBLICATION_CHROME_MARKERS: &[&str] = &[
    "Share Merchant Adventures",
    "Subscribe now",
    "Leave a comment",
    "Play in Reduct",
];
const REPEATED_FORMATTING_TOKEN: &str = "\\qquad";
const REPEATED_FORMATTING_MIN_OCCURRENCES: usize = 8;

fn strip_publication_chrome(text: &str) -> (String, Vec<BoilerplateExclusion>) {
    let mut filtered = text.to_string();
    let mut exclusions = Vec::new();
    for marker in PUBLICATION_CHROME_MARKERS {
        let mut output = String::with_capacity(filtered.len());
        let mut cursor = 0;
        while let Some(relative_start) = filtered[cursor..].find(marker) {
            let start = cursor + relative_start;
            let end = start + marker.len();
            output.push_str(&filtered[cursor..start]);
            output.push(' ');
            exclusions.push(BoilerplateExclusion {
                reason: "publication_chrome",
                boundary_unit: "byte",
                start,
                end,
                removed_words: marker.split_whitespace().count(),
            });
            cursor = end;
        }
        output.push_str(&filtered[cursor..]);
        filtered = output;
    }
    (filtered, exclusions)
}

fn repeated_formatting_dominates(text: &str) -> bool {
    let occurrences = text.matches(REPEATED_FORMATTING_TOKEN).count();
    occurrences >= REPEATED_FORMATTING_MIN_OCCURRENCES
        && occurrences * 2 >= text.split_whitespace().count()
}

fn strip_repeated_formatting_lines(text: &str) -> (String, Vec<BoilerplateExclusion>) {
    let mut output = String::with_capacity(text.len());
    let mut exclusions = Vec::new();
    let mut cursor = 0;
    for segment in text.split_inclusive('\n') {
        let end = cursor + segment.len();
        if repeated_formatting_dominates(segment) {
            exclusions.push(BoilerplateExclusion {
                reason: "formatting_artifact",
                boundary_unit: "byte",
                start: cursor,
                end,
                removed_words: segment.split_whitespace().count(),
            });
        } else {
            output.push_str(segment);
        }
        cursor = end;
    }
    (output, exclusions)
}

/// Return canonical boilerplate signals that remain after filtering.
///
/// expect: I can fail a corpus build before embedding if known watermark,
/// publication-chrome, blank-page, or repeated-layout artifacts survive.
/// [P4] Motivating: Transparent Imperfection — a dirty retained view fails visibly.
/// [P1] Constraining: Human Agency — the signal names the retained artifact.
/// pre: text is the canonical retained source view
/// post: every returned label names a still-present ineligible artifact class
pub fn retained_boilerplate_signals(text: &str) -> Vec<&'static str> {
    let mut signals = Vec::new();
    for (label, marker) in [
        ("distribution_watermark", "OceanofPDF.com"),
        ("newsletter_call_to_action", "Thanks for reading "),
        (
            "newsletter_call_to_action",
            "Subscribe for free to receive new posts and support my work.",
        ),
        (
            "intentionally_blank_page",
            "This page intentionally left blank",
        ),
    ] {
        if text.contains(marker) && !signals.contains(&label) {
            signals.push(label);
        }
    }
    if text.starts_with("Save as duplicate and edit to create a company") {
        signals.push("template_preface");
    }
    if PUBLICATION_CHROME_MARKERS
        .iter()
        .any(|marker| text.contains(marker))
    {
        signals.push("publication_chrome");
    }
    if text.lines().any(repeated_formatting_dominates) {
        signals.push("formatting_artifact");
    }
    signals
}

fn strip_markdown_images(text: &str) -> (String, Vec<BoilerplateExclusion>) {
    let mut output = String::with_capacity(text.len());
    let mut exclusions = Vec::new();
    let mut cursor = 0;

    while let Some(relative_start) = text[cursor..].find("![") {
        let start = cursor + relative_start;
        let label_start = start + 2;
        let Some(relative_separator) = text[label_start..].find("](") else {
            break;
        };
        if text[label_start..label_start + relative_separator].contains("![") {
            output.push_str(&text[cursor..label_start]);
            cursor = label_start;
            continue;
        }
        let destination_start = label_start + relative_separator + 2;
        let Some(relative_end) = text[destination_start..].find(')') else {
            break;
        };
        let end = destination_start + relative_end + 1;
        let destination = &text[destination_start..end - 1];

        let inline_data_image = destination
            .trim_start()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"));
        let removal_reason = if is_ocr_figure_destination(destination) {
            Some("model_inference_image")
        } else if inline_data_image {
            Some("inline_data_image")
        } else {
            None
        };

        if let Some(reason) = removal_reason {
            output.push_str(&text[cursor..start]);
            output.push(' ');
            exclusions.push(BoilerplateExclusion {
                reason,
                boundary_unit: "byte",
                start,
                end,
                removed_words: text[start..end].split_whitespace().count(),
            });
        } else {
            output.push_str(&text[cursor..end]);
        }
        cursor = end;
    }

    output.push_str(&text[cursor..]);
    (output, exclusions)
}

/// expect: I can remove bounded book furniture and promotional calls to action while retaining substantive source content and reviewing every exclusion.
/// [P3] Motivating: Generative Space — downstream corpus stages receive content rather than front/back matter.
/// [P1] Constraining: Human Agency — every removal carries a reason and source boundary.
/// [P2] Constraining: Cognitive Sovereignty — prose mentions never act as deletion commands.
/// pre: text is valid UTF-8 and may be page-delimited or a form-feed-free extraction
/// post: removes only structurally bounded furniture before a detected body or bounded promotional spans, retaining source text plus complete word-count and exclusion-range accounting
pub fn filter_boilerplate_pages_with_report(text: &str) -> BoilerplateFilterResult {
    let input_words = text.split_whitespace().count();
    let (filtered, mut exclusions) = if text.contains(FORM_FEED) {
        filter_page_delimited_boilerplate(text)
    } else if let Some(reason) = boilerplate_page_reason(text) {
        let removed_words = text.split_whitespace().count();
        (
            String::new(),
            vec![BoilerplateExclusion {
                reason,
                boundary_unit: "document",
                start: 0,
                end: 1,
                removed_words,
            }],
        )
    } else {
        filter_unpaged_boilerplate(text)
    };
    let (filtered, template_exclusions) = strip_company_template_preface(&filtered);
    exclusions.extend(template_exclusions);
    let (filtered, promotional_exclusions) = strip_newsletter_calls_to_action(&filtered);
    exclusions.extend(promotional_exclusions);
    let (filtered, watermark_exclusions) = strip_pdf_distribution_watermarks(&filtered);
    exclusions.extend(watermark_exclusions);
    let (filtered, chrome_exclusions) = strip_publication_chrome(&filtered);
    exclusions.extend(chrome_exclusions);
    let (filtered, formatting_exclusions) = strip_repeated_formatting_lines(&filtered);
    exclusions.extend(formatting_exclusions);
    let (filtered, image_exclusions) = strip_markdown_images(&filtered);
    exclusions.extend(image_exclusions);
    let retained_words = filtered.split_whitespace().count();

    BoilerplateFilterResult {
        text: filtered,
        input_words,
        retained_words,
        exclusions,
    }
}

fn filter_page_delimited_boilerplate(text: &str) -> (String, Vec<BoilerplateExclusion>) {
    let pages = text.split(FORM_FEED).collect::<Vec<_>>();
    let front_end = bounded_front_page_end(&pages);
    let mut kept = Vec::new();
    let mut exclusions = Vec::new();
    for (page_index, page) in pages.into_iter().enumerate() {
        let reason = if page_index < front_end && !page.trim().is_empty() {
            Some("front_matter")
        } else {
            boilerplate_page_reason(page)
        };
        if let Some(reason) = reason {
            exclusions.push(BoilerplateExclusion {
                reason,
                boundary_unit: "page",
                start: page_index,
                end: page_index + 1,
                removed_words: page.split_whitespace().count(),
            });
        } else {
            let page = page.trim();
            if !page.is_empty() {
                kept.push(page.to_string());
            }
        }
    }
    (kept.join("\n"), exclusions)
}

fn bounded_front_page_end(pages: &[&str]) -> usize {
    let Some(body_start) = pages.iter().position(|page| is_substantive_page(page)) else {
        return 0;
    };
    if body_start == 0 {
        return 0;
    }
    let total_words = pages
        .iter()
        .flat_map(|page| page.split_whitespace())
        .count();
    let candidate_words = pages
        .get(..body_start)
        .unwrap_or_default()
        .iter()
        .flat_map(|page| page.split_whitespace())
        .count();
    if candidate_words.saturating_mul(20) <= total_words {
        body_start
    } else {
        0
    }
}

fn is_substantive_page(page: &str) -> bool {
    if boilerplate_page_reason(page).is_some() {
        return false;
    }
    let trimmed = page.trim();
    let first_heading = trimmed
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(normalized_heading)
        .unwrap_or_default();
    if is_front_furniture_heading(&first_heading) {
        return false;
    }
    let word_count = trimmed.split_whitespace().count();
    let sentence_ends = trimmed
        .chars()
        .filter(|character| matches!(character, '.' | '!' | '?'))
        .count();
    (word_count >= BODY_PAGE_MIN_WORDS && sentence_ends >= BODY_PAGE_MIN_SENTENCE_ENDS)
        || (word_count >= BODY_START_MIN_WORDS && is_body_start_heading(&first_heading))
}

fn is_front_furniture_heading(heading: &str) -> bool {
    [
        "praise for",
        "advance praise",
        "other books by",
        "also by",
        "books by",
        "sign up",
        "subscribe",
        "join our mailing list",
    ]
    .iter()
    .any(|prefix| heading.starts_with(prefix))
}

fn filter_unpaged_boilerplate(text: &str) -> (String, Vec<BoilerplateExclusion>) {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return (String::new(), Vec::new());
    }

    let front_search_end = lines.len().min(400);
    let front_end = front_matter_end(&lines, front_search_end);

    let back_search_start = word_fraction_line_index(&lines, 2, 3).max(front_end);
    let back_boundary = terminal_back_boundary(&lines, back_search_start);
    let back_start = back_boundary.map_or(lines.len(), |(index, _)| index);

    let mut exclusions = Vec::new();
    if front_end > 0 {
        exclusions.push(line_exclusion("front_matter", &lines, 0, front_end));
    }
    if let Some((index, reason)) = back_boundary {
        exclusions.push(line_exclusion(reason, &lines, index, lines.len()));
    }

    let retained = lines
        .get(front_end..back_start)
        .unwrap_or_default()
        .join("\n")
        .trim()
        .to_string();
    (retained, exclusions)
}

fn word_fraction_line_index(lines: &[&str], numerator: usize, denominator: usize) -> usize {
    let total_words = lines
        .iter()
        .flat_map(|line| line.split_whitespace())
        .count();
    let target_words = total_words.saturating_mul(numerator) / denominator.max(1);
    let mut words_before = 0usize;
    for (index, line) in lines.iter().enumerate() {
        if words_before >= target_words {
            return index;
        }
        words_before = words_before.saturating_add(line.split_whitespace().count());
    }
    lines.len()
}

fn line_exclusion(
    reason: &'static str,
    lines: &[&str],
    start: usize,
    end: usize,
) -> BoilerplateExclusion {
    let removed_words = lines
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .flat_map(|line| line.split_whitespace())
        .count();
    BoilerplateExclusion {
        reason,
        boundary_unit: "line",
        start,
        end,
        removed_words,
    }
}

fn normalized_heading(line: &str) -> String {
    line.trim()
        .trim_matches(|character: char| !character.is_alphanumeric() && !character.is_whitespace())
        .to_lowercase()
}

fn front_matter_end(lines: &[&str], search_end: usize) -> usize {
    let contents_signal = lines
        .iter()
        .take(search_end)
        .enumerate()
        .filter(|(_, line)| is_contents_heading(line))
        .map(|(index, _)| index)
        .next_back();
    let metadata_signal = lines
        .iter()
        .take(search_end)
        .enumerate()
        .filter(|(_, line)| is_front_matter_signal(line))
        .map(|(index, _)| index)
        .next_back();
    let signal = contents_signal.or(metadata_signal);
    let Some(signal) = signal else {
        return 0;
    };

    let prose_start = lines
        .iter()
        .enumerate()
        .take(search_end)
        .skip(signal + 1)
        .find(|(_, line)| is_substantive_prose_line(line))
        .map(|(index, _)| index);
    let Some(prose_start) = prose_start else {
        return 0;
    };

    let candidate = (signal + 1..prose_start)
        .rev()
        .find(|index| {
            lines
                .get(*index)
                .is_some_and(|line| !line.trim().is_empty())
        })
        .filter(|index| {
            lines.get(*index).is_some_and(|line| {
                is_body_start_heading(line)
                    || (!is_toc_like_line(line) && line.split_whitespace().count() <= 12)
            })
        })
        .unwrap_or(prose_start);
    let total_words = lines
        .iter()
        .flat_map(|line| line.split_whitespace())
        .count();
    let candidate_words = lines
        .get(..candidate)
        .unwrap_or_default()
        .iter()
        .flat_map(|line| line.split_whitespace())
        .count();
    if candidate_words.saturating_mul(20) > total_words {
        0
    } else {
        candidate
    }
}

fn is_contents_heading(line: &str) -> bool {
    matches!(
        normalized_heading(line).as_str(),
        "contents" | "table of contents"
    )
}

fn is_front_matter_signal(line: &str) -> bool {
    let heading = normalized_heading(line);
    is_contents_heading(line)
        || heading.contains("copyright")
        || heading.contains("all rights reserved")
        || heading.contains("isbn")
        || heading.contains("printed in")
}

fn is_substantive_prose_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.split_whitespace().count() >= 8 && !is_toc_like_line(trimmed)
}

fn is_toc_like_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.contains("...")
        || (trimmed.split_whitespace().count() < 20
            && trimmed
                .split_whitespace()
                .last()
                .map(|word| word.trim_matches(|character: char| !character.is_ascii_digit()))
                .is_some_and(|word| !word.is_empty() && word.parse::<usize>().is_ok()))
}

fn is_body_start_heading(line: &str) -> bool {
    let heading = normalized_heading(line);
    let words: Vec<&str> = heading.split_whitespace().collect();
    if heading.contains("...")
        || (words.len() > 2
            && words
                .last()
                .is_some_and(|word| word.parse::<usize>().is_ok()))
    {
        return false;
    }
    heading.starts_with("preface")
        || heading.starts_with("foreword")
        || heading.starts_with("introduction")
        || heading.starts_with("prologue")
        || heading.starts_with("chapter ")
        || heading.starts_with("part ")
}

fn terminal_back_boundary(lines: &[&str], search_start: usize) -> Option<(usize, &'static str)> {
    let candidates = lines
        .iter()
        .enumerate()
        .skip(search_start)
        .filter_map(|(index, line)| {
            back_matter_reason(lines, index, line).map(|reason| (index, reason))
        })
        .collect::<Vec<_>>();

    candidates
        .iter()
        .filter(|(index, reason)| {
            !candidates
                .iter()
                .any(|(later_index, later_reason)| later_reason == reason && later_index > index)
        })
        .min_by_key(|(index, _)| *index)
        .copied()
}

fn back_matter_reason(lines: &[&str], index: usize, line: &str) -> Option<&'static str> {
    let tail = lines.get(index + 1..).unwrap_or_default();
    match normalized_heading(line).as_str() {
        "bibliography" if looks_like_reference_tail(tail) => Some("bibliography"),
        "references" if looks_like_reference_tail(tail) => Some("references"),
        "works cited" if looks_like_reference_tail(tail) => Some("works_cited"),
        "index" if looks_like_index_tail(tail) => Some("index"),
        _ => None,
    }
}

fn looks_like_reference_tail(lines: &[&str]) -> bool {
    let candidates = lines
        .iter()
        .map(|line| line.trim())
        .take_while(|line| !is_following_section_heading(line))
        .filter(|line| !line.is_empty())
        .take(100)
        .collect::<Vec<_>>();
    if candidates.len() < 2 {
        return false;
    }
    let reference_entries = candidates
        .iter()
        .filter(|line| is_reference_entry(line))
        .count();
    reference_entries * 4 >= candidates.len()
}

fn is_following_section_heading(line: &str) -> bool {
    matches!(
        normalized_heading(line).as_str(),
        "bibliography" | "references" | "works cited" | "index"
    ) || is_body_start_heading(line)
}

fn is_reference_entry(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("doi:")
        || lower.contains("doi.org")
        || lower.contains("http://")
        || lower.contains("https://")
        || line
            .split(|character: char| !character.is_ascii_digit())
            .filter(|part| part.len() == 4)
            .filter_map(|part| part.parse::<u16>().ok())
            .any(|year| (1800..=2099).contains(&year))
        || line
            .split_whitespace()
            .next()
            .map(|first| first.trim_matches(|character: char| !character.is_ascii_digit()))
            .is_some_and(|first| !first.is_empty() && first.parse::<usize>().is_ok())
}

fn looks_like_index_tail(lines: &[&str]) -> bool {
    let candidates: Vec<&str> = lines
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .take(100)
        .collect();
    if candidates.len() < 5 {
        return false;
    }
    let index_entries = candidates
        .iter()
        .filter(|line| is_index_entry(line))
        .count();
    index_entries * 2 >= candidates.len()
}

fn is_index_entry(line: &str) -> bool {
    line.len() < 120 && line.matches(',').count() >= 2 && {
        let numbers = line.rsplit(',').take(3);
        numbers
            .filter(|part| part.trim().parse::<usize>().is_ok())
            .count()
            >= 2
    }
}

fn boilerplate_page_reason(page: &str) -> Option<&'static str> {
    let trimmed = page.trim();
    if trimmed.is_empty() {
        return Some("blank");
    }
    let char_count = trimmed.chars().count();
    let lower = trimmed.to_lowercase();
    let word_count = trimmed.split_whitespace().count();
    let line_count = trimmed
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count();

    if word_count < ISOLATED_CAPTION_MAX_WORDS
        && line_count <= ISOLATED_CAPTION_MAX_LINES
        && ["fig. ", "figure ", "table "]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
    {
        return Some("isolated_caption");
    }
    if char_count < TITLE_OR_SHORT_PAGE_MAX_CHARS {
        return Some("title_or_short_page");
    }
    if char_count > BOILERPLATE_MAX_CHARS {
        return None;
    }
    if char_count < COPYRIGHT_PAGE_MAX_CHARS
        && (lower.contains("all rights reserved")
            || lower.contains("copyright")
            || lower.contains("printed in")
            || lower.contains("isbn"))
    {
        return Some("copyright");
    }

    let lines: Vec<&str> = trimmed.lines().collect();
    let dot_leader_count = lines
        .iter()
        .filter(|line| {
            let line = line.trim();
            line.len() < DOT_LEADER_LINE_MAX_BYTES
                && (line.contains("...") || line.matches('.').count() > DOT_LEADER_MIN_DOTS)
        })
        .count();
    if lines.len() > DOT_LEADER_MIN_LINES
        && dot_leader_count as f64 / lines.len() as f64 > DOT_LEADER_RATIO
    {
        return Some("contents");
    }

    let toc_line_count = lines
        .iter()
        .filter(|line| {
            let line = line.trim();
            line.len() < TOC_LINE_MAX_BYTES
                && (line.starts_with(|character: char| character.is_ascii_digit())
                    || line.starts_with("Chapter"))
                && line.chars().any(|character| character.is_ascii_digit())
                && line.contains('.')
                && line.split_whitespace().count() < TOC_LINE_MAX_WORDS
        })
        .count();
    if lines.len() > TOC_MIN_LINES && toc_line_count as f64 / lines.len() as f64 > TOC_RATIO {
        return Some("contents");
    }

    let index_entry_count = lines
        .iter()
        .filter(|line| is_index_entry(line.trim()))
        .count();
    if lines.len() > INDEX_MIN_LINES && index_entry_count as f64 / lines.len() as f64 > INDEX_RATIO
    {
        return Some("index");
    }
    if lower.starts_with("contents") && char_count < FRONT_MATTER_HEADING_MAX_CHARS {
        return Some("contents");
    }
    if lower.starts_with("index") && char_count < FRONT_MATTER_HEADING_MAX_CHARS {
        return Some("index");
    }

    None
}

#[cfg(test)]
mod tests;
