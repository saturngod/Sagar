import type { KnownModel, PromptStyle, ProviderLimits } from "../../types/ai";

type Translate = (message: string) => string;

/** Presets offered for the context window field, in tokens. */
export const CONTEXT_PRESETS = [4096, 8192, 16384, 32768, 131072] as const;

export function formatTokens(value: number): string {
  return new Intl.NumberFormat().format(value);
}

/**
 * Reads a token field. Blank means Auto (null). Returns undefined when the
 * text is not a whole number, so the form can show a field error.
 */
export function parseTokens(text: string): number | null | undefined {
  const trimmed = text.trim().replace(/[,\s]/g, "");
  if (trimmed === "") return null;
  if (!/^\d+$/.test(trimmed)) return undefined;
  const value = Number(trimmed);
  return Number.isSafeInteger(value) ? value : undefined;
}

function sourceLabel(source: string | null, t: Translate): string {
  switch (source) {
    case "llama_cpp":
      return t("llama.cpp server");
    case "lm_studio":
      return "LM Studio";
    case "ollama":
      return "Ollama";
    case "vllm":
      return t("vLLM server");
    case "openrouter":
      return "OpenRouter";
    case "gemini":
      return "Gemini API";
    case "catalog":
      return t("known model list");
    default:
      return t("the server");
  }
}

/** One line for the provider details, e.g. "8,192 tokens · detected from llama.cpp server". */
export function describeContext(limits: ProviderLimits, t: Translate): string {
  const tokens = t("{tokens} tokens").replace(
    "{tokens}",
    formatTokens(limits.effectiveContext),
  );
  switch (limits.effectiveSource) {
    case "user":
      return `${tokens} · ${t("set by you")}`;
    case "detected":
      return `${tokens} · ${t("detected from {source}").replace(
        "{source}",
        sourceLabel(limits.detectedSource, t),
      )}`;
    case "catalog": {
      const known = t("known limit for {model}").replace(
        "{model}",
        limits.knownModel ?? t("this model"),
      );
      const reported =
        limits.detectedContext !== null &&
        limits.detectedContext > limits.effectiveContext
          ? ` ${t("(server reports {tokens})").replace(
              "{tokens}",
              formatTokens(limits.detectedContext),
            )}`
          : "";
      return `${tokens} · ${known}${reported}`;
    }
    case "model_max":
      return `${tokens} · ${t(
        "model maximum is {tokens}; the server may use less",
      ).replace(
        "{tokens}",
        formatTokens(limits.detectedContext ?? limits.effectiveContext),
      )}`;
    default:
      return `${tokens} · ${t("safe default; not detected")}`;
  }
}

export function describeOutput(limits: ProviderLimits, t: Translate): string {
  const tokens = t("{tokens} tokens").replace(
    "{tokens}",
    formatTokens(limits.effectiveOutput),
  );
  if (limits.maxOutputTokens !== null) return `${tokens} · ${t("set by you")}`;
  if (limits.knownModel !== null)
    return `${tokens} · ${t("known limit for {model}").replace("{model}", limits.knownModel)}`;
  if (limits.detectedOutput !== null) return `${tokens} · ${t("detected")}`;
  return `${tokens} · ${t("Auto")}`;
}

/**
 * A warning when the user's own window is larger than what the server says
 * it runs with: requests that size would fail or be cut off.
 */
export function contextWarning(limits: ProviderLimits, t: Translate): string | null {
  if (
    limits.contextWindow === null ||
    limits.detectedKind !== "runtime" ||
    limits.detectedContext === null ||
    limits.contextWindow <= limits.detectedContext
  ) {
    return null;
  }
  return t(
    "The server reports {detected} tokens, less than your {chosen}. Larger requests will fail or be cut off.",
  )
    .replace("{detected}", formatTokens(limits.detectedContext))
    .replace("{chosen}", formatTokens(limits.contextWindow));
}

/** The known model a model ID names, matched like Sagar's Rust side. */
export function matchKnownModel(models: KnownModel[], model: string): KnownModel | null {
  const id = model.toLowerCase();
  return (
    models.find((known) => known.patterns.some((pattern) => id.includes(pattern))) ?? null
  );
}

export function promptStyleLabel(style: PromptStyle, t: Translate): string {
  return style === "translation_model" ? t("Translation model") : t("General AI model");
}

export function promptStyleHint(style: PromptStyle, t: Translate): string {
  return style === "translation_model"
    ? t(
        "A short prompt for models trained only to translate, such as Hy-MT. Glossary terms are applied; other book instructions and skills are not sent.",
      )
    : t(
        "Full instructions with book settings and skills, for chat models such as GPT, Claude, Gemini or Qwen.",
      );
}
