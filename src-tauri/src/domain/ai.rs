//! AI provider settings models (settings-only slice).
//!
//! No book content is ever attached to these DTOs. API keys are never
//! serialized back to the frontend; summaries only report whether a key is
//! present.

/// Built-in CLI provider identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliProviderId {
    Codex,
    Opencode,
    ClaudeCode,
    Agy,
    Qoder,
}

impl CliProviderId {
    pub fn as_str(&self) -> &'static str {
        match self {
            CliProviderId::Codex => "codex",
            CliProviderId::Opencode => "opencode",
            CliProviderId::ClaudeCode => "claude_code",
            CliProviderId::Agy => "agy",
            CliProviderId::Qoder => "qoder",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            CliProviderId::Codex => "Codex",
            CliProviderId::Opencode => "OpenCode",
            CliProviderId::ClaudeCode => "Claude Code",
            CliProviderId::Agy => "Antigravity (agy)",
            CliProviderId::Qoder => "Qoder",
        }
    }

    /// Binary names searched on `PATH` (without OS suffixes; Windows
    /// extensions are added at lookup time).
    pub fn binaries(&self) -> &'static [&'static str] {
        match self {
            CliProviderId::Codex => &["codex"],
            CliProviderId::Opencode => &["opencode"],
            CliProviderId::ClaudeCode => &["claude"],
            CliProviderId::Agy => &["agy"],
            CliProviderId::Qoder => &["qodercli", "qoder"],
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "codex" => Some(CliProviderId::Codex),
            "opencode" => Some(CliProviderId::Opencode),
            "claude_code" => Some(CliProviderId::ClaudeCode),
            "agy" => Some(CliProviderId::Agy),
            "qoder" => Some(CliProviderId::Qoder),
            _ => None,
        }
    }

    pub fn all() -> [CliProviderId; 5] {
        [
            CliProviderId::Codex,
            CliProviderId::Opencode,
            CliProviderId::ClaudeCode,
            CliProviderId::Agy,
            CliProviderId::Qoder,
        ]
    }
}

/// PATH-only availability for one built-in CLI (no process is spawned and no
/// network request is made for the list view).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliProviderStatus {
    pub id: String,
    pub label: String,
    pub binaries: Vec<String>,
    pub available: bool,
}

/// Result of an explicit per-provider check: PATH lookup plus a bounded
/// `<binary> --version` probe. No book content or API keys are involved.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliCheckResult {
    pub id: String,
    pub label: String,
    pub available: bool,
    pub connected: bool,
    pub version: Option<String>,
    /// Short human-readable outcome; never contains filesystem paths.
    pub message: String,
}

/// A user-added API provider with an explicit wire protocol. The secret itself is never
/// serialized; only its presence is reported.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProviderSummary {
    pub protocol: String,
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub has_api_key: bool,
    pub created_at: String,
    pub updated_at: String,
    pub limits: ProviderLimits,
    /// `general` | `translation_model`.
    pub prompt_style: String,
}

/// Window used when nothing is known about a provider.
pub const DEFAULT_CONTEXT_TOKENS: u32 = 4096;
/// A model maximum is only a ceiling: servers often run with less, so an
/// unconfirmed maximum is capped to this value.
pub const UNCONFIRMED_CONTEXT_CAP: u32 = 8192;
/// Output limit used when neither the user nor the server gave one.
pub const DEFAULT_OUTPUT_CAP: u32 = 8192;

/// What a server reported about its context window. Token counts and short
/// identifiers only; never book content, URLs or secrets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetectedLimits {
    pub context: Option<u32>,
    pub output: Option<u32>,
    /// `runtime` (what the server runs with) or `model_max` (the model's
    /// trained maximum; the server may use less).
    pub kind: Option<String>,
    /// `llama_cpp` | `lm_studio` | `ollama` | `vllm` | `openrouter` | `gemini`.
    pub source: Option<String>,
    pub at: Option<String>,
}

/// Context-window settings for one custom provider, with the values Sagar
/// will actually plan with.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLimits {
    /// The user's own value; `None` means Auto.
    pub context_window: Option<u32>,
    /// The user's own value; `None` means Auto.
    pub max_output_tokens: Option<u32>,
    pub detected_context: Option<u32>,
    pub detected_output: Option<u32>,
    pub detected_kind: Option<String>,
    pub detected_source: Option<String>,
    pub detected_at: Option<String>,
    pub effective_context: u32,
    pub effective_output: u32,
    /// `user` | `detected` | `catalog` | `model_max` | `default`.
    pub effective_source: String,
    /// The name of the known model the ID matched, such as "Hy-MT".
    pub known_model: Option<String>,
}

/// A model Sagar knows by its ID, with the limits it was trained for.
/// Servers report the maximum stored in the model file, which can be far
/// more than the model handles well (Hy-MT3 files report 262,144 tokens;
/// the model card says 8,192).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownModel {
    /// Lower-case parts of a model ID that identify the model.
    pub patterns: &'static [&'static str],
    pub label: &'static str,
    pub context: u32,
    pub output: u32,
    /// Trained only to translate: suits the Translation model prompt style.
    pub translation_model: bool,
}

pub const KNOWN_MODELS: &[KnownModel] = &[KnownModel {
    patterns: &["hy-mt", "hunyuan-mt"],
    label: "Hy-MT",
    context: 8192,
    output: 4096,
    translation_model: true,
}];

/// The known model a model ID names, if any. Matching ignores case and
/// any organization prefix or quantization suffix.
pub fn known_model(model: &str) -> Option<&'static KnownModel> {
    let model = model.to_ascii_lowercase();
    KNOWN_MODELS
        .iter()
        .find(|known| known.patterns.iter().any(|pattern| model.contains(pattern)))
}

/// How Sagar writes translation prompts for a provider.
pub const PROMPT_STYLE_GENERAL: &str = "general";
pub const PROMPT_STYLE_TRANSLATION_MODEL: &str = "translation_model";

impl ProviderLimits {
    /// Chooses the window in this order: the user's value, then a detected
    /// runtime value or a known model's limit, whichever is smaller (the
    /// server may run with less than the model handles; the file may claim
    /// more), then a detected model maximum (capped, because the server may
    /// run with less), then a safe default.
    pub fn resolve(
        context_window: Option<u32>,
        max_output_tokens: Option<u32>,
        detected: DetectedLimits,
        known: Option<&KnownModel>,
    ) -> Self {
        let runtime = detected.kind.as_deref() == Some("runtime");
        let (effective_context, effective_source) = match (context_window, detected.context, known)
        {
            (Some(value), _, _) => (value, "user"),
            (None, Some(value), Some(known)) if runtime && value < known.context => {
                (value, "detected")
            }
            (None, _, Some(known)) => (known.context, "catalog"),
            (None, Some(value), None) if runtime => (value, "detected"),
            (None, Some(value), None) => (value.min(UNCONFIRMED_CONTEXT_CAP), "model_max"),
            (None, None, None) => (DEFAULT_CONTEXT_TOKENS, "default"),
        };
        let known_output = known.map(|known| match detected.output {
            Some(output) => output.min(known.output),
            None => known.output,
        });
        let effective_output = max_output_tokens
            .or(known_output)
            .or(detected.output)
            .unwrap_or_else(|| (effective_context / 2).min(DEFAULT_OUTPUT_CAP))
            .min(effective_context)
            .max(1);
        ProviderLimits {
            context_window,
            max_output_tokens,
            detected_context: detected.context,
            detected_output: detected.output,
            detected_kind: detected.kind,
            detected_source: detected.source,
            detected_at: detected.at,
            effective_context,
            effective_output,
            effective_source: effective_source.to_string(),
            known_model: known.map(|known| known.label.to_string()),
        }
    }
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderList {
    pub cli: Vec<CliProviderStatus>,
    pub custom: Vec<CustomProviderSummary>,
}

/// Outcome of a user-triggered `GET {base}/models` probe. The request carries
/// only the stored key; no book text is ever sent.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTestResult {
    pub ok: bool,
    pub model_count: Option<usize>,
    /// Short human-readable outcome; never echoes the key or URL.
    pub message: String,
}

/// One selectable translation model. `detail` is a short human hint, never a
/// filesystem path or secret.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationModel {
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
    pub reasoning_efforts: Option<Vec<String>>,
}

/// Models offered for one agent. `source` is `live` (queried from the tool or
/// endpoint just now) or `catalog` (built-in known list / saved fallback).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationModelList {
    pub agent: String,
    pub source: String,
    pub models: Vec<TranslationModel>,
    /// Short human-readable note about where the list came from.
    pub message: String,
}

/// The persisted translation choice for future translation work. Selecting a
/// model never starts translation and never sends book content anywhere.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationSelection {
    pub reasoning_effort: Option<String>,
    pub agent: String,
    pub model: String,
    pub updated_at: String,
}

/// Handle for a running CLI translation job.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTranslationStart {
    pub job_id: String,
}

/// Terminal or progress event for a translation job. The saved draft is never
/// modified by the backend; the frontend inserts `proposal_html` only on user
/// confirmation.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTranslationEvent {
    pub job_id: String,
    pub chapter_id: String,
    /// `started` | `status` | `stream` | `done` | `failed` | `cancelled`.
    pub kind: String,
    pub proposal_html: Option<String>,
    /// Full-so-far translated text for `stream` events; text
    /// shown locally only, never logged or telemetered.
    pub partial_text: Option<String>,
    /// Short human-readable outcome; never contains book text or secrets.
    pub message: String,
    /// On `done`: inline formatting or images the proposal is missing.
    pub formatting_loss: Option<FormattingLoss>,
    /// On `done`: how many new names this run added to the book's name list.
    pub names_added: usize,
}

/// Inline formatting or images that a proposal lost compared with what was
/// sent. Section numbers and element names only; never book text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormattingLoss {
    /// 1-based top-level section numbers, at most [`FormattingLoss::LISTED`].
    pub sections: Vec<usize>,
    /// How many sections lost something (may exceed `sections.len()`).
    pub section_count: usize,
    pub total_sections: usize,
    /// Element names that went missing, such as `em` or `a`.
    pub elements: Vec<String>,
}

impl FormattingLoss {
    pub const LISTED: usize = 20;
}

/// What a chapter run will send, shown before the user starts it. Counts and
/// flags only; never book text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiRunPlan {
    /// The provider uses the Translation model prompt style.
    pub translation_model: bool,
    /// Requests the chapter is planned to take (1 when it is not split).
    pub parts: usize,
    pub sections: usize,
    /// Glossary terms read from book-wide and current-run instructions.
    pub glossary_terms: usize,
    /// Of those, the terms that appear in this chapter.
    pub glossary_terms_in_chapter: usize,
    /// Entries in the book's name list.
    pub names: usize,
    /// Of those, the names that appear in this chapter and are sent.
    pub names_in_chapter: usize,
    /// The book lists names but this model cannot be given them.
    pub names_not_sent: bool,
    /// Instruction lines that are not term pairs, which this style does not send.
    pub instructions_not_sent: bool,
    /// Book Settings skills exist but this style does not send them.
    pub skills_not_sent: bool,
}

/// Handle for a running HTML-fix job. The input is the user's current draft
/// HTML (not the stored source); the backend never modifies the saved draft.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiHtmlFixStart {
    pub job_id: String,
}

/// Terminal or progress event for an HTML-fix job. The saved draft is never
/// modified by the backend; the frontend fills `fixed_html` into the editor
/// only on user confirmation.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiHtmlFixEvent {
    pub job_id: String,
    pub chapter_id: String,
    /// `started` | `status` | `stream` | `done` | `failed` | `cancelled`.
    pub kind: String,
    pub fixed_html: Option<String>,
    /// Full-so-far translated text for `stream` events; text
    /// shown locally only, never logged or telemetered.
    pub partial_text: Option<String>,
    /// Short human-readable outcome; never contains book text or secrets.
    pub message: String,
}

#[cfg(test)]
mod limits_tests {
    use super::*;

    fn detected(context: u32, kind: &str) -> DetectedLimits {
        DetectedLimits {
            context: Some(context),
            output: None,
            kind: Some(kind.into()),
            source: Some("llama_cpp".into()),
            at: Some("2026-12-05T00:00:00Z".into()),
        }
    }

    #[test]
    fn user_value_wins_over_detection() {
        let limits = ProviderLimits::resolve(Some(8192), None, detected(4096, "runtime"), None);
        assert_eq!(limits.effective_context, 8192);
        assert_eq!(limits.effective_source, "user");
        assert_eq!(limits.effective_output, 4096);
        assert_eq!(limits.detected_context, Some(4096));
    }

    #[test]
    fn detected_runtime_value_is_used_as_is() {
        let limits = ProviderLimits::resolve(None, None, detected(262_144, "runtime"), None);
        assert_eq!(limits.effective_context, 262_144);
        assert_eq!(limits.effective_source, "detected");
        assert_eq!(limits.effective_output, DEFAULT_OUTPUT_CAP);
    }

    #[test]
    fn model_maximum_is_capped_because_the_server_may_use_less() {
        let limits = ProviderLimits::resolve(None, None, detected(262_144, "model_max"), None);
        assert_eq!(limits.effective_context, UNCONFIRMED_CONTEXT_CAP);
        assert_eq!(limits.effective_source, "model_max");
    }

    #[test]
    fn nothing_known_uses_the_safe_default() {
        let limits = ProviderLimits::resolve(None, None, DetectedLimits::default(), None);
        assert_eq!(limits.effective_context, DEFAULT_CONTEXT_TOKENS);
        assert_eq!(limits.effective_output, DEFAULT_CONTEXT_TOKENS / 2);
        assert_eq!(limits.effective_source, "default");
    }

    #[test]
    fn output_never_exceeds_the_window() {
        let limits =
            ProviderLimits::resolve(Some(4096), Some(10_000), DetectedLimits::default(), None);
        assert_eq!(limits.effective_output, 4096);
        let detected_output = DetectedLimits {
            output: Some(65_536),
            ..detected(1_048_576, "runtime")
        };
        let limits = ProviderLimits::resolve(None, None, detected_output, None);
        assert_eq!(limits.effective_output, 65_536);
    }

    const HY_MT: &str = "tencent/Hy-MT3-1.8B-GGUF:Q8_0";

    #[test]
    fn known_models_match_by_id_part() {
        assert_eq!(known_model(HY_MT).map(|k| k.label), Some("Hy-MT"));
        assert!(known_model("hy-mt3:1.8b").is_some());
        assert!(known_model("Tencent/Hunyuan-MT-7B").is_some());
        assert!(known_model("qwen3-8b").is_none());
    }

    #[test]
    fn known_limit_wins_over_a_larger_detected_value() {
        let known = known_model(HY_MT);
        let limits = ProviderLimits::resolve(None, None, detected(262_144, "runtime"), known);
        assert_eq!(limits.effective_context, 8192);
        assert_eq!(limits.effective_output, 4096);
        assert_eq!(limits.effective_source, "catalog");
        assert_eq!(limits.known_model.as_deref(), Some("Hy-MT"));
        assert_eq!(limits.detected_context, Some(262_144));
    }

    #[test]
    fn a_smaller_runtime_window_wins_over_the_known_limit() {
        let known = known_model(HY_MT);
        let limits = ProviderLimits::resolve(None, None, detected(4096, "runtime"), known);
        assert_eq!(limits.effective_context, 4096);
        assert_eq!(limits.effective_source, "detected");
        assert_eq!(limits.effective_output, 4096);
    }

    #[test]
    fn known_limit_is_used_without_detection_and_over_a_model_maximum() {
        let known = known_model(HY_MT);
        for detected in [DetectedLimits::default(), detected(262_144, "model_max")] {
            let limits = ProviderLimits::resolve(None, None, detected, known);
            assert_eq!(limits.effective_context, 8192);
            assert_eq!(limits.effective_source, "catalog");
        }
    }

    #[test]
    fn user_values_win_over_the_known_limit() {
        let known = known_model(HY_MT);
        let limits =
            ProviderLimits::resolve(Some(16_384), Some(6000), DetectedLimits::default(), known);
        assert_eq!(limits.effective_context, 16_384);
        assert_eq!(limits.effective_output, 6000);
        assert_eq!(limits.effective_source, "user");
    }
}
