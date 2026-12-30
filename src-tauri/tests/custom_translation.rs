//! Custom translations: the user adds the chapters and their original text,
//! then translates and exports like an imported book.

use std::path::Path;

use sagar_lib::domain::ImportResult;
use sagar_lib::epub::{self, archive::SafeArchive};
use sagar_lib::security::ArchiveLimits;
use sagar_lib::services::{
    ai_selection,
    authoring::{self, NewBookInput},
    export::{self, ExportRequest, OriginalExportRequest},
    workspace,
};
use sagar_lib::storage::ai_selection as runs;

const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn new_book(data: &Path) -> ImportResult {
    authoring::create_book(
        data,
        NewBookInput {
            title: "The Lake".into(),
            author: Some("A. Writer".into()),
            language: "my".into(),
            source_language: Some("en".into()),
            first_chapter_title: "Chapter 1".into(),
        },
    )
    .expect("create")
}

fn save_source(data: &Path, chapter: &str, html: &str) {
    let conn = workspace::open_db(data).expect("db");
    let revision = sagar_lib::storage::authoring::load_source(&conn, chapter)
        .expect("source")
        .revision;
    authoring::save_chapter_source(data, chapter, Some(html), revision).expect("save source");
}

fn translate(data: &Path, chapter: &str, html: &str) {
    let conn = workspace::open_db(data).expect("db");
    let revision = sagar_lib::storage::documents::load(&conn, chapter)
        .expect("draft")
        .revision;
    workspace::save_chapter_document(data, chapter, Some(html.into()), "reviewed", revision)
        .expect("save translation");
}

fn entry(book: &Path, name: &str) -> String {
    let mut archive = SafeArchive::open(book, &ArchiveLimits::default()).expect("open");
    String::from_utf8(archive.read_entry(name).expect("entry")).expect("utf-8")
}

#[test]
fn entered_original_reads_like_an_imported_chapter() {
    let dir = tempfile::tempdir().expect("dir");
    let data = dir.path();
    let book = new_book(data);
    assert_eq!(book.project.kind, "custom_translation");
    assert_eq!(book.project.source_language.as_deref(), Some("en"));
    assert_eq!(book.project.target_language, "my");
    let chapter = &book.chapters[0];

    let empty = workspace::get_chapter(data, &book.project.id, &chapter.id).expect("open");
    assert_eq!(empty.source.expect("editable original").html, None);

    save_source(data, &chapter.id, "<h1>One</h1><p>The lake was still.</p>");
    let content = workspace::get_chapter(data, &book.project.id, &chapter.id).expect("open");
    assert!(
        content
            .source_document
            .contains("<p>The lake was still.</p>")
    );
    assert!(content.preview_html.contains("The lake was still."));
    assert_eq!(content.source.expect("original").revision, 1);
    // The translation side is untouched.
    assert_eq!(content.document.html, None);

    let stale = authoring::save_chapter_source(data, &chapter.id, Some("<p>old</p>"), 0)
        .expect_err("stale revision");
    assert_eq!(stale.code, "revision_conflict");
}

#[test]
fn chapters_keep_their_original_when_added_moved_and_deleted() {
    let dir = tempfile::tempdir().expect("dir");
    let data = dir.path();
    let book = new_book(data);
    let project = book.project.id.as_str();
    let first = book.chapters[0].id.clone();
    save_source(data, &first, "<p>First text</p>");
    let second = authoring::add_chapter(data, project, "Chapter 2", None)
        .expect("add")
        .chapter_id
        .expect("id");
    save_source(data, &second, "<p>Second text</p>");
    let moved = authoring::move_chapter(data, project, &second, -1).expect("move");
    assert_eq!(moved.chapters[0].id, second);
    let snapshot = workspace::snapshot_path(data, project).expect("snapshot");
    let parsed = epub::inspect(&snapshot).expect("valid book");
    assert_eq!(parsed.chapters[0].title, "Chapter 2");
    assert!(entry(&snapshot, &moved.chapters[0].resource_href).contains("Second text"));
    assert!(entry(&snapshot, &moved.chapters[1].resource_href).contains("First text"));

    authoring::delete_chapter(data, project, &second).expect("delete");
    let content = workspace::get_chapter(data, project, &first).expect("open");
    assert!(content.source_document.contains("First text"));
}

#[test]
fn exports_the_translation_and_the_original() {
    let dir = tempfile::tempdir().expect("dir");
    let data = dir.path();
    let book = new_book(data);
    let project = book.project.id.as_str();
    let chapter = &book.chapters[0];
    // The same picture in the original and its translation.
    save_source(
        data,
        &chapter.id,
        &format!("<p>The lake.</p><p><img src=\"{PNG}\" alt=\"Lake\"/></p>"),
    );
    translate(
        data,
        &chapter.id,
        &format!("<p>ရေကန်</p><p><img src=\"{PNG}\" alt=\"ရေကန်\"/></p>"),
    );

    let original = data.join("original.epub");
    export::export_original(
        data,
        OriginalExportRequest {
            project_id: project.into(),
            destination: original.clone(),
            format: "epub".into(),
        },
    )
    .expect("export original");
    epub::export::validate_output(&original).expect("valid original");
    assert!(entry(&original, &chapter.resource_href).contains("The lake."));
    assert!(entry(&original, "OEBPS/content.opf").contains("<dc:language>en</dc:language>"));

    for format in ["epub", "kfx"] {
        let out = data.join(format!("translated.{format}"));
        let outcome = export::export_epub(
            data,
            ExportRequest {
                project_id: project.into(),
                destination: out.clone(),
                mode: "completed".into(),
                title: None,
                language: None,
                include_original: true,
                format: format.into(),
            },
        )
        .expect("export");
        assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
        if format == "epub" {
            let text = entry(&out, &chapter.resource_href);
            assert!(text.contains("ရေကန်") && !text.contains("The lake."));
            assert!(entry(&out, "OEBPS/content.opf").contains(">my<"));
        }
    }
}

#[test]
fn editing_the_original_drops_only_results_for_changed_text() {
    let dir = tempfile::tempdir().expect("dir");
    let data = dir.path();
    let book = new_book(data);
    let chapter = book.chapters[0].id.as_str();
    save_source(data, chapter, "<p>Keep me</p><p>Change me</p>");
    let units = ai_selection::load(data, chapter).expect("units").units;
    assert_eq!(units.len(), 2);

    // A finished result for each paragraph.
    let mut conn = workspace::open_db(data).expect("db");
    let selected = runs::units(&conn, chapter).expect("saved units");
    let config: runs::RunConfig = serde_json::from_value(serde_json::json!({
        "agent": "codex", "model": "m", "reasoningEffort": null, "sourceLanguage": "en",
        "targetLanguage": "my", "bookInstructions": "", "currentInstructions": "",
        "fingerprint": runs::source_fingerprint(&conn, &book.project.id).expect("fingerprint"),
        "projectId": book.project.id, "resourceHref": book.chapters[0].resource_href,
    }))
    .expect("config");
    let run = runs::create_run(&mut conn, chapter, &config, &selected).expect("run");
    for item in runs::items(&conn, &run).expect("items") {
        runs::set_item(&conn, &item.id, "ready", Some("<p>ပြီး</p>")).expect("ready");
    }

    save_source(data, chapter, "<h2>New</h2><p>Keep me</p><p>Changed</p>");
    let state = ai_selection::load(data, chapter).expect("after edit");
    let texts: Vec<_> = state
        .units
        .iter()
        .map(|unit| (unit.text.as_str(), unit.has_proposal))
        .collect();
    assert_eq!(
        texts,
        [("New", false), ("Keep me", true), ("Changed", false)]
    );
    assert_eq!(state.runs[0].items.len(), 1);
    assert_eq!(state.units[1].id, units[0].id);
    assert_eq!(
        runs::source_fingerprint(&conn, &book.project.id).expect("fingerprint"),
        config.fingerprint,
        "saved results stay usable"
    );
}

#[test]
fn only_custom_translations_accept_original_text() {
    let dir = tempfile::tempdir().expect("dir");
    let data = dir.path();
    let own = authoring::create_book(
        data,
        NewBookInput {
            title: "Mine".into(),
            author: None,
            language: "my".into(),
            source_language: None,
            first_chapter_title: "Chapter 1".into(),
        },
    )
    .expect("own book");
    assert_eq!(own.project.kind, "original");
    let error = authoring::save_chapter_source(data, &own.chapters[0].id, Some("<p>x</p>"), 0)
        .expect_err("read only");
    assert_eq!(error.code, "source_read_only");
    let content = workspace::get_chapter(data, &own.project.id, &own.chapters[0].id).expect("open");
    assert!(content.source.is_none());
}
