/** Outermost first: the order in which the Rich schema nests its marks. */
const MARK_ORDER = ["a", "code", "strong", "em", "s", "u"];
const MARKS = "a[href],code,strong,em,s,u";
const BLOCKS =
  "p,h1,h2,h3,h4,h5,h6,ul,ol,li,blockquote,hr,table,div,section,hgroup,article,main,header,footer,aside,figure,figcaption,pre,dl,dt,dd,svg,picture";
/** Attributes that keep their meaning when one element becomes several. */
const REPEATABLE = new Set(["class", "style", "lang", "xml:lang", "dir", "title"]);

const tagOf = (element: Element) => element.tagName.toLowerCase();
/** The code of a <pre><code> block is part of the block, not a mark. */
const isBlockCode = (element: Element) =>
  element.matches("pre > code") && element.parentNode?.childNodes.length === 1;
const isMark = (element: Element) =>
  element.matches(MARKS) && element.childNodes.length > 0 && !isBlockCode(element);

function sameAttributes(left: Element, right: Element): boolean {
  return (
    left.attributes.length === right.attributes.length &&
    Array.from(left.attributes).every(
      (attr) => right.getAttribute(attr.name) === attr.value,
    )
  );
}

type Leaf = { node: Node; marks: Element[] };

/** False when the nesting carries something a set of marks cannot hold. */
function collect(node: Node, marks: Element[], leaves: Leaf[]): boolean {
  if (!(node instanceof Element) || !isMark(node)) {
    if (node.nodeType !== Node.TEXT_NODE || node.textContent)
      leaves.push({ node, marks });
    return true;
  }
  const outer = marks.find((mark) => tagOf(mark) === tagOf(node));
  // <strong><strong> adds nothing, unless the inner element has attributes.
  if (outer && node.attributes.length > 0 && !sameAttributes(outer, node)) return false;
  const inner = outer
    ? marks
    : [...marks, node].sort(
        (a, b) => MARK_ORDER.indexOf(tagOf(a)) - MARK_ORDER.indexOf(tagOf(b)),
      );
  return Array.from(node.childNodes).every((child) => collect(child, inner, leaves));
}

function rebuild(run: Element[]): void {
  if (run.some((element) => element.querySelector(BLOCKS))) return;
  const leaves: Leaf[] = [];
  if (!run.every((element) => collect(element, [], leaves))) return;

  // Plan every wrapper before touching the document, so an unsupported
  // nesting is left exactly as written for the preservation check to report.
  const used = new Set<Element>();
  const plan: { node: Node; keep: number; open: Element[] }[] = [];
  let active: Element[] = [];
  for (const { node, marks } of leaves) {
    let keep = 0;
    while (keep < active.length && keep < marks.length) {
      const [current, next] = [active[keep], marks[keep]];
      if (current !== next) {
        if (tagOf(current) !== tagOf(next) || !sameAttributes(current, next)) break;
        // Neighbouring links or code phrases are separate items, not one.
        if (next.matches("a,code")) return;
      }
      keep++;
    }
    const open = marks.slice(keep);
    for (const mark of open) {
      if (
        used.has(mark) &&
        Array.from(mark.attributes).some((attr) => !REPEATABLE.has(attr.name))
      )
        return; // Splitting would duplicate an ID or other semantics.
      used.add(mark);
    }
    plan.push({ node, keep, open });
    active = [...active.slice(0, keep), ...open];
  }

  const parent = run[0].parentNode;
  if (!parent) return;
  const marker = run[0].ownerDocument.createTextNode("");
  parent.insertBefore(marker, run[0]);
  let wrappers: Node[] = [];
  for (const { node, keep, open } of plan) {
    wrappers = wrappers.slice(0, keep);
    for (const mark of open) {
      const wrapper = mark.cloneNode(false);
      if (wrappers.length) wrappers[wrappers.length - 1].appendChild(wrapper);
      else parent.insertBefore(wrapper, marker);
      wrappers.push(wrapper);
    }
    wrappers[wrappers.length - 1].appendChild(node);
  }
  for (const element of run) element.remove();
  marker.remove();
}

/**
 * Nest links, code and emphasis in the order the Rich editor writes them.
 * `<em><a>…</a></em>` and `<a><em>…</em></a>` format the same text the same
 * way, but editor marks are an ordered set and can only produce the latter.
 * Text, elements and attributes are kept; anything else is left untouched.
 */
export function orderInlineMarks(root: Element): void {
  for (const parent of [root, ...Array.from(root.querySelectorAll("*"))]) {
    if (isMark(parent) || parent.closest("svg,picture")) continue;
    let table = parent.closest("table");
    // These tables are preserved verbatim rather than edited.
    while (table && !table.querySelector("thead,tfoot,caption"))
      table = table.parentElement?.closest("table") ?? null;
    if (table) continue;
    let run: Element[] = [];
    for (const child of [...Array.from(parent.childNodes), null]) {
      if (child instanceof Element && isMark(child)) run.push(child);
      else if (run.length) {
        rebuild(run);
        run = [];
      }
    }
  }
}
