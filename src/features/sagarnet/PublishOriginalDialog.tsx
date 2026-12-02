import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useCallback, useEffect, useRef, useState } from "react";
import { FormDialog } from "../../components/FormDialog";
import { Icon } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";
import { sagarnetRequest } from "../../lib/sagarnet/link";
import { toCommandError } from "../../lib/tauri/errors";
import type { ChapterSummary, ProjectSummary } from "../../types/project";

type Visibility = "public" | "private";
type Availability = { available: boolean; host: string | null };
type Account = { id: number; name?: string; email: string };

/** A chapter as SagarNet reports it to the book's owner. */
export type RemoteOriginalChapter = {
  id: number;
  client_chapter_id: string | null;
  position: number;
  title: string;
  visibility: Visibility;
  revision: number;
  content_sha256: string;
};

export type RemoteOriginalBook = {
  id: number;
  title: string;
  visibility: Visibility;
  web_url?: string;
  cover_url?: string | null;
  epub_downloads_enabled?: boolean;
  kfx_downloads_enabled?: boolean;
  epub_download_count?: number;
  kfx_download_count?: number;
  /** Hash of the cover SagarNet has from this device (from `original_prepare`). */
  cover_sha256?: string | null;
  /** Why the cover could not be uploaded; the rest was published. */
  cover_error?: string;
  chapters: RemoteOriginalChapter[];
};

type UploadResult = {
  status: "uploaded" | "unchanged" | "empty";
};

type Summary = {
  uploaded: number;
  unchanged: number;
  empty: number;
  removed: number;
  failures: { title: string; message: string }[];
};

/** Remembers which cover this device last uploaded, so it is sent only when it changes. */
function coverKey(host: string | null, project: string) {
  return `sagar.sagarnet.original-cover.${host ?? "default"}.${project}`;
}
function loadCoverHash(host: string | null, project: string): string | null {
  try {
    return localStorage.getItem(coverKey(host, project));
  } catch {
    return null;
  }
}
function saveCoverHash(host: string | null, project: string, hash: string | null) {
  try {
    if (hash) localStorage.setItem(coverKey(host, project), hash);
    else localStorage.removeItem(coverKey(host, project));
  } catch {
    // Without storage the cover is uploaded again on the next publish.
  }
}

/** Fills `{name}` placeholders in a translated message. */
function fill(message: string, values: Record<string, number>) {
  return message.replace(/\{(\w+)\}/g, (match, name: string) =>
    name in values ? String(values[name]) : match,
  );
}

type Phase =
  | { kind: "loading"; label: string }
  | { kind: "unavailable" }
  | { kind: "signed-out" }
  | { kind: "ready" };

/**
 * Publishes a book written in Sagar to SagarNet. The writer chooses whether
 * the book and each chapter is public or private; readers see a chapter only
 * while both are public. Only saved chapter text is sent, and the local book
 * is never changed.
 */
export function PublishOriginalDialog({
  project,
  chapters,
  onFlush,
  onClose,
}: {
  project: ProjectSummary;
  chapters: ChapterSummary[];
  onFlush: () => Promise<boolean>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  return (
    <FormDialog
      title={t("Publish to SagarNet")}
      titleId="publish-original-title"
      busy={busy}
      onClose={onClose}
    >
      <PublishOriginalPanel
        project={project}
        chapters={chapters}
        onFlush={onFlush}
        onBusyChange={setBusy}
        onClose={onClose}
      />
    </FormDialog>
  );
}

/**
 * The own-book publishing flow, shared by the workspace Publish dialog and
 * Book Settings → Upload all. Without `onClose` it is embedded in another
 * dialog that owns closing, so it shows no Close button or footer.
 */
export function PublishOriginalPanel({
  project,
  chapters,
  onFlush,
  onBusyChange,
  onClose,
}: {
  project: ProjectSummary;
  chapters: ChapterSummary[];
  /** Saves pending editor changes; absent when no chapter is open. */
  onFlush?: () => Promise<boolean>;
  /** Reports when publishing starts and ends, so the host can block closing. */
  onBusyChange?: (busy: boolean) => void;
  onClose?: () => void;
}) {
  const { t } = useTranslation();
  const embedded = !onClose;
  const [phase, setPhase] = useState<Phase>({
    kind: "loading",
    label: t("Connecting to SagarNet…"),
  });
  const [account, setAccount] = useState<Account | null>(null);
  const [remote, setRemote] = useState<RemoteOriginalBook | null>(null);
  const [bookPublic, setBookPublic] = useState(false);
  const [chapterPublic, setChapterPublic] = useState<Record<string, boolean>>({});
  const [removeMissing, setRemoveMissing] = useState(false);
  const [epubDownloads, setEpubDownloads] = useState(false);
  const [kfxDownloads, setKfxDownloads] = useState(false);
  const [host, setHost] = useState<string | null>(null);
  const [coverError, setCoverError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [summary, setSummary] = useState<Summary | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const stopRequested = useRef(false);
  const started = useRef(false);
  const busyChange = useRef(onBusyChange);
  busyChange.current = onBusyChange;
  useEffect(() => {
    busyChange.current?.(busy);
  }, [busy]);
  useEffect(() => () => busyChange.current?.(false), []);

  const localIds = new Set(chapters.map((chapter) => chapter.id));
  const remoteByClient = new Map(
    (remote?.chapters ?? [])
      .filter((chapter) => chapter.client_chapter_id)
      .map((chapter) => [chapter.client_chapter_id as string, chapter]),
  );
  const missing = (remote?.chapters ?? []).filter(
    (chapter) => !chapter.client_chapter_id || !localIds.has(chapter.client_chapter_id),
  );

  const applyRemote = useCallback(
    (book: RemoteOriginalBook | null) => {
      setRemote(book);
      setBookPublic(book?.visibility === "public");
      setEpubDownloads(book?.epub_downloads_enabled ?? false);
      setKfxDownloads(book?.kfx_downloads_enabled ?? false);
      const byClient = new Map(
        (book?.chapters ?? []).map((chapter) => [chapter.client_chapter_id, chapter]),
      );
      setChapterPublic(
        Object.fromEntries(
          chapters.map((chapter) => [
            chapter.id,
            byClient.get(chapter.id)?.visibility === "public",
          ]),
        ),
      );
    },
    [chapters],
  );

  const loadStatus = useCallback(async () => {
    const book = await sagarnetRequest<RemoteOriginalBook | null>("original_status", {
      project: project.id,
    });
    applyRemote(book);
  }, [applyRemote, project.id]);

  const connect = useCallback(
    async (signIn: boolean) => {
      setError(null);
      try {
        const availability = await invoke<Availability>("sharing_availability");
        setHost(availability.host);
        if (!availability.available) {
          setPhase({ kind: "unavailable" });
          return;
        }
        let current = await sagarnetRequest<Account | null>("account");
        if (!current && signIn) {
          setPhase({
            kind: "loading",
            label: t("Continue in your browser to sign in to SagarNet…"),
          });
          current = await invoke<Account>("sharing_sign_in");
        }
        setAccount(current);
        if (!current) {
          setPhase({ kind: "signed-out" });
          return;
        }
        setPhase({ kind: "loading", label: t("Checking this book on SagarNet…") });
        await loadStatus();
        setPhase({ kind: "ready" });
      } catch (cause) {
        const failure = toCommandError(cause);
        setError(failure.message);
        setPhase(
          failure.code === "sharing_unauthorized"
            ? { kind: "signed-out" }
            : { kind: "ready" },
        );
      }
    },
    [loadStatus, t],
  );

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void connect(false);
  }, [connect]);

  async function publish() {
    setBusy(true);
    setError(null);
    setSummary(null);
    setConfirmingDelete(false);
    setCoverError(null);
    stopRequested.current = false;
    const result: Summary = {
      uploaded: 0,
      unchanged: 0,
      empty: 0,
      removed: 0,
      failures: [],
    };
    try {
      if (onFlush && !(await onFlush())) {
        setError(t("Save your current chapter before publishing."));
        return;
      }
      const book = await sagarnetRequest<RemoteOriginalBook>("original_prepare", {
        project: project.id,
        public: bookPublic,
        epub_downloads: epubDownloads,
        kfx_downloads: kfxDownloads,
        cover_sha256: loadCoverHash(host, project.id),
      });
      setRemote(book);
      saveCoverHash(host, project.id, book.cover_sha256 ?? null);
      if (book.cover_error) setCoverError(book.cover_error);
      const existing = new Map(
        book.chapters.map((chapter) => [chapter.client_chapter_id, chapter]),
      );
      const total = chapters.length + (removeMissing ? missing.length : 0);
      setProgress({ done: 0, total });
      let done = 0;
      for (const [position, chapter] of chapters.entries()) {
        if (stopRequested.current) break;
        try {
          const upload = await sagarnetRequest<UploadResult>("original_upload_chapter", {
            project: project.id,
            book: book.id,
            local_chapter: chapter.id,
            position,
            public: chapterPublic[chapter.id] ?? false,
            remote: existing.get(chapter.id) ?? null,
          });
          result[upload.status] += 1;
        } catch (cause) {
          const failure = toCommandError(cause);
          if (failure.code === "sharing_unauthorized") throw failure;
          result.failures.push({ title: chapter.title, message: failure.message });
        }
        done += 1;
        setProgress({ done, total });
      }
      if (removeMissing && !stopRequested.current) {
        for (const chapter of book.chapters) {
          if (chapter.client_chapter_id && localIds.has(chapter.client_chapter_id))
            continue;
          if (stopRequested.current) break;
          try {
            await sagarnetRequest("original_delete_chapter", {
              chapter: chapter.id,
              revision: chapter.revision,
            });
            result.removed += 1;
          } catch (cause) {
            result.failures.push({
              title: chapter.title,
              message: toCommandError(cause).message,
            });
          }
          done += 1;
          setProgress({ done, total });
        }
      }
      setSummary(result);
      await loadStatus();
    } catch (cause) {
      const failure = toCommandError(cause);
      setError(failure.message);
      if (failure.code === "sharing_unauthorized") setPhase({ kind: "signed-out" });
      if (result.uploaded || result.unchanged || result.failures.length)
        setSummary(result);
    } finally {
      setProgress(null);
      setBusy(false);
    }
  }

  async function deleteBook() {
    if (!remote) return;
    setBusy(true);
    setError(null);
    setSummary(null);
    try {
      await sagarnetRequest("original_delete_book", { book: remote.id });
      applyRemote(null);
      setConfirmingDelete(false);
    } catch (cause) {
      setError(toCommandError(cause).message);
    } finally {
      setBusy(false);
    }
  }

  function setAll(isPublic: boolean) {
    setChapterPublic(
      Object.fromEntries(chapters.map((chapter) => [chapter.id, isPublic])),
    );
  }

  const publicCount = chapters.filter((chapter) => chapterPublic[chapter.id]).length;

  function chapterStatus(chapter: ChapterSummary) {
    const copy = remoteByClient.get(chapter.id);
    if (!copy) return t("Not on SagarNet");
    return copy.visibility === "public"
      ? t("On SagarNet · public")
      : t("On SagarNet · private");
  }

  return (
    <div
      className={
        embedded ? "publish-original publish-original--embedded" : "publish-original"
      }
    >
      <p className="dialog__muted">
        {t(
          "Publish this book on SagarNet for others to read. You decide whether the book and each chapter is public or private. Readers see a chapter only while both the book and the chapter are public. Only saved chapter text and the title, author, description and cover from Book Settings are sent.",
        )}
      </p>
      {error ? <StatusNotice kind="error">{error}</StatusNotice> : null}

      {phase.kind === "loading" ? (
        <StatusNotice kind="loading">{phase.label}</StatusNotice>
      ) : null}

      {phase.kind === "unavailable" ? (
        <StatusNotice kind="error">
          {t("SagarNet sharing is not set up in this version of Sagar.")}
        </StatusNotice>
      ) : null}

      {phase.kind === "signed-out" ? (
        <div className="publish-original__account">
          <span>{t("Sign in to SagarNet to publish this book.")}</span>
          <button
            type="button"
            className="btn btn--primary"
            data-autofocus
            onClick={() => void connect(true)}
          >
            <Icon name="user" />
            {t("Sign in")}
          </button>
        </div>
      ) : null}

      {phase.kind === "ready" && account ? (
        <>
          <div className="publish-original__account">
            <span>
              {t("Signed in as")} <strong>{account.name ?? account.email}</strong>
            </span>
            {remote?.web_url ? (
              <button
                type="button"
                className="btn btn--small"
                onClick={() => remote.web_url && void openUrl(remote.web_url)}
              >
                <Icon name="globe" />
                {t("View on SagarNet")}
              </button>
            ) : null}
          </div>

          <fieldset className="publish-original__visibility" disabled={busy}>
            <legend>{t("Book visibility")}</legend>
            <label>
              <input
                type="radio"
                name="publish-original-book-visibility"
                checked={!bookPublic}
                onChange={() => setBookPublic(false)}
              />
              <Icon name="lock" />
              {t("Private — only you can see it")}
            </label>
            <label>
              <input
                type="radio"
                name="publish-original-book-visibility"
                checked={bookPublic}
                onChange={() => setBookPublic(true)}
              />
              <Icon name="globe" />
              {t("Public — anyone can read its public chapters")}
            </label>
          </fieldset>

          <fieldset className="publish-original__visibility" disabled={busy}>
            <legend>{t("Downloads")}</legend>
            <label>
              <input
                type="checkbox"
                checked={epubDownloads}
                onChange={(event) => setEpubDownloads(event.target.checked)}
              />
              <Icon name="download" />
              {t("Readers can download EPUB")}
              {remote?.epub_downloads_enabled &&
              remote.epub_download_count !== undefined ? (
                <span className="dialog__muted">
                  {fill(t("· {count} downloads"), { count: remote.epub_download_count })}
                </span>
              ) : null}
            </label>
            <label>
              <input
                type="checkbox"
                checked={kfxDownloads}
                onChange={(event) => setKfxDownloads(event.target.checked)}
              />
              <Icon name="download" />
              {t("Readers can download KFX (Kindle)")}
              {remote?.kfx_downloads_enabled &&
              remote.kfx_download_count !== undefined ? (
                <span className="dialog__muted">
                  {fill(t("· {count} downloads"), { count: remote.kfx_download_count })}
                </span>
              ) : null}
            </label>
            <p className="dialog__muted">
              {t(
                "Downloads include only public chapters. Turning a format off removes its file from SagarNet.",
              )}
            </p>
          </fieldset>

          <div className="publish-original__chapters-header">
            <h3 id="publish-original-chapters">
              {t("Chapters")}{" "}
              <span className="dialog__muted">
                {fill(t("{public} of {total} public"), {
                  public: publicCount,
                  total: chapters.length,
                })}
              </span>
            </h3>
            <div className="button-row">
              <button
                type="button"
                className="btn btn--small"
                disabled={busy}
                onClick={() => setAll(true)}
              >
                <Icon name="globe" />
                {t("All public")}
              </button>
              <button
                type="button"
                className="btn btn--small"
                disabled={busy}
                onClick={() => setAll(false)}
              >
                <Icon name="lock" />
                {t("All private")}
              </button>
            </div>
          </div>
          <ol
            className="publish-original__chapters"
            aria-labelledby="publish-original-chapters"
          >
            {chapters.map((chapter, index) => (
              <li key={chapter.id}>
                <label>
                  <input
                    type="checkbox"
                    checked={chapterPublic[chapter.id] ?? false}
                    disabled={busy}
                    onChange={(event) =>
                      setChapterPublic((current) => ({
                        ...current,
                        [chapter.id]: event.target.checked,
                      }))
                    }
                  />
                  <span className="publish-original__number">{index + 1}</span>
                  <span className="publish-original__title">{chapter.title}</span>
                  <span className="publish-original__status">
                    {chapterStatus(chapter)}
                  </span>
                </label>
              </li>
            ))}
          </ol>
          <p className="dialog__muted">
            {t("A checked chapter is public. Empty chapters are not published.")}
          </p>

          {missing.length > 0 ? (
            <label className="publish-original__option">
              <input
                type="checkbox"
                checked={removeMissing}
                disabled={busy}
                onChange={(event) => setRemoveMissing(event.target.checked)}
              />
              {fill(
                t(
                  "Also remove {count} chapters from SagarNet that are no longer in this book",
                ),
                { count: missing.length },
              )}
            </label>
          ) : null}

          {coverError ? (
            <StatusNotice kind="info">
              {t("The cover was not uploaded:")} {coverError}
            </StatusNotice>
          ) : null}

          {progress ? (
            <StatusNotice kind="loading">
              {fill(t("Publishing {done} of {total}…"), {
                done: progress.done,
                total: progress.total,
              })}
            </StatusNotice>
          ) : null}

          {summary ? (
            <StatusNotice kind={summary.failures.length ? "error" : "success"}>
              {fill(
                t(
                  "Published {uploaded}, unchanged {unchanged}, empty {empty}, removed {removed}.",
                ),
                {
                  uploaded: summary.uploaded,
                  unchanged: summary.unchanged,
                  empty: summary.empty,
                  removed: summary.removed,
                },
              )}
              {summary.failures.length ? (
                <ul className="publish-original__failures">
                  {summary.failures.map((failure) => (
                    <li key={failure.title}>
                      <strong>{failure.title}</strong>: {failure.message}
                    </li>
                  ))}
                </ul>
              ) : null}
            </StatusNotice>
          ) : null}

          {confirmingDelete && remote ? (
            <div className="publish-original__confirm" role="alert">
              <span>
                {t(
                  "Remove this book and all its chapters from SagarNet? Readers lose access. Your book in Sagar is not changed.",
                )}
              </span>
              <div className="button-row">
                <button
                  type="button"
                  className="btn"
                  disabled={busy}
                  onClick={() => setConfirmingDelete(false)}
                >
                  <Icon name="close" />
                  {t("Cancel")}
                </button>
                <button
                  type="button"
                  className="btn btn--danger"
                  disabled={busy}
                  onClick={() => void deleteBook()}
                >
                  <Icon name="trash" />
                  {busy ? t("Removing…") : t("Remove from SagarNet")}
                </button>
              </div>
            </div>
          ) : null}

          <div className={embedded ? undefined : "settings-footer"}>
            <div className="settings-footer__actions">
              {remote ? (
                <button
                  type="button"
                  className="btn btn--danger"
                  disabled={busy || confirmingDelete}
                  onClick={() => setConfirmingDelete(true)}
                >
                  <Icon name="trash" />
                  {t("Remove from SagarNet")}
                </button>
              ) : (
                <span />
              )}
              <div className="button-row">
                {busy && progress ? (
                  <button
                    type="button"
                    className="btn"
                    onClick={() => {
                      stopRequested.current = true;
                    }}
                  >
                    <Icon name="stop" />
                    {t("Stop")}
                  </button>
                ) : onClose ? (
                  <button type="button" className="btn" disabled={busy} onClick={onClose}>
                    <Icon name="close" />
                    {t("Close")}
                  </button>
                ) : null}
                <button
                  type="button"
                  className="btn btn--primary"
                  disabled={busy || chapters.length === 0}
                  onClick={() => void publish()}
                >
                  <Icon name="cloudUpload" />
                  {busy && progress
                    ? t("Publishing…")
                    : remote
                      ? t("Update on SagarNet")
                      : t("Publish")}
                </button>
              </div>
            </div>
          </div>
        </>
      ) : null}
    </div>
  );
}
