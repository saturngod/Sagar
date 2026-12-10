//! On-device translation with small translation models (VoxNexus-MT).
//!
//! The engine (vendored voxnexus-mt.cpp) is compiled into Sagar; the model
//! file is not. Users download it from Hugging Face in Settings → Providers
//! (the repository is gated: they accept its license there and give Sagar an
//! access token) or import a file they downloaded themselves. Either way the
//! file is checked against its published SHA-256 before it is used.
//!
//! These models take no instructions: each request is one short line of
//! text plus a language pair. A chapter is therefore cut into Markdown lines
//! (see [`super::local_mt_text`]), each line is translated on its own, and
//! the Markdown answers are written back into the chapter's original XHTML.
//! Book Settings instructions, glossary and skills are not sent. Nothing
//! leaves the computer during translation.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use sha2::Digest;

use super::local_mt_text::{self as text, Piece};
use crate::error::AppError;

/// Agent key stored in the translation selection.
pub const LOCAL_AGENT: &str = "local";

/// A downloadable on-device model.
#[derive(Debug, Clone, Copy)]
pub struct LocalModelSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub file_name: &'static str,
    pub repo: &'static str,
    /// The Hugging Face commit the checksum belongs to.
    pub revision: &'static str,
    pub sha256: &'static str,
    /// Approximate size for the UI; the checksum is what is verified.
    pub approx_bytes: u64,
    pub languages: usize,
}

pub const LOCAL_MODELS: &[LocalModelSpec] = &[LocalModelSpec {
    id: "voxnexus-mt-0.6b",
    label: "VoxNexus-MT 0.6B",
    file_name: "VoxNexus-MT-0.6B-Q4_0.gguf",
    repo: "voxnexusai/VoxNexus-MT-0.6B-GGUF",
    revision: "a61ddc99b6387b86324195b47aae6de5e6f3f857",
    sha256: "8e5bb02399d158d5d4ddf0f9a705115b60d8c2af4f301de43d2bcea7e2b9cd97",
    approx_bytes: 362_850_848,
    languages: 33,
}];

/// Refuse files far larger than any listed model.
const MAX_MODEL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Estimated source tokens per request. The engine accepts 512 including 4
/// control tokens; the estimate runs high, which leaves room.
const LINE_TOKEN_BUDGET: usize = 380;
/// How often a cut-down retry may halve a part that is still too long.
const MAX_SPLIT_DEPTH: usize = 4;
const CREDENTIAL_SERVICE: &str = "Sagar-HuggingFace";
const CREDENTIAL_KEY: &str = "access-token";

pub fn model_spec(id: &str) -> Result<&'static LocalModelSpec, AppError> {
    LOCAL_MODELS
        .iter()
        .find(|spec| spec.id == id.trim())
        .ok_or_else(|| AppError::new("invalid_model", "This on-device model is not known."))
}

fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

pub fn model_path(data_dir: &Path, spec: &LocalModelSpec) -> PathBuf {
    models_dir(data_dir).join(spec.id).join(spec.file_name)
}

fn partial_path(data_dir: &Path, spec: &LocalModelSpec) -> PathBuf {
    models_dir(data_dir)
        .join(spec.id)
        .join(format!("{}.part", spec.file_name))
}

pub fn is_installed(data_dir: &Path, spec: &LocalModelSpec) -> bool {
    model_path(data_dir, spec).is_file()
}

/// The installed file for a model, or an error naming where to get it.
pub fn installed_model(data_dir: &Path, id: &str) -> Result<PathBuf, AppError> {
    let spec = model_spec(id)?;
    if !engine_available() {
        return Err(AppError::new(
            "provider_not_available",
            "This build of Sagar does not include the on-device translation engine.",
        ));
    }
    let path = model_path(data_dir, spec);
    if path.is_file() {
        Ok(path)
    } else {
        Err(AppError::new(
            "provider_not_available",
            format!(
                "{} is not downloaded yet. Download it in Settings → Providers.",
                spec.label
            ),
        ))
    }
}

// ---------------------------------------------------------------------------
// Status, token and file management
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelStatus {
    pub id: String,
    pub label: String,
    pub file_name: String,
    pub approx_bytes: u64,
    pub installed: bool,
    pub installed_bytes: Option<u64>,
    pub downloading: bool,
    pub languages: usize,
    pub page_url: String,
    pub engine_available: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelList {
    pub models: Vec<LocalModelStatus>,
    /// A Hugging Face access token is saved in the system credential store.
    pub has_token: bool,
    pub engine_available: bool,
    pub engine_version: Option<String>,
}

pub fn page_url(spec: &LocalModelSpec) -> String {
    format!("https://huggingface.co/{}", spec.repo)
}

pub fn list_local_models(data_dir: &Path) -> LocalModelList {
    let downloads = DOWNLOADS.lock().map(|d| d.clone()).unwrap_or_default();
    let models = LOCAL_MODELS
        .iter()
        .map(|spec| {
            let path = model_path(data_dir, spec);
            let installed_bytes = std::fs::metadata(&path)
                .ok()
                .filter(|meta| meta.is_file())
                .map(|meta| meta.len());
            LocalModelStatus {
                id: spec.id.into(),
                label: spec.label.into(),
                file_name: spec.file_name.into(),
                approx_bytes: spec.approx_bytes,
                installed: installed_bytes.is_some(),
                installed_bytes,
                downloading: downloads.iter().any(|(id, _)| id == spec.id),
                languages: spec.languages,
                page_url: page_url(spec),
                engine_available: engine_available(),
            }
        })
        .collect();
    LocalModelList {
        models,
        has_token: read_token().ok().flatten().is_some(),
        engine_available: engine_available(),
        engine_version: engine_version(),
    }
}

fn credential_error(_: keyring::Error) -> AppError {
    AppError::new(
        "credential_store",
        "The system credential store could not be used for the Hugging Face token.",
    )
}

fn read_token() -> Result<Option<String>, AppError> {
    match keyring::Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_KEY)
        .map_err(credential_error)?
        .get_password()
    {
        Ok(value) => Ok(Some(value).filter(|value| !value.trim().is_empty())),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(credential_error(error)),
    }
}

/// Saves (or, with `None`, removes) the Hugging Face access token.
pub fn set_hf_token(token: Option<&str>) -> Result<(), AppError> {
    let entry =
        keyring::Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_KEY).map_err(credential_error)?;
    match token.map(str::trim).filter(|token| !token.is_empty()) {
        Some(token) => {
            if token.len() > 512 || token.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err(AppError::new(
                    "invalid_token",
                    "That does not look like a Hugging Face access token.",
                ));
            }
            entry.set_password(token).map_err(credential_error)
        }
        None => match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(credential_error(error)),
        },
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Checks `partial` against the model's checksum and moves it into place.
fn finish_install(
    data_dir: &Path,
    spec: &LocalModelSpec,
    partial: &Path,
    digest: &str,
) -> Result<(), AppError> {
    if digest != spec.sha256 {
        let _ = std::fs::remove_file(partial);
        return Err(AppError::new(
            "checksum_mismatch",
            format!(
                "The file is not {} ({}): its checksum does not match. Nothing was installed.",
                spec.label, spec.file_name
            ),
        ));
    }
    unload_engine();
    std::fs::rename(partial, model_path(data_dir, spec)).map_err(|_| {
        AppError::new(
            "install_failed",
            "The model file could not be moved into place.",
        )
    })
}

/// Copies a model file the user downloaded themself into app storage after
/// checking its checksum. The chosen file is only read.
pub fn import_local_model(data_dir: &Path, id: &str, source: &Path) -> Result<(), AppError> {
    let spec = model_spec(id)?;
    let meta = std::fs::metadata(source)
        .map_err(|_| AppError::new("import_failed", "The chosen file could not be read."))?;
    if !meta.is_file() {
        return Err(AppError::new(
            "import_failed",
            "Choose the model's .gguf file.",
        ));
    }
    if meta.len() > MAX_MODEL_BYTES {
        return Err(AppError::new(
            "import_failed",
            "The chosen file is far too large for this model.",
        ));
    }
    let dir = models_dir(data_dir).join(spec.id);
    std::fs::create_dir_all(&dir)
        .map_err(|_| AppError::new("import_failed", "The model folder could not be created."))?;
    let partial = partial_path(data_dir, spec);
    let mut input = std::fs::File::open(source)
        .map_err(|_| AppError::new("import_failed", "The chosen file could not be read."))?;
    let mut output = std::fs::File::create(&partial)
        .map_err(|_| AppError::new("import_failed", "The model file could not be written."))?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|_| AppError::new("import_failed", "The chosen file could not be read."))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        if output.write_all(&buffer[..read]).is_err() {
            drop(output);
            let _ = std::fs::remove_file(&partial);
            return Err(AppError::new(
                "import_failed",
                "The model file could not be written. Check free disk space.",
            ));
        }
    }
    output
        .sync_all()
        .map_err(|_| AppError::new("import_failed", "The model file could not be written."))?;
    drop(output);
    finish_install(data_dir, spec, &partial, &to_hex(&hasher.finalize()))
}

pub fn delete_local_model(data_dir: &Path, id: &str) -> Result<(), AppError> {
    let spec = model_spec(id)?;
    if DOWNLOADS
        .lock()
        .map(|d| d.iter().any(|(active, _)| active == spec.id))
        .unwrap_or(false)
    {
        return Err(AppError::new(
            "download_running",
            "Cancel the download first.",
        ));
    }
    unload_engine();
    let path = model_path(data_dir, spec);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AppError::new(
            "delete_failed",
            "The model file could not be removed.",
        )),
    }
}

// ---------------------------------------------------------------------------
// Download
// ---------------------------------------------------------------------------

/// Running downloads: model id and cancel flag.
type ActiveDownloads = Vec<(String, Arc<AtomicBool>)>;

static DOWNLOADS: LazyLock<Mutex<ActiveDownloads>> = LazyLock::new(|| Mutex::new(Vec::new()));

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelDownloadEvent {
    pub id: String,
    /// `progress` | `verifying` | `done` | `failed` | `cancelled`.
    pub kind: String,
    pub received: u64,
    pub total: Option<u64>,
    pub message: String,
}

fn download_url(spec: &LocalModelSpec) -> String {
    format!(
        "https://huggingface.co/{}/resolve/{}/{}",
        spec.repo, spec.revision, spec.file_name
    )
}

/// Starts downloading a model with the saved Hugging Face token. Progress
/// and the outcome arrive through `emit`. No book content is involved.
pub fn start_download<F>(data_dir: &Path, id: &str, emit: F) -> Result<(), AppError>
where
    F: Fn(LocalModelDownloadEvent) + Send + 'static,
{
    let spec = *model_spec(id)?;
    let token = read_token()?.ok_or_else(|| {
        AppError::new(
            "token_required",
            "Add your Hugging Face access token first. The model is gated: accept its license on the model page, then create a read token.",
        )
    })?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut downloads = DOWNLOADS
            .lock()
            .map_err(|_| AppError::new("task_failed", "The download could not start."))?;
        if downloads.iter().any(|(active, _)| active == spec.id) {
            return Err(AppError::new(
                "download_running",
                "This model is already downloading.",
            ));
        }
        downloads.push((spec.id.to_string(), Arc::clone(&cancel)));
    }
    let data_dir = data_dir.to_path_buf();
    std::thread::spawn(move || {
        let event = |kind: &str, received: u64, total: Option<u64>, message: String| {
            emit(LocalModelDownloadEvent {
                id: spec.id.to_string(),
                kind: kind.to_string(),
                received,
                total,
                message,
            })
        };
        let outcome = download(
            &data_dir,
            &spec,
            &token,
            &cancel,
            |received, total| event("progress", received, total, String::new()),
            || event("verifying", 0, None, "Checking the file…".into()),
        );
        if let Ok(mut downloads) = DOWNLOADS.lock() {
            downloads.retain(|(active, _)| active != spec.id);
        }
        match outcome {
            Ok(bytes) => event(
                "done",
                bytes,
                Some(bytes),
                format!("{} is ready.", spec.label),
            ),
            Err(error) if error.code == "download_cancelled" => {
                event("cancelled", 0, None, error.message)
            }
            Err(error) => event("failed", 0, None, error.message),
        }
    });
    Ok(())
}

pub fn cancel_download(id: &str) -> Result<(), AppError> {
    let downloads = DOWNLOADS
        .lock()
        .map_err(|_| AppError::new("task_failed", "The download could not be cancelled."))?;
    match downloads.iter().find(|(active, _)| active == id.trim()) {
        Some((_, cancel)) => {
            cancel.store(true, Ordering::SeqCst);
            Ok(())
        }
        None => Err(AppError::new(
            "job_not_found",
            "This download is no longer running.",
        )),
    }
}

fn download(
    data_dir: &Path,
    spec: &LocalModelSpec,
    token: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
    on_verify: impl FnOnce(),
) -> Result<u64, AppError> {
    let failed = |message: &str| AppError::new("download_failed", message);
    let dir = models_dir(data_dir).join(spec.id);
    std::fs::create_dir_all(&dir).map_err(|_| failed("The model folder could not be created."))?;
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        // Hugging Face redirects to its file CDN; reqwest drops the token
        // when the host changes.
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent(concat!("Sagar/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| failed("The download could not start."))?;
    let mut response = client
        .get(download_url(spec))
        .bearer_auth(token)
        .send()
        .map_err(|_| {
            failed("Hugging Face could not be reached. Check your connection and try again.")
        })?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(failed(
            "Hugging Face did not accept the access token. Check the token, or create a new read token.",
        ));
    }
    if status == reqwest::StatusCode::FORBIDDEN {
        return Err(failed(
            "Your Hugging Face account has no access to this model yet. Open the model page, accept the license while signed in, then download again.",
        ));
    }
    if !status.is_success() {
        return Err(AppError::new(
            "download_failed",
            format!(
                "Hugging Face answered with status {}. Try again later.",
                status.as_u16()
            ),
        ));
    }
    let total = response.content_length();
    if total.is_some_and(|total| total > MAX_MODEL_BYTES) {
        return Err(failed(
            "The file on Hugging Face is far larger than expected.",
        ));
    }
    let partial = partial_path(data_dir, spec);
    let mut output = std::fs::File::create(&partial)
        .map_err(|_| failed("The model file could not be written."))?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    let mut received = 0u64;
    let mut last_report = std::time::Instant::now();
    let result = (|| {
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(AppError::new(
                    "download_cancelled",
                    "The download was cancelled.",
                ));
            }
            let read = response
                .read(&mut buffer)
                .map_err(|_| failed("The download was interrupted. Try again."))?;
            if read == 0 {
                break;
            }
            received += read as u64;
            if received > MAX_MODEL_BYTES {
                return Err(failed(
                    "The file on Hugging Face is far larger than expected.",
                ));
            }
            hasher.update(&buffer[..read]);
            output.write_all(&buffer[..read]).map_err(|_| {
                failed("The model file could not be written. Check free disk space.")
            })?;
            if last_report.elapsed() >= std::time::Duration::from_millis(250) {
                last_report = std::time::Instant::now();
                on_progress(received, total);
            }
        }
        on_progress(received, total);
        output
            .sync_all()
            .map_err(|_| failed("The model file could not be written."))?;
        Ok(())
    })();
    drop(output);
    if let Err(error) = result {
        let _ = std::fs::remove_file(&partial);
        return Err(error);
    }
    on_verify();
    finish_install(data_dir, spec, &partial, &to_hex(&hasher.finalize()))?;
    Ok(received)
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

#[cfg(feature = "local-mt")]
mod ffi {
    use std::os::raw::{c_char, c_void};

    #[repr(C)]
    pub struct Context {
        _private: [u8; 0],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Params {
        pub n_threads: i32,
        pub n_threads_batch: i32,
        pub n_gpu_layers: i32,
        pub max_input_tokens: i32,
        pub max_output_tokens: i32,
        pub repetition_penalty: f32,
        pub use_mmap: bool,
        pub poll: i32,
    }

    #[repr(C)]
    pub struct TranslateResult {
        pub text: *mut c_char,
        pub n_input_tokens: i32,
        pub n_output_tokens: i32,
        pub truncated: bool,
        pub t_encode_ms: f64,
        pub t_first_token_ms: f64,
        pub t_decode_ms: f64,
        pub t_total_ms: f64,
    }

    pub const OK: i32 = 0;
    pub const ERROR_LANGUAGE: i32 = 4;
    pub const ERROR_INPUT_TOO_LONG: i32 = 5;
    pub const ERROR_CANCELLED: i32 = 7;
    pub const LOG_NONE: i32 = 0;

    pub type ProgressCallback =
        unsafe extern "C" fn(text: *const c_char, user_data: *mut c_void) -> bool;

    unsafe extern "C" {
        pub fn voxnexus_mt_default_params() -> Params;
        pub fn voxnexus_mt_init(
            model_path: *const c_char,
            params: *const Params,
            ctx: *mut *mut Context,
        ) -> i32;
        pub fn voxnexus_mt_free(ctx: *mut Context);
        pub fn voxnexus_mt_translate_stream(
            ctx: *mut Context,
            text: *const c_char,
            source: *const c_char,
            target: *const c_char,
            callback: ProgressCallback,
            user_data: *mut c_void,
            out: *mut TranslateResult,
        ) -> i32;
        pub fn voxnexus_mt_result_free(res: *mut TranslateResult);
        pub fn voxnexus_mt_n_languages(ctx: *const Context) -> i32;
        pub fn voxnexus_mt_language_code(ctx: *const Context, i: i32) -> *const c_char;
        pub fn voxnexus_mt_language_model_code(ctx: *const Context, i: i32) -> *const c_char;
        pub fn voxnexus_mt_version() -> *const c_char;
        pub fn voxnexus_mt_set_log_level(level: i32);
    }
}

pub fn engine_available() -> bool {
    cfg!(feature = "local-mt")
}

#[cfg(feature = "local-mt")]
fn engine_version() -> Option<String> {
    // SAFETY: returns a static NUL-terminated string.
    let raw = unsafe { ffi::voxnexus_mt_version() };
    (!raw.is_null()).then(|| {
        unsafe { std::ffi::CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned()
    })
}

#[cfg(not(feature = "local-mt"))]
fn engine_version() -> Option<String> {
    None
}

/// A loaded model. The library serializes calls on one context and allows
/// use from any thread.
#[cfg(feature = "local-mt")]
struct Engine {
    path: PathBuf,
    ctx: *mut ffi::Context,
    /// Language codes the model reports, e.g. `my`, `zh-Hans`, `mya_Mymr`.
    languages: Vec<(String, String)>,
}

#[cfg(feature = "local-mt")]
unsafe impl Send for Engine {}
#[cfg(feature = "local-mt")]
unsafe impl Sync for Engine {}

#[cfg(feature = "local-mt")]
impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: ctx came from voxnexus_mt_init and is freed once.
        unsafe { ffi::voxnexus_mt_free(self.ctx) };
    }
}

#[cfg(feature = "local-mt")]
static ENGINE: LazyLock<Mutex<Option<Arc<Engine>>>> = LazyLock::new(|| Mutex::new(None));

/// Frees the loaded model, before its file is replaced or removed. A run
/// still holding it keeps it alive until it finishes.
fn unload_engine() {
    #[cfg(feature = "local-mt")]
    if let Ok(mut engine) = ENGINE.lock() {
        *engine = None;
    }
}

#[cfg(feature = "local-mt")]
fn load_engine(path: &Path) -> Result<Arc<Engine>, AppError> {
    let mut slot = ENGINE
        .lock()
        .map_err(|_| AppError::new("task_failed", "The on-device model could not be loaded."))?;
    if let Some(engine) = slot.as_ref().filter(|engine| engine.path == path) {
        return Ok(Arc::clone(engine));
    }
    *slot = None;
    let c_path = std::ffi::CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| AppError::new("model_load", "The model path is not usable."))?;
    let mut ctx: *mut ffi::Context = std::ptr::null_mut();
    // SAFETY: valid NUL-terminated path, params from the library defaults,
    // ctx is written only on success.
    let status = unsafe {
        ffi::voxnexus_mt_set_log_level(ffi::LOG_NONE);
        let params = ffi::voxnexus_mt_default_params();
        ffi::voxnexus_mt_init(c_path.as_ptr(), &params, &mut ctx)
    };
    if status != ffi::OK || ctx.is_null() {
        return Err(AppError::new(
            "model_load",
            "The on-device model could not be loaded. Delete it in Settings → Providers and download it again.",
        ));
    }
    let mut languages = Vec::new();
    // SAFETY: indices within n_languages; strings live as long as ctx.
    unsafe {
        for index in 0..ffi::voxnexus_mt_n_languages(ctx) {
            let code = ffi::voxnexus_mt_language_code(ctx, index);
            let model = ffi::voxnexus_mt_language_model_code(ctx, index);
            if code.is_null() || model.is_null() {
                continue;
            }
            languages.push((
                std::ffi::CStr::from_ptr(code)
                    .to_string_lossy()
                    .into_owned(),
                std::ffi::CStr::from_ptr(model)
                    .to_string_lossy()
                    .into_owned(),
            ));
        }
    }
    let engine = Arc::new(Engine {
        path: path.to_path_buf(),
        ctx,
        languages,
    });
    *slot = Some(Arc::clone(&engine));
    Ok(engine)
}

/// The model's code for a Book Settings language tag, if it supports it.
pub fn resolve_language<'a>(tag: &str, supported: &'a [(String, String)]) -> Option<&'a str> {
    let lower = tag.trim().replace('_', "-").to_ascii_lowercase();
    let primary = lower.split('-').next().unwrap_or_default().to_string();
    let chinese = match lower.as_str() {
        "zh" | "zh-cn" | "zh-sg" | "zh-hans" | "zh-hans-cn" | "zh-my" => Some("zh-hans"),
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "zh-hant-tw" | "zh-hant-hk" => Some("zh-hant"),
        _ => None,
    };
    let aliases: &[(&str, &str)] = &[("iw", "he"), ("fil", "tl"), ("in", "id"), ("zsm", "ms")];
    let alias = aliases
        .iter()
        .find(|(from, _)| *from == primary)
        .map(|(_, to)| *to);
    let raw = tag.trim();
    let candidates = [
        Some(raw),
        Some(lower.as_str()),
        chinese,
        Some(primary.as_str()),
        alias,
    ];
    candidates.into_iter().flatten().find_map(|candidate| {
        supported
            .iter()
            .find(|(code, model)| {
                code.eq_ignore_ascii_case(candidate) || model.eq_ignore_ascii_case(candidate)
            })
            .map(|(code, _)| code.as_str())
    })
}

/// Outcome of one engine call.
enum LineOutcome {
    Done(String),
    /// The input or output was too long for one request.
    TooLong,
}

#[cfg(feature = "local-mt")]
fn translate_one(
    engine: &Engine,
    line: &str,
    source: &str,
    target: &str,
    cancel: &AtomicBool,
) -> Result<LineOutcome, AppError> {
    use std::os::raw::{c_char, c_void};

    unsafe extern "C" fn progress(_text: *const c_char, user_data: *mut c_void) -> bool {
        // SAFETY: user_data is the &AtomicBool passed below, alive for the call.
        let cancel = unsafe { &*(user_data as *const AtomicBool) };
        !cancel.load(Ordering::SeqCst)
    }

    let invalid = || {
        AppError::new(
            "translation_failed",
            "The text could not be passed to the model.",
        )
    };
    let c_text = std::ffi::CString::new(line).map_err(|_| invalid())?;
    let c_source = std::ffi::CString::new(source).map_err(|_| invalid())?;
    let c_target = std::ffi::CString::new(target).map_err(|_| invalid())?;
    let mut result = ffi::TranslateResult {
        text: std::ptr::null_mut(),
        n_input_tokens: 0,
        n_output_tokens: 0,
        truncated: false,
        t_encode_ms: 0.0,
        t_first_token_ms: 0.0,
        t_decode_ms: 0.0,
        t_total_ms: 0.0,
    };
    // SAFETY: all strings are NUL-terminated and outlive the call; result is
    // released with voxnexus_mt_result_free.
    let status = unsafe {
        ffi::voxnexus_mt_translate_stream(
            engine.ctx,
            c_text.as_ptr(),
            c_source.as_ptr(),
            c_target.as_ptr(),
            progress,
            cancel as *const AtomicBool as *mut c_void,
            &mut result,
        )
    };
    let text = (!result.text.is_null()).then(|| {
        unsafe { std::ffi::CStr::from_ptr(result.text) }
            .to_string_lossy()
            .into_owned()
    });
    let truncated = result.truncated;
    // SAFETY: frees what the library allocated for this result.
    unsafe { ffi::voxnexus_mt_result_free(&mut result) };
    match status {
        ffi::OK if truncated => Ok(LineOutcome::TooLong),
        ffi::OK => Ok(LineOutcome::Done(text.unwrap_or_default())),
        ffi::ERROR_INPUT_TOO_LONG => Ok(LineOutcome::TooLong),
        ffi::ERROR_CANCELLED => Err(cancelled()),
        ffi::ERROR_LANGUAGE => Err(AppError::new(
            "unsupported_language",
            "The on-device model does not support this language pair.",
        )),
        _ => Err(AppError::new(
            "translation_failed",
            "The on-device model could not translate this text.",
        )),
    }
}

fn cancelled() -> AppError {
    AppError::new("translation_cancelled", "The translation was cancelled.")
}

/// Translates one Markdown part, halving it when the model reports it too long.
#[cfg(feature = "local-mt")]
fn translate_part(
    engine: &Engine,
    part: &str,
    languages: (&str, &str),
    target_tag: &str,
    cancel: &AtomicBool,
    depth: usize,
) -> Result<String, AppError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled());
    }
    match translate_one(engine, part, languages.0, languages.1, cancel)? {
        LineOutcome::Done(answer) => Ok(text::clean_output(&answer)),
        LineOutcome::TooLong if depth < MAX_SPLIT_DEPTH => {
            let budget = (super::ai_translate::estimate_tokens(part) / 2).max(8);
            let pieces = text::split_line(part, budget, super::ai_translate::estimate_tokens);
            if pieces.len() < 2 {
                return Err(AppError::new(
                    "translation_failed",
                    "A sentence is too long for the on-device model.",
                ));
            }
            let mut answers = Vec::with_capacity(pieces.len());
            for piece in &pieces {
                answers.push(translate_part(
                    engine,
                    piece,
                    languages,
                    target_tag,
                    cancel,
                    depth + 1,
                )?);
            }
            Ok(text::join_parts(&answers, target_tag))
        }
        LineOutcome::TooLong => Err(AppError::new(
            "translation_failed",
            "A sentence is too long for the on-device model.",
        )),
    }
}

/// Progress of a chapter run.
pub enum ChapterProgress<'a> {
    /// Lines translated so far and the total to translate.
    Lines { done: usize, total: usize },
    /// The Markdown answers so far, one line each.
    Stream(&'a str),
}

/// How many engine requests a chapter needs at least (one per line).
pub fn planned_lines(body_html: &str) -> usize {
    text::segment(body_html)
        .map(|pieces| {
            pieces
                .iter()
                .map(|piece| match piece {
                    Piece::Block(block) => block
                        .lines
                        .iter()
                        .filter(|line| text::TextBlock::line_needs_translation(line))
                        .count(),
                    Piece::Keep(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

/// Translates a chapter body on this computer and returns the XHTML body.
#[cfg(feature = "local-mt")]
pub fn translate_chapter(
    model: &Path,
    source_language: &str,
    target_language: &str,
    body_html: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(ChapterProgress),
) -> Result<String, AppError> {
    let engine = load_engine(model)?;
    let source = resolve_language(source_language, &engine.languages).ok_or_else(|| {
        AppError::new(
            "unsupported_language",
            format!(
                "The on-device model cannot translate from “{}”. Change the source language in Book Settings or choose another model.",
                source_language.trim()
            ),
        )
    })?;
    let target = resolve_language(target_language, &engine.languages).ok_or_else(|| {
        AppError::new(
            "unsupported_language",
            format!(
                "The on-device model cannot translate into “{}”. Change the translation language in Book Settings or choose another model.",
                target_language.trim()
            ),
        )
    })?;
    let pieces = text::segment(body_html)?;
    let total = planned_lines(body_html);
    let mut done = 0usize;
    let mut stream = String::new();
    let mut translations: Vec<Vec<String>> = Vec::new();
    on_progress(ChapterProgress::Lines { done, total });
    for piece in &pieces {
        let Piece::Block(block) = piece else { continue };
        let mut lines = Vec::with_capacity(block.lines.len());
        for line in &block.lines {
            if !text::TextBlock::line_needs_translation(line) {
                lines.push(line.clone());
                continue;
            }
            let parts = text::split_line(
                line,
                LINE_TOKEN_BUDGET,
                super::ai_translate::estimate_tokens,
            );
            let mut answers = Vec::with_capacity(parts.len());
            for part in &parts {
                answers.push(translate_part(
                    &engine,
                    part,
                    (source, target),
                    target_language,
                    cancel,
                    0,
                )?);
            }
            let answer = text::join_parts(&answers, target_language);
            stream.push_str(&answer);
            stream.push('\n');
            lines.push(answer);
            done += 1;
            on_progress(ChapterProgress::Stream(&stream));
            on_progress(ChapterProgress::Lines { done, total });
        }
        translations.push(lines);
    }
    Ok(text::rebuild(&pieces, &translations))
}

#[cfg(not(feature = "local-mt"))]
pub fn translate_chapter(
    _model: &Path,
    _source_language: &str,
    _target_language: &str,
    _body_html: &str,
    _cancel: &AtomicBool,
    _on_progress: impl FnMut(ChapterProgress),
) -> Result<String, AppError> {
    Err(AppError::new(
        "provider_not_available",
        "This build of Sagar does not include the on-device translation engine.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supported() -> Vec<(String, String)> {
        [
            ("en", "eng_Latn"),
            ("my", "mya_Mymr"),
            ("zh-Hans", "zho_Hans"),
            ("zh-Hant", "zho_Hant"),
            ("he", "heb_Hebr"),
            ("tl", "tgl_Latn"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
    }

    #[test]
    fn book_language_tags_resolve_to_model_codes() {
        let list = supported();
        assert_eq!(resolve_language("en-US", &list), Some("en"));
        assert_eq!(resolve_language("my", &list), Some("my"));
        assert_eq!(resolve_language("my-MM", &list), Some("my"));
        assert_eq!(resolve_language("zh-CN", &list), Some("zh-Hans"));
        assert_eq!(resolve_language("zh", &list), Some("zh-Hans"));
        assert_eq!(resolve_language("zh-TW", &list), Some("zh-Hant"));
        assert_eq!(resolve_language("zh-Hant", &list), Some("zh-Hant"));
        assert_eq!(resolve_language("iw", &list), Some("he"));
        assert_eq!(resolve_language("fil", &list), Some("tl"));
        assert_eq!(resolve_language("mya_Mymr", &list), Some("my"));
        assert_eq!(resolve_language("xx", &list), None);
    }

    #[test]
    fn missing_models_point_to_settings() {
        let dir = tempfile::tempdir().unwrap();
        let error = installed_model(dir.path(), "voxnexus-mt-0.6b").unwrap_err();
        assert_eq!(error.code, "provider_not_available");
        assert!(installed_model(dir.path(), "other").is_err());
    }

    #[test]
    fn imports_check_the_checksum_and_keep_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("wrong.gguf");
        std::fs::write(&source, b"not the model").unwrap();
        let error = import_local_model(dir.path(), "voxnexus-mt-0.6b", &source).unwrap_err();
        assert_eq!(error.code, "checksum_mismatch");
        assert!(source.exists());
        let spec = model_spec("voxnexus-mt-0.6b").unwrap();
        assert!(!is_installed(dir.path(), spec));
        assert!(!partial_path(dir.path(), spec).exists());
    }

    #[test]
    fn planned_lines_count_text_lines() {
        assert_eq!(planned_lines("<p>One<br/>Two</p><p>3</p><h1>Three</h1>"), 3);
    }

    /// The engine is linked and refuses a file that is not a model.
    #[cfg(feature = "local-mt")]
    #[test]
    fn engine_rejects_a_file_that_is_not_a_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.gguf");
        std::fs::write(&path, b"GGUF but not really").unwrap();
        let error = load_engine(&path).err().expect("must fail");
        assert_eq!(error.code, "model_load");
        assert!(engine_version().is_some_and(|version| !version.is_empty()));
    }

    /// Translates a small chapter with a real model:
    /// `VOXNEXUS_MT_TEST_MODEL=/path/VoxNexus-MT-0.6B-Q4_0.gguf cargo test -- --ignored real_model`
    #[cfg(feature = "local-mt")]
    #[test]
    #[ignore = "needs the downloaded model file"]
    fn real_model_translates_a_chapter() {
        let Some(path) = std::env::var_os("VOXNEXUS_MT_TEST_MODEL") else {
            return;
        };
        let body = "<h1 id=\"c1\">Chapter One</h1>\n<p>The meeting will start at <em>nine</em> tomorrow morning.<sup><a href=\"#n1\">1</a></sup></p>";
        let cancel = AtomicBool::new(false);
        let html = translate_chapter(Path::new(&path), "en", "my", body, &cancel, |_| {}).unwrap();
        println!("{html}");
        assert!(html.starts_with("<h1 id=\"c1\">"));
        assert!(html.contains("<sup><a href=\"#n1\">1</a></sup>"));
        assert!(html.chars().any(|c| ('\u{1000}'..='\u{109F}').contains(&c)));
    }

    #[test]
    fn downloads_are_pinned_to_the_checked_revision() {
        let spec = model_spec("voxnexus-mt-0.6b").unwrap();
        assert!(download_url(spec).contains(spec.revision));
        assert_eq!(spec.sha256.len(), 64);
    }
}
