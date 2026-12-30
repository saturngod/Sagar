import { expect, test } from "bun:test";
import { Window } from "happy-dom";

const window = new Window();
Object.assign(globalThis, {
  window,
  document: window.document,
  DOMParser: window.DOMParser,
  Node: window.Node,
  Element: window.Element,
  HTMLElement: window.HTMLElement,
});
const { cleanOriginalHtml, decodeTextFile, importOriginalHtml, readOriginalFile, textToHtml } =
  await import("../../src/lib/html/original");

const PNG =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

test("plain text becomes paragraphs", () => {
  expect(textToHtml("One.\r\n\r\nTwo <b> & three.\n")).toBe(
    "<p>One.</p><p>Two &lt;b&gt; &amp; three.</p>",
  );
  // Web-novel files: every line is a paragraph, blank lines or not.
  expect(textToHtml("“Go.”\n“No, I will not go there with you.”\nHe left.")).toBe(
    "<p>“Go.”</p><p>“No, I will not go there with you.”</p><p>He left.</p>",
  );
  expect(textToHtml(" \n\n")).toBe("");
});

test("lines cut to a fixed width are joined", () => {
  const wrapped = [
    "It is a truth universally acknowledged, that a single man in possession",
    "of a good fortune, must be in want of a wife. However little known the",
    "feelings or views of such a man may be on his first entering a place,",
    "this truth is so well fixed.",
    "",
    "“My dear Mr. Bennet,” said his lady to him one day, “have you heard that",
    "Netherfield Park is let at last?”",
  ].join("\n");
  const html = textToHtml(wrapped);
  expect(html.match(/<p>/g)?.length).toBe(2);
  expect(html).toContain("in possession of a good fortune");
  const chinese = [
    "天地玄黄宇宙洪荒日月盈昃辰宿列张寒来暑往",
    "秋收冬藏闰余成岁律吕调阳云腾致雨露结为霜",
    "金生丽水玉出昆冈剑号巨阙珠称夜光果珍李柰",
    "菜重芥姜。",
  ].join("\n");
  expect(textToHtml(chinese)).toContain("寒来暑往秋收冬藏");
});

test("HTML keeps formatting and reports what a book cannot use", () => {
  const { html, leftOut } = cleanOriginalHtml(
    `<h1 onclick="x()">One</h1><p>Some <em>text</em><br>next</p><script>bad()</script>` +
      `<p><img src="https://example.com/a.png" alt="a"/>words <img src="${PNG}"/></p>` +
      `<p><a href="ch2.html">next chapter</a> <a href="https://example.com">site</a>` +
      ` <a href="#n1">1</a></p><p id="n1">note</p>`,
  );
  expect(html).toContain("<h1>One</h1>");
  expect(html).toContain("<em>text</em><br/>next");
  expect(html).toContain(`src="${PNG}"`);
  expect(html).toContain("next chapter");
  expect(html).toContain('href="https://example.com"');
  expect(html).toContain('href="#n1"');
  expect(html).not.toMatch(/script|onclick|a\.png|ch2\.html/);
  expect(leftOut).toEqual([
    "scripts, styles and forms",
    "images that are not inside the file",
    "links to other files",
  ]);
  expect(cleanOriginalHtml(html)).toEqual({ html, leftOut: [] });
});

test("line ends in HTML source are not line breaks", () => {
  expect(
    cleanOriginalHtml(
      "<h1>One</h1>\n\n<div>\n  <p>\n    Long\n    line <b>of</b>\n text</p>\n</div>\n<ul>\n<li>a</li>\n</ul><pre>x\n y</pre>",
    ).html,
  ).toBe(
    "<h1>One</h1><div><p>Long line <b>of</b> text</p></div><ul><li><p>a</p></li></ul><pre>x\n y</pre>",
  );
});

test("drawings declare the namespaces a book needs", () => {
  const raw = `<p>a</p><svg viewBox="0 0 1 1"><image xlink:href="${PNG}"/></svg>`;
  const { html, leftOut } = cleanOriginalHtml(raw);
  expect(leftOut).toEqual([]);
  expect(html).toContain('xmlns="http://www.w3.org/2000/svg"');
  expect(html).toContain('xmlns:xlink="http://www.w3.org/1999/xlink"');
  expect(cleanOriginalHtml(html).html).toBe(html);
});

test("imported pages split paragraphs written with double line breaks", () => {
  const { html } = importOriginalHtml(
    "<html><head><title>T</title></head><body>First<br><br>Second <b>bold</b><br>same<br/><br/>Third</body></html>",
  );
  expect(html).toBe("<p>First</p><p>Second <b>bold</b><br/>same</p><p>Third</p>");
});

test("text files decode from Unicode and older encodings", async () => {
  expect(decodeTextFile(new TextEncoder().encode("မြန်မာ"), "my")).toBe("မြန်မာ");
  expect(decodeTextFile(new Uint8Array([0xff, 0xfe, 0x41, 0]), "en")).toBe("A");
  // “你好” in GB18030, “café” in Windows-1252.
  expect(decodeTextFile(new Uint8Array([0xc4, 0xe3, 0xba, 0xc3]), "zh-CN")).toBe("你好");
  expect(decodeTextFile(new Uint8Array([0x63, 0x61, 0x66, 0xe9]), "en")).toBe("café");
  const page = new File(["<p>Hi</p>"], "a.html", { type: "text/html" });
  expect((await readOriginalFile(page, "en")).html).toBe("<p>Hi</p>");
  const text = new File(["<p>Hi</p>"], "a.txt", { type: "text/plain" });
  expect((await readOriginalFile(text, "en")).html).toBe("<p>&lt;p&gt;Hi&lt;/p&gt;</p>");
});
