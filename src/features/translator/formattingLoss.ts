import type { FormattingLoss } from "../../types/ai";

type Translate = (message: string) => string;

/** Reader-facing names for the elements the loss check counts. */
const KIND_LABEL: Record<string, string> = {
  em: "italics",
  i: "italics",
  strong: "bold",
  b: "bold",
  a: "links",
  img: "images",
  sup: "superscripts",
  sub: "subscripts",
  ruby: "ruby text",
  span: "styled text",
};

/**
 * One sentence for the proposal review, e.g. "Formatting was lost in 3 of
 * 60 sections (italics, links): 4, 12, 31. …".
 */
export function describeFormattingLoss(loss: FormattingLoss, t: Translate): string {
  const kinds = Array.from(
    new Set(loss.elements.map((name) => t(KIND_LABEL[name] ?? "other formatting"))),
  ).join(", ");
  const listed = loss.sections.join(", ");
  const more = loss.sectionCount > loss.sections.length ? ", …" : "";
  return t(
    "Formatting was lost in {count} of {total} sections ({kinds}): {sections}. Insert the proposal and fix these sections in the editor, or generate again.",
  )
    .replace("{count}", String(loss.sectionCount))
    .replace("{total}", String(loss.totalSections))
    .replace("{kinds}", kinds)
    .replace("{sections}", `${listed}${more}`);
}
