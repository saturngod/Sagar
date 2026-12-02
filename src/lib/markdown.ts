import { marked } from "marked";
import TurndownService from "turndown";
import { gfm } from "turndown-plugin-gfm";

/**
 * Chapter HTML ⇄ Markdown for the Markdown editor view. HTML stays the saved
 * format; Markdown is an editing view of it. Converting HTML to Markdown can
 * lose markup Markdown has no syntax for, so callers check
 * {@link markdownLosses} before letting a Markdown edit replace the chapter.
 */

const turndown = new TurndownService({
  headingStyle: "atx",
  hr: "---",
  bulletListMarker: "-",
  codeBlockStyle: "fenced",
  emDelimiter: "*",
  strongDelimiter: "**",
});
turndown.use(gfm);
// Compact list markers ("- item", "1. item") with continuation lines
// indented under the text, instead of Turndown's default "-   item".
turndown.addRule("listItem", {
  filter: "li",
  replacement(content, node) {
    const parent = node.parentNode as Element | null;
    let marker = "- ";
    if (parent?.nodeName === "OL") {
      const start = Number(parent.getAttribute("start") ?? "1") || 1;
      marker = `${start + Array.prototype.indexOf.call(parent.children, node)}. `;
    }
    const body = content
      .replace(/^\n+/, "")
      .replace(/\n+$/, "\n")
      .replace(/\n(?!$)/g, `\n${" ".repeat(marker.length)}`);
    return marker + body + (node.nextSibling && !body.endsWith("\n") ? "\n" : "");
  },
});

export function htmlToMarkdown(html: string): string {
  if (html.trim() === "") return "";
  const document = new DOMParser().parseFromString(html, "text/html");
  // The rich editor wraps every list item in <p>; one paragraph (optionally
  // followed by nested lists) is a tight item, so unwrap it rather than
  // emit a loose list.
  for (const item of document.body.querySelectorAll("li")) {
    const children = Array.from(item.childNodes).filter(
      (child) => child.nodeType !== 3 || (child.textContent ?? "").trim() !== "",
    );
    const [first, ...rest] = children as Element[];
    const restAreLists = rest.every(
      (child) =>
        child.nodeType === 1 && (child.localName === "ul" || child.localName === "ol"),
    );
    if (first?.nodeType === 1 && first.localName === "p" && restAreLists) {
      first.replaceWith(...Array.from(first.childNodes));
    }
  }
  const markdown = turndown.turndown(document.body.innerHTML);
  // Whitespace-only lines (not hard-break trailing spaces) are noise.
  return `${markdown.replace(/^[ \t]+$/gm, "").trim()}\n`;
}

export function markdownToHtml(markdown: string): string {
  if (markdown.trim() === "") return "";
  const html = marked.parse(markdown, {
    async: false,
    gfm: true,
    breaks: false,
  }) as string;
  // marked emits HTML (`<img …>`, `<br>`, `<hr>`, named entities), but the
  // chapter is saved as XHTML, so re-serialize it as well-formed XML.
  const document = new DOMParser().parseFromString(html, "text/html");
  return Array.from(document.body.childNodes).map(toXhtml).join("").trim();
}

const VOID_ELEMENTS = new Set([
  "area",
  "base",
  "br",
  "col",
  "embed",
  "hr",
  "img",
  "input",
  "link",
  "meta",
  "source",
  "track",
  "wbr",
]);

function escapeText(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function escapeAttribute(value: string): string {
  return escapeText(value).replace(/"/g, "&quot;");
}

function toXhtml(node: Node): string {
  if (node.nodeType === 3) return escapeText(node.textContent ?? "");
  if (node.nodeType === 8) {
    const text = node.textContent ?? "";
    return text.includes("--") || text.endsWith("-") ? "" : `<!--${text}-->`;
  }
  if (node.nodeType !== 1) return "";
  const element = node as Element;
  const tag = element.localName;
  const attributes = Array.from(element.attributes)
    .filter((attribute) => /^[A-Za-z_][\w.:-]*$/.test(attribute.name))
    .map((attribute) => ` ${attribute.name}="${escapeAttribute(attribute.value)}"`)
    .join("");
  if (VOID_ELEMENTS.has(tag)) return `<${tag}${attributes}/>`;
  const children = Array.from(element.childNodes).map(toXhtml).join("");
  return `<${tag}${attributes}>${children}</${tag}>`;
}

/** Elements Markdown (with GitHub tables and strikethrough) can express. */
const MARKDOWN_ELEMENTS = new Set([
  "p",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "strong",
  "b",
  "em",
  "i",
  "code",
  "pre",
  "blockquote",
  "ul",
  "ol",
  "li",
  "a",
  "img",
  "br",
  "hr",
  "del",
  "s",
  "strike",
  "table",
  "thead",
  "tbody",
  "tr",
  "th",
  "td",
]);

const KEPT_ATTRIBUTES: Record<string, Set<string>> = {
  a: new Set(["href", "title"]),
  img: new Set(["src", "alt", "title"]),
  ol: new Set(["start"]),
};

/** Readable names for markup Markdown cannot keep. */
const NAMES: Record<string, string> = {
  u: "underline",
  mark: "highlight",
  sup: "superscript",
  sub: "subscript",
  span: "styled text",
  div: "sections",
  section: "sections",
  aside: "notes",
  figure: "figures",
  figcaption: "figure captions",
  ruby: "ruby annotations",
  rt: "ruby annotations",
  colgroup: "table column widths",
  col: "table column widths",
};

/**
 * Lists markup in `html` that Markdown cannot represent (for example
 * underline, classes, ids, inline styles or merged table cells). An empty
 * list means a Markdown edit keeps everything.
 */
export function markdownLosses(html: string): string[] {
  if (html.trim() === "") return [];
  const document = new DOMParser().parseFromString(html, "text/html");
  const losses = new Set<string>();
  for (const element of document.body.querySelectorAll("*")) {
    const tag = element.localName;
    if (!MARKDOWN_ELEMENTS.has(tag)) losses.add(NAMES[tag] ?? `<${tag}>`);
    for (const attribute of Array.from(element.attributes)) {
      const name = attribute.name;
      if (KEPT_ATTRIBUTES[tag]?.has(name)) continue;
      // Editor defaults that carry no information.
      if ((name === "colspan" || name === "rowspan") && attribute.value === "1") continue;
      if (name === "class" && tag === "code" && attribute.value.startsWith("language-"))
        continue;
      losses.add(
        name === "style"
          ? "inline styles"
          : name === "id"
            ? "anchors (id)"
            : name === "class"
              ? "classes"
              : name === "colspan" || name === "rowspan"
                ? "merged table cells"
                : `${name} attributes`,
      );
    }
  }
  return Array.from(losses);
}
