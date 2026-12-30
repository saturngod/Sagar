import { useCallback, useEffect, useRef, useState } from "react";
import { formatChapterHtml } from "../../lib/html/format";
import { cleanOriginalHtml, type LeftOut } from "../../lib/html/original";
import { appendAiSelectionResults } from "../../lib/tauri/aiSelection";
import { saveChapterDocument, saveChapterSource } from "../../lib/tauri/commands";
import { isBusyError } from "../../lib/tauri/errors";
import type { BlockStatus, ChapterContent } from "../../types/chapter";
import type { SaveIndicator } from "./useTranslationEditor";

export type Draft = {
  chapterId: string;
  html: string;
  status: BlockStatus;
  revision: number;
  version: number;
  dirty: boolean;
  error: string | null;
  conflict: boolean;
};

/** Transient lock-contention retries: the backend already waits and retries,
 * so these only cover the residual overlap window. */
const MAX_BUSY_RETRIES = 3;
const BUSY_RETRY_DELAYS_MS = [250, 500, 1000];

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/** The two texts of a chapter that can be edited: its translation and, in a
 * book the user adds text to, its original. */
export type EditorRole = "translation" | "source";

export function useChapterEditor(
  content: ChapterContent | null,
  role: EditorRole = "translation",
) {
  const [draft, setDraft] = useState<Draft | null>(null);
  const latest = useRef<Draft | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const inflight = useRef<Promise<boolean> | null>(null);
  const [saving, setSaving] = useState(false);
  const externalWrite = useRef(false);
  const pendingAppend = useRef<Promise<void> | null>(null);
  const [appending, setAppending] = useState(false);
  /** Parts of the original text that the last save had to leave out. */
  const [leftOut, setLeftOut] = useState<LeftOut[]>([]);
  const publish = useCallback((next: Draft | null) => {
    latest.current = next;
    setDraft(next);
  }, []);
  useEffect(() => {
    const stored = role === "source" ? content?.source : content?.document;
    const kept = latest.current;
    // A background translation refreshes the chapter while the user may be
    // typing its original, which that translation never changes.
    if (
      role === "source" &&
      kept &&
      kept.chapterId === content?.chapterId &&
      !kept.conflict &&
      (stored?.revision ?? 0) <= kept.revision
    )
      return;
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    setLeftOut([]);
    publish(
      content && stored
        ? {
            chapterId: content.chapterId,
            html: formatChapterHtml(stored.html ?? ""),
            status: stored.status,
            revision: stored.revision,
            version: 0,
            dirty: false,
            error: null,
            conflict: false,
          }
        : null,
    );
  }, [content, publish, role]);
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );

  const save = useCallback(async (): Promise<boolean> => {
    if (inflight.current) {
      const ok = await inflight.current;
      if (!ok) return false;
      return save();
    }
    const snapshot = latest.current;
    if (!snapshot?.dirty) return !snapshot?.error;
    if (snapshot.conflict) return false;
    setSaving(true);
    // One chained attempt sequence per save() call: busy retries re-issue
    // inside the same chain so `inflight` never awaits itself.
    const store = async (issued: Draft) => {
      if (role === "translation") {
        const result = await saveChapterDocument(
          issued.chapterId,
          issued.html || null,
          issued.status,
          issued.revision,
        );
        return { result, omitted: [] as LeftOut[] };
      }
      // The editor keeps what was typed; only the book-safe form is saved.
      const cleaned = cleanOriginalHtml(issued.html);
      const result = await saveChapterSource(
        issued.chapterId,
        cleaned.html || null,
        issued.revision,
      );
      return { result, omitted: cleaned.leftOut };
    };
    const issue = (issued: Draft, attempt: number): Promise<boolean> =>
      store(issued)
        .then(({ result, omitted }) => {
          const current = latest.current;
          if (current?.chapterId === snapshot.chapterId) {
            setLeftOut((shown) => (shown.length || omitted.length ? omitted : shown));
            const changed = current.version !== issued.version;
            publish({
              ...current,
              revision: result.revision,
              status: changed ? current.status : result.status,
              dirty: changed,
              error: null,
              conflict: false,
            });
          }
          return true;
        })
        .catch(async (error: unknown): Promise<boolean> => {
          if (isBusyError(error) && attempt < MAX_BUSY_RETRIES) {
            // Another save or chapter load briefly holds the database.
            // Retry with the newest draft instead of surfacing "database is
            // locked". The revision is unchanged because nothing was written.
            await sleep(BUSY_RETRY_DELAYS_MS[attempt] ?? 500);
            const current = latest.current;
            if (
              current?.chapterId === snapshot.chapterId &&
              current.dirty &&
              !current.conflict
            ) {
              return issue(current, attempt + 1);
            }
            return false;
          }
          const current = latest.current;
          if (current?.chapterId === snapshot.chapterId)
            publish({
              ...current,
              error:
                error instanceof Error
                  ? error.message
                  : "The chapter could not be saved.",
              conflict:
                typeof error === "object" &&
                error !== null &&
                "code" in error &&
                error.code === "revision_conflict",
            });
          return false;
        });
    const request = issue(snapshot, 0).finally(() => {
      inflight.current = null;
      setSaving(false);
    });
    inflight.current = request;
    return request;
  }, [publish, role]);
  const setHtml = useCallback(
    (html: string) => {
      const current = latest.current;
      if (!current || externalWrite.current || current.conflict || current.html === html)
        return;
      publish({
        ...current,
        html,
        status: "draft",
        version: current.version + 1,
        dirty: true,
        error: null,
      });
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => {
        timer.current = null;
        void save();
      }, 600);
    },
    [publish, save],
  );
  const flushPending = useCallback(async (): Promise<boolean> => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    if (latest.current?.error) return false;
    while (latest.current?.dirty || inflight.current) {
      if (!(await save())) return false;
      if (timer.current) clearTimeout(timer.current);
      timer.current = null;
    }
    return true;
  }, [save]);
  const flushAll = useCallback(async (): Promise<boolean> => {
    if (pendingAppend.current) await pendingAppend.current;
    return flushPending();
  }, [flushPending]);
  const setStatus = useCallback(
    (status: BlockStatus) => {
      const current = latest.current;
      if (!current || externalWrite.current || current.conflict) return;
      publish({
        ...current,
        status,
        version: current.version + 1,
        dirty: true,
        error: null,
      });
      if (timer.current) clearTimeout(timer.current);
      timer.current = null;
      void save();
    },
    [publish, save],
  );
  const retry = useCallback(() => {
    const current = latest.current;
    if (!current || current.conflict) return;
    publish({ ...current, error: null });
    void save();
  }, [publish, save]);
  const appendProposals = useCallback(
    async (input: {
      proposalIds: string[];
      requestId: string;
      allowAgain: boolean;
      confirmOutOfOrder: boolean;
    }) => {
      if (externalWrite.current) throw new Error("An append is already being saved.");
      externalWrite.current = true;
      setAppending(true);
      let finishAppend = () => {};
      pendingAppend.current = new Promise<void>((resolve) => {
        finishAppend = resolve;
      });
      try {
        if (!(await flushPending()))
          throw new Error(
            "Save the current chapter successfully before appending results.",
          );
        const snapshot = latest.current;
        if (!snapshot || snapshot.conflict)
          throw new Error("Reload the current chapter before appending.");
        const result = await appendAiSelectionResults({
          ...input,
          chapterId: snapshot.chapterId,
          expectedRevision: snapshot.revision,
        });
        const current = latest.current;
        if (
          current?.chapterId !== snapshot.chapterId ||
          current.version !== snapshot.version
        ) {
          throw new Error(
            "The chapter changed while appending. Reopen it to load the saved result.",
          );
        }
        publish({
          ...current,
          html: formatChapterHtml(result.html ?? ""),
          revision: result.revision,
          version: current.version + 1,
          status: "draft",
          dirty: false,
          error: null,
          conflict: false,
        });
      } finally {
        externalWrite.current = false;
        setAppending(false);
        pendingAppend.current = null;
        finishAppend();
      }
    },
    [flushPending, publish],
  );
  const indicator: SaveIndicator = draft?.error
    ? "error"
    : saving || appending
      ? "saving"
      : draft?.dirty
        ? "unsaved"
        : "saved";
  const chapterStatus = !draft
    ? null
    : draft.status === "reviewed" || draft.status === "skipped"
      ? "completed"
      : draft.status === "draft"
        ? "in_progress"
        : "not_started";
  return {
    draft,
    setHtml,
    setStatus,
    retry,
    flushAll,
    indicator,
    chapterStatus,
    appendProposals,
    appending,
    leftOut,
  };
}
