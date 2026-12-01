import { type KeyboardEvent, useCallback, useEffect, useId, useState } from "react";
import { FormDialog } from "../../components/FormDialog";
import { Icon, type IconName } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";
import type { RightSidebarTab } from "../../lib/prefs";
import {
  addBookResources,
  bookResourceUrl,
  deleteBookResource,
  listBookResources,
  pickImageFiles,
} from "../../lib/tauri/commands";
import type { BookResource } from "../../types/project";
import { relativeResourcePath } from "../translator/bookImages";
import { type ChatBridge, ChatPanel } from "./ChatPanel";

/** Image types the KFX converter keeps. */
const KFX_TYPES = new Set(["image/jpeg", "image/png", "image/gif"]);

const TABS: { id: RightSidebarTab; label: string; icon: IconName }[] = [
  { id: "resources", label: "Resources", icon: "image" },
  { id: "chat", label: "Chat", icon: "chat" },
];

/**
 * Right sidebar of the workspace: book resources (images) to insert into
 * the open chapter, and a writing-assistant Chat about that chapter.
 */
export function RightSidebar({
  projectId,
  chapterId,
  chapterHref,
  chatBridge,
  tab,
  onTabChange,
  onClose,
  onInsertImage,
}: {
  projectId: string;
  /** The open chapter, which Chat talks about. */
  chapterId: string | null;
  /** ZIP path of the open chapter, used to build relative image paths. */
  chapterHref: string | null;
  /** Reads and replaces the open chapter's draft for Chat. */
  chatBridge: ChatBridge;
  tab: RightSidebarTab;
  onTabChange: (tab: RightSidebarTab) => void;
  onClose: () => void;
  /** Inserts an image at the cursor; resolves to an error message or null. */
  onInsertImage: (src: string, alt: string) => string | null;
}) {
  const { t } = useTranslation();
  const baseId = useId();

  function onTabKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const index = TABS.findIndex((item) => item.id === tab);
    const next =
      event.key === "Home"
        ? 0
        : event.key === "End"
          ? TABS.length - 1
          : (index + (event.key === "ArrowRight" ? 1 : -1) + TABS.length) % TABS.length;
    const target = TABS[next];
    if (!target) return;
    onTabChange(target.id);
    document.getElementById(`${baseId}-tab-${target.id}`)?.focus();
  }

  return (
    <aside className="right-sidebar" aria-label={t("Book tools")}>
      <div className="right-sidebar__header">
        <div
          className="right-sidebar__tabs"
          role="tablist"
          aria-label={t("Book tools")}
          onKeyDown={onTabKeyDown}
        >
          {TABS.map((item) => (
            <button
              key={item.id}
              id={`${baseId}-tab-${item.id}`}
              type="button"
              role="tab"
              className="right-sidebar__tab"
              aria-selected={tab === item.id}
              aria-controls={`${baseId}-panel-${item.id}`}
              tabIndex={tab === item.id ? 0 : -1}
              onClick={() => onTabChange(item.id)}
            >
              <Icon name={item.icon} size={16} />
              {t(item.label)}
            </button>
          ))}
        </div>
        <button
          type="button"
          className="icon-button"
          aria-label={t("Close sidebar")}
          title={t("Close sidebar")}
          onClick={onClose}
        >
          <Icon name="close" />
        </button>
      </div>
      <div
        id={`${baseId}-panel-${tab}`}
        role="tabpanel"
        aria-labelledby={`${baseId}-tab-${tab}`}
        className="right-sidebar__panel"
      >
        {tab === "resources" ? (
          <ResourcesPanel
            projectId={projectId}
            chapterHref={chapterHref}
            onInsertImage={onInsertImage}
          />
        ) : (
          <ChatPanel projectId={projectId} chapterId={chapterId} bridge={chatBridge} />
        )}
      </div>
    </aside>
  );
}

type ListState =
  | { status: "loading" }
  | { status: "ready"; items: BookResource[] }
  | { status: "error"; message: string };

function ResourcesPanel({
  projectId,
  chapterHref,
  onInsertImage,
}: {
  projectId: string;
  chapterHref: string | null;
  onInsertImage: (src: string, alt: string) => string | null;
}) {
  const { t } = useTranslation();
  const [list, setList] = useState<ListState>({ status: "loading" });
  const [adding, setAdding] = useState(false);
  const [notice, setNotice] = useState<{
    kind: "error" | "success";
    text: string;
  } | null>(null);
  const [removing, setRemoving] = useState<BookResource | null>(null);

  // Keep this callback stable: `t` changes identity between renders, and
  // depending on it would reload the list in a loop.
  const refresh = useCallback(() => {
    setList({ status: "loading" });
    listBookResources(projectId)
      .then((items) => setList({ status: "ready", items }))
      .catch((error: unknown) =>
        setList({
          status: "error",
          message: error instanceof Error ? error.message : "Images could not be loaded.",
        }),
      );
  }, [projectId]);

  useEffect(() => {
    refresh();
  }, [refresh]);

  async function addImages() {
    setNotice(null);
    let paths: string[];
    try {
      paths = await pickImageFiles();
    } catch (error) {
      setNotice({
        kind: "error",
        text:
          error instanceof Error
            ? error.message
            : t("The file picker could not be opened."),
      });
      return;
    }
    if (paths.length === 0) return; // Picker cancelled.
    setAdding(true);
    try {
      const added = await addBookResources(projectId, paths);
      setList((current) =>
        current.status === "ready"
          ? { status: "ready", items: [...current.items, ...added] }
          : current,
      );
      setNotice({
        kind: "success",
        text:
          added.length === 1
            ? t("Image added.")
            : `${added.length} ${t("images added.")}`,
      });
    } catch (error) {
      setNotice({
        kind: "error",
        text:
          error instanceof Error ? error.message : t("The images could not be added."),
      });
    } finally {
      setAdding(false);
    }
  }

  function insert(resource: BookResource) {
    if (!chapterHref) return;
    const alt = resource.name.replace(/\.[^.]+$/, "");
    const error = onInsertImage(relativeResourcePath(chapterHref, resource.href), alt);
    setNotice(
      error
        ? { kind: "error", text: error }
        : { kind: "success", text: `${t("Inserted")} ${resource.name}.` },
    );
  }

  const items = list.status === "ready" ? list.items : [];
  const empty = list.status === "ready" && items.length === 0;
  const addLabel = adding ? t("Adding…") : t("Add images");
  return (
    <div className="resources">
      <div className="resources__toolbar" hidden={empty || list.status !== "ready"}>
        <span className="resources__count" role="status">
          {list.status === "ready"
            ? `${items.length} ${items.length === 1 ? t("image") : t("images")}`
            : ""}
        </span>
        <button
          type="button"
          className="btn btn--small"
          disabled={adding || list.status !== "ready"}
          onClick={() => void addImages()}
        >
          <Icon name="plus" />
          {addLabel}
        </button>
      </div>
      {notice ? (
        <StatusNotice
          kind={notice.kind}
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
          {notice.text}
        </StatusNotice>
      ) : null}
      {list.status === "loading" ? (
        <StatusNotice kind="loading">{t("Loading images…")}</StatusNotice>
      ) : null}
      {list.status === "error" ? (
        <StatusNotice kind="error" onRetry={refresh}>
          {t(list.message)}
        </StatusNotice>
      ) : null}
      {empty ? (
        <div className="resources-empty">
          <span className="resources-empty__icon" aria-hidden="true">
            <Icon name="image" size={22} />
          </span>
          <h3 className="resources-empty__title">{t("No images yet")}</h3>
          <p className="resources-empty__text">
            {t("Add images once, then insert them into any chapter.")}
          </p>
          <button
            type="button"
            className="btn btn--primary btn--small"
            disabled={adding}
            onClick={() => void addImages()}
          >
            <Icon name="plus" />
            {addLabel}
          </button>
          <p className="resources-empty__formats">
            {t("PNG, JPEG, GIF, WebP, AVIF or BMP · up to 8 MB")}
          </p>
        </div>
      ) : null}
      {items.length > 0 ? (
        <ul className="resources__grid">
          {items.map((resource) => (
            <li key={resource.href} className="resources__item">
              <div className="resources__thumb">
                <img
                  className="resources__image"
                  src={bookResourceUrl(projectId, resource.href)}
                  alt=""
                  loading="lazy"
                />
              </div>
              <div className="resources__meta">
                <span className="resources__name" title={resource.href}>
                  {resource.name}
                </span>
                <span className="resources__origin">
                  {resource.origin === "added" ? t("Added") : t("In book")}
                  {resource.size !== null ? ` · ${formatSize(resource.size)}` : ""}
                </span>
                {KFX_TYPES.has(resource.mediaType) ? null : (
                  <span
                    className="resources__warning"
                    title={t("KFX keeps JPEG, PNG and GIF images only.")}
                  >
                    {t("Not kept in KFX")}
                  </span>
                )}
              </div>
              <div className="resources__actions">
                <button
                  type="button"
                  className="icon-button"
                  aria-label={`${t("Insert into chapter")}: ${resource.name}`}
                  title={
                    chapterHref
                      ? t("Insert into chapter")
                      : t("Open a chapter to insert images")
                  }
                  disabled={!chapterHref}
                  onClick={() => insert(resource)}
                >
                  <Icon name="plus" />
                </button>
                {resource.origin === "added" ? (
                  <button
                    type="button"
                    className="icon-button"
                    aria-label={`${t("Remove image")}: ${resource.name}`}
                    title={t("Remove image")}
                    onClick={() => setRemoving(resource)}
                  >
                    <Icon name="trash" />
                  </button>
                ) : null}
              </div>
            </li>
          ))}
        </ul>
      ) : null}
      {removing ? (
        <RemoveImageDialog
          resource={removing}
          onClose={() => setRemoving(null)}
          onConfirm={async () => {
            await deleteBookResource(projectId, removing.href);
            setList((current) =>
              current.status === "ready"
                ? {
                    status: "ready",
                    items: current.items.filter((item) => item.href !== removing.href),
                  }
                : current,
            );
            setRemoving(null);
            setNotice({ kind: "success", text: `${t("Removed")} ${removing.name}.` });
          }}
        />
      ) : null}
    </div>
  );
}

function RemoveImageDialog({
  resource,
  onClose,
  onConfirm,
}: {
  resource: BookResource;
  onClose: () => void;
  onConfirm: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <FormDialog
      role="alertdialog"
      title={`${t("Remove “")}${resource.name}”?`}
      titleId="remove-image-heading"
      busy={busy}
      onClose={onClose}
    >
      <p>
        {t("The image is removed from this book. Images used in a chapter are kept.")}
      </p>
      {error ? <StatusNotice kind="error">{error}</StatusNotice> : null}
      <div className="button-row dialog__actions">
        <button
          type="button"
          className="btn"
          data-autofocus
          disabled={busy}
          onClick={onClose}
        >
          <Icon name="close" />
          {t("Cancel")}
        </button>
        <button
          type="button"
          className="btn btn--danger"
          disabled={busy}
          onClick={() => {
            setBusy(true);
            setError(null);
            onConfirm().catch((failure: unknown) => {
              setError(
                failure instanceof Error
                  ? failure.message
                  : t("The image could not be removed."),
              );
              setBusy(false);
            });
          }}
        >
          <Icon name="trash" size={16} />
          {busy ? t("Removing…") : t("Remove image")}
        </button>
      </div>
    </FormDialog>
  );
}

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
