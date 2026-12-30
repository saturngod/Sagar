//! SagarNet OAuth and opt-in sharing. Source files and credentials stay native.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use axum::{Router, extract::Query, response::IntoResponse, routing::get};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, RequestBuilder, Response, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::{Mutex, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::epub::{archive::SafeArchive, container, nav::NavEntry, opf, rich_text};
use crate::error::AppError;
use crate::security::ArchiveLimits;
use crate::services::{projects, workspace};

mod original;

pub use original::{OriginalOperation, RemoteChapter};

const SCOPES: &str = "sharing:read sharing:write";
const CALLBACK_PATH: &str = "/oauth/callback";
/// Fixed loopback port. Register this exact callback in SagarNet.
const CALLBACK_PORT: u16 = 53142;
const HTML_FORMAT: u64 = 2;
/// Longest wait honored from a rate-limit `Retry-After` header.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);
/// How long a request waits for another SagarNet request to finish. Covers
/// one Upload all chapter (three 20 s requests plus a rate-limit wait).
const LOCK_WAIT: Duration = Duration::from_secs(150);
/// SagarNet pages chapters 100 at a time and allows up to 5,000.
const MAX_CHAPTER_PAGES: u32 = 50;

#[derive(Default)]
pub struct SharingSession {
    account: Mutex<Option<Session>>,
    pending_sign_in: std::sync::Mutex<Option<CancellationToken>>,
    /// Origin confirmed to accept chapter HTML, so a batch checks it once.
    html_origin: std::sync::Mutex<Option<String>>,
}

impl SharingSession {
    pub fn cancel_sign_in(&self) {
        if let Ok(mut pending) = self.pending_sign_in.lock() {
            if let Some(cancellation) = pending.take() {
                cancellation.cancel();
            }
        }
    }
}

struct Session {
    account_key: String,
    access_token: String,
    expires: Instant,
}

/// SagarNet connection details. They come from `src-tauri/sagarnet.json`,
/// and the `SAGARNET_URL` / `SAGARNET_CLIENT_ID` build-time environment
/// variables override them. Users never type these values.
pub struct Settings {
    server: String,
    client_id: String,
}

#[derive(Deserialize, Default)]
struct ConfigFile {
    #[serde(default)]
    server: String,
    #[serde(default)]
    dev_server: String,
    #[serde(default)]
    client_id: String,
}

impl Settings {
    pub fn configured() -> Self {
        Self::from_config(
            include_str!("../../sagarnet.json"),
            option_env!("SAGARNET_URL"),
            option_env!("SAGARNET_CLIENT_ID"),
            cfg!(debug_assertions),
        )
    }

    fn from_config(
        file: &str,
        server: Option<&str>,
        client_id: Option<&str>,
        development: bool,
    ) -> Self {
        let file: ConfigFile = serde_json::from_str(file).unwrap_or_default();
        let pick = |over: Option<&str>, value: String| {
            over.map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| value.trim().to_owned())
        };
        let mut server = pick(server, file.server);
        if server.is_empty() && development {
            server = file.dev_server.trim().to_owned();
        }
        Self {
            server,
            client_id: pick(client_id, file.client_id),
        }
    }
}

#[derive(Serialize)]
pub struct Availability {
    available: bool,
    host: Option<String>,
}

/// Tells the UI whether this build can reach SagarNet, and which host it uses.
pub fn availability() -> Availability {
    let settings = Settings::configured();
    match settings.origin() {
        Ok(origin) if !settings.client_id.is_empty() => Availability {
            available: true,
            host: origin.host_str().map(|host| match origin.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            }),
        },
        _ => Availability {
            available: false,
            host: None,
        },
    }
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    state: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Operation {
    Account,
    Languages,
    Disconnect,
    Match {
        project: String,
    },
    Search {
        query: String,
        page: u32,
    },
    Book {
        book: u64,
    },
    Chapters {
        book: u64,
        edition: u64,
        page: u32,
    },
    Versions {
        chapter: u64,
        target_language: String,
        page: u32,
    },
    Translation {
        translation: u64,
    },
    Mine {
        chapter: u64,
        target_language: String,
    },
    Link {
        book: u64,
    },
    PublishBook {
        book: u64,
    },
    Create {
        project: String,
        title: String,
        author: String,
        description: String,
        public: bool,
    },
    LocalPreview {
        project: String,
        local_chapter: String,
    },
    Save {
        project: String,
        local_chapter: String,
        chapter: u64,
        public: bool,
        existing: Option<Revision>,
        local_revision: i64,
        target_language: String,
    },
    Delete {
        chapter: u64,
        existing: Revision,
    },
    Cover {
        book: u64,
    },
    /// Uploads the book's table of contents to an edition the caller manages
    /// and that matches this EPUB. Without `replace`, an existing TOC is kept.
    SyncToc {
        project: String,
        book: u64,
        edition: u64,
        #[serde(default)]
        replace: bool,
    },
    /// Every chapter of an edition, across all pages.
    AllChapters {
        book: u64,
        edition: u64,
    },
    /// Uploads one saved chapter for "Upload all": reads the latest local
    /// draft, inlines its book images and saves it over the caller's copy.
    UploadChapter {
        project: String,
        local_chapter: String,
        chapter: u64,
        public: bool,
        target_language: String,
        /// Local revision last uploaded; an unchanged draft is not sent again.
        last_local_revision: Option<i64>,
        /// Server revision this device last saved. A different revision
        /// means the copy changed on SagarNet, so it is not overwritten.
        last_server_revision: Option<u64>,
    },
    /// Original books written in Sagar (see `original`).
    #[serde(untagged)]
    Original(OriginalOperation),
}

#[derive(Deserialize, Serialize)]
pub struct Revision {
    translation_id: u64,
    revision: u64,
}

#[derive(Serialize)]
struct Fingerprint {
    title: String,
    author: Option<String>,
    fingerprint_version: u8,
    source_fingerprint: String,
    xhtml_spine_count: usize,
    chapters: Vec<ManifestChapter>,
}

#[derive(Serialize)]
struct ManifestChapter {
    spine_position: i64,
    label: String,
    source_fingerprint: String,
}

/// SagarNet's limits for an uploaded table of contents.
const TOC_LIMIT: usize = 5000;
const TOC_MAX_LEVEL: usize = 7;
const TOC_TITLE_LIMIT: usize = 255;

#[derive(Debug, PartialEq, Serialize)]
struct TocEntry {
    title: String,
    level: usize,
    spine_position: Option<i64>,
    fragment: Option<String>,
}

fn failure(message: &'static str) -> AppError {
    AppError::new("sharing_error", message)
}

fn credential_error(_: keyring::Error) -> AppError {
    failure("Sagar could not access your operating system’s credential store.")
}

impl Settings {
    fn origin(&self) -> Result<Url, AppError> {
        let unavailable = || failure("SagarNet sharing is not set up in this version of Sagar.");
        if self.server.is_empty() {
            return Err(unavailable());
        }
        let url = Url::parse(&self.server).map_err(|_| unavailable())?;
        let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
        if (url.scheme() != "https" && !(url.scheme() == "http" && loopback))
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || (!self.client_id.is_empty() && Uuid::parse_str(&self.client_id).is_err())
        {
            return Err(unavailable());
        }
        Ok(url)
    }

    fn account_key(&self, origin: &Url) -> String {
        format!("{}:{}", origin.as_str(), self.client_id)
    }
}

fn client() -> Result<Client, AppError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| failure("Could not start the SagarNet connection."))
}

fn endpoint(origin: &Url, path: &str) -> Result<Url, AppError> {
    origin
        .join(path)
        .map_err(|_| failure("Invalid SagarNet endpoint."))
}

async fn send_json(request: RequestBuilder) -> Result<Response, AppError> {
    request
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| failure("Could not reach SagarNet. Check the server address and connection."))
}

async fn checked(request: RequestBuilder) -> Result<Response, AppError> {
    status_checked(send_json(request).await?).await
}

/// The wait a rate-limited response asks for, capped and defaulting to 5 s.
fn retry_after(response: &Response) -> Duration {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or(Duration::from_secs(5), Duration::from_secs)
        .min(MAX_RETRY_AFTER)
}

/// Like `checked`, but when SagarNet rate-limits the request it waits as
/// asked (`Retry-After`) and tries once more. Used by long batch uploads.
async fn checked_patiently(request: RequestBuilder) -> Result<Response, AppError> {
    let retry = request.try_clone();
    let response = send_json(request).await?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS
        && let Some(retry) = retry
    {
        tokio::time::sleep(retry_after(&response)).await;
        return checked(retry).await;
    }
    status_checked(response).await
}

async fn status_checked(response: Response) -> Result<Response, AppError> {
    match response.status() {
        status if status.is_success() => Ok(response),
        StatusCode::UNAUTHORIZED => Err(AppError::new(
            "sharing_unauthorized",
            "Sign in to SagarNet again.",
        )),
        StatusCode::FORBIDDEN => Err(failure(
            "Your account does not have permission for this action.",
        )),
        StatusCode::NOT_FOUND => Err(failure("This item is unavailable on SagarNet.")),
        StatusCode::CONFLICT => Err(AppError::new(
            "sharing_conflict",
            "The shared item changed or cannot be published. Review it before trying again.",
        )),
        StatusCode::UNPROCESSABLE_ENTITY | StatusCode::PAYLOAD_TOO_LARGE => Err(AppError::new(
            "sharing_error",
            rejection_message(response).await,
        )),
        StatusCode::TOO_MANY_REQUESTS => {
            Err(failure("Too many requests. Wait a moment and try again."))
        }
        _ => Err(failure("SagarNet could not complete this request.")),
    }
}

/// SagarNet owns content limits, so show its own reason for a rejection:
/// the first field error, else its message, else a generic line.
async fn rejection_message(response: Response) -> String {
    const FALLBACK: &str = "SagarNet rejected the submitted book or translation.";
    let Ok(body) = response.json::<Value>().await else {
        return FALLBACK.to_string();
    };
    let field_error = body["errors"]
        .as_object()
        .and_then(|errors| errors.values().next())
        .and_then(|value| {
            value
                .as_array()
                .and_then(|list| list.first())
                .or(Some(value))
        })
        .and_then(Value::as_str);
    field_error
        .or_else(|| body["message"].as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(300).collect())
        .unwrap_or_else(|| FALLBACK.to_string())
}

async fn token_request(
    client: &Client,
    origin: &Url,
    form: &[(&str, &str)],
) -> Result<Tokens, AppError> {
    let response = client
        .post(endpoint(origin, "/oauth/token")?)
        .header(reqwest::header::ACCEPT, "application/json")
        .form(form)
        .send()
        .await
        .map_err(|_| failure("Could not reach SagarNet to sign in."))?;
    if !response.status().is_success() {
        return if response.status().is_client_error()
            && response.status() != StatusCode::TOO_MANY_REQUESTS
        {
            Err(AppError::new(
                "sharing_unauthorized",
                "This authorization expired or was revoked. Sign in again.",
            ))
        } else {
            Err(failure(
                "SagarNet could not complete sign-in. Try again in a moment.",
            ))
        };
    }

    response
        .json()
        .await
        .map_err(|_| failure("SagarNet returned an invalid token response."))
}

async fn credential(key: String) -> Result<Option<String>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        match keyring::Entry::new("SagarNet", &key)
            .map_err(credential_error)?
            .get_password()
        {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(credential_error(error)),
        }
    })
    .await
    .map_err(|_| failure("Could not read the credential store."))?
}

async fn write_credential(key: String, token: Option<String>) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let entry = keyring::Entry::new("SagarNet", &key).map_err(credential_error)?;
        if let Some(token) = token {
            return entry.set_password(&token).map_err(credential_error);
        }
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(credential_error(error)),
        }
    })
    .await
    .map_err(|_| failure("Could not update the credential store."))?
}

async fn store(
    session: &mut Option<Session>,
    key: String,
    tokens: Tokens,
) -> Result<String, AppError> {
    write_credential(key.clone(), Some(tokens.refresh_token)).await?;
    let expires =
        Instant::now() + Duration::from_secs(tokens.expires_in.min(86400).saturating_sub(20));
    *session = Some(Session {
        account_key: key,
        access_token: tokens.access_token.clone(),
        expires,
    });
    Ok(tokens.access_token)
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub async fn sign_in(app: &AppHandle, state: &SharingSession) -> Result<Value, AppError> {
    let settings = Settings::configured();
    let origin = settings.origin()?;
    if settings.client_id.is_empty() {
        return Err(failure(
            "SagarNet sharing is not set up in this version of Sagar.",
        ));
    }
    let path = CALLBACK_PATH;
    if !path.starts_with('/')
        || path.len() < 2
        || path.len() > 128
        || path[1..].split('/').any(|part| {
            part.is_empty()
                || matches!(part, "." | "..")
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
    {
        return Err(failure(
            "Enter the loopback callback path registered in SagarNet.",
        ));
    }
    let client = client()?;
    let mut session = state
        .account
        .try_lock()
        .map_err(|_| failure("Another SagarNet operation is in progress."))?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, CALLBACK_PORT))
        .await
        .map_err(|_| {
            failure(
                "Sagar’s sign-in port 53142 is in use. Close the program using it and try again.",
            )
        })?;
    let port = listener
        .local_addr()
        .map_err(|_| failure("Could not read the local sign-in port."))?
        .port();
    let redirect = format!("http://127.0.0.1:{port}{path}");
    let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let oauth_state = Uuid::new_v4().to_string();
    let mut authorize = endpoint(&origin, "/oauth/authorize")?;
    authorize.query_pairs_mut().extend_pairs([
        ("client_id", settings.client_id.as_str()),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", SCOPES),
        ("state", &oauth_state),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge(&verifier)),
    ]);

    let (send, receive) = oneshot::channel();
    let send = std::sync::Arc::new(Mutex::new(Some(send)));
    let router = Router::new().route(
        path,
        get(move |Query(callback): Query<Callback>| {
            let send = send.clone();
            let expected = oauth_state.clone();
            async move {
                if callback.state != expected {
                    return (
                        axum::http::StatusCode::BAD_REQUEST,
                        "Invalid sign-in state.",
                    )
                        .into_response();
                }
                if let Some(sender) = send.lock().await.take() {
                    let _ = sender.send(callback.code);
                }
                (
                    [
                        (axum::http::header::CACHE_CONTROL, "no-store"),
                        (axum::http::header::REFERRER_POLICY, "no-referrer"),
                    ],
                    "Return to Sagar to continue. You can close this tab.",
                )
                    .into_response()
            }
        }),
    );
    let cancellation = CancellationToken::new();
    *state
        .pending_sign_in
        .lock()
        .map_err(|_| failure("Could not start sign-in."))? = Some(cancellation.clone());
    app.opener()
        .open_url(authorize.as_str(), None::<&str>)
        .map_err(|_| failure("Could not open the system browser."))?;
    let (stop, shutdown) = oneshot::channel();
    let mut server = std::pin::pin!(
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown.await;
            })
            .into_future()
    );
    let result = tokio::select! {
        _ = cancellation.cancelled() => None,
        outcome = tokio::time::timeout(Duration::from_secs(180), receive) =>
            outcome.ok().and_then(Result::ok).flatten(),
        _ = &mut server => return Err(failure("The local sign-in callback failed.")),
    };
    let _ = stop.send(());
    let _ = tokio::time::timeout(Duration::from_secs(1), &mut server).await;
    let code = result.ok_or_else(|| failure("Sign-in was cancelled or timed out."))?;
    let tokens = token_request(
        &client,
        &origin,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", &settings.client_id),
            ("redirect_uri", &redirect),
            ("code", &code),
            ("code_verifier", &verifier),
        ],
    )
    .await?;
    let account = checked(
        client
            .get(endpoint(&origin, "/api/v1/me")?)
            .bearer_auth(&tokens.access_token),
    )
    .await?;
    store(&mut session, settings.account_key(&origin), tokens).await?;
    account
        .json()
        .await
        .map_err(|_| failure("Could not read your SagarNet account."))
}

async fn access(
    session: &mut Option<Session>,
    client: &Client,
    settings: &Settings,
    origin: &Url,
) -> Result<Option<String>, AppError> {
    let key = settings.account_key(origin);
    if let Some(current) = session
        .as_ref()
        .filter(|current| current.account_key == key && current.expires > Instant::now())
    {
        return Ok(Some(current.access_token.clone()));
    }
    let Some(refresh) = credential(key.clone()).await? else {
        return Ok(None);
    };
    match token_request(
        client,
        origin,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &settings.client_id),
            ("refresh_token", &refresh),
        ],
    )
    .await
    {
        Ok(tokens) => store(session, key, tokens).await.map(Some),
        Err(error) if error.code == "sharing_unauthorized" => {
            write_credential(key, None).await?;
            *session = None;
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Checks that chapter HTML uses only what SagarNet understands: formatting
/// plus inline JPEG, PNG, GIF or WebP images. Count and size limits are
/// SagarNet's to enforce; it rejects the upload when they are exceeded.
fn validated_sharing_html(fragment: &str) -> Result<(String, String), AppError> {
    let (html, plain) = rich_text::validate_document(fragment)?;
    let wrapped = format!("<w>{html}</w>");
    let document = roxmltree::Document::parse(&wrapped)
        .map_err(|_| failure("The chapter could not be read as shareable HTML."))?;
    let mut images = Vec::new();
    for node in document.descendants().filter(|node| node.is_element()) {
        let name = node.tag_name().name();
        if name == "img" {
            if node.attribute("srcset").is_some() {
                return Err(failure(
                    "SagarNet chapter images need a single picture. Remove the image’s alternate sizes.",
                ));
            }
            images.push(node.attribute("src").unwrap_or(""));
        } else if matches!(name, "image" | "source" | "picture")
            || node
                .attributes()
                .any(|attribute| matches!(attribute.name(), "src" | "srcset"))
        {
            return Err(failure(
                "SagarNet chapter HTML can include a picture, but not SVG, responsive or embedded media.",
            ));
        }
    }
    for source in images {
        shared_image(source)?;
    }
    Ok((html, plain))
}

fn shared_image(source: &str) -> Result<(), AppError> {
    let (mime, _) = rich_text::image_bytes(source)
        .map_err(|_| failure("SagarNet chapter images must be JPEG, PNG, GIF or WebP files."))?;
    if !matches!(
        mime,
        "image/jpeg" | "image/png" | "image/gif" | "image/webp"
    ) {
        return Err(failure(
            "SagarNet chapter images must be JPEG, PNG, GIF or WebP files.",
        ));
    }
    Ok(())
}

fn escape_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

/// Replaces `<img>` tags that point at the book's own files with inline
/// `data:` images, keeping only `src` and `alt` (all SagarNet keeps). An
/// image comes from those added in the Resources sidebar (`added`, by ZIP
/// path) or else from the immutable snapshot. The local draft is unchanged.
fn inline_book_images(
    html: &str,
    chapter_href: &str,
    added: impl Fn(&str) -> Result<Option<Vec<u8>>, AppError>,
    snapshot: impl FnOnce() -> Result<std::path::PathBuf, AppError>,
) -> Result<String, AppError> {
    let wrapped = format!("<w>{html}</w>");
    let document = roxmltree::Document::parse(&wrapped)
        .map_err(|_| failure("The chapter could not be read as shareable HTML."))?;
    let linked: Vec<_> = document
        .descendants()
        .filter(|node| node.has_tag_name("img"))
        .filter(|node| {
            !node
                .attribute("src")
                .is_some_and(|src| src.trim_start().starts_with("data:"))
        })
        .collect();
    if linked.is_empty() {
        return Ok(html.to_string());
    }
    let mut snapshot = Some(snapshot);
    let mut archive: Option<SafeArchive> = None;
    let mut output = wrapped.clone();
    for node in linked.iter().rev() {
        let src = node.attribute("src").unwrap_or("").trim();
        if src.is_empty() || src.contains(':') || src.starts_with('/') || src.starts_with('\\') {
            return Err(failure(
                "SagarNet can only include images stored in this book. Replace the linked image before sharing.",
            ));
        }
        let path = crate::epub::resolve_href(chapter_href, src);
        let missing = || {
            AppError::new(
                "sharing_error",
                format!(
                    "The image “{src}” is not in this book. Insert it again from Resources, then upload."
                ),
            )
        };
        let bytes = match added(&path)? {
            Some(bytes) => bytes,
            None => {
                if archive.is_none()
                    && let Some(open) = snapshot.take()
                {
                    archive = Some(SafeArchive::open(&open()?, &ArchiveLimits::default())?);
                }
                archive
                    .as_mut()
                    .ok_or_else(missing)?
                    .read_entry(&path)
                    .map_err(|_| missing())?
            }
        };
        let mime = rich_text::image_mime_from_bytes(&bytes)
            .filter(|mime| {
                matches!(
                    *mime,
                    "image/jpeg" | "image/png" | "image/gif" | "image/webp"
                )
            })
            .ok_or_else(|| {
                failure("SagarNet chapter images must be JPEG, PNG, GIF or WebP files.")
            })?;
        let alt = node.attribute("alt").unwrap_or("");
        let tag = format!(
            "<img src=\"data:{mime};base64,{}\" alt=\"{}\"/>",
            base64::engine::general_purpose::STANDARD.encode(&bytes),
            escape_attribute(alt)
        );
        output.replace_range(node.range(), &tag);
    }
    Ok(output["<w>".len()..output.len() - "</w>".len()].to_string())
}

fn translation_html(
    data_dir: &Path,
    project: &str,
    local_chapter: &str,
) -> Result<Option<(String, i64)>, AppError> {
    let conn = workspace::open_db(data_dir)?;
    let chapter_href: Option<String> = conn
        .query_row(
            "SELECT resource_href FROM chapters WHERE id = ?1 AND project_id = ?2",
            [local_chapter, project],
            |row| row.get(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            error => Err(error),
        })?;
    let Some(chapter_href) = chapter_href else {
        return Err(failure(
            "This chapter does not belong to the selected book.",
        ));
    };
    let draft = crate::storage::documents::load(&conn, local_chapter)?;
    let (html, plain) = rich_text::validate_document(draft.html.as_deref().unwrap_or(""))?;
    if plain.trim().is_empty() {
        return Ok(None);
    }
    let html = inline_book_images(
        &html,
        &chapter_href,
        |path| Ok(crate::storage::resources::get(&conn, project, path)?.map(|(_, bytes)| bytes)),
        || workspace::snapshot_path(data_dir, project),
    )?;
    let (html, _) = validated_sharing_html(&html)?;
    Ok(Some((html, draft.revision)))
}

fn sharing_language(value: &str) -> Result<String, AppError> {
    let mut parts = value.split('-');
    if value.len() <= 63
        && parts.next().is_some_and(|base| {
            (2..=8).contains(&base.len()) && base.bytes().all(|byte| byte.is_ascii_alphabetic())
        })
        && parts.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
    {
        Ok(value.to_ascii_lowercase())
    } else {
        Err(failure(
            "Enter a SagarNet language tag such as my or my-Mymr-MM.",
        ))
    }
}

fn normalize(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn hex_digest(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash_metadata(hash: &mut Sha256, value: &str) {
    let normalized = normalize(value);
    hash.update((normalized.len() as u64).to_be_bytes());
    hash.update(normalized.as_bytes());
}

/// A book imported for translation. Books written in Sagar publish through
/// the original-book API (`original`), never as translations of a catalog
/// book, so translation operations refuse them.
fn translation_project(
    data_dir: &Path,
    project_id: &str,
) -> Result<crate::domain::ProjectSummary, AppError> {
    let project = projects::get_project(data_dir, project_id)?;
    if project.kind == crate::services::authoring::KIND_ORIGINAL {
        return Err(failure(
            "This book was written in Sagar. Publish it from Book Settings → Upload all or the Publish button.",
        ));
    }
    Ok(project)
}

fn fingerprint(data_dir: &Path, project_id: &str) -> Result<Fingerprint, AppError> {
    let project = translation_project(data_dir, project_id)?;
    let mut archive = SafeArchive::open(
        &workspace::snapshot_path(data_dir, project_id)?,
        &ArchiveLimits::default(),
    )?;
    let opf_path = container::find_opf_path(&mut archive)?;
    let source = opf::parse_opf(&archive.read_entry(&opf_path)?, &opf_path)?;
    let local = projects::list_chapters(data_dir, project_id)?;
    if local.is_empty() || local.len() > 5000 {
        return Err(failure(
            "This book has an unsupported number of XHTML chapters.",
        ));
    }
    let mut hash = Sha256::new();
    hash.update(b"sagar-source-v1\0");
    hash_metadata(&mut hash, source.metadata.title.as_deref().unwrap_or(""));
    hash_metadata(&mut hash, source.metadata.author.as_deref().unwrap_or(""));
    let mut chapters = Vec::with_capacity(local.len());
    for chapter in local {
        let bytes = archive.read_entry(&chapter.resource_href)?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| failure("A source chapter is not valid UTF-8."))?;
        let digest = Sha256::digest(text.replace("\r\n", "\n").replace('\r', "\n"));
        hash.update(&digest[..]);
        chapters.push(ManifestChapter {
            spine_position: chapter.spine_index,
            label: chapter.title.chars().take(255).collect(),
            source_fingerprint: hex_digest(&digest),
        });
    }
    Ok(Fingerprint {
        title: project.title,
        author: project.author,
        fingerprint_version: 1,
        source_fingerprint: hex_digest(&hash.finalize()),
        xhtml_spine_count: chapters.len(),
        chapters,
    })
}

fn toc_title(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(TOC_TITLE_LIMIT)
        .collect()
}

/// Flattens the EPUB table of contents into SagarNet rows in reading order.
/// Parent rows without their own link, such as a "Volume 1" heading, are
/// emitted once before their first child, so every row is at most one level
/// deeper than the row before it. Only titles and spine positions are sent.
fn toc_entries(navigation: &[NavEntry], spine: &HashMap<&str, i64>) -> Vec<TocEntry> {
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for entry in navigation {
        let mut level = 0;
        for group in &entry.groups {
            let title = toc_title(&group.title);
            if title.is_empty() {
                continue;
            }
            if seen.insert(group.id.as_str()) {
                rows.push(TocEntry {
                    title,
                    level: level.min(TOC_MAX_LEVEL),
                    spine_position: group
                        .resource
                        .as_deref()
                        .and_then(|resource| spine.get(resource).copied()),
                    fragment: None,
                });
            }
            level += 1;
        }
        let title = toc_title(&entry.title);
        if title.is_empty() || !seen.insert(entry.id.as_str()) {
            continue;
        }
        let spine_position = spine.get(entry.resource.as_str()).copied();
        rows.push(TocEntry {
            title,
            level: level.min(TOC_MAX_LEVEL),
            spine_position,
            fragment: spine_position
                .and(entry.fragment.clone())
                .filter(|fragment| !fragment.is_empty()),
        });
    }
    rows
}

/// The project's TOC rows plus its fingerprint, read from the immutable snapshot.
fn local_toc(data_dir: &Path, project_id: &str) -> Result<(Fingerprint, Vec<TocEntry>), AppError> {
    let manifest = fingerprint(data_dir, project_id)?;
    let navigation = projects::navigation(data_dir, project_id)?;
    let chapters = projects::list_chapters(data_dir, project_id)?;
    let spine = chapters
        .iter()
        .map(|chapter| (chapter.resource_href.as_str(), chapter.spine_index))
        .collect();
    let entries = toc_entries(&navigation, &spine);
    Ok((manifest, entries))
}

/// Uploads the table of contents when the caller manages the edition, it is
/// this exact EPUB, and it has no TOC yet (or `replace` is set). Returns what
/// happened, for display.
#[allow(clippy::too_many_arguments)]
async fn sync_toc(
    client: &Client,
    origin: &Url,
    token: &str,
    data_dir: std::path::PathBuf,
    project: String,
    book: u64,
    edition: u64,
    created: bool,
    replace: bool,
) -> Result<&'static str, AppError> {
    let (manifest, entries) = local_work(move || local_toc(&data_dir, &project)).await?;
    if !created {
        let detail: Value = checked(
            client
                .get(endpoint(origin, &format!("/api/v1/books/{book}"))?)
                .bearer_auth(token),
        )
        .await?
        .json()
        .await
        .map_err(|_| failure("SagarNet returned an invalid response."))?;
        if detail["can_manage"].as_bool() != Some(true) {
            return Ok("not_owner");
        }
        let Some(remote) = detail["editions"].as_array().and_then(|editions| {
            editions
                .iter()
                .find(|item| item["id"].as_u64() == Some(edition))
        }) else {
            return Ok("different_edition");
        };
        if !replace && remote["has_toc"].as_bool() != Some(false) {
            return Ok("present");
        }
        if remote["fingerprint_version"].as_u64() != Some(u64::from(manifest.fingerprint_version))
            || remote["source_fingerprint"].as_str() != Some(manifest.source_fingerprint.as_str())
        {
            return Ok("different_edition");
        }
    }
    if entries.is_empty() {
        return Ok("none");
    }
    if entries.len() > TOC_LIMIT {
        return Ok("too_large");
    }
    checked(
        client
            .put(endpoint(
                origin,
                &format!("/api/v1/books/{book}/editions/{edition}/toc"),
            )?)
            .bearer_auth(token)
            .json(&json!({ "entries": entries })),
    )
    .await?;
    Ok("uploaded")
}

const COVER_LIMIT: usize = 2 * 1024 * 1024;

/// Identifies a cover image by its leading bytes, so a mislabeled response is never shown.
fn cover_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Resolves a cover redirect target. Only HTTPS targets are followed, except
/// for a same-origin target (which keeps local HTTP development servers working).
fn cover_redirect(from: &Url, response: &Response) -> Option<Url> {
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)?
        .to_str()
        .ok()?;
    let target = from.join(location).ok()?;
    (target.scheme() == "https" || target.origin() == from.origin()).then_some(target)
}

/// Downloads a book cover for display. Covers are decorative, so any failure
/// returns `null` and the dialog shows a placeholder.
async fn cover(state: &SharingSession, settings: &Settings, book: u64) -> Result<Value, AppError> {
    let origin = settings.origin()?;
    let client = client()?;
    // Reuse a current token without refreshing it, and release the lock before
    // downloading so a cover never blocks other SagarNet requests.
    let token = {
        let session = state.account.lock().await;
        let key = settings.account_key(&origin);
        session
            .as_ref()
            .filter(|current| current.account_key == key && current.expires > Instant::now())
            .map(|current| current.access_token.clone())
    };
    let accept = "image/jpeg, image/png, image/webp";
    let url = endpoint(&origin, &format!("/api/v1/books/{book}/cover"))?;
    let mut request = client
        .get(url.clone())
        .header(reqwest::header::ACCEPT, accept);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let Ok(mut response) = request.send().await else {
        return Ok(Value::Null);
    };
    // SagarNet may answer with a redirect to a signed storage URL. Follow one
    // HTTPS hop without the SagarNet token, since it belongs to another host.
    if response.status().is_redirection() {
        let Some(target) = cover_redirect(&url, &response) else {
            return Ok(Value::Null);
        };
        let Ok(next) = client
            .get(target)
            .header(reqwest::header::ACCEPT, accept)
            .send()
            .await
        else {
            return Ok(Value::Null);
        };
        response = next;
    }
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|length| length > COVER_LIMIT as u64)
    {
        return Ok(Value::Null);
    }
    let mut bytes = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        if bytes.len() + chunk.len() > COVER_LIMIT {
            return Ok(Value::Null);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(cover_media_type(&bytes).map_or(Value::Null, |media_type| {
        json!({
            "media_type": media_type,
            "base64": base64::engine::general_purpose::STANDARD.encode(&bytes),
        })
    }))
}

async fn local_work<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| failure("Could not prepare the local chapter."))?
}

/// Confirms once per server that it accepts chapter HTML (format 2).
async fn ensure_html_format(
    state: &SharingSession,
    client: &Client,
    origin: &Url,
) -> Result<(), AppError> {
    let key = origin.as_str().to_string();
    if state
        .html_origin
        .lock()
        .is_ok_and(|ready| ready.as_deref() == Some(key.as_str()))
    {
        return Ok(());
    }
    let capabilities: Value = checked_patiently(client.get(endpoint(origin, "/api/v1/languages")?))
        .await?
        .json()
        .await
        .map_err(|_| failure("Could not check SagarNet’s chapter formats."))?;
    if !capabilities["translation_content_format_versions"]
        .as_array()
        .is_some_and(|versions| versions.contains(&json!(HTML_FORMAT)))
    {
        return Err(failure(
            "This SagarNet server needs an update before it can accept chapter HTML.",
        ));
    }
    if let Ok(mut ready) = state.html_origin.lock() {
        *ready = Some(key);
    }
    Ok(())
}

/// The chapter's latest saved draft as SagarNet HTML, with book images
/// inlined, plus its local revision. `None` when the draft is empty.
fn upload_content(
    data_dir: &Path,
    project: &str,
    local_chapter: &str,
    language: &str,
) -> Result<Option<(String, i64)>, AppError> {
    if !translation_project(data_dir, project)?
        .target_language
        .eq_ignore_ascii_case(language)
    {
        return Err(failure(
            "The book’s target language changed. Open Upload all again.",
        ));
    }
    let prepared = translation_html(data_dir, project, local_chapter)?;
    if prepared
        .as_ref()
        .is_some_and(|(content, _)| content.contains('\0'))
    {
        return Err(failure("A translation must not contain null characters."));
    }
    Ok(prepared)
}

#[derive(Deserialize)]
struct MySummary {
    id: u64,
    revision: u64,
}

/// Saves prepared chapter HTML over the caller's SagarNet copy. A new copy
/// uses the requested visibility; an existing one keeps its visibility unless
/// public was requested. A copy changed on SagarNet since this device last
/// saved it is reported as a conflict instead of being overwritten.
#[allow(clippy::too_many_arguments)]
async fn upload_prepared(
    state: &SharingSession,
    client: &Client,
    origin: &Url,
    token: &str,
    chapter: u64,
    language: &str,
    public: bool,
    content: &str,
    last_server_revision: Option<u64>,
) -> Result<Value, AppError> {
    ensure_html_format(state, client, origin).await?;
    let url = endpoint(
        origin,
        &format!("/api/v1/chapters/{chapter}/my-translation"),
    )?;
    let existing: Option<MySummary> = checked_patiently(
        client
            .get(url.clone())
            .query(&[("target_language", language)])
            .bearer_auth(token),
    )
    .await?
    .json()
    .await
    .map_err(|_| failure("SagarNet returned an invalid response."))?;
    if let (Some(existing), Some(expected)) = (&existing, last_server_revision)
        && existing.revision != expected
    {
        return Err(AppError::new(
            "sharing_conflict",
            "This chapter changed on SagarNet since your last upload. Review it in Submit translations.",
        ));
    }
    let mut payload = json!({
        "content": content, "target_language": language, "content_format_version": HTML_FORMAT,
    });
    match &existing {
        Some(existing) => {
            payload["translation_id"] = json!(existing.id);
            payload["revision"] = json!(existing.revision);
            if public {
                payload["visibility"] = json!("public");
            }
        }
        None => payload["visibility"] = json!(if public { "public" } else { "private" }),
    }
    let saved: Value = checked_patiently(client.put(url).bearer_auth(token).json(&payload))
        .await?
        .json()
        .await
        .map_err(|_| failure("SagarNet returned an invalid response."))?;
    Ok(json!({
        "status": "uploaded",
        "revision": saved["revision"],
        "visibility": saved["visibility"],
    }))
}

pub async fn request(
    data_dir: std::path::PathBuf,
    state: &SharingSession,
    operation: Operation,
) -> Result<Value, AppError> {
    let settings = Settings::configured();
    if let Operation::LocalPreview {
        project,
        local_chapter,
    } = operation
    {
        let preview =
            local_work(move || translation_html(&data_dir, &project, &local_chapter)).await?;
        return Ok(preview.map_or(
            Value::Null,
            |(content, revision)| json!({ "content": content, "revision": revision }),
        ));
    }
    if let Operation::Cover { book } = operation {
        return cover(state, &settings, book).await;
    }
    let origin = settings.origin()?;
    let client = client()?;
    // Requests share one session (and token refresh), so they run one at a
    // time. Wait for the current one, such as a background book match or a
    // chapter of Upload all, instead of failing straight away.
    let mut session = tokio::time::timeout(LOCK_WAIT, state.account.lock())
        .await
        .map_err(|_| failure("Another SagarNet operation is in progress."))?;
    let token = if settings.client_id.is_empty() || matches!(operation, Operation::Languages) {
        None
    } else {
        access(&mut session, &client, &settings, &origin).await?
    };
    let send = |builder: RequestBuilder, token: Option<&str>| match token {
        Some(token) => builder.bearer_auth(token),
        None => builder,
    };
    let api = |path: &str| endpoint(&origin, &format!("/api/v1/{path}"));

    if matches!(operation, Operation::Account | Operation::Disconnect) && token.is_none() {
        return Ok(Value::Null);
    }
    if token.is_none()
        && matches!(
            operation,
            Operation::Mine { .. }
                | Operation::Link { .. }
                | Operation::PublishBook { .. }
                | Operation::Create { .. }
                | Operation::Save { .. }
                | Operation::UploadChapter { .. }
                | Operation::SyncToc { .. }
                | Operation::Delete { .. }
        )
    {
        return Err(AppError::new(
            "sharing_unauthorized",
            "Sign in to SagarNet before changing shares.",
        ));
    }
    if let Operation::SyncToc {
        project,
        book,
        edition,
        replace,
    } = operation
    {
        let Some(token) = token else {
            return Err(failure("Sign in to SagarNet before changing shares."));
        };
        let status = sync_toc(
            &client, &origin, &token, data_dir, project, book, edition, false, replace,
        )
        .await?;
        return Ok(json!({ "toc": status }));
    }
    if let Operation::AllChapters { book, edition } = operation {
        let mut chapters = Vec::new();
        for page in 1..=MAX_CHAPTER_PAGES {
            let body: Value = checked_patiently(send(
                client
                    .get(api(&format!("books/{book}/editions/{edition}/chapters"))?)
                    .query(&[("page", page)]),
                token.as_deref(),
            ))
            .await?
            .json()
            .await
            .map_err(|_| failure("SagarNet returned an invalid response."))?;
            if let Some(items) = body["data"].as_array() {
                chapters.extend(items.iter().cloned());
            }
            if body["last_page"]
                .as_u64()
                .is_none_or(|last| u64::from(page) >= last)
            {
                break;
            }
        }
        return Ok(Value::Array(chapters));
    }
    if let Operation::UploadChapter {
        project,
        local_chapter,
        chapter,
        public,
        target_language,
        last_local_revision,
        last_server_revision,
    } = operation
    {
        let language = sharing_language(&target_language)?;
        let expected = language.clone();
        let Some((content, local_revision)) =
            local_work(move || upload_content(&data_dir, &project, &local_chapter, &expected))
                .await?
        else {
            return Ok(json!({ "status": "empty" }));
        };
        if last_local_revision == Some(local_revision) {
            return Ok(json!({ "status": "unchanged", "local_revision": local_revision }));
        }
        let Some(mut current) = token else {
            return Err(failure("Sign in to SagarNet before changing shares."));
        };
        // An expired session is renewed once, then the upload is repeated;
        // it is safe to repeat because it re-reads the server revision.
        for attempt in 0..2 {
            let result = upload_prepared(
                state,
                &client,
                &origin,
                &current,
                chapter,
                &language,
                public,
                &content,
                last_server_revision,
            )
            .await;
            match result {
                Err(error) if error.code == "sharing_unauthorized" && attempt == 0 => {
                    *session = None;
                    match access(&mut session, &client, &settings, &origin).await? {
                        Some(renewed) => current = renewed,
                        None => return Err(error),
                    }
                }
                Ok(mut body) => {
                    body["local_revision"] = json!(local_revision);
                    return Ok(body);
                }
                Err(error) => return Err(error),
            }
        }
        return Err(AppError::new(
            "sharing_unauthorized",
            "Sign in to SagarNet again.",
        ));
    }
    if let Operation::Original(operation) = &operation {
        let Some(mut current) = token else {
            return Err(AppError::new(
                "sharing_unauthorized",
                "Sign in to SagarNet before publishing a book.",
            ));
        };
        // An expired session is renewed once, then the operation is repeated.
        for attempt in 0..2 {
            match original::run(&client, &origin, &current, data_dir.clone(), operation).await {
                Err(error) if error.code == "sharing_unauthorized" && attempt == 0 => {
                    *session = None;
                    match access(&mut session, &client, &settings, &origin).await? {
                        Some(renewed) => current = renewed,
                        None => return Err(error),
                    }
                }
                result => return result,
            }
        }
        return Err(AppError::new(
            "sharing_unauthorized",
            "Sign in to SagarNet again.",
        ));
    }
    let checking_account = matches!(operation, Operation::Account);
    let creating = match &operation {
        Operation::Create { project, .. } => Some((project.clone(), data_dir.clone())),
        _ => None,
    };
    let reading_translation = matches!(operation, Operation::Translation { .. });
    let builder = match operation {
        Operation::Account => client.get(api("me")?),
        Operation::Languages => client.get(api("languages")?),
        Operation::Disconnect => {
            let result = checked(send(client.delete(api("me/token")?), token.as_deref())).await;
            if let Err(error) = result {
                if error.code != "sharing_unauthorized" {
                    return Err(error);
                }
            }
            write_credential(settings.account_key(&origin), None).await?;
            *session = None;
            return Ok(Value::Null);
        }
        Operation::Search { query, page } => client
            .get(api("books")?)
            .query(&[("q", query), ("page", page.to_string())]),
        Operation::Book { book } => client.get(api(&format!("books/{book}"))?),
        Operation::Chapters {
            book,
            edition,
            page,
        } => client
            .get(api(&format!("books/{book}/editions/{edition}/chapters"))?)
            .query(&[("page", page)]),
        Operation::Versions {
            chapter,
            page,
            target_language,
        } => client
            .get(api(&format!("chapters/{chapter}/translations"))?)
            .query(&[
                ("page", page.to_string()),
                ("target_language", sharing_language(&target_language)?),
            ]),
        Operation::Translation { translation } => {
            client.get(api(&format!("translations/{translation}"))?)
        }
        Operation::Mine {
            chapter,
            target_language,
        } => client
            .get(api(&format!("chapters/{chapter}/my-translation"))?)
            .query(&[("target_language", sharing_language(&target_language)?)]),
        Operation::Link { book } => client.put(api(&format!("books/{book}/link"))?),
        Operation::PublishBook { book } => client
            .put(api(&format!("books/{book}/visibility"))?)
            .json(&json!({ "visibility": "public" })),
        Operation::Match { project } => {
            let manifest = local_work(move || fingerprint(&data_dir, &project)).await?;
            client.post(api("books/match")?).json(&json!({
                "title": manifest.title, "author": manifest.author, "fingerprint_version": manifest.fingerprint_version,
                "source_fingerprint": manifest.source_fingerprint, "xhtml_spine_count": manifest.xhtml_spine_count
            }))
        }
        Operation::Create {
            project,
            title,
            author,
            description,
            public,
        } => {
            let (manifest, cover) = local_work(move || {
                Ok((
                    fingerprint(&data_dir, &project)?,
                    projects::get_cover(&data_dir, &project)?,
                ))
            })
            .await?;
            if title.trim().is_empty()
                || title.chars().count() > 255
                || author.chars().count() > 255
                || description.chars().count() > 10_000
            {
                return Err(failure(
                    "Enter a book title and check the catalog metadata length limits.",
                ));
            }
            let visibility = if public { "public" } else { "private" };
            let mut form = reqwest::multipart::Form::new()
                .text("title", title.trim().to_string())
                .text("author", author.trim().to_string())
                .text("description", description)
                .text("visibility", visibility)
                .text(
                    "fingerprint_version",
                    manifest.fingerprint_version.to_string(),
                )
                .text("source_fingerprint", manifest.source_fingerprint)
                .text("xhtml_spine_count", manifest.xhtml_spine_count.to_string())
                .text(
                    "chapters",
                    serde_json::to_string(&manifest.chapters)
                        .map_err(|_| failure("Could not encode the chapter list."))?,
                );
            if let Some(cover) = cover.filter(|cover| {
                matches!(
                    cover.media_type.as_str(),
                    "image/jpeg" | "image/png" | "image/webp"
                )
            }) {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(cover.base64)
                    .map_err(|_| failure("Could not read the cover image."))?;
                if bytes.len() <= 2 * 1024 * 1024 {
                    form = form.part(
                        "cover",
                        reqwest::multipart::Part::bytes(bytes)
                            .file_name("cover")
                            .mime_str(&cover.media_type)
                            .map_err(|_| failure("The cover image type is unsupported."))?,
                    );
                }
            }
            client.post(api("books")?).multipart(form)
        }
        Operation::LocalPreview { .. }
        | Operation::Cover { .. }
        | Operation::AllChapters { .. }
        | Operation::SyncToc { .. }
        | Operation::UploadChapter { .. }
        | Operation::Original(_) => {
            return Err(failure("The preview could not be opened."));
        }
        Operation::Save {
            project,
            local_chapter,
            chapter,
            public,
            existing,
            local_revision,
            target_language,
        } => {
            let language = sharing_language(&target_language)?;
            let expected_language = language.clone();
            let content = local_work(move || {
                let (content, revision) = translation_html(&data_dir, &project, &local_chapter)?
                    .ok_or_else(|| {
                        failure("Write and save a translation before submitting this chapter.")
                    })?;
                if revision != local_revision {
                    return Err(failure(
                        "The local translation changed. Preview it again before sharing.",
                    ));
                }
                if !translation_project(&data_dir, &project)?
                    .target_language
                    .eq_ignore_ascii_case(&expected_language)
                {
                    return Err(failure(
                        "The book’s target language changed. Reopen Submit translations.",
                    ));
                }
                if content.contains('\0') {
                    return Err(failure("A translation must not contain null characters."));
                }
                Ok(content)
            })
            .await?;
            ensure_html_format(state, &client, &origin).await?;
            let mut payload = json!({
                "content": content, "target_language": language, "content_format_version": HTML_FORMAT,
                "visibility": if public { "public" } else { "private" }
            });
            if let Some(existing) = existing {
                payload["translation_id"] = json!(existing.translation_id);
                payload["revision"] = json!(existing.revision);
            }
            client
                .put(api(&format!("chapters/{chapter}/my-translation"))?)
                .json(&payload)
        }
        Operation::Delete { chapter, existing } => client
            .delete(api(&format!("chapters/{chapter}/my-translation"))?)
            .json(&existing),
    };

    let retry = builder.try_clone();
    let response = match checked(send(builder, token.as_deref())).await {
        Err(error) if error.code == "sharing_unauthorized" && token.is_some() => {
            *session = None;
            let renewed = access(&mut session, &client, &settings, &origin).await?;
            match (retry, renewed.as_deref()) {
                (Some(request), Some(token)) => match checked(send(request, Some(token))).await {
                    Err(error) if error.code == "sharing_unauthorized" => {
                        write_credential(settings.account_key(&origin), None).await?;
                        *session = None;
                        return if checking_account {
                            Ok(Value::Null)
                        } else {
                            Err(error)
                        };
                    }
                    result => result?,
                },
                (_, None) if checking_account => return Ok(Value::Null),
                (None, Some(_)) => {
                    return Err(failure(
                        "Your session was renewed. Try creating the book again.",
                    ));
                }
                _ => return Err(error),
            }
        }
        result => result?,
    };
    if response.status() == StatusCode::NO_CONTENT {
        return Ok(Value::Null);
    }
    let created = response.status() == StatusCode::CREATED;
    let mut body: Value = response
        .json()
        .await
        .map_err(|_| failure("SagarNet returned an invalid response."))?;
    if let Some((project, data_dir)) = creating {
        // The book exists now, so a TOC problem is reported, not raised.
        let status = match (body["book_id"].as_u64(), body["edition_id"].as_u64()) {
            (Some(book), Some(edition)) => {
                match access(&mut session, &client, &settings, &origin).await {
                    Ok(Some(token)) => sync_toc(
                        &client, &origin, &token, data_dir, project, book, edition, created, false,
                    )
                    .await
                    .unwrap_or("failed"),
                    _ => "failed",
                }
            }
            _ => "failed",
        };
        body["toc"] = json!(status);
    }
    if reading_translation {
        match body["content_format_version"].as_u64() {
            Some(1) => {}
            Some(HTML_FORMAT) => {
                let html = body["content"]
                    .as_str()
                    .ok_or_else(|| failure("SagarNet returned an invalid translation."))?;
                body["content"] = json!(validated_sharing_html(html)?.0);
            }
            _ => {
                return Err(failure(
                    "This translation uses an unsupported content format.",
                ));
            }
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    #[test]
    fn bundled_config_parses_and_has_a_valid_client_id() {
        let file: ConfigFile =
            serde_json::from_str(include_str!("../../sagarnet.json")).expect("valid config");
        assert!(Uuid::parse_str(&file.client_id).is_ok());
    }

    #[test]
    fn config_prefers_build_overrides_and_uses_dev_server_only_in_development() {
        let file = r#"{"server":"","dev_server":"http://127.0.0.1:8000","client_id":"a"}"#;
        let dev = Settings::from_config(file, None, None, true);
        assert_eq!(dev.server, "http://127.0.0.1:8000");
        assert_eq!(dev.client_id, "a");
        let release = Settings::from_config(file, None, None, false);
        assert!(release.server.is_empty());
        assert!(release.origin().is_err());
        let overridden =
            Settings::from_config(file, Some(" https://sagar.example/ "), Some("b"), false);
        assert_eq!(overridden.server, "https://sagar.example/");
        assert_eq!(overridden.client_id, "b");
    }

    fn imported_fingerprint(
        root: &Path,
        name: &str,
        second_text: &str,
        reversed: bool,
        extra: bool,
    ) -> Fingerprint {
        let file_path = root.join(format!("{name}.epub"));
        let mut zip = ZipWriter::new(std::fs::File::create(&file_path).expect("fixture file"));
        let order = if reversed {
            r#"<itemref idref="b"/><itemref idref="a"/>"#
        } else {
            r#"<itemref idref="a"/><itemref idref="b"/>"#
        };
        let opf = format!(
            r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
            <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Shared Test</dc:title><dc:creator>Sagar</dc:creator></metadata>
            <manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="b" href="b.xhtml" media-type="application/xhtml+xml"/></manifest>
            <spine>{order}</spine>
        </package>"#
        );
        let second = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>B</title></head><body><p>{second_text}</p></body></html>"#
        );
        let files = [
            ("mimetype", "application/epub+zip"),
            (
                "META-INF/container.xml",
                r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            ),
            ("content.opf", opf.as_str()),
            (
                "a.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>A</title></head><body><p>First</p></body></html>"#,
            ),
            ("b.xhtml", second.as_str()),
        ];
        for (entry, content) in files {
            zip.start_file(
                entry,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .expect("fixture entry");
            zip.write_all(content.as_bytes()).expect("fixture content");
        }
        if extra {
            zip.start_file("extra.txt", SimpleFileOptions::default())
                .expect("additional entry");
            zip.write_all(b"Packaging metadata").expect("metadata");
        }
        zip.finish().expect("complete fixture");
        let data = root.join("data");
        let project = crate::services::import::import_epub(&data, &file_path, true)
            .expect("import fixture")
            .project;
        fingerprint(&data, &project.id).expect("fingerprint")
    }

    #[test]
    fn flattens_volume_toc_with_unlinked_headings_into_levels() {
        let nav = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
<nav epub:type="toc"><ol>
  <li><a href="text/cover.xhtml">Cover</a></li>
  <li><span>Volume   1</span><ol>
    <li><a href="text/c1.xhtml#start">Chapter 1</a></li>
    <li><a href="text/c2.xhtml">Chapter 2</a><ol>
      <li><a href="text/c2.xhtml#s1">Section</a></li>
    </ol></li>
  </ol></li>
  <li><a href="text/v2.xhtml">Volume 2</a><ol>
    <li><a href="text/c3.xhtml">Chapter 1</a></li>
    <li><a href="notes/outside.xhtml#n">Notes</a></li>
  </ol></li>
</ol></nav></body></html>"#;
        let navigation = crate::epub::nav::parse_nav(nav, "OPS/nav.xhtml").expect("nav fixture");
        let spine = HashMap::from([
            ("OPS/text/cover.xhtml", 0),
            ("OPS/text/c1.xhtml", 1),
            ("OPS/text/c2.xhtml", 2),
            ("OPS/text/v2.xhtml", 3),
            ("OPS/text/c3.xhtml", 4),
        ]);
        let row = |title: &str, level, spine_position, fragment: Option<&str>| TocEntry {
            title: title.to_string(),
            level,
            spine_position,
            fragment: fragment.map(str::to_string),
        };
        assert_eq!(
            toc_entries(&navigation, &spine),
            vec![
                row("Cover", 0, Some(0), None),
                row("Volume 1", 0, None, None),
                row("Chapter 1", 1, Some(1), Some("start")),
                row("Chapter 2", 1, Some(2), None),
                row("Section", 2, Some(2), Some("s1")),
                row("Volume 2", 0, Some(3), None),
                row("Chapter 1", 1, Some(4), None),
                row("Notes", 1, None, None),
            ]
        );
    }

    #[test]
    fn caps_toc_levels_and_title_length_for_sagarnet() {
        let deep = (0..10).fold(
            String::from("<a href=\"c.xhtml\">Leaf</a>"),
            |inner, depth| format!("<a href=\"c.xhtml\">L{depth}</a><ol><li>{inner}</li></ol>"),
        );
        let long = "x".repeat(300);
        let nav = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="c.xhtml">{long}</a></li><li>{deep}</li></ol></nav></body></html>"#
        );
        let navigation = crate::epub::nav::parse_nav(nav.as_bytes(), "nav.xhtml").expect("nav");
        let rows = toc_entries(&navigation, &HashMap::from([("c.xhtml", 0)]));
        assert_eq!(rows[0].title.chars().count(), TOC_TITLE_LIMIT);
        assert_eq!(rows[0].level, 0);
        assert!(rows.iter().all(|row| row.level <= TOC_MAX_LEVEL));
        assert!(
            rows.windows(2)
                .all(|pair| pair[1].level <= pair[0].level + 1)
        );
        assert_eq!(rows.len(), 12);
    }

    #[test]
    fn inlines_images_added_from_resources_in_a_book_written_in_sagar() {
        let directory = tempfile::tempdir().expect("data directory");
        let data = directory.path();
        let created = crate::services::authoring::create_book(
            data,
            crate::services::authoring::NewBookInput {
                title: "Own Book".into(),
                author: None,
                language: "my".into(),
                source_language: None,
                first_chapter_title: "Chapter 1".into(),
            },
        )
        .expect("own book");
        let project = created.project.id;
        let chapter = &created.chapters[0];
        {
            let conn = workspace::open_db(data).expect("db");
            crate::storage::resources::insert(
                &conn,
                &project,
                "OEBPS/images/wf.png",
                "image/png",
                &png(20, 10, 0),
            )
            .expect("added image");
        }
        let revision = {
            let conn = workspace::open_db(data).expect("db");
            crate::storage::documents::load(&conn, &chapter.id)
                .expect("draft")
                .revision
        };
        workspace::save_chapter_document(
            data,
            &chapter.id,
            Some(r#"<p>စာ</p><p><img src="../images/wf.png" alt="Flow"/></p>"#.into()),
            "draft",
            revision,
        )
        .expect("save draft");

        let (content, _) = translation_html(data, &project, &chapter.id)
            .expect("prepared")
            .expect("content");
        assert!(
            content.contains(r#"<img src="data:image/png;base64,"#),
            "{content}"
        );
        assert!(!content.contains("../images/wf.png"), "{content}");
    }

    #[test]
    fn translation_operations_refuse_books_written_in_sagar() {
        let directory = tempfile::tempdir().expect("data directory");
        let created = crate::services::authoring::create_book(
            directory.path(),
            crate::services::authoring::NewBookInput {
                title: "Own Book".into(),
                author: None,
                language: "my".into(),
                source_language: None,
                first_chapter_title: "Chapter 1".into(),
            },
        )
        .expect("own book");
        let project = created.project.id;
        let chapter = created.chapters[0].id.clone();

        // `match`, `create` and TOC sync fingerprint the source book.
        let refused = fingerprint(directory.path(), &project)
            .err()
            .expect("fingerprint refused");
        assert!(refused.message.contains("written in Sagar"));
        // Upload all's `upload_chapter` reads the draft through this check.
        let refused =
            upload_content(directory.path(), &project, &chapter, "my").expect_err("upload refused");
        assert!(refused.message.contains("written in Sagar"));
    }

    #[test]
    fn a_book_with_original_text_added_by_the_user_shares_as_a_translation() {
        use crate::services::authoring;
        let directory = tempfile::tempdir().expect("data directory");
        let data = directory.path();
        let created = authoring::create_book(
            data,
            authoring::NewBookInput {
                title: "The Lake".into(),
                author: None,
                language: "my".into(),
                source_language: Some("en".into()),
                first_chapter_title: "Chapter 1".into(),
            },
        )
        .expect("book");
        let project = created.project.id;
        let chapter = created.chapters[0].id.clone();
        authoring::save_chapter_source(data, &chapter, Some("<p>The lake was still.</p>"), 0)
            .expect("original");
        let first = fingerprint(data, &project).expect("fingerprint");
        assert_eq!(first.xhtml_spine_count, 1);
        // The fingerprint follows the original text the user saved last.
        authoring::save_chapter_source(data, &chapter, Some("<p>The lake froze.</p>"), 1)
            .expect("edited original");
        let second = fingerprint(data, &project).expect("fingerprint");
        assert_ne!(first.source_fingerprint, second.source_fingerprint);

        workspace::save_chapter_document(data, &chapter, Some("<p>ရေကန်</p>".into()), "draft", 0)
            .expect("translation");
        upload_content(data, &project, &chapter, "my").expect("upload accepted");
    }

    #[test]
    fn fingerprints_source_text_in_reading_order_independently_of_packaging() {
        let directory = tempfile::tempdir().expect("fixture directory");
        let path = directory.path();
        let original = imported_fingerprint(path, "original", "Second", false, false);
        let repackaged = imported_fingerprint(path, "repacked", "Second", false, true);
        let revised = imported_fingerprint(path, "revised", "Changed", false, false);
        let reordered = imported_fingerprint(path, "reordered", "Second", true, false);

        assert_eq!(original.xhtml_spine_count, 2);
        assert_eq!(original.source_fingerprint, repackaged.source_fingerprint);
        assert_ne!(original.source_fingerprint, revised.source_fingerprint);
        assert_ne!(original.source_fingerprint, reordered.source_fingerprint);
        assert_eq!(
            original.chapters[0].source_fingerprint,
            reordered.chapters[1].source_fingerprint
        );
    }

    #[test]
    fn sharing_html_keeps_formatting_and_rejects_active_or_embedded_content() {
        let html = "<h2>အခန်း</h2><p>မြန်မာ <em>စာ</em></p>";
        assert_eq!(
            validated_sharing_html(html).expect("formatted chapter").0,
            html
        );
        assert!(validated_sharing_html(r#"<p>Text<img src="cover.png" /></p>"#).is_err());
        assert!(validated_sharing_html("<p onclick='alert(1)'>Text</p>").is_err());
    }

    fn png(width: u32, height: u32, padding: usize) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes.resize(bytes.len() + padding, 0);
        bytes
    }

    fn data_url(bytes: &[u8]) -> String {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    #[tokio::test]
    async fn shows_sagarnet_rejection_reason() {
        let reply = |body: &str| {
            Response::from(
                axum::http::Response::builder()
                    .status(422)
                    .body(body.to_string())
                    .expect("response"),
            )
        };
        let fields = r#"{"message":"Invalid.","errors":{"content":["The content may contain at most one image."]}}"#;
        assert_eq!(
            rejection_message(reply(fields)).await,
            "The content may contain at most one image."
        );
        assert_eq!(
            rejection_message(reply(r#"{"message":"Too large."}"#)).await,
            "Too large."
        );
        assert!(
            rejection_message(reply("oops"))
                .await
                .starts_with("SagarNet rejected")
        );
    }

    #[test]
    fn honors_a_capped_retry_after_for_rate_limits() {
        let reply = |value: Option<&str>| {
            let mut builder = axum::http::Response::builder().status(429);
            if let Some(value) = value {
                builder = builder.header("Retry-After", value);
            }
            Response::from(builder.body(String::new()).expect("response"))
        };
        assert_eq!(retry_after(&reply(Some("2"))), Duration::from_secs(2));
        assert_eq!(retry_after(&reply(Some("86400"))), MAX_RETRY_AFTER);
        assert_eq!(retry_after(&reply(None)), Duration::from_secs(5));
        assert_eq!(
            retry_after(&reply(Some("Wed, 21 Oct 2026 07:28:00 GMT"))),
            Duration::from_secs(5)
        );
    }

    /// Imports a one-chapter book whose chapter sits in a subfolder and links
    /// an image with a parent path and an encoded space.
    fn imported_illustrated_book(root: &Path) -> (std::path::PathBuf, String, String) {
        let file_path = root.join("illustrated.epub");
        let mut zip = ZipWriter::new(std::fs::File::create(&file_path).expect("fixture file"));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let image = png(40, 30, 0);
        let files: [(&str, &[u8]); 5] = [
            ("mimetype", b"application/epub+zip"),
            (
                "META-INF/container.xml",
                br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            ),
            (
                "OEBPS/content.opf",
                br#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
                <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Pictures</dc:title></metadata>
                <manifest><item id="c" href="text/ch1.xhtml" media-type="application/xhtml+xml"/><item id="i" href="images/my lady.png" media-type="image/png"/></manifest>
                <spine><itemref idref="c"/></spine></package>"#,
            ),
            (
                "OEBPS/text/ch1.xhtml",
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>One</title></head><body><p>Text</p><img src="../images/my%20lady.png" alt="Lady"/></body></html>"#,
            ),
            ("OEBPS/images/my lady.png", &image),
        ];
        for (entry, content) in files {
            zip.start_file(entry, stored).expect("fixture entry");
            zip.write_all(content).expect("fixture content");
        }
        zip.finish().expect("complete fixture");
        let data = root.join("data");
        let project = crate::services::import::import_epub(&data, &file_path, true)
            .expect("import fixture")
            .project;
        let chapter = projects::list_chapters(&data, &project.id).expect("chapters")[0]
            .id
            .clone();
        (data, project.id, chapter)
    }

    #[test]
    fn prepares_upload_content_with_inlined_book_images() {
        let directory = tempfile::tempdir().expect("fixture directory");
        let (data, project, chapter) = imported_illustrated_book(directory.path());
        assert!(
            upload_content(&data, &project, &chapter, "my")
                .expect("empty draft")
                .is_none(),
            "an empty draft is not uploaded"
        );
        let revision = {
            let conn = workspace::open_db(&data).expect("db");
            crate::storage::documents::load(&conn, &chapter)
                .expect("draft")
                .revision
        };
        workspace::save_chapter_document(
            &data,
            &chapter,
            Some(r#"<p>စာ</p><p><img src="../images/my%20lady.png" alt="Lady"/></p>"#.into()),
            "draft",
            revision,
        )
        .expect("save draft");
        let (content, local_revision) = upload_content(&data, &project, &chapter, "MY")
            .expect("prepared")
            .expect("content");
        assert!(local_revision > revision);
        assert!(
            content.contains(r#"<img src="data:image/png;base64,"#),
            "{content}"
        );
        assert!(!content.contains("my%20lady"), "{content}");
        assert!(validated_sharing_html(&content).is_ok());
        assert!(
            upload_content(&data, &project, &chapter, "zh").is_err(),
            "a changed target language stops the upload"
        );
        assert!(upload_content(&data, &project, "missing", "my").is_err());
    }

    #[test]
    fn sharing_html_leaves_image_limits_to_the_server() {
        let one = format!(
            r#"<p>စာ</p><p><img src="{}" alt="Map"/></p>"#,
            data_url(&png(40, 30, 0))
        );
        assert!(validated_sharing_html(&one).is_ok());
        assert!(validated_sharing_html(&format!("{one}{one}")).is_ok());
        let wide = format!(
            r#"<p><img src="{}" alt=""/></p>"#,
            data_url(&png(5000, 10, 0))
        );
        assert!(validated_sharing_html(&wide).is_ok());
        let text = format!("<p>{}</p>", "က".repeat(400_000));
        assert!(validated_sharing_html(&text).is_ok());
    }

    fn no_added(_: &str) -> Result<Option<Vec<u8>>, AppError> {
        Ok(None)
    }

    #[test]
    fn inlines_book_images_from_the_snapshot() {
        let directory = tempfile::tempdir().expect("fixture directory");
        let snapshot = directory.path().join("source.epub");
        let mut zip = ZipWriter::new(std::fs::File::create(&snapshot).expect("fixture file"));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zip.start_file("mimetype", stored).expect("mimetype");
        zip.write_all(b"application/epub+zip").expect("mimetype");
        zip.start_file("OEBPS/images/lady.png", stored)
            .expect("image");
        zip.write_all(&png(400, 300, 0)).expect("image");
        zip.finish().expect("fixture archive");

        let html =
            r#"<p>စာ</p><p><img src="images/lady.png" alt="A &quot;lady&quot;" width="400"/></p>"#;
        let inlined =
            inline_book_images(html, "OEBPS/ch1.xhtml", no_added, || Ok(snapshot.clone()))
                .expect("inlined");
        assert!(inlined.starts_with("<p>စာ</p><p><img src=\"data:image/png;base64,"));
        assert!(
            inlined.ends_with(r#"alt="A &quot;lady&quot;"/></p>"#),
            "{inlined}"
        );
        assert!(validated_sharing_html(&inlined).is_ok());

        let missing = r#"<p><img src="Files/gone.png" alt=""/></p>"#;
        let error =
            inline_book_images(
                missing,
                "OEBPS/ch1.xhtml",
                no_added,
                || Ok(snapshot.clone()),
            )
            .expect_err("missing image");
        assert!(
            error.message.contains("“Files/gone.png”"),
            "{}",
            error.message
        );
        let two =
            r#"<p><img src="images/lady.png" alt=""/><img src="images/lady.png" alt=""/></p>"#;
        let inlined = inline_book_images(two, "OEBPS/ch1.xhtml", no_added, || Ok(snapshot.clone()))
            .expect("two");
        assert_eq!(inlined.matches("data:image/png;base64,").count(), 2);
    }

    #[test]
    fn accepts_only_recognized_cover_images() {
        assert_eq!(
            cover_media_type(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(
            cover_media_type(b"\x89PNG\r\n\x1a\n...."),
            Some("image/png")
        );
        assert_eq!(
            cover_media_type(b"RIFF\0\0\0\0WEBPVP8 "),
            Some("image/webp")
        );
        assert_eq!(
            cover_media_type(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            None
        );
        assert_eq!(cover_media_type(b""), None);
    }

    #[test]
    fn computes_the_oauth_pkce_s256_challenge() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        );
    }
}
