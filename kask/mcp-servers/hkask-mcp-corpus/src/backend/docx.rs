//! DOCX backend — reads `word/document.xml` from a single-pass bounded
//! [`VerifiedZip`] and streams its OOXML body with `quick-xml` into
//! [`DocStructure`] blocks.
//!
//! Headings are detected from paragraph style IDs (`Heading1`–`Heading6`, plus
//! `Title` as level 1). Paragraphs without a heading style become
//! `Block::Paragraph`. Tables (including nested tables, flattened with `\t` /
//! `\n` separators) become `Block::Table`.

use hkask_types::document::{Block, DocStructure, Page};
use quick_xml::Reader;
use quick_xml::events::Event;

use super::archive::{VerifiedZip, attr_val, push_xml_ref};
use super::{BackendError, DocumentBackend};

/// DOCX document backend.
pub(crate) struct DocxBackend;

impl DocumentBackend for DocxBackend {
    fn parse(&self, path: &str) -> Result<DocStructure, BackendError> {
        let mut zip = VerifiedZip::open_path(path, "docx")?;
        let xml = zip.read_entry_utf8("word/document.xml")?;
        let blocks = parse_document_xml(&xml, path)?;

        if blocks.is_empty() {
            return Err(BackendError::Parse {
                format: "docx",
                path: path.to_string(),
                message: "DOCX contained no extractable text".to_string(),
            });
        }

        Ok(DocStructure {
            source_format: "docx".to_string(),
            pages: vec![Page {
                page_number: 1,
                blocks,
            }],
        })
    }
}

struct ActiveParagraph {
    style: Option<String>,
    text: String,
    in_ppr: bool,
    in_text: bool,
}

struct ActiveTable {
    rows: Vec<Vec<String>>,
    current_row: Option<Vec<String>>,
    current_cell: Option<String>,
}

fn parse_document_xml(xml: &str, path: &str) -> Result<Vec<Block>, BackendError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut blocks: Vec<Block> = Vec::new();
    let mut in_body = false;
    let mut fallback_depth: usize = 0;
    let mut table_stack: Vec<ActiveTable> = Vec::new();
    let mut para_stack: Vec<ActiveParagraph> = Vec::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let local = e.local_name();
                if local.as_ref() == b"Fallback" {
                    fallback_depth += 1;
                    continue;
                }
                if fallback_depth > 0 {
                    continue;
                }
                match local.as_ref() {
                    b"body" => in_body = true,
                    b"tbl" if in_body => {
                        table_stack.push(ActiveTable {
                            rows: Vec::new(),
                            current_row: None,
                            current_cell: None,
                        });
                    }
                    b"tr" if in_body => {
                        if let Some(tbl) = table_stack.last_mut() {
                            tbl.current_row = Some(Vec::new());
                        }
                    }
                    b"tc" if in_body => {
                        if let Some(tbl) = table_stack.last_mut() {
                            tbl.current_cell = Some(String::new());
                        }
                    }
                    b"p" if in_body => {
                        para_stack.push(ActiveParagraph {
                            style: None,
                            text: String::new(),
                            in_ppr: false,
                            in_text: false,
                        });
                    }
                    b"pPr" if in_body => {
                        if let Some(p) = para_stack.last_mut() {
                            p.in_ppr = true;
                        }
                    }
                    b"pStyle" if in_body => {
                        if let Some(p) = para_stack.last_mut()
                            && p.in_ppr
                            && let Some(val) = attr_val(e, b"val")
                        {
                            p.style = Some(val);
                        }
                    }
                    b"t" if in_body => {
                        if let Some(p) = para_stack.last_mut() {
                            p.in_text = true;
                        }
                    }
                    b"tab" if in_body => {
                        if let Some(p) = para_stack.last_mut() {
                            p.text.push('\t');
                        }
                    }
                    b"br" | b"cr" if in_body => {
                        if let Some(p) = para_stack.last_mut() {
                            p.text.push('\n');
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) if in_body && fallback_depth == 0 => {
                let local = e.local_name();
                match local.as_ref() {
                    b"pStyle" => {
                        if let Some(p) = para_stack.last_mut()
                            && p.in_ppr
                            && let Some(val) = attr_val(e, b"val")
                        {
                            p.style = Some(val);
                        }
                    }
                    b"tab" => {
                        if let Some(p) = para_stack.last_mut() {
                            p.text.push('\t');
                        }
                    }
                    b"br" | b"cr" => {
                        if let Some(p) = para_stack.last_mut() {
                            p.text.push('\n');
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref e)) if in_body && fallback_depth == 0 => {
                if let Some(p) = para_stack.last_mut()
                    && p.in_text
                    && let Ok(decoded) = e.decode()
                {
                    p.text.push_str(decoded.as_ref());
                }
            }
            Ok(Event::CData(ref e)) if in_body && fallback_depth == 0 => {
                if let Some(p) = para_stack.last_mut()
                    && p.in_text
                    && let Ok(decoded) = std::str::from_utf8(e.as_ref())
                {
                    p.text.push_str(decoded);
                }
            }
            Ok(Event::GeneralRef(ref e)) if in_body && fallback_depth == 0 => {
                if let Some(p) = para_stack.last_mut()
                    && p.in_text
                {
                    push_xml_ref(&mut p.text, e);
                }
            }
            Ok(Event::End(ref e)) => {
                let local = e.local_name();
                if local.as_ref() == b"Fallback" {
                    fallback_depth = fallback_depth.saturating_sub(1);
                    continue;
                }
                if fallback_depth > 0 {
                    continue;
                }
                match local.as_ref() {
                    b"body" => in_body = false,
                    b"t" if in_body => {
                        if let Some(p) = para_stack.last_mut() {
                            p.in_text = false;
                        }
                    }
                    b"pPr" if in_body => {
                        if let Some(p) = para_stack.last_mut() {
                            p.in_ppr = false;
                        }
                    }
                    b"p" if in_body => {
                        if let Some(para) = para_stack.pop() {
                            if let Some(outer) = para_stack.last_mut() {
                                // Nested paragraph (e.g. inside w:txbxContent):
                                // preserve both outer and inner text without
                                // clobbering the outer paragraph.
                                if !para.text.trim().is_empty() {
                                    if !outer.text.is_empty() {
                                        outer.text.push('\n');
                                    }
                                    outer.text.push_str(&para.text);
                                }
                            } else if let Some(tbl) = table_stack.last_mut()
                                && let Some(cell) = tbl.current_cell.as_mut()
                            {
                                if !para.text.trim().is_empty() {
                                    if !cell.is_empty() {
                                        cell.push('\n');
                                    }
                                    cell.push_str(&para.text);
                                }
                            } else if !para.text.trim().is_empty() {
                                if let Some(level) = heading_level_from_style(para.style.as_deref())
                                {
                                    blocks.push(Block::Heading {
                                        level,
                                        text: para.text,
                                    });
                                } else {
                                    blocks.push(Block::Paragraph { text: para.text });
                                }
                            }
                        }
                    }
                    b"tc" if in_body => {
                        if let Some(tbl) = table_stack.last_mut()
                            && let Some(cell) = tbl.current_cell.take()
                            && let Some(row) = tbl.current_row.as_mut()
                        {
                            row.push(cell);
                        }
                    }
                    b"tr" if in_body => {
                        if let Some(tbl) = table_stack.last_mut()
                            && let Some(row) = tbl.current_row.take()
                            && !row.is_empty()
                        {
                            tbl.rows.push(row);
                        }
                    }
                    b"tbl" if in_body => {
                        if let Some(finished) = table_stack.pop() {
                            if let Some(parent) = table_stack.last_mut()
                                && let Some(cell) = parent.current_cell.as_mut()
                            {
                                for row in finished.rows {
                                    if !cell.is_empty() {
                                        cell.push('\n');
                                    }
                                    cell.push_str(&row.join("\t"));
                                }
                            } else if !finished.rows.is_empty() {
                                blocks.push(Block::Table {
                                    rows: finished.rows,
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => {
                return Err(BackendError::Parse {
                    format: "docx",
                    path: path.to_string(),
                    message: format!("malformed DOCX XML: {error}"),
                });
            }
            _ => {}
        }
    }

    Ok(blocks)
}

/// Map a DOCX style ID to a heading level (1–6).
///
/// Matches "Heading1"–"Heading6" (case-insensitive). Also matches "Title" as
/// level 1. Returns `None` for non-heading styles.
fn heading_level_from_style(style: Option<&str>) -> Option<u8> {
    let style = style?;
    let lower = style.to_ascii_lowercase();
    if lower == "title" {
        return Some(1);
    }
    lower
        .strip_prefix("heading")
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|&level| (1..=6).contains(&level))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    const CONTENT_TYPES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;

    const ROOT_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

    const DOC_RELS_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org" TargetMode="External"/>
</Relationships>"#;

    fn write_docx_fixture(body_xml: &str) -> NamedTempFile {
        let document_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    {body_xml}
  </w:body>
</w:document>"#
        );
        let file = NamedTempFile::new().expect("temp docx");
        let mut writer = zip::ZipWriter::new(file.reopen().expect("reopen"));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in [
            ("[Content_Types].xml", CONTENT_TYPES_XML),
            ("_rels/.rels", ROOT_RELS_XML),
            ("word/_rels/document.xml.rels", DOC_RELS_XML),
            ("word/document.xml", document_xml.as_str()),
        ] {
            writer.start_file(name, options).expect("start entry");
            writer.write_all(content.as_bytes()).expect("write entry");
        }
        writer.finish().expect("finish docx zip");
        file
    }

    #[test]
    fn docx_characterization_headings_paragraphs_hyperlinks_and_entities() {
        let body = r#"
          <w:p>
            <w:pPr><w:pStyle w:val="Title"/></w:pPr>
            <w:r><w:t>Document Title</w:t></w:r>
          </w:p>
          <w:p>
            <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
            <w:r><w:t>Section One</w:t></w:r>
          </w:p>
          <w:p>
            <w:pPr><w:pStyle w:val="Heading2"/></w:pPr>
            <w:r><w:t>Sub Two</w:t></w:r>
          </w:p>
          <w:p>
            <w:pPr><w:pStyle w:val="Heading6"/></w:pPr>
            <w:r><w:t>Deep Six</w:t></w:r>
          </w:p>
          <w:p>
            <w:r><w:t>Plain body with R&amp;D &lt;notes&gt;.</w:t></w:r>
          </w:p>
          <w:p>
            <w:hyperlink r:id="rId1">
              <w:r><w:t>Example Link</w:t></w:r>
            </w:hyperlink>
          </w:p>
          <w:p><w:r><w:t>   </w:t></w:r></w:p>
        "#;
        let file = write_docx_fixture(body);
        let doc = DocxBackend
            .parse(file.path().to_str().expect("utf8 path"))
            .expect("valid docx parses");
        assert_eq!(doc.source_format, "docx");
        assert_eq!(doc.pages.len(), 1);
        assert_eq!(doc.pages[0].page_number, 1);
        assert_eq!(
            serde_json::to_value(&doc.pages[0].blocks).expect("json"),
            serde_json::to_value(vec![
                Block::Heading {
                    level: 1,
                    text: "Document Title".to_string(),
                },
                Block::Heading {
                    level: 1,
                    text: "Section One".to_string(),
                },
                Block::Heading {
                    level: 2,
                    text: "Sub Two".to_string(),
                },
                Block::Heading {
                    level: 6,
                    text: "Deep Six".to_string(),
                },
                Block::Paragraph {
                    text: "Plain body with R&D <notes>.".to_string(),
                },
                Block::Paragraph {
                    text: "Example Link".to_string(),
                },
            ])
            .expect("json")
        );
    }

    #[test]
    fn docx_characterization_tables_and_nested_tables() {
        let body = r#"
          <w:tbl>
            <w:tr>
              <w:tc><w:p><w:r><w:t>Key</w:t></w:r></w:p></w:tc>
              <w:tc><w:p><w:r><w:t>Value</w:t></w:r></w:p></w:tc>
            </w:tr>
            <w:tr>
              <w:tc>
                <w:p><w:r><w:t>Line A</w:t></w:r></w:p>
                <w:p><w:r><w:t>Line B</w:t></w:r></w:p>
              </w:tc>
              <w:tc>
                <w:p><w:r><w:t>Outer</w:t></w:r></w:p>
                <w:tbl>
                  <w:tr>
                    <w:tc><w:p><w:r><w:t>N1</w:t></w:r></w:p></w:tc>
                    <w:tc><w:p><w:r><w:t>N2</w:t></w:r></w:p></w:tc>
                  </w:tr>
                </w:tbl>
              </w:tc>
            </w:tr>
          </w:tbl>
        "#;
        let file = write_docx_fixture(body);
        let doc = DocxBackend
            .parse(file.path().to_str().expect("utf8 path"))
            .expect("table docx parses");
        assert_eq!(
            serde_json::to_value(&doc.pages[0].blocks).expect("json"),
            serde_json::to_value(vec![Block::Table {
                rows: vec![
                    vec!["Key".to_string(), "Value".to_string()],
                    vec!["Line A\nLine B".to_string(), "Outer\nN1\tN2".to_string()],
                ],
            }])
            .expect("json")
        );
    }

    #[test]
    fn docx_characterization_empty_and_corrupt_and_zip_bomb_fail_closed() {
        // Empty DOCX (whitespace only) -> BackendError::Parse.
        let empty = write_docx_fixture("<w:p><w:r><w:t>   </w:t></w:r></w:p>");
        let err = DocxBackend
            .parse(empty.path().to_str().expect("utf8 path"))
            .expect_err("empty docx must fail");
        assert!(
            matches!(err, BackendError::Parse { format: "docx", .. }),
            "{err:?}"
        );

        // Corrupt ZIP -> BackendError::Parse.
        let mut corrupt = NamedTempFile::new().expect("temp corrupt");
        corrupt.write_all(b"not a zip file").expect("write");
        let err = DocxBackend
            .parse(corrupt.path().to_str().expect("utf8 path"))
            .expect_err("corrupt zip must fail");
        assert!(
            matches!(err, BackendError::Parse { format: "docx", .. }),
            "{err:?}"
        );

        // ZIP entry-count bomb (>4096 entries) -> budget error before XML parse.
        let bomb = NamedTempFile::new().expect("temp bomb");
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
        let err = DocxBackend
            .parse(bomb.path().to_str().expect("utf8 path"))
            .expect_err("entry-count bomb must fail");
        assert!(
            err.to_string().contains("entry count budget exceeded"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn docx_preserves_outer_paragraph_around_nested_textbox_and_skips_mc_fallback() {
        let body = r#"
          <w:p>
            <w:r><w:t>Before </w:t></w:r>
            <mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
              <mc:Choice Requires="wps">
                <w:r><w:drawing><w:txbxContent><w:p><w:r><w:t>BoxText</w:t></w:r></w:p></w:txbxContent></w:drawing></w:r>
              </mc:Choice>
              <mc:Fallback>
                <w:r><w:pict><w:txbxContent><w:p><w:r><w:t>DuplicateFallback</w:t></w:r></w:p></w:txbxContent></w:pict></w:r>
              </mc:Fallback>
            </mc:AlternateContent>
            <w:r><w:t> After</w:t></w:r>
          </w:p>
        "#;
        let file = write_docx_fixture(body);
        let doc = DocxBackend
            .parse(file.path().to_str().expect("utf8 path"))
            .expect("nested textbox docx parses");
        let text = doc.pages[0].blocks[0].text();
        assert!(text.contains("Before"), "{text:?}");
        assert!(text.contains("BoxText"), "{text:?}");
        assert!(text.contains("After"), "{text:?}");
        assert!(!text.contains("DuplicateFallback"), "{text:?}");
    }
}
