// The History list's pure view arithmetic (SPEC-0014-R72, R73, R77). It reads
// no clock, calls no transport, and formats nothing: the component asks it
// where the roving focus goes and where focus lands after a delete.
import type { SearchHistoryEntry } from "../api/desktop.ts";

/** Removes a subscription; safe to call more than once. */
export type Subscription = () => void;

/** The keys the History list answers (R73). */
export type HistoryKey = "up" | "down" | "home" | "end" | "pageUp" | "pageDown";

/**
 * The row a key selects in a list of `count` rows, starting from `active`
 * (`-1` when nothing is selected). Arrows stop at the ends (R73).
 */
export function moveHistoryFocus(
  active: number,
  key: HistoryKey,
  count: number,
  pageSize: number,
): number {
  if (count <= 0) return -1;
  const last = count - 1;
  const from = active < 0 || active > last ? 0 : active;
  const page = Math.max(1, Math.floor(pageSize));
  switch (key) {
    case "down":
      return active < 0 ? 0 : Math.min(last, from + 1);
    case "up":
      return active < 0 ? 0 : Math.max(0, from - 1);
    case "home":
      return 0;
    case "end":
      return last;
    case "pageDown":
      return Math.min(last, from + page);
    case "pageUp":
      return Math.max(0, from - page);
  }
}

/**
 * Where focus lands after row `index` is deleted from a list that held
 * `count` rows before (R77): the next row, the previous row when the deleted
 * one was last, and `-1` (the disclosure) when the list is empty.
 */
export function deleteFocusTarget(index: number, count: number): number {
  const remaining = count - 1;
  if (remaining <= 0) return -1;
  if (index >= remaining) return remaining - 1;
  return Math.max(0, index);
}

/**
 * `recorded_at_ms` as the epoch seconds `I18n.dateTime` formats, truncated
 * toward zero (R72, v1 §4.2). Negative values floor toward zero too, so a
 * clock before 1970 still renders the second it names.
 */
export function recordedAtSeconds(recordedAtMs: number): number {
  return Math.trunc(recordedAtMs / 1000);
}

/** The active row index for an id, or `-1` when it is gone. */
export function indexOfEntry(
  entries: readonly SearchHistoryEntry[],
  id: string | null,
): number {
  if (id === null) return -1;
  return entries.findIndex((entry) => entry.id === id);
}

/** The History list has a search field when it holds more entries than this (R158). */
export const HISTORY_SEARCH_MIN_ENTRIES = 10;

/** Text as the history search compares it: no case and no Latin accents. */
function foldForSearch(text: string): string {
  return text
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase();
}

/**
 * The entries whose query contains every word of `search`, in any order and
 * also as a part of a longer word (R158). The order of `entries` stays, and a
 * blank `search` keeps them all.
 */
export function filterHistory(
  entries: readonly SearchHistoryEntry[],
  search: string,
): readonly SearchHistoryEntry[] {
  const words = foldForSearch(search).split(/\s+/).filter(Boolean);
  if (words.length === 0) return entries;
  return entries.filter((entry) => {
    const query = foldForSearch(entry.query);
    return words.every((word) => query.includes(word));
  });
}
