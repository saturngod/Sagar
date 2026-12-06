//! Context-window detection for custom providers.
//!
//! Asks the user's own server how large a request may be. Probes carry no
//! book content, go only to the saved base URL (never following redirects),
//! and stop at the first useful answer. Findings from real servers are
//! recorded in `docs/small-context-models-plan.md` (Step 0).
//!
//! Order for the OpenAI-compatible format:
//! 1. llama.cpp `GET {root}/props` → `default_generation_settings.n_ctx`
//!    (the per-request limit; already divided between parallel slots).
//! 2. `GET {base}/models` → llama.cpp `meta.n_ctx`, vLLM `max_model_len`,
//!    OpenRouter `context_length`, or a `context_window` field.
//! 3. LM Studio `GET {root}/api/v0/models`, then `/api/v1/models`.
//! 4. Ollama `GET {root}/api/ps`, then `POST {root}/api/show`.
//!
//! Gemini reads `inputTokenLimit` / `outputTokenLimit` for the saved model.
//! Anthropic and api.openai.com have no limits endpoint; a built-in value is
//! used and labelled as such.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::domain::{CustomProviderSummary, DetectedLimits};
use crate::error::AppError;
use crate::storage::{self, ai_providers};

/// Each probe is local or a single small JSON request; a slow answer means
/// the endpoint does not exist or the server is busy.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// Probe bodies are small JSON documents; anything larger is not one.
const MAX_PROBE_BYTES: u64 = 4 * 1024 * 1024;

/// Result of a user-triggered detection.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitDetection {
    pub provider: CustomProviderSummary,
    pub found: bool,
    /// Short human-readable outcome; never contains URLs, keys or book text.
    pub message: String,
}

/// One answer from a probe, before it is stamped with a time.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    context: u32,
    output: Option<u32>,
    runtime: bool,
    source: &'static str,
}

/// Detects and saves the context window for one saved provider.
pub fn detect_custom_limits(data_dir: &Path, id: &str) -> Result<LimitDetection, AppError> {
    let id = id.trim();
    if id.is_empty() {
        return Err(AppError::new(
            "invalid_provider_id",
            "This provider cannot be checked safely.",
        ));
    }
    storage::initialize(data_dir)?;
    let conn = storage::open_database(&data_dir.join("sagar.db"))?;
    let secret = ai_providers::get_secret(&conn, id)?;
    let base = super::ai::normalize_provider_base_url(&secret.base_url, &secret.protocol)?;
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(PROBE_TIMEOUT)
        .build()
        .map_err(|_| AppError::new("detect_failed", "The check could not start."))?;
    let probe = Probe {
        client: &client,
        key: secret.api_key.trim(),
        protocol: &secret.protocol,
    };
    let outcome = detect(&probe, &base, &secret.protocol, &secret.model);
    let (detected, found, message) = match outcome {
        Ok(Some(found)) => (
            DetectedLimits {
                context: Some(found.context),
                output: found.output,
                kind: Some(
                    if found.runtime {
                        "runtime"
                    } else {
                        "model_max"
                    }
                    .into(),
                ),
                source: Some(found.source.into()),
                at: Some(chrono::Utc::now().to_rfc3339()),
            },
            true,
            describe(&found),
        ),
        Ok(None) => (
            DetectedLimits::default(),
            false,
            "This server does not report its context window. Enter it yourself.".to_string(),
        ),
        Err(message) => (DetectedLimits::default(), false, message),
    };
    ai_providers::set_detected(&conn, id, &detected)?;
    let provider = ai_providers::get_summary(&conn, id)?;
    let message = match (
        &provider.limits.known_model,
        provider.limits.effective_source.as_str(),
    ) {
        (Some(label), "catalog") => format!(
            "{message} Sagar uses {} tokens, the known limit for {label}.",
            group(provider.limits.effective_context)
        ),
        _ => message,
    };
    Ok(LimitDetection {
        provider,
        found,
        message,
    })
}

fn describe(found: &Found) -> String {
    let source = source_label(found.source);
    if found.runtime {
        format!("Detected {} tokens from {source}.", group(found.context))
    } else {
        format!(
            "{source} reports a model maximum of {} tokens. The server may use less; enter the real value if you know it.",
            group(found.context)
        )
    }
}

fn source_label(source: &str) -> &'static str {
    match source {
        "llama_cpp" => "the llama.cpp server",
        "lm_studio" => "LM Studio",
        "ollama" => "Ollama",
        "vllm" => "the vLLM server",
        "openrouter" => "OpenRouter",
        "gemini" => "the Gemini API",
        "catalog" => "Sagar's list of known models",
        _ => "the server",
    }
}

/// 262144 → "262,144".
fn group(value: u32) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

// ----------------------------------------------------------------- probing

struct Probe<'a> {
    client: &'a reqwest::blocking::Client,
    key: &'a str,
    protocol: &'a str,
}

/// `Err` only when the server cannot be reached at all; other failures
/// (404, non-JSON, timeouts on one endpoint) move on to the next probe.
enum Fetch {
    Json(Value),
    Missing,
    Unreachable,
}

impl Probe<'_> {
    fn send(&self, request: reqwest::blocking::RequestBuilder) -> Fetch {
        let request = if self.key.is_empty() {
            request
        } else {
            match self.protocol {
                "gemini" => request.header("x-goog-api-key", self.key),
                "anthropic" => request
                    .header("x-api-key", self.key)
                    .header("anthropic-version", "2023-06-01"),
                _ => request.bearer_auth(self.key),
            }
        };
        let response = match request.header("Accept", "application/json").send() {
            Ok(response) => response,
            Err(error) if error.is_connect() => return Fetch::Unreachable,
            Err(_) => return Fetch::Missing,
        };
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|length| length > MAX_PROBE_BYTES)
        {
            return Fetch::Missing;
        }
        match response.bytes() {
            Ok(bytes) if bytes.len() as u64 <= MAX_PROBE_BYTES => serde_json::from_slice(&bytes)
                .map(Fetch::Json)
                .unwrap_or(Fetch::Missing),
            _ => Fetch::Missing,
        }
    }

    fn get(&self, url: &str) -> Fetch {
        self.send(self.client.get(url))
    }

    fn post(&self, url: &str, body: &Value) -> Fetch {
        self.send(self.client.post(url).json(body))
    }
}

fn detect(
    probe: &Probe<'_>,
    base: &str,
    protocol: &str,
    model: &str,
) -> Result<Option<Found>, String> {
    match protocol {
        "anthropic" => Ok(Some(Found {
            context: 200_000,
            output: Some(crate::domain::DEFAULT_OUTPUT_CAP),
            runtime: true,
            source: "catalog",
        })),
        "gemini" => {
            let model = model.strip_prefix("models/").unwrap_or(model);
            match probe.get(&format!("{base}/models/{model}")) {
                Fetch::Json(body) => Ok(parse_gemini_model(&body)),
                Fetch::Missing => Ok(None),
                Fetch::Unreachable => Err(unreachable()),
            }
        }
        _ => detect_openai_compatible(probe, base, model),
    }
}

fn unreachable() -> String {
    "The server could not be reached. Start it, then check again.".to_string()
}

fn detect_openai_compatible(
    probe: &Probe<'_>,
    base: &str,
    model: &str,
) -> Result<Option<Found>, String> {
    let root = server_root(base);
    match probe.get(&format!("{root}/props")) {
        Fetch::Json(body) => {
            if let Some(found) = parse_llama_props(&body) {
                return Ok(Some(found));
            }
        }
        Fetch::Unreachable => return Err(unreachable()),
        Fetch::Missing => {}
    }
    if let Fetch::Json(body) = probe.get(&format!("{base}/models"))
        && let Some(found) = parse_openai_models(&body, model)
    {
        return Ok(Some(found));
    }
    for path in ["/api/v0/models", "/api/v1/models"] {
        if let Fetch::Json(body) = probe.get(&format!("{root}{path}"))
            && let Some(found) = parse_lm_studio(&body, model)
        {
            return Ok(Some(found));
        }
    }
    if let Some(found) = detect_ollama(probe, &root, model) {
        return Ok(Some(found));
    }
    if reqwest::Url::parse(base)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .as_deref()
        == Some("api.openai.com")
    {
        return Ok(Some(Found {
            context: 128_000,
            output: None,
            runtime: true,
            source: "catalog",
        }));
    }
    Ok(None)
}

fn detect_ollama(probe: &Probe<'_>, root: &str, model: &str) -> Option<Found> {
    // A loaded model reports the window it is actually running with.
    if let Fetch::Json(body) = probe.get(&format!("{root}/api/ps"))
        && let Some(found) = parse_ollama_ps(&body, model)
    {
        return Some(found);
    }
    match probe.post(
        &format!("{root}/api/show"),
        &serde_json::json!({ "model": model }),
    ) {
        Fetch::Json(body) => parse_ollama_show(&body),
        _ => None,
    }
}

/// `http://host:9931/v1` → `http://host:9931`. Server-specific endpoints
/// (`/props`, `/api/...`) live beside the OpenAI-compatible `/v1` prefix.
fn server_root(base: &str) -> String {
    base.strip_suffix("/v1").unwrap_or(base).to_string()
}

// ----------------------------------------------------------------- parsing

fn positive(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .or_else(|| {
            value
                .as_f64()
                .filter(|v| v.fract() == 0.0 && *v > 0.0)
                .map(|v| v as u64)
        })
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
}

/// llama.cpp `/props`: `n_ctx` is the per-request window (with `--parallel`
/// it is already divided between slots).
fn parse_llama_props(body: &Value) -> Option<Found> {
    let context = positive(&body["default_generation_settings"]["n_ctx"])?;
    Some(Found {
        context,
        output: None,
        runtime: true,
        source: "llama_cpp",
    })
}

/// The entry for the saved model, or the only entry when the server lists
/// just one (local servers often ignore the model name).
fn model_entry<'a>(items: &'a [Value], model: &str, keys: &[&str]) -> Option<&'a Value> {
    items
        .iter()
        .find(|item| keys.iter().any(|key| item[*key].as_str() == Some(model)))
        .or_else(|| (items.len() == 1).then(|| &items[0]))
}

/// `GET {base}/models` from OpenAI-compatible servers that add limits.
fn parse_openai_models(body: &Value, model: &str) -> Option<Found> {
    let items = body["data"].as_array()?;
    let entry = model_entry(items, model, &["id"])?;
    if entry["owned_by"].as_str() == Some("llamacpp")
        && let Some(context) = positive(&entry["meta"]["n_ctx"])
    {
        return Some(Found {
            context,
            output: None,
            runtime: true,
            source: "llama_cpp",
        });
    }
    if let Some(context) = positive(&entry["max_model_len"]) {
        return Some(Found {
            context,
            output: None,
            runtime: true,
            source: "vllm",
        });
    }
    if let Some(context) = positive(&entry["context_length"]) {
        return Some(Found {
            context,
            output: positive(&entry["top_provider"]["max_completion_tokens"]),
            runtime: true,
            source: "openrouter",
        });
    }
    positive(&entry["context_window"]).map(|context| Found {
        context,
        output: positive(&entry["max_completion_tokens"]),
        runtime: true,
        source: "openai",
    })
}

/// LM Studio v0 (`data[].loaded_context_length` / `max_context_length`) and
/// v1 (`models[].loaded_instances[].config.context_length`).
fn parse_lm_studio(body: &Value, model: &str) -> Option<Found> {
    if let Some(items) = body["data"].as_array()
        && let Some(entry) = model_entry(items, model, &["id"])
    {
        if let Some(context) = positive(&entry["loaded_context_length"]) {
            return Some(Found {
                context,
                output: None,
                runtime: true,
                source: "lm_studio",
            });
        }
        if let Some(context) = positive(&entry["max_context_length"]) {
            return Some(Found {
                context,
                output: None,
                runtime: false,
                source: "lm_studio",
            });
        }
    }
    let items = body["models"].as_array()?;
    let entry = model_entry(items, model, &["key", "id"])?;
    let loaded = entry["loaded_instances"].as_array().and_then(|instances| {
        instances
            .iter()
            .filter_map(|instance| positive(&instance["config"]["context_length"]))
            .min()
    });
    if let Some(context) = loaded {
        return Some(Found {
            context,
            output: None,
            runtime: true,
            source: "lm_studio",
        });
    }
    positive(&entry["max_context_length"]).map(|context| Found {
        context,
        output: None,
        runtime: false,
        source: "lm_studio",
    })
}

/// Ollama `/api/ps`: models currently loaded, with the window in use.
fn parse_ollama_ps(body: &Value, model: &str) -> Option<Found> {
    let items = body["models"].as_array()?;
    let entry = model_entry(items, model, &["name", "model"])?;
    positive(&entry["context_length"]).map(|context| Found {
        context,
        output: None,
        runtime: true,
        source: "ollama",
    })
}

/// Ollama `/api/show`. A `num_ctx` parameter in the Modelfile is what the
/// server runs with. Otherwise only the model maximum is known, and Ollama
/// runs with its own smaller default unless told otherwise.
fn parse_ollama_show(body: &Value) -> Option<Found> {
    let num_ctx = body["parameters"].as_str().and_then(|parameters| {
        parameters.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some("num_ctx"))
                .then(|| words.next()?.parse::<u32>().ok())
                .flatten()
                .filter(|value| *value > 0)
        })
    });
    if let Some(context) = num_ctx {
        return Some(Found {
            context,
            output: None,
            runtime: true,
            source: "ollama",
        });
    }
    let info = body["model_info"].as_object()?;
    info.iter()
        .filter(|(key, _)| key.ends_with(".context_length"))
        .find_map(|(_, value)| positive(value))
        .map(|context| Found {
            context,
            output: None,
            runtime: false,
            source: "ollama",
        })
}

/// Gemini `models/{model}`: input and output limits for this model.
fn parse_gemini_model(body: &Value) -> Option<Found> {
    let context = positive(&body["inputTokenLimit"])?;
    Some(Found {
        context,
        output: positive(&body["outputTokenLimit"]),
        runtime: true,
        source: "gemini",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn llama_props_reports_the_per_slot_window() {
        // Recorded from `llama serve -c 8192 -np 2` (Step 0).
        let body =
            json!({"default_generation_settings":{"n_ctx":4096,"params":{}},"total_slots":2});
        let found = parse_llama_props(&body).unwrap();
        assert_eq!(found.context, 4096);
        assert!(found.runtime);
        assert_eq!(found.source, "llama_cpp");
        assert!(parse_llama_props(&json!({"error":"x"})).is_none());
    }

    #[test]
    fn llama_models_meta_uses_n_ctx_not_the_training_size() {
        let body = json!({"object":"list","data":[{"id":"tencent/Hy-MT3-1.8B-GGUF:Q4_K_M","owned_by":"llamacpp",
            "meta":{"n_ctx":4096,"n_ctx_train":262144}}]});
        let found = parse_openai_models(&body, "something-else").unwrap();
        assert_eq!(found.context, 4096);
        assert_eq!(found.source, "llama_cpp");
    }

    #[test]
    fn generic_model_lists_are_read_by_known_field() {
        let vllm = json!({"data":[{"id":"m","max_model_len":32768}]});
        assert_eq!(parse_openai_models(&vllm, "m").unwrap().source, "vllm");
        let openrouter = json!({"data":[
            {"id":"a","context_length":8000},
            {"id":"m","context_length":131072,"top_provider":{"max_completion_tokens":16384}}]});
        let found = parse_openai_models(&openrouter, "m").unwrap();
        assert_eq!((found.context, found.output), (131072, Some(16384)));
        // Several models and none matches: do not guess.
        assert!(parse_openai_models(&openrouter, "missing").is_none());
        assert!(parse_openai_models(&json!({"data":[{"id":"m"}]}), "m").is_none());
    }

    #[test]
    fn lm_studio_prefers_the_loaded_window() {
        let v0 = json!({"data":[{"id":"qwen","max_context_length":131072,"loaded_context_length":4096}]});
        let found = parse_lm_studio(&v0, "qwen").unwrap();
        assert_eq!((found.context, found.runtime), (4096, true));
        let unloaded = json!({"data":[{"id":"qwen","max_context_length":131072}]});
        let found = parse_lm_studio(&unloaded, "qwen").unwrap();
        assert_eq!((found.context, found.runtime), (131072, false));
        let v1 = json!({"models":[{"key":"qwen","max_context_length":131072,
            "loaded_instances":[{"config":{"context_length":8192}}]}]});
        assert_eq!(parse_lm_studio(&v1, "qwen").unwrap().context, 8192);
    }

    #[test]
    fn ollama_uses_num_ctx_or_reports_only_the_maximum() {
        let ps = json!({"models":[{"name":"qwen3:8b","context_length":8192}]});
        assert_eq!(parse_ollama_ps(&ps, "qwen3:8b").unwrap().context, 8192);
        let with_param = json!({"parameters":"temperature 0.7\nnum_ctx 16384\n",
            "model_info":{"qwen3.context_length":40960}});
        let found = parse_ollama_show(&with_param).unwrap();
        assert_eq!((found.context, found.runtime), (16384, true));
        let without =
            json!({"parameters":"temperature 0.7","model_info":{"qwen3.context_length":40960}});
        let found = parse_ollama_show(&without).unwrap();
        assert_eq!((found.context, found.runtime), (40960, false));
    }

    #[test]
    fn gemini_reads_input_and_output_limits() {
        let body =
            json!({"name":"models/gemini-x","inputTokenLimit":1048576,"outputTokenLimit":65536});
        let found = parse_gemini_model(&body).unwrap();
        assert_eq!((found.context, found.output), (1_048_576, Some(65_536)));
    }

    #[test]
    fn root_strips_only_a_trailing_v1() {
        assert_eq!(
            server_root("http://127.0.0.1:9931/v1"),
            "http://127.0.0.1:9931"
        );
        assert_eq!(server_root("http://host/proxy/v1"), "http://host/proxy");
        assert_eq!(server_root("http://host/api"), "http://host/api");
    }

    #[test]
    fn numbers_are_grouped_for_messages() {
        assert_eq!(group(4096), "4,096");
        assert_eq!(group(262_144), "262,144");
        assert_eq!(group(512), "512");
        assert_eq!(group(10_000_000), "10,000,000");
    }

    /// Serves canned JSON by path; anything else is a 404. Returns the
    /// request lines it saw.
    fn fake_server(
        routes: Vec<(&'static str, String)>,
        requests: usize,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..requests {
                let Ok((mut socket, _)) = listener.accept() else {
                    break;
                };
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..read]).to_string();
                let line = head.lines().next().unwrap_or("").to_string();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                seen.push(line);
                let reply = routes.iter().find(|(route, _)| *route == path);
                let (status, body) = match reply {
                    Some((_, body)) => ("200 OK", body.clone()),
                    None => ("404 Not Found", "{\"error\":\"not found\"}".to_string()),
                };
                let _ = write!(
                    socket,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.flush();
            }
            seen
        });
        (url, handle)
    }

    fn client() -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(PROBE_TIMEOUT)
            .build()
            .unwrap()
    }

    #[test]
    fn llama_server_is_detected_from_props_first() {
        let (url, handle) = fake_server(
            vec![(
                "/props",
                json!({"default_generation_settings":{"n_ctx":4096}}).to_string(),
            )],
            1,
        );
        let client = client();
        let probe = Probe {
            client: &client,
            key: "",
            protocol: "openai",
        };
        let found = detect(&probe, &format!("{url}/v1"), "openai", "m")
            .unwrap()
            .unwrap();
        assert_eq!(found.context, 4096);
        let seen = handle.join().unwrap();
        assert_eq!(seen, vec!["GET /props HTTP/1.1".to_string()]);
    }

    #[test]
    fn ollama_is_found_after_other_probes_miss() {
        let (url, handle) = fake_server(
            vec![(
                "/api/show",
                json!({"parameters":"num_ctx 8192"}).to_string(),
            )],
            6,
        );
        let client = client();
        let probe = Probe {
            client: &client,
            key: "",
            protocol: "openai",
        };
        let found = detect(&probe, &format!("{url}/v1"), "openai", "qwen3:8b")
            .unwrap()
            .unwrap();
        assert_eq!((found.context, found.source), (8192, "ollama"));
        let seen = handle.join().unwrap();
        assert_eq!(seen.last().unwrap(), "POST /api/show HTTP/1.1");
    }

    #[test]
    fn an_unreachable_server_is_reported_without_more_probes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let client = client();
        let probe = Probe {
            client: &client,
            key: "",
            protocol: "openai",
        };
        let error = detect(&probe, &format!("{url}/v1"), "openai", "m").unwrap_err();
        assert!(error.contains("could not be reached"));
    }

    #[test]
    fn a_server_with_no_limits_reports_nothing() {
        let (url, handle) = fake_server(
            vec![("/v1/models", json!({"data":[{"id":"m"}]}).to_string())],
            6,
        );
        let client = client();
        let probe = Probe {
            client: &client,
            key: "",
            protocol: "openai",
        };
        assert!(
            detect(&probe, &format!("{url}/v1"), "openai", "m")
                .unwrap()
                .is_none()
        );
        drop(handle);
    }
}

/// Opt-in check against a real server, skipped in normal runs:
/// `SAGAR_LIVE_OPENAI_BASE=http://127.0.0.1:9931/v1 cargo test live_server -- --ignored --nocapture`
#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore = "needs a running local model server"]
    fn live_server_reports_its_window() {
        let Ok(base) = std::env::var("SAGAR_LIVE_OPENAI_BASE") else {
            return;
        };
        let model = std::env::var("SAGAR_LIVE_MODEL").unwrap_or_default();
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(PROBE_TIMEOUT)
            .build()
            .unwrap();
        let probe = Probe {
            client: &client,
            key: "",
            protocol: "openai",
        };
        let found = detect(&probe, base.trim_end_matches('/'), "openai", &model)
            .expect("reachable")
            .expect("reports a window");
        println!("{found:?} → {}", describe(&found));
        assert!(found.context >= 512);
    }
}
