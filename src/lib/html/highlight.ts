import hljs from "highlight.js/lib/core";
import css from "highlight.js/lib/languages/css";
import markdown from "highlight.js/lib/languages/markdown";
import xml from "highlight.js/lib/languages/xml";

hljs.registerLanguage("xml", xml);
hljs.registerLanguage("css", css);
hljs.registerLanguage("markdown", markdown);

/** Presentation only: highlight.js escapes source before adding its token spans. */
export function highlightHtml(source: string): string {
  return hljs.highlight(source, { language: "xml", ignoreIllegals: true }).value;
}

/** Presentation only: escaped CSS with highlight.js token spans. */
export function highlightCss(source: string): string {
  return hljs.highlight(source, { language: "css", ignoreIllegals: true }).value;
}

/** Presentation only: escaped Markdown with highlight.js token spans. */
export function highlightMarkdown(source: string): string {
  return hljs.highlight(source, { language: "markdown", ignoreIllegals: true }).value;
}
