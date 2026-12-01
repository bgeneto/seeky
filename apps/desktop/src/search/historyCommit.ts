// The search-history commit policy (SPEC-0014-R75, §5.14, ADR-0045).
//
// A pure state machine and the one place that decides whether a session is
// recorded. It imports no transport, reads no wall clock, and never calls
// `start_search`: the caller passes the events it observed and the `nowMs` of
// its own timer, and schedules the 2,000 ms dwell itself. Recording, if any,
// is returned as a request the caller sends through `record_search` (R75, R78).
import type { MetadataFilter } from "../api/types.ts";

/** The dwell R75 fixes. The desktop owns it; no setting changes it. */
export const SEARCH_HISTORY_DWELL_MS = 2000;

/** The one session the policy is watching (R75, §5.14). */
export type HistoryPending = {
  /** The admitted session, when the shell returned an id. */
  sessionId: number | null;
  /** The query passed to `start_search`, untrimmed. */
  query: string;
  /** The filters passed to `start_search`. */
  filters: MetadataFilter | null;
  /** At most one record per admitted session. */
  recorded: boolean;
  /** `nowMs + SEARCH_HISTORY_DWELL_MS` once the final emission was applied. */
  deadline: number | null;
};

/** Everything the policy needs: the flag, the dialog, one pending session. */
export type HistoryCommitState = {
  /** `null` until `search_history_enabled` returns (R75). */
  enabled: boolean | null;
  /** The Settings turn-off dialog is open: record nothing (R76). */
  dialogOpen: boolean;
  pending: HistoryPending | null;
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

/**
 * How the pending session was admitted (R75). `submit`, `retry`, and `replay`
 * record at admission; `filters` waits for the dwell or an open/reveal.
 */
export type AdmissionMode = "submit" | "retry" | "replay" | "filters";

/** The observable events of one session (SPEC-0014 §5.14). */
export type HistoryCommitEvent =
  /** `search_history_enabled` returned, or the engine changed it (R76). */
  | { type: "flag"; enabled: boolean | null }
  /** The Settings turn-off dialog opened or closed (R76). */
  | { type: "turnOffDialog"; open: boolean }
  /** `start_search` was admitted. */
  | {
      type: "admitted";
      mode: AdmissionMode;
      sessionId: number | null;
      query: string;
      filters: MetadataFilter | null;
    }
  /** `start_search` was rejected, busy, or never admitted. */
  | { type: "rejected" }
  /** One emission of the active session was applied. */
  | {
      type: "emission";
      final: boolean;
      query: string;
      filters: MetadataFilter | null;
      nowMs: number;
    }
  /** The draft or the filter draft changed. */
  | { type: "draft"; query: string; filters: MetadataFilter | null }
  /** Open, reveal, or Enter on a result loads the preview (R75). */
  | { type: "reveal" }
  /** The dwell timer fired. */
  | { type: "tick"; nowMs: number };

/** The state of a freshly opened Search view: nothing known, nothing pending. */
export function initialHistoryCommit(): HistoryCommitState {
  return { enabled: null, dialogOpen: false, pending: null };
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
  pending: HistoryPending | null,
): HistoryCommitResult {
  if (pending === null) return { state, record: null };
  const recorded: HistoryPending = {
    ...pending,
    recorded: true,
    deadline: null,
  };
  return {
    state: { ...state, pending: recorded },
    record: { query: pending.query, filters: pending.filters },
  };
}

function cancelDeadline(pending: HistoryPending | null): HistoryPending | null {
  if (pending === null || pending.deadline === null) return pending;
  return { ...pending, deadline: null };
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
      const pending =
        enabled === true ? state.pending : cancelDeadline(state.pending);
      return { state: { ...state, enabled, pending }, record: null };
    }
    case "turnOffDialog": {
      const pending = event.open
        ? cancelDeadline(state.pending)
        : state.pending;
      return {
        state: { ...state, dialogOpen: event.open, pending },
        record: null,
      };
    }
    case "admitted": {
      const pending: HistoryPending = {
        sessionId: event.sessionId,
        query: event.query,
        filters: event.filters,
        recorded: false,
        deadline: null,
      };
      const next: HistoryCommitState = { ...state, pending };
      const recordsNow =
        event.mode !== "filters" &&
        mayRecord(next) &&
        event.query.trim() !== "";
      return recordsNow ? record(next, pending) : { state: next, record: null };
    }
    case "rejected":
      // A rejected, busy, or unadmitted start records nothing (R75).
      return { state: { ...state, pending: null }, record: null };
    case "emission": {
      const pending = state.pending;
      if (pending === null) return { state, record: null };
      const sameSubmission =
        event.query === pending.query &&
        filtersEqual(event.filters, pending.filters);
      if (!sameSubmission || pending.recorded) {
        return {
          state: { ...state, pending: cancelDeadline(pending) },
          record: null,
        };
      }
      if (!event.final) return { state, record: null };
      return {
        state: {
          ...state,
          pending: {
            ...pending,
            deadline: event.nowMs + SEARCH_HISTORY_DWELL_MS,
          },
        },
        record: null,
      };
    }
    case "draft": {
      const pending = state.pending;
      if (pending === null) return { state, record: null };
      const unchanged =
        event.query === pending.query &&
        filtersEqual(event.filters, pending.filters);
      if (unchanged) return { state, record: null };
      return {
        state: { ...state, pending: cancelDeadline(pending) },
        record: null,
      };
    }
    case "reveal": {
      const pending = state.pending;
      if (pending === null || pending.recorded || !mayRecord(state)) {
        return { state, record: null };
      }
      if (pending.query.trim() === "") return { state, record: null };
      return record(state, pending);
    }
    case "tick": {
      const pending = state.pending;
      if (pending === null || pending.deadline === null) {
        return { state, record: null };
      }
      if (event.nowMs < pending.deadline) return { state, record: null };
      // The dwell records only while it may; an open turn-off dialog clears
      // the deadline and records nothing (R76).
      if (!mayRecord(state)) {
        return {
          state: { ...state, pending: cancelDeadline(pending) },
          record: null,
        };
      }
      return record(state, pending);
    }
  }
}

/**
 * Milliseconds until the pending dwell fires, or `null` when no dwell is
 * pending. The caller schedules its timer with this and feeds the fire back as
 * a `tick` carrying its own clock.
 */
export function dwellDelay(
  state: HistoryCommitState,
  nowMs: number,
): number | null {
  const deadline = state.pending?.deadline ?? null;
  if (deadline === null) return null;
  return Math.max(0, deadline - nowMs);
}
