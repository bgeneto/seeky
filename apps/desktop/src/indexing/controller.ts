// The Folders controller (SPEC-0014 §4.9, R31-R36). It owns every IPC call for
// the Folders screen: the v1 root commands, the v2 `get_index_status` /
// `set_index_mode` / `reindex` projections, and the indexing channels. The
// state it keeps is engine data plus a localized notice or error key; the mode
// is stored nowhere (R35), and nothing here computes coverage or health.
import type { IndexingApi, Unsubscribe } from "../api/desktop.ts";
import type {
  GovernorMode,
  GovernorStatus,
  IndexEvent,
  IndexStatusView,
  ProvisionCapabilities,
  RepairOutcome,
} from "../api/types.ts";
import { addFolderErrorKey, OPERATION_ERROR_KEYS } from "../i18n/operations.ts";
import type { MessageKey, MessageValues } from "../i18n/messages.ts";
import { basename, cleanPath } from "../lib/paths.ts";
import {
  FIRST_RUN_IDLE,
  firstRunErrorKey,
  firstRunPlan,
  type FirstRunApi,
  type FirstRunState,
} from "../provisioning/first-run.ts";
import {
  updateProvisionView,
  type ProvisionView,
} from "../provisioning/status.ts";
import type { IndexHealth, IndexProgress, Root, Status } from "../types.ts";
import { governorMode } from "./status.ts";

/** A notice is re-rendered from its key, so it follows locale changes. */
export type IndexingNotice = { key: MessageKey; values?: MessageValues };

export type IndexingState = {
  /** True once `list_roots` has answered: only then can the list be empty. */
  rootsLoaded: boolean;
  status: Status | null;
  roots: Root[];
  index: IndexStatusView | null;
  /** The newest governor the engine reported (status, reply, or event). */
  governor: GovernorStatus | null;
  capabilities: ProvisionCapabilities;
  provisioning: ProvisionView;
  /** The first-run default-set plan and its install state (SPEC-0013 §5.1). */
  firstRun: FirstRunState;
  /** True while a `repair_assets` call is in flight (SPEC-0014-R61). */
  repairing: boolean;
  /** Per-asset result of the latest repair run (SPEC-0014-R61). */
  repairOutcome: RepairOutcome | null;
  progress: IndexProgress | null;
  /** `"all"` or a root id while a reindex call is in flight. */
  pendingScope: string | null;
  /** Root ids whose `remove_root` command is currently in flight. */
  removingRootIds: readonly string[];
  notice: IndexingNotice | null;
  error: MessageKey | null;
};

export interface IndexingController {
  getState(): IndexingState;
  subscribe(listener: () => void): Unsubscribe;
  /** Initial read plus every channel; safe to call twice. */
  start(): Promise<void>;
  stop(): void;
  /** Re-reads `get_status`, `list_roots`, and `get_index_status`. */
  refresh(): Promise<void>;
  refreshCapabilities(): Promise<void>;
  /** Re-read the first-run default-set plan (SPEC-0013 §5.1). */
  refreshFirstRun(): Promise<void>;
  /** Download and install the default set; search stays usable throughout. */
  applyFirstRun(): Promise<void>;
  /** Verify and repair installed assets without interrupting search (R61). */
  repairAssets(): Promise<void>;
  addRoot(path: string): Promise<void>;
  removeRoot(root: Root): Promise<void>;
  setWatching(root: Root): Promise<void>;
  /** Retry live updates for a root with a watcher issue (ADR-0092). */
  retryWatching(id: string): Promise<void>;
  reindex(scope: string): Promise<void>;
  reindexAll(): Promise<void>;
  pause(): Promise<void>;
  resume(): Promise<void>;
  /** One Full speed toggle: on from another mode, off from `full_speed` (R35). */
  toggleFullSpeed(): Promise<void>;
  dismissError(): void;
}

/** Minimum interval between event-driven status refreshes while jobs stream in. */
const DEFAULT_EVENT_REFRESH_INTERVAL_MS = 500;

export type IndexingControllerOptions = {
  /** Override the throttle window for event-driven status refreshes (tests). */
  refreshIntervalMs?: number;
  visibility?: Pick<
    Document,
    "hidden" | "addEventListener" | "removeEventListener"
  >;
};

/** Whether the status can change soon, so that it is read more often. */
function indexingActive(state: IndexingState): boolean {
  const status = state.index?.status;
  return (
    state.index?.coverage.some((entry) => entry.counting === true) === true ||
    state.status?.health.indexing === true ||
    state.firstRun.busy ||
    state.repairing ||
    state.pendingScope !== null ||
    state.removingRootIds.length > 0 ||
    (status !== undefined &&
      (status.reconcile !== "idle" ||
        status.lanes.some(
          (lane) =>
            lane.in_flight > 0 || (lane.paused === null && lane.pending > 0),
        )))
  );
}

function initialState(): IndexingState {
  return {
    rootsLoaded: false,
    status: null,
    roots: [],
    index: null,
    governor: null,
    capabilities: [],
    provisioning: { assets: [], failure: null },
    firstRun: FIRST_RUN_IDLE,
    repairing: false,
    repairOutcome: null,
    progress: null,
    pendingScope: null,
    removingRootIds: [],
    notice: null,
    error: null,
  };
}

/**
 * Builds the controller over a transport. Tests pass a fake `IndexingApi`; the
 * app passes `createIndexingApi(tauriTransport())`.
 */
export function createIndexingController(
  api: IndexingApi & Partial<FirstRunApi>,
  options: IndexingControllerOptions = {},
): IndexingController {
  let state = initialState();
  let started = false;
  const listeners = new Set<() => void>();
  const unlisteners: Unsubscribe[] = [];
  const refreshIntervalMs = Math.max(
    0,
    options.refreshIntervalMs ?? DEFAULT_EVENT_REFRESH_INTERVAL_MS,
  );
  let refreshInFlight = false;
  let refreshQueued = false;
  let lastRefreshAt = 0;
  let refreshTimer: ReturnType<typeof setTimeout> | null = null;
  let pollTimer: ReturnType<typeof setTimeout> | null = null;
  const visibility = options.visibility;

  function clearPollTimer(): void {
    if (pollTimer !== null) clearTimeout(pollTimer);
    pollTimer = null;
  }

  function schedulePoll(): void {
    if (!started || !visibility || visibility.hidden || pollTimer !== null)
      return;
    pollTimer = setTimeout(
      () => {
        pollTimer = null;
        scheduleEventRefresh(true);
      },
      indexingActive(state) ? 2_000 : 15_000,
    );
  }

  function onVisibilityChange(): void {
    if (visibility?.hidden) {
      clearPollTimer();
      clearRefreshTimer();
      refreshQueued = false;
    } else {
      scheduleEventRefresh(true);
    }
  }

  function clearRefreshTimer(): void {
    if (refreshTimer !== null) {
      clearTimeout(refreshTimer);
      refreshTimer = null;
    }
  }

  function runEventRefresh(): void {
    if (!started || visibility?.hidden || refreshInFlight) return;
    refreshInFlight = true;
    lastRefreshAt = Date.now();
    void refresh().finally(() => {
      refreshInFlight = false;
      if (refreshQueued && started) {
        refreshQueued = false;
        scheduleEventRefresh(false);
      }
      schedulePoll();
    });
  }

  function scheduleEventRefresh(immediate: boolean): void {
    if (!started || visibility?.hidden) return;
    if (immediate) {
      clearRefreshTimer();
      if (refreshInFlight) {
        refreshQueued = true;
      } else {
        runEventRefresh();
      }
      return;
    }
    const elapsed = Date.now() - lastRefreshAt;
    if (
      !refreshInFlight &&
      refreshTimer === null &&
      elapsed >= refreshIntervalMs
    ) {
      runEventRefresh();
      return;
    }
    if (refreshTimer === null) {
      const wait = Math.max(0, refreshIntervalMs - elapsed);
      refreshTimer = setTimeout(() => {
        refreshTimer = null;
        if (!started) return;
        if (refreshInFlight) {
          refreshQueued = true;
        } else {
          runEventRefresh();
        }
      }, wait);
    }
  }

  function publish(next: IndexingState) {
    if (next === state) return;
    const activityChanged =
      visibility && indexingActive(state) !== indexingActive(next);
    state = next;
    if (activityChanged) {
      clearPollTimer();
      schedulePoll();
    }
    for (const listener of [...listeners]) listener();
  }

  async function refresh(): Promise<void> {
    lastRefreshAt = Date.now();
    // Each answer is shown when it arrives: on a large index the folder list
    // takes milliseconds and the other two can take much longer.
    const reads = await Promise.allSettled([
      api.listRoots().then((roots) => {
        publish({ ...state, roots, rootsLoaded: true });
      }),
      api.getStatus().then((status) => publish({ ...state, status })),
      api.getIndexStatus().then((index) => {
        publish({ ...state, index, governor: index.status.governor });
      }),
    ]);
    if (reads.some((read) => read.status === "rejected")) {
      publish({ ...state, error: state.error ?? OPERATION_ERROR_KEYS.refresh });
    } else if (state.error === OPERATION_ERROR_KEYS.refresh) {
      publish({ ...state, error: null });
    }
  }

  /** Read the first-run plan; a build without the command keeps the panel
   * hidden instead of inventing a set (SPEC-0013 §5.1, ADR-0018). */
  async function refreshFirstRun(): Promise<void> {
    if (api.planFirstRun === undefined) return;
    try {
      const plan = firstRunPlan(await api.planFirstRun());
      publish({
        ...state,
        firstRun: plan === null ? FIRST_RUN_IDLE : { ...state.firstRun, plan },
      });
    } catch (error) {
      publish({
        ...state,
        firstRun: {
          ...state.firstRun,
          busy: false,
          errorKey: firstRunErrorKey(error),
        },
      });
    }
  }

  /** Start the default-set download; search stays usable throughout (ADR-0018). */
  async function applyFirstRun(): Promise<void> {
    if (api.applyFirstRun === undefined) return;
    if (state.firstRun.busy || state.repairing) return;
    publish({
      ...state,
      provisioning: { assets: [], failure: null },
      firstRun: { ...state.firstRun, busy: true, errorKey: null },
    });
    try {
      await api.applyFirstRun();
      await refreshFirstRun();
      publish({
        ...state,
        firstRun: { ...state.firstRun, busy: false, applied: true },
      });
    } catch (error) {
      // A partial install leaves the remaining files available to retry.
      await refreshFirstRun();
      publish({
        ...state,
        firstRun: {
          ...state.firstRun,
          busy: false,
          errorKey: firstRunErrorKey(error),
        },
      });
    }
    await refreshCapabilities();
    scheduleEventRefresh(true);
  }

  /** Verify installed assets and repair corrupt or missing files (R61). */
  async function repairAssets(): Promise<void> {
    if (api.repairAssets === undefined) return;
    if (state.repairing || state.firstRun.busy) return;
    publish({
      ...state,
      repairing: true,
      error: null,
      provisioning: { assets: [], failure: state.provisioning.failure },
    });
    try {
      const outcome = await api.repairAssets();
      const anyFailed = outcome.assets.some(
        (asset) => asset.status === "failed",
      );
      publish({
        ...state,
        repairing: false,
        repairOutcome: outcome,
        provisioning: anyFailed
          ? state.provisioning
          : { ...state.provisioning, failure: null },
      });
    } catch (error) {
      publish({
        ...state,
        repairing: false,
        error: firstRunErrorKey(error),
      });
    }
    await refreshFirstRun();
    await refreshCapabilities();
    scheduleEventRefresh(true);
  }

  async function refreshCapabilities(): Promise<void> {
    try {
      const capabilities = await api.getCapabilities();
      publish({ ...state, capabilities });
    } catch {
      // The command may be absent; search stays usable and no state is claimed.
    }
  }

  function subscribe(): void {
    void api
      .onIndexProgress((progress) => publish({ ...state, progress }))
      .then((off) => {
        if (started) unlisteners.push(off);
        else off();
      })
      .catch(() => undefined);
    void api
      .onIndexHealth((health: IndexHealth) => {
        publish({
          ...state,
          status: state.status ? { ...state.status, health } : state.status,
          progress: health.indexing ? state.progress : null,
        });
        if (!health.indexing) scheduleEventRefresh(true);
      })
      .then((off) => {
        if (started) unlisteners.push(off);
        else off();
      })
      .catch(() => undefined);
    void api
      .onIndexEvent((event: IndexEvent) => applyIndexEvent(event))
      .then((off) => {
        if (started) unlisteners.push(off);
        else off();
      })
      .catch(() => undefined);
    void api
      .onCapabilitiesChanged(() => {
        void refreshCapabilities();
        // The update of the OCR pack can end while the card for the first
        // installation is open, and then the card has less to fetch (R157).
        if (!state.firstRun.busy && state.firstRun.plan?.complete === false) {
          void refreshFirstRun();
        }
        scheduleEventRefresh(true);
      })
      .then((off) => {
        if (started) unlisteners.push(off);
        else off();
      })
      .catch(() => undefined);
    void api
      .onProvisioningProgress((event) => {
        if (!event || typeof event !== "object") return;
        if ("stage" in event && event.operation !== undefined) {
          const active = state.repairing
            ? "repair"
            : state.firstRun.busy
              ? "first_run"
              : null;
          // First run fetches the WebGPU companion as its own operation after
          // the search set (ADR-0073 decision 4). Its byte progress belongs to
          // the same download; its budget and its failure do not, so they
          // neither reset the bar nor fail the search set.
          const companion =
            active === "first_run" &&
            event.operation === "webgpu" &&
            event.stage !== "planned" &&
            event.stage !== "failed";
          if (event.operation !== active && !companion) return;
        }
        const provisioning = updateProvisionView(state.provisioning, event);
        if (provisioning !== state.provisioning)
          publish({ ...state, provisioning });
      })
      .then((off) => {
        if (started) unlisteners.push(off);
        else off();
      })
      .catch(() => undefined);
  }

  /**
   * Handle live `IndexerEvent` push updates (SPEC-0014 §4.8.2):
   * - `mode_changed` updates the governor synchronously without a command (R35).
   * - Lane transitions (`lane_paused`, `lane_resumed`, `backlog_drained`,
   *   `reconcile_finished`) refresh the status snapshot immediately.
   * - Streaming work (`job_finished`, `progress`) triggers a throttled refresh
   *   so resumed semantic indexing and watcher updates stay live without
   *   flooding IPC.
   */
  function applyIndexEvent(event: IndexEvent): void {
    if (event === null || typeof event !== "object") return;
    const changed = event.mode_changed;
    if (changed && changed.status) {
      const governor = changed.status;
      publish({
        ...state,
        governor,
        index: state.index
          ? { ...state.index, status: { ...state.index.status, governor } }
          : state.index,
      });
      return;
    }
    if (
      event.lane_paused !== undefined ||
      event.lane_resumed !== undefined ||
      event.backlog_drained !== undefined ||
      event.reconcile_finished !== undefined
    ) {
      scheduleEventRefresh(true);
      return;
    }
    if (event.job_finished !== undefined || event.progress !== undefined) {
      scheduleEventRefresh(false);
    }
  }

  async function setMode(mode: GovernorMode): Promise<void> {
    try {
      const reply = await api.setIndexMode(mode);
      // Show the engine's own reply: a refusal is visible immediately.
      publish({
        ...state,
        governor: reply,
        index: state.index
          ? {
              ...state.index,
              status: { ...state.index.status, governor: reply },
            }
          : state.index,
        error: null,
      });
      await refresh();
    } catch {
      publish({ ...state, error: "errors.indexing.mode" });
    }
  }

  /** The engine's newest mode: a reply or event wins over the status read. */
  function currentMode(): GovernorMode | "unknown" {
    return governorMode(
      state.governor?.mode ?? state.index?.status.governor?.mode,
    );
  }

  /** SPEC-0014-R35: the toggle turns full speed off when it is already on. */
  async function toggleFullSpeed(): Promise<void> {
    await setMode(currentMode() === "full_speed" ? "default" : "full_speed");
  }

  function setStateNotice(notice: IndexingNotice): void {
    publish({ ...state, notice, error: null });
  }

  async function addRoot(path: string): Promise<void> {
    try {
      const root = await api.addRoot(path);
      if (root.watch_enabled) {
        setStateNotice({ key: "folders.notice.addedWatching" });
      } else {
        // Indexing started with the add (F1), but later changes need Reindex
        // until watching works.
        publish({
          ...state,
          notice: null,
          error: "folders.notice.addedWatchFailed",
        });
      }
      await refresh();
    } catch (error) {
      publish({ ...state, error: addFolderErrorKey(error) });
    }
  }

  async function removeRoot(root: Root): Promise<void> {
    if (state.removingRootIds.includes(root.id)) return;
    publish({
      ...state,
      removingRootIds: [...state.removingRootIds, root.id],
      error: null,
    });
    try {
      await api.removeRoot(root.id);
      setStateNotice({
        key: "folders.notice.removed",
        values: { folder: basename(cleanPath(root.path)) },
      });
      await refresh();
    } catch {
      publish({ ...state, error: OPERATION_ERROR_KEYS.removeFolder });
    } finally {
      // Clear after `refresh()` so the row never flashes back to its normal
      // interactive controls before disappearing from the list.
      publish({
        ...state,
        removingRootIds: state.removingRootIds.filter((id) => id !== root.id),
      });
    }
  }

  async function retryWatching(id: string): Promise<void> {
    if (state.removingRootIds.includes(id)) return;
    try {
      // Turning watching on re-installs the watcher and clears the issue on
      // success; a failure stays a typed issue in the next health snapshot.
      const updated = await api.setRootWatching(id, true);
      publish({
        ...state,
        roots: state.roots.map((candidate) =>
          candidate.id === updated.id ? updated : candidate,
        ),
        error: null,
      });
      await refresh();
    } catch {
      publish({ ...state, error: OPERATION_ERROR_KEYS.watch });
      await refresh();
    }
  }

  async function setWatching(root: Root): Promise<void> {
    if (state.removingRootIds.includes(root.id)) return;
    try {
      // The reply decides the row and the notice, never the request (R31).
      const updated = await api.setRootWatching(root.id, !root.watch_enabled);
      publish({
        ...state,
        roots: state.roots.map((candidate) =>
          candidate.id === updated.id ? updated : candidate,
        ),
        notice: {
          key: updated.watch_enabled
            ? "folders.notice.watchResumed"
            : "folders.notice.watchPaused",
          values: { folder: basename(cleanPath(updated.path)) },
        },
        error: null,
      });
      await refresh();
    } catch {
      publish({ ...state, error: OPERATION_ERROR_KEYS.watch });
      await refresh();
    }
  }

  async function reindex(scope: string): Promise<void> {
    if (state.pendingScope !== null) return;
    if (scope !== "all" && state.removingRootIds.includes(scope)) return;
    publish({
      ...state,
      pendingScope: scope,
      notice: null,
      error: null,
    });
    try {
      await api.reindex(scope);
      setStateNotice({ key: "folders.notice.reindexRequested" });
      await refresh();
    } catch {
      publish({ ...state, error: "errors.indexing.reindex" });
    } finally {
      publish({ ...state, pendingScope: null });
    }
  }

  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    async start() {
      if (started) return;
      started = true;
      visibility?.addEventListener("visibilitychange", onVisibilityChange);
      subscribe();
      await Promise.all([refresh(), refreshCapabilities(), refreshFirstRun()]);
      schedulePoll();
    },
    stop() {
      started = false;
      visibility?.removeEventListener("visibilitychange", onVisibilityChange);
      clearPollTimer();
      clearRefreshTimer();
      refreshQueued = false;
      for (const off of unlisteners.splice(0)) off();
      listeners.clear();
    },
    refresh,
    refreshCapabilities,
    refreshFirstRun,
    addRoot,
    removeRoot,
    setWatching,
    retryWatching,
    reindex,
    reindexAll: () => reindex("all"),
    applyFirstRun,
    repairAssets,
    pause: () => setMode("paused"),
    resume: () => setMode("default"),
    toggleFullSpeed,
    dismissError() {
      publish({ ...state, error: null });
    },
  };
}
