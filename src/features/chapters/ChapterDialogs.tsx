import { useState } from "react";
import { FormDialog } from "../../components/FormDialog";
import { Icon } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";

/** Asks for a chapter title when adding or renaming a chapter. */
export function ChapterTitleDialog({
  mode,
  initialTitle,
  onClose,
  onSubmit,
}: {
  mode: "add" | "rename";
  initialTitle: string;
  onClose: () => void;
  /** Resolves when saved; a rejection keeps the dialog open with the error. */
  onSubmit: (title: string) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [title, setTitle] = useState(initialTitle);
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  async function submit() {
    if (title.trim() === "") {
      setFieldError(t("Enter a chapter title."));
      document.getElementById("chapter-title-input")?.focus();
      return;
    }
    setSaving(true);
    setSaveError(null);
    try {
      await onSubmit(title.trim());
    } catch (error) {
      setSaveError(
        error instanceof Error ? error.message : t("The chapter could not be saved."),
      );
      setSaving(false);
    }
  }

  return (
    <FormDialog
      title={mode === "add" ? t("Add chapter") : t("Rename chapter")}
      titleId="chapter-title-heading"
      busy={saving}
      onClose={onClose}
    >
      <form
        className="language-dialog__form"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          if (!saving) void submit();
        }}
      >
        <div className="form-field">
          <label htmlFor="chapter-title-input">{t("Chapter title")}</label>
          <input
            id="chapter-title-input"
            value={title}
            maxLength={300}
            disabled={saving}
            aria-invalid={!!fieldError}
            aria-describedby={fieldError ? "chapter-title-error" : undefined}
            onFocus={(event) => event.currentTarget.select()}
            onChange={(event) => {
              setTitle(event.target.value);
              setFieldError(null);
            }}
          />
          {fieldError ? (
            <span id="chapter-title-error" className="form-field__error" role="alert">
              {fieldError}
            </span>
          ) : null}
        </div>
        <div className="settings-footer">
          {saveError ? <StatusNotice kind="error">{saveError}</StatusNotice> : null}
          <div className="settings-footer__actions">
            <span className="dialog__muted">
              {t("Shown in the book’s table of contents.")}
            </span>
            <div className="button-row">
              <button type="button" className="btn" disabled={saving} onClick={onClose}>
                <Icon name="close" />
                {t("Cancel")}
              </button>
              <button type="submit" className="btn btn--primary" disabled={saving}>
                <Icon name={mode === "add" ? "plus" : "save"} />
                {saving ? t("Saving…") : mode === "add" ? t("Add chapter") : t("Save")}
              </button>
            </div>
          </div>
        </div>
      </form>
    </FormDialog>
  );
}

/** Confirms permanent deletion of a chapter and its text. */
export function DeleteChapterDialog({
  title,
  onClose,
  onConfirm,
}: {
  title: string;
  onClose: () => void;
  onConfirm: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <FormDialog
      role="alertdialog"
      title={`${t("Delete “")}${title}”?`}
      titleId="delete-chapter-heading"
      busy={busy}
      onClose={onClose}
    >
      <p>
        {t(
          "The chapter and everything written in it will be deleted from this book. This cannot be undone.",
        )}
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
                  : t("The chapter could not be deleted."),
              );
              setBusy(false);
            });
          }}
        >
          <Icon name="trash" size={16} />
          {busy ? t("Deleting…") : t("Delete chapter")}
        </button>
      </div>
    </FormDialog>
  );
}
