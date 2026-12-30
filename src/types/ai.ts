/** AI provider settings DTOs from the Rust settings service. */

export type CliProviderStatus = {
  id: string;
  label: string;
  binaries: string[];
  available: boolean;
};

export type CliCheckResult = {
  id: string;
  label: string;
  available: boolean;
  connected: boolean;
  version: string | null;
  message: string;
};

export type ApiProtocol = "openai" | "gemini" | "anthropic";

export type CustomProviderSummary = {
  protocol: ApiProtocol;
  id: string;
  name: string;
  baseUrl: string;
  model: string;
  hasApiKey: boolean;
  createdAt: string;
  updatedAt: string;
  limits: ProviderLimits;
  promptStyle: PromptStyle;
};

/**
 * How Sagar writes translation prompts for a provider: full instructions for
 * chat models, or a short prompt for models trained only to translate.
 */
export type PromptStyle = "general" | "translation_model";

/** A model Sagar knows by ID, with the limits it was trained for. */
export type KnownModel = {
  /** Lower-case parts of a model ID that identify the model. */
  patterns: string[];
  label: string;
  context: number;
  output: number;
  translationModel: boolean;
};

/** Where Sagar's planned context window came from. */
export type LimitSource = "user" | "detected" | "catalog" | "model_max" | "default";

/** Context-window settings for one custom provider, in tokens. */
export type ProviderLimits = {
  /** The user's own value; null means Auto. */
  contextWindow: number | null;
  /** The user's own value; null means Auto. */
  maxOutputTokens: number | null;
  detectedContext: number | null;
  detectedOutput: number | null;
  /** "runtime" (what the server runs with) or "model_max". */
  detectedKind: "runtime" | "model_max" | null;
  detectedSource: string | null;
  detectedAt: string | null;
  effectiveContext: number;
  effectiveOutput: number;
  effectiveSource: LimitSource;
  /** The known model the ID matched, such as "Hy-MT". */
  knownModel: string | null;
};

export type LimitDetection = {
  provider: CustomProviderSummary;
  found: boolean;
  message: string;
};

export type AiProviderList = {
  cli: CliProviderStatus[];
  custom: CustomProviderSummary[];
};

export type CustomTestResult = {
  ok: boolean;
  modelCount: number | null;
  message: string;
};

export type TranslationModel = {
  id: string;
  label: string;
  detail: string | null;
  reasoningEfforts: string[] | null;
};

export type TranslationModelList = {
  agent: string;
  source: "live" | "cached" | "catalog";
  models: TranslationModel[];
  message: string;
};

export type TranslationSelection = {
  reasoningEffort: string | null;
  agent: string;
  model: string;
  updatedAt: string;
};

export type AiTranslationStart = {
  jobId: string;
};

export type AiTranslationEvent = {
  jobId: string;
  chapterId: string;
  kind: "started" | "status" | "stream" | "done" | "failed" | "cancelled";
  proposalHtml: string | null;
  /** Running translated text for `stream` events. */
  partialText: string | null;
  message: string;
  /** On `done`: formatting or images the proposal is missing. */
  formattingLoss: FormattingLoss | null;
  /** On `done`: new names this run added to the book's name list. */
  namesAdded: number;
};

/** Section numbers and element names only; never book text. */
/** What a whole-chapter run will send, shown before Generate. */
export type AiRunPlan = {
  translationModel: boolean;
  parts: number;
  sections: number;
  glossaryTerms: number;
  glossaryTermsInChapter: number;
  /** Entries in the book's name list. */
  names: number;
  /** Listed names that appear in this chapter and are sent with it. */
  namesInChapter: number;
  /** The book lists names but this model cannot be given them. */
  namesNotSent: boolean;
  instructionsNotSent: boolean;
  skillsNotSent: boolean;
};

export type FormattingLoss = {
  /** 1-based top-level section numbers (at most 20 listed). */
  sections: number[];
  sectionCount: number;
  totalSections: number;
  /** Element names such as "em" or "a". */
  elements: string[];
};

export type AiHtmlFixStart = {
  jobId: string;
};

export type AiHtmlFixEvent = {
  jobId: string;
  chapterId: string;
  kind: "started" | "status" | "stream" | "done" | "failed" | "cancelled";
  fixedHtml: string | null;
  /** Running translated text for `stream` events. */
  partialText: string | null;
  message: string;
};

/** An on-device translation model (VoxNexus-MT). No paths or secrets. */
export type LocalModelStatus = {
  id: string;
  label: string;
  fileName: string;
  approxBytes: number;
  installed: boolean;
  installedBytes: number | null;
  downloading: boolean;
  languages: number;
  pageUrl: string;
  engineAvailable: boolean;
};

export type LocalModelList = {
  models: LocalModelStatus[];
  engineAvailable: boolean;
  engineVersion: string | null;
};

export type LocalModelDownloadEvent = {
  id: string;
  kind: "progress" | "verifying" | "done" | "failed" | "cancelled";
  received: number;
  total: number | null;
  message: string;
};
