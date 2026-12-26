import { Code } from "@tiptap/extension-code";

/**
 * Inline code that can also be bold, italic, struck through or linked. The
 * stock mark excludes every other mark, which would drop that formatting.
 * The priority nests it inside links and around emphasis, so emphasis within a
 * code phrase does not split it. Keep MARK_ORDER in inlineMarks.ts in step.
 */
export const BookCode = Code.extend({ excludes: "code", priority: 500 });
