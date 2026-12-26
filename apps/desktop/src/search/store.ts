// The progressive search store (SPEC-0014-R19-R27, §5.6-§5.7). A pure
// reducer: intents in, a new state out. It never calls IPC, reads a clock,
// formats copy, logs, or persists (R30). The controller (`controller.ts`)
// performs the calls; the view (`SearchView.tsx`) renders this state.
import type { SearchHistoryEntry } from "../api/desktop.ts";
import type {
  FilterKind,
  FilterReport,
  MetadataFilter,
  MissingMeaning,
  SearchUpdate,
  SessionFailure,
  SessionFailureCause,
  SessionId,
  StageName,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";
import {
  applyUpdate,
  stageName,
  type ResultRow,
  type ResultView,
  type SearchPart,
} from "./emissions.ts";
import {
  emptyFilterDraft,
  fromMetadataFilter,
  toMetadataFilter,
  type FilterDraft,
} from "./filters.ts";
import { filtersEqual } from "./historyCommit.ts";
import { DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT } from "./resultLimit.ts";
import { acceptUpdate, newSlot, type SessionSlot } from "./session.ts";
import {
  DEFAULT_PAGE_SIZE,
  moveSelection,
  reconcileSelection,
  rowIndex,
  selectAt,
  selectedRow,
  type SelectionKey,
  type SelectionState,
} from "./selection.ts";

/** Where one search sits in the §5.6 lifecycle. */
export type SearchStatus = "idle" | "starting" | "streaming" | "settled";

/** How the session ended; `null` while it runs. */
export type TerminalOutcome =
  "completed" | "cancelled" | "superseded" | "failed";

/** The stage narrative of the active session (R24). */
export type StageLine = {
  stage: StageName;
  sequence: number;
  took_ms: number;
  is_final: boolean;
};

/** What one search asked for. */
export type SearchRun = {
  /** The same for a search and the searches that only extend it (R147). */
  id: number;
  /** The text of the search, its ends cut. */
  text: string;
  filters: MetadataFilter | null;
  /** The number of rows that the setting asks for. */
  limit: number;
  /** A search of "Show more", which asks for the largest list (R146). */
  more: boolean;
  /** Whether reranking was on. */
  reranking: boolean;
  utcOffsetMinutes: number;
  /** Whether it said that the person was still writing (R135). */
  typing: boolean;
  /** Whether it stopped before the reranker, whose pass is then still due. */
  capped: boolean;
  /**
   * Enter may keep its list once (R145): the search started by itself and no
   * Enter has kept the list yet.
   */
  keepable: boolean;
};

/** What a search asks for besides its text and filters. */
export type RunSettings = Omit<SearchRun, "text" | "filters">;

/** The settings of the search that would start at this moment. */
export type SearchSettings = Pick<
  SearchRun,
  "limit" | "reranking" | "utcOffsetMinutes"
>;

const NO_SETTINGS: RunSettings = {
  id: 0,
  limit: DEFAULT_SEARCH_LIMIT,
  more: false,
  reranking: false,
  utcOffsetMinutes: 0,
  typing: false,
  capped: false,
  keepable: false,
};

/** Everything the search view renders. */
export type SearchState = {
  status: SearchStatus;
  /** The in-memory query input; never persisted (R30). */
  draft: string;
  /** The query of the last submit, kept only to offer a retry (R27). */
  lastQuery: string | null;
  /** The filters of the last submit, in memory only (R30, §5.8). */
  filters: MetadataFilter | null;
  /** The filter form; the chips are its view (R37, R40). Never persisted. */
  filterDraft: FilterDraft;
  /** A predicate the index cannot serve, named by kind only (R39). */
  filterUnavailable: FilterKind | null;
  slot: SessionSlot | null;
  /** The last adopted list; rows are the engine's order (R19). */
  view: ResultView | null;
  /** The search that made that list (R143). */
  shown: SearchRun | null;
  /** The search of the last submit, which may not have a list yet. */
  asked: SearchRun | null;
  /**
   * Whether the last update of `asked` marks a word by its start; `null` before
   * its first update (R148).
   */
  askedByStart: boolean | null;
  stage: StageLine | null;
  selection: SelectionState;
  outcome: TerminalOutcome | null;
  /**
   * The typed cause of a terminal `Failed` (SPEC-0002 v2.1 §10.4.1), or null.
   * Only a category: never the `SessionError` text, a path, or content (R27).
   */
  failure: SessionFailureCause | null;
  /** A `SearchBusy` transient notice; never a modal (R26). */
  busy: boolean;
  /** The query a failed session may retry (R27). */
  retry: { query: string; filters: MetadataFilter | null } | null;
  /** What a `SearchBusy` or rejected filter restores to (R26, R39). */
  resume: {
    status: SearchStatus;
    stage: StageLine | null;
    filters: MetadataFilter | null;
    lastQuery: string | null;
    asked: SearchRun | null;
    askedByStart: boolean | null;
  } | null;
  /** History disclosure open/closed; starts false, never persisted (R72). */
  historyOpen: boolean;
  /** Entries returned by `list_search_history`, in the engine's order (R72). */
  historyEntries: SearchHistoryEntry[];
  /** Generic localized history error; never carries query or raw text (R78). */
  historyError: MessageKey | null;
};

/** A status line descriptor the view localizes (never a formatted string). */
export type StatusLine =
  | { key: "search.status.searching" }
  | { key: "search.status.refining"; stage: StageName; count: number }
  | { key: "search.results.count"; count: number; elapsedMs: number }
  | { key: "search.status.noResultsYet" };

/** The empty state of a fresh search view. */
export function initialSearchState(
  options: { pageSize?: number } = {},
): SearchState {
  return {
    status: "idle",
    draft: "",
    lastQuery: null,
    filters: null,
    filterDraft: emptyFilterDraft(),
    filterUnavailable: null,
    slot: null,
    view: null,
    shown: null,
    asked: null,
    askedByStart: null,
    stage: null,
    selection: {
      selected: null,
      page_size: options.pageSize ?? DEFAULT_PAGE_SIZE,
      place: null,
    },
    outcome: null,
    failure: null,
    busy: false,
    retry: null,
    resume: null,
    historyOpen: false,
    historyEntries: [],
    historyError: null,
  };
}

/** A keystroke: it changes the draft and starts no session (R23). */
export function setDraft(state: SearchState, draft: string): SearchState {
  if (state.draft === draft) return state;
  // Without a text no list is on screen, so its selection ends, and the next
  // list is another one: the arrows start at its top (R136).
  const selection =
    draft.trim() === ""
      ? { ...state.selection, selected: null, place: null }
      : state.selection;
  return { ...state, draft, selection };
}

/**
 * An explicit submit: keep the rendered list and the slot until the new
 * session's first non-empty or final update replaces it (R22, R25). The
 * engine supersedes the previous session; the UI shows no flash and no error.
 *
 * The draft is the user's text and stays as typed: a live search fires
 * mid-typing, so writing the trimmed query back would eat the space the user
 * just typed (R23). Paths that restore a query (history replay) set the draft
 * themselves.
 */
export function submitSearch(
  state: SearchState,
  query: string,
  filters: MetadataFilter | null = state.filters,
  adoption: UpdateAdoption & { run?: Partial<RunSettings> } = {},
): SearchState {
  const text = query.trim();
  if (text === "") return state;
  // Where a `SearchBusy` (which cancels nothing) returns to.
  const resumeStatus: SearchStatus = state.slot
    ? state.slot.terminal
      ? state.view
        ? "settled"
        : "idle"
      : "streaming"
    : state.view
      ? "settled"
      : "idle";
  // A silent Tier-2 upgrade (`stageFloor` set) keeps the rendered stage line
  // and avoids resetting `status` to `"starting"` so the status bar never
  // flickers to "Searching..." over an already-rendered Refined list.
  const preservedStage =
    (adoption.stageFloor ?? null) !== null ? previousStageLine(state) : null;
  return {
    ...state,
    lastQuery: text,
    filters,
    asked: { ...NO_SETTINGS, ...adoption.run, text, filters },
    askedByStart: null,
    status: preservedStage !== null ? "streaming" : "starting",
    stage: preservedStage,
    outcome: null,
    failure: null,
    busy: false,
    retry: null,
    filterUnavailable: null,
    resume: {
      status: resumeStatus,
      stage: state.stage,
      filters: state.filters,
      lastQuery: state.lastQuery,
      asked: state.asked,
      askedByStart: state.askedByStart,
    },
  };
}

/**
 * The admitted session id, when the shell returns it. Adopting it early lets
 * Escape cancel before the first update; an id already adopted from an update
 * wins, and a lower id is stale (R21).
 */
export function sessionStarted(state: SearchState, id: SessionId): SearchState {
  if (state.outcome !== null) return state;
  if (state.status !== "starting" && state.status !== "streaming") return state;
  if (!Number.isFinite(id)) return state;
  if (state.slot !== null) {
    if (state.slot.id >= id) return state;
  }
  return { ...state, slot: newSlot(id) };
}

/**
 * The stage rank of one emission. `unknown` never outranks a known stage, so a
 * malformed value can never suppress a rendered list.
 */
const STAGE_RANK: Record<StageName, number> = {
  unknown: -1,
  instant: 0,
  hybrid: 1,
  refined: 2,
  reranked: 3,
};

/** The stage line the rendered list belongs to, when the slot lost its own. */
function previousStageLine(state: SearchState): StageLine | null {
  if (state.stage !== null) return state.stage;
  const view = state.view;
  if (view === null) return null;
  return {
    stage: view.stage,
    sequence: view.sequence,
    took_ms: view.took_ms,
    is_final: view.is_final,
  };
}

/**
 * How one update may be adopted (SPEC-0002-R28 two-tier live search).
 *
 * `stageFloor` is the stage the rendered list may not go below: a Tier-2
 * upgrade of the same query restarts the pipeline at `Instant`, and its
 * lexical-only emissions must never replace the `Refined` list already on
 * screen (no flicker back to `Instant`).
 */
export type UpdateAdoption = {
  stageFloor?: StageName | null;
};

/**
 * Applies one emission of the active session. Updates from an older session,
 * a non-increasing sequence, or after a terminal outcome are discarded without
 * touching the list, the counters, the selection, or the focus (R21).
 *
 * An update whose stage is below `adoption.stageFloor` advances the session
 * slot but keeps the rendered list and the stage narrative: the view never
 * regresses from `Refined` to `Instant`/`Hybrid`.
 */
export function applySearchUpdate(
  state: SearchState,
  update: SearchUpdate,
  adoption: UpdateAdoption = {},
): SearchState {
  if (state.outcome !== null) return state;
  if (state.status !== "starting" && state.status !== "streaming") return state;
  const id = Number(update?.session_id);
  if (!Number.isFinite(id)) return state;
  if (state.slot !== null && id < state.slot.id) return state;
  const base =
    state.slot === null || id > state.slot.id ? newSlot(id) : state.slot;
  const accepted = acceptUpdate(base, update);
  if (!accepted.applied) return state;
  const slot = accepted.slot;

  const incoming = stageName(update.stage);
  const floor = adoption.stageFloor ?? null;
  const belowFloor =
    floor !== null &&
    update.is_final !== true &&
    STAGE_RANK[incoming] < STAGE_RANK[floor];
  const hits = Array.isArray(update.response?.hits) ? update.response.hits : [];
  const adopt = !belowFloor && (update.is_final === true || hits.length > 0);
  const view = adopt ? applyUpdate(state.view, update) : state.view;
  const shown = adopt ? state.asked : state.shown;
  const selection = adopt
    ? reconcileSelection(
        state.selection,
        view?.rows ?? [],
        update.is_final !== true,
      )
    : state.selection;
  const emitted: StageLine = {
    stage: incoming,
    sequence: Number(update.sequence) || 0,
    took_ms: Number(update.response?.took_ms) || 0,
    is_final: update.is_final === true,
  };
  // Below the floor the narrative stays where the rendered list is: the
  // session that produced it may since have reset the line (`submitSearch`).
  const stage: StageLine | null = belowFloor
    ? previousStageLine(state)
    : emitted;
  return {
    ...state,
    slot,
    view,
    shown,
    askedByStart: (update.marks ?? []).some((mark) => mark.start),
    stage,
    selection,
    status: update.is_final === true ? "settled" : "streaming",
    outcome: update.is_final === true ? "completed" : null,
    failure: null,
    busy: false,
    retry: null,
    filterUnavailable: null,
    resume: null,
  };
}

/** A search that ends without a final list leaves the list as it is (R136). */
function selectionAtTheEnd(state: SearchState): SelectionState {
  return reconcileSelection(state.selection, resultRows(state), false);
}

/**
 * Records how the session ended. `cancelled` and `superseded` are not errors
 * (R27); `failed` keeps the last list and offers one retry; the typed
 * `SessionError` text never enters this state.
 */
export function sessionFinished(
  state: SearchState,
  outcome: TerminalOutcome,
): SearchState {
  if (state.outcome !== null) return state;
  const slot = state.slot === null ? null : { ...state.slot, terminal: true };
  const selection = selectionAtTheEnd(state);
  if (outcome === "failed") {
    const query = state.lastQuery ?? state.draft.trim();
    return {
      ...state,
      selection,
      status: "settled",
      slot,
      outcome: "failed",
      failure: null,
      busy: false,
      retry: query === "" ? null : { query, filters: state.filters },
      resume: null,
    };
  }
  return {
    ...state,
    selection,
    status: "settled",
    slot,
    outcome,
    failure: null,
    busy: false,
    retry: null,
    resume: null,
  };
}

/**
 * The engine's one terminal `SessionFailure` (SPEC-0002 v2.1 §10.4.1, D-0132),
 * arriving after the updates the session kept. It keeps the last rendered
 * list, records only the typed cause, and offers one retry of the same query
 * (R27). A failure from a session that is no longer active, or a second
 * terminal message, changes nothing (R21).
 */
export function sessionFailed(
  state: SearchState,
  failure: SessionFailure,
): SearchState {
  if (state.outcome !== null) return state;
  if (state.status !== "starting" && state.status !== "streaming") return state;
  const id = Number(failure.session_id);
  if (!Number.isFinite(id) || id < 0) return state;
  if (state.slot !== null) {
    if (state.status === "starting" || state.slot.terminal) {
      if (id < state.slot.id || (id === state.slot.id && state.slot.terminal)) {
        return state;
      }
    } else if (state.slot.id !== id) {
      return state;
    }
  }
  const query = state.lastQuery ?? state.draft.trim();
  return {
    ...state,
    selection: selectionAtTheEnd(state),
    status: "settled",
    slot: {
      id,
      last_sequence: state.slot?.last_sequence ?? null,
      terminal: true,
    },
    outcome: "failed",
    failure: failure.cause,
    busy: false,
    retry: query === "" ? null : { query, filters: state.filters },
    resume: null,
  };
}

/**
 * `start_search` returned `SearchBusy`: no session started, the previous list
 * stays, and the transient notice is the only change (R26). The next explicit
 * submit is the retry path; nothing here retries.
 */
export function searchBusy(state: SearchState): SearchState {
  return {
    ...state,
    status: state.resume?.status ?? (state.view ? "settled" : "idle"),
    stage: state.resume?.stage ?? state.stage,
    filters: state.resume?.filters ?? state.filters,
    lastQuery: state.resume?.lastQuery ?? state.lastQuery,
    asked: state.resume?.asked ?? state.asked,
    askedByStart: state.resume?.askedByStart ?? state.askedByStart,
    busy: true,
    retry: null,
    filterUnavailable: null,
    resume: null,
  };
}

/**
 * A filter predicate the index cannot serve (`MetadataUnavailable`, R39):
 * keep the previous list and its filters, name only the predicate kind, and
 * offer its removal. The engine's error text never enters the state.
 */
export function filterUnavailable(
  state: SearchState,
  kind: FilterKind,
): SearchState {
  return {
    ...state,
    status: state.resume?.status ?? (state.view ? "settled" : "idle"),
    stage: state.resume?.stage ?? state.stage,
    filters: state.resume?.filters ?? state.filters,
    lastQuery: state.resume?.lastQuery ?? state.lastQuery,
    asked: state.resume?.asked ?? state.asked,
    askedByStart: state.resume?.askedByStart ?? state.askedByStart,
    filterUnavailable: kind,
    busy: false,
    retry: null,
    resume: null,
  };
}

/** Edits the in-memory filter form; the controller searches with it (R142). */
export function setFilterDraft(
  state: SearchState,
  draft: FilterDraft,
): SearchState {
  return {
    ...state,
    filterDraft: draft,
    filterUnavailable: null,
  };
}

/** Dismisses the transient busy notice. */
export function dismissBusy(state: SearchState): SearchState {
  return state.busy ? { ...state, busy: false } : state;
}

/** Selects one row by identity (a pointer click or Enter). */
export function selectSearchRow(
  state: SearchState,
  key: string | null,
): SearchState {
  if (key === null) {
    return state.selection.selected === null
      ? state
      : {
          ...state,
          selection: { ...state.selection, selected: null, place: null },
        };
  }
  const rows = state.view?.rows ?? [];
  const at = rows.findIndex((row) => row.key === key);
  if (at < 0) return state;
  const selection = selectAt(state.selection, rows, at);
  return selection === state.selection ? state : { ...state, selection };
}

/** Roving-focus movement over the rendered list (R28). */
export function moveSearchSelection(
  state: SearchState,
  key: SelectionKey,
): SearchState {
  const rows = state.view?.rows ?? [];
  const selection = moveSelection(state.selection, rows, key);
  return selection === state.selection ? state : { ...state, selection };
}

/** The number of rows one PageUp/PageDown step moves. */
export function setPageSize(state: SearchState, size: number): SearchState {
  const pageSize = Math.trunc(Number(size));
  if (!Number.isFinite(pageSize) || pageSize < 1) return state;
  if (pageSize === state.selection.page_size) return state;
  return { ...state, selection: { ...state.selection, page_size: pageSize } };
}

/**
 * Leaves the view: drops the slot and any transient state; the engine session
 * is cancelled by the controller. The rendered list is kept in memory only.
 */
export function leaveSearch(state: SearchState): SearchState {
  // A retained list that a filter produced cannot outlive that filter: on
  // return it would show rows with no chip, no count, and no way to clear
  // them (F1 of the 2026-12-03 critique). An unfiltered list still survives
  // the view switch, as the status line expects.
  const filtered = state.filters !== null;
  return {
    ...state,
    status: "idle",
    slot: null,
    stage: null,
    outcome: null,
    failure: null,
    busy: false,
    retry: null,
    resume: null,
    filters: null,
    filterDraft: emptyFilterDraft(),
    filterUnavailable: null,
    view: filtered ? null : state.view,
    shown: filtered ? null : state.shown,
    asked: null,
    askedByStart: null,
    selection: { ...state.selection, selected: null },
    historyOpen: false,
    historyError: null,
  };
}

/** Opens or closes the History disclosure (R72). Never persisted. */
export function setHistoryOpen(state: SearchState, open: boolean): SearchState {
  if (
    state.historyOpen === open &&
    (!open ? state.historyError === null : true)
  ) {
    return state;
  }
  return {
    ...state,
    historyOpen: open,
    historyError: open ? state.historyError : null,
  };
}

/** Replaces the rendered history list with the engine's exact order (R72). */
export function setHistoryEntries(
  state: SearchState,
  entries: readonly SearchHistoryEntry[],
): SearchState {
  return {
    ...state,
    historyEntries: [...entries],
    historyError: null,
  };
}

/** Records a generic localized history error without touching results (R78). */
export function setHistoryError(
  state: SearchState,
  error: MessageKey | null,
): SearchState {
  return state.historyError === error
    ? state
    : { ...state, historyError: error };
}

/** The rendered rows, in the engine's order (R19). */
export function resultRows(state: SearchState): ResultRow[] {
  return state.view?.rows ?? [];
}

/** The selected row, or null. */
export function currentRow(state: SearchState): ResultRow | null {
  return selectedRow(state.selection, resultRows(state));
}

/** Whether a session is in flight (the list may still grow). */
export function isSearching(state: SearchState): boolean {
  return state.status === "starting" || state.status === "streaming";
}

/** What the open preview does with the state of the search (R136). */
export type PreviewFollow =
  | { kind: "row"; row: ResultRow }
  /** The list lacks the document, but the search can still bring it. */
  | { kind: "waits" }
  | { kind: "ends" };

/** Follows the previewed row, by its key, into the list on screen. */
export function followPreview(state: SearchState, key: string): PreviewFollow {
  // The list is on screen only with a text.
  if (state.view === null || state.draft.trim() === "") return { kind: "ends" };
  const at = rowIndex(state.view.rows, key);
  if (at >= 0) return { kind: "row", row: state.view.rows[at] };
  return isSearching(state) ? { kind: "waits" } : { kind: "ends" };
}

/**
 * Whether the preview now asks for the context of the row's passage: once for
 * each passage (R136). The request names the passage by the window of its
 * snippet, so it waits for the snippet while the search can still bring it.
 */
export function contextDue(
  askedChunk: number | null,
  row: ResultRow,
  searching: boolean,
): boolean {
  return (
    askedChunk !== row.hit.chunk_id && (row.snippet !== null || !searching)
  );
}

/**
 * The filters as the form would send them back. A stored filter (R74) may hold
 * a value that the form writes in another way.
 */
/** What the filter form would send for filters like these. */
function asForm(filters: MetadataFilter | null): MetadataFilter | null {
  return toMetadataFilter(fromMetadataFilter(filters)).filter;
}

/** Whether the text and the filters of this moment are those of a search. */
function isOfNow(state: SearchState, search: SearchRun): boolean {
  if (state.draft.trim() !== search.text) return false;
  const now = toMetadataFilter(state.filterDraft).filter;
  return filtersEqual(now, asForm(search.filters));
}

/**
 * Whether the list on screen is that of another text or of other filters
 * (R143). Everything that marks or hides an old list follows from this.
 */
export function isListOld(state: SearchState): boolean {
  return state.shown !== null && !isOfNow(state, state.shown);
}

/** Whether a search has the settings of this moment (R145). */
function hasSettings(search: SearchRun, now: SearchSettings): boolean {
  return (
    search.limit === now.limit &&
    search.reranking === now.reranking &&
    search.utcOffsetMinutes === now.utcOffsetMinutes
  );
}

/**
 * Whether Enter keeps the list on screen (R145): a search by itself made it, no
 * Enter has kept it, and it is the final list of the text, the filters, and the
 * settings, with no pass of the reranker due and no word that counted by its
 * start.
 */
export function isListFinished(
  state: SearchState,
  now: SearchSettings,
): boolean {
  const { shown, view } = state;
  if (shown === null || !shown.keepable || view?.is_final !== true) {
    return false;
  }
  if (isListOld(state)) return false;
  // A search that is on its way replaces the list, unless it only extends it.
  if (isSearching(state) && state.asked?.id !== shown.id) return false;
  return (
    hasSettings(shown, now) &&
    !shown.capped &&
    !(shown.typing && view.marks.some((mark) => mark.start))
  );
}

/**
 * Whether a search is running that would be the one that Enter starts (R148).
 * One that says `typing` is that only after an update showed that no word of it
 * counts by its start.
 */
function isAskedRunning(state: SearchState, now: SearchSettings): boolean {
  const { asked } = state;
  return (
    asked !== null &&
    isSearching(state) &&
    isOfNow(state, asked) &&
    hasSettings(asked, now) &&
    !asked.capped &&
    !(asked.typing && state.askedByStart !== false)
  );
}

/**
 * The search that Enter and the Search button keep in place of starting one:
 * that of a finished list (R145), or the one that runs (R148). `null` when they
 * search.
 */
export function searchKeptByEnter(
  state: SearchState,
  now: SearchSettings,
): SearchRun | null {
  if (isListFinished(state, now)) return state.shown;
  return isAskedRunning(state, now) ? state.asked : null;
}

/**
 * Enter has kept the list: the next one searches again, so that files indexed
 * in the meantime appear (R145).
 */
export function keepList(state: SearchState): SearchState {
  return state.shown === null
    ? state
    : { ...state, shown: { ...state.shown, keepable: false } };
}

/**
 * Whether "Show more" stands below the list (R146): a final list, as long as
 * it was asked to be, that the engine could give longer.
 */
export function offersMore(state: SearchState): boolean {
  const { view } = state;
  if (view?.is_final !== true || view.rows.length === 0) return false;
  if (isSearching(state) || isListOld(state)) return false;
  const { requested, returned } = view.depth;
  return returned === requested && requested < MAX_SEARCH_LIMIT;
}

/**
 * The search that made the result that `key` names (R147): that of the list,
 * or, when the list lacks it, the one that had it last.
 */
export function searchOfResult(
  state: SearchState,
  key: string,
  last: SearchRun | null,
): SearchRun | null {
  return state.view !== null && rowIndex(state.view.rows, key) >= 0
    ? state.shown
    : last;
}

/** Whether "Search stopped" speaks of the search of this moment (R143). */
export function isStopped(state: SearchState): boolean {
  return (
    state.outcome === "cancelled" &&
    resultRows(state).length === 0 &&
    state.asked !== null &&
    isOfNow(state, state.asked)
  );
}

/** Whether the final emission had no hits (the empty state, R25). */
export function isEmptyResult(state: SearchState): boolean {
  return (
    !isListOld(state) &&
    state.status === "settled" &&
    state.outcome === "completed" &&
    (state.view?.rows.length ?? 0) === 0
  );
}

const MEANING_KEYS = {
  failed: "search.meaning.failed",
  not_ready: "search.status.semanticPending",
  partial: "search.meaning.partial",
} as const satisfies Record<MissingMeaning, MessageKey>;

/**
 * The last update, when it ends its search and its list is not old: nothing
 * describes an old list (R143).
 */
function finalView(state: SearchState): ResultView | null {
  return !isListOld(state) &&
    state.stage?.is_final === true &&
    state.view?.is_final === true
    ? state.view
    : null;
}

/** The line about the search by meaning of the last update (R144). */
export function meaningNotice(state: SearchState): MessageKey | null {
  const view = finalView(state);
  const meaning = view?.meaning;
  if (!meaning || !Object.hasOwn(MEANING_KEYS, meaning)) return null;
  // That line says that names and keywords were searched; the text was not.
  if (meaning === "not_ready" && view.notSearched.includes("text")) return null;
  return MEANING_KEYS[meaning];
}

/** The line that no file has any word of the search (R139). */
export function noWordNotice(state: SearchState): MessageKey | null {
  const view = finalView(state);
  if (view?.noWord !== true) return null;
  return view.filter === null
    ? "search.why.noWord"
    : "search.why.noWordFiltered";
}

/**
 * The parts to name beside the number of results (R134): those of the last
 * update, so nothing is said while a search still runs.
 */
export function notSearchedParts(state: SearchState): SearchPart[] {
  const view = finalView(state);
  if (view === null) return [];
  // The line of R144 says it of the meaning.
  return view.meaning === "failed"
    ? view.notSearched.filter((part) => part !== "meaning")
    : view.notSearched;
}

/** Whether an empty result is due to the text not having been searched. */
export function textWasNotSearched(state: SearchState): boolean {
  return isEmptyResult(state) && notSearchedParts(state).includes("text");
}

/** The localized status line, as a descriptor the view formats (R24). */
export function statusLine(state: SearchState): StatusLine | null {
  // No count of an old list (R143).
  if (isListOld(state)) {
    return isSearching(state) ? { key: "search.status.searching" } : null;
  }
  const stage = state.stage;
  if (stage !== null && !stage.is_final) {
    // The running count, not the stage's own latency: a stage that stalls for
    // fourteen seconds must never look frozen (F2 of the 2026-12-03 critique).
    return {
      key: "search.status.refining",
      stage: stage.stage,
      count: state.view?.rows.length ?? 0,
    };
  }
  if (stage !== null && stage.is_final) {
    return {
      key: "search.results.count",
      count: state.view?.rows.length ?? 0,
      elapsedMs: Math.max(0, Math.round(stage.took_ms)),
    };
  }
  if (state.status === "starting") return { key: "search.status.searching" };
  if (state.status === "idle" && state.draft.trim() !== "") {
    // A retained list is not "no results yet": returning from another view
    // keeps the rows and drops the slot, and the line must not contradict them
    // (F4 of the 2026-12-01 desktop validation).
    if ((state.view?.rows.length ?? 0) > 0) return null;
    return { key: "search.status.noResultsYet" };
  }
  return null;
}

/**
 * One cause per terminal failure category (SPEC-0002 v2.1 §10.4.1, R27). A
 * newer engine's unknown cause was already normalized to `internal`; the raw
 * wire value never reaches a catalog key.
 */
const FAILURE_ERROR_KEYS: Record<SessionFailureCause, MessageKey> = {
  store: "search.error.sessionFailed.store",
  generation_unavailable: "search.error.sessionFailed.generationUnavailable",
  shutdown_timeout: "search.error.sessionFailed.shutdownTimeout",
  ranking: "search.error.sessionFailed.ranking",
  internal: "search.error.sessionFailed.internal",
};

/**
 * The one localized error key for a failed session (R27). A rejected start
 * carries no cause and keeps the generic key.
 */
export function failureErrorKey(cause: SessionFailureCause | null): MessageKey {
  return cause === null
    ? "search.error.sessionFailed"
    : FAILURE_ERROR_KEYS[cause];
}

/** The notice/error copy: message keys only, never a typed error or a path. */
export function noticeKeys(state: SearchState): {
  busy: MessageKey | null;
  error: MessageKey | null;
  retry: MessageKey | null;
} {
  return {
    busy: state.busy ? "search.notice.busy" : null,
    error: state.outcome === "failed" ? failureErrorKey(state.failure) : null,
    retry: state.retry ? "search.action.retry" : null,
  };
}

/** The filter explanation and `FilterReport` hint the view renders (R39, R40). */
export function filterNotices(state: SearchState): {
  unavailable: MessageKey | null;
  filterKind: FilterKind | null;
  incomplete: boolean;
  report: FilterReport | null;
} {
  const report = isListOld(state) ? null : (state.view?.filter ?? null);
  return {
    unavailable:
      state.filterUnavailable === null
        ? null
        : "search.filter.error.unavailable",
    filterKind: state.filterUnavailable,
    incomplete: report?.possibly_incomplete === true,
    report,
  };
}
