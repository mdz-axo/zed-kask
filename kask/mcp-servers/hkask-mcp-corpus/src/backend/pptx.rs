//! PPTX backend — reads slide order from `ppt/presentation.xml` (`<p:sldIdLst>`)
//! + `ppt/_rels/presentation.xml.rels` (falling back to numerically sorted
//! `ppt/slides/slide{N}.xml` when absent) and resolves speaker notes via
//! `ppt/slides/_rels/{slide}.rels` (falling back to `notesSlide{N}.xml`) from a
//! single-pass bounded [`VerifiedZip`], streaming DrawingML shapes and tables
//! directly into per-slide [`Page`]s in [`DocStructure`].

use std::collections::HashMap;

use hkask_types::document::{Block, DocStructure, Page};
use quick_xml::Reader;
use quick_xml::events::Event;

use super::archive::{VerifiedZip, attr_val, push_xml_ref};
use super::{BackendError, DocumentBackend};

/// PPTX presentation backend.
pub(crate) struct PptxBackend;

impl DocumentBackend for PptxBackend {
    fn parse(&self, path: &str) -> Result<DocStructure, BackendError> {
        let mut zip = VerifiedZip::open_path(path, "pptx")?;

        let slide_entries = resolve_slide_order(&mut zip, path)?;

        let mut pages = Vec::new();
        for (idx, entry_name) in slide_entries.into_iter().enumerate() {
            let page_number = idx + 1;
            let xml = zip.read_entry_utf8(&entry_name)?;
            let mut blocks = parse_slide_xml(&xml, path)?;

            // Append speaker notes when a matching notesSlide exists; surface
            // corrupt/non-UTF-8 notes rather than swallowing them as absent.
            if let Some(notes_name) = resolve_notes_entry(&mut zip, &entry_name, path)?
                && let Some(notes_xml) = zip.read_optional_entry_utf8(&notes_name)?
            {
                let notes_blocks = parse_slide_xml(&notes_xml, path)?;
                blocks.extend(notes_blocks);
            }

            if !blocks.is_empty() {
                pages.push(Page {
                    page_number,
                    blocks,
                });
            }
        }

        if pages.is_empty() {
            return Err(BackendError::Parse {
                format: "pptx",
                path: path.to_string(),
                message: "Presentation contained no extractable text".to_string(),
            });
        }

        Ok(DocStructure {
            source_format: "pptx".to_string(),
            pages,
        })
    }
}

/// Resolve authoritative slide order from `ppt/presentation.xml` +
/// `ppt/_rels/presentation.xml.rels` (ECMA-376 §19.2.1.33), falling back to
/// numerically sorted `ppt/slides/slide{N}.xml` entries when absent.
fn resolve_slide_order(zip: &mut VerifiedZip, path: &str) -> Result<Vec<String>, BackendError> {
    if let Some(pres_xml) = zip.read_optional_entry_utf8("ppt/presentation.xml")?
        && let Some(rels_xml) = zip.read_optional_entry_utf8("ppt/_rels/presentation.xml.rels")?
    {
        let rels = parse_relationships(&rels_xml, path)?;
        let ordered_rids = parse_slide_id_list(&pres_xml, path)?;
        let mut ordered_paths = Vec::with_capacity(ordered_rids.len());
        for rid in ordered_rids {
            if let Some((target, _)) = rels.get(&rid) {
                let normalized = normalize_ooxml_target("ppt", target);
                ordered_paths.push(normalized);
            }
        }
        if !ordered_paths.is_empty() {
            return Ok(ordered_paths);
        }
    }

    let mut fallback: Vec<(usize, String)> = zip
        .entry_names()
        .into_iter()
        .filter_map(|name| parse_slide_number(&name).map(|num| (num, name)))
        .collect();
    fallback.sort_by_key(|(num, _)| *num);
    Ok(fallback.into_iter().map(|(_, name)| name).collect())
}

/// Resolve the speaker-notes entry for a slide via `ppt/slides/_rels/{file}.rels`,
/// falling back to `ppt/notesSlides/notesSlide{N}.xml` when no rels part exists.
fn resolve_notes_entry(
    zip: &mut VerifiedZip,
    slide_entry: &str,
    path: &str,
) -> Result<Option<String>, BackendError> {
    if let Some(file_name) = slide_entry.strip_prefix("ppt/slides/") {
        let rels_path = format!("ppt/slides/_rels/{file_name}.rels");
        if let Some(rels_xml) = zip.read_optional_entry_utf8(&rels_path)? {
            let rels = parse_relationships(&rels_xml, path)?;
            for (target, rel_type) in rels.values() {
                if rel_type.ends_with("/notesSlide") {
                    return Ok(Some(normalize_ooxml_target("ppt/slides", target)));
                }
            }
            return Ok(None);
        }
    }
    Ok(parse_slide_number(slide_entry).map(|num| format!("ppt/notesSlides/notesSlide{num}.xml")))
}

/// Parse an OOXML `.rels` part into `Id -> (Target, Type)`.
fn parse_relationships(
    xml: &str,
    path: &str,
) -> Result<HashMap<String, (String, String)>, BackendError> {
    let mut reader = Reader::from_str(xml);
    let mut rels = HashMap::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e))
                if e.local_name().as_ref() == b"Relationship" =>
            {
                if let (Some(id), Some(target)) = (attr_val(e, b"Id"), attr_val(e, b"Target")) {
                    let rel_type = attr_val(e, b"Type").unwrap_or_default();
                    rels.insert(id, (target, rel_type));
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => {
                return Err(BackendError::Parse {
                    format: "pptx",
                    path: path.to_string(),
                    message: format!("malformed PPTX relationships XML: {error}"),
                });
            }
            _ => {}
        }
    }
    Ok(rels)
}

/// Extract ordered `r:id` values from `<p:sldIdLst><p:sldId r:id="..."/>`.
fn parse_slide_id_list(xml: &str, path: &str) -> Result<Vec<String>, BackendError> {
    let mut reader = Reader::from_str(xml);
    let mut rids = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e))
                if e.local_name().as_ref() == b"sldId" =>
            {
                // `p:sldId` has both `id="256"` and `r:id="rId1"`; match the
                // namespace-qualified relationship id (`r:id`) explicitly.
                for attr in e.attributes().flatten() {
                    let key = attr.key.as_ref();
                    if (key == b"r:id" || key.ends_with(b":id"))
                        && let Ok(val) = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    {
                        rids.push(val.into_owned());
                        break;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => {
                return Err(BackendError::Parse {
                    format: "pptx",
                    path: path.to_string(),
                    message: format!("malformed PPTX presentation.xml: {error}"),
                });
            }
            _ => {}
        }
    }
    Ok(rids)
}

/// Normalize a relative or root-relative OOXML relationship target against
/// `base_dir` (e.g. `base="ppt/slides"`, `target="../notesSlides/notesSlide2.xml"`
/// -> `"ppt/notesSlides/notesSlide2.xml"`).
fn normalize_ooxml_target(base_dir: &str, target: &str) -> String {
    if let Some(stripped) = target.strip_prefix('/') {
        return stripped.to_string();
    }
    let mut segments: Vec<&str> = base_dir.split('/').filter(|s| !s.is_empty()).collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    segments.join("/")
}

/// Extract numeric slide index from `ppt/slides/slide{N}.xml`.
fn parse_slide_number(entry_name: &str) -> Option<usize> {
    let rest = entry_name.strip_prefix("ppt/slides/slide")?;
    let num_str = rest.strip_suffix(".xml")?;
    num_str.parse::<usize>().ok().filter(|&n| n > 0)
}

#[derive(Clone, Copy)]
enum ShapeKind {
    Title,
    Subtitle,
    Body,
}

struct ActiveTable {
    rows: Vec<Vec<String>>,
    current_row: Option<Vec<String>>,
    current_cell: Option<String>,
}

fn parse_slide_xml(xml: &str, path: &str) -> Result<Vec<Block>, BackendError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut blocks: Vec<Block> = Vec::new();
    let mut shape_kind = ShapeKind::Body;
    let mut active_table: Option<ActiveTable> = None;
    let mut current_para: Option<String> = None;
    let mut in_text = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    b"sp" => shape_kind = ShapeKind::Body,
                    b"ph" => {
                        if let Some(ph_type) = attr_val(e, b"type") {
                            shape_kind = match ph_type.as_str() {
                                "title" | "ctrTitle" => ShapeKind::Title,
                                "subTitle" => ShapeKind::Subtitle,
                                _ => ShapeKind::Body,
                            };
                        }
                    }
                    b"tbl" => {
                        active_table = Some(ActiveTable {
                            rows: Vec::new(),
                            current_row: None,
                            current_cell: None,
                        });
                    }
                    b"tr" => {
                        if let Some(tbl) = active_table.as_mut() {
                            tbl.current_row = Some(Vec::new());
                        }
                    }
                    b"tc" => {
                        if let Some(tbl) = active_table.as_mut() {
                            tbl.current_cell = Some(String::new());
                        }
                    }
                    b"p" => {
                        current_para = Some(String::new());
                    }
                    b"t" => {
                        if current_para.is_some() {
                            in_text = true;
                        }
                    }
                    b"br" => {
                        if let Some(p) = current_para.as_mut() {
                            p.push('\n');
                        }
                    }
                    b"tab" => {
                        if let Some(p) = current_para.as_mut() {
                            p.push('\t');
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    b"ph" => {
                        if let Some(ph_type) = attr_val(e, b"type") {
                            shape_kind = match ph_type.as_str() {
                                "title" | "ctrTitle" => ShapeKind::Title,
                                "subTitle" => ShapeKind::Subtitle,
                                _ => ShapeKind::Body,
                            };
                        }
                    }
                    b"br" => {
                        if let Some(p) = current_para.as_mut() {
                            p.push('\n');
                        }
                    }
                    b"tab" => {
                        if let Some(p) = current_para.as_mut() {
                            p.push('\t');
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref e)) => {
                if in_text
                    && let Some(p) = current_para.as_mut()
                    && let Ok(decoded) = e.decode()
                {
                    p.push_str(decoded.as_ref());
                }
            }
            Ok(Event::CData(ref e)) => {
                if in_text
                    && let Some(p) = current_para.as_mut()
                    && let Ok(decoded) = std::str::from_utf8(e.as_ref())
                {
                    p.push_str(decoded);
                }
            }
            Ok(Event::GeneralRef(ref e)) => {
                if in_text && let Some(p) = current_para.as_mut() {
                    push_xml_ref(p, e);
                }
            }
            Ok(Event::End(ref e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    b"t" => in_text = false,
                    b"p" => {
                        if let Some(text) = current_para.take() {
                            if let Some(tbl) = active_table.as_mut()
                                && let Some(cell) = tbl.current_cell.as_mut()
                            {
                                if !text.trim().is_empty() {
                                    if !cell.is_empty() {
                                        cell.push('\n');
                                    }
                                    cell.push_str(text.trim());
                                }
                            } else if !text.trim().is_empty() {
                                let trimmed = text.trim().to_string();
                                match shape_kind {
                                    ShapeKind::Title => blocks.push(Block::Heading {
                                        level: 2,
                                        text: trimmed,
                                    }),
                                    ShapeKind::Subtitle => blocks.push(Block::Heading {
                                        level: 3,
                                        text: trimmed,
                                    }),
                                    ShapeKind::Body => {
                                        blocks.push(Block::Paragraph { text: trimmed });
                                    }
                                }
                            }
                        }
                    }
                    b"tc" => {
                        if let Some(tbl) = active_table.as_mut()
                            && let Some(cell) = tbl.current_cell.take()
                            && let Some(row) = tbl.current_row.as_mut()
                        {
                            row.push(cell);
                        }
                    }
                    b"tr" => {
                        if let Some(tbl) = active_table.as_mut()
                            && let Some(row) = tbl.current_row.take()
                            && !row.is_empty()
                        {
                            tbl.rows.push(row);
                        }
                    }
                    b"tbl" => {
                        if let Some(tbl) = active_table.take()
                            && !tbl.rows.is_empty()
                        {
                            blocks.push(Block::Table { rows: tbl.rows });
                        }
                    }
                    b"sp" => shape_kind = ShapeKind::Body,
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => {
                return Err(BackendError::Parse {
                    format: "pptx",
                    path: path.to_string(),
                    message: format!("malformed PPTX slide XML: {error}"),
                });
            }
            _ => {}
        }
    }

    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn write_pptx_fixture(slides: &[String]) -> NamedTempFile {
        let mut overrides = String::new();
        let mut rels = String::new();
        let mut sld_id_lst = String::new();
        for idx in 1..=slides.len() {
            overrides.push_str(&format!(
                r#"  <Override PartName="/ppt/slides/slide{idx}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#
            ));
            rels.push_str(&format!(
                r#"  <Relationship Id="rId{idx}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{idx}.xml"/>"#
            ));
            sld_id_lst.push_str(&format!(
                r#"    <p:sldId id="{}" r:id="rId{idx}"/>"#,
                255 + idx
            ));
        }
        let content_types = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
{overrides}
</Types>"#
        );
        let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#;
        let presentation_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
{sld_id_lst}
  </p:sldIdLst>
</p:presentation>"#
        );
        let pres_rels = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
{rels}
</Relationships>"#
        );

        let file = NamedTempFile::new().expect("temp pptx");
        let mut writer = zip::ZipWriter::new(file.reopen().expect("reopen"));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in [
            ("[Content_Types].xml", content_types.as_str()),
            ("_rels/.rels", root_rels),
            ("ppt/presentation.xml", presentation_xml.as_str()),
            ("ppt/_rels/presentation.xml.rels", pres_rels.as_str()),
        ] {
            writer.start_file(name, options).expect("start");
            writer.write_all(content.as_bytes()).expect("write");
        }
        // Write slide entries in reverse order inside the ZIP to prove the
        // parser sorts slides numerically rather than trusting ZIP entry order
        // or lexicographical order (slide1, slide10, slide2).
        for (idx, body) in slides.iter().enumerate().rev() {
            let slide_num = idx + 1;
            let slide_xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld>
    <p:spTree>
      {body}
    </p:spTree>
  </p:cSld>
</p:sld>"#
            );
            writer
                .start_file(format!("ppt/slides/slide{slide_num}.xml"), options)
                .expect("start slide");
            writer.write_all(slide_xml.as_bytes()).expect("write slide");
        }
        writer.finish().expect("finish pptx zip");
        file
    }

    fn text_shape(title: &str, body_lines: &[&str]) -> String {
        let mut paras = String::new();
        for line in body_lines {
            paras.push_str(&format!("<a:p><a:r><a:t>{line}</a:t></a:r></a:p>"));
        }
        format!(
            r#"<p:sp>
  <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
  <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody>
</p:sp>
<p:sp>
  <p:nvSpPr><p:cNvPr id="3" name="Content"/><p:cNvSpPr/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
  <p:txBody><a:bodyPr/><a:lstStyle/>{paras}</p:txBody>
</p:sp>"#
        )
    }

    fn flatten_text(doc: &DocStructure) -> String {
        let mut out = String::new();
        for page in &doc.pages {
            for block in &page.blocks {
                out.push_str(&block.text());
                out.push('\n');
            }
        }
        out
    }

    #[test]
    fn pptx_characterization_numeric_slide_order_and_per_slide_pages() {
        let slides: Vec<String> = (1..=10)
            .map(|n| text_shape(&format!("SlideMarker{n:02}"), &[&format!("BodyLine{n:02}")]))
            .collect();
        let file = write_pptx_fixture(&slides);
        let doc = PptxBackend
            .parse(file.path().to_str().expect("utf8 path"))
            .expect("10-slide pptx parses");
        assert_eq!(doc.source_format, "pptx");
        assert_eq!(doc.pages.len(), 10);
        for (idx, page) in doc.pages.iter().enumerate() {
            assert_eq!(page.page_number, idx + 1);
        }
        let full = flatten_text(&doc);
        let mut prev_pos = 0usize;
        for n in 1..=10 {
            let marker = format!("SlideMarker{n:02}");
            let pos = full
                .find(&marker)
                .unwrap_or_else(|| panic!("missing {marker} in:\n{full}"));
            assert!(
                pos >= prev_pos,
                "slide {n} appeared out of numeric order (pos {pos} < prev {prev_pos}) in:\n{full}"
            );
            prev_pos = pos;
        }
    }

    #[test]
    fn pptx_characterization_title_body_entities_and_tables() {
        let slide = format!(
            r#"{}
<p:graphicFrame>
  <a:graphic>
    <a:graphicData>
      <a:tbl>
        <a:tr>
          <a:tc><a:txBody><a:p><a:r><a:t>Metric</a:t></a:r></a:p></a:txBody></a:tc>
          <a:tc><a:txBody><a:p><a:r><a:t>Score</a:t></a:r></a:p></a:txBody></a:tc>
        </a:tr>
        <a:tr>
          <a:tc><a:txBody><a:p><a:r><a:t>Latency</a:t></a:r></a:p></a:txBody></a:tc>
          <a:tc><a:txBody><a:p><a:r><a:t>12ms</a:t></a:r></a:p></a:txBody></a:tc>
        </a:tr>
      </a:tbl>
    </a:graphicData>
  </a:graphic>
</p:graphicFrame>"#,
            text_shape("Quarterly Review", &["Alpha bullet", "Beta &amp; Gamma"])
        );
        let file = write_pptx_fixture(&[slide]);
        let doc = PptxBackend
            .parse(file.path().to_str().expect("utf8 path"))
            .expect("table slide parses");
        let full = flatten_text(&doc);
        for expected in [
            "Quarterly Review",
            "Alpha bullet",
            "Beta & Gamma",
            "Metric",
            "Score",
            "Latency",
            "12ms",
        ] {
            assert!(full.contains(expected), "missing {expected:?} in:\n{full}");
        }
    }

    #[test]
    fn pptx_characterization_empty_corrupt_and_zip_bomb_fail_closed() {
        // Zero-slide and empty-slide presentations -> BackendError::Parse.
        for empty in [
            write_pptx_fixture(&[]),
            write_pptx_fixture(&[String::new()]),
        ] {
            let err = PptxBackend
                .parse(empty.path().to_str().expect("utf8 path"))
                .expect_err("empty pptx must fail");
            assert!(
                matches!(err, BackendError::Parse { format: "pptx", .. }),
                "{err:?}"
            );
        }

        // Corrupt ZIP -> BackendError::Parse.
        let mut corrupt = NamedTempFile::new().expect("temp corrupt");
        corrupt.write_all(b"not a zip").expect("write");
        let err = PptxBackend
            .parse(corrupt.path().to_str().expect("utf8 path"))
            .expect_err("corrupt pptx must fail");
        assert!(
            matches!(err, BackendError::Parse { format: "pptx", .. }),
            "{err:?}"
        );

        // ZIP entry-count bomb (>4096 entries) -> budget error.
        let bomb = super::super::archive::write_entry_count_bomb();
        let err = PptxBackend
            .parse(bomb.path().to_str().expect("utf8 path"))
            .expect_err("entry-count bomb must fail");
        assert!(
            err.to_string().contains("entry count budget exceeded"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn pptx_surfaces_corrupt_notes_slide_instead_of_swallowing() {
        let file = NamedTempFile::new().expect("temp pptx");
        {
            let mut writer = zip::ZipWriter::new(file.reopen().expect("reopen"));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            let slide_xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>{}</p:spTree></p:cSld>
</p:sld>"#,
                text_shape("Slide One", &["Body"])
            );
            writer
                .start_file("ppt/slides/slide1.xml", options)
                .expect("start slide");
            writer.write_all(slide_xml.as_bytes()).expect("write slide");
            writer
                .start_file("ppt/notesSlides/notesSlide1.xml", options)
                .expect("start corrupt notes");
            writer
                .write_all(&[0xFF, 0xFE, 0x80])
                .expect("write invalid utf8");
            writer.finish().expect("finish");
        }
        let err = PptxBackend
            .parse(file.path().to_str().expect("utf8 path"))
            .expect_err("corrupt notesSlide must fail closed");
        assert!(
            matches!(err, BackendError::Parse { format: "pptx", .. }),
            "{err:?}"
        );
    }

    #[test]
    fn pptx_honors_presentation_xml_reordered_slide_order_and_notes_rels() {
        let file = NamedTempFile::new().expect("temp reordered pptx");
        {
            let mut writer = zip::ZipWriter::new(file.reopen().expect("reopen"));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            // Authoritative presentation order is [slide3, slide1, slide2].
            let presentation_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
    <p:sldId id="258" r:id="rId3"/>
    <p:sldId id="256" r:id="rId1"/>
    <p:sldId id="257" r:id="rId2"/>
  </p:sldIdLst>
</p:presentation>"#;
            let pres_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide3.xml"/>
</Relationships>"#;
            let slide3_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide9.xml"/>
</Relationships>"#;
            let notes9_xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
         xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>{}</p:spTree></p:cSld>
</p:notes>"#,
                text_shape("SpeakerNoteForFirst", &[])
            );

            for (name, content) in [
                ("ppt/presentation.xml", presentation_xml),
                ("ppt/_rels/presentation.xml.rels", pres_rels),
                ("ppt/slides/_rels/slide3.xml.rels", slide3_rels),
                ("ppt/notesSlides/notesSlide9.xml", notes9_xml.as_str()),
            ] {
                writer.start_file(name, options).expect("start");
                writer.write_all(content.as_bytes()).expect("write");
            }
            for (num, label) in [(1, "SecondInDeck"), (2, "ThirdInDeck"), (3, "FirstInDeck")] {
                let xml = format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>{}</p:spTree></p:cSld>
</p:sld>"#,
                    text_shape(label, &[])
                );
                writer
                    .start_file(format!("ppt/slides/slide{num}.xml"), options)
                    .expect("start slide");
                writer.write_all(xml.as_bytes()).expect("write slide");
            }
            writer.finish().expect("finish");
        }

        let doc = PptxBackend
            .parse(file.path().to_str().expect("utf8 path"))
            .expect("reordered pptx parses");
        assert_eq!(doc.pages.len(), 3);
        assert!(doc.pages[0].blocks[0].text().contains("FirstInDeck"));
        assert!(
            doc.pages[0]
                .blocks
                .iter()
                .any(|b| b.text().contains("SpeakerNoteForFirst")),
            "notesSlide9 linked via slide3.xml.rels must attach to page 1"
        );
        assert!(doc.pages[1].blocks[0].text().contains("SecondInDeck"));
        assert!(doc.pages[2].blocks[0].text().contains("ThirdInDeck"));
    }
}
