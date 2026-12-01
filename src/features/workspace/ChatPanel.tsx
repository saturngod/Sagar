import {
  type FormEvent,
  type KeyboardEvent,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import { Icon } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";
import { getTranslationSelection, listAiProviders } from "../../lib/tauri/ai";
import { CommandError } from "../../lib/tauri/errors";
import type { AiProviderList, TranslationSelection } from "../../types/ai";
import { agentLabel } from "../settings/TranslationModelSection";
import { sanitizePreviewHtml } from "../translator/richText";
import {
  type ChatMessage,
  chatKey,
  clearChat,
  loadChat,
  markApplied,
  sendChatMessage,
  stopChat,
  useConversation,
} from "./chatStore";

/** Lets the chat read and replace the open chapter's draft. */
export type ChatBridge = {
  /** Current draft HTML of `chapterId`, or null when it is not editable. */
  getDraft: (chapterId: string) => string | null;
  /** Replaces the draft; returns an error message or null. */
  applyDraft: (chapterId: string, html: string) => string | null;
};

const SUGGESTIONS = [
  "Fix the grammar and spelling of this chapter.",
  "Rewrite this chapter in a professional writing style.",
  "List the characters in this chapter.",
  "Summarize this chapter.",
];

type Settings =
  | { status: "loading" }
  | { status: "error"; message: string }
  | {
      status: "ready";
      providers: AiProviderList;
      selection: TranslationSelection | null;
    };

/** Compares documents by their text, ignoring markup normalization. */
function plainText(html: string): string {
  const element = document.createElement("div");
  element.innerHTML = html;
  return (element.textContent ?? "").replace(/\s+/g, " ").trim();
}

/**
 * Writing-assistant chat about the open chapter. Messages go to the AI
 * model chosen in Settings together with the chapter; a revised chapter in a
 * reply is applied to the draft only when the user chooses to.
 */
export function ChatPanel({
  projectId,
  chapterId,
  bridge,
}: {
  projectId: string;
  chapterId: string | null;
  bridge: ChatBridge;
}) {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<Settings>({ status: "loading" });
  const [text, setText] = useState("");
  const [notice, setNotice] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearing, setClearing] = useState(false);
  const key = chapterId ? chatKey(projectId, chapterId) : null;
  const conversation = useConversation(key);
  const logRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const inputId = useId();

  useEffect(() => {
    let cancelled = false;
    Promise.all([listAiProviders(), getTranslationSelection()])
      .then(([providers, selection]) => {
        if (!cancelled) setSettings({ status: "ready", providers, selection });
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        setSettings({
          status: "error",
          message:
            error instanceof CommandError
              ? error.message
              : "AI settings could not be loaded.",
        });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  // Keep the newest message in view as replies stream in.
  // biome-ignore lint/correctness/useExhaustiveDependencies: scroll when the log grows.
  useEffect(() => {
    const log = logRef.current;
    if (log) log.scrollTop = log.scrollHeight;
  }, [conversation.messages.length, conversation.streamText]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: reset feedback on chapter change.
  useEffect(() => {
    setNotice(null);
    setConfirmClear(false);
  }, [key]);

  // Load the chapter's saved conversation the first time it is shown.
  useEffect(() => {
    if (key && chapterId) loadChat(key, chapterId);
  }, [chapterId, key]);

  const selection = settings.status === "ready" ? settings.selection : null;

  function send(message: string) {
    if (!key || !chapterId || !selection || conversation.running) return;
    if (conversation.load !== "ready" || !message.trim()) return;
    const draft = bridge.getDraft(chapterId);
    if (draft === null) {
      setNotice(t("The chapter is still loading. Try again in a moment."));
      return;
    }
    setNotice(null);
    setText("");
    void sendChatMessage(key, message, {
      chapterId,
      draftHtml: draft,
      agent: selection.agent,
      model: selection.model,
      reasoningEffort: selection.reasoningEffort,
    });
  }

  function onSubmit(event: FormEvent) {
    event.preventDefault();
    send(text);
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    // Enter sends; Shift+Enter adds a line. Never interrupt IME composition.
    if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
    event.preventDefault();
    send(text);
  }

  function apply(message: ChatMessage) {
    if (!key || !chapterId || !message.proposalHtml) return;
    const previous = bridge.getDraft(chapterId);
    if (previous === null) {
      setNotice(t("The chapter is still loading. Try again in a moment."));
      return;
    }
    const error = bridge.applyDraft(chapterId, message.proposalHtml);
    if (error) {
      setNotice(error);
      return;
    }
    setNotice(null);
    void markApplied(key, message.id, {
      previousHtml: previous,
      appliedHtml: message.proposalHtml,
    }).then((failure) => {
      if (failure)
        setNotice(`${t("Applied, but the chat could not record it:")} ${failure}`);
    });
  }

  function undo(message: ChatMessage) {
    if (!key || !chapterId || !message.applied) return;
    const error = bridge.applyDraft(chapterId, message.applied.previousHtml);
    if (error) {
      setNotice(error);
      return;
    }
    setNotice(null);
    void markApplied(key, message.id, null).then((failure) => {
      if (failure)
        setNotice(`${t("Undone, but the chat could not record it:")} ${failure}`);
    });
  }

  async function clear() {
    if (!key || !chapterId) return;
    setClearing(true);
    const failure = await clearChat(key, chapterId);
    setClearing(false);
    setConfirmClear(false);
    if (failure) setNotice(failure);
    inputRef.current?.focus();
  }

  if (!chapterId) {
    return (
      <div className="empty-state right-sidebar__empty">
        <Icon name="chat" size={32} />
        <h3 className="empty-state__heading">{t("Open a chapter to chat")}</h3>
        <p>{t("Chat helps you write, fix and understand the open chapter.")}</p>
      </div>
    );
  }
  if (settings.status === "loading") {
    return <StatusNotice kind="loading">{t("Loading AI settings…")}</StatusNotice>;
  }
  if (settings.status === "error") {
    return <StatusNotice kind="error">{t(settings.message)}</StatusNotice>;
  }
  if (!selection) {
    return (
      <div className="empty-state right-sidebar__empty">
        <Icon name="settings" size={32} />
        <h3 className="empty-state__heading">{t("Choose an AI model first")}</h3>
        <p>
          {t(
            "Pick a provider and model in Settings → Translation Model, then come back to chat.",
          )}
        </p>
      </div>
    );
  }

  if (conversation.load === "error") {
    return (
      <StatusNotice kind="error" onRetry={() => key && loadChat(key, chapterId)}>
        {t(conversation.loadError)}
      </StatusNotice>
    );
  }
  if (conversation.load !== "ready") {
    return <StatusNotice kind="loading">{t("Loading conversation…")}</StatusNotice>;
  }

  const draft = bridge.getDraft(chapterId);
  const empty = conversation.messages.length === 0 && !conversation.running;
  return (
    <div className="chat">
      <div
        className="chat__log"
        ref={logRef}
        aria-live="polite"
        aria-busy={conversation.running}
      >
        {empty ? (
          <div className="chat__intro">
            <span className="chat__intro-icon" aria-hidden="true">
              <Icon name="sparkles" size={22} />
            </span>
            <h3 className="chat__intro-title">{t("Write with AI")}</h3>
            <p className="chat__intro-text">
              {t(
                "Ask about this chapter, or ask the AI to fix or rewrite it. You choose whether to apply a revised chapter.",
              )}
            </p>
            <ul className="chat__suggestions">
              {SUGGESTIONS.map((suggestion) => (
                <li key={suggestion}>
                  <button
                    type="button"
                    className="chat__suggestion"
                    onClick={() => send(t(suggestion))}
                  >
                    <Icon name="sparkles" size={14} />
                    {t(suggestion)}
                  </button>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
        {conversation.messages.map((message) => (
          <ChatBubble
            key={message.id}
            message={message}
            currentDraft={draft}
            onApply={() => apply(message)}
            onUndo={() => undo(message)}
          />
        ))}
        {conversation.running ? (
          <div className="chat__message chat__message--assistant">
            {conversation.streamText ? (
              <p className="chat__text">{conversation.streamText}</p>
            ) : null}
            <p className="chat__pending" role="status">
              <span className="chat__dots" aria-hidden="true" />
              {conversation.status ? t(conversation.status) : t("Thinking…")}
            </p>
          </div>
        ) : null}
      </div>

      {notice ? (
        <StatusNotice
          kind="error"
          action={
            <button
              type="button"
              className="icon-button"
              aria-label={t("Dismiss")}
              title={t("Dismiss")}
              onClick={() => setNotice(null)}
            >
              <Icon name="close" />
            </button>
          }
        >
          {notice}
        </StatusNotice>
      ) : null}

      {confirmClear ? (
        <div className="chat__confirm" role="alert">
          <p className="chat__confirm-text">
            {t(
              "Delete this chapter’s conversation? This can’t be undone. Your chapter text is not changed.",
            )}
          </p>
          <div className="chat__proposal-actions">
            <button
              type="button"
              className="btn btn--small"
              disabled={clearing}
              onClick={() => setConfirmClear(false)}
            >
              <Icon name="close" size={14} />
              {t("Cancel")}
            </button>
            <button
              type="button"
              className="btn btn--small btn--danger"
              disabled={clearing}
              onClick={() => void clear()}
            >
              <Icon name="trash" size={14} />
              {clearing ? t("Deleting…") : t("Delete conversation")}
            </button>
          </div>
        </div>
      ) : null}

      <form className="chat__composer" onSubmit={onSubmit}>
        <label className="visually-hidden" htmlFor={inputId}>
          {t("Message")}
        </label>
        <textarea
          id={inputId}
          ref={inputRef}
          className="chat__input"
          rows={3}
          value={text}
          placeholder={t("Ask about or edit this chapter…")}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={onKeyDown}
        />
        <div className="chat__composer-row">
          <span
            className="chat__model"
            title={t("Change the model in Settings → Translation Model")}
          >
            {agentLabel(
              selection.agent,
              settings.providers.cli,
              settings.providers.custom,
            )}
            {" · "}
            {selection.model}
          </span>
          {conversation.messages.length > 0 && !conversation.running ? (
            <button
              type="button"
              className="icon-button"
              aria-label={t("Clear conversation")}
              title={t("Clear conversation")}
              aria-expanded={confirmClear}
              onClick={() => setConfirmClear((value) => !value)}
            >
              <Icon name="trash" size={16} />
            </button>
          ) : null}
          {conversation.running ? (
            <button
              type="button"
              className="icon-button"
              aria-label={t("Stop reply")}
              title={t("Stop reply")}
              disabled={!conversation.jobId}
              onClick={() => key && stopChat(key)}
            >
              <Icon name="stop" size={16} />
            </button>
          ) : (
            <button
              type="submit"
              className="icon-button chat__send"
              aria-label={t("Send message")}
              title={t("Send message (Enter)")}
              disabled={!text.trim()}
            >
              <Icon name="send" size={16} />
            </button>
          )}
        </div>
        <p className="chat__privacy">
          {t("Your messages and this chapter are sent to the selected AI model.")}
        </p>
      </form>
    </div>
  );
}

function ChatBubble({
  message,
  currentDraft,
  onApply,
  onUndo,
}: {
  message: ChatMessage;
  currentDraft: string | null;
  onApply: () => void;
  onUndo: () => void;
}) {
  const { t } = useTranslation();
  const [preview, setPreview] = useState(false);
  const previewId = useId();
  const safePreview = useMemo(
    () =>
      preview && message.proposalHtml ? sanitizePreviewHtml(message.proposalHtml) : "",
    [message.proposalHtml, preview],
  );
  // Undo only while the draft still holds what was applied, so later edits
  // are never silently replaced.
  const canUndo =
    !!message.applied &&
    currentDraft !== null &&
    plainText(currentDraft) === plainText(message.applied.appliedHtml);
  const role = message.role === "user" ? "user" : "assistant";
  return (
    <div
      className={`chat__message chat__message--${role}${message.failed ? " chat__message--failed" : ""}`}
    >
      <span className="visually-hidden">{role === "user" ? t("You:") : t("AI:")}</span>
      {message.text ? <p className="chat__text">{message.text}</p> : null}
      {message.unsaved ? (
        <p className="chat__unsaved">
          {t("Not saved: this reply is lost when Sagar closes.")}
        </p>
      ) : null}
      {message.proposalError ? (
        <p className="chat__proposal-error">
          <Icon name="close" size={14} />
          {t(message.proposalError)}
        </p>
      ) : null}
      {message.proposalHtml ? (
        <div className="chat__proposal">
          <div className="chat__proposal-head">
            <Icon name="richText" size={16} />
            <span className="chat__proposal-title">
              {message.applied ? t("Applied to chapter") : t("Revised chapter")}
            </span>
          </div>
          <div className="chat__proposal-actions">
            <button
              type="button"
              className="btn btn--small"
              aria-expanded={preview}
              aria-controls={previewId}
              onClick={() => setPreview((value) => !value)}
            >
              <Icon name={preview ? "chevronUp" : "chevronDown"} size={14} />
              {preview ? t("Hide preview") : t("Preview")}
            </button>
            {message.applied ? (
              <button
                type="button"
                className="btn btn--small"
                disabled={!canUndo}
                title={
                  canUndo
                    ? t("Restore the chapter as it was before applying")
                    : t(
                        "The chapter changed after applying, so it can’t be restored here.",
                      )
                }
                onClick={onUndo}
              >
                <Icon name="undo" size={14} />
                {t("Undo")}
              </button>
            ) : (
              <button
                type="button"
                className="btn btn--small btn--primary"
                disabled={currentDraft === null}
                title={t("Replace the chapter draft with this version")}
                onClick={onApply}
              >
                <Icon name="check" size={14} />
                {t("Apply to chapter")}
              </button>
            )}
          </div>
          {preview ? (
            <div
              id={previewId}
              className="chat__preview"
              // biome-ignore lint/security/noDangerouslySetInnerHtml: sanitized preview of validated XHTML.
              dangerouslySetInnerHTML={{ __html: safePreview }}
            />
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
