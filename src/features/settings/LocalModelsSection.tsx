import { openUrl } from "@tauri-apps/plugin-opener";
import { useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";
import { CommandError } from "../../lib/tauri/errors";
import {
  cancelLocalModelDownload,
  chooseModelFile,
  deleteLocalModel,
  importLocalModel,
  listLocalModels,
  onLocalModelDownload,
  setHfToken,
  startLocalModelDownload,
} from "../../lib/tauri/localModels";
import type { LocalModelDownloadEvent, LocalModelList } from "../../types/ai";

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  return `${Math.round(bytes / 1024 ** 2)} MB`;
}

function errorText(error: unknown, fallback: string): string {
  return error instanceof CommandError ? error.message : fallback;
}

type Progress = { received: number; total: number | null; verifying: boolean };

/**
 * Settings → Providers: on-device translation models. The engine ships with
 * Sagar; the model file is downloaded from Hugging Face (a gated repository,
 * so a token is needed) or imported from a file the user downloaded.
 */
export function LocalModelsSection({ onChanged }: { onChanged?: () => void }) {
  const { t } = useTranslation();
  const [list, setList] = useState<LocalModelList | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [progress, setProgress] = useState<Record<string, Progress>>({});
  const [feedback, setFeedback] = useState<
    Record<string, { ok: boolean; message: string }>
  >({});
  const [busy, setBusy] = useState<Record<string, string>>({});
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [token, setToken] = useState("");
  const [tokenSaving, setTokenSaving] = useState(false);
  const [tokenMessage, setTokenMessage] = useState<{ ok: boolean; text: string } | null>(
    null,
  );
  const onChangedRef = useRef(onChanged);
  onChangedRef.current = onChanged;

  const load = useCallback(() => {
    setLoadError(null);
    listLocalModels()
      .then((next) => {
        setList(next);
        setProgress((current) => {
          const kept: Record<string, Progress> = {};
          for (const model of next.models) {
            if (model.downloading && current[model.id])
              kept[model.id] = current[model.id];
          }
          return kept;
        });
      })
      .catch((error: unknown) =>
        setLoadError(errorText(error, "On-device models could not be listed.")),
      );
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  useEffect(() => {
    let active = true;
    const handle = (event: LocalModelDownloadEvent) => {
      if (!active) return;
      if (event.kind === "progress" || event.kind === "verifying") {
        setProgress((current) => ({
          ...current,
          [event.id]: {
            received:
              event.kind === "progress"
                ? event.received
                : (current[event.id]?.received ?? 0),
            total:
              event.kind === "progress"
                ? event.total
                : (current[event.id]?.total ?? null),
            verifying: event.kind === "verifying",
          },
        }));
        return;
      }
      setProgress((current) => {
        const { [event.id]: _, ...rest } = current;
        return rest;
      });
      setFeedback((current) => ({
        ...current,
        [event.id]: { ok: event.kind === "done", message: event.message },
      }));
      load();
      if (event.kind === "done") onChangedRef.current?.();
    };
    const unlisten = onLocalModelDownload(handle);
    return () => {
      active = false;
      void unlisten.then((stop) => stop());
    };
  }, [load]);

  async function run(id: string, label: string, task: () => Promise<string | null>) {
    setBusy((current) => ({ ...current, [id]: label }));
    setFeedback(({ [id]: _, ...rest }) => rest);
    try {
      const message = await task();
      if (message)
        setFeedback((current) => ({ ...current, [id]: { ok: true, message } }));
    } catch (error) {
      setFeedback((current) => ({
        ...current,
        [id]: {
          ok: false,
          message: errorText(error, "The action could not be completed."),
        },
      }));
    } finally {
      setBusy(({ [id]: _, ...rest }) => rest);
      load();
    }
  }

  function handleDownload(id: string) {
    void run(id, "download", async () => {
      setProgress((current) => ({
        ...current,
        [id]: { received: 0, total: null, verifying: false },
      }));
      try {
        await startLocalModelDownload(id);
      } catch (error) {
        setProgress(({ [id]: _, ...rest }) => rest);
        throw error;
      }
      return null;
    });
  }

  function handleImport(id: string) {
    void run(id, "import", async () => {
      const path = await chooseModelFile();
      if (!path) return null;
      await importLocalModel(id, path);
      onChangedRef.current?.();
      return t("Model imported and checked.");
    });
  }

  function handleDelete(id: string) {
    void run(id, "delete", async () => {
      await deleteLocalModel(id);
      setConfirmDelete(null);
      onChangedRef.current?.();
      return t("Model removed from this computer.");
    });
  }

  async function handleSaveToken(remove: boolean) {
    setTokenSaving(true);
    setTokenMessage(null);
    try {
      await setHfToken(remove ? null : token.trim());
      setToken("");
      setTokenMessage({
        ok: true,
        text: remove ? t("Token removed.") : t("Token saved."),
      });
      load();
    } catch (error) {
      setTokenMessage({
        ok: false,
        text: errorText(error, "The token could not be saved."),
      });
    } finally {
      setTokenSaving(false);
    }
  }

  return (
    <section className="provider-section" aria-labelledby="ai-local-heading">
      <div className="provider-section__header">
        <h3 className="panel__heading" id="ai-local-heading">
          {t("On-device models")}
        </h3>
      </div>
      {loadError ? (
        <StatusNotice kind="error" onRetry={load}>
          {loadError}
        </StatusNotice>
      ) : null}
      {list && !list.engineAvailable ? (
        <StatusNotice kind="info">
          {t("This build of Sagar does not include the on-device translation engine.")}
        </StatusNotice>
      ) : null}
      {list ? (
        <ul className="provider-list">
          {list.models.map((model) => {
            const current = progress[model.id];
            const downloading = model.downloading || current !== undefined;
            const isOpen = expanded === model.id || confirmDelete === model.id;
            const action = busy[model.id];
            const percent =
              current?.total && current.total > 0
                ? Math.min(100, Math.floor((current.received / current.total) * 100))
                : null;
            const result = feedback[model.id];
            const status = downloading
              ? current?.verifying
                ? t("Checking…")
                : percent !== null
                  ? `${t("Downloading")} ${percent}%`
                  : t("Downloading…")
              : model.installed
                ? t("Downloaded")
                : t("Not downloaded");
            return (
              <li key={model.id}>
                <div className="provider-row">
                  <button
                    type="button"
                    className="provider-row__toggle"
                    aria-expanded={isOpen}
                    aria-controls={`local-model-${model.id}`}
                    title={t("Model details")}
                    onClick={() => {
                      setConfirmDelete(null);
                      setExpanded(isOpen ? null : model.id);
                    }}
                  >
                    <span className="provider-row__chevron" aria-hidden="true">
                      <Icon name="chevronDown" size={16} />
                    </span>
                    <strong>{model.label}</strong>
                    <span className="provider-row__meta">
                      {formatBytes(model.installedBytes ?? model.approxBytes)} ·{" "}
                      {model.languages} {t("languages")}
                    </span>
                  </button>
                  <span
                    className={`provider-status provider-status--${model.installed ? "reviewed" : downloading ? "available" : "original"}`}
                    role="status"
                  >
                    {status}
                  </span>
                  {downloading ? (
                    <button
                      type="button"
                      className="icon-button provider-action"
                      aria-label={`${t("Cancel download")} · ${model.label}`}
                      title={t("Cancel download")}
                      disabled={current?.verifying === true}
                      onClick={() =>
                        void cancelLocalModelDownload(model.id).catch((error: unknown) =>
                          setFeedback((all) => ({
                            ...all,
                            [model.id]: {
                              ok: false,
                              message: errorText(
                                error,
                                "The download could not be cancelled.",
                              ),
                            },
                          })),
                        )
                      }
                    >
                      <Icon name="close" />
                    </button>
                  ) : model.installed ? (
                    <span className="provider-action" aria-hidden="true" />
                  ) : (
                    <button
                      type="button"
                      className="icon-button provider-action"
                      aria-label={`${t("Download")} ${model.label}`}
                      title={
                        list.hasToken
                          ? `${t("Download")} ${model.label}`
                          : t("Add a Hugging Face token first")
                      }
                      disabled={!list.engineAvailable || action !== undefined}
                      onClick={() =>
                        list.hasToken ? handleDownload(model.id) : setExpanded(model.id)
                      }
                    >
                      <Icon name="download" spin={action === "download"} />
                    </button>
                  )}
                </div>
                {downloading ? (
                  <div className="local-model__progress">
                    <progress
                      max={100}
                      value={percent ?? undefined}
                      aria-label={`${t("Download progress")} · ${model.label}`}
                    />
                    <span className="dialog__muted">
                      {formatBytes(current?.received ?? 0)}
                      {current?.total ? ` / ${formatBytes(current.total)}` : ""}
                    </span>
                  </div>
                ) : null}
                {result ? (
                  <p
                    className="provider-row__feedback"
                    role={result.ok ? "status" : "alert"}
                  >
                    {result.message}
                  </p>
                ) : null}
                <div
                  id={`local-model-${model.id}`}
                  className="provider-row__details"
                  hidden={!isOpen}
                >
                  <dl>
                    <dt>{t("File")}</dt>
                    <dd>{model.fileName}</dd>
                    <dt>{t("Runs")}</dt>
                    <dd>{t("On this computer. Book text is never sent anywhere.")}</dd>
                    <dt>{t("Prompt")}</dt>
                    <dd>
                      {t(
                        "Paragraphs only, as Markdown. Instructions, glossary and skills are not used.",
                      )}
                    </dd>
                    {list.engineVersion ? (
                      <>
                        <dt>{t("Engine")}</dt>
                        <dd>voxnexus-mt {list.engineVersion}</dd>
                      </>
                    ) : null}
                  </dl>
                  {!model.installed ? (
                    <>
                      <p className="dialog__muted">
                        {t(
                          "The model is gated on Hugging Face. Open the model page, sign in and accept its license, then create a read access token and save it here.",
                        )}
                      </p>
                      <div className="local-model__token">
                        <label className="form-field">
                          <span>
                            {t("Hugging Face access token")}
                            {list.hasToken ? (
                              <span className="form-field__hint">
                                {t(" (saved — enter a new one to replace it)")}
                              </span>
                            ) : null}
                          </span>
                          <input
                            type="password"
                            value={token}
                            autoComplete="off"
                            spellCheck={false}
                            placeholder="hf_…"
                            onChange={(event) => {
                              setToken(event.target.value);
                              setTokenMessage(null);
                            }}
                          />
                        </label>
                        <div className="button-row provider-row__detail-actions">
                          <button
                            type="button"
                            className="btn btn--small"
                            disabled={tokenSaving || token.trim() === ""}
                            onClick={() => void handleSaveToken(false)}
                          >
                            <Icon name="save" />
                            {tokenSaving ? t("Saving…") : t("Save")}
                          </button>
                          {list.hasToken ? (
                            <button
                              type="button"
                              className="btn btn--small"
                              disabled={tokenSaving}
                              onClick={() => void handleSaveToken(true)}
                            >
                              <Icon name="trash" />
                              {t("Remove token")}
                            </button>
                          ) : null}
                        </div>
                        {tokenMessage ? (
                          <p
                            className="provider-row__detect"
                            role={tokenMessage.ok ? "status" : "alert"}
                          >
                            {tokenMessage.text}
                          </p>
                        ) : null}
                      </div>
                    </>
                  ) : null}
                  {confirmDelete === model.id ? (
                    <div className="provider-row__confirm">
                      <p className="provider-row__confirm-label">
                        {t("Remove the downloaded model?")} <strong>{model.label}</strong>
                      </p>
                      <div className="button-row">
                        <button
                          type="button"
                          className="btn btn--small"
                          disabled={action !== undefined}
                          onClick={() => setConfirmDelete(null)}
                        >
                          <Icon name="close" />
                          {t("Cancel")}
                        </button>
                        <button
                          type="button"
                          className="btn btn--small btn--danger"
                          disabled={action !== undefined}
                          onClick={() => handleDelete(model.id)}
                        >
                          <Icon name="trash" />
                          {action === "delete" ? t("Deleting…") : t("Confirm delete")}
                        </button>
                      </div>
                    </div>
                  ) : (
                    <div className="button-row provider-row__detail-actions">
                      <button
                        type="button"
                        className="btn btn--small"
                        onClick={() => void openUrl(model.pageUrl)}
                      >
                        <Icon name="globe" />
                        {t("Open model page")}
                      </button>
                      {!model.installed ? (
                        <>
                          <button
                            type="button"
                            className="btn btn--small"
                            disabled={
                              !list.engineAvailable ||
                              !list.hasToken ||
                              downloading ||
                              action !== undefined
                            }
                            title={
                              list.hasToken
                                ? undefined
                                : t("Add a Hugging Face token first")
                            }
                            onClick={() => handleDownload(model.id)}
                          >
                            <Icon name="download" />
                            {t("Download")}
                          </button>
                          <button
                            type="button"
                            className="btn btn--small"
                            disabled={
                              !list.engineAvailable || downloading || action !== undefined
                            }
                            title={t("Use a .gguf file you downloaded yourself")}
                            onClick={() => handleImport(model.id)}
                          >
                            <Icon name="upload" spin={action === "import"} />
                            {action === "import" ? t("Importing…") : t("Import file")}
                          </button>
                        </>
                      ) : (
                        <button
                          type="button"
                          className="btn btn--small"
                          disabled={action !== undefined}
                          onClick={() => setConfirmDelete(model.id)}
                        >
                          <Icon name="trash" />
                          {t("Delete")}
                        </button>
                      )}
                    </div>
                  )}
                  <p className="dialog__muted local-model__license">
                    {t(
                      "VoxNexus-MT is licensed separately under the VoxNexus MT Community License and the Gemma Terms of Use. Free for non-commercial use; read the model page before other use.",
                    )}
                  </p>
                </div>
              </li>
            );
          })}
        </ul>
      ) : !loadError ? (
        <StatusNotice kind="loading">{t("Loading on-device models…")}</StatusNotice>
      ) : null}
    </section>
  );
}
