// The search controller: intents -> `DesktopApi` calls + the pure store
// (SPEC-0014 §5.6, R22-R27) and the filter form (R37-R41). It owns the session
// generation, so a superseded call's late update or outcome never reaches the
// store, and it is the only search-path module that calls the transport
// through `DesktopApi`.
import {
  startSearchFailure,
  utcOffsetMinutes,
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
  TypedFilter,
} from "../api/types.ts";
import { isSessionFailure } from "../api/types.ts";
import type { SelectionKey } from "./selection.ts";
import type { ResultRow } from "./emissions.ts";
import { stageName } from "./emissions.ts";
import { shownTypedFilters, withoutPieces } from "./typedFilters.ts";
import {
  filterHasKind,
  fromMetadataFilter,
  hasFilterPredicates,
  metadataUnavailableKind,
  NO_DATES,
  removeChip,
  removeKind,
  removeLastChip,
  toMetadataFilter,
  type FilterChip,
  type FilterDraft,
} from "./filters.ts";
import {
  applyHistoryCommit,
  filtersKey,
  initialHistoryCommit,
  type AdmissionMode,
  type HistoryCommitEvent,
  type HistoryRecordRequest,
  type HistorySearch,
} from "./historyCommit.ts";
import {
  initialLiveSubmitState,
  markLiveDispatched,
  planLiveSubmit,
  resetLiveDispatch,
  type LiveInputKind,
} from "./liveSubmit.ts";
import { browserScheduler, type Scheduler } from "./scheduler.ts";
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
  isListOld,
  isSearching,
  keepList,
  leaveSearch,
  moveSearchSelection,
  offersMore,
  resultRows,
  searchBusy,
  searchKeptByEnter,
  selectSearchRow,
  sessionFailed,
  sessionFinished,
  sessionStarted,
  setDraft,
  setFilterDraft as setFilterDraftState,
  setHistoryEntries,
  setHistoryError,
  setHistoryOpen,
  setPageSize,
  submitSearch,
  type SearchRun,
  type SearchSettings,
  type SearchState,
} from "./store.ts";

import { DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT } from "./resultLimit.ts";

export { DEFAULT_SEARCH_LIMIT } from "./resultLimit.ts";

export type SearchControllerOptions = {
  limit?: number;
  pageSize?: number;
  /** Injected clock for live-submit timing (R23); defaults to `Date.now`. */
  nowMs?: () => number;
  /** Injected timer for live-submit scheduling (R23); defaults to `browserScheduler`. */
  schedule?: Scheduler;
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
  /**
   * Enter or the Search button: supersedes the previous session (R22, R23),
   * or only records the search that it keeps: once, that of a finished list
   * (R145), or the one that is running (R148).
   */
  submit(): Promise<void>;
  /** Searches the text of the full list again, for a longer one (R146). */
  showMore(): Promise<void>;
  /** Retries the last failed query, on the user's explicit action (R27). */
  retry(): Promise<void>;
  /**
   * Searches the text of this moment again: `retry` after a refused or stopped
   * search, which records it, or `auto` after a change of a setting (R147).
   */
  searchAgain(mode: "retry" | "auto"): Promise<void>;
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
  dismissBusy(): void;
  /** A filter-form edit; what applies of it is searched with at once (R142). */
  setFilterDraft(draft: FilterDraft): Promise<void>;
  /** Removes a chip and searches again (R40). */
  removeFilterChip(chip: FilterChip): Promise<void>;
  /** Cuts a typed filter out of the words and searches again (R141). */
  removeTypedFilter(filter: TypedFilter): Promise<void>;
  /** Removes every predicate of one kind (the R39 offer). */
  removeFilterKind(kind: FilterKind): Promise<void>;
  /** Backspace on the chip row removes the last chip (R41). */
  removeLastFilterChip(): Promise<void>;
  /** Clear-all; the typed filters leave the words too (R40, R141). */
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
  /**
   * A result was opened, previewed, revealed, or copied from: records the
   * search that made it, if it is not recorded yet (R147).
   */
  recordAction(search: SearchRun | null): void;
  /** Leaving the view cancels the session and drops the slot (§5.6). */
  leave(): void;
  /** Mounts the view: installs the history subscription. Idempotent. */
  start(): void;
  /**
   * Teardown (§5.6 rule 6): cancels the active session, drops the history
   * subscription, and ignores every later call. Reversible through `start()`,
   * because React StrictMode's development effect replay runs setup, cleanup,
   * setup without remounting the component.
   */
  stop(): void;
}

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
  /** The history's id of a search that this one only extends (R147). */
  id?: number;
  /** Asks for the largest list, for "Show more" (R146). */
  more?: boolean;
  upgradeAfterMs?: number | null;
  stageFloor?: StageName | null;
  typing?: boolean;
};

/** A pass of the reranker that waits, or may wait again. */
type OwedPass = {
  id: number;
  query: string;
  filters: MetadataFilter | null;
  delayMs: number;
  run: number;
  typing: boolean | undefined;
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
  let unlistenGate: Unsubscribe | null = null;
  let cancelLiveTimer: (() => void) | null = null;
  let cancelUpgradeTimer: (() => void) | null = null;
  const nowMs = options.nowMs ?? (() => Date.now());
  const schedule = options.schedule ?? browserScheduler;
  const isRerankEnabled = options.isRerankEnabled ?? (() => false);
  let historyCommit = initialHistoryCommit();
  let liveState = initialLiveSubmitState();
  let searches = 0;
  /** The pass of the reranker that the newest search still owes (R28). */
  let owedPass: OwedPass | null = null;
  const listeners = new Set<() => void>();

  function publish(next: SearchState) {
    if (next === state) return;
    state = next;
    for (const listener of [...listeners]) listener();
  }

  function clearLiveTimers() {
    cancelLiveTimer?.();
    cancelLiveTimer = null;
    cancelUpgradeTimer?.();
    cancelUpgradeTimer = null;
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

  /** What applies of the filter form: the valid predicates (R142). */
  function appliedFilter(): MetadataFilter | null {
    return toMetadataFilter(state.filterDraft).filter;
  }

  listenGate();

  function settingsNow(): SearchSettings {
    return {
      limit: options.limit ?? DEFAULT_SEARCH_LIMIT,
      reranking: isRerankEnabled(),
      utcOffsetMinutes: utcOffsetMinutes(new Date(nowMs())),
    };
  }

  function historySearch({ id, text, filters }: SearchRun): HistorySearch {
    return { id, query: text, filters };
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
    owedPass = null;
    const settings = settingsNow();
    const asked: SearchRun = {
      ...settings,
      id: adoption.id ?? ++searches,
      text,
      filters,
      more: adoption.more === true,
      typing: adoption.typing === true,
      capped: stopAfter !== null,
      keepable: mode === "auto",
    };
    const search = historySearch(asked);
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
        run: asked,
      }),
    );
    const args: StartSearchRequest = {
      query: text,
      limit: asked.more ? MAX_SEARCH_LIMIT : settings.limit,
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
          owedPass = {
            id: search.id,
            query: text,
            filters,
            delayMs: upgradeAfterMs,
            run,
            typing: adoption.typing,
          };
          waitForPass();
        }
      });
      // `start_search` returns on admission; updates may already have been
      // applied. Adopting the id lets Escape cancel before the first update.
      // An admitted search counts, also when a newer one has replaced it.
      if (!stopped) commit({ type: "admitted", mode, search });
      if (run !== generation || stopped) {
        // Cancelled, superseded, left, or stopped while `start_search` was in
        // flight: cancel the backend session so it does not keep running.
        void api.cancelSearch(admitted).catch(() => undefined);
        return;
      }
      publish(sessionStarted(state, admitted));
    } catch (error) {
      if (run !== generation || stopped) return;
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

  /** Whether the text and the filters are those of the pass. */
  function isOfPass(pass: OwedPass): boolean {
    return (
      state.draft.trim() === pass.query &&
      filtersKey(appliedFilter()) === filtersKey(pass.filters)
    );
  }

  /**
   * Lets the Tier-2 rerank upgrade of `dispatchLive` wait for its delay
   * (SPEC-0002-R28).
   *
   * It is owed only once Tier 1 has delivered its `Refined` emission — never
   * at dispatch — so it can neither cancel a slow Tier 1 nor make it run its
   * retrieval a second time. It keeps the rendered `Refined` list
   * (`stageFloor`) until its own `Reranked` emission replaces it. A change of
   * the text stops the wait, and the same text starts it again (R147).
   */
  function waitForPass(): void {
    cancelUpgradeTimer?.();
    cancelUpgradeTimer = null;
    const pass = owedPass;
    if (pass === null || pass.run !== generation || !isOfPass(pass)) return;
    cancelUpgradeTimer = schedule(() => {
      cancelUpgradeTimer = null;
      if (stopped || pass.run !== generation || !isRerankEnabled()) return;
      if (!isOfPass(pass)) return;
      // The same word as the pass it upgrades (R135).
      void startSearch(pass.query, pass.filters, "auto", null, {
        id: pass.id,
        stageFloor: "refined",
        typing: pass.typing,
      });
    }, pass.delayMs);
  }

  /** Forgets the last search, so that nothing of it starts later. */
  function forgetDispatch(): void {
    liveState = resetLiveDispatch(liveState);
    owedPass = null;
  }

  function dispatchLive(
    stopAfter: Emission | null,
    upgradeAfterMs: number | null,
    written: boolean,
  ): void {
    if (stopped) return;
    const query = state.draft.trim();
    if (query === "") return;
    const filters = appliedFilter();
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

  /** Searches the text of this moment at once, without `typing`. */
  async function searchNow(mode: AdmissionMode): Promise<void> {
    if (stopped) return;
    clearLiveTimers();
    const query = state.draft.trim();
    if (query === "") return;
    await startSearch(query, appliedFilter(), mode, null);
  }

  async function submit(): Promise<void> {
    if (stopped) return;
    const kept = searchKeptByEnter(state, settingsNow());
    if (kept !== null) {
      clearLiveTimers();
      commit({ type: "kept", search: historySearch(kept) });
      // A search that only runs has no list to have been kept yet (R145).
      if (kept === state.shown) publish(keepList(state));
      return;
    }
    await searchNow("submit");
  }

  async function showMore(): Promise<void> {
    const { shown, view } = state;
    if (stopped || shown === null || view === null || !offersMore(state))
      return;
    clearLiveTimers();
    // The rows on screen stay until the longer list has come as far as they.
    await startSearch(shown.text, shown.filters, "auto", null, {
      id: shown.id,
      more: true,
      stageFloor: view.stage,
    });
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

  function recordAction(search: SearchRun | null): void {
    if (stopped || search === null) return;
    commit({ type: "action", search: historySearch(search) });
  }

  /**
   * Takes a changed filter form and searches with what applies of it, when
   * that changed (R142).
   */
  async function changeFilters(draft: FilterDraft): Promise<void> {
    if (stopped) return;
    const previous = filtersKey(appliedFilter());
    publish(setFilterDraftState(state, draft));
    if (filtersKey(appliedFilter()) === previous) return;
    await searchNow("auto");
  }

  /**
   * Cuts typed filters out of the text of the list on screen, puts the rest in
   * the field, and searches again (R141). The callers see that the list is not
   * old: the pieces are bytes of its text.
   */
  async function removeTypedFilters(
    pieces: readonly TypedFilter[],
  ): Promise<void> {
    if (stopped || state.shown === null) return;
    const text = withoutPieces(state.shown.text, pieces);
    if (text === "") return clear();
    publish(setDraft(state, text));
    await searchNow("auto");
  }

  async function clear(): Promise<void> {
    if (stopped) return;
    clearLiveTimers();
    forgetDispatch();
    await cancel();
    publish(setDraft(state, ""));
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
      waitForPass();
    },
    inputDraft(draft, kind = "typing") {
      if (stopped) return;
      // Every change of the text cancels what waits for its delay (R147).
      clearLiveTimers();
      publish(setDraft(state, draft));
      const filter = appliedFilter();
      const planned = planLiveSubmit(liveState, {
        draft,
        kind,
        filtersKey: filtersKey(filter),
        rerankEnabled: isRerankEnabled(),
        nowMs: nowMs(),
      });
      liveState = planned.state;
      // A pasted or dropped text is complete; nobody is writing its last word.
      const written = kind === "typing" || kind === "delete";
      switch (planned.intent.kind) {
        case "none":
          // The text of the last search again, or a text that is held back.
          waitForPass();
          return;
        case "cancel":
          owedPass = null;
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
    invalidateLiveCache: forgetDispatch,
    submit,
    searchAgain: searchNow,
    showMore,
    async retry() {
      if (stopped || state.retry === null) return;
      clearLiveTimers();
      const { query, filters } = state.retry;
      // The stored filter was already validated when it was sent.
      const more = state.asked?.more === true;
      const sameList = more && state.shown?.id === state.asked?.id;
      await startSearch(query, filters, "retry", null, {
        more,
        stageFloor: sameList ? state.view?.stage : null,
      });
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
        forgetDispatch();
        publish(setDraft(state, ""));
      }
    },
    cancel,
    clear,
    async removeTypedFilter(filter) {
      if (!isListOld(state)) await removeTypedFilters([filter]);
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
    dismissBusy() {
      if (!stopped) publish(dismissBusy(state));
    },
    setFilterDraft: changeFilters,
    removeFilterChip: (chip) =>
      changeFilters(removeChip(state.filterDraft, chip)),
    removeFilterKind: (kind) =>
      changeFilters(removeKind(state.filterDraft, kind)),
    removeLastFilterChip() {
      // The typed chips are shown after those of the bar (R41, R141).
      const typed = shownTypedFilters(state).at(-1);
      return typed === undefined
        ? changeFilters(removeLastChip(state.filterDraft))
        : removeTypedFilters([typed]);
    },
    clearFilters() {
      const draft = {
        ...state.filterDraft,
        ...NO_DATES,
        extensions: [],
        folderRootId: "",
        folderPrefix: "",
        minSize: { ...state.filterDraft.minSize, value: "" },
        maxSize: { ...state.filterDraft.maxSize, value: "" },
      };
      const typed = shownTypedFilters(state);
      if (typed.length === 0) {
        return changeFilters(draft);
      }
      // One search, without the typed pieces and the choices of the bar.
      publish(setFilterDraftState(state, draft));
      return removeTypedFilters(typed);
    },
    openHistory,
    closeHistory,
    toggleHistory,
    activateHistory,
    deleteHistoryEntry,
    clearHistory,
    recordAction,
    leave() {
      if (stopped) return;
      clearLiveTimers();
      forgetDispatch();
      void cancel();
      publish(leaveSearch(state));
      generation += 1;
    },
    start() {
      const wasStopped = stopped;
      stopped = false;
      if (wasStopped) {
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
      clearLiveTimers();
      // A session admitted before the teardown is no longer ours (R21).
      generation += 1;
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
