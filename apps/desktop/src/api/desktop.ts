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
  ProvisionCapabilities,
  SearchUpdate,
  SessionId,
  StartSearchRequest,
} from "./types.ts";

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

/** The commands the desktop client may call (SPEC-0014-R18, R52, SPEC-0002 §10.4.5). */
export const COMMANDS = {
  startSearch: "start_search",
  cancelSearch: "cancel_search",
  getCapabilities: "get_capabilities",
  openDocument: "open_document",
  revealDocument: "reveal_document",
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
  /**
   * The preview's primary action (R52): the shell opens an allowlisted
   * document and reveals everything else. It takes the document id only; the
   * path is resolved inside the shell from the engine and never crosses the
   * webview boundary.
   */
  openDocument(documentId: string): Promise<void>;
  /**
   * The preview's secondary action (R52): the shell always reveals the
   * document in the system file manager, never opens it.
   */
  revealDocument(documentId: string): Promise<void>;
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
    async openDocument(documentId) {
      await transport.invoke<void>(COMMANDS.openDocument, { id: documentId });
    },
    async revealDocument(documentId) {
      await transport.invoke<void>(COMMANDS.revealDocument, { id: documentId });
    },
    onCapabilitiesChanged(listener) {
      return transport.listen(CAPABILITIES_CHANGED_EVENT, () => listener());
    },
  };
}
