// Snippet text -> render segments (SPEC-0014-R49, R50; SPEC-0011-R9, R32).
//
// A highlight is a UTF-8 byte range into `SearchHit.snippet`, so this module
// walks the string by code points and converts byte offsets, never character
// offsets. The snippet string is never re-sliced, re-flowed, collapsed, or
// normalized: every byte lands in exactly one segment, in text order.
//
// A range that is empty, inverted, outside the text, not on a code-point
// boundary, or overlapping an earlier one is ignored: the highlight is
// dropped and the text is kept (R50). No HTML, Markdown, or markup is ever
// produced (R49): a segment is text plus a style kind.
import type { Highlight } from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";

/** The style of one segment: plain text, or one of the two match kinds. */
export type SegmentKind = "plain" | "exact" | "folded";

/** One contiguous piece of the snippet, exactly as received (R49). */
export type Segment = { text: string; kind: SegmentKind };

/** The CSS style token a kind renders under (§4.11); exact and folded differ. */
export function segmentClass(kind: SegmentKind): string {
  return kind === "plain" ? "snippet-plain" : `snippet-${kind}`;
}

/**
 * The accessible label of a highlighted segment (R49). `Exact` and `Folded`
 * are told apart by this label and the style token, by nothing else; plain
 * text has no label.
 */
export function highlightLabel(kind: SegmentKind): MessageKey | null {
  switch (kind) {
    case "exact":
      return "preview.highlight.exact";
    case "folded":
      return "preview.highlight.folded";
    default:
      return null;
  }
}

/** A code-point boundary: its UTF-8 start byte and its string index. */
type Boundary = { byte: number; index: number };

/** One boundary per code point, plus the end of the text. */
function boundaries(text: string): Boundary[] {
  const out: Boundary[] = [{ byte: 0, index: 0 }];
  let byte = 0;
  let index = 0;
  while (index < text.length) {
    const code = text.codePointAt(index) ?? 0;
    // The UTF-8 width of the code point. A lone surrogate encodes as U+FFFD,
    // which is also three bytes, so the count stays exact for malformed input.
    const width = code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    byte += width;
    index += code > 0xffff ? 2 : 1;
    out.push({ byte, index });
  }
  return out;
}

/** One accepted highlight, in byte offsets and resolved string indices. */
type Range = { start: number; end: number; kind: SegmentKind };

function kindOf(value: unknown): SegmentKind | null {
  return value === "exact" || value === "folded" ? value : null;
}

/**
 * Splits `text` into plain and highlighted segments by `highlights` (R49).
 *
 * Total and pure: a malformed payload (a non-array, a missing field, a
 * non-integer offset, an unknown kind) never throws and never loses text.
 */
export function toSegments(
  text: string,
  highlights: readonly Highlight[] | null | undefined,
): Segment[] {
  if (typeof text !== "string" || text === "") return [];
  const marks = boundaries(text);
  const indexOf = new Map<number, number>();
  for (const mark of marks) indexOf.set(mark.byte, mark.index);
  const total = marks[marks.length - 1].byte;

  const ranges: Range[] = [];
  const list = Array.isArray(highlights) ? highlights : [];
  for (const highlight of list) {
    const start = Number(highlight?.start_utf8);
    const end = Number(highlight?.end_utf8);
    const kind = kindOf(highlight?.kind);
    if (!Number.isInteger(start) || !Number.isInteger(end)) continue;
    // Empty, inverted, negative, or past the end: drop the highlight only.
    if (start < 0 || start >= end || end > total) continue;
    // Not a code-point boundary: slicing here would corrupt the text.
    if (!indexOf.has(start) || !indexOf.has(end)) continue;
    // Overlaps an accepted range (SPEC-0011-R9 says it cannot happen): keep
    // the first, drop the later one, so no text is emitted twice.
    if (ranges.some((range) => start < range.end && end > range.start))
      continue;
    if (kind === null) continue;
    ranges.push({ start, end, kind });
  }
  // The engine emits ascending, non-overlapping ranges (SPEC-0011-R9); sorting
  // protects the text order if a future emitter does not.
  ranges.sort((left, right) => left.start - right.start);

  const segments: Segment[] = [];
  let cursor = 0;
  for (const range of ranges) {
    const startIndex = indexOf.get(range.start) ?? 0;
    const endIndex = indexOf.get(range.end) ?? 0;
    const cursorIndex = indexOf.get(cursor) ?? 0;
    if (startIndex > cursorIndex) {
      segments.push({
        text: text.slice(cursorIndex, startIndex),
        kind: "plain",
      });
    }
    segments.push({ text: text.slice(startIndex, endIndex), kind: range.kind });
    cursor = range.end;
  }
  const tail = indexOf.get(cursor) ?? 0;
  if (tail < text.length)
    segments.push({ text: text.slice(tail), kind: "plain" });
  return segments;
}

/** The truncation flags a snippet carries (SPEC-0011-R5). */
export type TruncationFlags = {
  leading_truncated?: boolean;
  trailing_truncated?: boolean;
};

/** The marker messages a snippet's flags call for, or none (R49). */
export type TruncationMarkers = {
  leading: MessageKey | null;
  trailing: MessageKey | null;
};

/**
 * Maps the truncation flags to the localized marker messages (R49). The
 * snippet string itself is untouched: the marker is a message element, never
 * a character inserted into the text (SPEC-0011-R5, §4.10 rule 4).
 */
export function truncationMarkers(
  flags: TruncationFlags | null | undefined,
): TruncationMarkers {
  return {
    leading:
      flags?.leading_truncated === true ? "preview.truncation.leading" : null,
    trailing:
      flags?.trailing_truncated === true ? "preview.truncation.trailing" : null,
  };
}
