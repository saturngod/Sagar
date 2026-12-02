import { expect, test } from "bun:test";
import { Window } from "happy-dom";
import { highlightMarkdown } from "../../src/lib/html/highlight";
import { htmlToMarkdown, markdownLosses, markdownToHtml } from "../../src/lib/markdown";

const window = new Window();
Object.assign(globalThis, { DOMParser: window.DOMParser });

test("chapter HTML becomes Markdown and back without changing structure", () => {
  const html =
    "<h1>အခန်း ၁</h1><p>မင်္ဂလာပါ <strong>bold</strong> and <em>soft</em> <a href=\"#n1\">note</a>.</p>" +
    "<ul><li><p>one</p></li><li><p>two</p></li></ul><blockquote><p>quoted</p></blockquote>";
  const markdown = htmlToMarkdown(html);
  expect(markdown).toContain("# အခန်း ၁");
  expect(markdown).toContain("**bold**");
  expect(markdown).toContain("*soft*");
  expect(markdown).toContain("[note](#n1)");
  expect(markdown).toContain("- one");
  expect(markdown).toContain("> quoted");
  const back = markdownToHtml(markdown);
  expect(back).toContain("<h1>အခန်း ၁</h1>");
  expect(back).toContain("<strong>bold</strong>");
  expect(back).toContain('<a href="#n1">note</a>');
  expect(back).toContain("<blockquote>");
  expect(markdownLosses(html)).toEqual([]);
});

test("Markdown tables and strikethrough use GitHub syntax", () => {
  const html = markdownToHtml("| A | B |\n|---|---|\n| 1 | 2 |\n\n~~gone~~");
  expect(html).toContain("<table>");
  expect(html).toContain("<del>gone</del>");
  expect(htmlToMarkdown(html)).toContain("| A | B |");
});

test("empty content stays empty", () => {
  expect(htmlToMarkdown("  ")).toBe("");
  expect(markdownToHtml("\n")).toBe("");
});

test("reports markup Markdown cannot keep", () => {
  const losses = markdownLosses(
    '<p class="x" id="a">Hi <u>under</u> <span style="color:red">red</span></p><table><tr><td colspan="2">c</td></tr></table>',
  );
  expect(losses).toEqual(
    expect.arrayContaining([
      "classes",
      "anchors (id)",
      "underline",
      "styled text",
      "inline styles",
      "merged table cells",
    ]),
  );
  expect(markdownLosses('<table><tr><td colspan="1" rowspan="1">c</td></tr></table>')).toEqual([]);
});

test("lists are tight with nested items indented under their text", () => {
  const markdown = htmlToMarkdown(
    "<ol><li><p>a</p></li><li><p>b</p><ul><li><p>c</p></li></ul></li></ol><p>after</p>",
  );
  expect(markdown).toBe("1. a\n2. b\n   - c\n\nafter\n");
  expect(markdownToHtml(markdown)).toContain("<li>b<ul>\n<li>c</li>");
});

test("Markdown highlighting marks syntax and escapes chapter text", () => {
  const highlighted = highlightMarkdown("# အခန်း ၁\n\n**bold** <script>x</script>\n- item\n");
  expect(highlighted).toContain('<span class="hljs-section"># အခန်း ၁</span>');
  expect(highlighted).toContain('<span class="hljs-strong">**bold**</span>');
  expect(highlighted).toContain('<span class="hljs-bullet">-</span>');
  expect(highlighted).not.toContain("<script>");
});

test("Markdown becomes well-formed XHTML for saving", () => {
  const html = markdownToHtml(
    '# အခန်း ၁\n\n![121-building](../images/121-building.png)\n\nA & B<br>\n\n---\n\n```ts\nif (a > 0 && b < 1) console.log(\'x\');\n```\n',
  );
  expect(html).toContain('<img src="../images/121-building.png" alt="121-building"/>');
  expect(html).toContain("<br/>");
  expect(html).toContain("<hr/>");
  expect(html).toContain("A &amp; B");
  expect(html).toContain("a &gt; 0 &amp;&amp; b &lt; 1");
  const parsed = new window.DOMParser().parseFromString(
    `<w xmlns="http://www.w3.org/1999/xhtml">${html}</w>`,
    "application/xml",
  );
  expect(parsed.querySelector("parsererror")).toBeNull();
});
