//! Repository for Chat sidebar conversations (one per chapter).

use rusqlite::{Connection, params};

use crate::error::AppError;

/// Messages kept per chapter; older ones are dropped on insert.
const MAX_STORED_MESSAGES: i64 = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    pub proposal_html: Option<String>,
    pub proposal_error: Option<String>,
    /// (previous draft, applied draft) once the proposal was applied.
    pub applied: Option<(String, String)>,
}

pub fn list(conn: &Connection, chapter_id: &str) -> Result<Vec<StoredMessage>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, role, text, proposal_html, proposal_error, applied_previous_html, applied_html
         FROM chat_messages WHERE chapter_id = ?1 ORDER BY seq",
    )?;
    let rows = stmt.query_map([chapter_id], |row| {
        let previous: Option<String> = row.get(5)?;
        let applied: Option<String> = row.get(6)?;
        Ok(StoredMessage {
            id: row.get(0)?,
            role: row.get(1)?,
            text: row.get(2)?,
            proposal_html: row.get(3)?,
            proposal_error: row.get(4)?,
            applied: previous.zip(applied),
        })
    })?;
    let mut messages = Vec::new();
    for row in rows {
        messages.push(row?);
    }
    Ok(messages)
}

pub fn insert(
    conn: &Connection,
    chapter_id: &str,
    message: &StoredMessage,
) -> Result<(), AppError> {
    let (previous, applied) = message.applied.clone().unzip();
    conn.execute(
        "INSERT INTO chat_messages
           (id, chapter_id, role, text, proposal_html, proposal_error,
            applied_previous_html, applied_html, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
        params![
            message.id,
            chapter_id,
            message.role,
            message.text,
            message.proposal_html,
            message.proposal_error,
            previous,
            applied,
        ],
    )?;
    conn.execute(
        "DELETE FROM chat_messages WHERE chapter_id = ?1 AND seq NOT IN
           (SELECT seq FROM chat_messages WHERE chapter_id = ?1 ORDER BY seq DESC LIMIT ?2)",
        params![chapter_id, MAX_STORED_MESSAGES],
    )?;
    Ok(())
}

/// Records (or clears, with `None`) that a message's proposal was applied.
/// Returns false when the message no longer exists.
pub fn set_applied(
    conn: &Connection,
    message_id: &str,
    applied: Option<(&str, &str)>,
) -> Result<bool, AppError> {
    let (previous, html) = applied.unzip();
    let changed = conn.execute(
        "UPDATE chat_messages SET applied_previous_html = ?2, applied_html = ?3
         WHERE id = ?1 AND proposal_html IS NOT NULL",
        params![message_id, previous, html],
    )?;
    Ok(changed > 0)
}

pub fn clear(conn: &Connection, chapter_id: &str) -> Result<(), AppError> {
    conn.execute(
        "DELETE FROM chat_messages WHERE chapter_id = ?1",
        [chapter_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Connection {
        let mut conn = Connection::open_in_memory().expect("open db");
        conn.pragma_update(None, "foreign_keys", "ON").expect("fk");
        crate::storage::migrations::apply(&mut conn).expect("migrate");
        conn.execute_batch(
            "INSERT INTO projects (id, source_sha256, source_snapshot_path, title, created_at, updated_at)
               VALUES ('p1', 'x', 'p1/source.epub', 'T', 'now', 'now');
             INSERT INTO chapters (id, project_id, spine_index, manifest_item_id, resource_href, title)
               VALUES ('c1', 'p1', 0, 'm1', 'c1.xhtml', 'One'),
                      ('c2', 'p1', 1, 'm2', 'c2.xhtml', 'Two');",
        )
        .expect("seed");
        conn
    }

    fn message(id: &str, role: &str, text: &str) -> StoredMessage {
        StoredMessage {
            id: id.into(),
            role: role.into(),
            text: text.into(),
            proposal_html: None,
            proposal_error: None,
            applied: None,
        }
    }

    #[test]
    fn conversations_are_per_chapter_in_send_order() {
        let conn = setup();
        insert(&conn, "c1", &message("a", "user", "မင်္ဂလာပါ")).unwrap();
        insert(&conn, "c2", &message("x", "user", "Other chapter")).unwrap();
        let mut reply = message("b", "assistant", "Fixed.");
        reply.proposal_html = Some("<p>Fixed.</p>".into());
        insert(&conn, "c1", &reply).unwrap();
        let saved = list(&conn, "c1").unwrap();
        assert_eq!(
            saved.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(saved[0].text, "မင်္ဂလာပါ");
        assert_eq!(saved[1].proposal_html.as_deref(), Some("<p>Fixed.</p>"));

        // Applied state round-trips and can be undone; only proposals qualify.
        assert!(set_applied(&conn, "b", Some(("<p>old</p>", "<p>Fixed.</p>"))).unwrap());
        assert_eq!(
            list(&conn, "c1").unwrap()[1].applied,
            Some(("<p>old</p>".into(), "<p>Fixed.</p>".into()))
        );
        assert!(set_applied(&conn, "b", None).unwrap());
        assert_eq!(list(&conn, "c1").unwrap()[1].applied, None);
        assert!(!set_applied(&conn, "a", Some(("x", "y"))).unwrap());
        assert!(!set_applied(&conn, "missing", None).unwrap());

        clear(&conn, "c1").unwrap();
        assert!(list(&conn, "c1").unwrap().is_empty());
        assert_eq!(list(&conn, "c2").unwrap().len(), 1);
    }

    #[test]
    fn old_messages_are_trimmed_and_deleted_with_the_chapter() {
        let conn = setup();
        for index in 0..(MAX_STORED_MESSAGES + 5) {
            insert(&conn, "c1", &message(&format!("m{index}"), "user", "hi")).unwrap();
        }
        let saved = list(&conn, "c1").unwrap();
        assert_eq!(saved.len() as i64, MAX_STORED_MESSAGES);
        assert_eq!(saved[0].id, "m5");
        conn.execute("DELETE FROM chapters WHERE id = 'c1'", [])
            .unwrap();
        assert!(list(&conn, "c1").unwrap().is_empty());
    }
}
