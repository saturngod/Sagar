import { expect, mock, test } from "bun:test";
import { Window } from "happy-dom";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";

type Handler = (event: { payload: unknown }) => void;
let handler: Handler | null = null;
const started: Record<string, unknown>[] = [];
const cancelled: string[] = [];
const appliedCalls: unknown[] = [];
const cleared: string[] = [];
const saved: Record<string, unknown[]> = {
  c2: [
    { id: "s1", role: "user", text: "List the characters.", proposalHtml: null, proposalError: null, applied: null },
    { id: "s2", role: "assistant", text: "Aung and Mya.", proposalHtml: null, proposalError: null, applied: null },
  ],
};
mock.module("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => path,
  invoke: async (command: string, args?: Record<string, unknown>) => {
    if (command === "list_ai_providers")
      return { cli: [{ id: "codex", label: "Codex" }], custom: [] };
    if (command === "get_translation_selection")
      return { agent: "codex", model: "gpt-x", reasoningEffort: null, updatedAt: "" };
    if (command === "list_chat_messages") return saved[String(args?.chapterId)] ?? [];
    if (command === "start_ai_chat") {
      started.push(args?.input as Record<string, unknown>);
      const jobId = `job${started.length}`;
      // An event may arrive before the start call resolves.
      handler?.({ payload: event(jobId, "started") });
      return { jobId, userMessageId: `u${started.length}` };
    }
    if (command === "set_chat_message_applied") {
      appliedCalls.push(args);
      return null;
    }
    if (command === "clear_chat_messages") {
      cleared.push(String(args?.chapterId));
      return null;
    }
    if (command === "cancel_ai_translation") {
      cancelled.push(String(args?.jobId));
      return null;
    }
    throw new Error(`Unexpected command: ${command}`);
  },
}));
mock.module("@tauri-apps/api/event", () => ({
  listen: async (_name: string, callback: Handler) => {
    handler = callback;
    return () => {};
  },
}));

function event(jobId: string, kind: string, extra: Record<string, unknown> = {}) {
  return {
    jobId, chapterId: "c1", kind, reply: null, proposalHtml: null,
    proposalError: null, message: "", messageId: null, ...extra,
  };
}

const window = new Window();
Object.assign(globalThis, {
  window, document: window.document, navigator: window.navigator,
  HTMLElement: window.HTMLElement, HTMLButtonElement: window.HTMLButtonElement,
  HTMLTextAreaElement: window.HTMLTextAreaElement,
  Node: window.Node, Element: window.Element, IS_REACT_ACT_ENVIRONMENT: true,
});
const { ChatPanel } = await import("../../src/features/workspace/ChatPanel");

const flush = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 10)); });

test("chat sends the draft, streams a reply and applies a revised chapter on request", async () => {
  let draft = "<p>He go home.</p>";
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const bridge = {
    getDraft: (chapterId: string) => (chapterId === "c1" ? draft : null),
    applyDraft: (_chapterId: string, html: string) => {
      draft = html;
      render();
      return null;
    },
  };
  const render = () =>
    root.render(createElement(ChatPanel, { projectId: "p1", chapterId: "c1", bridge }));
  const button = (label: string) =>
    Array.from(container.querySelectorAll("button")).find(
      (b) => b.getAttribute("aria-label") === label || b.textContent?.includes(label),
    ) as HTMLButtonElement | undefined;
  try {
    await act(async () => render());
    await flush();
    expect(container.textContent).toContain("Codex · gpt-x");
    expect(container.textContent).toContain("Fix the grammar");

    // A suggestion sends at once with the current draft.
    await act(async () => button("Fix the grammar and spelling of this chapter.")!.click());
    await flush();
    expect(started[0]).toMatchObject({
      chapterId: "c1",
      draftHtml: "<p>He go home.</p>",
      agent: "codex",
      model: "gpt-x",
      consent: true,
      messages: [{ role: "user", text: "Fix the grammar and spelling of this chapter." }],
    });
    expect(container.textContent).toContain("Thinking…");

    await act(async () => handler?.({ payload: event("job1", "stream", { reply: "Fixed one" }) }));
    expect(container.textContent).toContain("Fixed one");

    await act(async () =>
      handler?.({
        payload: event("job1", "done", {
          reply: "Fixed one verb.",
          proposalHtml: "<p>He goes home.</p>",
          messageId: "r1",
        }),
      }),
    );
    expect(container.textContent).toContain("Revised chapter");
    // Nothing changes until the user applies it.
    expect(draft).toBe("<p>He go home.</p>");

    await act(async () => button("Apply to chapter")!.click());
    expect(draft).toBe("<p>He goes home.</p>");
    expect(container.textContent).toContain("Applied to chapter");
    expect(container.textContent).not.toContain("Not saved");

    await act(async () => button("Undo")!.click());
    expect(draft).toBe("<p>He go home.</p>");
    // Apply and Undo are recorded on the saved reply.
    expect(appliedCalls).toEqual([
      { messageId: "r1", applied: { previousHtml: "<p>He go home.</p>", appliedHtml: "<p>He goes home.</p>" } },
      { messageId: "r1", applied: null },
    ]);

    // History travels with the next message; Enter sends, Stop cancels.
    const input = container.querySelector("textarea")!;
    // happy-dom textareas do not reach React's change tracking, so call the
    // handler React attached, as typing would.
    const reactProps = () =>
      (input as unknown as Record<string, Record<string, (e: unknown) => void>>)[
        Object.keys(input).find((key) => key.startsWith("__reactProps"))!
      ]!;
    await act(async () => reactProps().onChange!({ target: { value: "Who is he?" } }));
    expect(button("Send message")?.disabled).toBe(false);
        // Shift+Enter and IME composition never send.
    for (const extra of [{ shiftKey: true }, { nativeEvent: { isComposing: true } }]) {
      await act(async () =>
        reactProps().onKeyDown!({
          key: "Enter", shiftKey: false, nativeEvent: { isComposing: false },
          preventDefault: () => {}, ...extra,
        }),
      );
    }
    expect(started.length).toBe(1);
    await act(async () =>
      reactProps().onKeyDown!({
        key: "Enter", shiftKey: false, nativeEvent: { isComposing: false }, preventDefault: () => {},
      }),
    );
    await flush();
    expect(started[1]?.messages).toEqual([
      { role: "user", text: "Fix the grammar and spelling of this chapter." },
      { role: "assistant", text: "Fixed one verb." },
      { role: "user", text: "Who is he?" },
    ]);
    await act(async () => button("Stop reply")!.click());
    expect(cancelled).toEqual(["job2"]);
    await act(async () => handler?.({ payload: event("job2", "cancelled") }));
    expect(container.textContent).toContain("Stopped. Nothing was changed.");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
}, 10_000);

test("a chapter shows its saved conversation and clears it only after confirming", async () => {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const bridge = { getDraft: () => "<p>Text</p>", applyDraft: () => null };
  const button = (label: string) =>
    Array.from(container.querySelectorAll("button")).find(
      (b) => b.getAttribute("aria-label") === label || b.textContent?.includes(label),
    ) as HTMLButtonElement | undefined;
  try {
    await act(async () =>
      root.render(createElement(ChatPanel, { projectId: "p1", chapterId: "c2", bridge })),
    );
    await flush();
    expect(container.textContent).toContain("Aung and Mya.");
    expect(container.textContent).not.toContain("Write with AI");

    await act(async () => button("Clear conversation")!.click());
    expect(container.textContent).toContain("This can’t be undone");
    await act(async () => button("Cancel")!.click());
    expect(cleared).toEqual([]);
    expect(container.textContent).toContain("Aung and Mya.");

    await act(async () => button("Clear conversation")!.click());
    await act(async () => button("Delete conversation")!.click());
    await flush();
    expect(cleared).toEqual(["c2"]);
    expect(container.textContent).not.toContain("Aung and Mya.");
    expect(container.textContent).toContain("Write with AI");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    await window.happyDOM.close();
  }
}, 10_000);
