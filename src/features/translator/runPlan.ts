import type { AiRunPlan } from "../../types/ai";

type Translate = (message: string) => string;

/**
 * Lines for the dialog before Generate, e.g. "Translation model · about 4
 * parts · glossary terms in this chapter: 12 of 15" and what is not sent.
 * The General style sends everything in one request, so it has no lines.
 */
export function describeRunPlan(plan: AiRunPlan, t: Translate): string[] {
  if (!plan.translationModel) return [];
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
  const lines = [summary.join(" · ")];
  const notSent = [
    plan.instructionsNotSent ? t("instructions other than glossary terms") : null,
    plan.skillsNotSent ? t("skills") : null,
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
