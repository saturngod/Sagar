//! Original books: create a new book written in Sagar and manage its
//! chapters. The project's EPUB snapshot is an app-generated skeleton
//! (package, navigation, stylesheet and one empty XHTML resource per
//! chapter); chapter text is saved as chapter documents and spliced in at
//! export, exactly like a translation. Imported books are never touched here.
//!
//! Custom translations share this: the user adds the chapters and their
//! original text, and the skeleton contains that original. From there the
//! book reads, translates, exports and uploads like an imported one.

use std::collections::BTreeMap;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::domain::{ChapterSummary, ImportResult, SaveResult};
use crate::epub::skeleton::{self, SkeletonBook, SkeletonChapter};
use crate::epub::source;
use crate::error::AppError;
use crate::services::workspace::{open_db, stored_snapshot_path, validate_language_tag};
use crate::storage::{self, authoring, projects};

pub const KIND_ORIGINAL: &str = "original";
/// A translation whose chapters and original text the user enters.
pub const KIND_CUSTOM_TRANSLATION: &str = "custom_translation";
const MAX_TITLE_CHARS: usize = 300;

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBookInput {
    pub title: String,
    pub author: Option<String>,
    /// The language written in: the translation language when translating.
    pub language: String,
    /// Set to create a translation whose original the user enters.
    #[serde(default)]
    pub source_language: Option<String>,
    /// Title for the first chapter, localized by the UI.
    pub first_chapter_title: String,
}

/// Chapter list after a change, with the chapter the UI should select.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterChange {
    pub chapters: Vec<ChapterSummary>,
    pub chapter_id: Option<String>,
}

pub fn create_book(data_dir: &Path, input: NewBookInput) -> Result<ImportResult, AppError> {
    let title = clean_title(&input.title, "Enter a title for the book.")?;
    let first_chapter = clean_title(&input.first_chapter_title, "Enter a chapter title.")?;
    let author = input
        .author
        .as_deref()
        .map(str::trim)
        .filter(|author| !author.is_empty())
        .map(str::to_string);
    let language = validate_language_tag(&input.language)?;
    let source_language = input
        .source_language
        .as_deref()
        .map(validate_language_tag)
        .transpose()?;
    let kind = if source_language.is_some() {
        KIND_CUSTOM_TRANSLATION
    } else {
        KIND_ORIGINAL
    };
    let source_language = source_language.unwrap_or_else(|| language.clone());

    storage::initialize(data_dir)?;
    let mut conn = storage::open_database(&data_dir.join("sagar.db"))?;

    let project_id = uuid::Uuid::new_v4().to_string();
    let chapter_id = uuid::Uuid::new_v4().to_string();
    let (manifest_id, resource_href) = skeleton::chapter_paths(&chapter_id);
    let bytes = skeleton::build(&SkeletonBook {
        identifier: project_id.clone(),
        title: title.clone(),
        author: author.clone(),
        language: source_language.clone(),
        chapters: vec![SkeletonChapter {
            manifest_id: manifest_id.clone(),
            resource_href: resource_href.clone(),
            title: first_chapter.clone(),
            body: String::new(),
        }],
        images: Vec::new(),
    })?;

    let snapshot_rel_path = format!("projects/{project_id}/source.epub");
    let snapshot_abs_path = data_dir
        .join("projects")
        .join(&project_id)
        .join("source.epub");
    if let Some(parent) = snapshot_abs_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&snapshot_abs_path, &bytes)?;

    let result = projects::create_project(
        &mut conn,
        &projects::NewProject {
            id: project_id.clone(),
            source_sha256: sha256_hex(&bytes),
            original_source_path: None,
            source_snapshot_path: snapshot_rel_path,
            title,
            author,
            source_language: Some(source_language),
            target_language: language,
            created_at: chrono::Utc::now().to_rfc3339(),
            kind: kind.into(),
        },
        &[(
            projects::NewChapter {
                id: chapter_id,
                spine_index: 0,
                manifest_item_id: manifest_id,
                resource_href,
                title: first_chapter,
            },
            Vec::new(),
        )],
    );
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(data_dir.join("projects").join(&project_id));
        return Err(error);
    }

    Ok(ImportResult {
        project: projects::get_project(&conn, &project_id)?,
        chapters: projects::list_chapters(&conn, &project_id)?,
        warnings: Vec::new(),
    })
}

/// Adds a chapter after `after_chapter_id`, or at the end.
pub fn add_chapter(
    data_dir: &Path,
    project_id: &str,
    title: &str,
    after_chapter_id: Option<&str>,
) -> Result<ChapterChange, AppError> {
    let title = clean_title(title, "Enter a chapter title.")?;
    let chapter_id = uuid::Uuid::new_v4().to_string();
    let (manifest_id, resource_href) = skeleton::chapter_paths(&chapter_id);
    mutate(data_dir, project_id, |conn| {
        let mut order: Vec<String> = authoring::chapter_order(conn, project_id)?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let position = match after_chapter_id {
            Some(after) => {
                order
                    .iter()
                    .position(|id| id == after)
                    .ok_or_else(chapter_not_found)?
                    + 1
            }
            None => order.len(),
        };
        authoring::insert_chapter(
            conn,
            project_id,
            &chapter_id,
            &manifest_id,
            &resource_href,
            &title,
        )?;
        order.insert(position, chapter_id.clone());
        authoring::renumber(conn, project_id, &order)
    })?;
    change(data_dir, project_id, Some(chapter_id))
}

pub fn rename_chapter(
    data_dir: &Path,
    project_id: &str,
    chapter_id: &str,
    title: &str,
) -> Result<ChapterChange, AppError> {
    let title = clean_title(title, "Enter a chapter title.")?;
    mutate(data_dir, project_id, |conn| {
        if authoring::rename_chapter(conn, project_id, chapter_id, &title)? {
            Ok(())
        } else {
            Err(chapter_not_found())
        }
    })?;
    change(data_dir, project_id, Some(chapter_id.to_string()))
}

/// Permanently removes a chapter and its saved text. A book keeps at least
/// one chapter.
pub fn delete_chapter(
    data_dir: &Path,
    project_id: &str,
    chapter_id: &str,
) -> Result<ChapterChange, AppError> {
    let mut neighbour = None;
    mutate(data_dir, project_id, |conn| {
        let mut order: Vec<String> = authoring::chapter_order(conn, project_id)?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let position = order
            .iter()
            .position(|id| id == chapter_id)
            .ok_or_else(chapter_not_found)?;
        if order.len() == 1 {
            return Err(AppError::new(
                "last_chapter",
                "A book needs at least one chapter. Add another chapter before deleting this one.",
            ));
        }
        authoring::delete_chapter(conn, project_id, chapter_id)?;
        order.remove(position);
        neighbour = order.get(position.saturating_sub(1)).cloned();
        authoring::renumber(conn, project_id, &order)
    })?;
    change(data_dir, project_id, neighbour)
}

/// Moves a chapter one place earlier (`offset < 0`) or later (`offset > 0`).
pub fn move_chapter(
    data_dir: &Path,
    project_id: &str,
    chapter_id: &str,
    offset: i64,
) -> Result<ChapterChange, AppError> {
    mutate(data_dir, project_id, |conn| {
        let mut order: Vec<String> = authoring::chapter_order(conn, project_id)?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let position = order
            .iter()
            .position(|id| id == chapter_id)
            .ok_or_else(chapter_not_found)?;
        let target = (position as i64 + offset.signum()).clamp(0, order.len() as i64 - 1) as usize;
        if target != position {
            order.swap(position, target);
            authoring::renumber(conn, project_id, &order)?;
        }
        Ok(())
    })?;
    change(data_dir, project_id, Some(chapter_id.to_string()))
}

/// Saves the original text of a chapter in a custom translation. The text is
/// durable at once; the EPUB snapshot is rebuilt when it is next read, so
/// typing never rewrites the whole book.
pub fn save_chapter_source(
    data_dir: &Path,
    chapter_id: &str,
    html: Option<&str>,
    revision: i64,
) -> Result<SaveResult, AppError> {
    let html = source::check(html.unwrap_or(""))?;
    let mut conn = open_db(data_dir)?;
    storage::with_busy_retry(|| {
        let tx = storage::begin_write(&mut conn)?;
        let (project_id, kind) =
            authoring::chapter_project(&tx, chapter_id)?.ok_or_else(chapter_not_found)?;
        if kind != KIND_CUSTOM_TRANSLATION {
            return Err(AppError::new(
                "source_read_only",
                "The original text of this book cannot be changed.",
            ));
        }
        let saved = authoring::save_source(&tx, &project_id, chapter_id, &html, revision)?;
        tx.commit()?;
        Ok(saved)
    })
}

/// Rebuilds an original book's skeleton from its current rows (title,
/// author, language, chapter order), or a custom translation's when its
/// original changed. No-op for imported books, whose snapshot is immutable.
pub fn sync_snapshot(data_dir: &Path, project_id: &str) -> Result<(), AppError> {
    let conn = open_db(data_dir)?;
    if authoring::project_kind(&conn, project_id)?.as_deref() == Some(KIND_ORIGINAL) {
        drop(conn);
        return rebuild_snapshot(data_dir, project_id);
    }
    refresh_stale_snapshot(data_dir, &conn, project_id)
}

/// Rebuilds the snapshot only if saved original text is missing from it.
pub(crate) fn refresh_stale_snapshot(
    data_dir: &Path,
    conn: &rusqlite::Connection,
    project_id: &str,
) -> Result<(), AppError> {
    if authoring::snapshot_stale(conn, project_id)? {
        rebuild_snapshot(data_dir, project_id)?;
    }
    Ok(())
}

fn rebuild_snapshot(data_dir: &Path, project_id: &str) -> Result<(), AppError> {
    let mut conn = open_db(data_dir)?;
    let tx = storage::begin_write(&mut conn)?;
    write_snapshot(data_dir, &tx, project_id)?;
    tx.commit()?;
    Ok(())
}

/// Runs a chapter change and rewrites the skeleton in one transaction. The
/// new snapshot replaces the old one only after it is fully written; if that
/// fails the row change is rolled back.
fn mutate(
    data_dir: &Path,
    project_id: &str,
    change: impl FnOnce(&rusqlite::Connection) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let mut conn = open_db(data_dir)?;
    match authoring::project_kind(&conn, project_id)? {
        None => {
            return Err(AppError::new(
                "project_not_found",
                "This project no longer exists in local storage.",
            ));
        }
        Some(kind) if kind != KIND_ORIGINAL && kind != KIND_CUSTOM_TRANSLATION => {
            return Err(AppError::new(
                "not_original_book",
                "Chapters can only be added or changed in books you create in Sagar.",
            ));
        }
        Some(_) => {}
    }
    let tx = storage::begin_write(&mut conn)?;
    change(&tx)?;
    write_snapshot(data_dir, &tx, project_id)?;
    tx.commit()?;
    Ok(())
}

fn write_snapshot(
    data_dir: &Path,
    conn: &rusqlite::Connection,
    project_id: &str,
) -> Result<(), AppError> {
    let outline = authoring::outline(conn, project_id)?;
    let mut images = BTreeMap::new();
    let mut chapters = Vec::with_capacity(outline.chapters.len());
    for (id, title) in outline.chapters {
        let (manifest_id, resource_href) = skeleton::chapter_paths(&id);
        // Books written in Sagar have no original text, so this stays empty.
        let original = authoring::load_source(conn, &id)?.html.unwrap_or_default();
        let body = source::package(&original, &resource_href, &mut images)?;
        chapters.push(SkeletonChapter {
            manifest_id,
            resource_href,
            title,
            body,
        });
    }
    let bytes = skeleton::build(&SkeletonBook {
        identifier: project_id.to_string(),
        title: outline.title,
        author: outline.author,
        language: outline.language,
        chapters,
        images: images.into_values().collect(),
    })?;
    let destination = stored_snapshot_path(data_dir, project_id)?;
    let staging = destination.with_file_name(format!(".source.epub.tmp-{}", uuid::Uuid::new_v4()));
    std::fs::write(&staging, &bytes)?;
    if let Err(error) = std::fs::rename(&staging, &destination) {
        let _ = std::fs::remove_file(&staging);
        return Err(error.into());
    }
    authoring::set_snapshot_hash(conn, project_id, &sha256_hex(&bytes))
}

fn change(
    data_dir: &Path,
    project_id: &str,
    chapter_id: Option<String>,
) -> Result<ChapterChange, AppError> {
    Ok(ChapterChange {
        chapters: crate::services::projects::list_chapters(data_dir, project_id)?,
        chapter_id,
    })
}

fn clean_title(raw: &str, empty_message: &str) -> Result<String, AppError> {
    let title = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err(AppError::new("invalid_title", empty_message));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(AppError::new(
            "invalid_title",
            format!("Titles can be up to {MAX_TITLE_CHARS} characters."),
        ));
    }
    Ok(title)
}

fn chapter_not_found() -> AppError {
    AppError::new(
        "chapter_not_found",
        "This chapter does not belong to the selected book.",
    )
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
