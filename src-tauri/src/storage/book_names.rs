//! Repository for a book's name list (people, places and other proper names).

use rusqlite::{Connection, OptionalExtension};

use crate::error::AppError;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookName {
    pub id: String,
    /// The name as written in the original book.
    pub source: String,
    /// `person`, `city`, `place`, `organization`, `item` or `other`.
    pub kind: String,
    /// Free text such as "male" or "big city".
    pub label: String,
    pub translation: String,
    /// `ai` until the user saves the entry, then `user`.
    pub origin: String,
}

pub fn list(conn: &Connection, project_id: &str) -> Result<Vec<BookName>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, source, kind, label, translation, origin FROM book_names
         WHERE project_id = ?1 ORDER BY source_key",
    )?;
    let rows = stmt.query_map([project_id], |row| {
        Ok(BookName {
            id: row.get(0)?,
            source: row.get(1)?,
            kind: row.get(2)?,
            label: row.get(3)?,
            translation: row.get(4)?,
            origin: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn count(conn: &Connection, project_id: &str) -> Result<usize, AppError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM book_names WHERE project_id = ?1",
        [project_id],
        |row| row.get(0),
    )?;
    Ok(count as usize)
}

/// The entry that already uses this name, if any.
pub fn id_for_key(
    conn: &Connection,
    project_id: &str,
    source_key: &str,
) -> Result<Option<String>, AppError> {
    Ok(conn
        .query_row(
            "SELECT id FROM book_names WHERE project_id = ?1 AND source_key = ?2",
            [project_id, source_key],
            |row| row.get(0),
        )
        .optional()?)
}

/// Adds a name unless the book already lists it. Returns whether it was
/// added: an existing entry is never changed here.
pub fn insert_if_new(
    conn: &Connection,
    project_id: &str,
    source_key: &str,
    name: &BookName,
) -> Result<bool, AppError> {
    let now = chrono::Utc::now().to_rfc3339();
    let added = conn.execute(
        "INSERT INTO book_names
            (id, project_id, source, source_key, kind, label, translation, origin, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
         ON CONFLICT (project_id, source_key) DO NOTHING",
        rusqlite::params![
            name.id,
            project_id,
            name.source,
            source_key,
            name.kind,
            name.label,
            name.translation,
            name.origin,
            now
        ],
    )?;
    Ok(added > 0)
}

pub fn update(
    conn: &Connection,
    project_id: &str,
    source_key: &str,
    name: &BookName,
) -> Result<bool, AppError> {
    let changed = conn.execute(
        "UPDATE book_names SET source = ?3, source_key = ?4, kind = ?5, label = ?6,
            translation = ?7, origin = ?8, updated_at = ?9
         WHERE id = ?1 AND project_id = ?2",
        rusqlite::params![
            name.id,
            project_id,
            name.source,
            source_key,
            name.kind,
            name.label,
            name.translation,
            name.origin,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    Ok(changed > 0)
}

pub fn delete(conn: &Connection, project_id: &str, id: &str) -> Result<(), AppError> {
    conn.execute(
        "DELETE FROM book_names WHERE id = ?1 AND project_id = ?2",
        [id, project_id],
    )?;
    Ok(())
}

/// Whether AI translation adds the new names it finds to this book's list.
pub fn collects(conn: &Connection, project_id: &str) -> Result<bool, AppError> {
    Ok(conn
        .query_row(
            "SELECT collect_names FROM projects WHERE id = ?1",
            [project_id],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

pub fn set_collects(conn: &Connection, project_id: &str, enabled: bool) -> Result<bool, AppError> {
    let changed = conn.execute(
        "UPDATE projects SET collect_names = ?2 WHERE id = ?1",
        rusqlite::params![project_id, enabled],
    )?;
    Ok(changed > 0)
}
