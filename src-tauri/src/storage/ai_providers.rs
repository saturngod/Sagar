//! Custom AI provider persistence. Secrets are stored in app-owned SQLite
//! and never returned to callers: reads produce masked summaries only. No
//! book content is involved; rows hold endpoint configuration.

use rusqlite::{Connection, OptionalExtension};

use crate::domain::{
    CustomProviderSummary, DetectedLimits, ProviderLimits, TranslationSelection, known_model,
};
use crate::error::AppError;

pub struct NewCustomProvider {
    pub protocol: String,
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub created_at: String,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub prompt_style: String,
}

/// Columns read for a summary, in the order `summary_from_row` expects.
const SUMMARY_COLUMNS: &str =
    "id, name, base_url, api_key, model, created_at, updated_at, protocol,
    context_window, max_output_tokens, detected_context, detected_output, detected_kind,
    detected_source, detected_at, prompt_style";

/// Context sizes are stored as SQLite integers; anything out of range for
/// a token count reads as unknown instead of failing the whole list.
fn tokens(row: &rusqlite::Row<'_>, index: usize) -> Result<Option<u32>, rusqlite::Error> {
    Ok(row
        .get::<_, Option<i64>>(index)?
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0))
}

/// Reads the seven limit columns starting at `first`. `model` selects the
/// known-model limits, if any.
fn limits_from_row(
    row: &rusqlite::Row<'_>,
    first: usize,
    model: &str,
) -> Result<ProviderLimits, rusqlite::Error> {
    Ok(ProviderLimits::resolve(
        tokens(row, first)?,
        tokens(row, first + 1)?,
        DetectedLimits {
            context: tokens(row, first + 2)?,
            output: tokens(row, first + 3)?,
            kind: row.get(first + 4)?,
            source: row.get(first + 5)?,
            at: row.get(first + 6)?,
        },
        known_model(model),
    ))
}

fn summary_from_row(row: &rusqlite::Row<'_>) -> Result<CustomProviderSummary, rusqlite::Error> {
    let api_key: String = row.get(3)?;
    let model: String = row.get(4)?;
    Ok(CustomProviderSummary {
        protocol: row.get(7)?,
        id: row.get(0)?,
        name: row.get(1)?,
        base_url: row.get(2)?,
        has_api_key: !api_key.trim().is_empty(),
        limits: limits_from_row(row, 8, &model)?,
        model,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        prompt_style: row.get(15)?,
    })
}

/// Masked summaries in creation order (rowid), oldest first.
pub fn list_custom(conn: &Connection) -> Result<Vec<CustomProviderSummary>, AppError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM ai_custom_providers ORDER BY rowid"
    ))?;
    let rows = stmt.query_map([], summary_from_row)?;
    let mut providers = Vec::new();
    for row in rows {
        providers.push(row?);
    }
    Ok(providers)
}

pub fn create_custom(conn: &Connection, provider: &NewCustomProvider) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO ai_custom_providers
            (id, name, base_url, api_key, model, created_at, updated_at, protocol,
             context_window, max_output_tokens, prompt_style)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            provider.id,
            provider.name,
            provider.base_url,
            provider.api_key,
            provider.model,
            provider.created_at,
            provider.protocol,
            provider.context_window,
            provider.max_output_tokens,
            provider.prompt_style,
        ],
    )?;
    Ok(())
}

/// Secret material for a connection test. Kept inside Rust; never serialized.
pub struct CustomSecret {
    pub protocol: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub limits: ProviderLimits,
    pub prompt_style: String,
}

pub fn get_secret(conn: &Connection, id: &str) -> Result<CustomSecret, AppError> {
    conn.query_row(
        "SELECT base_url, api_key, model, protocol, context_window, max_output_tokens,
            detected_context, detected_output, detected_kind, detected_source, detected_at,
            prompt_style
         FROM ai_custom_providers WHERE id = ?1",
        rusqlite::params![id],
        |row| {
            let model: String = row.get(2)?;
            Ok(CustomSecret {
                protocol: row.get(3)?,
                base_url: row.get(0)?,
                api_key: row.get(1)?,
                limits: limits_from_row(row, 4, &model)?,
                model,
                prompt_style: row.get(11)?,
            })
        },
    )
    .map_err(|_| {
        AppError::new(
            "provider_not_found",
            "This provider no longer exists in local settings.",
        )
    })
}

pub fn update_custom(
    conn: &Connection,
    id: &str,
    name: &str,
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    updated_at: &str,
    protocol: &str,
    limits: UserLimits,
    prompt_style: &str,
) -> Result<CustomProviderSummary, AppError> {
    // A detected window belongs to one server and model. Forget it when the
    // endpoint, model or format changes, so a stale value is never used.
    // SQLite evaluates every SET expression against the old row.
    let changed = conn.execute(
        "UPDATE ai_custom_providers
         SET name = ?1, base_url = ?2, api_key = COALESCE(?3, api_key), model = ?4,
             updated_at = ?5, protocol = ?7, context_window = ?8, max_output_tokens = ?9,
             prompt_style = ?10,
             detected_context = CASE WHEN base_url = ?2 AND model = ?4 AND protocol = ?7
                 THEN detected_context END,
             detected_output = CASE WHEN base_url = ?2 AND model = ?4 AND protocol = ?7
                 THEN detected_output END,
             detected_kind = CASE WHEN base_url = ?2 AND model = ?4 AND protocol = ?7
                 THEN detected_kind END,
             detected_source = CASE WHEN base_url = ?2 AND model = ?4 AND protocol = ?7
                 THEN detected_source END,
             detected_at = CASE WHEN base_url = ?2 AND model = ?4 AND protocol = ?7
                 THEN detected_at END
         WHERE id = ?6",
        rusqlite::params![
            name,
            base_url,
            api_key,
            model,
            updated_at,
            id,
            protocol,
            limits.context_window,
            limits.max_output_tokens,
            prompt_style,
        ],
    )?;
    if changed == 0 {
        return Err(AppError::new(
            "provider_not_found",
            "This provider no longer exists in local settings.",
        ));
    }
    get_summary(conn, id)
}

/// The user's own context settings; `None` means Auto.
#[derive(Debug, Clone, Copy, Default)]
pub struct UserLimits {
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
}

pub fn get_summary(conn: &Connection, id: &str) -> Result<CustomProviderSummary, AppError> {
    conn.query_row(
        &format!("SELECT {SUMMARY_COLUMNS} FROM ai_custom_providers WHERE id = ?1"),
        rusqlite::params![id],
        summary_from_row,
    )
    .map_err(|_| {
        AppError::new(
            "provider_not_found",
            "This provider no longer exists in local settings.",
        )
    })
}

/// Saves what a server reported. `None` fields clear earlier values, so a
/// failed detection never leaves a stale number behind.
pub fn set_detected(
    conn: &Connection,
    id: &str,
    detected: &DetectedLimits,
) -> Result<(), AppError> {
    let changed = conn.execute(
        "UPDATE ai_custom_providers
         SET detected_context = ?1, detected_output = ?2, detected_kind = ?3,
             detected_source = ?4, detected_at = ?5
         WHERE id = ?6",
        rusqlite::params![
            detected.context,
            detected.output,
            detected.kind,
            detected.source,
            detected.at,
            id
        ],
    )?;
    if changed == 0 {
        return Err(AppError::new(
            "provider_not_found",
            "This provider no longer exists in local settings.",
        ));
    }
    Ok(())
}

/// Reads the persisted translation selection, if the user chose one.
pub fn get_translation_selection(
    conn: &Connection,
) -> Result<Option<TranslationSelection>, AppError> {
    let row = conn
        .query_row(
            "SELECT agent, model, updated_at, reasoning_effort FROM ai_translation_selection WHERE id = 1",
            [],
            |row| {
                Ok(TranslationSelection {
                    agent: row.get(0)?,
                    model: row.get(1)?,
                    updated_at: row.get(2)?,
                    reasoning_effort: row.get(3)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// Persists the translation selection, replacing any previous choice.
pub fn set_translation_selection(
    conn: &Connection,
    agent: &str,
    model: &str,
    reasoning_effort: Option<&str>,
    updated_at: &str,
) -> Result<TranslationSelection, AppError> {
    conn.execute(
        "INSERT INTO ai_translation_selection (id, agent, model, updated_at, reasoning_effort)
         VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE SET agent = ?1, model = ?2, updated_at = ?3, reasoning_effort = ?4",
        rusqlite::params![agent, model, updated_at, reasoning_effort],
    )?;
    Ok(TranslationSelection {
        reasoning_effort: reasoning_effort.map(str::to_string),
        agent: agent.to_string(),
        model: model.to_string(),
        updated_at: updated_at.to_string(),
    })
}

/// Returns false when the provider does not exist.
pub fn delete_custom(conn: &Connection, id: &str) -> Result<bool, AppError> {
    let deleted = conn.execute(
        "DELETE FROM ai_custom_providers WHERE id = ?1",
        rusqlite::params![id],
    )?;
    Ok(deleted > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::migrations;

    fn setup() -> Connection {
        let mut conn = Connection::open_in_memory().expect("open db");
        migrations::apply(&mut conn).expect("migrate");
        conn
    }

    fn sample(id: &str) -> NewCustomProvider {
        NewCustomProvider {
            protocol: "openai".into(),
            id: id.into(),
            name: "Local AI".into(),
            base_url: "http://localhost:1234/v1".into(),
            api_key: "secret".into(),
            model: "local-model".into(),
            created_at: "2026-10-13T00:00:00Z".into(),
            context_window: None,
            max_output_tokens: None,
            prompt_style: "general".into(),
        }
    }

    #[test]
    fn protocol_upgrade_defaults_existing_providers_without_changing_secrets() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE ai_custom_providers(id TEXT PRIMARY KEY,name TEXT,base_url TEXT,api_key TEXT,model TEXT,created_at TEXT,updated_at TEXT);
            INSERT INTO ai_custom_providers VALUES ('p','Existing','https://example.invalid/v1','private-key','m','before','before');
            CREATE TABLE projects(id TEXT PRIMARY KEY);
            PRAGMA user_version=11;").unwrap();
        migrations::apply(&mut conn).unwrap();
        assert_eq!(list_custom(&conn).unwrap()[0].protocol, "openai");
        for protocol in ["gemini", "anthropic", "openai"] {
            let summary = update_custom(
                &conn,
                "p",
                "Existing",
                "https://example.invalid/v1",
                None,
                "m",
                "after",
                protocol,
                UserLimits::default(),
                "general",
            )
            .unwrap();
            assert_eq!(summary.protocol, protocol);
            let secret = get_secret(&conn, "p").unwrap();
            assert_eq!(secret.protocol, protocol);
            assert_eq!(secret.api_key, "private-key");
            assert!(
                !serde_json::to_string(&summary)
                    .unwrap()
                    .contains("private-key")
            );
        }
    }

    #[test]
    fn migration_preserves_existing_model_and_effort_round_trips() {
        let mut conn = Connection::open_in_memory().expect("db");
        conn.execute_batch("CREATE TABLE projects (id TEXT PRIMARY KEY);
            CREATE TABLE ai_translation_selection (id INTEGER PRIMARY KEY, agent TEXT NOT NULL, model TEXT NOT NULL, updated_at TEXT NOT NULL);
            INSERT INTO ai_translation_selection VALUES (1, 'codex', 'existing-model', 'before');
            CREATE TABLE ai_custom_providers (id TEXT PRIMARY KEY); PRAGMA user_version = 5;").expect("v5");
        migrations::apply(&mut conn).expect("upgrade");
        let selection = get_translation_selection(&conn)
            .expect("read")
            .expect("saved");
        assert_eq!(selection.model, "existing-model");
        assert_eq!(selection.reasoning_effort, None);
        set_translation_selection(&conn, "codex", "existing-model", Some("xhigh"), "after")
            .expect("save");
        assert_eq!(
            get_translation_selection(&conn)
                .expect("read")
                .expect("saved")
                .reasoning_effort,
            Some("xhigh".into())
        );
        set_translation_selection(&conn, "codex", "existing-model", None, "default")
            .expect("reset");
        assert_eq!(
            get_translation_selection(&conn)
                .expect("read")
                .expect("saved")
                .reasoning_effort,
            None
        );
    }

    #[test]
    fn summaries_mask_the_api_key() {
        let conn = setup();
        create_custom(&conn, &sample("p1")).expect("create");
        let list = list_custom(&conn).expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Local AI");
        assert!(list[0].has_api_key);
        // The raw key must not be recoverable from the summary path.
        let serialized = serde_json::to_string(&list[0]).expect("serialize");
        assert!(!serialized.contains("secret"), "{serialized}");
    }

    #[test]
    fn update_without_a_key_keeps_the_secret() {
        let conn = setup();
        create_custom(&conn, &sample("p1")).expect("create");
        update_custom(
            &conn,
            "p1",
            "Renamed",
            "http://localhost:1234/v1",
            None,
            "other-model",
            "2026-10-13T01:00:00Z",
            "openai",
            UserLimits::default(),
            "general",
        )
        .expect("update");
        let secret = get_secret(&conn, "p1").expect("secret");
        assert_eq!(secret.api_key, "secret");
        assert_eq!(secret.model, "other-model");
    }

    fn llama_8k() -> DetectedLimits {
        DetectedLimits {
            context: Some(4096),
            output: None,
            kind: Some("runtime".into()),
            source: Some("llama_cpp".into()),
            at: Some("2026-12-05T00:00:00Z".into()),
        }
    }

    fn rename(conn: &Connection, model: &str, limits: UserLimits) -> CustomProviderSummary {
        update_custom(
            conn,
            "p1",
            "Renamed",
            "http://localhost:1234/v1",
            None,
            model,
            "2026-12-05T01:00:00Z",
            "openai",
            limits,
            "general",
        )
        .expect("update")
    }

    #[test]
    fn migration_to_v19_keeps_providers_on_auto() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE ai_custom_providers(id TEXT PRIMARY KEY,name TEXT,base_url TEXT,api_key TEXT,model TEXT,created_at TEXT,updated_at TEXT);
            INSERT INTO ai_custom_providers VALUES ('p','Existing','http://127.0.0.1:9931/v1','private-key','m','before','before');
            CREATE TABLE projects(id TEXT PRIMARY KEY);
            PRAGMA user_version=11;").unwrap();
        migrations::apply(&mut conn).unwrap();
        let summary = &list_custom(&conn).unwrap()[0];
        assert_eq!(summary.limits.context_window, None);
        assert_eq!(summary.limits.detected_context, None);
        assert_eq!(summary.limits.effective_source, "default");
        assert_eq!(get_secret(&conn, "p").unwrap().api_key, "private-key");
    }

    #[test]
    fn detected_and_user_limits_round_trip() {
        let conn = setup();
        create_custom(&conn, &sample("p1")).expect("create");
        set_detected(&conn, "p1", &llama_8k()).expect("detect");
        let summary = get_summary(&conn, "p1").expect("summary");
        assert_eq!(summary.limits.effective_context, 4096);
        assert_eq!(summary.limits.effective_source, "detected");
        assert_eq!(summary.limits.detected_source.as_deref(), Some("llama_cpp"));
        let summary = rename(
            &conn,
            "local-model",
            UserLimits {
                context_window: Some(8192),
                max_output_tokens: Some(2048),
            },
        );
        // Same endpoint and model: the detected value is kept next to the
        // user's own value, so the UI can warn about the mismatch.
        assert_eq!(summary.limits.detected_context, Some(4096));
        assert_eq!(summary.limits.effective_context, 8192);
        assert_eq!(summary.limits.effective_output, 2048);
        let secret = get_secret(&conn, "p1").expect("secret");
        assert_eq!(secret.limits.effective_context, 8192);
    }

    #[test]
    fn changing_the_model_forgets_the_detected_window() {
        let conn = setup();
        create_custom(&conn, &sample("p1")).expect("create");
        set_detected(&conn, "p1", &llama_8k()).expect("detect");
        let summary = rename(&conn, "other-model", UserLimits::default());
        assert_eq!(summary.limits.detected_context, None);
        assert_eq!(summary.limits.detected_at, None);
        assert_eq!(summary.limits.effective_source, "default");
    }

    #[test]
    fn a_failed_detection_clears_the_old_value() {
        let conn = setup();
        create_custom(&conn, &sample("p1")).expect("create");
        set_detected(&conn, "p1", &llama_8k()).expect("detect");
        set_detected(&conn, "p1", &DetectedLimits::default()).expect("clear");
        assert_eq!(
            get_summary(&conn, "p1").unwrap().limits.detected_context,
            None
        );
        assert!(set_detected(&conn, "ghost", &llama_8k()).is_err());
    }

    #[test]
    fn migration_to_v20_keeps_providers_on_the_general_prompt() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE ai_custom_providers(id TEXT PRIMARY KEY,name TEXT,base_url TEXT,api_key TEXT,model TEXT,created_at TEXT,updated_at TEXT);
            INSERT INTO ai_custom_providers VALUES ('p','Existing','http://127.0.0.1:9931/v1','private-key','m','before','before');
            CREATE TABLE projects(id TEXT PRIMARY KEY);
            PRAGMA user_version=11;").unwrap();
        migrations::apply(&mut conn).unwrap();
        assert_eq!(list_custom(&conn).unwrap()[0].prompt_style, "general");
        assert_eq!(get_secret(&conn, "p").unwrap().prompt_style, "general");
        // The column only accepts the two known styles.
        assert!(
            conn.execute("UPDATE ai_custom_providers SET prompt_style = 'other'", [])
                .is_err()
        );
    }

    #[test]
    fn prompt_style_round_trips() {
        let conn = setup();
        let mut provider = sample("p1");
        provider.prompt_style = "translation_model".into();
        create_custom(&conn, &provider).expect("create");
        assert_eq!(
            get_summary(&conn, "p1").unwrap().prompt_style,
            "translation_model"
        );
        let summary = update_custom(
            &conn,
            "p1",
            "Renamed",
            "http://localhost:1234/v1",
            None,
            "local-model",
            "2026-12-05T01:00:00Z",
            "openai",
            UserLimits::default(),
            "general",
        )
        .expect("update");
        assert_eq!(summary.prompt_style, "general");
    }

    #[test]
    fn a_known_model_uses_its_own_limit_over_the_file_maximum() {
        let conn = setup();
        let mut provider = sample("p1");
        provider.model = "tencent/Hy-MT3-1.8B-GGUF:Q8_0".into();
        create_custom(&conn, &provider).expect("create");
        let summary = get_summary(&conn, "p1").unwrap();
        assert_eq!(summary.limits.effective_context, 8192);
        assert_eq!(summary.limits.effective_source, "catalog");
        set_detected(
            &conn,
            "p1",
            &DetectedLimits {
                context: Some(262_144),
                ..llama_8k()
            },
        )
        .expect("detect");
        let secret = get_secret(&conn, "p1").unwrap();
        assert_eq!(secret.limits.effective_context, 8192);
        assert_eq!(secret.limits.effective_output, 4096);
        assert_eq!(secret.limits.known_model.as_deref(), Some("Hy-MT"));
    }

    #[test]
    fn delete_reports_existence() {
        let conn = setup();
        assert!(!delete_custom(&conn, "ghost").expect("delete ghost"));
        create_custom(&conn, &sample("p1")).expect("create");
        assert!(delete_custom(&conn, "p1").expect("delete"));
        assert!(get_secret(&conn, "p1").is_err());
    }

    #[test]
    fn translation_selection_replaces_the_single_row() {
        let conn = setup();
        assert!(
            get_translation_selection(&conn)
                .expect("read empty")
                .is_none()
        );
        set_translation_selection(
            &conn,
            "codex",
            "gpt-5.6-sol",
            Some("high"),
            "2026-10-13T00:00:00Z",
        )
        .expect("save");
        set_translation_selection(
            &conn,
            "opencode",
            "anthropic/claude-sonnet-4-5",
            None,
            "2026-10-13T01:00:00Z",
        )
        .expect("overwrite");
        let selection = get_translation_selection(&conn)
            .expect("read")
            .expect("selection saved");
        assert_eq!(selection.agent, "opencode");
        assert_eq!(selection.model, "anthropic/claude-sonnet-4-5");
    }
}
