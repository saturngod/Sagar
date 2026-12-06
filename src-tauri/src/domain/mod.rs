//! Domain models shared by services, storage and the typed command bridge.
//! Field names serialize to camelCase to match the TypeScript DTOs in
//! src/types.

mod ai;
mod chapter;
mod project;

pub use ai::{
    AiHtmlFixEvent, AiHtmlFixStart, AiProviderList, AiRunPlan, AiTranslationEvent,
    AiTranslationStart, CliCheckResult, CliProviderId, CliProviderStatus, CustomProviderSummary,
    CustomTestResult, DEFAULT_OUTPUT_CAP, DetectedLimits, FormattingLoss, KNOWN_MODELS, KnownModel,
    PROMPT_STYLE_GENERAL, PROMPT_STYLE_TRANSLATION_MODEL, ProviderLimits, TranslationModel,
    TranslationModelList, TranslationSelection, known_model,
};
pub use chapter::{
    BlockView, ChapterContent, ChapterDocument, ChapterImage, ChapterReview, ExportOutcome,
    ExportReview, SaveResult,
};
pub use project::{
    ChapterSummary, CoverImage, ImportResult, ImportWarning, ProjectSummary, strip_fragment,
};
