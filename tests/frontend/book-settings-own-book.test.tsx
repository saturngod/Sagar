import { expect, mock, test } from "bun:test";
import { Window } from "happy-dom";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import type { BookSettings, ProjectSummary } from "../../src/types/project";

const project: ProjectSummary = {
  id: "own",
  title: "Software Engineering",
  author: "Saturngod",
  sourceLanguage: "my",
  targetLanguage: "my",
  reviewedBlocks: 0,
  totalBlocks: 0,
  unsupportedBlocks: 0,
  createdAt: "",
  updatedAt: "",
  kind: "original",
};
const settings: BookSettings = {
  title: project.title,
  author: "Saturngod",
  publisher: "",
  description: "",
  sourceLanguage: "my",
  targetLanguage: "my",
  instructions: "",
  customCover: null,
} as BookSettings;

const operations: Record<string, unknown>[] = [];
let releaseUpload: (() => void) | null = null;

// Other Tauri modules import helpers from core, so keep its real exports.
const realCore = await import("@tauri-apps/api/core");
mock.module("@tauri-apps/api/core", () => ({
  ...realCore,
  convertFileSrc: (path: string) => path,
  invoke: async (command: string, args: Record<string, unknown> = {}) => {
    if (command === "get_book_settings") return settings;
    if (command === "list_translation_skills") return [];
    if (command === "list_chapters")
      return [
        {
          id: "c1",
          spineIndex: 0,
          title: "အခန်း ၁",
          resourceHref: "c1.xhtml",
          status: "draft",
          totalBlocks: 0,
          reviewedBlocks: 0,
          unsupportedBlocks: 0,
          navigationGroups: [],
        },
      ];
    if (command === "sharing_availability") return { available: true, host: "127.0.0.1" };
    if (command !== "sharing_request") throw new Error(command);
    const operation = args.operation as Record<string, unknown>;
    operations.push(operation);
    switch (operation.kind) {
      case "account":
        return { id: 1, email: "writer@example.test", name: "Writer" };
      case "original_status":
        return null;
      case "original_prepare":
        return { id: 7, title: project.title, visibility: "private", chapters: [] };
      case "original_upload_chapter":
        await new Promise<void>((resolve) => {
          releaseUpload = resolve;
        });
        return { status: "uploaded" };
      default:
        throw new Error(`Unexpected ${String(operation.kind)}`);
    }
  },
}));
mock.module("@tauri-apps/plugin-opener", () => ({ openUrl: async () => {} }));

const { BookSettingsDialog } = await import(
  "../../src/features/workspace/BookSettingsDialog"
);

test("Upload all publishes a book written in Sagar through the own-book API", async () => {
  const window = new Window({ url: "http://localhost" });
  Object.assign(globalThis, {
    window,
    document: window.document,
    navigator: window.navigator,
    HTMLElement: window.HTMLElement,
    Node: window.Node,
    localStorage: window.localStorage,
    IS_REACT_ACT_ENVIRONMENT: true,
  });
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  let closed = 0;
  await act(async () =>
    root.render(
      createElement(BookSettingsDialog, {
        project,
        onClose: () => {
          closed += 1;
        },
        onSaved: () => {},
        onFlush: async () => true,
      }),
    ),
  );
  const button = (name: string) =>
    [...container.querySelectorAll("button")].find(
      (item) => item.textContent?.trim() === name,
    );
  try {
    await act(async () => button("Upload all")?.click());
    await act(async () => {});
    expect(container.textContent).toContain("Signed in as Writer");
    expect(container.textContent).toContain("အခန်း ၁");
    expect(container.textContent).not.toContain("Add book to SagarNet");

    await act(async () => button("Publish")?.click());
    // While publishing, Book Settings cannot be closed or switched away.
    expect(button("Cancel")?.disabled).toBe(true);
    expect(button("Metadata")?.disabled).toBe(true);
    await act(async () => releaseUpload?.());
    await act(async () => {});

    const kinds = operations.map((operation) => operation.kind);
    expect(kinds).toContain("original_prepare");
    expect(operations.find((o) => o.kind === "original_upload_chapter")).toMatchObject({
      project: "own",
      book: 7,
      local_chapter: "c1",
    });
    // The translation catalog API is never used for an own book.
    for (const kind of ["match", "create", "book", "all_chapters", "upload_chapter"])
      expect(kinds).not.toContain(kind);
    expect(button("Cancel")?.disabled).toBe(false);
    expect(closed).toBe(0);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
