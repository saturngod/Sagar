//! Thin Tauri command adapters. Business logic lives in `services`; commands
//! only translate between the WebView and service calls.

use tauri::{AppHandle, Emitter, Manager};

use crate::domain::{
    AiProviderList, AiRunPlan, AiTranslationEvent, AiTranslationStart, ChapterContent,
    ChapterSummary, CliCheckResult, CoverImage, CustomProviderSummary, CustomTestResult,
    ExportOutcome, ExportReview, ImportResult, ProjectSummary, SaveResult, TranslationModelList,
    TranslationSelection,
};
use crate::error::AppError;
use crate::services::{self, HealthReport};
use crate::storage::translations::SaveInput;

#[tauri::command]
pub async fn get_ai_selection_state(
    app: AppHandle,
    chapter_id: String,
) -> Result<services::ai_selection::SelectionState, AppError> {
    let dir = app_data_dir(&app)?;
    run_blocking(move || services::ai_selection::load(&dir, &chapter_id)).await
}

#[tauri::command]
pub async fn prepare_ai_selection_run(
    app: AppHandle,
    input: services::ai_selection::PrepareInput,
) -> Result<String, AppError> {
    let dir = app_data_dir(&app)?;
    run_blocking(move || services::ai_selection::prepare(&dir, input)).await
}

#[tauri::command]
pub async fn control_ai_selection_run(
    app: AppHandle,
    run_id: String,
    action: String,
    consent: bool,
) -> Result<String, AppError> {
    let dir = app_data_dir(&app)?;
    let emitter = app.clone();
    run_blocking(move || {
        services::ai_selection::control(&dir, &run_id, &action, consent, move |event| {
            let _ = emitter.emit("ai-selection-event", event);
        })
    })
    .await
}

#[tauri::command]
pub async fn append_ai_selection_results(
    app: AppHandle,
    input: services::ai_selection::AppendInput,
) -> Result<services::ai_selection::AppendResult, AppError> {
    let dir = app_data_dir(&app)?;
    run_blocking(move || services::ai_selection::append(&dir, input)).await
}

#[tauri::command]
pub fn health_check(app: AppHandle) -> Result<HealthReport, AppError> {
    services::health_check(&app)
}

fn app_data_dir(app: &AppHandle) -> Result<std::path::PathBuf, AppError> {
    app.path()
        .app_data_dir()
        .map_err(|error| AppError::new("path_error", error.to_string()))
}

/// Long-running file work stays off the UI thread.
async fn run_blocking<T, F>(task: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| AppError::new("task_failed", error.to_string()))?
}

#[tauri::command]
pub async fn import_epub(
    app: AppHandle,
    source_path: String,
    allow_duplicate: bool,
    app_language: Option<String>,
) -> Result<ImportResult, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::import::import_epub_with_app_language(
            &data_dir,
            std::path::Path::new(&source_path),
            allow_duplicate,
            app_language.as_deref().unwrap_or("en"),
        )
    })
    .await
}

#[tauri::command]
pub async fn create_book(
    app: AppHandle,
    input: services::authoring::NewBookInput,
) -> Result<ImportResult, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::authoring::create_book(&data_dir, input)).await
}

/// Saves the original text of a chapter the user entered.
#[tauri::command]
pub async fn save_chapter_source(
    app: AppHandle,
    chapter_id: String,
    html: Option<String>,
    expected_revision: i64,
) -> Result<SaveResult, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::authoring::save_chapter_source(
            &data_dir,
            &chapter_id,
            html.as_deref(),
            expected_revision,
        )
    })
    .await
}

#[tauri::command]
pub async fn add_book_chapter(
    app: AppHandle,
    project_id: String,
    title: String,
    after_chapter_id: Option<String>,
) -> Result<services::authoring::ChapterChange, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::authoring::add_chapter(
            &data_dir,
            &project_id,
            &title,
            after_chapter_id.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn rename_book_chapter(
    app: AppHandle,
    project_id: String,
    chapter_id: String,
    title: String,
) -> Result<services::authoring::ChapterChange, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::authoring::rename_chapter(&data_dir, &project_id, &chapter_id, &title)
    })
    .await
}

#[tauri::command]
pub async fn delete_book_chapter(
    app: AppHandle,
    project_id: String,
    chapter_id: String,
) -> Result<services::authoring::ChapterChange, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::authoring::delete_chapter(&data_dir, &project_id, &chapter_id))
        .await
}

#[tauri::command]
pub async fn move_book_chapter(
    app: AppHandle,
    project_id: String,
    chapter_id: String,
    offset: i64,
) -> Result<services::authoring::ChapterChange, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::authoring::move_chapter(&data_dir, &project_id, &chapter_id, offset)
    })
    .await
}

#[tauri::command]
pub async fn list_book_resources(
    app: AppHandle,
    project_id: String,
) -> Result<Vec<services::resources::BookResource>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::resources::list_resources(&data_dir, &project_id)).await
}

#[tauri::command]
pub async fn add_book_resources(
    app: AppHandle,
    project_id: String,
    paths: Vec<String>,
) -> Result<Vec<services::resources::BookResource>, AppError> {
    let data_dir = app_data_dir(&app)?;
    let paths: Vec<std::path::PathBuf> = paths.into_iter().map(Into::into).collect();
    run_blocking(move || services::resources::add_resources(&data_dir, &project_id, &paths)).await
}

#[tauri::command]
pub async fn delete_book_resource(
    app: AppHandle,
    project_id: String,
    href: String,
) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::resources::delete_resource(&data_dir, &project_id, &href)).await
}

#[tauri::command]
pub async fn list_projects(app: AppHandle) -> Result<Vec<ProjectSummary>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::projects::list_projects(&data_dir)).await
}

#[tauri::command]
pub async fn get_project(app: AppHandle, project_id: String) -> Result<ProjectSummary, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::projects::get_project(&data_dir, &project_id)).await
}

#[tauri::command]
pub async fn list_chapters(
    app: AppHandle,
    project_id: String,
) -> Result<Vec<ChapterSummary>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::projects::list_chapters(&data_dir, &project_id)).await
}

#[tauri::command]
pub async fn delete_project(app: AppHandle, project_id: String) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::projects::delete_project(&data_dir, &project_id)).await
}

#[tauri::command]
pub async fn get_project_cover(
    app: AppHandle,
    project_id: String,
) -> Result<Option<CoverImage>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::projects::get_cover(&data_dir, &project_id)).await
}

#[tauri::command]
pub async fn get_chapter(
    app: AppHandle,
    project_id: String,
    chapter_id: String,
) -> Result<ChapterContent, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::workspace::get_chapter(&data_dir, &project_id, &chapter_id))
        .await
}

#[tauri::command]
pub async fn save_translation(
    app: AppHandle,
    block_id: String,
    target_text: Option<String>,
    status: String,
    expected_revision: i64,
) -> Result<SaveResult, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::workspace::save_translation(
            &data_dir,
            SaveInput {
                block_id,
                target_text,
                status,
                expected_revision,
            },
        )
    })
    .await
}

#[tauri::command]
pub async fn get_last_chapter(
    app: AppHandle,
    project_id: String,
) -> Result<Option<String>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::workspace::get_last_chapter(&data_dir, &project_id)).await
}

#[tauri::command]
pub async fn update_project_metadata(
    app: AppHandle,
    project_id: String,
    translated_title: Option<String>,
    target_language: Option<String>,
    source_language: Option<String>,
) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::workspace::update_project_metadata(
            &data_dir,
            &project_id,
            translated_title,
            target_language,
            source_language,
        )
    })
    .await
}

#[tauri::command]
pub async fn review_export(app: AppHandle, project_id: String) -> Result<ExportReview, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::export::review_export(&data_dir, &project_id)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn export_epub(
    app: AppHandle,
    project_id: String,
    destination: String,
    mode: String,
    title: Option<String>,
    language: Option<String>,
    include_original: Option<bool>,
    format: Option<String>,
) -> Result<ExportOutcome, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::export::export_epub(
            &data_dir,
            services::export::ExportRequest {
                project_id,
                destination: std::path::PathBuf::from(destination),
                mode,
                title,
                language,
                include_original: include_original.unwrap_or(true),
                format: format.unwrap_or_else(|| "epub".into()),
            },
        )
    })
    .await
}

/// Exports the untranslated source book as EPUB (exact copy) or KFX.
#[tauri::command]
pub async fn export_original(
    app: AppHandle,
    project_id: String,
    destination: String,
    format: String,
) -> Result<ExportOutcome, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::export::export_original(
            &data_dir,
            services::export::OriginalExportRequest {
                project_id,
                destination: std::path::PathBuf::from(destination),
                format,
            },
        )
    })
    .await
}

#[tauri::command]
pub async fn save_rich_translation(
    app: AppHandle,
    block_id: String,
    target_html: Option<String>,
    status: String,
    expected_revision: i64,
) -> Result<SaveResult, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::workspace::save_rich_translation(
            &data_dir,
            block_id,
            target_html,
            status,
            expected_revision,
        )
    })
    .await
}

#[tauri::command]
pub async fn save_chapter_document(
    app: AppHandle,
    chapter_id: String,
    html: Option<String>,
    status: String,
    expected_revision: i64,
) -> Result<SaveResult, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::workspace::save_chapter_document(
            &data_dir,
            &chapter_id,
            html,
            &status,
            expected_revision,
        )
    })
    .await
}

#[tauri::command]
pub async fn validate_chapter_html(html: String) -> Result<String, AppError> {
    run_blocking(move || crate::epub::rich_text::validate_document(&html).map(|(html, _)| html))
        .await
}

/// AI provider settings (settings-only slice): no book content is involved.
#[tauri::command]
pub async fn list_ai_providers(app: AppHandle) -> Result<AiProviderList, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai::list_ai_providers(&data_dir)).await
}

#[tauri::command]
pub async fn check_ai_cli(app: AppHandle, provider_id: String) -> Result<CliCheckResult, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai::check_ai_cli(&data_dir, &provider_id)).await
}

#[tauri::command]
pub async fn save_ai_custom_provider(
    app: AppHandle,
    protocol: Option<String>,
    id: Option<String>,
    name: String,
    base_url: String,
    api_key: Option<String>,
    model: String,
    context_window: Option<u32>,
    max_output_tokens: Option<u32>,
    prompt_style: Option<String>,
) -> Result<CustomProviderSummary, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::ai::save_ai_custom_provider(
            &data_dir,
            services::ai::SaveCustomInput {
                protocol: protocol.unwrap_or_else(|| "openai".into()),
                id,
                name,
                base_url,
                api_key,
                model,
                context_window,
                max_output_tokens,
                prompt_style,
            },
        )
    })
    .await
}

/// Models Sagar knows by ID, with their trained limits. Static data only.
#[tauri::command]
pub fn list_known_ai_models() -> Vec<crate::domain::KnownModel> {
    crate::domain::KNOWN_MODELS.to_vec()
}

#[tauri::command]
pub async fn delete_ai_custom_provider(app: AppHandle, id: String) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai::delete_ai_custom_provider(&data_dir, &id)).await
}

#[tauri::command]
pub async fn test_ai_custom_provider(
    app: AppHandle,
    id: String,
) -> Result<CustomTestResult, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai::test_ai_custom_provider(&data_dir, &id)).await
}

/// Asks the provider's server for its context window and saves the answer.
/// Sends no book content.
#[tauri::command]
pub async fn detect_ai_custom_limits(
    app: AppHandle,
    id: String,
) -> Result<services::ai_limits::LimitDetection, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai_limits::detect_custom_limits(&data_dir, &id)).await
}

/// Translation model catalog + persisted selection (selection only; no
/// translation runs and no book content is involved).
#[tauri::command]
pub async fn list_translation_models(
    app: AppHandle,
    agent: String,
    refresh: Option<bool>,
) -> Result<TranslationModelList, AppError> {
    let data_dir = app_data_dir(&app)?;
    let refresh = refresh.unwrap_or(false);
    run_blocking(move || services::ai::list_translation_models(&data_dir, &agent, refresh)).await
}

#[tauri::command]
pub async fn get_translation_selection(
    app: AppHandle,
) -> Result<Option<TranslationSelection>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai::get_translation_selection(&data_dir)).await
}

#[tauri::command]
pub async fn set_translation_selection(
    app: AppHandle,
    agent: String,
    model: String,
    reasoning_effort: Option<String>,
) -> Result<TranslationSelection, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::ai::set_translation_selection(
            &data_dir,
            &agent,
            &model,
            reasoning_effort.as_deref(),
        )
    })
    .await
}

/// AI translation proposals (assist slice). The run executes the user's chosen
/// local CLI with the chapter text after explicit consent; the saved draft is
/// never modified — the frontend inserts the proposal only on confirmation.
#[tauri::command]
pub async fn start_ai_translation(
    app: AppHandle,
    chapter_id: String,
    agent: String,
    model: String,
    consent: bool,
    previous_output: Option<String>,
    current_instructions: Option<String>,
    reasoning_effort: Option<String>,
    improve_html: Option<String>,
) -> Result<AiTranslationStart, AppError> {
    let data_dir = app_data_dir(&app)?;
    let emitter = app.clone();
    run_blocking(move || {
        services::ai_translate::start_ai_translation(
            &data_dir,
            services::ai_translate::StartTranslationInput {
                chapter_id,
                agent,
                model,
                consent,
                previous_output,
                current_instructions,
                reasoning_effort,
                improve_html,
            },
            move |event: AiTranslationEvent| {
                let _ = emitter.emit("ai-translation-event", event);
            },
        )
    })
    .await
}

/// What a whole-chapter AI run will send, for the dialog before Generate.
/// Reads the chapter and provider settings only; nothing is sent.
#[tauri::command]
pub async fn plan_ai_translation(
    app: AppHandle,
    chapter_id: String,
    agent: String,
    current_instructions: Option<String>,
) -> Result<AiRunPlan, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::ai_translate::plan_ai_translation(
            &data_dir,
            &chapter_id,
            &agent,
            current_instructions.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn cancel_ai_translation(job_id: String) -> Result<(), AppError> {
    services::ai_translate::cancel_ai_translation(&job_id)
}

/// AI HTML repair. The run sends the user's current draft HTML to the chosen
/// local CLI after explicit consent; the saved draft is never modified — the
/// frontend fills the fixed HTML only on confirmation.
#[tauri::command]
pub async fn start_ai_html_fix(
    app: AppHandle,
    chapter_id: String,
    html: String,
    agent: String,
    model: String,
    consent: bool,
    reasoning_effort: Option<String>,
) -> Result<crate::domain::AiHtmlFixStart, AppError> {
    let data_dir = app_data_dir(&app)?;
    let emitter = app.clone();
    run_blocking(move || {
        services::ai_translate::start_ai_html_fix(
            &data_dir,
            services::ai_translate::StartHtmlFixInput {
                chapter_id,
                html,
                agent,
                model,
                consent,
                reasoning_effort,
            },
            move |event: crate::domain::AiHtmlFixEvent| {
                let _ = emitter.emit("ai-html-fix-event", event);
            },
        )
    })
    .await
}

/// Writing-assistant chat about the open chapter. Each message is an explicit
/// run with the user's chosen AI tool; the saved draft is never modified —
/// the frontend applies a revised chapter only on request.
#[tauri::command]
pub async fn start_ai_chat(
    app: AppHandle,
    input: services::ai_chat::StartChatInput,
) -> Result<services::ai_chat::ChatStart, AppError> {
    let data_dir = app_data_dir(&app)?;
    let emitter = app.clone();
    run_blocking(move || {
        services::ai_chat::start_ai_chat(&data_dir, input, move |event| {
            let _ = emitter.emit("ai-chat-event", event);
        })
    })
    .await
}

#[tauri::command]
pub async fn list_chat_messages(
    app: AppHandle,
    chapter_id: String,
) -> Result<Vec<services::ai_chat::ChatMessageView>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai_chat::list_messages(&data_dir, &chapter_id)).await
}

#[tauri::command]
pub async fn clear_chat_messages(app: AppHandle, chapter_id: String) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai_chat::clear_messages(&data_dir, &chapter_id)).await
}

#[tauri::command]
pub async fn set_chat_message_applied(
    app: AppHandle,
    message_id: String,
    applied: Option<services::ai_chat::AppliedView>,
) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::ai_chat::set_applied(&data_dir, &message_id, applied)).await
}

#[tauri::command]
pub async fn get_book_settings(
    app: AppHandle,
    project_id: String,
) -> Result<services::book_settings::BookSettings, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::book_settings::get(&data_dir, &project_id)).await
}
#[tauri::command]
pub async fn list_book_names(
    app: AppHandle,
    project_id: String,
) -> Result<services::book_names::BookNameList, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::book_names::list(&data_dir, &project_id)).await
}
#[tauri::command]
pub async fn save_book_name(
    app: AppHandle,
    project_id: String,
    name: services::book_names::BookNameInput,
) -> Result<services::book_names::BookName, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::book_names::save(&data_dir, &project_id, name)).await
}
#[tauri::command]
pub async fn delete_book_name(
    app: AppHandle,
    project_id: String,
    name_id: String,
) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::book_names::delete(&data_dir, &project_id, &name_id)).await
}
#[tauri::command]
pub async fn set_collect_book_names(
    app: AppHandle,
    project_id: String,
    enabled: bool,
) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::book_names::set_collect(&data_dir, &project_id, enabled)).await
}
#[tauri::command]
pub async fn save_book_settings(
    app: AppHandle,
    project_id: String,
    settings: services::book_settings::BookSettings,
) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::book_settings::save(&data_dir, &project_id, settings)).await
}

#[tauri::command]
pub async fn list_stylesheets(
    app: AppHandle,
    project_id: String,
) -> Result<Vec<services::stylesheets::StylesheetSummary>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::stylesheets::list(&data_dir, &project_id)).await
}

#[tauri::command]
pub async fn get_stylesheet(
    app: AppHandle,
    project_id: String,
    href: String,
) -> Result<services::stylesheets::StylesheetContent, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::stylesheets::read(&data_dir, &project_id, &href)).await
}

#[tauri::command]
pub async fn save_stylesheet(
    app: AppHandle,
    project_id: String,
    href: String,
    css: String,
) -> Result<services::stylesheets::StylesheetContent, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::stylesheets::save(&data_dir, &project_id, &href, &css)).await
}

#[tauri::command]
pub async fn reset_stylesheet(
    app: AppHandle,
    project_id: String,
    href: String,
) -> Result<services::stylesheets::StylesheetContent, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::stylesheets::reset(&data_dir, &project_id, &href)).await
}

#[tauri::command]
pub async fn list_translation_skills(
    app: AppHandle,
) -> Result<Vec<services::skills::SkillSummary>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || Ok(services::skills::list(&data_dir))).await
}

#[tauri::command]
pub async fn get_translation_skill(
    app: AppHandle,
    skill_id: String,
) -> Result<services::skills::Skill, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::skills::get(&data_dir, skill_id.trim()).ok_or_else(|| {
            AppError::new(
                "skill_not_found",
                "This translation skill is no longer available.",
            )
        })
    })
    .await
}

#[tauri::command]
pub async fn get_translation_skill_source(
    app: AppHandle,
    skill_id: String,
) -> Result<String, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::skills::source(&data_dir, skill_id.trim())).await
}

#[tauri::command]
pub async fn import_translation_skill(
    app: AppHandle,
    path: String,
    replace: bool,
) -> Result<services::skills::SkillSummary, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::skills::import(&data_dir, std::path::Path::new(&path), replace))
        .await
}

#[tauri::command]
pub async fn save_translation_skill(
    app: AppHandle,
    skill_id: String,
    text: String,
) -> Result<services::skills::SkillSummary, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::skills::save(&data_dir, skill_id.trim(), &text)).await
}

#[tauri::command]
pub async fn duplicate_translation_skill(
    app: AppHandle,
    skill_id: String,
) -> Result<services::skills::SkillSummary, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::skills::duplicate(&data_dir, skill_id.trim())).await
}

#[tauri::command]
pub async fn translation_skill_usage(app: AppHandle, skill_id: String) -> Result<usize, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::skills::usage(&data_dir, skill_id.trim())).await
}

/// Deletes an imported skill and removes its unchanged CLI installs. Returns
/// the CLIs that still have a copy because it was changed outside Sagar.
#[tauri::command]
pub async fn delete_translation_skill(
    app: AppHandle,
    skill_id: String,
) -> Result<Vec<String>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        let id = skill_id.trim();
        services::skills::delete(&data_dir, id)?;
        Ok(match services::skill_install::Roots::current() {
            Ok(roots) => services::skill_install::uninstall_everywhere(&data_dir, &roots, id),
            Err(_) => Vec::new(),
        })
    })
    .await
}

#[tauri::command]
pub async fn list_skill_installs(
    app: AppHandle,
    skill_id: String,
) -> Result<Vec<services::skill_install::SkillInstall>, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        let roots = services::skill_install::Roots::current()?;
        let detected = services::ai::detected_clis();
        services::skill_install::list(&data_dir, &roots, &detected, skill_id.trim())
    })
    .await
}

#[tauri::command]
pub async fn install_skill(
    app: AppHandle,
    skill_id: String,
    provider_id: String,
    force: bool,
) -> Result<services::skill_install::InstallStatus, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        let roots = services::skill_install::Roots::current()?;
        services::skill_install::install(&data_dir, &roots, skill_id.trim(), &provider_id, force)
    })
    .await
}

#[tauri::command]
pub async fn uninstall_skill(
    app: AppHandle,
    skill_id: String,
    provider_id: String,
    force: bool,
) -> Result<services::skill_install::InstallStatus, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        let roots = services::skill_install::Roots::current()?;
        services::skill_install::uninstall(&data_dir, &roots, skill_id.trim(), &provider_id, force)
    })
    .await
}

#[tauri::command]
pub async fn delete_ai_selection_run(
    app: AppHandle,
    chapter_id: String,
    run_id: String,
) -> Result<(), AppError> {
    let dir = app_data_dir(&app)?;
    run_blocking(move || services::ai_selection::delete_run(&dir, &chapter_id, &run_id)).await
}

/// Font discovery runs off the UI thread and returns family names only.
#[tauri::command]
pub async fn list_system_fonts() -> Result<Vec<String>, AppError> {
    run_blocking(|| Ok(services::fonts::list_system_fonts())).await
}

#[tauri::command]
pub fn start_content_server(
    app: AppHandle,
    server: tauri::State<'_, services::content_server::ContentServer>,
    config: services::content_server::Config,
) -> Result<services::content_server::Status, AppError> {
    server.start(app_data_dir(&app)?, config)
}
#[tauri::command]
pub fn stop_content_server(
    server: tauri::State<'_, services::content_server::ContentServer>,
) -> Result<services::content_server::Status, AppError> {
    server.stop()
}
#[tauri::command]
pub fn content_server_status(
    server: tauri::State<'_, services::content_server::ContentServer>,
) -> Result<services::content_server::Status, AppError> {
    server.status()
}

#[tauri::command]
pub async fn sharing_sign_in(
    app: AppHandle,
    state: tauri::State<'_, services::sharing::SharingSession>,
) -> Result<serde_json::Value, AppError> {
    services::sharing::sign_in(&app, &state).await
}

#[tauri::command]
pub async fn sharing_request(
    app: AppHandle,
    state: tauri::State<'_, services::sharing::SharingSession>,
    operation: services::sharing::Operation,
) -> Result<serde_json::Value, AppError> {
    services::sharing::request(app_data_dir(&app)?, &state, operation).await
}

#[tauri::command]
pub fn sharing_availability() -> services::sharing::Availability {
    services::sharing::availability()
}

#[tauri::command]
pub fn sharing_cancel_sign_in(state: tauri::State<'_, services::sharing::SharingSession>) {
    state.cancel_sign_in();
}

/// On-device models: what is downloaded and whether this build includes the
/// engine. Reads local state only.
#[tauri::command]
pub async fn list_local_models(
    app: AppHandle,
) -> Result<services::local_mt::LocalModelList, AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || Ok(services::local_mt::list_local_models(&data_dir))).await
}

/// Starts downloading an on-device model. Progress arrives as
/// `local-model-download` events.
#[tauri::command]
pub async fn start_local_model_download(app: AppHandle, id: String) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    let emitter = app.clone();
    run_blocking(move || {
        services::local_mt::start_download(&data_dir, &id, move |event| {
            let _ = emitter.emit("local-model-download", event);
        })
    })
    .await
}

#[tauri::command]
pub async fn cancel_local_model_download(id: String) -> Result<(), AppError> {
    run_blocking(move || services::local_mt::cancel_download(&id)).await
}

/// Copies a model file the user chose into app storage after checking its
/// checksum. The chosen file is only read.
#[tauri::command]
pub async fn import_local_model(app: AppHandle, id: String, path: String) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || {
        services::local_mt::import_local_model(&data_dir, &id, std::path::Path::new(&path))
    })
    .await
}

#[tauri::command]
pub async fn delete_local_model(app: AppHandle, id: String) -> Result<(), AppError> {
    let data_dir = app_data_dir(&app)?;
    run_blocking(move || services::local_mt::delete_local_model(&data_dir, &id)).await
}
