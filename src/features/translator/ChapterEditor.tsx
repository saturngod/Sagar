import Image from "@tiptap/extension-image";
import { Table, TableRow } from "@tiptap/extension-table";
import { DOMParser as ProseMirrorParser } from "@tiptap/pm/model";
import { type Editor, EditorContent, useEditor } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import { useEffect, useRef, useState } from "react";
import { textToHtml } from "../../lib/html/original";
import { BookAnchor } from "./bookAnchor";
import { BookAttributes } from "./bookAttributes";
import { BookCode } from "./bookCode";
import { bookImageView } from "./bookImages";
import { BookTableCell, BookTableHeader, createBookStructure } from "./bookStructure";
import { CodeHighlight } from "./codeHighlight";
import { documentFragment, normalizeRichDocument } from "./richText";
import { SelectionToolbar } from "./SelectionToolbar";
import { useSlashMenu } from "./useSlashMenu";

const ChapterTable = Table.extend({
  renderHTML({ HTMLAttributes }) {
    return ["table", HTMLAttributes, ["tbody", 0]];
  },
});

export function ChapterEditor({
  html,
  disabled,
  onChange,
  onReady,
  onImage,
  active,
  imageBase = "",
  label = "Chapter translation",
  pasteAsBook = false,
}: {
  html: string;
  disabled: boolean;
  onChange: (html: string) => void;
  onReady: (editor: Editor) => void;
  onImage: () => void;
  active: boolean;
  imageBase?: string;
  /** Accessible name of the editor. */
  label?: string;
  /** Join lines that were cut to a fixed width when plain text is pasted. */
  pasteAsBook?: boolean;
}) {
  const keyHandler = useRef<(event: KeyboardEvent) => boolean>(() => false);
  const [initialHtml] = useState(() => normalizeRichDocument(html) || "<p></p>");
  const editor = useEditor({
    extensions: [
      ...createBookStructure(imageBase),
      BookAttributes,
      BookAnchor,
      BookCode,
      CodeHighlight,
      ChapterTable.configure({ resizable: false }),
      TableRow,
      BookTableCell,
      BookTableHeader,
      StarterKit.configure({
        trailingNode: false,
        code: false,
        link: { openOnClick: false, autolink: false },
      }),
      Image.extend({ addNodeView: () => bookImageView(imageBase) }).configure({
        allowBase64: true,
      }),
    ],
    content: initialHtml,
    parseOptions: { preserveWhitespace: true },
    editable: !disabled,
    editorProps: {
      handleKeyDown: (_view, event) => keyHandler.current(event),
      attributes: {
        class: "chapter-editor",
        role: "textbox",
        "aria-label": label,
        "aria-multiline": "true",
      },
      ...(pasteAsBook
        ? {
            clipboardTextParser: (text, context) => {
              const wrapper = document.createElement("div");
              wrapper.innerHTML = textToHtml(text);
              return ProseMirrorParser.fromSchema(context.doc.type.schema).parseSlice(
                wrapper,
                { preserveWhitespace: true, context },
              );
            },
          }
        : {}),
    },
    onUpdate: ({ editor }) => onChange(documentFragment(editor.getHTML())),
  });
  const slashMenu = useSlashMenu(editor, onImage, active && !disabled, keyHandler);
  useEffect(() => {
    if (editor) onReady(editor);
  }, [editor, onReady]);
  useEffect(() => {
    editor?.setEditable(!disabled, false);
  }, [editor, disabled]);
  return (
    <>
      <EditorContent editor={editor} />
      {editor ? <SelectionToolbar editor={editor} active={active && !disabled} /> : null}
      {slashMenu}
    </>
  );
}
