//! Repository for images added to a book through the Resources sidebar.

use rusqlite::{Connection, OptionalExtension};

use crate::error::AppError;

pub struct StoredResource {
    pub href: String,
    pub media_type: String,
    pub size: i64,
    pub created_at: String,
}

pub fn list(conn: &Connection, project_id: &str) -> Result<Vec<StoredResource>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT href, media_type, length(data), created_at FROM book_resources
         WHERE project_id = ?1 ORDER BY created_at, href",
    )?;
    let rows = stmt.query_map([project_id], |row| {
        Ok(StoredResource {
            href: row.get(0)?,
            media_type: row.get(1)?,
            size: row.get(2)?,
            created_at: row.get(3)?,
        })
    })?;
    let mut resources = Vec::new();
    for row in rows {
        resources.push(row?);
    }
    Ok(resources)
}

/// (media type, bytes) of one added resource.
pub fn get(
    conn: &Connection,
    project_id: &str,
    href: &str,
) -> Result<Option<(String, Vec<u8>)>, AppError> {
    Ok(conn
        .query_row(
            "SELECT media_type, data FROM book_resources WHERE project_id = ?1 AND href = ?2",
            [project_id, href],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// Every added resource with its bytes, for export.
pub fn all(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<(String, String, Vec<u8>)>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT href, media_type, data FROM book_resources WHERE project_id = ?1 ORDER BY href",
    )?;
    let rows = stmt.query_map([project_id], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })?;
    let mut resources = Vec::new();
    for row in rows {
        resources.push(row?);
    }
    Ok(resources)
}

pub fn insert(
    conn: &Connection,
    project_id: &str,
    href: &str,
    media_type: &str,
    data: &[u8],
) -> Result<String, AppError> {
    let now = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO book_resources (project_id, href, media_type, data, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![project_id, href, media_type, data, now],
    )?;
    Ok(now)
}

pub fn delete(conn: &Connection, project_id: &str, href: &str) -> Result<bool, AppError> {
    Ok(conn.execute(
        "DELETE FROM book_resources WHERE project_id = ?1 AND href = ?2",
        [project_id, href],
    )? == 1)
}

/// (chapter title, saved html) for every chapter with saved text.
pub fn chapter_texts(
    conn: &Connection,
    project_id: &str,
) -> Result<Vec<(String, String)>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT c.title, d.html FROM chapters c JOIN chapter_documents d ON d.chapter_id = c.id
         WHERE c.project_id = ?1 AND d.html IS NOT NULL ORDER BY c.spine_index",
    )?;
    let rows = stmt.query_map([project_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let mut texts = Vec::new();
    for row in rows {
        texts.push(row?);
    }
    Ok(texts)
}
