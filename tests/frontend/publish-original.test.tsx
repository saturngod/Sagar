import { expect, mock, test } from "bun:test";
import { Window } from "happy-dom";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";

const calls: Record<string, unknown>[] = [];
let signedIn = true;
let remoteBook: Record<string, unknown> | null = null;

mock.module("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => path,
  invoke: async (command: string, args: { operation?: Record<string, unknown> } = {}) => {
    if (command === "sharing_availability") return { available: true, host: "127.0.0.1" };
    if (command === "sharing_sign_in") {
      signedIn = true;
      return { id: 1, email: "writer@example.test" };
    }
    const operation = args.operation ?? {};
    calls.push(operation);
    switch (operation.kind) {
      case "account":
        return signedIn ? { id: 1, email: "writer@example.test", name: "Writer" } : null;
      case "original_status":
        return remoteBook;
      case "original_prepare":
        remoteBook = {
          id: 5,
          title: "Mine",
          visibility: operation.public ? "public" : "private",
          web_url: "http://127.0.0.1/originals/5",
          cover_sha256: "cover-hash",
          cover_error: "The cover is too large.",
          chapters: [
            {
              id: 90,
              client_chapter_id: "gone",
              position: 9,
              title: "Removed locally",
              visibility: "public",
              revision: 2,
              content_sha256: "x",
            },
          ],
        };
        return remoteBook;
      case "original_upload_chapter":
        return { status: operation.local_chapter === "empty" ? "empty" : "uploaded" };
      case "original_delete_chapter":
      case "original_delete_book":
        return null;
      default:
        throw new Error(`Unexpected ${String(operation.kind)}`);
    }
  },
}));

mock.module("@tauri-apps/plugin-opener", () => ({ openUrl: async () => {} }));

const { PublishOriginalDialog } = await import(
  "../../src/features/sagarnet/PublishOriginalDialog"
);

async function render() {
  const window = new Window({ url: "http://localhost" });
  Object.assign(globalThis, {
    window,
    document: window.document,
    localStorage: window.localStorage,
    IS_REACT_ACT_ENVIRONMENT: true,
  });
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  await act(async () =>
    root.render(
      createElement(PublishOriginalDialog, {
        project: {
          id: "project",
          title: "Mine",
          author: null,
          sourceLanguage: "my",
          targetLanguage: "my",
          totalBlocks: 0,
          reviewedBlocks: 0,
          unsupportedBlocks: 0,
          createdAt: "",
          updatedAt: "",
          kind: "original",
        },
        chapters: ["first", "empty"].map((id, spineIndex) => ({
          id,
          spineIndex,
          title: `ခန်း ${spineIndex + 1}`,
          resourceHref: `${id}.xhtml`,
          status: "draft",
          totalBlocks: 0,
          reviewedBlocks: 0,
          unsupportedBlocks: 0,
          navigationGroups: [],
        })),
        onFlush: async () => true,
        onClose: () => {},
      }),
    ),
  );
  const click = async (name: string) => {
    const button = [...container.querySelectorAll("button")].find(
      (item) => item.textContent?.trim() === name,
    );
    expect(button).toBeDefined();
    expect(button?.disabled).toBe(false);
    await act(async () => button?.click());
  };
  return { container, root, click };
}

test("publishes the book with per-chapter visibility and removes chapters deleted locally", async () => {
  calls.length = 0;
  remoteBook = null;
  signedIn = true;
  const { container, root, click } = await render();
  try {
    expect(container.textContent).toContain("Signed in as Writer");
    expect(container.textContent).toContain("Not on SagarNet");
    const publicBook = container.querySelectorAll<HTMLInputElement>(
      'input[name="publish-original-book-visibility"]',
    )[1];
    await act(async () => publicBook?.click());
    const firstChapter = container.querySelector<HTMLInputElement>(
      ".publish-original__chapters input[type=checkbox]",
    );
    await act(async () => firstChapter?.click());
    expect(container.textContent).toContain("1 of 2 public");
    const epub = [
      ...container.querySelectorAll<HTMLInputElement>("input[type=checkbox]"),
    ].find((input) => input.parentElement?.textContent?.includes("download EPUB"));
    await act(async () => epub?.click());

    await click("Publish");
    expect(calls.find((call) => call.kind === "original_prepare")).toMatchObject({
      project: "project",
      public: true,
      epub_downloads: true,
      kfx_downloads: false,
      cover_sha256: null,
    });
    const uploads = calls.filter((call) => call.kind === "original_upload_chapter");
    expect(uploads).toMatchObject([
      { local_chapter: "first", position: 0, public: true, book: 5, remote: null },
      { local_chapter: "empty", position: 1, public: false, book: 5, remote: null },
    ]);
    expect(container.textContent).toContain(
      "Published 1, unchanged 0, empty 1, removed 0.",
    );
    expect(calls.some((call) => call.kind === "original_delete_chapter")).toBe(false);
    expect(container.textContent).toContain(
      "The cover was not uploaded: The cover is too large.",
    );

    const removeMissing = container.querySelector<HTMLInputElement>(
      ".publish-original__option input",
    );
    expect(container.textContent).toContain("Also remove 1 chapters");
    await act(async () => removeMissing?.click());
    await click("Update on SagarNet");
    // The cover hash from the last publish is sent back, so an unchanged cover is skipped.
    expect(calls.filter((call) => call.kind === "original_prepare").at(-1)).toMatchObject(
      {
        cover_sha256: "cover-hash",
      },
    );
    expect(calls.find((call) => call.kind === "original_delete_chapter")).toMatchObject({
      chapter: 90,
      revision: 2,
    });

    await click("Remove from SagarNet");
    const confirm = [
      ...container.querySelectorAll(".publish-original__confirm button"),
    ].find((button) => button.textContent?.trim() === "Remove from SagarNet") as
      | HTMLButtonElement
      | undefined;
    await act(async () => confirm?.click());
    expect(calls.at(-1)).toMatchObject({ kind: "original_delete_book", book: 5 });
    expect(container.textContent).toContain("Publish");
  } finally {
    await act(async () => root.unmount());
  }
});

test("asks a signed-out writer to sign in before publishing", async () => {
  calls.length = 0;
  remoteBook = null;
  signedIn = false;
  const { container, root, click } = await render();
  try {
    expect(container.textContent).toContain("Sign in to SagarNet to publish this book.");
    await click("Sign in");
    expect(container.textContent).toContain("Signed in as writer@example.test");
    expect(calls.some((call) => call.kind === "original_status")).toBe(true);
  } finally {
    await act(async () => root.unmount());
  }
});
