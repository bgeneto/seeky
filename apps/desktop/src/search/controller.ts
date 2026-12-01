// The search controller: intents -> `DesktopApi` calls + the pure store
// (SPEC-0014 §5.6, R22-R27) and the filter form (R37-R41). It owns the session
// generation, so a superseded call's late update or outcome never reaches the
// store, and it is the only search-path module that calls the transport
// through `DesktopApi`.
import {
  startSearchFailure,
  type SearchApi,
  type Unsubscribe,
} from "../api/desktop.ts";
import type {
  FilterKind,
  MetadataFilter,
  StartSearchRequest,
} from "../api/types.ts";
import { isSessionFailure } from "../api/types.ts";
import type { SelectionKey } from "./selection.ts";
import type { ResultRow } from "./emissions.ts";
import {
  filterHasKind,
  isFilterDraftEmpty,
  metadataUnavailableKind,
  removeChip,
  removeKind,
  removeLastChip,
  toMetadataFilter,
  type FilterChip,
  type FilterDraft,
  type FilterError,
} from "./filters.ts";
import {
  applySearchUpdate,
  currentRow,
  dismissBusy,
  filterUnavailable as filterUnavailableState,
  initialSearchState,
  isSearching,
  leaveSearch,
  moveSearchSelection,
  resultRows,
  searchBusy,
  selectSearchRow,
  sessionFailed,
  sessionFinished,
  sessionStarted,
  setCapabilities,
  setDraft,
  setFilterDraft as setFilterDraftState,
  setFilterErrors,
  setPageSize,
  submitSearch,
  type SearchState,
} from "./store.ts";

/** Default hit limit of an interactive session (SPEC-0002 §10.4.6, 1..=50). */
export const DEFAULT_SEARCH_LIMIT = 24;

export type SearchControllerOptions = {
  limit?: number;
  pageSize?: number;
};

export interface SearchController {
  getState(): SearchState;
  subscribe(listener: () => void): Unsubscribe;
  /** A keystroke: no session starts (R23). */
  setDraft(draft: string): void;
  /** An explicit submit; supersedes the previous session (R22, R23). */
  submit(): Promise<void>;
  /** Retries the last failed query, on the user's explicit action (R27). */
  retry(): Promise<void>;
  /** Escape: cancel the active session, or clear an idle draft (§4.12). */
  escape(): Promise<void>;
  /** Cancels the active session and keeps the last list (R22). */
  cancel(): Promise<void>;
  /** The clear control: cancel and empty the draft. */
  clear(): Promise<void>;
  move(key: SelectionKey): void;
  select(key: string | null): void;
  setPageSize(size: number): void;
  selectedRow(): ResultRow | null;
  rows(): ResultRow[];
  /** Re-reads `get_capabilities` (R18, R25). */
  refreshCapabilities(): Promise<void>;
  dismissBusy(): void;
  /** A filter-form edit: no session starts by itself (R37). */
  setFilterDraft(draft: FilterDraft): void;
  /** Applies the filter form; an all-empty draft is refused (R38). */
  applyFilters(): Promise<void>;
  /** Removes a chip and re-runs a filtered search when one is active (R40). */
  removeFilterChip(chip: FilterChip): Promise<void>;
  /** Removes every predicate of one kind (the R39 offer). */
  removeFilterKind(kind: FilterKind): Promise<void>;
  /** Backspace on the chip row removes the last chip (R41). */
  removeLastFilterChip(): Promise<void>;
  /** Clear-all; keeps the query and re-runs it unfiltered (R40). */
  clearFilters(): Promise<void>;
  /** Leaving the view cancels the session and drops the slot (§5.6). */
  leave(): void;
  /** Mounts the view: installs the capability subscription. Idempotent. */
  start(): void;
  /**
   * Teardown (§5.6 rule 6): cancels the active session, drops the capability
   * subscription, and ignores every later call. Reversible through `start()`,
   * because React StrictMode's development effect replay runs setup, cleanup,
   * setup without remounting the component.
   */
  stop(): void;
}

type DraftConversion =
  | { ok: true; filter: MetadataFilter | null }
  | { ok: false; errors: FilterError[] };

/**
 * Builds the controller over a transport. Tests pass a fake `DesktopApi`;
 * the app passes `createDesktopApi(tauriTransport())`.
 */
export function createSearchController(
  api: SearchApi,
  options: SearchControllerOptions = {},
): SearchController {
  let state = initialSearchState({ pageSize: options.pageSize });
  let generation = 0;
  let stopped = false;
  let unlisten: Unsubscribe | null = null;
  const listeners = new Set<() => void>();

  function publish(next: SearchState) {
    if (next === state) return;
    state = next;
    for (const listener of [...listeners]) listener();
  }

  async function refreshCapabilities() {
    try {
      const capabilities = await api.getCapabilities();
      if (!stopped) publish(setCapabilities(state, capabilities));
    } catch {
      // The command may not exist yet (WP-4.3). Search stays usable; the
      // semantic explanation is simply not claimed (R25).
    }
  }

  // A capability transition re-reads the state instead of trusting a payload
  // (SPEC-0014 §4.8.2). `start()` re-installs it after a `stop()`.
  function listenCapabilities() {
    unlisten?.();
    unlisten = null;
    void api
      .onCapabilitiesChanged(() => {
        void refreshCapabilities();
      })
      .then((off) => {
        if (stopped) off();
        else unlisten = off;
      })
      .catch(() => undefined);
  }

  listenCapabilities();

  /**
   * The draft as an engine filter. An untouched form is "no filters", not an
   * empty filter the engine would reject (R38); an explicit apply uses
   * `toMetadataFilter` directly and therefore refuses an all-empty draft.
   */
  function draftFilter(): DraftConversion {
    if (isFilterDraftEmpty(state.filterDraft))
      return { ok: true, filter: null };
    return toMetadataFilter(state.filterDraft);
  }

  /** Starts one session over `start_search`, the only filtered path (R39). */
  async function startSearch(
    query: string,
    filters: MetadataFilter | null,
  ): Promise<void> {
    if (stopped) return;
    const text = query.trim();
    if (text === "") return;
    const run = ++generation;
    publish(submitSearch(state, text, filters));
    const args: StartSearchRequest = {
      query: text,
      limit: options.limit ?? DEFAULT_SEARCH_LIMIT,
      filters,
    };
    try {
      const admitted = await api.startSearch(args, (message) => {
        // A superseded call's channel is no longer ours (R22).
        if (run !== generation || stopped) return;
        if (isSessionFailure(message)) {
          // The one typed terminal failure of this active session (D-0132):
          // keep the last list, show one localized error, offer the retry.
          publish(sessionFailed(state, message));
          return;
        }
        publish(applySearchUpdate(state, message));
      });
      // `start_search` returns on admission; updates may already have been
      // applied. Adopting the id lets Escape cancel before the first update.
      if (run === generation && !stopped) {
        publish(sessionStarted(state, admitted));
      }
    } catch (error) {
      if (run !== generation || stopped) return;
      const unavailable = metadataUnavailableKind(error);
      if (unavailable !== null && filterHasKind(filters, unavailable)) {
        // R39: keep the previous list, name only the predicate kind, and
        // offer its removal; the engine's text is never shown.
        publish(filterUnavailableState(state, unavailable));
        return;
      }
      if (startSearchFailure(error) === "busy") {
        publish(searchBusy(state));
      } else {
        // A rejected start is the pre-admission failure path (a session that
        // fails after admission sends the terminal `SessionFailure` on its
        // channel instead, D-0132): keep the last list and offer the retry.
        publish(sessionFinished(state, "failed"));
      }
    }
  }

  async function submit(): Promise<void> {
    if (stopped) return;
    const query = state.draft.trim();
    if (query === "") return;
    const converted = draftFilter();
    if (!converted.ok) {
      publish(setFilterErrors(state, converted.errors));
      return;
    }
    await startSearch(query, converted.filter);
  }

  async function applyFilters(): Promise<void> {
    if (stopped) return;
    const converted = toMetadataFilter(state.filterDraft);
    if (!converted.ok) {
      publish(setFilterErrors(state, converted.errors));
      return;
    }
    await startSearch(state.draft, converted.filter);
  }

  /** Whether a chip edit should re-run the current query (R40, R39). */
  function shouldRerun(): boolean {
    return (
      state.lastQuery !== null &&
      state.draft.trim() !== "" &&
      (state.filters !== null || !isFilterDraftEmpty(state.filterDraft))
    );
  }

  async function cancel(): Promise<void> {
    if (!isSearching(state)) return;
    const id = state.slot?.id ?? null;
    // Mark the terminal outcome first: an update already in flight is
    // discarded, and the last list stays rendered (R21, R22).
    publish(sessionFinished(state, "cancelled"));
    if (id === null) return;
    try {
      await api.cancelSearch(id);
    } catch {
      // Already terminal, or the shell retired the entry: cancelling is
      // idempotent and never an error state (R27).
    }
  }

  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    setDraft(draft) {
      if (!stopped) publish(setDraft(state, draft));
    },
    submit,
    async retry() {
      if (stopped || state.retry === null) return;
      const { query, filters } = state.retry;
      // The stored filter was already validated when it was sent.
      await startSearch(query, filters);
    },
    async escape() {
      if (stopped) return;
      if (isSearching(state)) {
        await cancel();
        return;
      }
      if (state.draft !== "") publish(setDraft(state, ""));
    },
    cancel,
    async clear() {
      if (stopped) return;
      await cancel();
      publish(setDraft(state, ""));
    },
    move(key) {
      if (!stopped) publish(moveSearchSelection(state, key));
    },
    select(key) {
      if (!stopped) publish(selectSearchRow(state, key));
    },
    setPageSize(size) {
      if (!stopped) publish(setPageSize(state, size));
    },
    selectedRow: () => currentRow(state),
    rows: () => resultRows(state),
    refreshCapabilities,
    dismissBusy() {
      if (!stopped) publish(dismissBusy(state));
    },
    setFilterDraft(draft) {
      if (!stopped) publish(setFilterDraftState(state, draft));
    },
    applyFilters,
    async removeFilterChip(chip) {
      if (stopped) return;
      const rerun = shouldRerun();
      publish(setFilterDraftState(state, removeChip(state.filterDraft, chip)));
      if (rerun) await submit();
    },
    async removeFilterKind(kind) {
      if (stopped) return;
      const rerun = shouldRerun();
      publish(setFilterDraftState(state, removeKind(state.filterDraft, kind)));
      if (rerun) await submit();
    },
    async removeLastFilterChip() {
      if (stopped) return;
      const rerun = shouldRerun();
      publish(setFilterDraftState(state, removeLastChip(state.filterDraft)));
      if (rerun) await submit();
    },
    async clearFilters() {
      if (stopped) return;
      const rerun = shouldRerun();
      publish(
        setFilterDraftState(state, {
          ...state.filterDraft,
          extensions: [],
          modifiedAfter: "",
          modifiedBefore: "",
          folderRootId: "",
          folderPrefix: "",
          minSize: { ...state.filterDraft.minSize, value: "" },
          maxSize: { ...state.filterDraft.maxSize, value: "" },
        }),
      );
      if (rerun) await submit();
    },
    leave() {
      if (stopped) return;
      void cancel();
      publish(leaveSearch(state));
      generation += 1;
    },
    start() {
      if (!stopped) return;
      stopped = false;
      listenCapabilities();
    },
    stop() {
      if (stopped) return;
      stopped = true;
      // A session admitted before the teardown is no longer ours (R21).
      generation += 1;
      unlisten?.();
      unlisten = null;
      const id = state.slot?.id ?? null;
      if (isSearching(state) && id !== null) {
        void api.cancelSearch(id).catch(() => undefined);
      }
      // The store subscription belongs to the view (`useSyncExternalStore`),
      // which removes its listener on unmount; clearing the set here would
      // drop the subscription a replayed setup re-registers.
    },
  };
}
