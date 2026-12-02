import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import c from "highlight.js/lib/languages/c";
import cpp from "highlight.js/lib/languages/cpp";
import csharp from "highlight.js/lib/languages/csharp";
import css from "highlight.js/lib/languages/css";
import dart from "highlight.js/lib/languages/dart";
import go from "highlight.js/lib/languages/go";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import kotlin from "highlight.js/lib/languages/kotlin";
import markdown from "highlight.js/lib/languages/markdown";
import objectivec from "highlight.js/lib/languages/objectivec";
import php from "highlight.js/lib/languages/php";
import plaintext from "highlight.js/lib/languages/plaintext";
import python from "highlight.js/lib/languages/python";
import ruby from "highlight.js/lib/languages/ruby";
import rust from "highlight.js/lib/languages/rust";
import scala from "highlight.js/lib/languages/scala";
import shell from "highlight.js/lib/languages/shell";
import sql from "highlight.js/lib/languages/sql";
import swift from "highlight.js/lib/languages/swift";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";
import yaml from "highlight.js/lib/languages/yaml";

hljs.registerLanguage("xml", xml);
hljs.registerLanguage("css", css);
hljs.registerLanguage("markdown", markdown);
/** Languages a programming book's code blocks are likely to use. */
const CODE_LANGUAGES = {
  bash,
  c,
  cpp,
  csharp,
  dart,
  go,
  java,
  javascript,
  json,
  kotlin,
  objectivec,
  php,
  plaintext,
  python,
  ruby,
  rust,
  scala,
  shell,
  sql,
  swift,
  typescript,
  yaml,
};
for (const [name, language] of Object.entries(CODE_LANGUAGES)) {
  hljs.registerLanguage(name, language);
}
/** Unlabelled blocks are guessed only among these, and only when confident. */
const AUTO_LANGUAGES = Object.keys(CODE_LANGUAGES)
  .filter((name) => name !== "plaintext")
  .concat("xml", "css");
const AUTO_MIN_RELEVANCE = 5;

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#x27;");
}

/** Presentation only: highlight.js escapes source before adding its token spans. */
export function highlightHtml(source: string): string {
  return hljs.highlight(source, { language: "xml", ignoreIllegals: true }).value;
}

/** Presentation only: escaped CSS with highlight.js token spans. */
export function highlightCss(source: string): string {
  return hljs.highlight(source, { language: "css", ignoreIllegals: true }).value;
}

/**
 * Presentation only: escaped code with highlight.js token spans. A known
 * fence/class language is used directly; otherwise the language is guessed
 * and the code stays plain unless the guess is confident.
 */
export function highlightCode(source: string, language?: string | null): string {
  const name = language?.trim().toLowerCase();
  if (name && hljs.getLanguage(name)) {
    return hljs.highlight(source, { language: name, ignoreIllegals: true }).value;
  }
  if (name || source.trim() === "") return escapeHtml(source);
  const guess = hljs.highlightAuto(source, AUTO_LANGUAGES);
  return guess.relevance >= AUTO_MIN_RELEVANCE ? guess.value : escapeHtml(source);
}

const FENCE_OPEN = /^( {0,3})(`{3,}|~{3,})[ \t]*([^`\s]*)[^\n]*$/;

/**
 * Presentation only: escaped Markdown with highlight.js token spans. Fenced
 * code blocks are colored with their own language instead of one flat color.
 */
export function highlightMarkdown(source: string): string {
  const lines = source.split("\n");
  let output = "";
  let prose: string[] = [];
  const flushProse = () => {
    if (prose.length === 0) return;
    output += hljs.highlight(prose.join("\n"), {
      language: "markdown",
      ignoreIllegals: true,
    }).value;
    prose = [];
  };
  // Every line but the last is followed by a newline in the source.
  const newline = (index: number) => (index < lines.length - 1 ? "\n" : "");
  let index = 0;
  while (index < lines.length) {
    const open = FENCE_OPEN.exec(lines[index]);
    if (!open) {
      prose.push(lines[index]);
      index += 1;
      continue;
    }
    if (prose.length > 0) {
      flushProse();
      output += "\n";
    }
    const [, , fence, language] = open;
    const isClose = (line: string) =>
      new RegExp(`^ {0,3}${fence[0]}{${fence.length},}[ \\t]*$`).test(line);
    let end = index + 1;
    while (end < lines.length && !isClose(lines[end])) end += 1;
    output += `<span class="hljs-code">${escapeHtml(lines[index])}</span>${newline(index)}`;
    const body = lines.slice(index + 1, end);
    if (body.length > 0) {
      output += highlightCode(body.join("\n"), language || null);
      output += newline(end - 1);
    }
    if (end < lines.length) {
      output += `<span class="hljs-code">${escapeHtml(lines[end])}</span>${newline(end)}`;
    }
    index = end + 1;
  }
  flushProse();
  return output;
}

export type HighlightToken = { from: number; to: number; className: string };

const ENTITIES: Record<string, string> = {
  amp: "&",
  lt: "<",
  gt: ">",
  quot: '"',
  "#x27": "'",
  "#39": "'",
};

/**
 * Text ranges and their token classes for `source`, for editors that style
 * text in place (decorations) instead of rendering highlighted markup.
 * Offsets are UTF-16 indices into the unescaped source.
 */
export function codeTokens(source: string, language?: string | null): HighlightToken[] {
  const html = highlightCode(source, language);
  const tokens: HighlightToken[] = [];
  const stack: { start: number; className: string }[] = [];
  let offset = 0;
  let index = 0;
  while (index < html.length) {
    const char = html[index];
    if (char === "<") {
      const end = html.indexOf(">", index);
      if (end < 0) break;
      const tag = html.slice(index + 1, end);
      if (tag.startsWith("/")) {
        const open = stack.pop();
        if (open && offset > open.start && open.className) {
          tokens.push({ from: open.start, to: offset, className: open.className });
        }
      } else {
        const match = /class="([^"]*)"/.exec(tag);
        stack.push({ start: offset, className: match ? match[1] : "" });
      }
      index = end + 1;
    } else if (char === "&") {
      const end = html.indexOf(";", index);
      const entity = end < 0 ? undefined : ENTITIES[html.slice(index + 1, end)];
      offset += 1;
      index = entity !== undefined ? end + 1 : index + 1;
    } else {
      offset += 1;
      index += 1;
    }
  }
  return tokens;
}
