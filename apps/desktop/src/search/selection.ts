// Selection, roving focus, and the anchor reconcile rule (SPEC-0014-R20,
// R28, R136). Pure: a selection is a row key, never an index, so a reorder
// that inserts hits above it does not move it.
import { docOfKey, type ResultRow } from "./emissions.ts";

/** Which key moved the selection (SPEC-0014-R28). */
export type SelectionKey =
  "up" | "down" | "home" | "end" | "pageUp" | "pageDown";

/** The selected row plus the visible page size of the list. */
export type SelectionState = {
  /**
   * The key of the selected row. It stays, and marks no row, while a list
   * that is not final lacks the document.
   */
  selected: string | null;
  page_size: number;
  /** Where that row was last: the arrows start there when it is gone. */
  place: number | null;
};

/** Rows per PageUp/PageDown step when the view has not measured itself. */
export const DEFAULT_PAGE_SIZE = 8;

function pageSize(state: SelectionState): number {
  const size = Math.trunc(Number(state.page_size));
  return Number.isFinite(size) && size > 0 ? size : DEFAULT_PAGE_SIZE;
}

function indexOf(rows: readonly ResultRow[], key: string | null): number {
  return key === null ? -1 : rows.findIndex((row) => row.key === key);
}

/**
 * Moves the selection one step, clamped to the list. With no selection,
 * ArrowDown/PageDown start at the first row, ArrowUp/PageUp at the last. A
 * lost row leaves a gap at its place: down takes the row below the gap, up
 * the row above it. An empty list clears the selection.
 */
export function moveSelection(
  state: SelectionState,
  rows: readonly ResultRow[],
  key: SelectionKey,
): SelectionState {
  if (rows.length === 0) {
    return state.selected === null ? state : { ...state, selected: null };
  }
  const at = indexOf(rows, state.selected);
  const last = rows.length - 1;
  // Where one step down and one step up lead, and what a page adds to a step.
  const below = at >= 0 ? at + 1 : (state.place ?? 0);
  const above = at >= 0 ? at - 1 : (state.place ?? rows.length) - 1;
  const page = at >= 0 || state.place !== null ? pageSize(state) - 1 : 0;
  let target: number;
  switch (key) {
    case "down":
      target = below;
      break;
    case "up":
      target = above;
      break;
    case "home":
      target = 0;
      break;
    case "end":
      target = last;
      break;
    case "pageDown":
      target = below + page;
      break;
    case "pageUp":
      target = above - page;
      break;
    default:
      return state;
  }
  return selectAt(state, rows, Math.max(0, Math.min(last, target)));
}

/** Selects the row at an index of the list. */
export function selectAt(
  state: SelectionState,
  rows: readonly ResultRow[],
  index: number,
): SelectionState {
  const selected = rows[index].key;
  return selected === state.selected && index === state.place
    ? state
    : { ...state, selected, place: index };
}

/**
 * The index of the row that now holds what `key` named, or -1 (R136): the row
 * itself, else a row of its document, else a row that has the document as one
 * of its copies.
 */
export function rowIndex(rows: readonly ResultRow[], key: string): number {
  const same = indexOf(rows, key);
  if (same >= 0) return same;
  const docId = docOfKey(key);
  const document = rows.findIndex((row) => row.hit.doc_id === docId);
  if (document >= 0) return document;
  return rows.findIndex(
    (row) =>
      row.hit.copies?.files.some((file) => file.doc_id === docId) === true,
  );
}

/**
 * Follows the selection into a list (R20, R136). No other row is ever selected
 * instead. While the list can still change (`open`), a document that it lacks
 * stays selected without a mark; after that the selection ends.
 */
export function reconcileSelection(
  state: SelectionState,
  rows: readonly ResultRow[],
  open: boolean,
): SelectionState {
  if (state.selected === null) return state;
  const at = rowIndex(rows, state.selected);
  if (at >= 0) return selectAt(state, rows, at);
  return open ? state : { ...state, selected: null };
}

/** The selected row, or null when nothing (or no longer anything) is selected. */
export function selectedRow(
  state: SelectionState,
  rows: readonly ResultRow[],
): ResultRow | null {
  return rows.find((row) => row.key === state.selected) ?? null;
}
