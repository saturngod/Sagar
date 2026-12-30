//! Repository queries for books whose chapters the user manages (written in
//! Sagar, or translated from text the user adds): chapter rows, the original
//! text of custom translations, and the metadata used to regenerate the
//! book's EPUB skeleton.

use rusqlite::{Connection, OptionalExtension};

use crate::domain::{ChapterDocument, SaveResult};
use crate::error::AppError;

/// Metadata and chapters, in reading order, for building the skeleton.
pub struct BookOutline {
    pub title: String,
    pub author: Option<String>,
    pub language: String,
    /// (chapter id, title) in spine order.
    pub chapters: Vec<(String, String)>,
}

/// Returns the project's kind, or `None` when it does not exist.
pub fn project_kind(conn: &Connection, project_id: &str) -> Result<Option<String>, AppError> {
    Ok(conn
        .query_row(
            "SELECT kind FROM projects WHERE id = ?1",
            [project_id],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn outline(conn: &Connection, project_id: &str) -> Result<BookOutline, AppError> {
    // A custom translation's snapshot is its original book, so it keeps the
    // original title, author and language; export metadata is applied later.
    let (title, author, language) = conn.query_row(
        "SELECT CASE WHEN kind = 'custom_translation' THEN title
                     ELSE COALESCE(NULLIF(TRIM(translated_title), ''), title) END,
                CASE WHEN kind = 'custom_translation' THEN author
                     ELSE COALESCE(NULLIF(TRIM(export_author), ''), author) END,
                CASE WHEN kind = 'custom_translation' THEN COALESCE(source_language, 'und')
                     ELSE target_language END
         FROM projects WHERE id = ?1",
        [project_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(BookOutline {
        title,
        author,
        language,
        chapters: chapter_order(conn, project_id)?,
    })
}

/// (chapter id, title) in spine order.
pub fn chapter_order(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<(String, String)>, AppError> {
    let mut stmt =
        conn.prepare("SELECT id, title FROM chapters WHERE project_id = ?1 ORDER BY spine_index")?;
    let rows = stmt.query_map([project_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut chapters = Vec::new();
    for row in rows {
        chapters.push(row?);
    }
    Ok(chapters)
}

pub fn insert_chapter(
    conn: &Connection,
    project_id: &str,
    chapter_id: &str,
    manifest_item_id: &str,
    resource_href: &str,
    title: &str,
) -> Result<(), AppError> {
    // Appended at the end; callers renumber to place it.
    let next: i64 = conn.query_row(
        "SELECT COALESCE(MAX(spine_index), -1) + 1 FROM chapters WHERE project_id = ?1",
        [project_id],
        |row| row.get(0),
    )?;
    conn.execute(
        "INSERT INTO chapters (id, project_id, spine_index, manifest_item_id, resource_href, title)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            chapter_id,
            project_id,
            next,
            manifest_item_id,
            resource_href,
            title
        ],
    )?;
    Ok(())
}

pub fn rename_chapter(
    conn: &Connection,
    project_id: &str,
    chapter_id: &str,
    title: &str,
) -> Result<bool, AppError> {
    Ok(conn.execute(
        "UPDATE chapters SET title = ?1 WHERE id = ?2 AND project_id = ?3",
        rusqlite::params![title, chapter_id, project_id],
    )? == 1)
}

/// Deletes the chapter; its saved document cascades.
pub fn delete_chapter(
    conn: &Connection,
    project_id: &str,
    chapter_id: &str,
) -> Result<bool, AppError> {
    Ok(conn.execute(
        "DELETE FROM chapters WHERE id = ?1 AND project_id = ?2",
        rusqlite::params![chapter_id, project_id],
    )? == 1)
}

/// Rewrites spine indexes to match `ordered_ids`. Two passes keep the
/// `(project_id, spine_index)` uniqueness constraint satisfied throughout.
pub fn renumber(
    conn: &Connection,
    project_id: &str,
    ordered_ids: &[String],
) -> Result<(), AppError> {
    for (index, id) in ordered_ids.iter().enumerate() {
        conn.execute(
            "UPDATE chapters SET spine_index = ?1 WHERE id = ?2 AND project_id = ?3",
            rusqlite::params![-(index as i64) - 1, id, project_id],
        )?;
    }
    for (index, id) in ordered_ids.iter().enumerate() {
        conn.execute(
            "UPDATE chapters SET spine_index = ?1 WHERE id = ?2 AND project_id = ?3",
            rusqlite::params![index as i64, id, project_id],
        )?;
    }
    Ok(())
}

pub fn set_snapshot_hash(
    conn: &Connection,
    project_id: &str,
    sha256: &str,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE projects SET source_sha256 = ?1, updated_at = ?2, snapshot_stale = 0 WHERE id = ?3",
        rusqlite::params![sha256, chrono::Utc::now().to_rfc3339(), project_id],
    )?;
    Ok(())
}

/// True when saved changes are not in the generated snapshot yet.
pub fn snapshot_stale(conn: &Connection, project_id: &str) -> Result<bool, AppError> {
    Ok(conn
        .query_row(
            "SELECT snapshot_stale FROM projects WHERE id = ?1",
            [project_id],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// Requests a snapshot rebuild. No-op unless the user enters the original.
pub fn mark_snapshot_stale(conn: &Connection, project_id: &str) -> Result<(), AppError> {
    conn.execute(
        "UPDATE projects SET snapshot_stale = 1 WHERE id = ?1 AND kind = 'custom_translation'",
        [project_id],
    )?;
    Ok(())
}

/// The chapter's project id and kind.
pub fn chapter_project(
    conn: &Connection,
    chapter_id: &str,
) -> Result<Option<(String, String)>, AppError> {
    Ok(conn
        .query_row(
            "SELECT p.id, p.kind FROM chapters c JOIN projects p ON p.id = c.project_id
             WHERE c.id = ?1",
            [chapter_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// The original text the user entered for a chapter.
pub fn load_source(conn: &Connection, chapter_id: &str) -> Result<ChapterDocument, AppError> {
    let saved: Option<(String, i64)> = conn
        .query_row(
            "SELECT html, revision FROM chapter_sources WHERE chapter_id = ?1",
            [chapter_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (html, revision) = saved.unwrap_or_default();
    let empty = html.trim().is_empty();
    Ok(ChapterDocument {
        html: (!empty).then_some(html),
        status: if empty { "pending" } else { "draft" }.into(),
        revision,
        authored: true,
    })
}

/// Saves checked original text when `revision` is still current, and marks
/// the snapshot for rebuilding. The translation is never touched.
pub fn save_source(
    conn: &Connection,
    project_id: &str,
    chapter_id: &str,
    html: &str,
    revision: i64,
) -> Result<SaveResult, AppError> {
    let current = load_source(conn, chapter_id)?;
    if current.revision != revision {
        return Err(AppError::new(
            "revision_conflict",
            "A newer version of this original text exists. Your text is kept here; reload to resolve the conflict.",
        ));
    }
    let now = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO chapter_sources (chapter_id, html, revision, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(chapter_id) DO UPDATE SET html = ?2, revision = ?3, updated_at = ?4",
        rusqlite::params![chapter_id, html, revision + 1, now],
    )?;
    conn.execute(
        "UPDATE projects SET snapshot_stale = 1, updated_at = ?1 WHERE id = ?2",
        rusqlite::params![now, project_id],
    )?;
    let chapter_status = conn.query_row(
        "SELECT status FROM chapters WHERE id = ?1",
        [chapter_id],
        |row| row.get(0),
    )?;
    Ok(SaveResult {
        block_id: chapter_id.into(),
        revision: revision + 1,
        status: if html.trim().is_empty() {
            "pending"
        } else {
            "draft"
        }
        .into(),
        saved_at: now,
        chapter_status,
    })
}
