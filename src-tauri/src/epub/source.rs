//! Original text the user enters for a custom translation: checks it before
//! it is saved and packages it into the generated EPUB snapshot. Everything
//! downstream (AI, export, SagarNet) reads that snapshot as a valid book, so
//! text that would make it invalid is refused with an explanation here.

use std::collections::{BTreeMap, HashSet};

use sha2::{Digest, Sha256};

use super::skeleton::{self, PACKAGE_DIR, SkeletonImage};
use super::{export, rich_text, xml};
use crate::error::AppError;

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

fn invalid(message: &str) -> AppError {
    AppError::new("invalid_source_html", message)
}

/// Validates original chapter HTML and returns the form to store. Images must
/// be embedded and links must stay in the chapter or open a website: there is
/// no other file they could point to.
pub fn check(html: &str) -> Result<String, AppError> {
    let (html, plain) = rich_text::accept_document(html)?;
    // A chapter can be a picture without words.
    if plain.trim().is_empty() && !["<img", "<svg"].iter().any(|tag| html.contains(tag)) {
        return Ok(String::new());
    }
    let document = skeleton::chapter_document("", "und", &html);
    let doc = xml::parse(&document).map_err(|_| {
        invalid("The original HTML is not complete. Close every tag, then it saves again.")
    })?;
    let ids: HashSet<&str> = doc
        .descendants()
        .filter_map(|node| node.attribute("id"))
        .collect();
    let Some(body) = doc
        .descendants()
        .find(|node| node.has_tag_name(("http://www.w3.org/1999/xhtml", "body")))
    else {
        return Err(invalid("The original HTML could not be read."));
    };
    for node in body.descendants().filter(|node| node.is_element()) {
        if node.attribute("srcset").is_some() {
            return Err(invalid(
                "An image uses several file versions. Insert the image itself instead.",
            ));
        }
        let picture = matches!(node.tag_name().name(), "img" | "image" | "source");
        for value in [
            node.attribute("src"),
            node.attribute("href"),
            node.attribute((XLINK_NS, "href")),
        ]
        .into_iter()
        .flatten()
        {
            if picture {
                if !value.starts_with("data:") {
                    return Err(invalid(
                        "An image points to a file that is not in this book. Insert the image itself instead.",
                    ));
                }
                rich_text::image_bytes(value)?;
            } else if let Some(id) = value.strip_prefix('#') {
                if !ids.contains(super::percent_decode_path(id).as_str()) {
                    return Err(invalid(
                        "A link points to a place that is not in this chapter. Remove or change the link.",
                    ));
                }
            } else if !["http://", "https://", "mailto:", "tel:"]
                .iter()
                .any(|scheme| value.to_ascii_lowercase().starts_with(scheme))
            {
                return Err(invalid(
                    "A link points to a file that is not in this book. Remove or change the link.",
                ));
            }
        }
    }
    Ok(html)
}

/// Moves embedded images of a checked chapter into package files, adding them
/// to `images` by path, and returns the chapter body that refers to them. The
/// folder differs from the one export uses for images added to a translation,
/// so the same picture can appear on both sides.
pub fn package(
    html: &str,
    chapter_href: &str,
    images: &mut BTreeMap<String, SkeletonImage>,
) -> Result<String, AppError> {
    if !html.contains("data:") {
        return Ok(html.to_string());
    }
    let document = skeleton::chapter_document("", "und", html);
    let doc = xml::parse(&document).map_err(|_| invalid("The original HTML could not be read."))?;
    let mut sources: Vec<&str> = doc
        .descendants()
        .filter(|node| matches!(node.tag_name().name(), "img" | "image" | "source"))
        .flat_map(|node| {
            [
                node.attribute("src"),
                node.attribute("href"),
                node.attribute((XLINK_NS, "href")),
            ]
        })
        .flatten()
        .filter(|value| value.starts_with("data:"))
        .collect();
    sources.sort_unstable();
    sources.dedup();
    // Longest first: one data URL may be a prefix of another.
    sources.sort_by_key(|value| std::cmp::Reverse(value.len()));
    let mut body = html.to_string();
    for value in sources {
        let (media_type, bytes) = rich_text::image_bytes(value)?;
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let href = format!(
            "{PACKAGE_DIR}/original-images/{digest}.{}",
            export::image_extension(media_type)
        );
        body = body.replace(value, &export::relative_resource(chapter_href, &href));
        images.entry(href.clone()).or_insert(SkeletonImage {
            href,
            media_type: media_type.to_string(),
            bytes,
        });
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    #[test]
    fn keeps_supported_text_and_empties_blank_text() {
        let html = "<h1>One</h1><p>Text <em>here</em> &amp; “there”.</p>";
        assert_eq!(check(html).expect("valid"), html);
        assert_eq!(check("<p> </p>").expect("blank"), "");
        let picture = format!("<p><img src=\"{PNG}\" alt=\"\"/></p>");
        assert_eq!(check(&picture).expect("picture"), picture);
        check(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 1 1\"><image xlink:href=\"{PNG}\"/></svg>"
        ))
        .expect("drawing");
    }

    #[test]
    fn refuses_text_that_would_break_the_book() {
        for html in [
            "<p>open",
            "<p>text<br></p>",
            "<p>text</p><script>x()</script>",
            "<p>text <img src=\"a.png\" alt=\"\"/></p>",
            "<p>text <img src=\"https://example.com/a.png\" alt=\"\"/></p>",
            "<p><a href=\"next.html\">next</a></p>",
            "<p><a href=\"#gone\">note</a></p>",
        ] {
            assert!(check(html).is_err(), "{html}");
        }
        check("<p><a href=\"#n\">1</a></p><p id=\"n\">note <a href=\"https://example.com\">site</a></p>")
            .expect("links that work are kept");
    }

    #[test]
    fn embedded_images_become_shared_package_files() {
        let html = check(&format!(
            "<p>a</p><p><img src=\"{PNG}\" alt=\"dot\"/></p><p><img src=\"{PNG}\" alt=\"dot\"/></p>"
        ))
        .expect("valid");
        let mut images = BTreeMap::new();
        let body = package(&html, "OEBPS/text/a.xhtml", &mut images).expect("package");
        assert_eq!(images.len(), 1);
        assert!(!body.contains("data:"));
        assert_eq!(body.matches("src=\"../original-images/").count(), 2);
    }
}
