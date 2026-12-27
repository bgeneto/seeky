// Why a row is there (SPEC-0014-R139), as the engine says it in `words` and
// `why` (SPEC-0002-R79). Pure: it counts and matches nothing itself.
import type { HitWhy, HitWord, QueryWord } from "../api/types.ts";
import type { I18n } from "../i18n/messages.ts";

type PartKey =
  | "search.why.name"
  | "search.why.folder"
  | "search.why.text"
  | "search.why.missing";

/** One part of the line of a row, with the words that it names. */
export type ReasonPart =
  | { key: PartKey; words: string[] }
  | { key: "search.why.meaning"; words: null };

export type RowReasons = {
  parts: ReasonPart[];
  /**
   * The row says, in place of its snippet, that its text has none of the words.
   */
  noneInText: boolean;
};

const PLACES: readonly [PartKey, (word: HitWord) => boolean][] = [
  ["search.why.name", (word) => word.in_name],
  ["search.why.folder", (word) => word.in_folder],
  ["search.why.text", (word) => word.in_text],
];

/**
 * The line of one row. Each word is said once, under the first of name,
 * folder, and text that has it. A word that was not searched in the whole
 * text is never called missing.
 */
export function rowReasons(
  words: readonly QueryWord[],
  why: HitWhy,
  matched: readonly string[],
  fileOnly: boolean,
): RowReasons {
  if (words.length === 0) return { parts: [], noneInText: false };
  const has = new Map(why.words.map((entry) => [entry.word, entry]));
  const byMeaning = matched.includes("semantic");
  const noneInText =
    !fileOnly &&
    !byMeaning &&
    words.every((word) => word.whole_text) &&
    !why.words.some((entry) => entry.in_text);

  const placed = new Set<number>();
  const parts: ReasonPart[] = [];
  for (const [key, holds] of PLACES) {
    const here: string[] = [];
    words.forEach(({ word }, at) => {
      const entry = has.get(at);
      if (entry === undefined || placed.has(at) || !holds(entry)) return;
      placed.add(at);
      here.push(word);
    });
    if (here.length > 0) parts.push({ key, words: here });
  }
  if (parts.length === 0 && byMeaning) {
    return { parts: [{ key: "search.why.meaning", words: null }], noneInText };
  }
  const missing = words
    .filter((word, at) => word.whole_text && !placed.has(at))
    .map(({ word }) => word);
  if (missing.length > 0) {
    parts.push({ key: "search.why.missing", words: missing });
  }
  return { parts, noneInText };
}

/** The text of the line, or `null` when the row has none. */
export function reasonLine(
  i18n: I18n,
  reasons: RowReasons | null,
): string | null {
  if (reasons === null || reasons.parts.length === 0) return null;
  return reasons.parts
    .map((part) =>
      part.words === null
        ? i18n.t(part.key)
        : i18n.t(part.key, { words: i18n.list(part.words) }),
    )
    .join(" · ");
}
