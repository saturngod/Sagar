//! Original books: create, write chapters, reorganize, export EPUB and KFX.

use std::path::PathBuf;

use sagar_lib::epub;
use sagar_lib::services::{self, authoring::NewBookInput, export::ExportRequest};

fn tempdir() -> PathBuf {
    tempfile::tempdir().expect("temp dir").keep()
}

fn new_book(data_dir: &std::path::Path) -> sagar_lib::domain::ImportResult {
    services::authoring::create_book(
        data_dir,
        NewBookInput {
            title: "  မြို့ငယ်   ပုံပြင်များ ".into(),
            author: Some("Ma Hla".into()),
            language: "my".into(),
            source_language: None,
            first_chapter_title: "အခန်း ၁".into(),
        },
    )
    .expect("create book")
}

fn write(data_dir: &std::path::Path, chapter_id: &str, html: &str, status: &str) {
    let revision = {
        let conn = services::workspace::open_db(data_dir).expect("db");
        sagar_lib::storage::documents::load(&conn, chapter_id)
            .expect("load")
            .revision
    };
    services::workspace::save_chapter_document(
        data_dir,
        chapter_id,
        Some(html.into()),
        status,
        revision,
    )
    .expect("save");
}

fn export(
    data_dir: &std::path::Path,
    project_id: &str,
    out: &std::path::Path,
    format: &str,
) -> sagar_lib::domain::ExportOutcome {
    services::export::export_epub(
        data_dir,
        ExportRequest {
            project_id: project_id.into(),
            destination: out.into(),
            mode: "completed".into(),
            title: None,
            language: None,
            include_original: true,
            format: format.into(),
        },
    )
    .expect("export")
}

#[test]
fn creates_an_original_book_with_one_empty_chapter() {
    let data_dir = tempdir();
    let created = new_book(&data_dir);
    assert_eq!(created.project.kind, "original");
    assert_eq!(created.project.title, "မြို့ငယ် ပုံပြင်များ");
    assert_eq!(created.project.target_language, "my");
    assert_eq!(created.chapters.len(), 1);
    assert_eq!(created.chapters[0].title, "အခန်း ၁");

    let content =
        services::workspace::get_chapter(&data_dir, &created.project.id, &created.chapters[0].id)
            .expect("chapter opens in the workspace");
    assert!(content.blocks.is_empty());

    let snapshot =
        services::workspace::snapshot_path(&data_dir, &created.project.id).expect("path");
    let parsed = epub::inspect(&snapshot).expect("skeleton parses");
    assert_eq!(parsed.chapters.len(), 1);
}

#[test]
fn rejects_blank_titles_and_bad_language() {
    let data_dir = tempdir();
    let error = services::authoring::create_book(
        &data_dir,
        NewBookInput {
            title: "   ".into(),
            author: None,
            language: "en".into(),
            source_language: None,
            first_chapter_title: "Chapter 1".into(),
        },
    )
    .expect_err("blank title");
    assert_eq!(error.code, "invalid_title");
    let error = services::authoring::create_book(
        &data_dir,
        NewBookInput {
            title: "Book".into(),
            author: None,
            language: "en US".into(),
            source_language: None,
            first_chapter_title: "Chapter 1".into(),
        },
    )
    .expect_err("bad language");
    assert_eq!(error.code, "invalid_language");
}

#[test]
fn chapters_can_be_added_renamed_moved_and_deleted() {
    let data_dir = tempdir();
    let created = new_book(&data_dir);
    let project = created.project.id.as_str();
    let first = created.chapters[0].id.clone();

    let added = services::authoring::add_chapter(&data_dir, project, "Three", None).expect("add");
    let third = added.chapter_id.clone().expect("new id");
    let added =
        services::authoring::add_chapter(&data_dir, project, "Two", Some(&first)).expect("insert");
    let second = added.chapter_id.clone().expect("new id");
    let titles: Vec<_> = added.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["အခန်း ၁", "Two", "Three"]);
    let indexes: Vec<_> = added.chapters.iter().map(|c| c.spine_index).collect();
    assert_eq!(indexes, [0, 1, 2]);

    write(
        &data_dir,
        &second,
        "<h1>Two</h1><p>Second text</p>",
        "draft",
    );

    let renamed = services::authoring::rename_chapter(&data_dir, project, &second, "  Second  ")
        .expect("rename");
    assert_eq!(renamed.chapters[1].title, "Second");

    let moved = services::authoring::move_chapter(&data_dir, project, &third, -1).expect("move");
    let order: Vec<_> = moved.chapters.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(order, [first.as_str(), third.as_str(), second.as_str()]);
    // Moving past the end is a no-op, not an error.
    services::authoring::move_chapter(&data_dir, project, &second, 1).expect("clamped move");

    // The skeleton follows the database order and titles.
    let snapshot = services::workspace::snapshot_path(&data_dir, project).expect("path");
    let parsed = epub::inspect(&snapshot).expect("parse");
    let titles: Vec<_> = parsed.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["အခန်း ၁", "Three", "Second"]);

    // Saved text survives renames and moves.
    let conn = services::workspace::open_db(&data_dir).expect("db");
    let saved = sagar_lib::storage::documents::load(&conn, &second).expect("doc");
    assert!(saved.html.unwrap_or_default().contains("Second text"));
    drop(conn);

    let deleted = services::authoring::delete_chapter(&data_dir, project, &third).expect("delete");
    assert_eq!(deleted.chapters.len(), 2);
    assert_eq!(deleted.chapter_id.as_deref(), Some(first.as_str()));
    services::authoring::delete_chapter(&data_dir, project, &second).expect("delete");
    let error = services::authoring::delete_chapter(&data_dir, project, &first)
        .expect_err("last chapter stays");
    assert_eq!(error.code, "last_chapter");
}

#[test]
fn imported_books_cannot_change_chapters() {
    let data_dir = tempdir();
    let created = new_book(&data_dir);
    let conn = services::workspace::open_db(&data_dir).expect("db");
    conn.execute("UPDATE projects SET kind='translation'", [])
        .expect("kind");
    drop(conn);
    let error = services::authoring::add_chapter(&data_dir, &created.project.id, "X", None)
        .expect_err("rejected");
    assert_eq!(error.code, "not_original_book");
}

#[test]
fn exports_written_chapters_as_epub_and_kfx() {
    let data_dir = tempdir();
    let created = new_book(&data_dir);
    let project = created.project.id.as_str();
    let first = created.chapters[0].id.clone();
    let second = services::authoring::add_chapter(&data_dir, project, "Chapter Two", None)
        .expect("add")
        .chapter_id
        .expect("id");
    write(
        &data_dir,
        &first,
        "<h1>အခန်း ၁</h1><p>မင်္ဂလာပါ <em>world</em> &amp; friends.</p>",
        "reviewed",
    );
    write(
        &data_dir,
        &second,
        "<h2>Chapter Two</h2><p>The end.</p>",
        "reviewed",
    );

    let out_dir = tempdir();
    let epub_path = out_dir.join("book.epub");
    let outcome = export(&data_dir, project, &epub_path, "epub");
    assert_eq!(outcome.mode, "completed");
    assert_eq!(outcome.chapters_exported, 2);

    let reopened = epub::inspect(&epub_path).expect("exported book reopens");
    assert_eq!(reopened.metadata.title.as_deref(), Some("မြို့ငယ် ပုံပြင်များ"));
    assert_eq!(reopened.metadata.author.as_deref(), Some("Ma Hla"));
    assert_eq!(reopened.metadata.language.as_deref(), Some("my"));
    let titles: Vec<_> = reopened.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["အခန်း ၁", "Chapter Two"]);
    let text: String = reopened.chapters[0]
        .blocks
        .iter()
        .map(|b| b.source_plain_text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("မင်္ဂလာပါ world & friends."), "{text}");
    epub::export::validate_output(&epub_path).expect("valid");

    let kfx_path = out_dir.join("book.kfx");
    export(&data_dir, project, &kfx_path, "kfx");
    let kfx = std::fs::read(&kfx_path).expect("kfx written");
    assert!(kfx.starts_with(b"CONT"), "KFX container signature");
}

#[test]
fn completed_export_requires_finished_chapters() {
    let data_dir = tempdir();
    let created = new_book(&data_dir);
    write(&data_dir, &created.chapters[0].id, "<p>Draft</p>", "draft");
    let error = services::export::export_epub(
        &data_dir,
        ExportRequest {
            project_id: created.project.id.clone(),
            destination: tempdir().join("x.epub"),
            mode: "completed".into(),
            title: None,
            language: None,
            include_original: true,
            format: "epub".into(),
        },
    )
    .expect_err("blocked");
    assert_eq!(error.code, "export_blocked");
}

fn png_file(dir: &std::path::Path, name: &str) -> PathBuf {
    // 1×1 PNG.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8,
        0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let path = dir.join(name);
    std::fs::write(&path, PNG).expect("png");
    path
}

#[test]
fn added_images_are_listed_used_and_exported() {
    let data_dir = tempdir();
    let created = new_book(&data_dir);
    let project = created.project.id.as_str();
    let files = tempdir();
    let added = services::resources::add_resources(
        &data_dir,
        project,
        &[
            png_file(&files, "Cover Art.png"),
            png_file(&files, "Cover Art.png"),
        ],
    )
    .expect("add");
    let hrefs: Vec<_> = added.iter().map(|r| r.href.as_str()).collect();
    assert_eq!(
        hrefs,
        ["OEBPS/images/cover-art.png", "OEBPS/images/cover-art-2.png"]
    );

    let listed = services::resources::list_resources(&data_dir, project).expect("list");
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .all(|r| r.origin == "added" && r.media_type == "image/png")
    );

    // Not an image: rejected, nothing added.
    let text = files.join("notes.png");
    std::fs::write(&text, b"hello").expect("write");
    let error = services::resources::add_resources(&data_dir, project, &[text]).expect_err("bad");
    assert_eq!(error.code, "invalid_image");
    assert_eq!(
        services::resources::list_resources(&data_dir, project)
            .unwrap()
            .len(),
        2
    );

    let chapter = &created.chapters[0].id;
    write(
        &data_dir,
        chapter,
        "<p>Look:</p><p><img src=\"../images/cover-art.png\" alt=\"Cover\"/></p>",
        "reviewed",
    );
    let error =
        services::resources::delete_resource(&data_dir, project, "OEBPS/images/cover-art.png")
            .expect_err("in use");
    assert_eq!(error.code, "resource_in_use");
    services::resources::delete_resource(&data_dir, project, "OEBPS/images/cover-art-2.png")
        .expect("unused image is removed");

    let out = tempdir().join("book.epub");
    export(&data_dir, project, &out, "epub");
    epub::export::validate_output(&out).expect("valid");
    let file = std::fs::File::open(&out).expect("open");
    let mut zip = zip::ZipArchive::new(file).expect("zip");
    assert!(zip.by_name("OEBPS/images/cover-art.png").is_ok());
    assert!(zip.by_name("OEBPS/images/cover-art-2.png").is_err());
    let mut opf = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("OEBPS/content.opf").unwrap(), &mut opf)
        .unwrap();
    assert!(opf.contains("href=\"images/cover-art.png\""), "{opf}");
    assert!(opf.contains("media-type=\"image/png\""));

    let kfx = tempdir().join("book.kfx");
    export(&data_dir, project, &kfx, "kfx");
}

#[test]
fn book_files_cannot_be_removed_as_resources() {
    let data_dir = tempdir();
    let created = new_book(&data_dir);
    let error = services::resources::delete_resource(
        &data_dir,
        &created.project.id,
        "OEBPS/styles/book.css",
    )
    .expect_err("not an added resource");
    assert_eq!(error.code, "resource_not_found");
}
