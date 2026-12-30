/** Project/chapter DTOs returned by the Rust project services. */

export type ProjectSummary = {
  id: string;
  title: string;
  author: string | null;
  sourceLanguage: string | null;
  targetLanguage: string;
  reviewedBlocks: number;
  totalBlocks: number;
  unsupportedBlocks: number;
  createdAt: string;
  updatedAt: string;
  /**
   * `translation`: imported EPUB. `original`: a book written in Sagar.
   * `custom_translation`: a translation whose original text the user enters.
   */
  kind: "translation" | "original" | "custom_translation";
};

/** Chapter list after an original-book chapter change. */
export type ChapterChange = {
  chapters: ChapterSummary[];
  /** The chapter to select next, when the change implies one. */
  chapterId: string | null;
};

export type NewBookInput = {
  title: string;
  author: string | null;
  /** Book language, or the translation language when `sourceLanguage` is set. */
  language: string;
  /** Set to create a book to translate, with original text the user enters. */
  sourceLanguage?: string | null;
  firstChapterTitle: string;
};

export type ChapterSummary = {
  navigationGroups?: { id: string; title: string; resource: string | null }[];
  id: string;
  spineIndex: number;
  title: string;
  resourceHref: string;
  status: string;
  totalBlocks: number;
  reviewedBlocks: number;
  unsupportedBlocks: number;
};

export type ImportWarning = {
  code: string;
  message: string;
  location: string | null;
};

export type ImportResult = {
  project: ProjectSummary;
  chapters: ChapterSummary[];
  warnings: ImportWarning[];
};

export type CoverImage = {
  mediaType: string;
  base64: string;
};

/** A stylesheet from the book's manifest; `href` is its stable ZIP path. */
export type StylesheetSummary = {
  href: string;
  name: string;
  size: number;
  modified: boolean;
  updatedAt: string | null;
};

export type StylesheetContent = {
  href: string;
  css: string;
  modified: boolean;
  updatedAt: string | null;
};

export type BookSettings = {
  title: string;
  author: string;
  publisher: string;
  description: string;
  sourceLanguage: string;
  targetLanguage: string;
  instructions: string;
  customCover: string | null;
  /** Selected genre translation skill, or null for none. */
  genreSkillId?: string | null;
  /** Selected target-language translation skill, or null for none. */
  languageSkillId?: string | null;
  /** Seconds to pause between chapters when translating all untranslated chapters. */
  batchDelaySecs: number;
};

export type BookNameKind =
  | "person"
  | "city"
  | "place"
  | "organization"
  | "item"
  | "other";

/** One entry of a book's name list. */
export type BookName = {
  id: string;
  /** The name as written in the original book. */
  source: string;
  kind: BookNameKind;
  /** Free text such as "male" or "big city". */
  label: string;
  translation: string;
  /** `ai` until the user saves the entry. */
  origin: "user" | "ai";
};

export type BookNameInput = Omit<BookName, "id" | "origin"> & { id?: string };

export type BookNameList = {
  names: BookName[];
  /** AI translation adds new names to the list. */
  collect: boolean;
};

export type TranslationSkillKind = "genre" | "language";

export type TranslationSkillSummary = {
  id: string;
  label: string;
  description: string;
  kind: TranslationSkillKind;
  /** Primary language subtag for language skills (for example "my"). */
  target: string | null;
  version: string;
  builtin: boolean;
};

export type TranslationSkill = TranslationSkillSummary & { body: string };

export type SkillInstallStatus =
  | "notInstalled"
  | "installed"
  | "updateAvailable"
  | "modified"
  | "conflict";

/** One coding CLI's copy of a translation skill. */
export type SkillInstall = {
  providerId: string;
  label: string;
  /** User-level skills folder, with the home folder shown as "~". */
  folder: string;
  /** True when the CLI was found on this computer. */
  detected: boolean;
  status: SkillInstallStatus;
};

/** An image a chapter can use: from the EPUB (`book`) or added by the user. */
export type BookResource = {
  /** ZIP-root path; stable identity. */
  href: string;
  name: string;
  mediaType: string;
  /** Byte size for added images; null for book images. */
  size: number | null;
  origin: "book" | "added";
};
