import { invoke } from "@tauri-apps/api/core";
import { toCommandError } from "./errors";

/** One turn sent to the writing assistant. */
export type ChatTurn = { role: "user" | "assistant"; text: string };

export type AiChatEvent = {
  jobId: string;
  chapterId: string;
  kind: "started" | "status" | "stream" | "done" | "failed" | "cancelled";
  /** Reply text so far (`stream`) or the final reply (`done`/`failed`). */
  reply: string | null;
  /** Validated revised chapter, when the reply carried one. */
  proposalHtml: string | null;
  /** Why a revised chapter in the reply could not be used. */
  proposalError: string | null;
  message: string;
  /** Saved id of the reply (`done` only); null when it could not be saved. */
  messageId: string | null;
};

export type AppliedChange = { previousHtml: string; appliedHtml: string };

/** A saved conversation message, oldest first. */
export type StoredChatMessage = {
  id: string;
  role: "user" | "assistant";
  text: string;
  proposalHtml: string | null;
  proposalError: string | null;
  applied: AppliedChange | null;
};

/** Sends the conversation and the chapter draft to the chosen AI tool. */
export async function startAiChat(input: {
  chapterId: string;
  draftHtml: string;
  messages: ChatTurn[];
  agent: string;
  model: string;
  reasoningEffort: string | null;
  consent: boolean;
}): Promise<{ jobId: string; userMessageId: string }> {
  try {
    return await invoke<{ jobId: string; userMessageId: string }>("start_ai_chat", {
      input,
    });
  } catch (error) {
    throw toCommandError(error);
  }
}

export async function listChatMessages(chapterId: string): Promise<StoredChatMessage[]> {
  try {
    return await invoke<StoredChatMessage[]>("list_chat_messages", { chapterId });
  } catch (error) {
    throw toCommandError(error);
  }
}

export async function clearChatMessages(chapterId: string): Promise<void> {
  try {
    await invoke("clear_chat_messages", { chapterId });
  } catch (error) {
    throw toCommandError(error);
  }
}

/** Records that a reply's revised chapter was applied (null: undone). */
export async function setChatMessageApplied(
  messageId: string,
  applied: AppliedChange | null,
): Promise<void> {
  try {
    await invoke("set_chat_message_applied", { messageId, applied });
  } catch (error) {
    throw toCommandError(error);
  }
}
