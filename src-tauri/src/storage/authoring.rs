//! Repository queries for original books written in Sagar: chapter rows that
//! the user adds, renames, reorders and deletes, plus the metadata used to
//! regenerate the book's EPUB skeleton.

use rusqlite::{Connection, OptionalExtension};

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
    let (title, author, language) = conn.query_row(
        "SELECT COALESCE(NULLIF(TRIM(translated_title), ''), title),
                COALESCE(NULLIF(TRIM(export_author), ''), author),
                target_language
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
        "UPDATE projects SET source_sha256 = ?1, updated_at = ?2 WHERE id = ?3",
        rusqlite::params![sha256, chrono::Utc::now().to_rfc3339(), project_id],
    )?;
    Ok(())
}
