// The search controller: intents -> `DesktopApi` calls + the pure store
// (SPEC-0014 §5.6, R22-R27). It owns the session generation, so a superseded
// call's late update or outcome never reaches the store, and it is the only
// search-path module that calls the transport through `DesktopApi`.
import {
  startSearchFailure,
  type DesktopApi,
  type Unsubscribe,
} from "../api/desktop.ts";
import type { MetadataFilter, StartSearchRequest } from "../api/types.ts";
import type { SelectionKey } from "./selection.ts";
import type { ResultRow } from "./emissions.ts";
import {
  applySearchUpdate,
  currentRow,
  dismissBusy,
  initialSearchState,
  isSearching,
  leaveSearch,
  moveSearchSelection,
  resultRows,
  searchBusy,
  selectSearchRow,
  sessionFinished,
  sessionStarted,
  setCapabilities,
  setDraft,
  setPageSize,
  submitSearch,
  type SearchState,
} from "./store.ts";

/** Default hit limit of an interactive session (SPEC-0002 §10.4.6, 1..=50). */
export const DEFAULT_SEARCH_LIMIT = 24;

export type SearchControllerOptions = {
  limit?: number;
  pageSize?: number;
  filters?: MetadataFilter | null;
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
  /** Leaving the view cancels the session and drops the slot (§5.6). */
  leave(): void;
  /** Window teardown: cancel, unsubscribe, and ignore late events. */
  dispose(): void;
}

/**
 * Builds the controller over a transport. Tests pass a fake `DesktopApi`;
 * the app passes `createDesktopApi(tauriTransport())`.
 */
export function createSearchController(
  api: DesktopApi,
  options: SearchControllerOptions = {},
): SearchController {
  let state = initialSearchState({ pageSize: options.pageSize });
  let generation = 0;
  let disposed = false;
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
      if (!disposed) publish(setCapabilities(state, capabilities));
    } catch {
      // The command may not exist yet (WP-4.3). Search stays usable; the
      // semantic explanation is simply not claimed (R25).
    }
  }

  // A capability transition re-reads the state instead of trusting a payload
  // (SPEC-0014 §4.8.2).
  void api
    .onCapabilitiesChanged(() => {
      void refreshCapabilities();
    })
    .then((off) => {
      if (disposed) off();
      else unlisten = off;
    })
    .catch(() => undefined);

  async function submit(request?: {
    query?: string;
    filters?: MetadataFilter | null;
  }): Promise<void> {
    if (disposed) return;
    const query = (request?.query ?? state.draft).trim();
    if (query === "") return;
    const filters =
      request?.filters !== undefined
        ? request.filters
        : options.filters !== undefined
          ? options.filters
          : state.filters;
    const run = ++generation;
    publish(submitSearch(state, query, filters));
    const args: StartSearchRequest = {
      query,
      limit: options.limit ?? DEFAULT_SEARCH_LIMIT,
      filters: filters ?? null,
    };
    try {
      const admitted = await api.startSearch(args, (update) => {
        // A superseded call's channel is no longer ours (R22).
        if (run !== generation || disposed) return;
        publish(applySearchUpdate(state, update));
      });
      // `start_search` returns on admission; updates may already have been
      // applied. Adopting the id lets Escape cancel before the first update.
      if (run === generation && !disposed) {
        publish(sessionStarted(state, admitted));
      }
    } catch (error) {
      if (run !== generation || disposed) return;
      if (startSearchFailure(error) === "busy") {
        publish(searchBusy(state));
      } else {
        // The shell delivers no mid-session outcome (the channel carries only
        // `SearchUpdate`), so a rejected start is the observable failure path:
        // keep the last list and offer the retry (R27, §5.12).
        publish(sessionFinished(state, "failed"));
      }
    }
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
      if (!disposed) publish(setDraft(state, draft));
    },
    submit,
    async retry() {
      if (disposed || state.retry === null) return;
      const { query, filters } = state.retry;
      await submit({ query, filters });
    },
    async escape() {
      if (disposed) return;
      if (isSearching(state)) {
        await cancel();
        return;
      }
      if (state.draft !== "") publish(setDraft(state, ""));
    },
    cancel,
    async clear() {
      if (disposed) return;
      await cancel();
      publish(setDraft(state, ""));
    },
    move(key) {
      if (!disposed) publish(moveSearchSelection(state, key));
    },
    select(key) {
      if (!disposed) publish(selectSearchRow(state, key));
    },
    setPageSize(size) {
      if (!disposed) publish(setPageSize(state, size));
    },
    selectedRow: () => currentRow(state),
    rows: () => resultRows(state),
    refreshCapabilities,
    dismissBusy() {
      if (!disposed) publish(dismissBusy(state));
    },
    leave() {
      if (disposed) return;
      void cancel();
      publish(leaveSearch(state));
      generation += 1;
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      generation += 1;
      unlisten?.();
      unlisten = null;
      const id = state.slot?.id ?? null;
      if (isSearching(state) && id !== null) {
        void api.cancelSearch(id).catch(() => undefined);
      }
      listeners.clear();
    },
  };
}
