// Selection, roving focus, and the anchor reconcile rule (SPEC-0014-R20,
// R28). Pure: a selection is a row key, never an index, so a reorder that
// inserts hits above it does not move it.
import type { ResultRow } from "./emissions.ts";

/** Which key moved the selection (SPEC-0014-R28). */
export type SelectionKey =
  "up" | "down" | "home" | "end" | "pageUp" | "pageDown";

/** The selected hit identity plus the visible page size of the list. */
export type SelectionState = {
  selected: string | null;
  page_size: number;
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
 * ArrowDown/PageDown start at the first row, ArrowUp/PageUp at the last.
 * An empty list clears the selection.
 */
export function moveSelection(
  state: SelectionState,
  rows: readonly ResultRow[],
  key: SelectionKey,
): SelectionState {
  if (rows.length === 0) {
    return state.selected === null ? state : { ...state, selected: null };
  }
  const current = indexOf(rows, state.selected);
  const at = current < 0 ? null : current;
  const last = rows.length - 1;
  let next: number;
  switch (key) {
    case "down":
      next = at === null ? 0 : Math.min(last, at + 1);
      break;
    case "up":
      next = at === null ? last : Math.max(0, at - 1);
      break;
    case "home":
      next = 0;
      break;
    case "end":
      next = last;
      break;
    case "pageDown":
      next = at === null ? 0 : Math.min(last, at + pageSize(state));
      break;
    case "pageUp":
      next = at === null ? last : Math.max(0, at - pageSize(state));
      break;
    default:
      return state;
  }
  const selected = rows[next].key;
  return selected === state.selected ? state : { ...state, selected };
}

/**
 * Keeps the selected hit across an emission and, when it is gone, moves the
 * anchor to the nearest surviving neighbour — never back to the first row
 * (R20). Without the previous rows there is no anchor to follow, so a lost
 * selection is cleared instead of guessed.
 */
export function reconcileSelection(
  state: SelectionState,
  rows: readonly ResultRow[],
  previousRows: readonly ResultRow[] = [],
): SelectionState {
  if (state.selected === null) return state;
  if (rows.length === 0) return { ...state, selected: null };
  if (rows.some((row) => row.key === state.selected)) return state;
  const anchor = indexOf(previousRows, state.selected);
  if (anchor < 0) return { ...state, selected: null };
  const neighbour = rows[Math.min(anchor, rows.length - 1)];
  return neighbour.key === state.selected
    ? state
    : { ...state, selected: neighbour.key };
}

/** The selected row, or null when nothing (or no longer anything) is selected. */
export function selectedRow(
  state: SelectionState,
  rows: readonly ResultRow[],
): ResultRow | null {
  return rows.find((row) => row.key === state.selected) ?? null;
}
