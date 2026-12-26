//! DOCX backend — uses `docx-rs` to read the document and traverse its
//! `Document → DocumentChild` tree into `DocStructure` blocks.
//!
//! Headings are detected from paragraph style IDs (`Heading1`–`Heading6`).
//! Paragraphs without a heading style become `Block::Paragraph`. Tables become
//! `Block::Table` with cell text extracted via `Paragraph::raw_text()`.

use super::{BackendError, DocumentBackend};
use docx_rs::{
    DocumentChild, Paragraph, ParagraphProperty, RunChild, TableCellContent, TableChild,
    TableRowChild, read_docx,
};
use hkask_types::document::{Block, DocStructure, Page};

/// DOCX document backend.
pub(crate) struct DocxBackend;

impl DocumentBackend for DocxBackend {
    fn parse(&self, path: &str) -> Result<DocStructure, BackendError> {
        let bytes = super::archive::read_compressed(path)?;
        super::archive::preflight_bytes(&bytes, path, "docx")?;
        let docx = read_docx(&bytes).map_err(|e| BackendError::Parse {
            format: "docx",
            path: path.to_string(),
            message: e.to_string(),
        })?;

        let blocks = traverse_document(&docx.document.children);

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

/// Traverse `DocumentChild` nodes, producing `Block`s in document order.
fn traverse_document(children: &[DocumentChild]) -> Vec<Block> {
    let mut blocks = Vec::new();
    for child in children {
        match child {
            DocumentChild::Paragraph(para) => {
                if let Some(block) = paragraph_to_block(para) {
                    blocks.push(block);
                }
            }
            DocumentChild::Table(table) => {
                let rows = table_to_rows(table.rows.as_slice());
                if !rows.is_empty() {
                    blocks.push(Block::Table { rows });
                }
            }
            // Bookmark/Comment/Section/TOC/StructuredDataTag — no text content
            _ => {}
        }
    }
    blocks
}

/// Convert a DOCX paragraph to a `Block`.
///
/// Returns `None` for empty paragraphs (no text). Heading detection uses the
/// paragraph's style ID — DOCX headings have style IDs like "Heading1",
/// "Heading2", etc. (case-insensitive match).
fn paragraph_to_block(para: &Paragraph) -> Option<Block> {
    let text = paragraph_text(para);
    if text.trim().is_empty() {
        return None;
    }
    let style = paragraph_style_id(&para.property);
    if let Some(level) = heading_level_from_style(style) {
        Some(Block::Heading { level, text })
    } else {
        Some(Block::Paragraph { text })
    }
}

/// Extract text from a paragraph by traversing its runs.
///
/// Uses `raw_text()` when available (concatenates all run text). For
/// paragraphs with hyperlinks (which `raw_text` may skip), we also traverse
/// `ParagraphChild` manually as a fallback.
fn paragraph_text(para: &Paragraph) -> String {
    // `raw_text()` handles the common case (runs with text).
    let raw = para.raw_text();
    if !raw.is_empty() {
        return raw;
    }
    // Fallback: traverse children manually for hyperlinks and other non-run text.
    let mut text = String::new();
    for child in &para.children {
        match child {
            docx_rs::ParagraphChild::Run(run) => {
                for rc in &run.children {
                    if let RunChild::Text(t) = rc {
                        text.push_str(&t.text);
                    }
                }
            }
            docx_rs::ParagraphChild::Hyperlink(hyper) => {
                for pc in &hyper.children {
                    if let docx_rs::ParagraphChild::Run(run) = pc {
                        for rc in &run.children {
                            if let RunChild::Text(t) = rc {
                                text.push_str(&t.text);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    text
}

/// Extract the style ID from a `ParagraphProperty`.
///
/// `ParagraphProperty` has a `style: Option<ParagraphStyle>` field;
/// `ParagraphStyle` has a `val: String` field.
fn paragraph_style_id(prop: &ParagraphProperty) -> Option<&str> {
    prop.style.as_ref().map(|s| s.val.as_str())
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
}

/// Convert a table's `TableChild` rows into `Vec<Vec<String>>`.
fn table_to_rows(rows: &[TableChild]) -> Vec<Vec<String>> {
    rows.iter()
        .filter_map(|child| match child {
            TableChild::TableRow(row) => {
                let cells: Vec<String> = row
                    .cells
                    .iter()
                    .map(|rc| match rc {
                        TableRowChild::TableCell(cell) => table_cell_text(cell),
                    })
                    .collect();
                if cells.is_empty() { None } else { Some(cells) }
            }
        })
        .collect()
}

/// Extract text from a table cell by concatenating all paragraph text.
fn table_cell_text(cell: &docx_rs::TableCell) -> String {
    let mut text = String::new();
    for content in &cell.children {
        match content {
            TableCellContent::Paragraph(para) => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&paragraph_text(para));
            }
            TableCellContent::Table(inner) => {
                // Nested table — flatten with a separator
                let inner_rows = table_to_rows(inner.rows.as_slice());
                for row in inner_rows {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&row.join("\t"));
                }
            }
            _ => {}
        }
    }
    text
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
}
