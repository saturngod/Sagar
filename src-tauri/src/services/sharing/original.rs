//! Publishing original books (written in Sagar) to SagarNet.
//!
//! The writer fully manages the SagarNet copy: the book and each chapter is
//! public or private. Only the chapter's saved HTML is sent, with book images
//! inlined; the local project is never changed. SagarNet identifies the book
//! by the project ID and each chapter by its local chapter ID, so a lost link
//! or a retry finds the existing copy instead of creating a duplicate.

use std::path::{Path, PathBuf};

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
use crate::services::projects;

/// The longest book or chapter title SagarNet accepts.
const TITLE_LIMIT: usize = 300;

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
    /// language and visibility from the local project.
    OriginalPrepare { project: String, public: bool },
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
    title.trim().chars().take(TITLE_LIMIT).collect()
}

/// Title, author and language of a local original book.
fn local_book(
    data_dir: &Path,
    project: &str,
) -> Result<(String, Option<String>, String), AppError> {
    let summary = projects::get_project(data_dir, project)?;
    if summary.kind != KIND_ORIGINAL {
        return Err(failure(
            "Only books written in Sagar can be published as original books.",
        ));
    }
    let language = sharing_language(&summary.target_language)?;
    Ok((title_for_sagarnet(&summary.title), summary.author, language))
}

/// The chapter's saved HTML (book images inlined) and title, or no HTML when
/// the chapter is empty.
fn local_chapter(
    data_dir: &Path,
    project: &str,
    chapter: &str,
) -> Result<(Option<String>, String), AppError> {
    local_book(data_dir, project)?;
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
        OriginalOperation::OriginalPrepare { project, public } => {
            let local = project.clone();
            let (title, author, language) =
                local_work(move || local_book(&data_dir, &local)).await?;
            let fields = json!({
                "title": title,
                "author": author,
                "language": language,
                "visibility": visibility(*public),
            });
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
            let book = json_body(response).await?["id"]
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
            let Some(remote) = remote else {
                let created = json_body(
                    checked_patiently(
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
                    .await?,
                )
                .await?;
                return Ok(json!({ "status": "uploaded", "chapter": created }));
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
