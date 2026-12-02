import { expect, test } from "bun:test";
import { Window } from "happy-dom";
import { Editor } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import { CodeHighlight } from "../../src/features/translator/codeHighlight";
import { codeTokens, highlightCode, highlightMarkdown } from "../../src/lib/html/highlight";

const window = new Window();
Object.assign(globalThis, {
  window,
  document: window.document,
  navigator: window.navigator,
  DOMParser: window.DOMParser,
  Node: window.Node,
  Element: window.Element,
  HTMLElement: window.HTMLElement,
  getComputedStyle: window.getComputedStyle.bind(window),
});

function decodedText(highlighted: string) {
  return highlighted
    .replace(/<[^>]*>/g, "")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;/g, "'")
    .replace(/&amp;/g, "&");
}

const typescript = [
  "class BankAccount {",
  "    // private property ကို class အပြင်ကနေ တိုက်ရိုက်ခေါ်သုံးလို့မရပါ",
  "    private balance: number;",
  "",
  "    constructor(initialBalance: number) {",
  '        this.balance = initialBalance; // "<b>" & co',
  "    }",
  "}",
].join("\n");

test("Markdown fences are colored with their own language without changing text", () => {
  const source = `# အခန်း ၁\n\nIntro **bold**\n\n\`\`\`typescript\n${typescript}\n\`\`\`\n\nAfter <script>x</script>\n`;
  const highlighted = highlightMarkdown(source);
  expect(decodedText(highlighted)).toBe(source);
  expect(highlighted).toContain('<span class="hljs-keyword">class</span>');
  expect(highlighted).toContain('<span class="hljs-keyword">private</span>');
  expect(highlighted).toContain("hljs-comment");
  expect(highlighted).toContain('<span class="hljs-section"># အခန်း ၁</span>');
  expect(highlighted).toContain('<span class="hljs-code">```typescript</span>');
  expect(highlighted).not.toContain("<script>");
});

test("unclosed, tilde and unknown-language fences keep every character", () => {
  for (const source of [
    "```java\npublic class Main {}",
    "~~~ python\ndef f():\n    return 1\n~~~",
    "```nosuchlang\n<b>x</b>\n```\n",
    "````\n```\nnested\n````",
    "",
    "\n\n",
  ]) {
    const highlighted = highlightMarkdown(source);
    expect(decodedText(highlighted)).toBe(source);
    expect(highlighted).not.toContain("<b>");
  }
  expect(highlightMarkdown("```java\npublic class Main {}")).toContain(
    '<span class="hljs-keyword">public</span>',
  );
});

test("code tokens map onto exact source ranges, including Myanmar text", () => {
  const tokens = codeTokens(typescript, "ts");
  const text = (className: string) =>
    tokens.filter((t) => t.className === className).map((t) => typescript.slice(t.from, t.to));
  expect(text("hljs-keyword")).toContain("class");
  expect(text("hljs-keyword")).toContain("private");
  expect(text("hljs-comment")[0]).toBe(
    "// private property ကို class အပြင်ကနေ တိုက်ရိုက်ခေါ်သုံးလို့မရပါ",
  );
  expect(text("hljs-comment")[1]).toBe('// "<b>" & co');
  expect(codeTokens("just some words", null)).toEqual([]);
  expect(highlightCode("<b>", "nosuchlang")).toBe("&lt;b&gt;");
});

test("Rich text code blocks get token decorations without changing saved HTML", () => {
  const html = `<pre><code class="language-typescript">${typescript
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")}</code></pre>`;
  const element = window.document.createElement("div");
  window.document.body.appendChild(element as unknown as Node);
  const editor = new Editor({
    element: element as unknown as HTMLElement,
    extensions: [StarterKit, CodeHighlight],
    content: html,
    parseOptions: { preserveWhitespace: "full" },
  });
  const dom = editor.view.dom;
  expect(dom.querySelector("pre .hljs-keyword")?.textContent).toBe("class");
  expect(dom.querySelector("pre .hljs-comment")?.textContent).toContain("တိုက်ရိုက်");
  expect(editor.getHTML()).toBe(html);
  expect(editor.getHTML()).not.toContain("hljs");
  editor.commands.insertContentAt(editor.state.doc.content.size - 1, "\nreturn 1;");
  expect(dom.querySelector("pre .hljs-number")?.textContent).toBe("1");
  expect(editor.getHTML()).not.toContain("hljs");
  editor.destroy();
});
