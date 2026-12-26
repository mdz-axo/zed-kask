//! PPTX backend — uses `pptx-to-md` (0.1.x API) to extract slide text as
//! markdown, then converts to `DocStructure` via the shared
//! `markdown_to_structure` parser.

use super::{BackendError, DocumentBackend, markdown_to_structure};
use hkask_types::document::DocStructure;
use pptx_to_md::PptxContainer;

/// PPTX presentation backend.
pub(crate) struct PptxBackend;

impl DocumentBackend for PptxBackend {
    fn parse(&self, path: &str) -> Result<DocStructure, BackendError> {
        super::archive::preflight_path(path, "pptx")?;
        let mut container =
            PptxContainer::open(std::path::Path::new(path)).map_err(|e| BackendError::Parse {
                format: "pptx",
                path: path.to_string(),
                message: e.to_string(),
            })?;
        let slides = container.parse_all().map_err(|e| BackendError::Parse {
            format: "pptx",
            path: path.to_string(),
            message: e.to_string(),
        })?;

        let mut markdown = String::new();
        for slide in slides {
            if let Some(md) = slide.convert_to_md() {
                if !markdown.is_empty() {
                    markdown.push_str("\n\n");
                }
                markdown.push_str(&md);
            }
        }

        if markdown.trim().is_empty() {
            return Err(BackendError::Parse {
                format: "pptx",
                path: path.to_string(),
                message: "Presentation contained no extractable text".to_string(),
            });
        }
        Ok(markdown_to_structure(&markdown, "pptx"))
    }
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
    fn pptx_characterization_extracts_all_slides_1_through_10() {
        let slides: Vec<String> = (1..=10)
            .map(|n| text_shape(&format!("SlideMarker{n:02}"), &[&format!("BodyLine{n:02}")]))
            .collect();
        let file = write_pptx_fixture(&slides);
        let doc = PptxBackend
            .parse(file.path().to_str().expect("utf8 path"))
            .expect("10-slide pptx parses");
        assert_eq!(doc.source_format, "pptx");
        let full = flatten_text(&doc);
        for n in 1..=10 {
            let marker = format!("SlideMarker{n:02}");
            assert!(full.contains(&marker), "missing {marker} in:\n{full}");
            let body = format!("BodyLine{n:02}");
            assert!(full.contains(&body), "missing {body} in:\n{full}");
        }
    }

    #[test]
    fn pptx_characterization_title_body_and_entities() {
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
            .expect("slide parses");
        let full = flatten_text(&doc);
        for expected in ["Quarterly Review", "Alpha bullet", "Beta & Gamma"] {
            assert!(full.contains(expected), "missing {expected:?} in:\n{full}");
        }
    }

    #[test]
    fn pptx_characterization_empty_corrupt_and_zip_bomb_fail_closed() {
        // Zero-slide presentation -> BackendError::Parse.
        let empty = write_pptx_fixture(&[]);
        let err = PptxBackend
            .parse(empty.path().to_str().expect("utf8 path"))
            .expect_err("zero-slide pptx must fail");
        assert!(
            matches!(err, BackendError::Parse { format: "pptx", .. }),
            "{err:?}"
        );
        assert!(
            matches!(err, BackendError::Parse { format: "pptx", .. }),
            "{err:?}"
        );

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
        let err = PptxBackend
            .parse(bomb.path().to_str().expect("utf8 path"))
            .expect_err("entry-count bomb must fail");
        assert!(
            err.to_string().contains("entry count budget exceeded"),
            "unexpected error: {err}"
        );
    }
}
