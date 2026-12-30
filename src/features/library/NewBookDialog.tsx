import { useState } from "react";
import { FormDialog } from "../../components/FormDialog";
import { Icon } from "../../components/Icon";
import { StatusNotice } from "../../components/StatusNotice";
import { useTranslation } from "../../lib/i18n";
import { createBook } from "../../lib/tauri/commands";
import { CommandError } from "../../lib/tauri/errors";
import type { ImportResult } from "../../types/project";
import { LanguageField } from "../workspace/LanguageDialog";

const TAG_PATTERN = /^[A-Za-z0-9-]+$/;

/** `own`: a book written in Sagar. `translate`: the user adds the original. */
export type NewBookKind = "own" | "translate";

/** An English app is most often used to translate into Myanmar. */
function defaultTranslationLanguage(appLanguage: string): string {
  return appLanguage === "en" ? "my" : appLanguage;
}

/**
 * Creates an empty book: one to write in Sagar, or one to translate whose
 * original text the user adds chapter by chapter. Both start with one empty
 * chapter and export as EPUB or KFX.
 */
export function NewBookDialog({
  kind,
  onClose,
  onCreated,
}: {
  kind: NewBookKind;
  onClose: () => void;
  onCreated: (result: ImportResult) => void;
}) {
  const { t, language: appLanguage } = useTranslation();
  const [title, setTitle] = useState("");
  const [author, setAuthor] = useState("");
  const translate = kind === "translate";
  const [sourceLanguage, setSourceLanguage] = useState("en");
  const [language, setLanguage] = useState(() =>
    translate ? defaultTranslationLanguage(appLanguage) : appLanguage,
  );
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  async function handleCreate() {
    const next: Record<string, string> = {};
    if (title.trim() === "") next.title = t("Enter a title for the book.");
    const tagError = t("Enter a language tag such as “my” or “en-US”.");
    if (translate && !TAG_PATTERN.test(sourceLanguage.trim()))
      next.sourceLanguage = tagError;
    if (!TAG_PATTERN.test(language.trim())) next.language = tagError;
    setErrors(next);
    if (Object.keys(next).length > 0) {
      document
        .getElementById(
          next.title
            ? "new-book-title"
            : next.sourceLanguage
              ? "new-book-source-language"
              : "new-book-language",
        )
        ?.focus();
      return;
    }
    setSaving(true);
    setSaveError(null);
    try {
      const result = await createBook({
        title: title.trim(),
        author: author.trim() || null,
        language: language.trim(),
        sourceLanguage: translate ? sourceLanguage.trim() : null,
        firstChapterTitle: `${t("Chapter")} 1`,
      });
      onCreated(result);
    } catch (error) {
      setSaveError(
        error instanceof CommandError
          ? error.message
          : t("The book could not be created."),
      );
      setSaving(false);
    }
  }

  return (
    <FormDialog
      title={t(translate ? "New book to translate" : "New book")}
      titleId="new-book-title-heading"
      busy={saving}
      onClose={onClose}
    >
      <form
        className="language-dialog__form new-book-form"
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          if (!saving) void handleCreate();
        }}
      >
        <div className="form-field">
          <label htmlFor="new-book-title">{t("Book title")}</label>
          <input
            id="new-book-title"
            value={title}
            maxLength={300}
            disabled={saving}
            aria-invalid={!!errors.title}
            aria-describedby={errors.title ? "new-book-title-error" : undefined}
            onChange={(event) => {
              setTitle(event.target.value);
              setErrors(({ title: _removed, ...rest }) => rest);
            }}
          />
          {errors.title ? (
            <span id="new-book-title-error" className="form-field__error" role="alert">
              {errors.title}
            </span>
          ) : null}
        </div>
        <div className="form-field">
          <label htmlFor="new-book-author">{t("Author (optional)")}</label>
          <input
            id="new-book-author"
            value={author}
            maxLength={300}
            disabled={saving}
            onChange={(event) => setAuthor(event.target.value)}
          />
        </div>
        {translate ? (
          <LanguageField
            id="new-book-source-language"
            label={t("Original language")}
            value={sourceLanguage}
            disabled={saving}
            error={errors.sourceLanguage}
            onChange={(next) => {
              setSourceLanguage(next);
              setErrors(({ sourceLanguage: _removed, ...rest }) => rest);
            }}
          />
        ) : null}
        <LanguageField
          id="new-book-language"
          label={t(translate ? "Translation language" : "Book language")}
          value={language}
          disabled={saving}
          error={errors.language}
          onChange={(next) => {
            setLanguage(next);
            setErrors(({ language: _removed, ...rest }) => rest);
          }}
        />
        <p className="dialog__muted">
          {t(
            translate
              ? "Your book starts with one empty chapter. Paste or import the original text on the left and translate it on the right. Choose a category and AI instructions in Book Settings."
              : "Your book starts with one chapter. Add chapters from the chapter list, then export it as EPUB or KFX.",
          )}
        </p>
        <div className="settings-footer">
          {saveError ? <StatusNotice kind="error">{saveError}</StatusNotice> : null}
          <div className="settings-footer__actions">
            <span />
            <div className="button-row">
              <button type="button" className="btn" disabled={saving} onClick={onClose}>
                <Icon name="close" />
                {t("Cancel")}
              </button>
              <button type="submit" className="btn btn--primary" disabled={saving}>
                <Icon name="plus" />
                {saving ? t("Creating…") : t("Create book")}
              </button>
            </div>
          </div>
        </div>
      </form>
    </FormDialog>
  );
}
