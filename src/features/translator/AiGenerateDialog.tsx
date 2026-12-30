import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { formatDuration } from "../../lib/duration";
import { useTranslation } from "../../lib/i18n";
import { formatDirection, languageName } from "../../lib/languages";
import {
  cancelAiTranslation,
  getTranslationSelection,
  listAiProviders,
  planAiTranslation,
  startAiTranslation,
} from "../../lib/tauri/ai";
import {
  getBookSettings,
  getProject,
  listTranslationSkills,
} from "../../lib/tauri/commands";
import { CommandError } from "../../lib/tauri/errors";
import { LOCAL_AGENT } from "../../lib/tauri/localModels";
import type {
  AiProviderList,
  AiRunPlan,
  AiTranslationEvent,
  FormattingLoss,
  TranslationSelection,
} from "../../types/ai";
import type { ProjectSummary } from "../../types/project";
import { agentLabel } from "../settings/TranslationModelSection";
import { AiSelectionPanel } from "./AiSelectionPanel";
import { ApiRequestDetails } from "./ApiRequestDetails";
import { useAiJobs } from "./aiJobs";
import { describeFormattingLoss } from "./formattingLoss";
import { hasContent, sanitizePreviewHtml } from "./richText";
import { describeRunPlan } from "./runPlan";
import type { useChapterEditor } from "./useChapterEditor";

type Phase = "idle" | "running" | "proposal" | "failed";

/** Silence before a running job shows a stall warning (job keeps running). */
const STALL_WARNING_AFTER_SECS = 120;

type Mode = "whole" | "selected" | "improve";

/** Prefilled run instructions for improving an existing translation. */
function improveInstructions(category: string | null, target: string | null): string {
  // Names like "Myanmar · မြန်မာ" read better in the prompt as "Myanmar".
  const language = target?.split(" · ")[0] ?? "the target language";
  return `Improve to readable ${category ?? "book"} style for ${language}`;
}

function plainText(html: string): string {
  return new DOMParser().parseFromString(html, "text/html").body.textContent ?? "";
}

/**
 * AI proposal dialog: confirms the agent/model/direction and consent, then
 * streams the tool's output live while it translates. Proposals keep the
 * original HTML structure with only text translated. Empty drafts receive the
 * result straight into the Rich editor; anything with content previews
 * read-only and enters the draft only on explicit Insert — reviewed or
 * existing manual text is never overwritten silently.
 */
export function AiGenerateDialog({
  projectId,
  chapterId,
  chapterTitle,
  editor,
  onClose,
}: {
  projectId: string;
  chapterId: string;
  chapterTitle: string;
  editor: ReturnType<typeof useChapterEditor>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { jobs, trackChapterJob, setForeground, markInserted, dismissJob } = useAiJobs();
  const [providers, setProviders] = useState<AiProviderList | null>(null);
  const [selection, setSelection] = useState<TranslationSelection | null>(null);
  const [project, setProject] = useState<ProjectSummary | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [consent, setConsent] = useState(false);
  const [currentInstructions, setCurrentInstructions] = useState("");
  const [phase, setPhase] = useState<Phase>("idle");
  const [proposal, setProposal] = useState<string | null>(null);
  const [formattingLoss, setFormattingLoss] = useState<FormattingLoss | null>(null);
  const [namesAdded, setNamesAdded] = useState(0);
  const [runPlan, setRunPlan] = useState<AiRunPlan | null>(null);
  /** Latest "Translated X of Y sections…" line of a run sent in parts. */
  const [partProgress, setPartProgress] = useState<string | null>(null);
  const [streamed, setStreamed] = useState("");
  const [apiTrace, setApiTrace] = useState<string[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [confirmInsert, setConfirmInsert] = useState(false);
  const [copied, setCopied] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  const [stalledSecs, setStalledSecs] = useState(0);
  const [eventsDead, setEventsDead] = useState(false);
  const [mode, setMode] = useState<Mode>("whole");
  /** Genre skill label from Book Settings, used by the improve prefill. */
  const [category, setCategory] = useState<string | null>(null);
  const [selectedBusy, setSelectedBusy] = useState(false);
  const appendPending = useRef(false);
  appendPending.current = editor.appending ?? false;
  const lastOutputAt = useRef<number>(Date.now());
  const jobId = useRef<string | null>(null);
  /** The run this dialog owns, even after it reached a terminal state. */
  const ownedJobId = useRef<string | null>(null);
  const starting = useRef(false);
  /** Runs this dialog already saw finish; never re-adopt them as running. */
  const finishedJobIds = useRef(new Set<string>());
  /** Stopped background runs whose output this dialog already restored. */
  const restoredJobIds = useRef(new Set<string>());
  const closed = useRef(false);
  const pendingEvents = useRef<AiTranslationEvent[]>([]);
  /** Draft HTML the owned Improve run started from, or null for translation. */
  const improveBase = useRef<string | null>(null);
  const receiveEvent = useRef<(event: AiTranslationEvent) => void>(() => {});
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const previousFocus = useRef<HTMLElement | null>(null);
  const streamRef = useRef<HTMLTextAreaElement | null>(null);
  // The event listener outlives renders; refs keep it on the latest editor.
  const editorRef = useRef(editor);
  editorRef.current = editor;
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  // What a whole-chapter run will send, refreshed as the run instructions
  // change. Errors are left to Generate, which reports them in full.
  const planAgent = mode === "whole" ? (selection?.agent ?? null) : null;
  useEffect(() => {
    if (!planAgent) {
      setRunPlan(null);
      return;
    }
    let stale = false;
    const timer = window.setTimeout(() => {
      planAiTranslation({ chapterId, agent: planAgent, currentInstructions })
        .then((plan) => {
          if (!stale) setRunPlan(plan);
        })
        .catch(() => {
          if (!stale) setRunPlan(null);
        });
    }, 400);
    return () => {
      stale = true;
      window.clearTimeout(timer);
    };
  }, [chapterId, planAgent, currentInstructions]);
  const runPlanLines = runPlan ? describeRunPlan(runPlan, t) : [];

  useEffect(() => {
    previousFocus.current = document.activeElement as HTMLElement | null;
    dialogRef.current?.focus();
    return () => {
      previousFocus.current?.focus();
    };
  }, []);

  const handleClose = useCallback(() => {
    if (appendPending.current) return;
    closed.current = true;
    // Closing never destroys a run: an in-flight translation keeps working in
    // the background until it finishes or the user cancels it.
    closeRef.current();
  }, []);

  /** Leave the run working in the background and return to the workspace. */
  const handleBackground = useCallback(() => {
    handleClose();
  }, [handleClose]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        handleClose();
      }
      if (event.key === "Tab") {
        const controls = Array.from(
          dialogRef.current?.querySelectorAll<HTMLElement>(
            'button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), summary, [tabindex="0"]',
          ) ?? [],
        );
        const visibleControls = controls.filter((control) => {
          if (control.closest("[hidden]")) return false;
          for (
            let parent = control.parentElement;
            parent;
            parent = parent.parentElement
          ) {
            if (
              parent.tagName === "DETAILS" &&
              !parent.hasAttribute("open") &&
              parent.querySelector(":scope > summary") !== control
            )
              return false;
          }
          return true;
        });
        const first = visibleControls[0];
        const last = visibleControls[visibleControls.length - 1];
        if (
          event.shiftKey &&
          (document.activeElement === first ||
            document.activeElement === dialogRef.current)
        ) {
          event.preventDefault();
          last?.focus();
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault();
          first?.focus();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [handleClose]);

  useEffect(() => {
    let cancelled = false;
    Promise.all([listAiProviders(), getTranslationSelection(), getProject(projectId)])
      .then(([list, saved, current]) => {
        if (cancelled) return;
        setProviders(list);
        setSelection(saved);
        setProject(current);
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        setLoadError(
          error instanceof CommandError
            ? error.message
            : "AI settings could not be loaded.",
        );
      });
    // The genre only shapes the improve prefill; failing to load it is harmless.
    Promise.all([getBookSettings(projectId), listTranslationSkills()])
      .then(([settings, skills]) => {
        if (cancelled || !settings.genreSkillId) return;
        const genre = skills.find((skill) => skill.id === settings.genreSkillId);
        setCategory(genre?.label ?? null);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [projectId]);

  // Own exactly one job: events for other chapters are ignored. Closing the
  // dialog hands the run to the background instead of cancelling it.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    const handleEvent = (payload: AiTranslationEvent) => {
      if (payload.chapterId !== chapterId || payload.jobId !== jobId.current) {
        return;
      }
      if (payload.kind === "started") {
        // The worker is alive; the elapsed ticker shows progress.
        return;
      }
      if (payload.kind === "status") {
        if (
          /^(Translated \d+ of \d+ sections|The model stopped after)/.test(
            payload.message,
          )
        ) {
          setPartProgress(payload.message);
        }
        setApiTrace((messages) =>
          messages.length < 20
            ? [...messages, payload.message]
            : [...messages.slice(0, 3), ...messages.slice(-16), payload.message],
        );
        return;
      }
      if (payload.kind === "stream") {
        setStreamed(payload.partialText ?? "");
        lastOutputAt.current = Date.now();
        setStalledSecs(0);
        // Follow the live output; runs after paint so the new text is laid out.
        requestAnimationFrame(() => {
          if (streamRef.current) {
            streamRef.current.scrollTop = streamRef.current.scrollHeight;
          }
        });
        return;
      }
      finishedJobIds.current.add(payload.jobId);
      if (payload.partialText != null) setStreamed(payload.partialText);
      if (payload.kind === "done" && payload.proposalHtml) {
        const current = editorRef.current;
        const emptyDraft =
          current.draft &&
          !current.draft.conflict &&
          !hasContent(current.draft.html ?? "");
        // An Improve result replaces the draft it was made from; if the draft
        // was edited during the run it waits for explicit Insert instead.
        const unchangedImproveBase =
          improveBase.current !== null &&
          current.draft &&
          !current.draft.conflict &&
          current.draft.html === improveBase.current;
        jobId.current = null;
        const loss = payload.formattingLoss ?? null;
        if (!loss && (emptyDraft || unchangedImproveBase)) {
          // Fresh chapters go straight into the Rich editor; anything with
          // content, or a proposal that lost formatting, stays for explicit
          // Insert below.
          current.setHtml(payload.proposalHtml);
          markInserted(payload.jobId);
          closeRef.current();
          return;
        }
        setFormattingLoss(loss);
        setNamesAdded(payload.namesAdded ?? 0);
        setProposal(payload.proposalHtml);
        setPhase("proposal");
        setNotice(null);
        setConfirmInsert(false);
      } else if (payload.kind === "cancelled") {
        setPhase("idle");
        setNotice("The run was cancelled. Nothing was inserted.");
      } else {
        setPhase("failed");
        setNotice(payload.message);
      }
      jobId.current = null;
    };
    receiveEvent.current = handleEvent;
    listen<AiTranslationEvent>("ai-translation-event", (event) => {
      if (starting.current && !jobId.current && event.payload.chapterId === chapterId) {
        pendingEvents.current.push(event.payload);
      } else {
        handleEvent(event.payload);
      }
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {
        if (!disposed) {
          setEventsDead(true);
        }
      });
    return () => {
      disposed = true;
      receiveEvent.current = () => {};
      unlisten?.();
      if (ownedJobId.current) {
        // The run continues in the background; the status bar keeps it visible
        // and the finished proposal stays available for review.
        setForeground(ownedJobId.current, false);
        ownedJobId.current = null;
      }
      jobId.current = null;
      restoredJobIds.current.clear();
      setPhase("idle");
    };
  }, [chapterId, markInserted, setForeground]);

  // Elapsed + stall tickers while a run is in flight; translation can take
  // up to 30 minutes, and slow connections can stall output for minutes.
  useEffect(() => {
    if (phase !== "running") {
      setElapsed(0);
      setStalledSecs(0);
      return;
    }
    setElapsed(0);
    setStalledSecs(0);
    const timer = setInterval(() => {
      setElapsed((value) => value + 1);
      setStalledSecs(Math.floor((Date.now() - lastOutputAt.current) / 1000));
    }, 1000);
    return () => clearInterval(timer);
  }, [phase]);

  // Re-open a run that is already working in the background for this chapter
  // and pick up a finished proposal that is waiting for review.
  useEffect(() => {
    const active = jobs.find(
      (job) =>
        job.kind === "chapter" &&
        job.chapterId === chapterId &&
        job.state === "running" &&
        !finishedJobIds.current.has(job.jobId),
    );
    if (active && !jobId.current && !starting.current) {
      jobId.current = active.jobId;
      improveBase.current = active.improveBase;
      ownedJobId.current = active.jobId;
      setForeground(active.jobId, true);
      setPhase("running");
    }
    const finished = jobs.find(
      (job) =>
        job.kind === "chapter" &&
        job.chapterId === chapterId &&
        job.state === "done" &&
        job.proposalHtml &&
        !job.inserted,
    );
    const draft = editorRef.current.draft;
    if (
      finished?.proposalHtml &&
      !finished.formattingLoss &&
      finished.improveBase !== null &&
      draft &&
      !draft.conflict &&
      draft.html === finished.improveBase
    ) {
      // An Improve run that finished in the background applies itself as
      // soon as the dialog sees it, like one that finished in the foreground.
      editorRef.current.setHtml(finished.proposalHtml);
      markInserted(finished.jobId);
      closeRef.current();
      return;
    }
    if (finished?.proposalHtml && phase !== "proposal" && !proposal) {
      // The dialog owns the review now; the draft stays untouched until the
      // user inserts the proposal.
      setProposal(finished.proposalHtml);
      setFormattingLoss(finished.formattingLoss);
      setNamesAdded(finished.namesAdded);
      setPhase("proposal");
      setNotice(null);
      ownedJobId.current = finished.jobId;
      setForeground(finished.jobId, true);
      return;
    }
    // A run that stopped while the dialog was closed: show why, and keep its
    // output so Resume can continue from the last complete section.
    const [stopped] = jobs
      .filter(
        (job) =>
          job.kind === "chapter" &&
          job.chapterId === chapterId &&
          job.improveBase === null &&
          (job.state === "failed" || job.state === "cancelled"),
      )
      .slice(-1);
    if (
      stopped &&
      !active &&
      !finished &&
      phase === "idle" &&
      !jobId.current &&
      !starting.current &&
      !finishedJobIds.current.has(stopped.jobId) &&
      !restoredJobIds.current.has(stopped.jobId)
    ) {
      restoredJobIds.current.add(stopped.jobId);
      setMode("whole");
      setStreamed(stopped.partialText);
      setCurrentInstructions(stopped.instructions);
      setNotice(stopped.message);
      setPhase(stopped.state === "failed" ? "failed" : "idle");
      ownedJobId.current = stopped.jobId;
      setForeground(stopped.jobId, true);
    }
  }, [chapterId, jobs, markInserted, phase, proposal, setForeground]);

  const handleGenerate = useCallback(
    async (startOver = false) => {
      if (!selection || !consent || jobId.current || starting.current) {
        return;
      }
      starting.current = true;
      pendingEvents.current = [];
      lastOutputAt.current = Date.now();
      setStalledSecs(0);
      setPhase("running");
      setApiTrace([]);
      setPartProgress(null);
      setNotice(null);
      setProposal(null);
      setFormattingLoss(null);
      setNamesAdded(0);
      const improveHtml = mode === "improve" ? editor.draft?.html : undefined;
      improveBase.current = improveHtml ?? null;
      // Improve runs always start over; only translation resumes earlier output.
      const previousOutput = improveHtml || startOver ? "" : streamed;
      if (startOver) setStreamed("");
      setConfirmInsert(false);
      setCopied(false);
      try {
        const started = await startAiTranslation({
          chapterId,
          agent: selection.agent,
          model: selection.model,
          consent: true,
          previousOutput,
          currentInstructions,
          reasoningEffort: selection.reasoningEffort,
          improveHtml,
        });
        starting.current = false;
        const detached = closed.current || !mounted.current;
        // The new run replaces earlier stopped runs of this chapter.
        for (const job of jobs) {
          if (
            job.kind === "chapter" &&
            job.chapterId === chapterId &&
            (job.state === "failed" || job.state === "cancelled")
          ) {
            dismissJob(job.jobId);
          }
        }
        trackChapterJob({
          jobId: started.jobId,
          projectId,
          chapterId,
          chapterTitle,
          mode: improveHtml ? t("Improve translation") : t("Whole chapter"),
          improveBase: improveHtml ?? null,
          partialText: previousOutput,
          instructions: currentInstructions,
          foreground: !detached,
        });
        if (detached) {
          // The dialog closed while the run was starting: it keeps working in
          // the background and reports through the status bar.
          return;
        }
        jobId.current = started.jobId;
        ownedJobId.current = started.jobId;
        for (const event of pendingEvents.current) receiveEvent.current(event);
        pendingEvents.current = [];
      } catch (error) {
        starting.current = false;
        pendingEvents.current = [];
        if (closed.current || !mounted.current) return;
        setPhase("failed");
        setNotice(
          error instanceof CommandError ? error.message : "The proposal could not start.",
        );
      }
    },
    [
      chapterId,
      chapterTitle,
      consent,
      currentInstructions,
      dismissJob,
      editor.draft?.html,
      jobs,
      mode,
      projectId,
      selection,
      streamed,
      t,
      trackChapterJob,
    ],
  );

  const handleCancel = useCallback(() => {
    if (!jobId.current) {
      return;
    }
    const running = jobId.current;
    void cancelAiTranslation(running).catch(() => {
      // The worker emits the terminal event; unknown jobs are already gone.
    });
  }, []);

  const handleInsert = useCallback(() => {
    if (!proposal || !editor.draft || editor.draft.conflict) {
      return;
    }
    if (hasContent(editor.draft.html) && !confirmInsert) {
      setConfirmInsert(true);
      return;
    }
    editor.setHtml(proposal);
    if (ownedJobId.current) markInserted(ownedJobId.current);
    setConfirmInsert(false);
    onClose();
  }, [confirmInsert, editor, markInserted, onClose, proposal]);

  const handleCopy = useCallback(() => {
    if (!proposal) {
      return;
    }
    const text = plainText(proposal);
    if (typeof navigator.clipboard?.writeText !== "function") {
      setNotice("Copying is not available in this view.");
      return;
    }
    navigator.clipboard
      .writeText(text)
      .then(() => setCopied(true))
      .catch(() => setNotice("The proposal could not be copied."));
  }, [proposal]);

  const running = phase === "running";
  // The on-device model always translates the whole chapter again.
  const canResume =
    mode === "whole" && streamed.trim() !== "" && selection?.agent !== LOCAL_AGENT;
  const canImprove = hasContent(editor.draft?.html ?? "");
  const improvePrefill = improveInstructions(
    category,
    project ? languageName(project.targetLanguage) : null,
  );

  /** Switches tabs; Improve prefills its instructions and leaving clears them. */
  const chooseMode = (next: Mode) => {
    if (next === mode) return;
    if (next === "improve" && currentInstructions.trim() === "") {
      setCurrentInstructions(improvePrefill);
    } else if (mode === "improve" && currentInstructions === improvePrefill) {
      setCurrentInstructions("");
    }
    // Output from another mode must never be resumed by Retry.
    setStreamed("");
    setMode(next);
  };

  // The Improve tab disappears when the draft is emptied; fall back to
  // translating the whole chapter.
  useEffect(() => {
    if (mode === "improve" && !canImprove && !running) {
      if (currentInstructions === improvePrefill) setCurrentInstructions("");
      setStreamed("");
      setMode("whole");
    }
  }, [canImprove, currentInstructions, improvePrefill, mode, running]);
  const safeProposal = useMemo(
    () => (proposal ? sanitizePreviewHtml(proposal) : ""),
    [proposal],
  );

  return (
    <div className="dialog-backdrop">
      <div
        className={
          mode === "selected"
            ? "dialog dialog--selection ai-generation"
            : "dialog ai-generation"
        }
        role="dialog"
        aria-modal="true"
        aria-labelledby="ai-generate-title"
        tabIndex={-1}
        ref={dialogRef}
      >
        <div className="panel__header">
          <h2 className="panel__heading" id="ai-generate-title">
            {t("AI translation proposal")}
          </h2>
          <button
            type="button"
            className="icon-button"
            aria-label={
              !editor.appending && (running || selectedBusy)
                ? t("Close and keep translating in the background")
                : t("Close")
            }
            title={
              editor.appending
                ? "Wait for results to finish saving"
                : running || selectedBusy
                  ? t("Close and keep translating in the background")
                  : t("Close")
            }
            disabled={editor.appending}
            onClick={handleClose}
          >
            <Icon name="close" />
          </button>
        </div>

        <div className="ai-generation__bar">
          <fieldset className="tabs ai-mode" aria-label={t("Translation mode")}>
            <button
              type="button"
              className="tab"
              aria-pressed={mode === "whole"}
              disabled={running || selectedBusy || editor.appending}
              onClick={() => chooseMode("whole")}
            >
              <Icon name="book" />
              {t("Whole chapter")}
            </button>
            <button
              type="button"
              className="tab"
              aria-pressed={mode === "selected"}
              disabled={running || selectedBusy || editor.appending}
              onClick={() => chooseMode("selected")}
            >
              <Icon name="paragraph" />
              {t("Selected paragraphs")}
            </button>
            {canImprove ? (
              <button
                type="button"
                className="tab"
                aria-pressed={mode === "improve"}
                disabled={running || selectedBusy || editor.appending}
                onClick={() => chooseMode("improve")}
              >
                <Icon name="sparkles" />
                {t("Improve translation")}
              </button>
            ) : null}
          </fieldset>

          {selection && providers ? (
            <div className="ai-config-summary" role="status">
              <span>
                <Icon name="sparkles" />
                <strong>
                  {agentLabel(selection.agent, providers.cli, providers.custom)}
                </strong>{" "}
                · {selection.model} ·{" "}
                {selection.reasoningEffort ?? t("Default (provider setting)")}
              </span>
              {mode === "whole"
                ? runPlanLines.map((line) => (
                    <span key={line}>
                      <Icon name="list" />
                      {line}
                    </span>
                  ))
                : null}
              {/* Improving rewrites the target text in place; no direction. */}
              {project && mode !== "improve" ? (
                <span>
                  <Icon name="languages" />
                  {formatDirection(project.sourceLanguage, project.targetLanguage)}
                </span>
              ) : null}
            </div>
          ) : null}
        </div>

        {mode === "selected" ? (
          <AiSelectionPanel
            key={chapterId}
            chapterId={chapterId}
            chapterTitle={chapterTitle}
            projectId={projectId}
            selection={selection}
            currentInstructions={currentInstructions}
            onInstructions={(value) => {
              setCurrentInstructions(value);
              // Changed instructions restart a whole-chapter Retry.
              setStreamed("");
            }}
            editor={editor}
            onBusy={setSelectedBusy}
            onBackground={handleBackground}
          />
        ) : loadError ? (
          <StatusNotice kind="error">{loadError}</StatusNotice>
        ) : !providers ? (
          <StatusNotice kind="loading">{t("Loading AI settings…")}</StatusNotice>
        ) : !selection ? (
          <StatusNotice kind="info">
            {t(
              "No translation agent selected yet. Choose one in Library → AI settings → Translation Model.",
            )}
          </StatusNotice>
        ) : (
          <>
            {phase === "idle" || phase === "failed" ? (
              <>
                <label className="form-field">
                  <span>{t("Instructions for this run (optional)")}</span>
                  <textarea
                    rows={3}
                    maxLength={20000}
                    value={currentInstructions}
                    onChange={(event) => {
                      setCurrentInstructions(event.target.value);
                      setStreamed("");
                    }}
                    placeholder={t("Additional guidance for this chapter…")}
                  />
                </label>
                <div className="ai-generation__start">
                  <label className="export-ack">
                    <input
                      type="checkbox"
                      checked={consent}
                      onChange={(event) => setConsent(event.target.checked)}
                    />
                    {selection.agent === LOCAL_AGENT ? (
                      <span>
                        {t(
                          "Translate this chapter on this computer with the on-device model. Each paragraph is sent to the model as Markdown, without instructions; nothing leaves this computer.",
                        )}
                      </span>
                    ) : (
                      <span>
                        {mode === "improve"
                          ? t("Send this chapter’s translation to")
                          : t("Send this chapter’s text to")}{" "}
                        <strong>
                          {agentLabel(selection.agent, providers.cli, providers.custom)}
                        </strong>{" "}
                        {selection.agent.startsWith("custom:")
                          ? t("via API")
                          : t("via installed tool")}
                        .
                      </span>
                    )}
                  </label>
                  {phase === "failed" && mode === "improve" ? (
                    <p className="dialog__muted">
                      {t("Retry improves the whole translation again.")}
                    </p>
                  ) : null}
                  {canResume ? (
                    <p className="dialog__muted">
                      {t(
                        "Resume keeps complete sections whose structure matches the source and translates the rest. An unfinished section starts again. If no complete section can be kept, the chapter starts again. A completed result is revalidated without translating again.",
                      )}
                    </p>
                  ) : null}
                  <div className="button-row">
                    <button
                      type="button"
                      className="btn btn--primary"
                      disabled={!consent || editor.draft?.conflict === true}
                      onClick={() => void handleGenerate()}
                    >
                      <Icon name="refresh" />
                      {canResume
                        ? t("Resume")
                        : phase === "failed"
                          ? t("Retry")
                          : t("Generate")}
                    </button>
                    {canResume ? (
                      <button
                        type="button"
                        className="btn"
                        disabled={!consent || editor.draft?.conflict === true}
                        onClick={() => void handleGenerate(true)}
                      >
                        <Icon name="undo" />
                        {t("Start over")}
                      </button>
                    ) : null}
                  </div>
                </div>
              </>
            ) : null}

            {running ? (
              <div className="button-row">
                <button type="button" className="btn btn--cancel" onClick={handleCancel}>
                  <Icon name="close" />
                  {t("Cancel")}
                </button>
                <button type="button" className="btn" onClick={handleBackground}>
                  <Icon name="minimize" />
                  {t("Continue in background")}
                </button>
              </div>
            ) : null}

            {eventsDead ? (
              <StatusNotice kind="error">
                {t(
                  "Live progress is unavailable. If a run never finishes, close and reopen this dialog — your draft is untouched.",
                )}
              </StatusNotice>
            ) : null}
            {running ? (
              <StatusNotice kind="loading">
                {t("Translating… (")}
                {formatDuration(elapsed)} {t("elapsed — this can take up to 30 minutes)")}
                {partProgress ? (
                  <>
                    <br />
                    {partProgress}
                  </>
                ) : null}
              </StatusNotice>
            ) : null}
            {running && stalledSecs >= STALL_WARNING_AFTER_SECS ? (
              <StatusNotice kind="info">
                {t("No answer text for")} {formatDuration(stalledSecs)}
                {t(". Your draft is safe. You can wait or Cancel.")}
                {selection.agent.startsWith("custom:")
                  ? " Open API request details below to check the response and reasoning activity."
                  : " The tool has not returned more answer text yet."}
              </StatusNotice>
            ) : null}
            <ApiRequestDetails messages={apiTrace} />
            {running || streamed !== "" ? (
              <textarea
                ref={streamRef}
                className="ai-stream"
                aria-label={t("Live translation output")}
                readOnly
                value={streamed}
              />
            ) : null}
            {phase === "failed" && notice ? (
              <StatusNotice kind="error">{notice}</StatusNotice>
            ) : null}
            {phase !== "failed" && notice ? (
              <StatusNotice kind="info">{notice}</StatusNotice>
            ) : null}

            {proposal ? (
              <section aria-label={t("AI proposal preview")}>
                {formattingLoss ? (
                  <StatusNotice kind="info">
                    {describeFormattingLoss(formattingLoss, t)}
                  </StatusNotice>
                ) : null}
                {namesAdded > 0 ? (
                  <StatusNotice kind="info">
                    {t("New names added to this book’s name list: {count}").replace(
                      "{count}",
                      String(namesAdded),
                    )}
                  </StatusNotice>
                ) : null}
                <div
                  className="ai-proposal"
                  // Tool output may contain arbitrary or malformed HTML. The
                  // raw result is saved only on Insert; preview is scrubbed.
                  // biome-ignore lint/security/noDangerouslySetInnerHtml: sanitized preview-only fragment
                  dangerouslySetInnerHTML={{ __html: safeProposal }}
                />
                <div className="button-row">
                  <button
                    type="button"
                    className={confirmInsert ? "btn btn--danger" : "btn btn--primary"}
                    disabled={!editor.draft || editor.draft.conflict}
                    onClick={handleInsert}
                  >
                    <Icon name="check" />
                    {confirmInsert ? "Confirm replace draft" : "Insert into draft"}
                  </button>
                  <button type="button" className="btn" onClick={handleCopy}>
                    <Icon name="copy" />
                    {copied ? "Copied" : "Copy text"}
                  </button>
                </div>
                {confirmInsert ? (
                  <p className="dialog__muted">
                    {t(
                      "Your current draft has content. Inserting replaces it (kept as an unreviewed draft, never marked reviewed).",
                    )}
                  </p>
                ) : null}
              </section>
            ) : null}
          </>
        )}
      </div>
    </div>
  );
}
