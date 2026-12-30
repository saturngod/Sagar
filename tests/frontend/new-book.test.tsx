import { afterEach, expect, mock, test } from "bun:test";
import { Window } from "happy-dom";
import { act, createElement } from "react";
import type { Root } from "react-dom/client";
import type { ChapterContent } from "../../src/types/chapter";
import type { ProjectSummary } from "../../src/types/project";

const window = new Window();
Object.assign(globalThis, {
  window,
  document: window.document,
  navigator: window.navigator,
  localStorage: window.localStorage,
  DOMParser: window.DOMParser,
  Node: window.Node,
  Element: window.Element,
  HTMLElement: window.HTMLElement,
  IS_REACT_ACT_ENVIRONMENT: true,
});

const calls: { command: string; args: Record<string, unknown> }[] = [];
const realCore = await import("@tauri-apps/api/core");
mock.module("@tauri-apps/api/core", () => ({
  ...realCore,
  invoke: async (command: string, args: Record<string, unknown> = {}) => {
    calls.push({ command, args });
    if (command === "create_book") return { project: { id: "p" }, chapters: [], warnings: [] };
    if (command === "save_chapter_source" || command === "save_chapter_document")
      return {
        blockId: "",
        revision: (args.expectedRevision as number) + 1,
        status: "draft",
        savedAt: "",
        chapterStatus: "in_progress",
      };
    if (command === "sharing_request")
      return [
        { id: 11, spine_position: 0 },
        { id: 12, spine_position: 1 },
      ];
    throw new Error(command);
  },
}));
// React decides how to listen for typing when it loads, so load it after `window`.
const { createRoot } = await import("react-dom/client");
const { NewBookMenu } = await import("../../src/features/library/NewBookMenu");
const { NewBookDialog } = await import("../../src/features/library/NewBookDialog");
const { useChapterEditor } = await import("../../src/features/translator/useChapterEditor");
const { pinnedLink } = await import("../../src/lib/sagarnet/link");

let root: Root | null = null;
async function render(element: React.ReactElement) {
  const container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () => root?.render(element));
  return container;
}
afterEach(async () => {
  await act(async () => root?.unmount());
  document.body.innerHTML = "";
  calls.length = 0;
});

test("New book offers an own book and a book to translate", async () => {
  const chosen: string[] = [];
  const container = await render(
    createElement(NewBookMenu, { disabled: false, onChoose: (kind) => chosen.push(kind) }),
  );
  const trigger = container.querySelector<HTMLButtonElement>('[aria-haspopup="menu"]')!;
  await act(async () => trigger.click());
  const items = Array.from(
    container.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'),
  );
  expect(items.map((item) => item.querySelector("strong")?.textContent)).toEqual([
    "Own book",
    "To Translate Book",
  ]);
  expect(document.activeElement).toBe(items[0]);
  await act(async () => {
    items[0].dispatchEvent(
      new window.KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }) as never,
    );
  });
  expect(document.activeElement).toBe(items[1]);
  await act(async () => items[1].click());
  expect(chosen).toEqual(["translate"]);
  expect(container.querySelector('[role="menu"]')).toBeNull();
  expect(document.activeElement).toBe(trigger);
});

for (const [kind, source, target] of [
  ["translate", "en", "my"],
  ["own", null, "en"],
] as const)
  test(`creating a book (${kind}) sends its languages`, async () => {
    const container = await render(
      createElement(NewBookDialog, { kind, onClose: () => {}, onCreated: () => {} }),
    );
    expect(!!container.querySelector("#new-book-source-language")).toBe(
      kind === "translate",
    );
    const title = container.querySelector<HTMLInputElement>("#new-book-title")!;
    await act(async () => {
      // Bypass React's value tracker so the change is seen as user input.
      let proto: object | null = Object.getPrototypeOf(title);
      let setter: ((value: string) => void) | undefined;
      while (proto && !setter) {
        setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
        proto = Object.getPrototypeOf(proto);
      }
      setter?.call(title, "The Lake");
      title.dispatchEvent(new window.Event("input", { bubbles: true }) as never);
      title.dispatchEvent(new window.Event("change", { bubbles: true }) as never);
    });
    await act(async () => {
      container
        .querySelector("form")
        ?.dispatchEvent(
          new window.Event("submit", { bubbles: true, cancelable: true }) as never,
        );
    });
    const input = calls.find((call) => call.command === "create_book")?.args.input;
    expect(input).toMatchObject({
      title: "The Lake",
      language: target,
      sourceLanguage: source,
    });
  });

test("the original saves separately, cleaned, and survives a refreshed translation", async () => {
  const document_ = { html: null, status: "pending", revision: 0, authored: false } as const;
  const content = {
    chapterId: "a",
    document: document_,
    source: { ...document_, html: "<p>Old</p>", revision: 3 },
  } as unknown as ChapterContent;
  let editor!: ReturnType<typeof useChapterEditor>;
  function Harness({ content }: { content: ChapterContent }) {
    editor = useChapterEditor(content, "source");
    return null;
  }
  await render(createElement(Harness, { content }));
  expect(editor.draft?.html).toBe("<p>Old</p>");
  await act(async () => editor.setHtml("<p>New<br>line</p><script>x()</script>"));
  // A background translation reloads the chapter before autosave runs.
  await act(async () =>
    root?.render(createElement(Harness, { content: { ...content } })),
  );
  expect(editor.draft?.html).toContain("New");
  await act(async () => {
    expect(await editor.flushAll()).toBe(true);
  });
  expect(calls).toEqual([
    {
      command: "save_chapter_source",
      args: { chapterId: "a", html: "<p>New<br/>line</p>", expectedRevision: 3 },
    },
  ]);
  expect(editor.leftOut).toEqual(["scripts, styles and forms"]);
  expect(editor.draft).toMatchObject({ dirty: false, revision: 4 });
});

test("SagarNet links follow chapters, not positions, when chapters can move", async () => {
  const link = { book: 1, edition: 2, exact: true, chapters: {} };
  const project = { id: "p", kind: "custom_translation" } as ProjectSummary;
  const local = [
    { id: "a", spineIndex: 0 },
    { id: "b", spineIndex: 1 },
  ];
  expect(await pinnedLink(project, local, link)).toEqual({
    book: 1,
    edition: 2,
    exact: false,
    chapters: { a: 11, b: 12 },
  });
  expect(await pinnedLink({ ...project, kind: "translation" }, local, link)).toBe(link);
});
