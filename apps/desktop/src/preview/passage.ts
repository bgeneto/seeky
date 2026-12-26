// Where the passage that matched begins in what a preview shows
// (SPEC-0014-R138). The engine does the same for HTML
// (`seeky_core::find_passage`); both pass
// `tests/fixtures/preview-passage/examples.json`.
import { foldChar } from "./markdown.ts";

/** The characters of a passage that count. */
const MAX_PASSAGE_CHARS = 200;

/** Elements whose end counts as white space. */
const BLOCKS: ReadonlySet<string> = new Set(
  (
    "ADDRESS ARTICLE ASIDE BLOCKQUOTE BR CAPTION DD DETAILS DIV DL DT " +
    "FIGCAPTION FIGURE FOOTER H1 H2 H3 H4 H5 H6 HEADER HR LI MAIN NAV OL P " +
    "PRE SECTION SUMMARY TABLE TBODY TD TFOOT TH THEAD TR UL"
  ).split(" "),
);

/**
 * `text` as it is compared (case and accents folded, every run of white space
 * one space, the ends cut), and for each code unit of the result the place in
 * `text` of the character that it comes from.
 */
function folded(text: string): { out: string; origin: number[] } {
  let out = "";
  const origin: number[] = [];
  let at = 0;
  let space: number | null = null;
  const put = (piece: string, from: number) => {
    out += piece;
    while (origin.length < out.length) origin.push(from);
  };
  for (const ch of text) {
    const start = at;
    at += ch.length;
    if (/\p{White_Space}/u.test(ch)) {
      if (out !== "") space ??= start;
      continue;
    }
    const piece = foldChar(ch);
    if (piece === "") continue;
    if (space !== null) put(" ", space);
    space = null;
    put(piece, start);
  }
  return { out, origin };
}

/** Where the passage first stands in `text`, or null when it does not. */
function findPassage(text: string, passage: string): number | null {
  const wanted = folded(
    Array.from(passage).slice(0, MAX_PASSAGE_CHARS).join(""),
  ).out;
  if (wanted === "") return null;
  const searched = folded(text);
  const at = searched.out.indexOf(wanted);
  return at < 0 ? null : searched.origin[at];
}

/**
 * Where the passage begins in the text that `content` shows. Elements that
 * match `skip` are not part of that text.
 */
export function passagePlace(
  content: Element,
  passage: string,
  skip?: string,
): Range | null {
  let text = "";
  const runs: { node: Node; from: number }[] = [];
  const walk = (parent: Node) => {
    for (const node of parent.childNodes) {
      if (node.nodeType === Node.TEXT_NODE) {
        runs.push({ node, from: text.length });
        text += node.textContent ?? "";
      } else if (node instanceof Element) {
        if (skip !== undefined && node.matches(skip)) continue;
        const block = BLOCKS.has(node.tagName);
        if (block) text += " ";
        walk(node);
        if (block) text += " ";
      }
    }
  };
  walk(content);

  const at = findPassage(text, passage);
  if (at === null) return null;
  for (let index = runs.length - 1; index >= 0; index -= 1) {
    const { node, from } = runs[index];
    if (from > at) continue;
    const range = content.ownerDocument.createRange();
    range.setStart(node, at - from);
    return range;
  }
  return null;
}

/** The nearest box around `element` that scrolls up and down. */
function scroller(element: Element): Element | null {
  for (let box: Element | null = element; box; box = box.parentElement) {
    if (
      box.scrollHeight > box.clientHeight &&
      /auto|scroll/.test(getComputedStyle(box).overflowY)
    ) {
      return box;
    }
  }
  return null;
}

/** Scrolls a place into view, and opens what hides it. */
export function showPlace(place: Element | Range): void {
  const element =
    place instanceof Element ? place : place.startContainer.parentElement;
  if (element === null) return;
  for (let box = element.closest("details"); box;) {
    box.open = true;
    box = box.parentElement?.closest("details") ?? null;
  }
  element.scrollIntoView?.({ block: "center" });
  if (place instanceof Element) return;
  // In a long run of text, such as a block of code, the place can still be
  // out of sight.
  const at = place.getBoundingClientRect?.();
  const box = scroller(element);
  if (at !== undefined && box !== null) {
    box.scrollTop +=
      at.top - box.getBoundingClientRect().top - box.clientHeight / 2;
  }
}
