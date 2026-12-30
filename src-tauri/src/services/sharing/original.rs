//! Publishing original books (written in Sagar) to SagarNet.
//!
//! The writer fully manages the SagarNet copy: the book and each chapter is
//! public or private. Only the chapter's saved HTML is sent, with book images
//! inlined; the local project is never changed. SagarNet identifies the book
//! by the project ID and each chapter by its local chapter ID, so a lost link
//! or a retry finds the existing copy instead of creating a duplicate.

use std::path::{Path, PathBuf};

use base64::Engine;
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    checked_patiently, endpoint, failure, hex_digest, local_work, sharing_language,
    translation_html,
};
use crate::error::AppError;
use crate::services::authoring::KIND_ORIGINAL;
use crate::services::{book_settings, projects};

/// The longest book or chapter title SagarNet accepts.
const TITLE_LIMIT: usize = 300;
/// SagarNet's limits for an original book's author and description.
const AUTHOR_LIMIT: usize = 255;
const DESCRIPTION_LIMIT: usize = 10_000;
/// SagarNet accepts JPEG, PNG or WebP covers up to 2 MB.
const COVER_LIMIT: usize = 2 * 1024 * 1024;

/// What SagarNet last reported for one chapter, passed back unchanged by the UI.
#[derive(Debug, Clone, Deserialize)]
pub struct RemoteChapter {
    pub id: u64,
    pub revision: u64,
    pub content_sha256: String,
    pub title: String,
    pub position: i64,
    pub visibility: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OriginalOperation {
    /// The SagarNet copy of this book, or `null` when it was never published.
    OriginalStatus { project: String },
    /// Creates the SagarNet book when needed and updates its title, author,
    /// description, language, visibility and download formats from the local
    /// project. The cover is uploaded when SagarNet has none or it changed
    /// since `cover_sha256`, the hash this device last uploaded.
    OriginalPrepare {
        project: String,
        public: bool,
        /// Readers may download public chapters as EPUB / KFX. `None` keeps
        /// SagarNet's current setting.
        #[serde(default)]
        epub_downloads: Option<bool>,
        #[serde(default)]
        kfx_downloads: Option<bool>,
        #[serde(default)]
        cover_sha256: Option<String>,
    },
    /// Uploads one chapter's saved text, title, position and visibility. An
    /// unchanged chapter is not sent again.
    OriginalUploadChapter {
        project: String,
        book: u64,
        local_chapter: String,
        position: u32,
        public: bool,
        remote: Option<RemoteChapter>,
    },
    /// Removes a chapter from SagarNet only; the local chapter is unchanged.
    OriginalDeleteChapter { chapter: u64, revision: u64 },
    /// Removes the book and all its chapters from SagarNet only.
    OriginalDeleteBook { book: u64 },
}

fn visibility(public: bool) -> &'static str {
    if public { "public" } else { "private" }
}

fn title_for_sagarnet(title: &str) -> String {
    limited(title, TITLE_LIMIT)
}

fn limited(text: &str, limit: usize) -> String {
    text.trim().chars().take(limit).collect()
}

/// A cover SagarNet accepts, with the hash used to skip re-uploading it.
struct LocalCover {
    bytes: Vec<u8>,
    media_type: String,
    sha256: String,
}

/// Book metadata as Book Settings saves it, ready for SagarNet.
struct LocalBook {
    title: String,
    author: Option<String>,
    description: Option<String>,
    language: String,
    cover: Option<LocalCover>,
}

fn original_project(data_dir: &Path, project: &str) -> Result<(), AppError> {
    if projects::get_project(data_dir, project)?.kind != KIND_ORIGINAL {
        return Err(failure(
            "Only books written in Sagar can be published as original books.",
        ));
    }
    Ok(())
}

/// Title, author, description, language and cover of a local original book.
fn local_book(data_dir: &Path, project: &str) -> Result<LocalBook, AppError> {
    original_project(data_dir, project)?;
    let settings = book_settings::get(data_dir, project)?;
    let language = sharing_language(&settings.target_language)?;
    let optional = |text: &str, limit| Some(limited(text, limit)).filter(|text| !text.is_empty());
    let cover = projects::get_cover(data_dir, project)?
        .filter(|cover| {
            matches!(
                cover.media_type.as_str(),
                "image/jpeg" | "image/png" | "image/webp"
            )
        })
        .and_then(|cover| {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(cover.base64)
                .ok()?;
            (bytes.len() <= COVER_LIMIT).then(|| LocalCover {
                sha256: hex_digest(&Sha256::digest(&bytes)),
                bytes,
                media_type: cover.media_type,
            })
        });
    Ok(LocalBook {
        title: title_for_sagarnet(&settings.title),
        author: optional(&settings.author, AUTHOR_LIMIT),
        description: optional(&settings.description, DESCRIPTION_LIMIT),
        language,
        cover,
    })
}

/// The chapter's saved HTML (book images inlined) and title, or no HTML when
/// the chapter is empty.
fn local_chapter(
    data_dir: &Path,
    project: &str,
    chapter: &str,
) -> Result<(Option<String>, String), AppError> {
    original_project(data_dir, project)?;
    let title = projects::list_chapters(data_dir, project)?
        .into_iter()
        .find(|item| item.id == chapter)
        .map(|item| title_for_sagarnet(&item.title))
        .ok_or_else(|| failure("This chapter does not belong to the selected book."))?;
    let content = translation_html(data_dir, project, chapter)?.map(|(html, _)| html);
    if content.as_ref().is_some_and(|html| html.contains('\0')) {
        return Err(failure("A chapter must not contain null characters."));
    }
    Ok((content, title))
}

/// The owner's copy of a chapter in a book detail response.
fn existing_chapter(detail: &Value, client_chapter_id: &str) -> Option<RemoteChapter> {
    detail["chapters"]
        .as_array()?
        .iter()
        .find(|item| {
            item["client_chapter_id"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(client_chapter_id))
        })
        .and_then(|item| serde_json::from_value(item.clone()).ok())
}

/// Adds the reading page on the SagarNet website to a book detail response.
fn with_web_url(origin: &Url, mut book: Value) -> Value {
    if let Some(id) = book["id"].as_u64()
        && let Ok(url) = origin.join(&format!("/originals/{id}"))
    {
        book["web_url"] = json!(url.as_str());
    }
    book
}

async fn json_body(response: reqwest::Response) -> Result<Value, AppError> {
    response
        .json()
        .await
        .map_err(|_| failure("SagarNet returned an invalid response."))
}

/// Runs one original-book operation with an access token. The caller renews
/// the token and repeats the operation once when SagarNet answers 401; every
/// operation is safe to repeat.
pub(super) async fn run(
    client: &Client,
    origin: &Url,
    token: &str,
    data_dir: PathBuf,
    operation: &OriginalOperation,
) -> Result<Value, AppError> {
    let api = |path: &str| endpoint(origin, &format!("/api/v1/{path}"));
    match operation {
        OriginalOperation::OriginalStatus { project } => {
            let mine = json_body(
                checked_patiently(
                    client
                        .get(api("me/original-books")?)
                        .query(&[("client_book_id", project.as_str())])
                        .bearer_auth(token),
                )
                .await?,
            )
            .await?;
            let Some(book) = mine["data"][0]["id"].as_u64() else {
                return Ok(Value::Null);
            };
            let detail = json_body(
                checked_patiently(
                    client
                        .get(api(&format!("original-books/{book}"))?)
                        .bearer_auth(token),
                )
                .await?,
            )
            .await?;
            Ok(with_web_url(origin, detail))
        }
        OriginalOperation::OriginalPrepare {
            project,
            public,
            epub_downloads,
            kfx_downloads,
            cover_sha256,
        } => {
            let local = project.clone();
            let book_data = local_work(move || local_book(&data_dir, &local)).await?;
            let mut fields = json!({
                "title": book_data.title,
                "author": book_data.author,
                "description": book_data.description,
                "language": book_data.language,
                "visibility": visibility(*public),
            });
            if let Some(enabled) = epub_downloads {
                fields["epub_downloads_enabled"] = json!(enabled);
            }
            if let Some(enabled) = kfx_downloads {
                fields["kfx_downloads_enabled"] = json!(enabled);
            }
            let mut create = fields.clone();
            create["client_book_id"] = json!(project);
            let response = checked_patiently(
                client
                    .post(api("original-books")?)
                    .json(&create)
                    .bearer_auth(token),
            )
            .await?;
            let reused = response.status() == StatusCode::OK;
            let created = json_body(response).await?;
            let book = created["id"]
                .as_u64()
                .ok_or_else(|| failure("SagarNet returned an invalid book."))?;
            if reused {
                checked_patiently(
                    client
                        .put(api(&format!("original-books/{book}"))?)
                        .json(&fields)
                        .bearer_auth(token),
                )
                .await?;
            }
            // The cover is only sent when it is new or changed: each upload
            // makes SagarNet rebuild the book's download files.
            let mut cover_status = json!({ "cover_sha256": cover_sha256 });
            if let Some(cover) = book_data.cover {
                let remote_has_cover = reused && !created["cover_url"].is_null();
                if remote_has_cover && cover_sha256.as_deref() == Some(cover.sha256.as_str()) {
                    cover_status["cover_sha256"] = json!(cover.sha256);
                } else {
                    let part = reqwest::multipart::Part::bytes(cover.bytes)
                        .file_name("cover")
                        .mime_str(&cover.media_type)
                        .map_err(|_| failure("The cover image type is unsupported."))?;
                    match checked_patiently(
                        client
                            .post(api(&format!("original-books/{book}/cover"))?)
                            .multipart(reqwest::multipart::Form::new().part("cover", part))
                            .bearer_auth(token),
                    )
                    .await
                    {
                        Ok(_) => cover_status["cover_sha256"] = json!(cover.sha256),
                        // The book and its chapters still publish without it.
                        Err(error) if error.code != "sharing_unauthorized" => {
                            cover_status["cover_error"] = json!(error.message)
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
            let mut detail = json_body(
                checked_patiently(
                    client
                        .get(api(&format!("original-books/{book}"))?)
                        .bearer_auth(token),
                )
                .await?,
            )
            .await?;
            detail["cover_sha256"] = cover_status["cover_sha256"].take();
            if !cover_status["cover_error"].is_null() {
                detail["cover_error"] = cover_status["cover_error"].take();
            }
            Ok(with_web_url(origin, detail))
        }
        OriginalOperation::OriginalUploadChapter {
            project,
            book,
            local_chapter: chapter,
            position,
            public,
            remote,
        } => {
            let (project_id, chapter_id) = (project.clone(), chapter.clone());
            let (content, title) =
                local_work(move || local_chapter(&data_dir, &project_id, &chapter_id)).await?;
            let Some(content) = content else {
                return Ok(json!({ "status": "empty" }));
            };
            let hash = hex_digest(&Sha256::digest(content.as_bytes()));
            let visibility = visibility(*public);
            let position = i64::from(*position);
            let remote = match remote {
                Some(remote) => remote.clone(),
                None => {
                    let result = checked_patiently(
                        client
                            .post(api(&format!("original-books/{book}/chapters"))?)
                            .json(&json!({
                                "client_chapter_id": chapter,
                                "title": title,
                                "content": content,
                                "position": position,
                                "visibility": visibility,
                            }))
                            .bearer_auth(token),
                    )
                    .await;
                    match result {
                        Ok(response) => {
                            let created = json_body(response).await?;
                            return Ok(json!({ "status": "uploaded", "chapter": created }));
                        }
                        // SagarNet already has this chapter, for example after
                        // a lost response: update that copy instead.
                        Err(error) if error.code == "sharing_conflict" => {
                            let detail = json_body(
                                checked_patiently(
                                    client
                                        .get(api(&format!("original-books/{book}"))?)
                                        .bearer_auth(token),
                                )
                                .await?,
                            )
                            .await?;
                            existing_chapter(&detail, chapter).ok_or(error)?
                        }
                        Err(error) => return Err(error),
                    }
                }
            };
            if remote.content_sha256 == hash
                && remote.title == title
                && remote.position == position
                && remote.visibility == visibility
            {
                return Ok(json!({ "status": "unchanged" }));
            }
            let mut payload = json!({
                "revision": remote.revision,
                "title": title,
                "position": position,
                "visibility": visibility,
            });
            if remote.content_sha256 != hash {
                payload["content"] = json!(content);
            }
            let updated = json_body(
                checked_patiently(
                    client
                        .put(api(&format!("original-chapters/{}", remote.id))?)
                        .json(&payload)
                        .bearer_auth(token),
                )
                .await?,
            )
            .await?;
            Ok(json!({ "status": "uploaded", "chapter": updated }))
        }
        OriginalOperation::OriginalDeleteChapter { chapter, revision } => {
            checked_patiently(
                client
                    .delete(api(&format!("original-chapters/{chapter}"))?)
                    .json(&json!({ "revision": revision }))
                    .bearer_auth(token),
            )
            .await?;
            Ok(Value::Null)
        }
        OriginalOperation::OriginalDeleteBook { book } => {
            checked_patiently(
                client
                    .delete(api(&format!("original-books/{book}"))?)
                    .bearer_auth(token),
            )
            .await?;
            Ok(Value::Null)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own_book(data_dir: &Path) -> String {
        crate::services::authoring::create_book(
            data_dir,
            crate::services::authoring::NewBookInput {
                title: "  ပင်လယ်ပြာ  ".into(),
                author: Some("Writer".into()),
                language: "my".into(),
                source_language: None,
                first_chapter_title: "Chapter 1".into(),
            },
        )
        .expect("own book")
        .project
        .id
    }

    #[test]
    fn book_metadata_follows_book_settings_within_sagarnet_limits() {
        let directory = tempfile::tempdir().expect("data directory");
        let project = own_book(directory.path());
        let mut settings = book_settings::get(directory.path(), &project).expect("settings");
        settings.author = "a".repeat(AUTHOR_LIMIT + 10);
        settings.description = "  A sea story. မြန်မာ  ".into();
        // A 1×1 PNG.
        settings.custom_cover = Some(
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==".into(),
        );
        book_settings::save(directory.path(), &project, settings).expect("saved");

        let book = local_book(directory.path(), &project).expect("local book");
        assert_eq!(book.title, "ပင်လယ်ပြာ");
        assert_eq!(book.author.map(|a| a.chars().count()), Some(AUTHOR_LIMIT));
        assert_eq!(book.description.as_deref(), Some("A sea story. မြန်မာ"));
        assert_eq!(book.language, "my");
        let cover = book.cover.expect("cover");
        assert_eq!(cover.media_type, "image/png");
        assert_eq!(cover.sha256, hex_digest(&Sha256::digest(&cover.bytes)));
    }

    #[test]
    fn an_existing_chapter_is_found_by_its_client_id() {
        let detail = json!({ "chapters": [
            { "id": 3, "client_chapter_id": "AAAA-1", "position": 0, "title": "One",
              "visibility": "private", "revision": 2, "content_sha256": "x" },
            { "id": 4, "client_chapter_id": null, "position": 1, "title": "Two",
              "visibility": "public", "revision": 1, "content_sha256": "y" }
        ]});
        let found = existing_chapter(&detail, "aaaa-1").expect("chapter");
        assert_eq!((found.id, found.revision), (3, 2));
        assert!(existing_chapter(&detail, "missing").is_none());
    }

    #[test]
    fn prepare_accepts_old_and_new_ui_shapes() {
        let old: OriginalOperation = serde_json::from_value(
            json!({ "kind": "original_prepare", "project": "p", "public": false }),
        )
        .expect("old shape");
        assert!(matches!(
            old,
            OriginalOperation::OriginalPrepare {
                epub_downloads: None,
                cover_sha256: None,
                ..
            }
        ));
        let new: OriginalOperation = serde_json::from_value(json!({
            "kind": "original_prepare", "project": "p", "public": true,
            "epub_downloads": true, "kfx_downloads": false, "cover_sha256": "ab"
        }))
        .expect("new shape");
        assert!(matches!(
            new,
            OriginalOperation::OriginalPrepare {
                epub_downloads: Some(true),
                kfx_downloads: Some(false),
                ..
            }
        ));
    }

    #[test]
    fn titles_are_trimmed_to_the_sagarnet_limit() {
        let long = format!("  {}  ", "မ".repeat(TITLE_LIMIT + 5));
        let title = title_for_sagarnet(&long);
        assert_eq!(title.chars().count(), TITLE_LIMIT);
        assert!(title.starts_with('မ'));
    }

    #[test]
    fn sharing_requests_route_original_kinds_and_keep_existing_ones() {
        let original: super::super::Operation =
            serde_json::from_value(json!({ "kind": "original_status", "project": "p" }))
                .expect("original operation");
        assert!(matches!(
            original,
            super::super::Operation::Original(OriginalOperation::OriginalStatus { .. })
        ));
        let account: super::super::Operation =
            serde_json::from_value(json!({ "kind": "account" })).expect("account operation");
        assert!(matches!(account, super::super::Operation::Account));
        assert!(
            serde_json::from_value::<super::super::Operation>(json!({ "kind": "unknown" }))
                .is_err()
        );
    }

    #[test]
    fn operations_deserialize_from_the_ui_shape() {
        let operation: OriginalOperation = serde_json::from_value(json!({
            "kind": "original_upload_chapter",
            "project": "p",
            "book": 4,
            "local_chapter": "c",
            "position": 2,
            "public": true,
            "remote": {
                "id": 9, "revision": 3, "content_sha256": "ab", "title": "One",
                "position": 2, "visibility": "public", "client_chapter_id": "c"
            }
        }))
        .expect("valid operation");
        assert!(matches!(
            operation,
            OriginalOperation::OriginalUploadChapter {
                book: 4,
                position: 2,
                public: true,
                remote: Some(RemoteChapter { id: 9, .. }),
                ..
            }
        ));
    }
}
