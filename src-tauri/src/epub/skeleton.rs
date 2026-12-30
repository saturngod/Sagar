//! Minimal EPUB 3 package for books written in Sagar.
//!
//! An original (authored) book has no imported source file. Its project still
//! needs an EPUB snapshot so the reader, editor and export pipeline work the
//! same way as for translations. This module generates that snapshot: an
//! OCF container, a package document, a navigation document, one stylesheet
//! and one empty XHTML resource per chapter. Chapter text lives in the
//! project database and is spliced into these resources at export.
//!
//! A translation whose original the user enters uses the same package, with
//! that original text and its images inside, so it reads like an imported book.

use std::io::Write;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::AppError;

use super::export::MIMETYPE;

/// Folder holding the package document and its resources.
pub const PACKAGE_DIR: &str = "OEBPS";

pub struct SkeletonChapter {
    /// Manifest item id; must be a valid XML ID.
    pub manifest_id: String,
    /// ZIP-root path, e.g. `OEBPS/text/<id>.xhtml`.
    pub resource_href: String,
    pub title: String,
    /// Checked XHTML for the chapter body; empty for books written in Sagar.
    pub body: String,
}

/// An image used by a chapter body.
pub struct SkeletonImage {
    /// ZIP-root path.
    pub href: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
}

pub struct SkeletonBook {
    /// Stable identifier (`urn:uuid:…` value without prefix).
    pub identifier: String,
    pub title: String,
    pub author: Option<String>,
    pub language: String,
    pub chapters: Vec<SkeletonChapter>,
    /// Images with distinct paths.
    pub images: Vec<SkeletonImage>,
}

/// Manifest id and ZIP-root path for a chapter row id. Chapter ids are UUIDs,
/// which can start with a digit, so the manifest id gets a prefix.
pub fn chapter_paths(chapter_id: &str) -> (String, String) {
    (
        format!("ch-{chapter_id}"),
        format!("{PACKAGE_DIR}/text/{chapter_id}.xhtml"),
    )
}

/// Builds the EPUB bytes. `mimetype` is written first and uncompressed.
pub fn build(book: &SkeletonBook) -> Result<Vec<u8>, AppError> {
    let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let fail = |_| AppError::new("create_failed", "The book file could not be created.");

    writer.start_file("mimetype", stored).map_err(fail)?;
    writer.write_all(MIMETYPE.as_bytes())?;

    let mut entries: Vec<(String, String)> = vec![
        ("META-INF/container.xml".into(), container_xml()),
        (format!("{PACKAGE_DIR}/content.opf"), package_document(book)),
        (format!("{PACKAGE_DIR}/nav.xhtml"), nav_document(book)),
        (format!("{PACKAGE_DIR}/styles/book.css"), STYLESHEET.into()),
    ];
    for chapter in &book.chapters {
        entries.push((
            chapter.resource_href.clone(),
            chapter_document(&chapter.title, &book.language, &chapter.body),
        ));
    }
    for (name, contents) in entries {
        writer.start_file(name.as_str(), deflated).map_err(fail)?;
        writer.write_all(contents.as_bytes())?;
    }
    for image in &book.images {
        writer
            .start_file(image.href.as_str(), stored)
            .map_err(fail)?;
        writer.write_all(&image.bytes)?;
    }
    let cursor = writer.finish().map_err(fail)?;
    Ok(cursor.into_inner())
}

const STYLESHEET: &str = "body { margin: 0 5%; line-height: 1.6; }
h1, h2, h3 { line-height: 1.3; page-break-after: avoid; }
p { margin: 0 0 0.8em; }
img { max-width: 100%; height: auto; }
blockquote { margin: 1em 2em; }
";

fn container_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="{PACKAGE_DIR}/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#
    )
}

fn package_document(book: &SkeletonBook) -> String {
    let modified = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let creator = book
        .author
        .as_deref()
        .map(str::trim)
        .filter(|author| !author.is_empty())
        .map(|author| format!("\n    <dc:creator>{}</dc:creator>", escape(author)))
        .unwrap_or_default();
    let mut manifest = String::from(
        "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n    <item id=\"css\" href=\"styles/book.css\" media-type=\"text/css\"/>\n",
    );
    let mut spine = String::new();
    for chapter in &book.chapters {
        manifest.push_str(&format!(
            "    <item id=\"{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n",
            escape(&chapter.manifest_id),
            escape(package_relative(&chapter.resource_href)),
        ));
        spine.push_str(&format!(
            "    <itemref idref=\"{}\"/>\n",
            escape(&chapter.manifest_id)
        ));
    }
    for (index, image) in book.images.iter().enumerate() {
        manifest.push_str(&format!(
            "    <item id=\"image-{index}\" href=\"{}\" media-type=\"{}\"/>\n",
            escape(package_relative(&image.href)),
            escape(&image.media_type),
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" xml:lang="{lang}">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="book-id">urn:uuid:{id}</dc:identifier>
    <dc:title>{title}</dc:title>
    <dc:language>{lang}</dc:language>{creator}
    <meta property="dcterms:modified">{modified}</meta>
  </metadata>
  <manifest>
{manifest}  </manifest>
  <spine>
{spine}  </spine>
</package>
"#,
        lang = escape(&book.language),
        id = escape(&book.identifier),
        title = escape(&book.title),
    )
}

fn nav_document(book: &SkeletonBook) -> String {
    let mut items = String::new();
    for chapter in &book.chapters {
        items.push_str(&format!(
            "      <li><a href=\"{}\">{}</a></li>\n",
            escape(package_relative(&chapter.resource_href)),
            escape(&chapter.title),
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{lang}" xml:lang="{lang}">
<head>
  <title>{title}</title>
</head>
<body>
  <nav epub:type="toc" id="toc">
    <h1>{title}</h1>
    <ol>
{items}    </ol>
  </nav>
</body>
</html>
"#,
        lang = escape(&book.language),
        title = escape(&book.title),
    )
}

/// `body` must already be checked XHTML (see `epub::source`).
pub(super) fn chapter_document(title: &str, language: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{lang}" xml:lang="{lang}">
<head>
  <title>{title}</title>
  <link rel="stylesheet" type="text/css" href="../styles/book.css"/>
</head>
<body>
{body}</body>
</html>
"#,
        lang = escape(language),
        title = escape(title),
    )
}

/// Chapter paths are stored ZIP-root relative; the OPF and nav sit in
/// [`PACKAGE_DIR`], so their hrefs drop that prefix.
fn package_relative(resource_href: &str) -> &str {
    resource_href
        .strip_prefix(PACKAGE_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(resource_href)
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Control characters other than tab/newline are not valid XML.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SkeletonBook {
        let (manifest_id, resource_href) = chapter_paths("0a1b");
        SkeletonBook {
            identifier: "1234".into(),
            title: "ပုံပြင် & Tales <1>".into(),
            author: Some("Ma Ma".into()),
            language: "my".into(),
            chapters: vec![SkeletonChapter {
                manifest_id,
                resource_href,
                title: "အခန်း ၁".into(),
                body: String::new(),
            }],
            images: Vec::new(),
        }
    }

    #[test]
    fn skeleton_is_a_readable_epub_in_spine_order() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("book.epub");
        std::fs::write(&path, build(&sample()).expect("build")).expect("write");
        let parsed = crate::epub::inspect(&path).expect("inspect");
        assert_eq!(parsed.metadata.title.as_deref(), Some("ပုံပြင် & Tales <1>"));
        assert_eq!(parsed.metadata.author.as_deref(), Some("Ma Ma"));
        assert_eq!(parsed.chapters.len(), 1);
        assert_eq!(parsed.chapters[0].resource_href, "OEBPS/text/0a1b.xhtml");
        assert_eq!(parsed.chapters[0].title, "အခန်း ၁");
        crate::epub::export::validate_output(&path).expect("valid output");
    }

    #[test]
    fn mimetype_is_first_and_stored() {
        let bytes = build(&sample()).expect("build");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
        let first = archive.by_index(0).expect("first");
        assert_eq!(first.name().expect("name"), "mimetype");
        assert_eq!(first.compression(), CompressionMethod::Stored);
    }
}
