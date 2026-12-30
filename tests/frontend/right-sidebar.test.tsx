import { expect, mock, test } from "bun:test";
import { Window } from "happy-dom";
import { act, createElement } from "react";

let resources = [
  { href: "OEBPS/images/cover.png", name: "cover.png", mediaType: "image/png", size: 52000, origin: "added" },
  { href: "OEBPS/art/map.jpg", name: "map.jpg", mediaType: "image/jpeg", size: null, origin: "book" },
];
let nameLoads = 0;
let bookNames = [{ id: "n1", source: "Aung Aung", kind: "person", label: "male", translation: "အောင်အောင်", origin: "ai" }];
let aiEvent: ((event: { payload: { kind: string } }) => void) | null = null;
mock.module("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string, scheme: string) => `${scheme}://${path}`,
  invoke: async (command: string, args?: Record<string, unknown>) => {
    if (command === "list_book_resources") return resources.map((item) => ({ ...item }));
    if (command === "add_book_resources") {
      expect(args?.paths).toEqual(["/tmp/New Photo.png"]);
      return [{ href: "OEBPS/images/new-photo.png", name: "new-photo.png", mediaType: "image/png", size: 2048, origin: "added" }];
    }
    if (command === "list_book_names") {
      nameLoads += 1;
      return { collect: true, names: bookNames.map((item) => ({ ...item })) };
    }
    if (command === "list_ai_providers") return { cli: [], custom: [] };
    if (command === "get_translation_selection") return null;
    if (command === "list_chat_messages") return [];
    if (command === "delete_book_resource")
      throw { code: "resource_in_use", message: "“cover.png” is used in Chapter 1." };
    throw new Error(`Unexpected command: ${command}`);
  },
}));
mock.module("@tauri-apps/api/event", () => ({ listen: async (_name: string, handler: typeof aiEvent) => { aiEvent = handler; return () => {}; } }));
let dragHandler: ((event: { payload: Record<string, unknown> }) => void) | null = null;
mock.module("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: typeof dragHandler) => {
      dragHandler = handler;
      return () => { if (dragHandler === handler) dragHandler = null; };
    },
  }),
}));
mock.module("@tauri-apps/plugin-dialog", () => ({
  open: async () => ["/tmp/New Photo.png"],
  save: async () => null,
}));

const window = new Window();
Object.assign(globalThis, {
  window, document: window.document, navigator: window.navigator,
  HTMLElement: window.HTMLElement, HTMLButtonElement: window.HTMLButtonElement,
  Node: window.Node, Element: window.Element, IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import("react-dom/client");
const { RightSidebar } = await import("../../src/features/workspace/RightSidebar");

const chatBridge = { getDraft: () => "", applyDraft: () => null };
const flush = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 10)); });

test("Resources lists, adds and inserts images; Chat asks for a model first", async () => {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const inserted: [string, string][] = [];
  let tab: "resources" | "names" | "chat" = "resources";
  const render = () => root.render(createElement(RightSidebar, {
    projectId: "p1", chapterId: "c1", chapterHref: "OEBPS/text/c1.xhtml", tab, chatBridge,
    onTabChange: (next) => { tab = next; render(); }, onClose: () => {},
    onInsertImage: (src, alt) => { inserted.push([src, alt]); return null; },
  }));
  const button = (label: string) =>
    container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!;
  try {
    await act(async () => render());
    await flush();
    expect(container.querySelectorAll(".resources__item").length).toBe(2);
    expect(container.textContent).toContain("In book");
    // Book images cannot be removed.
    expect(button("Remove image: map.jpg")).toBeNull();
    expect(container.querySelector("img")?.getAttribute("src")).toBe("epubres://p1/OEBPS/images/cover.png");

    await act(async () => button("Insert into chapter: map.jpg").click());
    expect(inserted).toEqual([["../art/map.jpg", "map"]]);

    const add = Array.from(container.querySelectorAll("button")).find((b) => b.textContent?.includes("Add images"))!;
    await act(async () => add.click());
    await flush();
    expect(container.querySelectorAll(".resources__item").length).toBe(3);
    expect(container.textContent).toContain("Image added.");

    await act(async () => button("Remove image: cover.png").click());
    const confirm = Array.from(document.querySelectorAll(".dialog button")).find((b) => b.textContent?.includes("Remove image"));
    await act(async () => (confirm as HTMLButtonElement).click());
    await flush();
    expect(document.querySelector(".dialog")?.textContent).toContain("is used in Chapter 1");
    expect(container.querySelectorAll(".resources__item").length).toBe(3);

    const namesTab = container.querySelector<HTMLButtonElement>('[role="tab"][aria-label="Names"]')!;
    await act(async () => namesTab.click());
    await flush();
    expect(container.querySelector(".book-names__row")?.textContent).toContain("အောင်အောင်");
    // Names an AI run adds appear when it ends, without reopening the tab.
    bookNames = [...bookNames, { id: "n2", source: "Yangon", kind: "city", label: "big city", translation: "ရန်ကုန်", origin: "ai" }];
    const loads = nameLoads;
    await act(async () => aiEvent?.({ payload: { kind: "stream" } }));
    await flush();
    expect(nameLoads).toBe(loads);
    await act(async () => aiEvent?.({ payload: { kind: "done" } }));
    await flush();
    expect(container.querySelectorAll(".book-names__row").length).toBe(2);

    const chatTab = container.querySelector<HTMLButtonElement>('[role="tab"][aria-label="Chat"]')!;
    await act(async () => chatTab.click());
    await flush();
    expect(container.querySelector('[role="tab"][aria-selected="true"]')?.textContent).toContain("Chat");
    expect(container.textContent).toContain("Choose an AI model first");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
}, 10_000);

test("Resources search filters images and dropped image files are added", async () => {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  try {
    await act(async () =>
      root.render(createElement(RightSidebar, {
        projectId: "p1", chapterId: "c1", chapterHref: "OEBPS/text/c1.xhtml", tab: "resources", chatBridge,
        onTabChange: () => {}, onClose: () => {}, onInsertImage: () => null,
      })),
    );
    await flush();
    const names = () => Array.from(container.querySelectorAll(".resources__name")).map((el) => el.textContent);
    const search = container.querySelector<HTMLInputElement>('input[aria-label="Search images"]')!;
    const type = async (value: string) => {
      await act(async () => {
        // Bypass React's value tracker so the change is seen as user input.
        let proto: object | null = Object.getPrototypeOf(search);
        let setter: ((v: string) => void) | undefined;
        while (proto && !setter) {
          setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
          proto = Object.getPrototypeOf(proto);
        }
        setter?.call(search, value);
        search.dispatchEvent(new window.Event("input", { bubbles: true }) as unknown as Event);
      });
    };
    await type("MAP");
    expect(names()).toEqual(["map.jpg"]);
    expect(container.querySelector(".resources__count")?.textContent).toBe("1 of 2 images");
    await type("art cover");
    expect(container.textContent).toContain("No images match your search.");
    await type("");
    expect(names()).toEqual(["cover.png", "map.jpg"]);

    // A file dragged over the panel shows the drop overlay; non-images are skipped.
    expect(dragHandler).not.toBeNull();
    await act(async () => dragHandler!({ payload: { type: "over", position: { x: 0, y: 0 } } }));
    expect(container.querySelector(".resources__drop-overlay")).not.toBeNull();
    await act(async () =>
      dragHandler!({ payload: { type: "drop", position: { x: 0, y: 0 }, paths: ["/tmp/New Photo.png", "/tmp/notes.txt"] } }),
    );
    await flush();
    expect(container.querySelector(".resources__drop-overlay")).toBeNull();
    expect(names()).toContain("new-photo.png");
    expect(container.textContent).toContain("Image added.");

    await act(async () =>
      dragHandler!({ payload: { type: "drop", position: { x: 0, y: 0 }, paths: ["/tmp/notes.txt"] } }),
    );
    expect(container.textContent).toContain("Only PNG, JPEG, GIF, WebP, AVIF or BMP images can be added.");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
  expect(dragHandler).toBeNull();
}, 10_000);

test("an empty library shows one Add action and flags images KFX drops", async () => {
  const saved = resources;
  resources = [];
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  try {
    await act(async () =>
      root.render(createElement(RightSidebar, {
        projectId: "p1", chapterId: "c1", chapterHref: "OEBPS/text/c1.xhtml", tab: "resources", chatBridge,
        onTabChange: () => {}, onClose: () => {}, onInsertImage: () => null,
      })),
    );
    await flush();
    const empty = container.querySelector(".resources-empty");
    expect(empty?.textContent).toContain("No images yet");
    expect(empty?.textContent).toContain("up to 8 MB");
    // The toolbar (count + second Add button) is hidden while empty.
    expect(container.querySelector<HTMLElement>(".resources__toolbar")?.hidden).toBe(true);
    const addButtons = Array.from(container.querySelectorAll("button")).filter(
      (button) => button.textContent?.includes("Add images") && !button.closest("[hidden]"),
    );
    expect(addButtons.length).toBe(1);
    resources = [
      { href: "OEBPS/images/p.webp", name: "p.webp", mediaType: "image/webp", size: 10, origin: "added" },
      { href: "OEBPS/images/c.png", name: "c.png", mediaType: "image/png", size: 10, origin: "added" },
    ];
    await act(async () => root.unmount());
    const second = createRoot(container);
    await act(async () =>
      second.render(createElement(RightSidebar, {
        projectId: "p1", chapterId: null, chapterHref: null, tab: "resources", chatBridge,
        onTabChange: () => {}, onClose: () => {}, onInsertImage: () => null,
      })),
    );
    await flush();
    expect(container.querySelectorAll(".resources__warning").length).toBe(1);
    expect(container.querySelector(".resources__warning")?.closest("li")?.textContent).toContain("p.webp");
    await act(async () => second.unmount());
  } finally {
    resources = saved;
    container.remove();
    await window.happyDOM.close();
  }
}, 10_000);
