import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import { Extension } from "@tiptap/react";
import { codeTokens } from "../../lib/html/highlight";

const key = new PluginKey<DecorationSet>("codeHighlight");

function decorate(doc: ProseMirrorNode): DecorationSet {
  const decorations: Decoration[] = [];
  doc.descendants((node, pos) => {
    if (node.type.name !== "codeBlock") return true;
    const language = typeof node.attrs.language === "string" ? node.attrs.language : null;
    const start = pos + 1;
    for (const token of codeTokens(node.textContent, language)) {
      decorations.push(
        Decoration.inline(start + token.from, start + token.to, {
          class: token.className,
        }),
      );
    }
    return false;
  });
  return DecorationSet.create(doc, decorations);
}

/**
 * Colors code blocks with highlight.js tokens as view decorations only:
 * the document, undo history and saved XHTML never contain the token spans.
 */
export const CodeHighlight = Extension.create({
  name: "codeHighlight",
  addProseMirrorPlugins() {
    return [
      new Plugin<DecorationSet>({
        key,
        state: {
          init: (_, state) => decorate(state.doc),
          apply: (tr, previous) => (tr.docChanged ? decorate(tr.doc) : previous),
        },
        props: {
          decorations: (state) => key.getState(state),
        },
      }),
    ];
  },
});
