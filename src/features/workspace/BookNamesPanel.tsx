import { listen } from "@tauri-apps/api/event";
import { type KeyboardEvent, useEffect, useId, useMemo, useRef, useState } from "react";
import { Icon } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";
import {
  deleteBookName,
  listBookNames,
  saveBookName,
  setCollectBookNames,
} from "../../lib/tauri/commands";
import type { AiTranslationEvent } from "../../types/ai";
import type { BookName, BookNameInput, BookNameKind } from "../../types/project";

const KINDS: [BookNameKind, string][] = [
  ["person", "Person"],
  ["city", "City"],
  ["place", "Place"],
  ["organization", "Organization"],
  ["item", "Item"],
  ["other", "Other"],
];
const KIND_LABELS = Object.fromEntries(KINDS) as Record<BookNameKind, string>;
/** Rows added per "Show more"; long novels list thousands of names. */
const PAGE = 100;
const EMPTY: BookNameInput = { source: "", kind: "person", label: "", translation: "" };

function messageOf(failure: unknown, fallback: string): string {
  return failure instanceof Error ? failure.message : fallback;
}

/**
 * The book's name list, shown in the workspace sidebar and in Book Settings.
 * Every change is saved at once, separately from the dialog's Save, because
 * AI runs may add names at the same time.
 */
export function BookNamesPanel({
  projectId,
  refreshKey,
}: {
  projectId: string;
  /** Changes when the list may have been edited somewhere else. */
  refreshKey?: boolean;
}) {
  const { t } = useTranslation();
  const headingId = useId();
  const [names, setNames] = useState<BookName[] | null>(null);
  const [collect, setCollect] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<BookNameKind | "">("");
  const [shown, setShown] = useState(PAGE);
  /** Entry id being edited, or "new". */
  const [editing, setEditing] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // biome-ignore lint/correctness/useExhaustiveDependencies: retry and refreshKey explicitly reload the list.
  useEffect(() => {
    let disposed = false;
    listBookNames(projectId)
      .then((list) => {
        if (disposed) return;
        setNames(list.names);
        setCollect(list.collect);
        setError(null);
      })
      .catch((failure: unknown) => {
        if (!disposed) setError(messageOf(failure, "The names could not be loaded."));
      });
    return () => {
      disposed = true;
    };
  }, [projectId, retry, refreshKey]);

  // A run lists its new names before it reports its end, so reload then. This
  // covers single chapters, batches and stopped runs.
  useEffect(() => {
    let disposed = false;
    let stop: (() => void) | undefined;
    listen<AiTranslationEvent>("ai-translation-event", ({ payload }) => {
      if (["done", "failed", "cancelled"].includes(payload.kind)) {
        setRetry((value) => value + 1);
      }
    })
      .then((unlisten) => {
        if (disposed) unlisten();
        else stop = unlisten;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      stop?.();
    };
  }, []);

  const matches = useMemo(() => {
    const needle = query.trim().toLocaleLowerCase();
    return (names ?? []).filter(
      (name) =>
        (!kind || name.kind === kind) &&
        (!needle ||
          [name.source, name.translation, name.label].some((text) =>
            text.toLocaleLowerCase().includes(needle),
          )),
    );
  }, [names, query, kind]);

  if (!names) {
    return error ? (
      <StatusNotice kind="error" onRetry={() => setRetry((value) => value + 1)}>
        {t(error)}
      </StatusNotice>
    ) : (
      <StatusNotice kind="loading">{t("Loading names…")}</StatusNotice>
    );
  }

  function saved(name: BookName) {
    setNames((current) => {
      const rest = (current ?? []).filter((item) => item.id !== name.id);
      return [...rest, name].sort((a, b) => a.source.localeCompare(b.source));
    });
    setEditing(null);
    // Also replaces a reload that started before this change was saved.
    setRetry((value) => value + 1);
  }

  async function remove(name: BookName) {
    setBusy(true);
    setError(null);
    try {
      await deleteBookName(projectId, name.id);
      setNames((current) => (current ?? []).filter((item) => item.id !== name.id));
      setDeleting(null);
      setRetry((value) => value + 1);
    } catch (failure) {
      setError(messageOf(failure, "The name could not be deleted."));
    } finally {
      setBusy(false);
    }
  }

  async function toggleCollect(enabled: boolean) {
    setCollect(enabled);
    setError(null);
    try {
      await setCollectBookNames(projectId, enabled);
    } catch (failure) {
      setCollect(!enabled);
      setError(messageOf(failure, "The setting could not be saved."));
    }
  }

  return (
    <section className="book-names" aria-labelledby={headingId}>
      <div className="book-names__header">
        <h3 className="book-settings__section-title" id={headingId}>
          <Icon name="user" />
          {t("Names")} ({names.length})
        </h3>
        <button
          type="button"
          className="btn btn--small"
          aria-expanded={editing === "new"}
          onClick={() => setEditing(editing === "new" ? null : "new")}
        >
          <Icon name="plus" />
          {t("Add name")}
        </button>
      </div>
      <p className="dialog__muted book-names__hint">
        {t(
          "AI translation uses these names. The on-device model (VoxNexus-MT) cannot use or add them. Changes are saved right away.",
        )}
      </p>
      <label className="export-ack">
        <input
          type="checkbox"
          checked={collect}
          onChange={(event) => void toggleCollect(event.target.checked)}
        />
        <span>{t("Add new names automatically during AI translation")}</span>
      </label>
      {error ? <StatusNotice kind="error">{t(error)}</StatusNotice> : null}
      {editing === "new" ? (
        <BookNameForm
          projectId={projectId}
          initial={EMPTY}
          onSaved={saved}
          onCancel={() => setEditing(null)}
        />
      ) : null}
      {names.length > 4 ? (
        <div className="book-names__filters">
          <label className="library-search">
            <Icon name="search" size={16} />
            <input
              type="search"
              value={query}
              aria-label={t("Search names")}
              placeholder={t("Search names")}
              onChange={(event) => {
                setQuery(event.target.value);
                setShown(PAGE);
              }}
              onKeyDown={(event) => {
                // Enter must not submit the Book Settings form around this.
                if (event.key === "Enter") event.preventDefault();
              }}
            />
          </label>
          <select
            className="book-settings__batch-select"
            value={kind}
            aria-label={t("Type")}
            onChange={(event) => {
              setKind(event.target.value as BookNameKind | "");
              setShown(PAGE);
            }}
          >
            <option value="">{t("All types")}</option>
            {KINDS.map(([value, label]) => (
              <option key={value} value={value}>
                {t(label)}
              </option>
            ))}
          </select>
        </div>
      ) : null}
      {names.length === 0 ? (
        <p className="dialog__muted">
          {t("No names yet. Translate a chapter with AI, or add a name yourself.")}
        </p>
      ) : matches.length === 0 ? (
        <p className="dialog__muted">{t("No names match your search.")}</p>
      ) : (
        <ul className="provider-list book-names__list">
          {matches.slice(0, shown).map((name) => (
            <li key={name.id}>
              <div className="book-names__row">
                <strong title={name.source}>{name.source}</strong>
                <span className="book-names__translation" title={name.translation}>
                  {name.translation}
                </span>
                <span className="book-names__meta" title={name.label}>
                  {[t(KIND_LABELS[name.kind]), name.label].filter(Boolean).join(" · ")}
                </span>
                <button
                  type="button"
                  className="icon-button"
                  aria-expanded={editing === name.id}
                  aria-label={`${t("Edit")} ${name.source}`}
                  title={`${t("Edit")} ${name.source}`}
                  onClick={() => {
                    setDeleting(null);
                    setEditing(editing === name.id ? null : name.id);
                  }}
                >
                  <Icon name="edit" />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  aria-expanded={deleting === name.id}
                  aria-label={`${t("Delete")} ${name.source}`}
                  title={`${t("Delete")} ${name.source}`}
                  onClick={() => {
                    setEditing(null);
                    setDeleting(deleting === name.id ? null : name.id);
                  }}
                >
                  <Icon name="trash" />
                </button>
              </div>
              {editing === name.id ? (
                <BookNameForm
                  projectId={projectId}
                  initial={name}
                  onSaved={saved}
                  onCancel={() => setEditing(null)}
                />
              ) : null}
              {deleting === name.id ? (
                <div className="book-names__confirm">
                  <span>{t("Delete this name from the list?")}</span>
                  <div className="button-row">
                    <button
                      type="button"
                      className="btn btn--small"
                      disabled={busy}
                      onClick={() => setDeleting(null)}
                    >
                      <Icon name="close" />
                      {t("Cancel")}
                    </button>
                    <button
                      type="button"
                      className="btn btn--small btn--danger"
                      disabled={busy}
                      onClick={() => void remove(name)}
                    >
                      <Icon name="trash" />
                      {busy ? t("Deleting…") : t("Confirm delete")}
                    </button>
                  </div>
                </div>
              ) : null}
            </li>
          ))}
        </ul>
      )}
      {matches.length > shown ? (
        <button
          type="button"
          className="btn btn--small book-names__more"
          onClick={() => setShown((value) => value + PAGE)}
        >
          <Icon name="chevronDown" />
          {t("Show more")} ({matches.length - shown})
        </button>
      ) : null}
    </section>
  );
}

function BookNameForm({
  projectId,
  initial,
  onSaved,
  onCancel,
}: {
  projectId: string;
  initial: BookNameInput;
  onSaved: (name: BookName) => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  const [value, setValue] = useState<BookNameInput>({
    id: initial.id,
    source: initial.source,
    kind: initial.kind,
    label: initial.label,
    translation: initial.translation,
  });
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const first = useRef<HTMLInputElement>(null);
  useEffect(() => first.current?.focus(), []);
  const ready = value.source.trim() !== "" && value.translation.trim() !== "";

  async function save() {
    if (saving || !ready) return;
    setSaving(true);
    setError(null);
    try {
      onSaved(await saveBookName(projectId, value));
    } catch (failure) {
      setError(messageOf(failure, "The name could not be saved."));
      setSaving(false);
    }
  }
  // This sits inside the Book Settings form, so Enter saves the name instead
  // of submitting the whole dialog. Enter that ends an IME word does neither.
  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key !== "Enter") return;
    event.preventDefault();
    if (!event.nativeEvent.isComposing) void save();
  }
  const field = (key: "source" | "translation" | "label", label: string, max: number) => (
    <label className="form-field">
      <span>{t(label)}</span>
      <input
        ref={key === "source" ? first : undefined}
        value={value[key]}
        maxLength={max}
        disabled={saving}
        onChange={(event) => setValue({ ...value, [key]: event.target.value })}
        onKeyDown={onKeyDown}
      />
    </label>
  );
  return (
    <div className="provider-form">
      <div className="provider-form__pair">
        {field("source", "Original name", 120)}
        {field("translation", "Translation", 120)}
        <label className="form-field">
          <span>{t("Type")}</span>
          <select
            value={value.kind}
            disabled={saving}
            onChange={(event) =>
              setValue({ ...value, kind: event.target.value as BookNameKind })
            }
          >
            {KINDS.map(([kind, label]) => (
              <option key={kind} value={kind}>
                {t(label)}
              </option>
            ))}
          </select>
        </label>
        {field("label", "Label (for example male, female or big city)", 200)}
      </div>
      {error ? <StatusNotice kind="error">{t(error)}</StatusNotice> : null}
      <div className="button-row dialog__actions">
        <button
          type="button"
          className="btn btn--small"
          disabled={saving}
          onClick={onCancel}
        >
          <Icon name="close" />
          {t("Cancel")}
        </button>
        <button
          type="button"
          className="btn btn--small btn--primary"
          disabled={saving || !ready}
          onClick={() => void save()}
        >
          <Icon name="save" />
          {saving ? t("Saving…") : t("Save name")}
        </button>
      </div>
    </div>
  );
}
