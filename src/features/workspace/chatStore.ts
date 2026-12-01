import { listen } from "@tauri-apps/api/event";
import { useSyncExternalStore } from "react";
import { cancelAiTranslation } from "../../lib/tauri/ai";
import {
  type AiChatEvent,
  clearChatMessages,
  listChatMessages,
  setChatMessageApplied,
  startAiChat,
} from "../../lib/tauri/aiChat";
import { CommandError } from "../../lib/tauri/errors";

/**
 * Chat conversations, one per chapter. The backend saves each sent message
 * and each reply; this store loads a chapter's conversation once and keeps
 * it in memory, outside React, so a reply keeps arriving while the sidebar
 * is closed or another chapter is open. Nothing here touches the draft.
 */

export type ChatMessage = {
  id: string;
  role: "user" | "assistant";
  text: string;
  /** Validated revised chapter the user may apply. */
  proposalHtml?: string | null;
  proposalError?: string | null;
  /** Set once applied; `previousHtml` lets the user undo. */
  applied?: { previousHtml: string; appliedHtml: string } | null;
  /** A failed or stopped run; shown as a notice, never sent or saved. */
  failed?: boolean;
  /** A reply that could not be saved; it is lost when the app closes. */
  unsaved?: boolean;
};

export type Conversation = {
  messages: ChatMessage[];
  /** The running job, if any. */
  jobId: string | null;
  running: boolean;
  /** Reply text streamed so far. */
  streamText: string;
  /** Latest progress line from the tool. */
  status: string;
  /** Loading of the saved conversation. */
  load: "idle" | "loading" | "ready" | "error";
  loadError: string;
};

const EMPTY: Conversation = {
  messages: [],
  jobId: null,
  running: false,
  streamText: "",
  status: "",
  load: "idle",
  loadError: "",
};

const conversations = new Map<string, Conversation>();
const listeners = new Set<() => void>();
/** Job id → conversation key. */
const jobs = new Map<string, string>();
/** Events that arrived before their job id was known. */
let early: AiChatEvent[] = [];
let listening: Promise<void> | null = null;
let nextId = 0;

export function chatKey(projectId: string, chapterId: string) {
  return `${projectId}:${chapterId}`;
}

function get(key: string): Conversation {
  return conversations.get(key) ?? EMPTY;
}

function set(key: string, update: (current: Conversation) => Conversation) {
  conversations.set(key, update(get(key)));
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useConversation(key: string | null): Conversation {
  return useSyncExternalStore(subscribe, () => (key ? get(key) : EMPTY));
}

function messageId() {
  nextId += 1;
  return `m${Date.now().toString(36)}-${nextId}`;
}

function receive(event: AiChatEvent) {
  const key = jobs.get(event.jobId);
  if (!key) {
    early.push(event);
    return;
  }
  if (event.kind === "started") return;
  if (event.kind === "status") {
    set(key, (current) => ({ ...current, status: event.message }));
    return;
  }
  if (event.kind === "stream") {
    set(key, (current) => ({
      ...current,
      streamText: event.reply ?? current.streamText,
      status: event.message || current.status,
    }));
    return;
  }
  jobs.delete(event.jobId);
  set(key, (current) => {
    if (current.jobId !== event.jobId) return current;
    const finished = {
      ...current,
      jobId: null,
      running: false,
      streamText: "",
      status: "",
    };
    if (event.kind === "done") {
      return {
        ...finished,
        messages: [
          ...current.messages,
          {
            id: event.messageId ?? messageId(),
            role: "assistant",
            text: event.reply ?? "",
            proposalHtml: event.proposalHtml,
            proposalError: event.proposalError,
            unsaved: !event.messageId,
          },
        ],
      };
    }
    const partial = (event.reply ?? current.streamText).trim();
    const notice =
      event.kind === "cancelled" ? "Stopped. Nothing was changed." : event.message;
    return {
      ...finished,
      messages: [
        ...current.messages,
        {
          id: messageId(),
          role: "assistant",
          text: partial ? `${partial}\n\n${notice}` : notice,
          failed: true,
        },
      ],
    };
  });
}

function ensureListening(): Promise<void> {
  listening ??= listen<AiChatEvent>("ai-chat-event", (event) => receive(event.payload))
    .then(() => undefined)
    .catch((error: unknown) => {
      listening = null;
      throw error;
    });
  return listening;
}

/** Appends the user's message and starts a reply. Resolves when started. */
export async function sendChatMessage(
  key: string,
  text: string,
  run: {
    chapterId: string;
    draftHtml: string;
    agent: string;
    model: string;
    reasoningEffort: string | null;
  },
): Promise<void> {
  const before = get(key);
  if (before.running || !text.trim()) return;
  const userMessage: ChatMessage = { id: messageId(), role: "user", text: text.trim() };
  const history = [...before.messages, userMessage]
    .filter((message) => !message.failed)
    .map((message) => ({ role: message.role, text: message.text }));
  set(key, (current) => ({
    ...current,
    messages: [...current.messages, userMessage],
    running: true,
    streamText: "",
    status: "",
  }));
  try {
    await ensureListening();
    const { jobId, userMessageId } = await startAiChat({
      ...run,
      messages: history,
      consent: true,
    });
    jobs.set(jobId, key);
    set(key, (current) => ({
      ...current,
      jobId,
      messages: current.messages.map((message) =>
        message.id === userMessage.id ? { ...message, id: userMessageId } : message,
      ),
    }));
    const pending = early.filter((event) => event.jobId === jobId);
    early = early.filter((event) => event.jobId !== jobId);
    for (const event of pending) receive(event);
  } catch (error) {
    set(key, (current) => ({
      ...current,
      running: false,
      messages: [
        ...current.messages,
        {
          id: messageId(),
          role: "assistant",
          text: errorText(error, "The message could not be sent."),
          failed: true,
        },
      ],
    }));
  }
}

export function stopChat(key: string) {
  const jobId = get(key).jobId;
  if (jobId) void cancelAiTranslation(jobId).catch(() => {});
}

function errorText(error: unknown, fallback: string): string {
  return error instanceof CommandError || error instanceof Error
    ? error.message
    : fallback;
}

/** Loads a chapter's saved conversation once per app session. */
export function loadChat(key: string, chapterId: string) {
  const current = get(key);
  if (current.load === "loading" || current.load === "ready") return;
  set(key, (value) => ({ ...value, load: "loading", loadError: "" }));
  listChatMessages(chapterId)
    .then((stored) =>
      set(key, (value) => ({
        ...value,
        load: "ready",
        // Keep anything that arrived meanwhile after the saved history.
        messages: [
          ...stored.map((message) => ({
            id: message.id,
            role: message.role,
            text: message.text,
            proposalHtml: message.proposalHtml,
            proposalError: message.proposalError,
            applied: message.applied,
          })),
          ...value.messages.filter(
            (message) => !stored.some((saved) => saved.id === message.id),
          ),
        ],
      })),
    )
    .catch((error: unknown) =>
      set(key, (value) => ({
        ...value,
        load: "error",
        loadError: errorText(error, "The conversation could not be loaded."),
      })),
    );
}

/**
 * Records that a reply was applied (or undone, with null). The draft has
 * already changed; resolves to an error message when the chat could not
 * record it, or null.
 */
export async function markApplied(
  key: string,
  id: string,
  applied: ChatMessage["applied"],
): Promise<string | null> {
  const message = get(key).messages.find((entry) => entry.id === id);
  set(key, (current) => ({
    ...current,
    messages: current.messages.map((entry) =>
      entry.id === id ? { ...entry, applied } : entry,
    ),
  }));
  if (!message || message.unsaved) return null;
  try {
    await setChatMessageApplied(id, applied ?? null);
    return null;
  } catch (error) {
    return errorText(error, "The chat could not record this change.");
  }
}

/** Deletes a chapter's saved conversation; resolves to an error or null. */
export async function clearChat(key: string, chapterId: string): Promise<string | null> {
  if (get(key).running) return null;
  try {
    await clearChatMessages(chapterId);
  } catch (error) {
    return errorText(error, "The conversation could not be cleared.");
  }
  conversations.set(key, { ...EMPTY, load: "ready" });
  for (const listener of listeners) listener();
  return null;
}
