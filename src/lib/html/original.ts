/**
 * Prepares text the user adds as the original of a book: pasted or imported
 * HTML and plain text become the chapter XHTML the book can hold. Anything
 * that has to be left out is reported, never dropped silently.
 */
import {
  documentFragment,
  normalizeRichDocument,
} from "../../features/translator/richText";

/** What was left out. Values are interface messages, translated when shown. */
export type LeftOut =
  | "scripts, styles and forms"
  | "audio, video and embedded pages"
  | "images that are not inside the file"
  | "links to other files";

export type CleanOriginal = { html: string; leftOut: LeftOut[] };

const CODE_TAGS =
  "script,style,link,meta,base,template,noscript,form,input,button,select,textarea,option,optgroup,datalist";
const MEDIA_TAGS =
  "iframe,frame,frameset,object,embed,applet,audio,video,track,canvas,map,area,foreignObject,use,animate,animateMotion,animateTransform,set";
const URL_ATTRIBUTES = ["src", "href", "xlink:href"];
const IMAGE_DATA = /^data:image\/(png|jpeg|gif|webp|avif|bmp);base64,[A-Za-z0-9+/]+=*$/;
const OPEN_LINK = /^(https?:\/\/|mailto:|tel:)/i;
const XHTML =
  'xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xmlns:xlink="http://www.w3.org/1999/xlink"';

/** Characters XML cannot contain, which some exported text files include. */
function withoutControls(text: string): string {
  return Array.from(text)
    .filter((character) => {
      const code = character.codePointAt(0) ?? 0;
      return (
        code === 0x09 ||
        code === 0x0a ||
        code === 0x0d ||
        (code >= 0x20 &&
          code !== 0xfffe &&
          code !== 0xffff &&
          (code & 0xf800) !== 0xd800) ||
        code > 0xffff
      );
    })
    .join("");
}

/** Reads a fragment or a whole page. XHTML first: `<a id="x"/>` is only right there. */
function parseBody(raw: string): HTMLElement {
  const parser = new DOMParser();
  const text = withoutControls(raw).replace(/^\uFEFF/, "");
  const doc = parser.parseFromString(text, "text/html");
  const page = /<(html|body)[\s>]/i.test(text);
  const xml = parser.parseFromString(
    page ? text : `<body ${XHTML}>${text}</body>`,
    "application/xhtml+xml",
  );
  const body = xml.querySelector("parsererror") ? null : xml.querySelector("body");
  if (body && body.namespaceURI === "http://www.w3.org/1999/xhtml")
    doc.body.replaceChildren(
      ...Array.from(body.childNodes, (node) => doc.importNode(node, true)),
    );
  return doc.body;
}

function removeAll(root: HTMLElement, selector: string): boolean {
  const found = Array.from(root.querySelectorAll(selector));
  for (const element of found) element.remove();
  return found.length > 0;
}

function imageData(value: string): string | null {
  const compact = value
    .replace(/\s+/g, "")
    .replace(/^data:image\/jpg;/i, "data:image/jpeg;");
  return IMAGE_DATA.test(compact) ? compact : null;
}

/**
 * A line end inside HTML text is only a space, but the editors keep it as a
 * line break. Preformatted text keeps its lines.
 */
function foldLineEnds(root: HTMLElement) {
  for (const node of Array.from(root.childNodes)) {
    if (node instanceof Element) {
      if (node.localName !== "pre") foldLineEnds(node as HTMLElement);
    } else if (
      node.nodeType === Node.TEXT_NODE &&
      /[\r\n]/.test(node.textContent ?? "")
    ) {
      let text = (node.textContent ?? "").replace(/[\t ]*[\r\n][\t\r\n ]*/g, "\n");
      if (!node.previousSibling) text = text.replace(/^\n/, "");
      if (!node.nextSibling) text = text.replace(/\n$/, "");
      node.textContent = text.replace(/\n/g, " ");
    }
  }
}

function clean(body: HTMLElement): CleanOriginal {
  const leftOut = new Set<LeftOut>();
  foldLineEnds(body);
  if (removeAll(body, CODE_TAGS)) leftOut.add("scripts, styles and forms");
  if (removeAll(body, MEDIA_TAGS)) leftOut.add("audio, video and embedded pages");
  // One plain image instead of screen-size variants.
  for (const picture of Array.from(body.querySelectorAll("picture"))) {
    const image = picture.querySelector("img");
    if (image) picture.replaceWith(image);
    else picture.remove();
  }
  removeAll(body, "source");
  for (const image of Array.from(body.querySelectorAll("img,image"))) {
    let kept = false;
    for (const name of URL_ATTRIBUTES) {
      const value = image.getAttribute(name);
      if (value === null) continue;
      const data = imageData(value);
      if (data) {
        image.setAttribute(name, data);
        kept = true;
      } else image.removeAttribute(name);
    }
    image.removeAttribute("srcset");
    image.removeAttribute("sizes");
    if (!kept) {
      leftOut.add("images that are not inside the file");
      image.remove();
    } else if (image.localName === "img" && !image.hasAttribute("alt"))
      image.setAttribute("alt", "");
  }
  // HTML implies these namespaces; the XHTML in a book has to declare them.
  for (const svg of Array.from(body.querySelectorAll("svg"))) {
    if (!svg.hasAttribute("xmlns"))
      svg.setAttribute("xmlns", "http://www.w3.org/2000/svg");
    if (!svg.hasAttribute("xmlns:xlink"))
      svg.setAttribute("xmlns:xlink", "http://www.w3.org/1999/xlink");
  }
  const ids = new Set(
    Array.from(body.querySelectorAll("[id]"), (element) => element.getAttribute("id")),
  );
  for (const link of Array.from(body.querySelectorAll("a"))) {
    const href = link.getAttribute("href");
    if (href === null || OPEN_LINK.test(href)) continue;
    if (href.startsWith("#")) {
      let target = href.slice(1);
      try {
        target = decodeURIComponent(target);
      } catch {
        // A stray percent sign: compare the link as written.
      }
      if (ids.has(target)) continue;
    }
    leftOut.add("links to other files");
    link.removeAttribute("href");
    // Keep the words, and the anchor itself only if something links to it.
    if (!link.id) link.replaceWith(...Array.from(link.childNodes));
  }
  for (const element of Array.from(body.querySelectorAll("*"))) {
    for (const { name, value } of Array.from(element.attributes)) {
      const lower = name.toLowerCase();
      if (
        lower.startsWith("on") ||
        lower === "srcdoc" ||
        (lower === "style" &&
          /url\s*\(|expression\s*\(|@import|javascript:/i.test(value)) ||
        (["fill", "stroke"].includes(lower) && /url\s*\(/i.test(value))
      )
        element.removeAttribute(name);
    }
  }
  return {
    html: normalizeRichDocument(documentFragment(body.innerHTML)),
    leftOut: Array.from(leftOut),
  };
}

/** The storable form of original HTML. Safe to run on every save. */
export function cleanOriginalHtml(raw: string): CleanOriginal {
  if (!raw.trim()) return { html: "", leftOut: [] };
  return clean(parseBody(raw));
}

/** Old web pages separate paragraphs with `<br><br>`; make them paragraphs. */
function splitAtDoubleBreaks(body: HTMLElement) {
  const blocks =
    "p,h1,h2,h3,h4,h5,h6,ul,ol,blockquote,hr,table,div,section,article,main,header,footer,aside,figure,pre,dl,svg";
  const isBreak = (node: Node | undefined) =>
    node instanceof Element && node.localName === "br";
  const isBlank = (node: Node | undefined) =>
    node?.nodeType === Node.TEXT_NODE && !(node.textContent ?? "").trim();
  for (const parent of [
    body,
    ...Array.from(body.querySelectorAll("div,section,article,main,p")),
  ]) {
    const runs: Node[][] = [[]];
    let split = false;
    const children = Array.from(parent.childNodes);
    for (let index = 0; index < children.length; index += 1) {
      const node = children[index];
      if (node instanceof Element && node.matches(blocks)) {
        runs.push([node], []);
        continue;
      }
      if (isBreak(node)) {
        let end = index;
        let breaks = 1;
        while (isBreak(children[end + 1]) || isBlank(children[end + 1])) {
          end += 1;
          if (isBreak(children[end])) breaks += 1;
        }
        if (breaks > 1) {
          split = true;
          runs.push([]);
          index = end;
          continue;
        }
      }
      runs[runs.length - 1].push(node);
    }
    if (!split) continue;
    const parts = runs
      .filter((run) => run.some((node) => !isBlank(node)))
      .map((run) => {
        if (run.length === 1 && run[0] instanceof Element && run[0].matches(blocks))
          return run[0];
        const paragraph = parent.ownerDocument.createElement("p");
        paragraph.append(...run);
        return paragraph;
      });
    if (parent.localName === "p") {
      const [first] = parts;
      if (first instanceof Element)
        for (const { name, value } of Array.from(parent.attributes))
          first.setAttribute(name, value);
      parent.replaceWith(...parts);
    } else parent.replaceChildren(...parts);
  }
}

/** Imported or pasted HTML, as a fragment or a whole page. */
export function importOriginalHtml(raw: string): CleanOriginal {
  if (!raw.trim()) return { html: "", leftOut: [] };
  const body = parseBody(raw);
  splitAtDoubleBreaks(body);
  return clean(body);
}

function escapeText(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

// Scripts written without spaces between words.
const UNSPACED =
  /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\u3000-\u303f\uff00-\uffef]/u;

function joinLines(lines: string[]): string {
  return lines.reduce((text, line) => {
    const last = Array.from(text).pop() ?? "";
    const first = Array.from(line)[0] ?? "";
    return text + (UNSPACED.test(last) && UNSPACED.test(first) ? "" : " ") + line;
  });
}

/**
 * True when the lines look cut to a fixed width (as in Project Gutenberg
 * files) rather than each being a paragraph: nearly all lines that are
 * followed by another line in the same block reach the same short width.
 */
function isHardWrapped(blocks: string[][]): boolean {
  const inner = blocks.flatMap((block) => block.slice(0, -1)).map((line) => line.trim());
  if (inner.length < 2) return false;
  const lengths = inner.map((line) => Array.from(line).length);
  const longest = Math.max(...lengths);
  const wide = inner.filter((line) => UNSPACED.test(line)).length > inner.length / 2;
  const [least, most, share] = wide ? [15, 60, 0.9] : [45, 120, 0.75];
  if (longest < least || longest > most) return false;
  const full = lengths.filter((length) => length >= longest * share).length;
  return full >= lengths.length * 0.8;
}

/** Plain text to paragraphs: blank lines, line ends or indents separate them. */
export function textToHtml(raw: string): string {
  const text = withoutControls(raw)
    .replace(/^\uFEFF/, "")
    .replace(/\r\n?|\u2028|\u2029/g, "\n");
  const blocks: string[][] = [[]];
  for (const line of text.split("\n")) {
    if (line.trim()) blocks[blocks.length - 1].push(line.trimEnd());
    else if (blocks[blocks.length - 1].length) blocks.push([]);
  }
  const wrapped = isHardWrapped(blocks);
  const paragraphs: string[] = [];
  for (const block of blocks) {
    if (!wrapped) {
      paragraphs.push(...block.map((line) => line.trim()));
      continue;
    }
    let lines: string[] = [];
    for (const line of block) {
      // An indented line starts a paragraph.
      if (lines.length && /^(\t| {2,}|\u3000)/.test(line)) {
        paragraphs.push(joinLines(lines));
        lines = [];
      }
      lines.push(line.trim());
    }
    if (lines.length) paragraphs.push(joinLines(lines));
  }
  return paragraphs.map((paragraph) => `<p>${escapeText(paragraph)}</p>`).join("");
}

function decode(bytes: Uint8Array, encoding: string, fatal: boolean): string | null {
  try {
    return new TextDecoder(encoding, { fatal }).decode(bytes);
  } catch {
    return null;
  }
}

/** Older encodings to try, by the language of the original. */
const LEGACY_ENCODINGS: Record<string, string[]> = {
  zh: ["gb18030", "big5"],
  ja: ["shift_jis", "euc-jp"],
  ko: ["euc-kr"],
  th: ["windows-874"],
  ru: ["windows-1251"],
  uk: ["windows-1251"],
  bg: ["windows-1251"],
};

/**
 * Text of a .txt or .html file: Unicode, then the encoding an HTML file
 * declares, then the older encodings of the book's language.
 */
export function decodeTextFile(bytes: Uint8Array, language: string | null): string {
  if (bytes[0] === 0xff && bytes[1] === 0xfe)
    return decode(bytes, "utf-16le", false) ?? "";
  if (bytes[0] === 0xfe && bytes[1] === 0xff)
    return decode(bytes, "utf-16be", false) ?? "";
  const unicode = decode(bytes, "utf-8", true);
  if (unicode !== null) return unicode;
  const head = decode(bytes.slice(0, 2048), "windows-1252", false) ?? "";
  const declared = /(?:charset|encoding)\s*=\s*["']?\s*([\w-]+)/i.exec(head)?.[1];
  const primary = (language ?? "").toLowerCase().split("-")[0];
  const candidates = [declared, ...(LEGACY_ENCODINGS[primary] ?? [])].filter(
    (name): name is string => !!name && !/^utf-?(8|16)/i.test(name),
  );
  for (const encoding of candidates) {
    const text = decode(bytes, encoding, true);
    if (text !== null) return text;
  }
  return decode(bytes, "windows-1252", false) ?? "";
}

/** Largest text file that can become one chapter. */
export const MAX_TEXT_FILE = 16 * 1024 * 1024;

/** Reads a .txt, .html or .xhtml file as original chapter text. */
export async function readOriginalFile(
  file: File,
  language: string | null,
): Promise<CleanOriginal> {
  const text = decodeTextFile(new Uint8Array(await file.arrayBuffer()), language);
  const isHtml = /\.x?html?$/i.test(file.name) || /html/i.test(file.type);
  return isHtml ? importOriginalHtml(text) : { html: textToHtml(text), leftOut: [] };
}
