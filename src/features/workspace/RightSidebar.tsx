import {
  type KeyboardEvent,
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import { FormDialog } from "../../components/FormDialog";
import { Icon, type IconName } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";
import type { RightSidebarTab } from "../../lib/prefs";
import {
  addBookResources,
  bookResourceUrl,
  deleteBookResource,
  IMAGE_EXTENSIONS,
  listBookResources,
  onFileDrag,
  pickImageFiles,
} from "../../lib/tauri/commands";
import type { BookResource } from "../../types/project";
import { relativeResourcePath } from "../translator/bookImages";
import { BookNamesPanel } from "./BookNamesPanel";
import { type ChatBridge, ChatPanel } from "./ChatPanel";

/** True when a dropped file path has an accepted image extension. */
export function isImagePath(path: string): boolean {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  return dot > 0 && IMAGE_EXTENSIONS.includes(name.slice(dot + 1).toLowerCase());
}

/** Resources whose file name or path contains every word of the query. */
export function filterResources(items: BookResource[], query: string): BookResource[] {
  const words = query.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return items;
  return items.filter((item) => {
    const haystack = `${item.name} ${item.href}`.toLocaleLowerCase();
    return words.every((word) => haystack.includes(word));
  });
}

/** Image types the KFX converter keeps. */
const KFX_TYPES = new Set(["image/jpeg", "image/png", "image/gif"]);

const TABS: { id: RightSidebarTab; label: string; icon: IconName }[] = [
  { id: "resources", label: "Resources", icon: "image" },
  { id: "names", label: "Names", icon: "user" },
  { id: "chat", label: "Chat", icon: "chat" },
];

/**
 * Right sidebar of the workspace: book resources (images) to insert into
 * the open chapter, the book's name list for AI translation, and a
 * writing-assistant Chat about the open chapter.
 */
export function RightSidebar({
  projectId,
  chapterId,
  chapterHref,
  chatBridge,
  namesRefreshKey,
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
  /** Changes when the name list may have been edited in Book Settings. */
  namesRefreshKey?: boolean;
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
              aria-label={t(item.label)}
              title={t(item.label)}
              onClick={() => onTabChange(item.id)}
            >
              <Icon name={item.icon} size={16} />
              <span>{t(item.label)}</span>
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
        ) : tab === "names" ? (
          <BookNamesPanel projectId={projectId} refreshKey={namesRefreshKey} />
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
  const [query, setQuery] = useState("");
  const [dragOver, setDragOver] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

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
    await addPaths(paths);
  }

  async function addPaths(paths: string[]) {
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

  // Latest drop handler, so the native listener is registered only once.
  const dropRef = useRef<(paths: string[]) => void>(() => {});
  dropRef.current = (paths) => {
    if (adding || list.status !== "ready") return;
    const images = paths.filter(isImagePath);
    if (images.length === 0) {
      setNotice({
        kind: "error",
        text: t("Only PNG, JPEG, GIF, WebP, AVIF or BMP images can be added."),
      });
      return;
    }
    setNotice(null);
    void addPaths(images);
  };

  useEffect(() => {
    const inside = (x: number, y: number) => {
      const rect = rootRef.current?.getBoundingClientRect();
      return (
        !!rect && x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom
      );
    };
    let unlisten: (() => void) | null = null;
    let cancelled = false;
    onFileDrag((event) => {
      if (event.type === "leave") {
        setDragOver(false);
      } else if (event.type === "over") {
        setDragOver(inside(event.x, event.y));
      } else {
        setDragOver(false);
        if (inside(event.x, event.y)) dropRef.current(event.paths);
      }
    })
      .then((stop) => {
        if (cancelled) stop();
        else unlisten = stop;
      })
      .catch(() => {
        // Drag and drop is unavailable outside the desktop shell; the
        // Add images button still works.
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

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
  const shown = useMemo(() => filterResources(items, query), [items, query]);
  const searching = query.trim() !== "";
  const addLabel = adding ? t("Adding…") : t("Add images");
  const countLabel = (count: number) =>
    `${count} ${count === 1 ? t("image") : t("images")}`;
  return (
    <div
      ref={rootRef}
      className={`resources${dragOver ? " resources--drag-over" : ""}`}
      aria-busy={adding}
    >
      <div className="resources__toolbar" hidden={empty || list.status !== "ready"}>
        <span className="resources__count" role="status">
          {list.status === "ready"
            ? searching
              ? `${shown.length} ${t("of")} ${countLabel(items.length)}`
              : countLabel(items.length)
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
      {!empty && list.status === "ready" ? (
        <label className="resources__search">
          <Icon name="search" size={16} />
          <input
            type="search"
            aria-label={t("Search images")}
            placeholder={t("Search images…")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape" && query) {
                event.stopPropagation();
                setQuery("");
              }
            }}
          />
        </label>
      ) : null}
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
            {t("Or drop image files here.")}
            <br />
            {t("PNG, JPEG, GIF, WebP, AVIF or BMP · up to 8 MB")}
          </p>
        </div>
      ) : null}
      {searching && items.length > 0 && shown.length === 0 ? (
        <p className="resources__no-match">{t("No images match your search.")}</p>
      ) : null}
      {shown.length > 0 ? (
        <ul className="resources__grid">
          {shown.map((resource) => (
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
      {dragOver ? (
        <div className="resources__drop-overlay" aria-hidden="true">
          <Icon name="upload" size={22} />
          <span>{t("Drop images to add them")}</span>
        </div>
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
