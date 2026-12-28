use super::*;

/// expect: [P3] A validated zero-overlap contract returns typed chunks at the exact word ceiling and reports lossless source reconstruction.
#[test]
fn typed_zero_overlap_chunks_obey_exact_bounds_and_reconstruct() -> anyhow::Result<()> {
    let text = "one two three four five six. seven eight nine ten";
    let config = ChunkConfig::new(3, 5, 0, ".!?")?;
    let output = chunk_text_with_config(text, "test", config);

    assert_eq!(output.report.source_words, 10);
    assert_eq!(output.report.emitted_words, 10);
    assert_eq!(output.report.overlap_words, 0);
    assert_eq!(output.report.chunk_count, output.chunks.len());
    assert!(
        output
            .chunks
            .iter()
            .all(|chunk| chunk.text.split_whitespace().count() <= 5)
    );
    assert_eq!(
        output
            .chunks
            .iter()
            .map(|chunk| chunk.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        text
    );
    assert_eq!(output.chunks[0].entity_ref, "test:0");
    Ok(())
}

/// expect: [P3] Invalid minimum, maximum, and overlap relationships are rejected before chunking.
#[test]
fn chunk_config_validates_min_max_and_overlap() {
    assert!(ChunkConfig::new(0, 5, 0, ".!?").is_err());
    assert!(ChunkConfig::new(6, 5, 0, ".!?").is_err());
    assert!(ChunkConfig::new(1, 0, 0, ".!?").is_err());
    assert!(ChunkConfig::new(1, 2, 2, ".!?").is_err());
    assert!(ChunkConfig::new(1, 2, 3, ".!?").is_err());
}

fn chunk_tuples(
    text: &str,
    entity_ref_prefix: &str,
    min_words: usize,
    max_words: usize,
    sentence_boundary: &str,
    overlap_words: usize,
) -> anyhow::Result<Vec<(String, String)>> {
    let config = ChunkConfig::new(min_words, max_words, overlap_words, sentence_boundary)?;
    Ok(chunk_text_with_config(text, entity_ref_prefix, config)
        .chunks
        .into_iter()
        .map(|chunk| (chunk.entity_ref, chunk.text))
        .collect())
}

/// expect: [P3] Word windows reconstruct the entire sanitized source for every valid small overlap and budget, including near-full overlap.
#[test]
fn overlapping_windows_reconstruct_across_structural_boundaries() -> anyhow::Result<()> {
    let text = "# Header\nλ1 λ2. λ3 \"λ4!\"\n\nλ5 λ6\n---\nλ7 λ8 λ9. λ10\tλ11 λ12 λ13 λ14 λ15";
    let expected: Vec<_> = text.split_whitespace().collect();
    for max in 1..=20 {
        for overlap in 0..max {
            let chunks = chunk_tuples(text, "t", 1, max, ".!?", overlap)?;
            let mut reconstructed: Vec<&str> = Vec::new();
            for (index, (_, passage)) in chunks.iter().enumerate() {
                let words: Vec<_> = passage.split_whitespace().collect();
                let repeated = if index == 0 { 0 } else { overlap };
                assert!(words.len() <= max && words.len() > repeated);
                if repeated > 0 {
                    assert_eq!(
                        &reconstructed[reconstructed.len() - repeated..],
                        &words[..repeated]
                    );
                }
                reconstructed.extend(&words[repeated..]);
            }
            assert_eq!(reconstructed, expected);
        }
    }
    Ok(())
}

/// expect: [P3] Sentence ends and heading boundaries are preferred when they fit and still advance the window.
#[test]
fn overlapping_windows_prefer_source_boundaries() -> anyhow::Result<()> {
    let sentences = chunk_tuples(
        "alpha beta. gamma delta epsilon zeta eta theta iota",
        "t",
        1,
        5,
        ".!?",
        1,
    )?;
    assert_eq!(sentences[0].1, "alpha beta.");
    let structure = chunk_tuples(
        "alpha beta gamma\n\n# Heading\ndelta epsilon zeta eta theta",
        "t",
        1,
        6,
        ".!?",
        1,
    )?;
    assert_eq!(structure[0].1, "alpha beta gamma # Heading");
    Ok(())
}

#[test]
fn sanitize_replaces_control_chars_with_space() {
    let input = "hello\x01world\x06test\x0eend";
    assert_eq!(sanitize_text(input), "hello world test end");
}

/// expect: I can retrieve the article around a newsletter sign-up block without learning the promotion as source knowledge.
/// [P3] Motivating: Generative Space — article evidence remains available without promotional contamination.
/// [P1] Constraining: Human Agency — the exact removed span is reviewable.
/// [P2] Constraining: Cognitive Sovereignty — neighboring source prose is unchanged.
/// pre: an exact bounded newsletter call-to-action occurs between substantive source passages
/// post: only the promotional span is removed and reported as a byte range
#[test]
fn filter_removes_bounded_newsletter_cta_between_source_prose() {
    let before = "The research explains why feedback improves metacognitive accuracy. ".repeat(20);
    let promotion = "Thanks for reading Merchant Adventures! Subscribe for free to receive new posts and support my work.";
    let after = "The following section applies that evidence to forecasting practice. ".repeat(20);
    let document = format!("{before}{promotion} {after}");

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(result.text.contains("metacognitive accuracy"));
    assert!(result.text.contains("forecasting practice"));
    assert!(!result.text.contains("Thanks for reading"));
    assert!(!result.text.contains("Subscribe for free"));
    let promotional = result
        .exclusions
        .iter()
        .filter(|exclusion| exclusion.reason == "promotional_call_to_action")
        .collect::<Vec<_>>();
    assert_eq!(promotional.len(), 1);
    assert_eq!(promotional[0].boundary_unit, "byte");
    assert!(promotional[0].end > promotional[0].start);
    assert_eq!(
        promotional[0].removed_words,
        promotion.split_whitespace().count()
    );
}

/// expect: I can retrieve substantive page text without distribution watermarks becoming remembered evidence.
/// [P3] Motivating: Generative Space — retrieval context contains the work rather than a distributor marker.
/// [P1] Constraining: Human Agency — the removed watermark remains reviewable as a byte range.
/// [P2] Constraining: Cognitive Sovereignty — surrounding source prose is retained exactly.
/// pre: an OceanofPDF page watermark precedes substantive prose
/// post: the bounded marker and page number are removed while all surrounding prose remains
#[test]
fn filter_removes_bounded_pdf_distribution_watermark() {
    let document = "OceanofPDF.com Page 160 One way or another, each loyalty leader built a foundation of stable ownership that freed management to attend to long-term value creation.";

    let result = filter_boilerplate_pages_with_report(document);

    assert!(!result.text.contains("OceanofPDF.com"));
    assert!(!result.text.contains("Page 160"));
    assert!(result.text.contains("each loyalty leader"));
    let watermark = result
        .exclusions
        .iter()
        .find(|exclusion| exclusion.reason == "distribution_watermark")
        .expect("watermark exclusion");
    assert_eq!(watermark.boundary_unit, "byte");
    assert_eq!(watermark.removed_words, 3);
}

/// expect: I can retrieve article prose without embedded publication chrome becoming remembered evidence.
#[test]
fn filter_removes_inline_publication_chrome_without_touching_prose() {
    let before =
        "Substantive analysis before the publication controls remains source evidence. ".repeat(20);
    let after =
        "Substantive analysis after the publication controls remains source evidence. ".repeat(20);
    let document = format!(
        "{before}Share Merchant Adventures Subscribe now Leave a comment Play in Reduct {after}"
    );

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(result.text.contains("analysis before"));
    assert!(result.text.contains("analysis after"));
    for marker in [
        "Share Merchant Adventures",
        "Subscribe now",
        "Leave a comment",
        "Play in Reduct",
    ] {
        assert!(!result.text.contains(marker), "retained marker: {marker}");
    }
    assert_eq!(
        result
            .exclusions
            .iter()
            .filter(|exclusion| exclusion.reason == "publication_chrome")
            .count(),
        4
    );
}

/// expect: I can retrieve surrounding financial prose without a repeated LaTeX-layout artifact becoming passages.
#[test]
fn filter_removes_qquad_dominated_lines_without_touching_prose() {
    let before =
        "Substantive financial analysis before the malformed layout line remains evidence. "
            .repeat(20);
    let after = "Substantive financial analysis after the malformed layout line remains evidence. "
        .repeat(20);
    let formatting_artifact = format!("\\uparrow {}\\q�", "\\qquad ".repeat(20));
    let document = format!("{before}\n{formatting_artifact}\n{after}");

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(result.text.contains("analysis before"));
    assert!(result.text.contains("analysis after"));
    assert!(!result.text.contains("\\qquad"));
    assert_eq!(
        result
            .exclusions
            .iter()
            .filter(|exclusion| exclusion.reason == "formatting_artifact")
            .count(),
        1
    );
}

/// expect: valid financial equations and their explanatory prose remain source evidence.
#[test]
fn filter_preserves_qquad_in_prose_and_equations() {
    let prose =
        "Financial analysis explains the notation and preserves the working of the equation. "
            .repeat(20);
    let equation = format!("{prose} {} {prose}", "\\qquad ".repeat(8));
    let result = filter_boilerplate_pages_with_report(&equation);
    assert!(result.text.contains("\\qquad"));
    assert!(
        !result
            .exclusions
            .iter()
            .any(|exclusion| exclusion.reason == "formatting_artifact")
    );
    assert!(retained_boilerplate_signals(&result.text).is_empty());
}

/// expect: a publication template contributes its analyst questions, not instructions or a legal preface.
#[test]
fn filter_removes_company_template_preface_but_keeps_business_questions() {
    let input = "Save as duplicate and edit to create a company Put Name and Ticker in Title. Delete these instructions. DISCLAIMER No representation, warranty or undertaking. Website: As of Date: Closing Price: Shares Outstanding: BUSINESS Use the following questions as prompts in writing the business summary: Why is it able to earn a sustainable profit margin? MANAGEMENT Discuss CEO strengths and weaknesses.";
    let result = filter_boilerplate_pages_with_report(input);
    assert!(
        result
            .text
            .starts_with("BUSINESS Use the following questions as prompts")
    );
    assert!(!result.text.contains("Website: As of Date:"));
    assert!(result.text.contains("sustainable profit margin"));
    assert!(!result.text.contains("DISCLAIMER"));
    assert!(!result.text.contains("Delete these instructions"));
    assert!(retained_boilerplate_signals(&result.text).is_empty());
    assert!(
        result
            .exclusions
            .iter()
            .any(|exclusion| exclusion.reason == "template_preface"
                && exclusion.start == 0
                && exclusion.end > 0)
    );
    let ordinary = "An analyst discussed how to write a company profile and why a business earns a profit margin. ".repeat(20);
    assert_eq!(
        filter_boilerplate_pages_with_report(&ordinary).text,
        ordinary.trim()
    );
}

/// expect: an Open Graph example and a prose mention of subscriptions are evidence, not publication controls.
#[test]
fn filter_preserves_html_example_and_subscription_discussion() {
    let passage = "An Open Graph example explains how structured data is published. ".repeat(20);
    let input = format!(
        "{passage}\n<meta property='og:type' content=\"video.movie\" />\n<meta name=\"title\" content=\"The Lion King (2019) – IMDb\" />\nFigure 15.2: An example of an OGP snippet embedded in HTML.\n{passage} A subscription can be discussed in substantive analysis."
    );
    let filtered = filter_boilerplate_pages_with_report(&input);
    assert!(filtered.text.contains("og:type"));
    assert!(filtered.text.contains("Figure 15.2"));
    assert!(filtered.text.contains("A subscription can be discussed"));
    assert!(retained_boilerplate_signals(&filtered.text).is_empty());
}

#[test]
fn filter_removes_ocr_images_but_preserves_surrounding_source_text() {
    let prose = "Substantive source prose remains available for evidence\n".repeat(30);
    let input = format!(
        r#"{prose}<table><tr><th>Ho-Lee model: \( \mu = 0.005 \)</th></tr><tr><td>![Ten paths generated from Ho-Lee model](page_349_768_482_388.png)</td></tr></table> ![Literal Markdown](source.png) {prose}{FORM_FEED}{prose}"#
    );

    let filtered = filter_boilerplate_pages_with_report(&input);

    assert!(
        filtered
            .text
            .contains("<th>Ho-Lee model: \\( \\mu = 0.005 \\)</th>")
    );
    assert!(filtered.text.contains("Substantive source prose remains"));
    assert!(filtered.text.contains("![Literal Markdown](source.png)"));
    assert!(!filtered.text.contains("Ten paths generated"));
    assert!(!filtered.text.contains("page_349_768_482_388.png"));
    let image_exclusions: Vec<_> = filtered
        .exclusions
        .iter()
        .filter(|exclusion| exclusion.reason == "model_inference_image")
        .collect();
    assert_eq!(image_exclusions.len(), 1);
    assert_eq!(image_exclusions[0].boundary_unit, "byte");
    assert!(image_exclusions[0].removed_words > 0);
}

/// A whole document that MENTIONS "copyright" (an OCR'd book, a
/// Project Gutenberg text) is a single form-feed-free "page" to
/// `filter_boilerplate_pages_with_report`. The keyword rule must be size-gated or
/// the entire document is silently classified as one giant boilerplate
/// page — observed live: 17 of 138 corpus sources vanished from a chunk
/// run while the tool reported total_documents=138.
#[test]
fn whole_document_mentioning_copyright_is_not_boilerplate() {
    let body = "The hedgehog knows one big thing. ".repeat(200); // ~6K chars
    let document = format!("{body}All rights reserved by the publisher. {body}");
    let filtered = filter_boilerplate_pages_with_report(&document).text;
    assert!(
        !filtered.trim().is_empty(),
        "a whole document mentioning copyright must survive filtering"
    );
}

/// A whole OCR'd document is few very long lines of prose — each line
/// carries >5 sentence periods, which the dot-leader TOC rule counted
/// as "dot leaders" at a 41% line ratio, classifying entire books as
/// tables of contents. The page-size ceiling must keep it.
#[test]
fn whole_ocr_document_with_long_prose_lines_is_not_boilerplate() {
    let page = "This is a sentence that ends with a period. ".repeat(40); // ~1.8K chars
    let document = format!("{page}\n{page}\n{page}"); // ~5.4K chars, 3 long lines
    let filtered = filter_boilerplate_pages_with_report(&document).text;
    assert!(
        !filtered.trim().is_empty(),
        "a whole OCR'd document of long prose lines must survive filtering"
    );
}

/// Below-floor fragments must merge into the next passage instead of
/// standing alone as tiny chunks, and no content may be dropped along
/// the way. Pins two defects: standalone 1-word chunks (observed in a
/// 32K-chunk corpus run) and the split-loop `buffer.clear()` that
/// silently discarded a sub-floor buffer when an oversized paragraph
/// entered the loop.
#[test]
fn below_floor_fragments_merge_and_no_content_is_dropped() {
    // The structural boundary at word 130 must not force a 30-word
    // mid-document chunk. The next window carries those words forward.
    let para1: Vec<String> = (0..130).map(|i| format!("alpha{i}")).collect();
    let para2: Vec<String> = (0..120).map(|i| format!("beta{i}")).collect();
    let text = format!("{}\n\n{}", para1.join(" "), para2.join(" "));
    let passages = chunk_tuples(&text, "t", 50, 100, ".!? ", 0).expect("valid config");

    let total: usize = passages
        .iter()
        .map(|(_, passage)| passage.split_whitespace().count())
        .sum();
    assert_eq!(total, 250, "every input word must survive chunking");

    // No mid-document passage below the floor — only the final remainder
    // may carry one.
    for (index, (entity_ref, passage)) in passages.iter().enumerate() {
        let words = passage.split_whitespace().count();
        if index < passages.len() - 1 {
            assert!(
                words >= 50,
                "mid-document passage below the floor: {entity_ref} ({words} words)"
            );
        }
    }

    // The 30-word fragment must have merged into the next passage, not
    // stand alone.
    let merged = passages
        .iter()
        .any(|(_, passage)| passage.contains("alpha129") && passage.contains("beta0"));
    assert!(
        merged,
        "the below-floor fragment must merge into the following passage"
    );
}

/// A real copyright/colophon page is small — the size gate must still
/// drop it.
#[test]
fn small_copyright_page_is_still_dropped() {
    let page = "Copyright © 2005 Vigyan Prasar. All rights reserved. ISBN 81-7480-1234-5. Printed in India.";
    let filtered = filter_boilerplate_pages_with_report(page).text;
    assert!(
        filtered.trim().is_empty(),
        "a small copyright page must still be classified as boilerplate"
    );
}

#[test]
fn sanitize_preserves_newlines_tabs() {
    let input = "line1\nline2\tindented\r\nwindows";
    assert_eq!(sanitize_text(input), "line1\nline2\tindented\r\nwindows");
}

#[test]
fn sanitize_collapses_consecutive_spaces() {
    let input = "a\x01\x06\x03b";
    assert_eq!(sanitize_text(input), "a b");
}

#[test]
fn sanitize_preserves_normal_text() {
    let input = "Normal text with unicode: ⊢ Γ ⊥ λμ";
    assert_eq!(sanitize_text(input), input);
}

#[test]
fn sanitize_handles_all_c0_control_chars() {
    // Every C0 control char except \t (0x09), \n (0x0a), \r (0x0d)
    let bad: Vec<char> = (0u8..=0x1f)
        .filter(|&b| b != 0x09 && b != 0x0a && b != 0x0d)
        .map(|b| b as char)
        .collect();
    for ch in &bad {
        let input = format!("x{}y", ch);
        let result = sanitize_text(&input);
        assert!(
            !result.contains(*ch),
            "control char {:02x} not removed",
            *ch as u8
        );
    }
}

#[test]
fn sanitize_handles_empty_string() {
    assert_eq!(sanitize_text(""), "");
}

#[test]
fn sanitize_handles_only_control_chars() {
    assert_eq!(sanitize_text("\x01\x02\x03"), " ");
}

#[test]
fn chunk_text_produces_no_control_chars() {
    let input = "Hello \x01 world \x06 this is \x0e a test passage with enough words to form a chunk for testing purposes here.";
    let chunks = chunk_tuples(input, "test", 5, 50, ".!?", 0).expect("valid config");
    for (_, text) in &chunks {
        for ch in text.chars() {
            let o = ch as u32;
            assert!(
                o >= 0x20 || o == 0x09 || o == 0x0a || o == 0x0d,
                "control char {:02x} found in chunk output",
                o
            );
        }
    }
}

#[test]
fn detects_corrupted_font_encoding() {
    // 6.3% of chunks in the John Brooks corpus had this pattern
    let corrupted = "th\x0e quick brown fox jumps over th\x0e lazy dog";
    assert!(has_corrupted_font_encoding(corrupted));
}

#[test]
fn does_not_flag_clean_text_as_corrupted() {
    let clean = "The quick brown fox jumps over the lazy dog. This is a normal passage with no control characters whatsoever.";
    assert!(!has_corrupted_font_encoding(clean));
}

#[test]
fn does_not_flag_math_symbols_as_corrupted() {
    // Unicode math symbols (⊢, ⊥, λ, Γ) are NOT control chars
    let math = "Given Γ ⊢ A ⊥ λ, the proof term is constructed as follows.";
    assert!(!has_corrupted_font_encoding(math));
}

/// expect: I receive a book's substantive opening rather than its title, publisher, and contents pages.
/// [P3] Motivating: Generative Space — retrieval starts from source content instead of book furniture.
/// [P1] Constraining: Human Agency — removed pages remain visible in the exclusion report.
/// [P2] Constraining: Cognitive Sovereignty — removal stops at demonstrated substantive prose.
/// pre: page-delimited front matter precedes a substantive opening within five percent of document words
/// post: all bounded front pages are excluded with page identities and the substantive opening is retained
#[test]
fn page_delimited_book_filters_bounded_front_matter_with_report() {
    let title = "A PHILOSOPHY OF SOFTWARE DESIGN\nJOHN OUSTERHOUT";
    let publisher =
        "A Philosophy of Software Design\nJohn Ousterhout\nStanford University\nOceanofPDF.com";
    let contents =
        "Contents\nPreface\n1 Introduction\n1.1 How to use this book\n2 The Nature of Complexity";
    let body = "1 Introduction\nSoftware design is the process of decomposing a complex system into modules with interfaces that hide implementation details. Good design reduces the amount of information developers must hold in mind while making a change. This chapter develops that argument with concrete examples and explains why complexity accumulates over time. ".repeat(40);
    let document = [
        title.to_string(),
        publisher.to_string(),
        contents.to_string(),
        body,
    ]
    .join(&FORM_FEED.to_string());

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(!result.text.contains("JOHN OUSTERHOUT"));
    assert!(!result.text.contains("OceanofPDF.com"));
    assert!(!result.text.contains("Contents"));
    assert!(result.text.starts_with("1 Introduction"));
    assert!(result.text.contains("complex system into modules"));
    assert_eq!(result.exclusions.len(), 3);
    assert!(
        result
            .exclusions
            .iter()
            .enumerate()
            .all(|(index, exclusion)| {
                exclusion.reason == "front_matter"
                    && exclusion.boundary_unit == "page"
                    && exclusion.start == index
                    && exclusion.end == index + 1
                    && exclusion.removed_words > 0
            })
    );
}

/// expect: I do not receive cover endorsements as the opening knowledge of a book.
/// [P3] Motivating: Generative Space — retrieval begins with the work rather than promotional praise.
/// [P1] Constraining: Human Agency — the removed praise page remains reviewable by page identity.
/// [P2] Constraining: Cognitive Sovereignty — a following substantive page terminates front-matter removal.
/// pre: a heading-marked praise page precedes substantive body prose within the bounded front section
/// post: title and praise pages are excluded while body prose remains
#[test]
fn page_delimited_book_filters_heading_marked_promotional_praise() {
    let title = "SUPERFORECASTING\nThe Art and Science of Prediction";
    let praise = "PRAISE FOR SUPERFORECASTING\nThis remarkable book changes how readers understand prediction. It offers a compelling account of judgment and disciplined learning. The examples are vivid, practical, and memorable. Every decision maker should read this important work. Its methods will transform institutions, improve choices, and inspire careful readers throughout the world. —A Reviewer";
    let body = "Introduction\nForecasting skill can be measured when predictions are stated precisely and scored against outcomes. Teams improve by decomposing questions, updating estimates, and examining calibration over repeated judgments. This chapter explains the evidence for those practices and the limits of each result. ".repeat(40);
    let document = [title.to_string(), praise.to_string(), body].join(&FORM_FEED.to_string());

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(!result.text.contains("PRAISE FOR"));
    assert!(!result.text.contains("A Reviewer"));
    assert!(result.text.starts_with("Introduction"));
    assert_eq!(
        result
            .exclusions
            .iter()
            .filter(|exclusion| exclusion.reason == "front_matter")
            .count(),
        2
    );
}

/// expect: I do not receive an isolated figure caption as text knowledge when its figure is unavailable.
/// [P3] Motivating: Generative Space — text retrieval remains grounded in substantive source passages.
/// [P1] Constraining: Human Agency — the caption page is reported rather than silently lost.
/// [P2] Constraining: Cognitive Sovereignty — neighboring prose pages remain available.
/// pre: a short caption-only page occurs between substantive page-delimited prose
/// post: the caption page is excluded and both prose pages are retained
#[test]
fn filter_excludes_isolated_caption_only_page() {
    let before = "The algorithm compares candidate solutions by dominance and diversity. This substantive discussion explains the decision process, its assumptions, and the resulting tradeoffs for optimization practice. ".repeat(20);
    let caption = "Fig. 6 The feasible decision variable and objective spaces for the TNK problem. This is a reprint of Fig. 3 from Deb et al. (2001).";
    let after = "The next section evaluates convergence behavior under several benchmark conditions. It reports the observed patterns and explains how those patterns affect interpretation of the method. ".repeat(20);
    let document = [before, caption.to_string(), after].join(&FORM_FEED.to_string());

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(
        result
            .text
            .contains("algorithm compares candidate solutions")
    );
    assert!(result.text.contains("next section evaluates convergence"));
    assert!(!result.text.contains("Fig. 6"));
    let exclusion = result
        .exclusions
        .iter()
        .find(|exclusion| exclusion.reason == "isolated_caption")
        .expect("caption exclusion");
    assert_eq!(exclusion.boundary_unit, "page");
    assert_eq!(exclusion.start, 1);
    assert_eq!(exclusion.end, 2);
}

#[test]
fn filter_drops_blank_pages() {
    let text = "\x0c\x0cReal content here with enough words to be a real page.\x0c\x0c";
    let result = filter_boilerplate_pages_with_report(text).text;
    assert!(result.contains("Real content"));
    assert!(!result.is_empty());
}

#[test]
fn filter_drops_copyright_pages() {
    let text = "Copyright © 2011 by Imperial College Press\nAll rights reserved.\nISBN-13 978-1-84816-456-7\n\x0cChapter 1: Introduction\n\nThis is real content that should be kept because it is the actual body text of the book and contains substantive material.";
    let result = filter_boilerplate_pages_with_report(text).text;
    assert!(!result.contains("Copyright"));
    assert!(!result.contains("ISBN"));
    assert!(result.contains("Chapter 1"));
    assert!(result.contains("real content"));
}

#[test]
fn filter_drops_toc_pages() {
    let toc = "Contents\n\n1. Introduction          3\n2. Background             15\n3. Methods               27\n4. Results               42\n5. Discussion            58\n6. Conclusion            71";
    assert!(boilerplate_page_reason(toc).is_some());
}

#[test]
fn filter_drops_dot_leader_toc() {
    let toc = "1. Introduction........... 3\n2. Background.............. 15\n3. Methods................. 27\n4. Results................. 42";
    assert!(boilerplate_page_reason(toc).is_some());
}

#[test]
fn filter_drops_index_pages() {
    let index = "Index\n\nalgorithm, 42, 87, 103\nlambda calculus, 15, 22\ntype theory, 8, 34, 56\nsequent, 12, 45, 78\nturnstile, 3, 19";
    assert!(boilerplate_page_reason(index).is_some());
}

#[test]
fn filter_keeps_content_pages() {
    let content = "This is a substantial paragraph of real academic content that discusses important concepts in formal logic and their application to natural language semantics. The author argues that ludics provides a framework for understanding meaning through interaction.";
    assert!(boilerplate_page_reason(content).is_none());
}

#[test]
fn filter_drops_title_pages() {
    let title = "Meaning, Logic and Ludics\n\nAlain Lecomte";
    assert!(boilerplate_page_reason(title).is_some());
}

/// expect: I can exclude front matter and a trailing bibliography from a
/// form-feed-free book without deleting its substantive body.
/// [P3] Motivating: Generative Space — downstream corpus stages receive content, not book furniture.
/// [P1] Constraining: Human Agency — every removal carries a reviewable reason and boundary.
/// [P2] Constraining: Cognitive Sovereignty — prose mentions do not become deletion commands.
/// pre: the document has explicit front/back section headings and substantive body text
/// post: only bounded front/back sections are removed and every removed range is reported
#[test]
fn unpaged_book_filters_bounded_front_and_back_matter_with_report() {
    let body = "This chapter contains substantive analysis and evidence. ".repeat(80);
    let document = format!(
        "A Useful Book\nJane Author\nCopyright 2026 Example Press\nAll rights reserved\n\nContents\nChapter 1 .... 1\nChapter 2 .... 25\n\nChapter 1\n{body}\nBibliography\nSmith, A. (2024). Example Work.\nJones, B. (2025). Another Work."
    );

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(result.text.starts_with("Chapter 1\n"));
    assert!(result.text.contains("substantive analysis"));
    assert!(!result.text.contains("A Useful Book"));
    assert!(!result.text.contains("Contents"));
    assert!(!result.text.contains("Bibliography"));
    assert_eq!(result.input_words, document.split_whitespace().count());
    assert_eq!(
        result.retained_words,
        result.text.split_whitespace().count()
    );
    assert_eq!(result.exclusions.len(), 2);
    assert_eq!(result.exclusions[0].reason, "front_matter");
    assert_eq!(result.exclusions[0].boundary_unit, "line");
    assert_eq!(result.exclusions[1].reason, "bibliography");
    assert!(result.exclusions.iter().all(|item| item.removed_words > 0));
}

/// expect: I keep a substantive introduction or preface even when its heading is not a bare canonical word.
/// [P3] Motivating: Generative Space — introductory analysis remains available to retrieval.
/// [P2] Constraining: Cognitive Sovereignty — front-matter detection stops when substantive prose begins.
/// pre: metadata and a TOC precede a titled preface containing prose before Chapter 1
/// post: metadata/TOC are removed while the preface heading and prose are retained
#[test]
fn unpaged_front_filter_preserves_titled_preface_prose() {
    let preface =
        "This revised preface explains the argument, evidence, and changes made for readers. "
            .repeat(30);
    let body = "The first chapter develops the central analysis. ".repeat(40);
    let document = format!(
        "A Useful Book\nJane Author\nCopyright 2026 Example Press\nAll rights reserved\n\nContents\nPreface .... ix\nChapter 1 .... 1\n\nPreface to the Revised Edition\n{preface}\nChapter 1\n{body}"
    );

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(result.text.starts_with("Preface to the Revised Edition\n"));
    assert!(result.text.contains("This revised preface explains"));
    assert!(result.text.contains("Chapter 1"));
    assert!(!result.text.contains("All rights reserved"));
    assert!(!result.text.contains("Preface .... ix"));
}

/// expect: I never erase an earlier work because a multi-work volume contains a later Contents page.
/// [P3] Motivating: Generative Space — substantive works remain available to retrieval.
/// [P1] Constraining: Human Agency — unsafe front candidates remain visible in source text for review.
/// pre: a candidate front boundary occurs after more than five percent of document words
/// post: no front exclusion occurs and all preceding substantive content remains
#[test]
fn unpaged_front_filter_refuses_late_multiwork_contents() {
    let first_work =
        "The first work contains substantive biological and epistemological analysis. ".repeat(120);
    let second_work = "The second work continues with substantive cognition research. ".repeat(40);
    let document = format!(
        "Copyright 2026 Example Press\nContents\nFirst Work .... 1\n\nChapter 1\n{first_work}\nContents\nSecond Work .... 80\n\nI. Introduction\n{second_work}"
    );

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(result.text.contains("The first work contains"));
    assert!(result.text.contains("The second work continues"));
    assert!(result.exclusions.is_empty());
}

/// expect: I keep substantive prose that merely discusses bibliographies or indices.
/// [P3] Motivating: Generative Space — content survives unless it crosses an explicit bounded section gate.
/// [P2] Constraining: Cognitive Sovereignty — keyword mentions cannot silently erase a document.
/// pre: a long form-feed-free document contains bibliography/index words only inside prose
/// post: the complete document is retained and no exclusion is reported
#[test]
fn unpaged_prose_mentions_do_not_trigger_section_removal() {
    let document = "The author discusses how a bibliography supports inquiry and how an index helps readers navigate evidence. ".repeat(100);

    let result = filter_boilerplate_pages_with_report(&document);

    assert_eq!(result.text, document.trim());
    assert!(result.exclusions.is_empty());
}

/// expect: I remove a trailing index only when its entries prove that the heading is structural.
/// [P3] Motivating: Generative Space — navigation entries do not become retrieval passages.
/// [P2] Constraining: Cognitive Sovereignty — an ordinary section named Index remains content.
/// pre: an Index heading occurs in the final third of a form-feed-free document
/// post: structured index entries are removed while prose under the same heading is retained
#[test]
fn unpaged_index_requires_index_entry_structure() {
    let body = "Substantive chapter evidence remains available. ".repeat(120);
    let structured = format!(
        "Chapter 1\n{body}\nIndex\nalpha, 1, 2\nbeta, 3, 4\ngamma, 5, 6\ndelta, 7, 8\nepsilon, 9, 10"
    );
    let narrative = format!(
        "Chapter 1\n{body}\nIndex\nThis section explains how an index supports navigation without presenting index entries."
    );

    let filtered = filter_boilerplate_pages_with_report(&structured);
    assert!(!filtered.text.contains("alpha, 1, 2"));
    assert_eq!(filtered.exclusions.len(), 1);
    assert_eq!(filtered.exclusions[0].reason, "index");

    let retained = filter_boilerplate_pages_with_report(&narrative);
    assert!(retained.text.contains("This section explains"));
    assert!(retained.exclusions.is_empty());
}

/// expect: I keep chapters after chapter-level reference lists and remove only the terminal references section.
/// [P3] Motivating: Generative Space — later chapters remain available for retrieval.
/// [P2] Constraining: Cognitive Sovereignty — repeated section names cannot erase subsequent content.
/// pre: multiple citation-like References headings occur after two-thirds of document words
/// post: filtering starts at the final References heading and retains intervening chapters
#[test]
fn unpaged_repeated_references_use_the_terminal_boundary() {
    let body = "Substantive systems analysis remains available to readers. ".repeat(180);
    let later_body = "This later chapter must remain in the corpus. ".repeat(60);
    let document = format!(
        "Chapter 1\n{body}\nReferences\nAckoff, R. (1981). Creating the Corporate Future.\nBeer, S. (1972). Brain of the Firm.\nChapter 9\n{later_body}\nReferences\nSmith, A. (2024). Final Source.\nJones, B. (2025). Final Evidence."
    );

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(result.text.contains("Chapter 9"));
    assert!(result.text.contains("This later chapter"));
    assert!(!result.text.contains("Final Source"));
    assert_eq!(result.exclusions.len(), 1);
    assert_eq!(result.exclusions[0].reason, "references");
}

/// expect: I do not treat a table field named references as a terminal bibliography.
/// [P3] Motivating: Generative Space — substantive content survives until a real citation section begins.
/// [P2] Constraining: Cognitive Sovereignty — exact headings still require structural evidence.
/// pre: a late false References heading precedes prose and a genuine citation-like Bibliography
/// post: prose after the false heading remains and filtering starts at the genuine bibliography
#[test]
fn unpaged_reference_heading_requires_citation_structure() {
    let body = "Substantive ontology discussion establishes the document context. ".repeat(170);
    let later_body = "This material follows a table field and remains substantive. ".repeat(50);
    let document = format!(
        "Chapter 1\n{body}\nTerm\nReferences\nDatabase cross references identify related objects in other databases.\n{later_body}\nBibliography\nSmith, A. (2024). Ontology Source.\nJones, B. (2025). Knowledge Graph Evidence."
    );

    let result = filter_boilerplate_pages_with_report(&document);

    assert!(result.text.contains("Database cross references"));
    assert!(result.text.contains("This material follows"));
    assert!(!result.text.contains("Ontology Source"));
    assert_eq!(result.exclusions.len(), 1);
    assert_eq!(result.exclusions[0].reason, "bibliography");
}

/// Pins S206-F01: `strip_gutenberg_headers` must search for `*** END OF` only
/// after `start` so earlier or same-line occurrences never panic on an
/// inverted slice, and multi-byte UTF-8 around markers remains intact.
#[test]
fn strip_gutenberg_headers_handles_inverted_and_multibyte_markers_without_panic() {
    let same_line = "*** START OF EBOOK *** END OF EBOOK\nBody — 漢字 🚀";
    assert_eq!(strip_gutenberg_headers(same_line), "Body — 漢字 🚀");

    let pre_start_mention = "Preface quoting *** END OF an era — 序文\n\
        *** START OF THE PROJECT GUTENBERG EBOOK TEST ***\n\
        Substantive chapter — 日本語テキスト 🚀.\n\
        *** END OF THE PROJECT GUTENBERG EBOOK TEST ***\n\
        Trailing license boilerplate";
    assert_eq!(
        strip_gutenberg_headers(pre_start_mention),
        "Substantive chapter — 日本語テキスト 🚀."
    );
}

/// Pins S206-F02: whitespace-free multi-byte UTF-8 spans (CJK, emoji,
/// typographic dashes) are sub-split on valid UTF-8 `char` boundaries within
/// the chunk character ceiling, and CJK/typographic sentence boundaries are
/// honored without panicking.
#[test]
fn multibyte_utf8_unbroken_cjk_emoji_and_dashes_bound_chunk_size_on_char_boundaries()
-> anyhow::Result<()> {
    let cjk = "漢字".repeat(20_000); // 40,000 chars, 120 KB, zero whitespace
    let chunks = chunk_tuples(&cjk, "cjk", 10, 50, ".!?", 5)?;
    assert!(
        chunks.len() > 20,
        "120 KB unbroken CJK span must split into bounded chunks, got {} chunk(s)",
        chunks.len()
    );
    for (entity_ref, text) in &chunks {
        let char_count = text.chars().count();
        assert!(
            char_count <= 50 * 32 + 64,
            "{entity_ref} exceeded character ceiling: {char_count} chars"
        );
    }
    // Zero-overlap reconstruction preserves every CJK scalar without corruption.
    let zero_overlap = chunk_tuples(&cjk, "cjk0", 10, 50, ".!?", 0)?;
    let reconstructed: String = zero_overlap
        .iter()
        .flat_map(|(_, chunk)| chunk.split_whitespace())
        .collect();
    assert_eq!(reconstructed, cjk);

    // Multi-byte emoji + typographic em-dashes + CJK/curly-quote sentence boundaries.
    let mixed = "「第一の文—検証🚀完了。」 「第二の文！絵文字🧪テスト—継続？」 “Third—sentence!” Fourth—tail.";
    let mixed_chunks = chunk_tuples(mixed, "mix", 1, 2, ".!?", 1)?;
    assert!(mixed_chunks.len() >= 3);
    assert_eq!(
        mixed_chunks[0].1,
        "「第一の文—検証🚀完了。」 「第二の文！絵文字🧪テスト—継続？」"
    );
    Ok(())
}

/// Pins S206-F02: inline `data:` Markdown images are stripped during boilerplate
/// filtering rather than retained as 200 KB single-token embedding payloads.
#[test]
fn filter_strips_inline_data_uri_markdown_images() {
    let prose = "Substantive engineering explanation surrounds the diagram. ".repeat(20);
    let inline_image = format!("![diagram](data:image/png;base64,{})", "A".repeat(200_000));
    let doc = format!("{prose} {inline_image} {prose}");
    let filtered = filter_boilerplate_pages_with_report(&doc);
    assert!(!filtered.text.contains("data:image/png;base64"));
    assert!(
        filtered
            .text
            .contains("Substantive engineering explanation")
    );
    assert!(
        filtered
            .exclusions
            .iter()
            .any(|ex| ex.reason == "inline_data_image"),
        "expected inline_data_image exclusion: {:?}",
        filtered.exclusions
    );
}

#[test]
fn source_span_reexport_preserves_memory_path() {
    let span = hkask_types::corpus::SourceSpan {
        start_word: 0,
        end_word: 2,
        start_byte: 0,
        end_byte: 11,
    };
    let chunk = TextChunk {
        entity_ref: "reexport".into(),
        text: "λ evidence".into(),
        source_span: span,
    };
    assert_eq!(chunk.source_span, span);
    assert!(span.matches_chunk(&chunk.text));
}

#[test]
fn source_spans_reconstruct_normalized_source_with_unicode() -> anyhow::Result<()> {
    let text = format!(
        "The archive is a dataset. λ evidence stays grounded. {}",
        "漢字".repeat(40)
    );
    for max_words in 1..=12 {
        for overlap_words in 0..max_words {
            let config = ChunkConfig::new(1, max_words, overlap_words, ".!?")?;
            let output = chunk_text_with_config(&text, "span", config);
            let normalized = normalize_chunk_words(&text, max_words, ".!?");
            for chunk in output.chunks {
                let span = chunk.source_span;
                assert_eq!(
                    normalized.get(span.start_byte..span.end_byte),
                    Some(chunk.text.as_str())
                );
                assert_eq!(
                    span.end_word.checked_sub(span.start_word),
                    Some(chunk.text.split_whitespace().count())
                );
                assert!(span.matches_chunk(&chunk.text));
            }
        }
    }
    Ok(())
}

/// Pins S206-F02 & cursor-progress invariant: `chunk_windows` guarantees
/// strictly positive forward cursor progress on every iteration even when
/// `overlap_words >= max_words` or when the character budget caps a window
/// below `overlap_words` tokens.
#[test]
fn chunk_windows_guarantees_positive_forward_progress_under_oversized_overlap() -> anyhow::Result<()>
{
    let text = "α0 β1 γ2 δ3 ε4 ζ5 η6 θ7 ι8 κ9";
    for (min_w, max_w, overlap_w) in [(1, 4, 7), (1, 4, 4), (4, 0, 5)] {
        let chunks = chunk_windows(text, "edge", min_w, max_w, ".!?", overlap_w);
        assert!(
            !chunks.is_empty() && chunks.len() <= 10,
            "expected bounded forward progress for ({min_w}, {max_w}, {overlap_w}), got {}",
            chunks.len()
        );
    }

    // Public API: 60-char tokens with max_words=5, overlap_words=4 where character
    // budget caps each window to <4 tokens must still advance strictly forward.
    let long_tokens = (0..12)
        .map(|i| format!("tok{i:02}_{}", "ー".repeat(54)))
        .collect::<Vec<_>>()
        .join(" ");
    let chunks = chunk_tuples(&long_tokens, "long", 1, 5, ".!?", 4)?;
    assert!(chunks.len() >= 3 && chunks.len() <= 12);
    Ok(())
}
