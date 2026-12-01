//! Book resources (Resources sidebar): the images a chapter can show.
//!
//! Two origins: images already in the book's EPUB snapshot (read-only), and
//! images the user adds. Added images are stored in SQLite under the ZIP path
//! they will have in exported books, served to the editor through
//! `epubres://` like snapshot resources, and written into the package
//! manifest at export. The source snapshot itself is never modified.

use std::collections::HashMap;
use std::path::Path;

use crate::epub::archive::SafeArchive;
use crate::epub::{container, opf, rich_text};
use crate::error::AppError;
use crate::security::ArchiveLimits;
use crate::services::workspace::{open_db, snapshot_path};
use crate::storage::{authoring, projects, resources};

/// Same ceiling as images pasted into the editor.
pub const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookResource {
    /// ZIP-root path; stable identity and the `epubres://` path.
    pub href: String,
    /// File name for display.
    pub name: String,
    pub media_type: String,
    /// Byte size for added images; `None` for book images.
    pub size: Option<i64>,
    /// `book` (from the EPUB, read-only) or `added`.
    pub origin: String,
}

struct BookArchive {
    archive: SafeArchive,
    opf_dir: String,
    images: Vec<opf::ManifestItem>,
}

fn open_book(data_dir: &Path, project_id: &str) -> Result<BookArchive, AppError> {
    let mut archive = SafeArchive::open(
        &snapshot_path(data_dir, project_id)?,
        &ArchiveLimits::default(),
    )?;
    let opf_path = container::find_opf_path(&mut archive)?;
    let parsed = opf::parse_opf(&archive.read_entry(&opf_path)?, &opf_path)?;
    let mut images: Vec<opf::ManifestItem> = parsed
        .manifest
        .into_values()
        .filter(|item| item.media_type.to_ascii_lowercase().starts_with("image/"))
        .filter(|item| archive.contains(&item.href))
        .collect();
    images.sort_by(|a, b| a.href.cmp(&b.href));
    images.dedup_by(|a, b| a.href == b.href);
    let opf_dir = opf_path
        .rfind('/')
        .map(|index| opf_path[..=index].to_string())
        .unwrap_or_default();
    Ok(BookArchive {
        archive,
        opf_dir,
        images,
    })
}

fn require_project(conn: &rusqlite::Connection, project_id: &str) -> Result<(), AppError> {
    if projects::project_exists(conn, project_id)? {
        Ok(())
    } else {
        Err(AppError::new(
            "project_not_found",
            "This project no longer exists in local storage.",
        ))
    }
}

fn file_name(href: &str) -> String {
    href.rsplit('/').next().unwrap_or(href).to_string()
}

pub fn list_resources(data_dir: &Path, project_id: &str) -> Result<Vec<BookResource>, AppError> {
    let conn = open_db(data_dir)?;
    require_project(&conn, project_id)?;
    let book = open_book(data_dir, project_id)?;
    let mut list: Vec<BookResource> = book
        .images
        .iter()
        .map(|item| BookResource {
            href: item.href.clone(),
            name: file_name(&item.href),
            media_type: item.media_type.clone(),
            size: None,
            origin: "book".into(),
        })
        .collect();
    for stored in resources::list(&conn, project_id)? {
        list.push(BookResource {
            name: file_name(&stored.href),
            href: stored.href,
            media_type: stored.media_type,
            size: Some(stored.size),
            origin: "added".into(),
        });
    }
    Ok(list)
}

/// Adds image files chosen by the user. Each must be a PNG, JPEG, GIF, WebP,
/// AVIF or BMP image of at most [`MAX_IMAGE_BYTES`]. Returns the added items.
pub fn add_resources(
    data_dir: &Path,
    project_id: &str,
    paths: &[std::path::PathBuf],
) -> Result<Vec<BookResource>, AppError> {
    let mut conn = open_db(data_dir)?;
    require_project(&conn, project_id)?;
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let book = open_book(data_dir, project_id)?;
    let folder = match authoring::project_kind(&conn, project_id)?.as_deref() {
        Some("original") => "images/",
        _ => "sagar-resources/",
    };
    let mut taken: std::collections::HashSet<String> =
        book.archive.entry_names().iter().cloned().collect();
    taken.extend(
        resources::list(&conn, project_id)?
            .into_iter()
            .map(|item| item.href),
    );

    // Read and check every file first so one bad file adds nothing.
    let mut prepared = Vec::new();
    for path in paths {
        let label = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "The file".into());
        let metadata = std::fs::metadata(path)
            .map_err(|_| AppError::new("invalid_image", format!("“{label}” could not be read.")))?;
        if !metadata.is_file() {
            return Err(AppError::new(
                "invalid_image",
                format!("“{label}” is not a file."),
            ));
        }
        if metadata.len() > MAX_IMAGE_BYTES {
            return Err(AppError::new(
                "image_too_large",
                format!("“{label}” is larger than 8 MB. Resize it and try again."),
            ));
        }
        let bytes = std::fs::read(path)?;
        let Some(media_type) = rich_text::image_mime_from_bytes(&bytes) else {
            return Err(AppError::new(
                "invalid_image",
                format!("“{label}” is not a PNG, JPEG, GIF, WebP, AVIF or BMP image."),
            ));
        };
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let href = unique_href(
            &format!("{}{folder}", book.opf_dir),
            &safe_stem(&stem),
            extension(media_type),
            &taken,
        );
        taken.insert(href.clone());
        prepared.push((href, media_type, bytes));
    }

    let tx = crate::storage::begin_write(&mut conn)?;
    let mut added = Vec::new();
    for (href, media_type, bytes) in prepared {
        resources::insert(&tx, project_id, &href, media_type, &bytes)?;
        added.push(BookResource {
            name: file_name(&href),
            size: Some(bytes.len() as i64),
            media_type: media_type.into(),
            origin: "added".into(),
            href,
        });
    }
    tx.commit()?;
    Ok(added)
}

/// Removes an added image. Images still used by a chapter are kept, with an
/// error naming those chapters; book images cannot be removed.
pub fn delete_resource(data_dir: &Path, project_id: &str, href: &str) -> Result<(), AppError> {
    let conn = open_db(data_dir)?;
    require_project(&conn, project_id)?;
    let name = file_name(href);
    let used_in: Vec<String> = resources::chapter_texts(&conn, project_id)?
        .into_iter()
        .filter(|(_, html)| {
            html.contains(&format!("/{name}\"")) || html.contains(&format!("\"{name}\""))
        })
        .map(|(title, _)| title)
        .collect();
    if !used_in.is_empty() {
        return Err(AppError::new(
            "resource_in_use",
            format!(
                "“{name}” is used in {}. Remove it from the chapter first.",
                used_in.join(", ")
            ),
        ));
    }
    if resources::delete(&conn, project_id, href)? {
        Ok(())
    } else {
        Err(AppError::new(
            "resource_not_found",
            "Only images you added can be removed.",
        ))
    }
}

/// Added images for export, keyed by ZIP path.
pub fn export_resources(
    conn: &rusqlite::Connection,
    project_id: &str,
) -> Result<HashMap<String, (String, Vec<u8>)>, AppError> {
    Ok(resources::all(conn, project_id)?
        .into_iter()
        .map(|(href, media_type, bytes)| (href, (media_type, bytes)))
        .collect())
}

fn extension(media_type: &str) -> &'static str {
    match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        _ => "gif",
    }
}

/// ASCII-only file stem so paths are portable and need no URL escaping.
fn safe_stem(raw: &str) -> String {
    let mut stem = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            stem.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '-' | '_' | ' ' | '.') && !stem.ends_with('-') && !stem.is_empty() {
            stem.push('-');
        }
        if stem.len() >= 60 {
            break;
        }
    }
    let stem = stem.trim_matches('-').to_string();
    if stem.is_empty() {
        "image".into()
    } else {
        stem
    }
}

fn unique_href(
    dir: &str,
    stem: &str,
    extension: &str,
    taken: &std::collections::HashSet<String>,
) -> String {
    let mut candidate = format!("{dir}{stem}.{extension}");
    let mut counter = 2;
    while taken.contains(&candidate) {
        candidate = format!("{dir}{stem}-{counter}.{extension}");
        counter += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_are_portable() {
        assert_eq!(safe_stem("My Cover (final).PNG"), "my-cover-final-png");
        assert_eq!(safe_stem("မြန်မာ"), "image");
        assert_eq!(safe_stem("--a__b--"), "a-b");
    }

    #[test]
    fn hrefs_do_not_collide() {
        let taken = [
            "OEBPS/images/a.png".to_string(),
            "OEBPS/images/a-2.png".to_string(),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            unique_href("OEBPS/images/", "a", "png", &taken),
            "OEBPS/images/a-3.png"
        );
    }
}
