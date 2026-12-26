// The search-history commit policy (SPEC-0014-R75, R147, §5.14, ADR-0111).
//
// A pure state machine and the one place that decides which action records a
// search. It imports no transport, reads no clock, and starts nothing: the
// caller passes what the person did, and sends the one request the policy
// returns through `record_search` (R75, R78). Time records nothing.
import type { MetadataFilter } from "../api/types.ts";

/**
 * Why a search started (R147). `submit`, `retry`, and `replay` are what the
 * person asked for and record at admission; `auto`, a search that started by
 * itself (typing, a filter, a setting, "Show more"), records only through an
 * action on a result.
 */
export type AdmissionMode = "submit" | "retry" | "replay" | "auto";

/** One search as the history knows it. */
export type HistorySearch = {
  /**
   * The same for the searches that are one to the person: a search and the
   * pass of the reranker that follows it.
   */
  id: number;
  /** The query passed to `start_search`. */
  query: string;
  /** The filters passed to `start_search`. */
  filters: MetadataFilter | null;
};

/** Everything the policy needs: the flag, the dialog, what is recorded. */
export type HistoryCommitState = {
  /** `null` until `search_history_enabled` returns (R75). */
  enabled: boolean | null;
  /** The Settings turn-off dialog is open: record nothing (R76). */
  dialogOpen: boolean;
  /** The ids of the searches that are recorded. */
  recorded: ReadonlySet<number>;
};

/** What the caller sends to `record_search`. Never trimmed or transformed. */
export type HistoryRecordRequest = {
  query: string;
  filters: MetadataFilter | null;
};

/** A new state and, when the policy records, the one call it asks for. */
export type HistoryCommitResult = {
  state: HistoryCommitState;
  record: HistoryRecordRequest | null;
};

/** What the policy is told (SPEC-0014 §5.14). */
export type HistoryCommitEvent =
  /** `search_history_enabled` returned, or the engine changed it (R76). */
  | { type: "flag"; enabled: boolean | null }
  /** The Settings turn-off dialog opened or closed (R76). */
  | { type: "turnOffDialog"; open: boolean }
  /** `start_search` admitted a search. A refused one is not told. */
  | { type: "admitted"; mode: AdmissionMode; search: HistorySearch }
  /** Enter or the Search button kept the finished list (R145). */
  | { type: "kept"; search: HistorySearch }
  /** A result was opened, previewed, revealed, or copied from. */
  | { type: "action"; search: HistorySearch };

/** The state of a freshly opened Search view: nothing known or recorded. */
export function initialHistoryCommit(): HistoryCommitState {
  return { enabled: null, dialogOpen: false, recorded: new Set() };
}

/** A stable, order-free key of a filter's predicates (comparison only). */
export function filtersKey(filter: MetadataFilter | null): string {
  if (filter === null || filter === undefined) return "null";
  const folder = filter.folder ?? null;
  return JSON.stringify([
    filter.extensions ?? [],
    filter.modified_after_ns ?? null,
    filter.modified_before_ns ?? null,
    folder === null ? null : (folder.root_id ?? ""),
    folder === null ? null : (folder.relative_prefix ?? ""),
    filter.min_bytes ?? null,
    filter.max_bytes ?? null,
  ]);
}

/** Whether two filters carry the same predicates, `null` included. */
export function filtersEqual(
  left: MetadataFilter | null,
  right: MetadataFilter | null,
): boolean {
  return filtersKey(left) === filtersKey(right);
}

/** Whether the policy may record at all right now (R75, R76). */
export function mayRecord(state: HistoryCommitState): boolean {
  return state.enabled === true && !state.dialogOpen;
}

function record(
  state: HistoryCommitState,
  search: HistorySearch,
): HistoryCommitResult {
  if (!mayRecord(state) || search.query.trim() === "") {
    return { state, record: null };
  }
  return {
    state: { ...state, recorded: new Set([...state.recorded, search.id]) },
    record: { query: search.query, filters: search.filters },
  };
}

/**
 * Applies one event. Pure: the same state and event always give the same
 * result, and the result carries at most one `record_search` request.
 */
export function applyHistoryCommit(
  state: HistoryCommitState,
  event: HistoryCommitEvent,
): HistoryCommitResult {
  switch (event.type) {
    case "flag": {
      const enabled = typeof event.enabled === "boolean" ? event.enabled : null;
      return { state: { ...state, enabled }, record: null };
    }
    case "turnOffDialog":
      return { state: { ...state, dialogOpen: event.open }, record: null };
    case "admitted":
      return event.mode === "auto"
        ? { state, record: null }
        : record(state, event.search);
    case "kept":
      // Each press records, also a second one for the same list (R147).
      return record(state, event.search);
    case "action":
      return state.recorded.has(event.search.id)
        ? { state, record: null }
        : record(state, event.search);
  }
}
