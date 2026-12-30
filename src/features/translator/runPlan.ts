import type { AiRunPlan } from "../../types/ai";

type Translate = (message: string) => string;

/**
 * Lines for the dialog before Generate, e.g. "Translation model · about 4
 * parts · glossary terms in this chapter: 12 of 15" and what is not sent.
 * The General style sends everything in one request, so it only says how many
 * listed names go with the chapter.
 */
export function describeRunPlan(plan: AiRunPlan, t: Translate): string[] {
  const names =
    plan.names > 0
      ? [
          t("Names from this book’s list in this chapter: {used} of {total}")
            .replace("{used}", String(plan.namesInChapter))
            .replace("{total}", String(plan.names)),
        ]
      : [];
  if (!plan.translationModel) return names;
  const summary = [
    t("Translation model"),
    plan.parts > 1
      ? t("about {parts} parts").replace("{parts}", String(plan.parts))
      : t("one request"),
  ];
  if (plan.glossaryTerms > 0) {
    summary.push(
      t("glossary terms in this chapter: {used} of {total}")
        .replace("{used}", String(plan.glossaryTermsInChapter))
        .replace("{total}", String(plan.glossaryTerms)),
    );
  }
  const lines = [summary.join(" · "), ...names];
  const notSent = [
    plan.instructionsNotSent ? t("instructions other than glossary terms") : null,
    plan.skillsNotSent ? t("skills") : null,
    plan.namesNotSent ? t("names from this book’s list") : null,
  ].filter((item): item is string => item !== null);
  if (notSent.length > 0) {
    lines.push(
      t("Not sent: {items} (translation models don’t follow them).").replace(
        "{items}",
        notSent.join(", "),
      ),
    );
  }
  return lines;
}
