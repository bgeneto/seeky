// The search controller: intents -> `DesktopApi` calls + the pure store
// (SPEC-0014 §5.6, R22-R27) and the filter form (R37-R41). It owns the session
// generation, so a superseded call's late update or outcome never reaches the
// store, and it is the only search-path module that calls the transport
// through `DesktopApi`.
import {
  startSearchFailure,
  type HistoryApi,
  type SearchApi,
  type SearchHistoryEntry,
  type Unsubscribe,
} from "../api/desktop.ts";
import type {
  Emission,
  FilterKind,
  MetadataFilter,
  StageName,
  StartSearchRequest,
} from "../api/types.ts";
import { isSessionFailure } from "../api/types.ts";
import type { SelectionKey } from "./selection.ts";
import type { ResultRow } from "./emissions.ts";
import { stageName } from "./emissions.ts";
import {
  filterHasKind,
  fromMetadataFilter,
  hasFilterPredicates,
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
  applyHistoryCommit,
  dwellDelay,
  filtersKey,
  initialHistoryCommit,
  type AdmissionMode,
  type HistoryCommitEvent,
  type HistoryRecordRequest,
} from "./historyCommit.ts";
import { browserDwellScheduler, type DwellScheduler } from "./historyDwell.ts";
import {
  initialLiveSubmitState,
  markLiveDispatched,
  planLiveSubmit,
  resetLiveDispatch,
  type LiveInputKind,
} from "./liveSubmit.ts";
import {
  isTurnOffDialogOpen,
  knownHistoryEnabled,
  setKnownHistoryEnabled,
  subscribeHistoryGate,
} from "./historyGate.ts";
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
  setHistoryEntries,
  setHistoryError,
  setHistoryOpen,
  setPageSize,
  submitSearch,
  type SearchState,
} from "./store.ts";

import { DEFAULT_SEARCH_LIMIT } from "./resultLimit.ts";

export { DEFAULT_SEARCH_LIMIT } from "./resultLimit.ts";

export type SearchControllerOptions = {
  limit?: number;
  pageSize?: number;
  /** Injected clock for dwell and live-submit timing (R23, R75); defaults to `Date.now`. */
  nowMs?: () => number;
  /** Injected timer for dwell and live-submit scheduling (R23, R75); defaults to `browserDwellScheduler`. */
  schedule?: DwellScheduler;
  /** Whether progressive reranking is currently enabled (for two-tier live gating). */
  isRerankEnabled?: () => boolean;
};

export interface SearchController {
  getState(): SearchState;
  subscribe(listener: () => void): Unsubscribe;
  /** Programmatic draft update: starts no session (R23). */
  setDraft(draft: string): void;
  /** Live user input: updates the draft and runs the adaptive live-submit scheduler (R23 v0.20). */
  inputDraft(draft: string, kind?: LiveInputKind): void;
  /** Clears live-submit deduplication memory (e.g. after toggling reranking). */
  invalidateLiveCache(): void;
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
  /** Opens the History disclosure and loads `list_search_history` (R72). */
  openHistory(): Promise<void>;
  /** Closes the History disclosure (R72, R73). */
  closeHistory(): void;
  /** Toggles the History disclosure (R72). */
  toggleHistory(): Promise<void>;
  /** Restores query + filters and starts a replay search (R74). */
  activateHistory(entry: SearchHistoryEntry): Promise<void>;
  /** Deletes one history row without confirmation and reloads the list (R77). */
  deleteHistoryEntry(id: string): Promise<boolean>;
  /** Clears all history entries after confirmation (R77). */
  clearHistory(): Promise<boolean>;
  /** Records an uncommitted session on result open/reveal (R75). */
  recordReveal(): void;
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
 * How one `start_search` call may change what the view renders (SPEC-0002-R28
 * two-tier live search).
 *
 * `upgradeAfterMs` arms the rerank upgrade timer, and it is armed only when the
 * session's own `Refined` emission has been delivered — never at dispatch, so a
 * slow Tier 1 is never cancelled mid-flight. `stageFloor` keeps the rendered
 * stage from going backwards when the upgrade session restarts the pipeline.
 * `typing` goes to the engine: the person is still writing the last word.
 */
type StartSearchAdoption = {
  upgradeAfterMs?: number | null;
  stageFloor?: StageName | null;
  typing?: boolean;
};

/**
 * Builds the controller over a transport. Tests pass a fake `DesktopApi`;
 * the app passes `createDesktopApi(tauriTransport())`.
 */
export function createSearchController(
  api: SearchApi & Partial<HistoryApi>,
  options: SearchControllerOptions = {},
): SearchController {
  let state = initialSearchState({ pageSize: options.pageSize });
  let generation = 0;
  let stopped = false;
  let historyFlagRequested = false;
  let unlisten: Unsubscribe | null = null;
  let unlistenGate: Unsubscribe | null = null;
  let cancelDwell: (() => void) | null = null;
  let cancelLiveTimer: (() => void) | null = null;
  let cancelUpgradeTimer: (() => void) | null = null;
  const nowMs = options.nowMs ?? (() => Date.now());
  const schedule = options.schedule ?? browserDwellScheduler;
  const isRerankEnabled = options.isRerankEnabled ?? (() => false);
  let historyCommit = initialHistoryCommit();
  let liveState = initialLiveSubmitState();
  const listeners = new Set<() => void>();

  function publish(next: SearchState) {
    if (next === state) return;
    state = next;
    for (const listener of [...listeners]) listener();
  }

  function clearDwellTimer() {
    cancelDwell?.();
    cancelDwell = null;
  }

  function clearLiveTimers() {
    cancelLiveTimer?.();
    cancelLiveTimer = null;
    cancelUpgradeTimer?.();
    cancelUpgradeTimer = null;
  }

  function rescheduleDwell() {
    clearDwellTimer();
    if (stopped) return;
    const delay = dwellDelay(historyCommit, nowMs());
    if (delay === null) return;
    cancelDwell = schedule(() => {
      cancelDwell = null;
      if (stopped) return;
      commit({ type: "tick", nowMs: nowMs() });
    }, delay);
  }

  async function refreshHistory(): Promise<void> {
    if (stopped || !api.listSearchHistory) return;
    try {
      const entries = await api.listSearchHistory();
      if (!stopped) publish(setHistoryEntries(state, entries));
    } catch {
      if (!stopped) publish(setHistoryError(state, "search.history.error"));
    }
  }

  async function refreshHistoryEnabled(): Promise<void> {
    if (stopped || !api.searchHistoryEnabled) return;
    try {
      const enabled = await api.searchHistoryEnabled();
      if (!stopped) setKnownHistoryEnabled(enabled);
    } catch {
      // Leave the flag unknown so nothing is recorded (R75).
    }
  }

  async function sendRecord(request: HistoryRecordRequest): Promise<void> {
    if (stopped || !api.recordSearch) return;
    try {
      const written = await api.recordSearch(request.query, request.filters);
      if (stopped) return;
      if (written && state.historyOpen) {
        void refreshHistory();
      }
    } catch {
      // R75/R78: never fail the session, never show the query.
      if (!stopped) publish(setHistoryError(state, "search.history.error"));
    }
  }

  function commit(event: HistoryCommitEvent) {
    const result = applyHistoryCommit(historyCommit, event);
    historyCommit = result.state;
    rescheduleDwell();
    if (result.record !== null) {
      void sendRecord(result.record);
    }
  }

  function syncFromGate() {
    commit({ type: "flag", enabled: knownHistoryEnabled() });
    commit({ type: "turnOffDialog", open: isTurnOffDialogOpen() });
  }

  function listenGate() {
    unlistenGate?.();
    unlistenGate = subscribeHistoryGate(syncFromGate);
    syncFromGate();
  }

  function currentDraftFilterOrNull(): MetadataFilter | null {
    const converted = draftFilter();
    return converted.ok ? converted.filter : null;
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
  listenGate();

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
    mode: AdmissionMode,
    stopAfter: Emission | null = null,
    adoption: StartSearchAdoption = {},
  ): Promise<void> {
    if (stopped) return;
    const text = query.trim();
    if (text === "") return;
    const previousRun = state.status === "streaming" ? generation : null;
    const run = ++generation;
    liveState = markLiveDispatched(
      liveState,
      text,
      filtersKey(filters),
      stopAfter,
      nowMs(),
    );
    publish(
      submitSearch(state, text, filters, {
        stageFloor: adoption.stageFloor ?? null,
      }),
    );
    commit({ type: "admitted", mode, sessionId: null, query: text, filters });
    const args: StartSearchRequest = {
      query: text,
      limit: options.limit ?? DEFAULT_SEARCH_LIMIT,
      filters,
      ...(stopAfter !== null ? { stopAfter } : {}),
      ...(adoption.typing === true ? { typing: true } : {}),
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
        publish(
          applySearchUpdate(state, message, {
            stageFloor: adoption.stageFloor ?? null,
          }),
        );
        // Two-tier live search (SPEC-0002-R28): the settle delay starts when
        // this session's `Refined` emission has been delivered, so a slow
        // Tier 1 is never cancelled by its own upgrade.
        const upgradeAfterMs = adoption.upgradeAfterMs ?? null;
        if (
          upgradeAfterMs !== null &&
          stopAfter !== null &&
          message.is_final === true &&
          stageName(message.stage) === "refined" &&
          isRerankEnabled()
        ) {
          armUpgrade(text, filters, upgradeAfterMs, run, adoption.typing);
        }
        commit({
          type: "emission",
          final: message.is_final === true,
          query: state.draft.trim(),
          filters: currentDraftFilterOrNull(),
          nowMs: nowMs(),
        });
      });
      // `start_search` returns on admission; updates may already have been
      // applied. Adopting the id lets Escape cancel before the first update.
      if (run !== generation || stopped) {
        // Cancelled, superseded, left, or stopped while `start_search` was in
        // flight: cancel the backend session so it does not keep running.
        void api.cancelSearch(admitted).catch(() => undefined);
        return;
      }
      publish(sessionStarted(state, admitted));
      commit({ type: "confirmed", sessionId: admitted });
    } catch (error) {
      if (run !== generation || stopped) return;
      commit({ type: "rejected" });
      const unavailable = metadataUnavailableKind(error);
      if (unavailable !== null && filterHasKind(filters, unavailable)) {
        // R39: keep the previous list, name only the predicate kind, and
        // offer its removal; the engine's text is never shown.
        if (previousRun !== null && state.resume?.status === "streaming") {
          generation = previousRun;
        }
        publish(filterUnavailableState(state, unavailable));
        return;
      }
      if (startSearchFailure(error) === "busy") {
        if (previousRun !== null && state.resume?.status === "streaming") {
          generation = previousRun;
        }
        publish(searchBusy(state));
      } else {
        // A rejected start is the pre-admission failure path (a session that
        // fails after admission sends the terminal `SessionFailure` on its
        // channel instead, D-0132): keep the last list and offer the retry.
        publish(sessionFinished(state, "failed"));
      }
    }
  }

  /**
   * Arms the Tier-2 rerank upgrade of `dispatchLive` (SPEC-0002-R28).
   *
   * Called once Tier 1 has delivered its `Refined` emission — never at
   * dispatch — so the upgrade can neither cancel a slow Tier 1 nor make it run
   * its retrieval a second time. The upgrade keeps the rendered `Refined` list
   * (`stageFloor`) until its own `Reranked` emission replaces it.
   */
  function armUpgrade(
    query: string,
    filters: MetadataFilter | null,
    delayMs: number,
    run: number,
    typing: boolean | undefined,
  ): void {
    const targetQuery = query;
    const targetFilterKey = filtersKey(filters);
    cancelUpgradeTimer?.();
    cancelUpgradeTimer = schedule(() => {
      cancelUpgradeTimer = null;
      if (stopped || run !== generation || !isRerankEnabled()) return;
      const latestQuery = state.draft.trim();
      const latestFilter = draftFilter();
      if (
        latestQuery !== targetQuery ||
        !latestFilter.ok ||
        filtersKey(latestFilter.filter) !== targetFilterKey
      ) {
        return;
      }
      // The same word as the pass it upgrades (R135).
      void startSearch(latestQuery, latestFilter.filter, "auto", null, {
        stageFloor: "refined",
        typing,
      });
    }, delayMs);
  }

  function dispatchLive(
    stopAfter: Emission | null,
    upgradeAfterMs: number | null,
    written: boolean,
  ): void {
    if (stopped) return;
    const query = state.draft.trim();
    if (query === "") return;
    const converted = draftFilter();
    if (!converted.ok) return;
    const filters = converted.filter;
    const upgrade =
      stopAfter !== null && upgradeAfterMs !== null && isRerankEnabled()
        ? upgradeAfterMs
        : null;
    void startSearch(query, filters, "auto", stopAfter, {
      upgradeAfterMs: upgrade,
      // A space after the last word ends it (R135).
      typing: written && !/\s$/.test(state.draft),
    });
  }

  async function submit(): Promise<void> {
    if (stopped) return;
    clearLiveTimers();
    const query = state.draft.trim();
    if (query === "") return;
    const converted = draftFilter();
    if (!converted.ok) {
      publish(setFilterErrors(state, converted.errors));
      return;
    }
    await startSearch(query, converted.filter, "submit", null);
  }

  async function applyFilters(): Promise<void> {
    if (stopped) return;
    clearLiveTimers();
    const converted = toMetadataFilter(state.filterDraft);
    if (!converted.ok) {
      publish(setFilterErrors(state, converted.errors));
      return;
    }
    await startSearch(state.draft, converted.filter, "filters", null);
  }

  async function openHistory(): Promise<void> {
    if (stopped) return;
    publish(setHistoryOpen(state, true));
    await refreshHistory();
  }

  function closeHistory(): void {
    if (stopped) return;
    publish(setHistoryOpen(state, false));
  }

  async function toggleHistory(): Promise<void> {
    if (stopped) return;
    if (state.historyOpen) {
      closeHistory();
      return;
    }
    await openHistory();
  }

  async function activateHistory(entry: SearchHistoryEntry): Promise<void> {
    if (stopped) return;
    clearLiveTimers();
    publish(setDraft(state, entry.query));
    publish(setFilterDraftState(state, fromMetadataFilter(entry.filters)));
    const filters = hasFilterPredicates(entry.filters) ? entry.filters : null;
    await startSearch(entry.query, filters, "replay", null);
  }

  async function deleteHistoryEntry(id: string): Promise<boolean> {
    if (stopped || !api.deleteSearchHistory) return false;
    try {
      await api.deleteSearchHistory(id);
      if (stopped) return false;
      publish(
        setHistoryEntries(
          state,
          state.historyEntries.filter((entry) => entry.id !== id),
        ),
      );
      await refreshHistory();
      return true;
    } catch {
      if (!stopped) publish(setHistoryError(state, "search.history.error"));
      return false;
    }
  }

  async function clearHistory(): Promise<boolean> {
    if (stopped || !api.clearSearchHistory) return false;
    try {
      await api.clearSearchHistory();
      if (stopped) return false;
      publish(setHistoryEntries(state, []));
      await refreshHistory();
      return true;
    } catch {
      if (!stopped) publish(setHistoryError(state, "search.history.error"));
      return false;
    }
  }

  function recordReveal(): void {
    if (stopped) return;
    commit({ type: "reveal" });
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
    // Invalidate any in-flight `startSearch` admission so it cancels its
    // backend session if it resolves after this cancel.
    generation += 1;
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
      if (stopped) return;
      clearLiveTimers();
      publish(setDraft(state, draft));
      commit({
        type: "draft",
        query: draft.trim(),
        filters: currentDraftFilterOrNull(),
      });
    },
    inputDraft(draft, kind = "typing") {
      if (stopped) return;
      publish(setDraft(state, draft));
      const filter = currentDraftFilterOrNull();
      commit({
        type: "draft",
        query: draft.trim(),
        filters: filter,
      });
      const planned = planLiveSubmit(liveState, {
        draft,
        kind,
        filtersKey: filtersKey(filter),
        rerankEnabled: isRerankEnabled(),
        nowMs: nowMs(),
      });
      liveState = planned.state;
      if (planned.intent.kind === "none") return;
      clearLiveTimers();
      // A pasted or dropped text is complete; nobody is writing its last word.
      const written = kind === "typing" || kind === "delete";
      switch (planned.intent.kind) {
        case "cancel":
          void cancel();
          return;
        case "run":
          dispatchLive(
            planned.intent.stopAfter,
            planned.intent.upgradeAfterMs,
            written,
          );
          return;
        case "schedule": {
          const { delayMs, stopAfter, upgradeAfterMs } = planned.intent;
          cancelLiveTimer = schedule(() => {
            cancelLiveTimer = null;
            dispatchLive(stopAfter, upgradeAfterMs, written);
          }, delayMs);
          return;
        }
      }
    },
    invalidateLiveCache() {
      liveState = resetLiveDispatch(liveState);
    },
    submit,
    async retry() {
      if (stopped || state.retry === null) return;
      clearLiveTimers();
      const { query, filters } = state.retry;
      // The stored filter was already validated when it was sent.
      await startSearch(query, filters, "retry", null);
    },
    async escape() {
      if (stopped) return;
      clearLiveTimers();
      // R73: Escape closes the history list first before cancelling search.
      if (state.historyOpen) {
        closeHistory();
        return;
      }
      if (isSearching(state)) {
        await cancel();
        return;
      }
      if (state.draft !== "") {
        liveState = resetLiveDispatch(liveState);
        publish(setDraft(state, ""));
      }
    },
    cancel,
    async clear() {
      if (stopped) return;
      clearLiveTimers();
      liveState = resetLiveDispatch(liveState);
      await cancel();
      publish(setDraft(state, ""));
      commit({ type: "draft", query: "", filters: currentDraftFilterOrNull() });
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
      if (stopped) return;
      publish(setFilterDraftState(state, draft));
      commit({
        type: "draft",
        query: state.draft.trim(),
        filters: currentDraftFilterOrNull(),
      });
    },
    applyFilters,
    async removeFilterChip(chip) {
      if (stopped) return;
      const rerun = shouldRerun();
      publish(setFilterDraftState(state, removeChip(state.filterDraft, chip)));
      commit({
        type: "draft",
        query: state.draft.trim(),
        filters: currentDraftFilterOrNull(),
      });
      if (rerun) await submit();
    },
    async removeFilterKind(kind) {
      if (stopped) return;
      const rerun = shouldRerun();
      publish(setFilterDraftState(state, removeKind(state.filterDraft, kind)));
      commit({
        type: "draft",
        query: state.draft.trim(),
        filters: currentDraftFilterOrNull(),
      });
      if (rerun) await submit();
    },
    async removeLastFilterChip() {
      if (stopped) return;
      const rerun = shouldRerun();
      publish(setFilterDraftState(state, removeLastChip(state.filterDraft)));
      commit({
        type: "draft",
        query: state.draft.trim(),
        filters: currentDraftFilterOrNull(),
      });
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
      commit({
        type: "draft",
        query: state.draft.trim(),
        filters: currentDraftFilterOrNull(),
      });
      if (rerun) await submit();
    },
    openHistory,
    closeHistory,
    toggleHistory,
    activateHistory,
    deleteHistoryEntry,
    clearHistory,
    recordReveal,
    leave() {
      if (stopped) return;
      clearDwellTimer();
      clearLiveTimers();
      liveState = resetLiveDispatch(liveState);
      void cancel();
      publish(leaveSearch(state));
      generation += 1;
    },
    start() {
      const wasStopped = stopped;
      stopped = false;
      if (wasStopped) {
        listenCapabilities();
        listenGate();
      }
      if (!historyFlagRequested) {
        historyFlagRequested = true;
        void refreshHistoryEnabled();
      }
    },
    stop() {
      if (stopped) return;
      stopped = true;
      clearDwellTimer();
      clearLiveTimers();
      // A session admitted before the teardown is no longer ours (R21).
      generation += 1;
      unlisten?.();
      unlisten = null;
      unlistenGate?.();
      unlistenGate = null;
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
