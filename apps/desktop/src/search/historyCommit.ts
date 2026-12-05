// The search-history commit policy (SPEC-0014-R75, §5.14, ADR-0045).
//
// A pure state machine and the one place that decides whether a session is
// recorded. It imports no transport, reads no wall clock, and never calls
// `start_search`: the caller passes the events it observed and the `nowMs` of
// its own timer, and sends the one request the policy returns through
// `record_search` (R75, R78).
//
// One session's life, in events: `admitted` registers the submission before
// the call, `confirmed` marks it admitted (and records the explicit modes),
// `rejected` drops it, `emission`/`draft` move the dwell deadline, `reveal`
// records an uncommitted submission, and `tick` fires the dwell.
import type { MetadataFilter } from "../api/types.ts";

/** The dwell R75 fixes. The desktop owns it; no setting changes it. */
export const SEARCH_HISTORY_DWELL_MS = 2000;

/**
 * How a session was admitted (R75). `submit`, `retry`, and `replay` record at
 * admission; `filters` and `auto` record only through the dwell or an open/reveal.
 */
export type AdmissionMode = "submit" | "retry" | "replay" | "filters" | "auto";

/** The one session the policy is watching (R75, §5.14). */
export type HistoryPending = {
  /** How it was admitted, which decides whether admission records. */
  mode: AdmissionMode;
  /** The admitted session, when the shell returned an id. */
  sessionId: number | null;
  /** The query passed to `start_search`, untrimmed. */
  query: string;
  /** The filters passed to `start_search`. */
  filters: MetadataFilter | null;
  /** The shell admitted the call; only then may a session be recorded. */
  confirmed: boolean;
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

/** The observable events of one session (SPEC-0014 §5.14). */
export type HistoryCommitEvent =
  /** `search_history_enabled` returned, or the engine changed it (R76). */
  | { type: "flag"; enabled: boolean | null }
  /** The Settings turn-off dialog opened or closed (R76). */
  | { type: "turnOffDialog"; open: boolean }
  /** A submission was handed to `start_search`; nothing is recorded yet. */
  | {
      type: "admitted";
      mode: AdmissionMode;
      sessionId: number | null;
      query: string;
      filters: MetadataFilter | null;
    }
  /** The shell admitted the call (the id is known); this may record. */
  | { type: "confirmed"; sessionId: number | null }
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

function sameSubmission(
  pending: HistoryPending,
  query: string,
  filters: MetadataFilter | null,
): boolean {
  return query === pending.query && filtersEqual(filters, pending.filters);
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
        mode: event.mode,
        sessionId: event.sessionId,
        query: event.query,
        filters: event.filters,
        confirmed: false,
        recorded: false,
        deadline: null,
      };
      return { state: { ...state, pending }, record: null };
    }
    case "confirmed": {
      const pending = state.pending;
      if (pending === null) return { state, record: null };
      const confirmed: HistoryPending = {
        ...pending,
        confirmed: true,
        sessionId: event.sessionId ?? pending.sessionId,
      };
      const next: HistoryCommitState = { ...state, pending: confirmed };
      const recordsNow =
        confirmed.mode !== "filters" &&
        confirmed.mode !== "auto" &&
        mayRecord(next) &&
        confirmed.query.trim() !== "";
      return recordsNow
        ? record(next, confirmed)
        : { state: next, record: null };
    }
    case "rejected":
      // A rejected, busy, or unadmitted start records nothing (R75).
      return { state: { ...state, pending: null }, record: null };
    case "emission": {
      const pending = state.pending;
      if (pending === null) return { state, record: null };
      if (
        !sameSubmission(pending, event.query, event.filters) ||
        pending.recorded
      ) {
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
      if (sameSubmission(pending, event.query, event.filters)) {
        return { state, record: null };
      }
      return {
        state: { ...state, pending: cancelDeadline(pending) },
        record: null,
      };
    }
    case "reveal": {
      const pending = state.pending;
      if (pending === null || !pending.confirmed || pending.recorded) {
        return { state, record: null };
      }
      if (!mayRecord(state) || pending.query.trim() === "") {
        return { state, record: null };
      }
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
      if (!mayRecord(state) || !pending.confirmed) {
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
