import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../../components/Icon";
import { Splitter } from "../../components/Splitter";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";
import { formatDirection, languageName } from "../../lib/languages";
import {
  loadRightSidebarTab,
  loadRightSidebarWidth,
  loadScrollSync,
  loadSidebarWidth,
  loadSourceWidth,
  type RightSidebarTab,
  saveRightSidebarTab,
  saveRightSidebarWidth,
  saveScrollSync,
  saveSidebarWidth,
  saveSourceWidth,
} from "../../lib/prefs";
import {
  addBookChapter,
  deleteBookChapter,
  getChapter,
  getLastChapter,
  getProject,
  listChapters,
  moveBookChapter,
  renameBookChapter,
} from "../../lib/tauri/commands";
import { CommandError } from "../../lib/tauri/errors";
import type { ChapterContent } from "../../types/chapter";
import type {
  ChapterChange,
  ChapterSummary,
  ImportWarning,
  ProjectSummary,
} from "../../types/project";
import { ChapterTitleDialog, DeleteChapterDialog } from "../chapters/ChapterDialogs";
import { ChapterPicker } from "../chapters/ChapterPicker";
import { type ChapterManagement, ChapterSidebar } from "../chapters/ChapterSidebar";
import { BookExportMenu } from "../export/BookExportMenu";
import { SourcePane } from "../reader/SourcePane";
import { PublishOriginalDialog } from "../sagarnet/PublishOriginalDialog";
import { UploadAllBar } from "../sagarnet/UploadAllBar";
import { isUploadActive, useUploadAll } from "../sagarnet/uploadAll";
import { AiBackgroundBar } from "../translator/AiBackgroundBar";
import { useAiBatch } from "../translator/aiBatch";
import { BatchTranslationBar } from "../translator/BatchTranslationBar";
import { hasContent, plainFragment } from "../translator/richText";
import { type InsertImage, TargetPane } from "../translator/TargetPane";
import { useChapterEditor } from "../translator/useChapterEditor";
import { BookSettingsDialog } from "./BookSettingsDialog";
import type { ChatBridge } from "./ChatPanel";
import { LanguageDialog } from "./LanguageDialog";
import { PaneVisibilityMenu } from "./PaneVisibilityMenu";
import { ReadingControls } from "./ReadingControls";
import { RightSidebar } from "./RightSidebar";
import {
  type Discovery,
  matchOpenedProject,
  SharingDialog,
  type SharingMode,
} from "./SharingDialog";
import { useSyncedScroll } from "./useSyncedScroll";

type ProjectState =
  | { status: "loading" }
  | { status: "ready"; project: ProjectSummary; chapters: ChapterSummary[] }
  | { status: "error"; message: string };

type ContentState =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "ready"; content: ChapterContent }
  | { status: "error"; message: string };

type WorkspaceFrameProps = {
  projectId: string;
  importWarnings: ImportWarning[];
  onBackToLibrary: () => void;
};

const SAVE_LABEL: Record<string, string> = {
  saved: "Saved",
  unsaved: "Unsaved changes",
  saving: "Saving…",
  error: "Couldn't save · see chapter",
};

export function WorkspaceFrame({
  projectId,
  importWarnings,
  onBackToLibrary,
}: WorkspaceFrameProps) {
  const { t } = useTranslation();
  const [projectState, setProjectState] = useState<ProjectState>({
    status: "loading",
  });
  const [activeChapterId, setActiveChapterId] = useState<string | null>(null);
  const [contentState, setContentState] = useState<ContentState>({
    status: "idle",
  });
  const [warningsVisible, setWarningsVisible] = useState(importWarnings.length > 0);
  const [sidebarWidth, setSidebarWidth] = useState(loadSidebarWidth);
  const [sourceWidth, setSourceWidth] = useState(loadSourceWidth);
  const [scrollSyncEnabled, setScrollSyncEnabled] = useState(loadScrollSync);
  const [sidebarVisible, setSidebarVisible] = useState(false);
  const [visiblePanes, setVisiblePanes] = useState({
    original: true,
    translation: true,
  });
  const [readingPane, setReadingPane] = useState<"original" | "translation" | null>(null);
  const [chapterSwitching, setChapterSwitching] = useState(false);
  const [readingNavigationFailed, setReadingNavigationFailed] = useState(false);
  const [langOpen, setLangOpen] = useState(false);
  const [bookSettingsOpen, setBookSettingsOpen] = useState(false);
  const [sharingOpen, setSharingOpen] = useState<SharingMode | null>(null);
  const [publishOpen, setPublishOpen] = useState(false);
  // SagarNet handles one request at a time, so sharing waits for Upload all.
  const uploadingAll = isUploadActive(useUploadAll().upload);
  const [sharingMatch, setSharingMatch] = useState<Discovery | null>(null);
  const [sharingResult, setSharingResult] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    setSharingMatch(null);
    void matchOpenedProject(projectId)
      .then((result) => {
        if (current) setSharingMatch(result);
      })
      .catch(() => {
        // Discovery is optional. Local work remains available when offline.
      });
    return () => {
      current = false;
    };
  }, [projectId]);
  const [aiChapterId, setAiChapterId] = useState<string | null>(null);
  const readingRef = useRef<HTMLDivElement>(null);
  const workspaceRef = useRef<HTMLDivElement>(null);
  const readingReturnFocus = useRef<HTMLElement | null>(null);
  const chapterSwitchingRef = useRef(false);
  const loadSequence = useRef(0);
  const contentRef = useRef<ChapterContent | null>(null);
  const sourceScrollRef = useRef<HTMLDivElement | null>(null);
  const targetScrollRef = useRef<HTMLDivElement | null>(null);
  const [chapterDialog, setChapterDialog] = useState<
    | { kind: "add" }
    | { kind: "rename"; chapter: ChapterSummary }
    | { kind: "delete"; chapter: ChapterSummary }
    | null
  >(null);
  const [chapterBusy, setChapterBusy] = useState(false);
  const [chapterError, setChapterError] = useState<string | null>(null);
  const authoring =
    projectState.status === "ready" && projectState.project.kind === "original";
  // The user enters the original of this book, so its pane is an editor too.
  const customTranslation =
    projectState.status === "ready" && projectState.project.kind === "custom_translation";
  // A book written in Sagar has no original text, so only the editor shows.
  const panes = authoring ? { original: false, translation: true } : visiblePanes;
  const bothPanesVisible = panes.original && panes.translation;

  const loadChapter = useCallback(
    (chapterId: string) => {
      const sequence = ++loadSequence.current;
      setContentState({ status: "loading" });
      getChapter(projectId, chapterId)
        .then((content) => {
          if (sequence !== loadSequence.current) return;
          contentRef.current = content;
          setContentState({ status: "ready", content });
        })
        .catch((error: unknown) => {
          if (sequence !== loadSequence.current) return;
          contentRef.current = null;
          setContentState({
            status: "error",
            message:
              error instanceof Error ? error.message : "The chapter could not be loaded.",
          });
        });
    },
    [projectId],
  );

  useEffect(() => {
    let cancelled = false;
    setProjectState({ status: "loading" });
    Promise.all([
      getProject(projectId),
      listChapters(projectId),
      getLastChapter(projectId),
    ])
      .then(([project, chapters, lastChapterId]) => {
        if (cancelled) {
          return;
        }
        setProjectState({ status: "ready", project, chapters });
        if (project.kind !== "translation") setSidebarVisible(true);
        const initial =
          lastChapterId && chapters.some((chapter) => chapter.id === lastChapterId)
            ? lastChapterId
            : (chapters[0]?.id ?? null);
        setActiveChapterId(initial);
        if (initial !== null) {
          loadChapter(initial);
        } else {
          setContentState({ status: "idle" });
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          setProjectState({
            status: "error",
            message:
              error instanceof Error ? error.message : "The project could not be loaded.",
          });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [loadChapter, projectId]);

  const loadedContent = contentState.status === "ready" ? contentState.content : null;
  const editor = useChapterEditor(loadedContent);
  const sourceEditor = useChapterEditor(loadedContent, "source");
  const flushTranslation = editor.flushAll;
  const flushSource = sourceEditor.flushAll;
  /** Saves both sides of the chapter; false if either could not be saved. */
  const flushAll = useCallback(async () => {
    const saved = await Promise.all([flushSource(), flushTranslation()]);
    return saved.every(Boolean);
  }, [flushSource, flushTranslation]);
  const saveIndicator =
    (["error", "saving", "unsaved"] as const).find(
      (state) => editor.indicator === state || sourceEditor.indicator === state,
    ) ?? "saved";

  // "Translate all chapters" saves drafts in the background: refresh chapter
  // progress, and reload the open chapter when it received a result and has
  // no unsaved edits of its own.
  const { saved: batchSaved } = useAiBatch();
  const editorRef = useRef(editor);
  editorRef.current = editor;
  const activeChapterRef = useRef(activeChapterId);
  activeChapterRef.current = activeChapterId;
  // Chat reads the live draft and applies a revised chapter through the same
  // autosave path as typing; the mounted editor refreshes from the draft.
  const chatBridge = useMemo<ChatBridge>(
    () => ({
      getDraft: (chapterId) => {
        const draft = editorRef.current.draft;
        if (!draft || draft.chapterId !== chapterId || draft.conflict) return null;
        return draft.html;
      },
      applyDraft: (chapterId, html) => {
        const current = editorRef.current;
        const draft = current.draft;
        if (!draft || draft.chapterId !== chapterId)
          return "Open this chapter to apply the change.";
        if (draft.conflict || current.appending)
          return "This chapter can’t be edited right now.";
        current.setHtml(html);
        return null;
      },
    }),
    [],
  );
  useEffect(() => {
    if (!batchSaved) return;
    let current = true;
    void listChapters(projectId)
      .then((chapters) => {
        if (current)
          setProjectState((state) =>
            state.status === "ready" ? { ...state, chapters } : state,
          );
      })
      .catch(() => {
        // Progress refreshes on the next chapter load.
      });
    const draft = editorRef.current.draft;
    if (
      batchSaved.chapterId === activeChapterRef.current &&
      draft?.chapterId === batchSaved.chapterId &&
      !draft.dirty &&
      !editorRef.current.appending
    ) {
      if (!customTranslation) loadChapter(batchSaved.chapterId);
      else {
        // Keep both editors open: the user may be typing the next original.
        const sequence = loadSequence.current;
        void getChapter(projectId, batchSaved.chapterId)
          .then((content) => {
            const open = editorRef.current.draft;
            if (
              sequence !== loadSequence.current ||
              open?.chapterId !== content.chapterId ||
              open.dirty
            )
              return;
            contentRef.current = content;
            setContentState({ status: "ready", content });
          })
          .catch(() => {
            // The saved translation shows when the chapter is next opened.
          });
      }
    }
    return () => {
      current = false;
    };
  }, [batchSaved, customTranslation, loadChapter, projectId]);

  useSyncedScroll(
    sourceScrollRef,
    targetScrollRef,
    activeChapterId,
    scrollSyncEnabled && bothPanesVisible && !readingPane,
    scrollSyncEnabled,
  );

  const toggleScrollSync = useCallback(() => {
    setScrollSyncEnabled((current) => {
      const next = !current;
      saveScrollSync(next);
      return next;
    });
  }, []);

  const togglePaneVisibility = useCallback((pane: "original" | "translation") => {
    setVisiblePanes((current) => {
      const otherPane = pane === "original" ? "translation" : "original";
      if (current[pane] && !current[otherPane]) {
        return current;
      }
      return { ...current, [pane]: !current[pane] };
    });
  }, []);

  const enterReadingMode = useCallback(
    (pane: "original" | "translation", trigger: HTMLElement) => {
      readingReturnFocus.current = trigger;
      setReadingNavigationFailed(false);
      setReadingPane(pane);
    },
    [],
  );

  const closeReadingMode = useCallback(() => {
    setReadingNavigationFailed(false);
    setReadingPane(null);
  }, []);

  useEffect(() => {
    if (readingPane) {
      return;
    }
    const target = readingReturnFocus.current;
    readingReturnFocus.current = null;
    if (target) {
      const frame = requestAnimationFrame(() => {
        const destination =
          target.isConnected && !target.matches(":disabled")
            ? target
            : workspaceRef.current?.querySelector<HTMLElement>(
                ".workspace__toolbar button:not(:disabled)",
              );
        destination?.focus({ preventScroll: true });
      });
      return () => cancelAnimationFrame(frame);
    }
  }, [readingPane]);

  const readyChapterId =
    contentState.status === "ready" ? contentState.content.chapterId : null;
  useEffect(() => {
    if (!readingPane || !readyChapterId) return;
    const frame = requestAnimationFrame(() => {
      workspaceRef.current
        ?.querySelector<HTMLElement>("[data-reading-content]")
        ?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [readingPane, readyChapterId]);

  const selectChapter = useCallback(
    (chapterId: string) => {
      if (chapterId === activeChapterId || chapterSwitchingRef.current) {
        return;
      }
      // Flush pending writes before navigation; keep the current chapter if
      // saving fails so work is never silently discarded.
      chapterSwitchingRef.current = true;
      setChapterSwitching(true);
      setReadingNavigationFailed(false);
      void flushAll()
        .then((ok) => {
          if (!ok) {
            setReadingNavigationFailed(true);
            return;
          }
          setActiveChapterId(chapterId);
          loadChapter(chapterId);
        })
        .catch(() => setReadingNavigationFailed(true))
        .finally(() => {
          chapterSwitchingRef.current = false;
          setChapterSwitching(false);
        });
    },
    [activeChapterId, flushAll, loadChapter],
  );

  const reloadAfterConflict = useCallback(() => {
    if (activeChapterId === null) return;
    // Reloading replaces both sides; save the one without the conflict first.
    void flushAll().finally(() => loadChapter(activeChapterId));
  }, [activeChapterId, flushAll, loadChapter]);

  // The AI dialog follows the active chapter; opening it for another chapter
  // switches to that chapter first.
  const openAiForChapter = useCallback(
    (chapterId: string) => {
      if (chapterId === activeChapterId) {
        // AI reads the saved original.
        void flushSource().then((ok) => {
          if (ok) setAiChapterId(chapterId);
        });
        return;
      }
      void flushAll().then((ok) => {
        if (!ok) return;
        setActiveChapterId(chapterId);
        loadChapter(chapterId);
        setAiChapterId(chapterId);
      });
    },
    [activeChapterId, flushAll, flushSource, loadChapter],
  );

  useEffect(() => {
    if (aiChapterId && aiChapterId !== activeChapterId) setAiChapterId(null);
  }, [activeChapterId, aiChapterId]);

  // Cmd/Ctrl+S flushes pending saves and shows the real result.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
        event.preventDefault();
        void flushAll();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [flushAll]);

  const persistSidebar = useCallback((value: number) => {
    setSidebarWidth(value);
    saveSidebarWidth(value);
  }, []);

  const [rightOpen, setRightOpen] = useState(false);
  const [rightTab, setRightTab] = useState<RightSidebarTab>(loadRightSidebarTab);
  const [rightWidth, setRightWidth] = useState(loadRightSidebarWidth);
  const insertImageRef = useRef<InsertImage | null>(null);
  const rightToggleRef = useRef<HTMLButtonElement>(null);
  const persistRightWidth = useCallback((value: number) => {
    setRightWidth(value);
    saveRightSidebarWidth(value);
  }, []);
  const changeRightTab = useCallback((tab: RightSidebarTab) => {
    setRightTab(tab);
    saveRightSidebarTab(tab);
  }, []);

  const persistSource = useCallback((value: number) => {
    setSourceWidth(value);
    saveSourceWidth(value);
  }, []);

  /** Applies a chapter change from the backend and opens `next` if given. */
  const applyChapterChange = useCallback(
    (change: ChapterChange, open: string | null) => {
      setProjectState((state) =>
        state.status === "ready" ? { ...state, chapters: change.chapters } : state,
      );
      if (open && open !== activeChapterId) {
        setActiveChapterId(open);
        loadChapter(open);
      }
    },
    [activeChapterId, loadChapter],
  );

  const runChapterChange = useCallback(async (task: () => Promise<void>) => {
    setChapterBusy(true);
    setChapterError(null);
    try {
      await task();
    } finally {
      setChapterBusy(false);
    }
  }, []);

  const chapterManagement: ChapterManagement | undefined =
    authoring || customTranslation
      ? {
          busy: chapterBusy || chapterSwitching,
          onAdd: () => setChapterDialog({ kind: "add" }),
          onRename: (chapter) => setChapterDialog({ kind: "rename", chapter }),
          onDelete: (chapter) => setChapterDialog({ kind: "delete", chapter }),
          onMove: (chapter, offset) => {
            void runChapterChange(async () => {
              try {
                const change = await moveBookChapter(projectId, chapter.id, offset);
                applyChapterChange(change, null);
              } catch (error) {
                setChapterError(
                  error instanceof CommandError
                    ? error.message
                    : t("The chapter could not be moved."),
                );
              }
            });
          },
        }
      : undefined;

  const chapters = projectState.status === "ready" ? projectState.chapters : [];
  const project = projectState.status === "ready" ? projectState.project : null;
  const content = loadedContent;
  const activeIndex = chapters.findIndex((chapter) => chapter.id === activeChapterId);
  const activeChapter = chapters[activeIndex] ?? null;
  const previousChapter = activeIndex > 0 ? chapters[activeIndex - 1] : undefined;
  const nextChapter = activeIndex >= 0 ? chapters[activeIndex + 1] : undefined;
  const chapterNavigationBusy = chapterSwitching || contentState.status === "loading";
  const panesWidth =
    readingRef.current?.parentElement?.getBoundingClientRect().width || 1125;
  const defaultSourceWidth = Math.min(
    1400,
    Math.max(320, Math.round((panesWidth - 5) / 2)),
  );

  return (
    <div
      ref={workspaceRef}
      className={`workspace${readingPane ? " workspace--reading" : ""}`}
    >
      <header className="workspace__toolbar">
        <button
          type="button"
          className="icon-button"
          aria-label={t("Back to library")}
          title={t("Back to library")}
          onClick={() => {
            void flushAll().then((ok) => {
              if (ok) onBackToLibrary();
            });
          }}
        >
          <Icon name="back" />
        </button>
        <p className="workspace__book">
          <span className="workspace__book-title">{project?.title ?? t("Loading…")}</span>
        </p>
        <div className="workspace__chapterbar">
          <button
            type="button"
            className="icon-button"
            aria-label={t("Chapters")}
            title={t("Toggle chapter sidebar")}
            aria-expanded={sidebarVisible}
            onClick={() => setSidebarVisible(!sidebarVisible)}
          >
            <Icon name="sidebar" />
          </button>
          <ChapterPicker
            chapters={chapters}
            chapterId={activeChapterId}
            disabled={!chapters.length || chapterNavigationBusy}
            onSelect={selectChapter}
          />
          <div className="workspace__chapter-actions">
            <button
              type="button"
              className="icon-button"
              aria-label={t("Previous chapter")}
              title={t("Previous chapter")}
              disabled={!previousChapter || chapterNavigationBusy}
              onClick={() => {
                if (previousChapter) selectChapter(previousChapter.id);
              }}
            >
              <Icon name="left" />
            </button>
            <button
              type="button"
              className="icon-button"
              aria-label={t("Next chapter")}
              title={t("Next chapter")}
              disabled={!nextChapter || chapterNavigationBusy}
              onClick={() => {
                if (nextChapter) selectChapter(nextChapter.id);
              }}
            >
              <Icon name="right" />
            </button>
          </div>
        </div>
        <span
          className={`workspace__save workspace__save--${saveIndicator}`}
          role="status"
          aria-live="polite"
        >
          {t(SAVE_LABEL[saveIndicator])}
        </span>
        {project ? (
          <BookExportMenu
            project={project}
            onFlushSaves={flushAll}
            disabled={projectState.status !== "ready"}
          />
        ) : null}
        {authoring ? null : (
          <button
            type="button"
            className="icon-button"
            aria-label={
              scrollSyncEnabled ? t("Unlink pane scrolling") : t("Link pane scrolling")
            }
            title={
              scrollSyncEnabled
                ? t("Unlink scrolling (panes scroll independently)")
                : t("Link scrolling (panes scroll together)")
            }
            aria-pressed={scrollSyncEnabled}
            onClick={toggleScrollSync}
          >
            <Icon name="scrollSync" />
          </button>
        )}
        <button
          type="button"
          className="icon-button"
          aria-label={t("Book settings")}
          title={t("Book metadata and AI instructions")}
          disabled={!project}
          onClick={() => setBookSettingsOpen(true)}
        >
          <Icon name="settings" />
        </button>
        {authoring ? (
          <button
            type="button"
            className="icon-button"
            aria-label={t("Publish to SagarNet")}
            title={t("Publish to SagarNet")}
            aria-haspopup="dialog"
            disabled={!project}
            onClick={() => setPublishOpen(true)}
          >
            <Icon name="cloudUpload" />
          </button>
        ) : (
          <button
            type="button"
            className="icon-button"
            aria-label="Upload to SagarNet"
            title={
              uploadingAll
                ? "Upload to SagarNet · wait for Upload all to finish"
                : sharingMatch?.match.exact.length
                  ? "Upload to SagarNet · this book is on SagarNet"
                  : "Upload to SagarNet"
            }
            disabled={!project || uploadingAll}
            onClick={() => setSharingOpen("submit")}
          >
            <Icon name="cloudUpload" />
          </button>
        )}
        {authoring ? null : (
          <button
            type="button"
            className="icon-button"
            aria-label="Download from SagarNet"
            title={
              uploadingAll
                ? "Download from SagarNet · wait for Upload all to finish"
                : "Download from SagarNet"
            }
            disabled={!project || uploadingAll}
            onClick={() => setSharingOpen("browse")}
          >
            <Icon name="cloudDownload" />
          </button>
        )}
        <button
          type="button"
          className="icon-button"
          aria-label={t("Resources, names and chat")}
          title={t("Resources, names and chat")}
          aria-expanded={rightOpen}
          aria-controls="workspace-right-sidebar"
          ref={rightToggleRef}
          disabled={!project}
          onClick={() => setRightOpen((open) => !open)}
        >
          <Icon name="panelRight" />
        </button>
        {authoring ? null : (
          <PaneVisibilityMenu visible={visiblePanes} onToggle={togglePaneVisibility} />
        )}
      </header>

      {projectState.status === "loading" ? (
        <div className="workspace__notice">
          <StatusNotice kind="loading">{t("Loading project…")}</StatusNotice>
        </div>
      ) : null}
      {projectState.status === "error" ? (
        <div className="workspace__notice">
          <StatusNotice kind="error" onRetry={onBackToLibrary}>
            {projectState.message}
          </StatusNotice>
        </div>
      ) : null}

      <AiBackgroundBar onOpenChapter={openAiForChapter} />
      <BatchTranslationBar projectId={projectId} />
      <UploadAllBar projectId={projectId} />

      {warningsVisible && importWarnings.length > 0 ? (
        <section className="panel workspace__warnings" aria-label={t("Import notes")}>
          <div className="panel__header">
            <h2 className="panel__heading">{t("Import notes")}</h2>
            <button
              type="button"
              className="btn"
              onClick={() => setWarningsVisible(false)}
            >
              <Icon name="close" />
              {t("Dismiss")}
            </button>
          </div>
          <ul className="warning-list">
            {importWarnings.map((warning, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: static per-import list
              <li key={`${warning.code}-${index}`} className="warning-list__item">
                {warning.location ? (
                  <strong className="warning-list__location">{warning.location}</strong>
                ) : null}
                <span>{warning.message}</span>
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      <div className="workspace__body">
        {sidebarVisible ? (
          <>
            <div className="workspace__sidebar" style={{ width: sidebarWidth }}>
              <ChapterSidebar
                chapters={chapters}
                activeChapterId={activeChapterId}
                chapterStatusOverride={editor.chapterStatus}
                onSelect={selectChapter}
                manage={chapterManagement}
              />
            </div>
            <Splitter
              label="Resize chapters sidebar"
              orientation="vertical"
              value={sidebarWidth}
              min={200}
              max={360}
              onChange={persistSidebar}
            />
          </>
        ) : null}
        <div className="workspace__panes">
          <div
            ref={readingRef}
            className="workspace__reading"
            hidden={!panes.original || readingPane === "translation"}
            style={
              bothPanesVisible && !readingPane && sourceWidth > 0
                ? { flex: `0 0 clamp(220px, ${sourceWidth}px, calc(100% - 245px))` }
                : undefined
            }
          >
            {customTranslation ? (
              <TargetPane
                side="source"
                projectId={projectId}
                content={content}
                loading={contentState.status === "loading"}
                error={contentState.status === "error" ? contentState.message : null}
                onRetry={reloadAfterConflict}
                onReloadAfterConflict={reloadAfterConflict}
                editor={sourceEditor}
                scrollRef={sourceScrollRef}
                immersive={readingPane === "original"}
                onEnterReadingMode={(trigger) => enterReadingMode("original", trigger)}
                aiOpen={false}
                onOpenAi={() => {}}
                onCloseAi={() => {}}
                sourceLanguage={project?.sourceLanguage}
              />
            ) : (
              <SourcePane
                content={content}
                loading={contentState.status === "loading"}
                error={contentState.status === "error" ? contentState.message : null}
                onRetry={reloadAfterConflict}
                immersive={readingPane === "original"}
                onEnterReadingMode={(trigger) => enterReadingMode("original", trigger)}
                scrollRef={sourceScrollRef}
              />
            )}
          </div>
          {bothPanesVisible && !readingPane ? (
            <Splitter
              label="Resize source and translation panes"
              orientation="vertical"
              value={sourceWidth === 0 ? defaultSourceWidth : sourceWidth}
              min={320}
              max={1400}
              onChange={persistSource}
            />
          ) : null}
          <div
            className="workspace__translation"
            hidden={!panes.translation || readingPane === "original"}
          >
            <TargetPane
              projectId={projectId}
              content={content}
              loading={contentState.status === "loading"}
              error={contentState.status === "error" ? contentState.message : null}
              onRetry={reloadAfterConflict}
              onReloadAfterConflict={reloadAfterConflict}
              editor={editor}
              scrollRef={targetScrollRef}
              immersive={readingPane === "translation"}
              onEnterReadingMode={(trigger) => enterReadingMode("translation", trigger)}
              aiOpen={aiChapterId !== null && aiChapterId === content?.chapterId}
              onOpenAi={() => {
                if (content) openAiForChapter(content.chapterId);
              }}
              onCloseAi={() => setAiChapterId(null)}
              authoring={authoring}
              aiBlockedReason={
                customTranslation && !hasContent(sourceEditor.draft?.html ?? "")
                  ? t("Add the original text first, then translate it with AI.")
                  : undefined
              }
              insertImageRef={insertImageRef}
            />
          </div>
        </div>
        {rightOpen && !readingPane ? (
          <>
            <Splitter
              label="Resize sidebar"
              orientation="vertical"
              value={rightWidth}
              min={240}
              max={480}
              invert
              onChange={persistRightWidth}
            />
            <div
              id="workspace-right-sidebar"
              className="workspace__right"
              style={{ width: rightWidth }}
            >
              <RightSidebar
                projectId={projectId}
                chapterId={content?.chapterId ?? null}
                chapterHref={content?.resourceHref ?? null}
                chatBridge={chatBridge}
                namesRefreshKey={bookSettingsOpen}
                tab={rightTab}
                onTabChange={changeRightTab}
                onClose={() => {
                  setRightOpen(false);
                  rightToggleRef.current?.focus();
                }}
                onInsertImage={(src, alt) =>
                  insertImageRef.current
                    ? insertImageRef.current(src, alt)
                    : t("Open a chapter to insert images.")
                }
              />
            </div>
          </>
        ) : null}
      </div>

      <footer className="workspace__status">
        {activeChapter ? (
          <>
            <span>
              {t("Chapter")} {activeChapter.spineIndex + 1} {t("of")} {chapters.length}
            </span>
            <span>
              {editor.draft?.status === "reviewed"
                ? authoring
                  ? t("Chapter complete")
                  : t("Chapter reviewed")
                : editor.draft?.status === "skipped"
                  ? t("Original chapter retained")
                  : editor.draft?.status === "draft"
                    ? t("Chapter draft")
                    : t("Ready to write")}
            </span>
          </>
        ) : (
          <span>{t("No chapter selected")}</span>
        )}
        {project ? (
          <button
            type="button"
            className="workspace__lang"
            onClick={() => setLangOpen(true)}
            title={
              authoring
                ? t("Show and change the book language")
                : t("Show and change the translation languages")
            }
          >
            <Icon name="languages" />
            {authoring
              ? (languageName(project.targetLanguage) ?? project.targetLanguage)
              : formatDirection(project.sourceLanguage, project.targetLanguage)}
          </button>
        ) : null}
      </footer>

      {readingPane ? (
        <ReadingControls
          key={readingPane}
          workspaceRef={workspaceRef}
          scrollRef={readingPane === "original" ? sourceScrollRef : targetScrollRef}
          canGoPrevious={!!previousChapter && !chapterNavigationBusy}
          canGoNext={!!nextChapter && !chapterNavigationBusy}
          navigationBusy={chapterNavigationBusy}
          onPrevious={() => {
            if (previousChapter) selectChapter(previousChapter.id);
          }}
          onNext={() => {
            if (nextChapter) selectChapter(nextChapter.id);
          }}
          onClose={closeReadingMode}
        />
      ) : null}
      {readingPane && readingNavigationFailed ? (
        <div className="workspace__reading-feedback">
          <StatusNotice
            kind="error"
            action={
              <button
                type="button"
                className="icon-button"
                aria-label={t("Close reading view (Esc)")}
                title={t("Close reading view (Esc)")}
                onClick={closeReadingMode}
              >
                <Icon name="close" />
              </button>
            }
          >
            {editor.draft?.error ??
              sourceEditor.draft?.error ??
              t("Couldn't save · see chapter")}
          </StatusNotice>
        </div>
      ) : null}

      {chapterError ? (
        <div className="workspace__reading-feedback">
          <StatusNotice
            kind="error"
            action={
              <button
                type="button"
                className="icon-button"
                aria-label={t("Dismiss")}
                title={t("Dismiss")}
                onClick={() => setChapterError(null)}
              >
                <Icon name="close" />
              </button>
            }
          >
            {chapterError}
          </StatusNotice>
        </div>
      ) : null}
      {chapterDialog?.kind === "add" ? (
        <ChapterTitleDialog
          mode="add"
          initialTitle={`${t("Chapter")} ${chapters.length + 1}`}
          onClose={() => setChapterDialog(null)}
          onSubmit={async (title) => {
            // Save the open chapter before switching to the new one.
            if (!(await flushAll())) {
              throw new Error(t("Save the current chapter before adding another."));
            }
            await runChapterChange(async () => {
              const change = await addBookChapter(projectId, title, activeChapterId);
              setChapterDialog(null);
              applyChapterChange(change, change.chapterId);
            });
          }}
        />
      ) : null}
      {chapterDialog?.kind === "rename" ? (
        <ChapterTitleDialog
          mode="rename"
          initialTitle={chapterDialog.chapter.title}
          onClose={() => setChapterDialog(null)}
          onSubmit={(title) =>
            runChapterChange(async () => {
              const change = await renameBookChapter(
                projectId,
                chapterDialog.chapter.id,
                title,
              );
              setChapterDialog(null);
              applyChapterChange(change, null);
            })
          }
        />
      ) : null}
      {chapterDialog?.kind === "delete" ? (
        <DeleteChapterDialog
          title={chapterDialog.chapter.title}
          onClose={() => setChapterDialog(null)}
          onConfirm={async () => {
            // Settle pending saves so no autosave targets the deleted chapter.
            if (!(await flushAll())) {
              throw new Error(t("Save the current chapter before deleting."));
            }
            await runChapterChange(async () => {
              const change = await deleteBookChapter(projectId, chapterDialog.chapter.id);
              setChapterDialog(null);
              applyChapterChange(
                change,
                chapterDialog.chapter.id === activeChapterId
                  ? (change.chapterId ?? change.chapters[0]?.id ?? null)
                  : null,
              );
            });
          }}
        />
      ) : null}
      {langOpen && project ? (
        <LanguageDialog
          project={project}
          onClose={() => setLangOpen(false)}
          onSaved={(updated) =>
            setProjectState((current) =>
              current.status === "ready" ? { ...current, project: updated } : current,
            )
          }
        />
      ) : null}

      {bookSettingsOpen && project ? (
        <BookSettingsDialog
          project={project}
          onClose={() => setBookSettingsOpen(false)}
          onFlush={flushAll}
          onSaved={(updated) =>
            setProjectState((current) =>
              current.status === "ready" ? { ...current, project: updated } : current,
            )
          }
        />
      ) : null}
      {publishOpen && project && authoring ? (
        <PublishOriginalDialog
          project={project}
          chapters={chapters}
          onFlush={flushAll}
          onClose={() => setPublishOpen(false)}
        />
      ) : null}
      {sharingOpen && project ? (
        <SharingDialog
          mode={sharingOpen}
          project={project}
          chapters={chapters}
          activeChapterId={activeChapterId}
          initialMatch={sharingMatch}
          onClose={() => setSharingOpen(null)}
          onComplete={(message) => {
            setSharingOpen(null);
            setSharingResult(message);
          }}
          onFlush={flushAll}
          onApply={async ({ content, content_format_version }) => {
            if (
              !(await flushAll()) ||
              editor.draft?.chapterId !== activeChapterId ||
              editor.appending
            )
              return false;
            editor.setHtml(
              content_format_version === 2
                ? content
                : content
                    .split(/\n{2,}/)
                    .map((paragraph) => `<p>${plainFragment(paragraph)}</p>`)
                    .join(""),
            );
            return flushAll();
          }}
        />
      ) : null}
      {sharingResult ? (
        <SharingResultPanel
          message={sharingResult}
          onDismiss={() => setSharingResult(null)}
        />
      ) : null}
    </div>
  );
}

function SharingResultPanel({
  message,
  onDismiss,
}: {
  message: string;
  onDismiss: () => void;
}) {
  const { t } = useTranslation();
  const done = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    done.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onDismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onDismiss]);
  return (
    <div className="dialog-backdrop">
      <div
        className="dialog dialog--compact"
        role="alertdialog"
        aria-labelledby="sagarnet-result-heading"
      >
        <div className="panel__header">
          <h2 id="sagarnet-result-heading" className="panel__heading">
            SagarNet
          </h2>
          <button
            type="button"
            className="icon-button"
            aria-label={t("Close")}
            title={t("Close")}
            onClick={onDismiss}
          >
            <Icon name="close" />
          </button>
        </div>
        <StatusNotice kind="success">{message}</StatusNotice>
        <div className="button-row sharing-row-end">
          <button
            ref={done}
            type="button"
            className="btn btn--primary"
            onClick={onDismiss}
          >
            <Icon name="check" />
            {t("Done")}
          </button>
        </div>
      </div>
    </div>
  );
}
