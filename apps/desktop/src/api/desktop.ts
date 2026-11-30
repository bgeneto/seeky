// The typed search client (SPEC-0014-R18, §4.8.1; the single IPC boundary of
// R53). It speaks only `start_search`, `cancel_search`, `get_capabilities`, and
// the `capabilities-changed` event, and it is built over an injectable
// transport so every unit test runs with a fake and no Tauri runtime
// (SPEC-0014 §4.14).
//
// The shell contract (WP-4.3, SPEC-0002 §10.4.5):
//   start_search(query, limit, filters, channel) -> SessionId (on admission)
//   cancel_search(session_id) -> "cancelled" | "already_finished"
//   get_capabilities() -> ProvisionCapabilities
// The channel carries only `SearchUpdate`; the terminal outcome is not sent,
// so a session closes on the update with `is_final: true` (R24) and a local
// cancel marks it cancelled (R22).
//
// This module imports no Tauri API: `src/api/tauri.ts` supplies the real
// transport, and `createDesktopApi(fakeTransport)` is the test seam.
import type {
  GovernorMode,
  GovernorStatus,
  IndexEvent,
  IndexStatus,
  IndexStatusView,
  ProvisionCapabilities,
  ProvisionEvent,
  SearchUpdate,
  SessionId,
  StartSearchRequest,
} from "./types.ts";
import type { IndexHealth, IndexProgress, Root, Status } from "../types.ts";

/** Removes a subscription; safe to call more than once. */
export type Unsubscribe = () => void;

/** The Tauri `Channel<T>` shape the webview hands to `start_search`. */
export interface SearchChannel<T> {
  onmessage: (message: T) => void;
}

/**
 * The one seam between the webview and the shell. A test supplies a fake; the
 * app supplies `tauriTransport()` (`src/api/tauri.ts`).
 */
export interface DesktopTransport {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  /** Opens a channel whose `onmessage` receives every payload, in order. */
  channel<T>(onMessage: (message: T) => void): SearchChannel<T>;
  listen<T>(event: string, handler: (payload: T) => void): Promise<Unsubscribe>;
}

/** The commands WP-7.3 may call (SPEC-0014-R18, SPEC-0002 §10.4.5). */
export const COMMANDS = {
  startSearch: "start_search",
  cancelSearch: "cancel_search",
  getCapabilities: "get_capabilities",
} as const;

/** The capability push channel (SPEC-0014 §4.8.2). */
export const CAPABILITIES_CHANGED_EVENT = "capabilities-changed";

/** What `cancel_search` reports (WP-4.3). */
export type CancelOutcome = "cancelled" | "already_finished";

/** The typed search surface of the desktop API. */
export interface DesktopApi {
  /**
   * Starts a session and routes every `SearchUpdate` to `onUpdate`. Resolves
   * with the admitted `SessionId` as soon as the engine admits the call;
   * updates may arrive before or after this promise settles, so the caller
   * adopts the id when it is known and otherwise takes it from the first
   * update.
   */
  startSearch(
    request: StartSearchRequest,
    onUpdate: (update: SearchUpdate) => void,
  ): Promise<SessionId>;
  /**
   * Cancels the session its id names. `"already_finished"` is an idempotent
   * no-op; an id the shell never started (or retired) rejects with a typed
   * `UnknownSession`, which the view treats as already terminal (R27).
   */
  cancelSearch(sessionId: SessionId): Promise<CancelOutcome>;
  getCapabilities(): Promise<ProvisionCapabilities>;
  /** Re-read the capability state after the engine announces a change. */
  onCapabilitiesChanged(listener: () => void): Promise<Unsubscribe>;
}

/**
 * Reads the `SessionId` the shell returns (`serde(transparent)` u64 -> number).
 * A `{ session_id }` wrapper is accepted too, so a shell that serializes the
 * id as a named field still works; anything else is not a usable id.
 */
export function normaliseSessionId(value: unknown): SessionId | null {
  if (typeof value === "number" && Number.isFinite(value) && value >= 0) {
    return value;
  }
  if (value !== null && typeof value === "object") {
    const id = (value as { session_id?: unknown }).session_id;
    if (typeof id === "number" && Number.isFinite(id) && id >= 0) return id;
  }
  return null;
}

/**
 * Which failure a rejected `start_search` is (SPEC-0014-R26). The shell
 * contract is a typed `{ kind: "busy" }`; the engine's `EngineError::SearchBusy`
 * display text is also recognized so a plain `String` command error works.
 */
export function startSearchFailure(error: unknown): "busy" | "failed" {
  if (error !== null && typeof error === "object") {
    const kind = (error as { kind?: unknown }).kind;
    if (kind === "busy") return "busy";
  }
  return /\bsearch busy\b/i.test(String(error)) ? "busy" : "failed";
}

/** Builds the typed search API over a transport. */
export function createDesktopApi(transport: DesktopTransport): DesktopApi {
  return {
    async startSearch(request, onUpdate) {
      // The channel is created before the call: updates that arrive while the
      // invocation is still pending are delivered, never buffered by us.
      const channel = transport.channel<SearchUpdate>(onUpdate);
      const result = await transport.invoke<unknown>(COMMANDS.startSearch, {
        query: request.query,
        limit: request.limit,
        filters: request.filters,
        channel,
      });
      const id = normaliseSessionId(result);
      if (id === null) {
        throw new Error("start_search returned no session id");
      }
      return id;
    },
    async cancelSearch(sessionId) {
      const result = await transport.invoke<unknown>(COMMANDS.cancelSearch, {
        sessionId,
      });
      return result === "already_finished" ? "already_finished" : "cancelled";
    },
    async getCapabilities() {
      const capabilities = await transport.invoke<ProvisionCapabilities>(
        COMMANDS.getCapabilities,
      );
      return Array.isArray(capabilities) ? capabilities : [];
    },
    onCapabilitiesChanged(listener) {
      return transport.listen(CAPABILITIES_CHANGED_EVENT, () => listener());
    },
  };
}

// ---------------------------------------------------------------- WP-7.4
// The Folders screen's commands and channels (SPEC-0014-R31-R36, §4.8.1). This
// stays inside the one IPC module (R53): views never import a Tauri API.

/** The v1 root commands and the v2 projections the Folders view consumes. */
export const INDEX_COMMANDS = {
  getStatus: "get_status",
  listRoots: "list_roots",
  addRoot: "add_root",
  removeRoot: "remove_root",
  setRootWatching: "set_root_watching",
  getIndexStatus: "get_index_status",
  setIndexMode: "set_index_mode",
  reindex: "reindex",
  cancelIndex: "cancel_index",
} as const;

/** The indexing channels (SPEC-0014 §4.8.2). */
export const INDEX_EVENTS = {
  indexProgress: "index-progress",
  indexHealth: "index-health",
  indexEvent: "index-event",
  provisioningProgress: "provisioning-progress",
} as const;

/**
 * The typed indexing surface. `get_index_status`, `set_index_mode`, `reindex`,
 * and `get_capabilities` are the v2 projections; the root commands are the v1
 * set, unchanged (SPEC-0014 §4.8.1).
 */
export interface IndexingApi {
  getStatus(): Promise<Status>;
  listRoots(): Promise<Root[]>;
  /** The v1 command keeps taking the path the native dialog returned. */
  addRoot(path: string): Promise<Root>;
  removeRoot(id: string): Promise<void>;
  setRootWatching(id: string, enabled: boolean): Promise<Root>;
  getIndexStatus(): Promise<IndexStatusView>;
  /** `"default"`, `"full_speed"`, or `"paused"`; the reply is the engine's. */
  setIndexMode(mode: GovernorMode): Promise<GovernorStatus>;
  /** `"all"` or one root id; the reply is the status the enqueue left. */
  reindex(scope: string): Promise<IndexStatus>;
  cancelIndex(): Promise<void>;
  getCapabilities(): Promise<ProvisionCapabilities>;
  onCapabilitiesChanged(listener: () => void): Promise<Unsubscribe>;
  onIndexProgress(
    listener: (progress: IndexProgress) => void,
  ): Promise<Unsubscribe>;
  onIndexHealth(listener: (health: IndexHealth) => void): Promise<Unsubscribe>;
  onIndexEvent(listener: (event: IndexEvent) => void): Promise<Unsubscribe>;
  /** The channel is declared by SPEC-0014 §4.8.2; the shell's forwarding is
   * tracked separately, so a missing channel simply delivers no events. */
  onProvisioningProgress(
    listener: (event: ProvisionEvent) => void,
  ): Promise<Unsubscribe>;
}

/** Builds the typed indexing API over a transport. */
export function createIndexingApi(transport: DesktopTransport): IndexingApi {
  return {
    async getStatus() {
      return transport.invoke<Status>(INDEX_COMMANDS.getStatus);
    },
    async listRoots() {
      const roots = await transport.invoke<Root[]>(INDEX_COMMANDS.listRoots);
      return Array.isArray(roots) ? roots : [];
    },
    async addRoot(path) {
      return transport.invoke<Root>(INDEX_COMMANDS.addRoot, { path });
    },
    async removeRoot(id) {
      await transport.invoke<void>(INDEX_COMMANDS.removeRoot, { id });
    },
    async setRootWatching(id, enabled) {
      return transport.invoke<Root>(INDEX_COMMANDS.setRootWatching, {
        id,
        enabled,
      });
    },
    async getIndexStatus() {
      const view = await transport.invoke<IndexStatusView>(
        INDEX_COMMANDS.getIndexStatus,
      );
      return {
        status: view.status,
        coverage: Array.isArray(view.coverage) ? view.coverage : [],
      };
    },
    async setIndexMode(mode) {
      return transport.invoke<GovernorStatus>(INDEX_COMMANDS.setIndexMode, {
        mode,
      });
    },
    async reindex(scope) {
      return transport.invoke<IndexStatus>(INDEX_COMMANDS.reindex, { scope });
    },
    async cancelIndex() {
      await transport.invoke<void>(INDEX_COMMANDS.cancelIndex);
    },
    async getCapabilities() {
      const capabilities = await transport.invoke<ProvisionCapabilities>(
        COMMANDS.getCapabilities,
      );
      return Array.isArray(capabilities) ? capabilities : [];
    },
    onCapabilitiesChanged(listener) {
      return transport.listen(CAPABILITIES_CHANGED_EVENT, () => listener());
    },
    onIndexProgress(listener) {
      return transport.listen<IndexProgress>(
        INDEX_EVENTS.indexProgress,
        listener,
      );
    },
    onIndexHealth(listener) {
      return transport.listen<IndexHealth>(INDEX_EVENTS.indexHealth, listener);
    },
    onIndexEvent(listener) {
      return transport.listen<IndexEvent>(INDEX_EVENTS.indexEvent, listener);
    },
    onProvisioningProgress(listener) {
      return transport.listen<ProvisionEvent>(
        INDEX_EVENTS.provisioningProgress,
        listener,
      );
    },
  };
}
