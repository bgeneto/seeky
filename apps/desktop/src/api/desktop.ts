// The one typed IPC client (SPEC-0014-R53, §4.8.1). Every command the desktop
// issues and every event it listens to is declared here, once. Views, hooks,
// and pure modules never import a Tauri API: `src/api/tauri.ts` supplies the
// real transport and `createDesktopApi(fakeTransport)` is the test seam
// (SPEC-0014 §4.14).
//
// The search surface is exactly the WP-4.3/v2 session contract (R18):
//   start_search(query, limit, filters, utc_offset_minutes, typing, channel)
//     -> SessionId (on admission)
//   cancel_search(session_id) -> "cancelled" | "already_finished"
//   get_capabilities() -> ProvisionCapabilities
// The channel carries the SPEC-0002 v2.1 `SessionMessage` union: the v1
// `SearchUpdate` emissions, or exactly one typed `SessionFailure` when the
// active session terminates `Failed` (D-0132). A session otherwise closes on
// the update with `is_final: true` (R24), and a local cancel marks it
// cancelled (R22). The retired v1 search command and the v1.1 blocking command
// are deliberately absent: the desktop never calls either (R18, R39).
import type { CatalogLocale } from "../i18n/locale.ts";
import type {
  AutostartStatus,
  ConfigSnapshotView,
  ExclusionChange,
  ExclusionPreview,
  Exclusions,
  ExclusionsSaved,
  GlobalShortcutStatus,
  GpuDevicePreferences,
  GovernorMode,
  GovernorStatus,
  IndexEvent,
  IndexStatus,
  IndexStatusView,
  CapabilitiesProjection,
  MetadataFilter,
  PreviewHtml,
  PreviewInfo,
  PreviewOffice,
  PreviewPageHighlights,
  PreviewSource,
  ProviderBenchmarkReport,
  ProviderDiagnostics,
  ProviderPolicyView,
  ProvisionCapabilities,
  ProvisionEvent,
  RepairOutcome,
  ProvisioningProgress,
  SearchUpdate,
  SessionFailureCause,
  SessionId,
  SessionMessage,
  StartSearchRequest,
  TextContextWindow,
  ThirdPartyNotices,
  Mark,
} from "./types.ts";
import {
  capabilitiesOf,
  ocrUpdateOf,
  packsOf,
  sessionFailureCause,
} from "./types.ts";
import type {
  DocumentView,
  EngineInfo,
  IndexHealth,
  IndexProgress,
  IndexSummary,
  Root,
  Status,
} from "../types.ts";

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
  /**
   * The native folder dialog (SPEC-0014 §4.5: user-initiated only). It lives
   * on the transport so a component never imports the dialog plugin.
   */
  pickDirectory(title: string, startAt?: string): Promise<string | null>;
}

/**
 * Every command the desktop declares, with its wire name (SPEC-0014 §4.8.1).
 * `probe_backend` is the v1 backend control, still shipped; WP-7.6 replaces
 * the surface, not the boundary.
 */
export const COMMANDS = {
  getStatus: "get_status",
  listRoots: "list_roots",
  addRoot: "add_root",
  removeRoot: "remove_root",
  setRootWatching: "set_root_watching",
  startIndex: "start_index",
  cancelIndex: "cancel_index",
  getDocument: "get_document",
  getPreviewContext: "get_preview_context",
  getPreviewInfo: "get_preview_info",
  getPreviewPage: "get_preview_page",
  getPreviewPageHighlights: "get_preview_page_highlights",
  getPreviewMarkdown: "get_preview_markdown",
  getPreviewHtml: "get_preview_html",
  getPreviewOffice: "get_preview_office",
  probeBackend: "probe_backend",
  openDocument: "open_document",
  openExternalLink: "open_external_link",
  revealDocument: "reveal_document",
  copyDocumentFile: "copy_document_file",
  // SPEC-0014 §4.18 / R88: the OS icon for a file type, by extension only.
  getFileTypeIcon: "get_file_type_icon",
  // SPEC-0017 R6, R14, R15: the local log's desktop surface.
  logUiEvent: "log_ui_event",
  getDiagnosticsText: "get_diagnostics_text",
  openLogsFolder: "open_logs_folder",
  getDetailedLogging: "get_detailed_logging",
  setDetailedLogging: "set_detailed_logging",
  startSearch: "start_search",
  cancelSearch: "cancel_search",
  getCapabilities: "get_capabilities",
  configSnapshot: "config_snapshot",
  getProviderDiagnostics: "get_provider_diagnostics",
  getGpuDevicePreferences: "get_gpu_device_preferences",
  setGpuDevicePreference: "set_gpu_device_preference",
  getNotices: "get_notices",
  getCodeIndexing: "get_code_indexing",
  setCodeIndexing: "set_code_indexing",
  // SPEC-0014 R128, R129 (ADR-0101): excluded subfolders and patterns.
  getExclusions: "get_exclusions",
  previewExclusions: "preview_exclusions",
  setExclusions: "set_exclusions",
  getImageOcr: "get_image_ocr",
  setImageOcr: "set_image_ocr",
  getRerankingEnabled: "get_reranking_enabled",
  setRerankingEnabled: "set_reranking_enabled",
  getOcrEnabled: "get_ocr_enabled",
  setOcrEnabled: "set_ocr_enabled",
  dismissWebgpuPackOffer: "dismiss_webgpu_pack_offer",
  resetWebgpuPackOffer: "reset_webgpu_pack_offer",
  getUseGpuForBackgroundIndexing: "get_use_gpu_for_background_indexing",
  setUseGpuForBackgroundIndexing: "set_use_gpu_for_background_indexing",
  installWebgpuPack: "install_webgpu_pack",
  removeWebgpuPack: "remove_webgpu_pack",
  benchmarkProviders: "benchmark_providers",
  discardCalibration: "discard_calibration",
  installRerankerPack: "install_reranker_pack",
  removeRerankerPack: "remove_reranker_pack",
  updateOcrPack: "update_ocr_pack",
  planFirstRun: "plan_first_run",
  applyFirstRun: "apply_first_run",
  repairAssets: "repair_assets",
  setProviderPolicy: "set_provider_policy",
  // SPEC-0014 §4.17 / R72-R77: one command per engine history call.
  recordSearch: "record_search",
  listSearchHistory: "list_search_history",
  deleteSearchHistory: "delete_search_history",
  clearSearchHistory: "clear_search_history",
  searchHistoryEnabled: "search_history_enabled",
  setSearchHistoryEnabled: "set_search_history_enabled",
  // SPEC-0014 R108-R111 / ADR-0076: global shortcut & autostart.
  getGlobalShortcut: "get_global_shortcut",
  setGlobalShortcut: "set_global_shortcut",
  getAutostart: "get_autostart",
  setAutostart: "set_autostart",
  getStartedHidden: "get_started_hidden",
  // SPEC-0014-R156: the language of the tray menu.
  setTrayLocale: "set_tray_locale",
  // ADR-0095: resolves when the background engine open is ready.
  awaitEngineReady: "await_engine_ready",
  // ADR-0123: offered by the startup surface for a damaged index only.
  rebuildDamagedIndex: "rebuild_damaged_index",
} as const;

/** The events the desktop subscribes to (SPEC-0014 §4.8.2). */
export const EVENTS = {
  capabilitiesChanged: "capabilities-changed",
  indexProgress: "index-progress",
  indexHealth: "index-health",
  providerDiagnostics: "provider-diagnostics",
  trayOpenSettings: "tray-open-settings",
  trayAddFolder: "tray-add-folder",
  shortcutFocusSearch: "shortcut-focus-search",
} as const;

/** The capability push channel, kept as a named export for the search view. */
export const CAPABILITIES_CHANGED_EVENT = EVENTS.capabilitiesChanged;

/** What `cancel_search` reports (WP-4.3). */
export type CancelOutcome = "cancelled" | "already_finished";

/** What `probe_backend` reports (the v1 backend control). */
export type ProbeResult = Pick<EngineInfo, "backend" | "device" | "model">;

/** The search subset the search controller depends on (R18-R30). */
export interface SearchApi {
  /**
   * Starts a session and routes every channel message to `onMessage`: each
   * `SearchUpdate` emission, and at most one terminal `SessionFailure` when
   * the active session fails after admission (SPEC-0002 v2.1, D-0132).
   * Resolves with the admitted `SessionId` as soon as the engine admits the
   * call; messages may arrive before or after this promise settles, so the
   * caller adopts the id when it is known and otherwise takes it from the
   * first update.
   */
  startSearch(
    request: StartSearchRequest,
    onMessage: (message: SessionMessage) => void,
  ): Promise<SessionId>;
  /**
   * Cancels the session its id names. `"already_finished"` is an idempotent
   * no-op; an id the shell never started (or retired) rejects with a typed
   * `UnknownSession`, which the view treats as already terminal (R27).
   */
  cancelSearch(sessionId: SessionId): Promise<CancelOutcome>;
  /** Tray context menu "Settings" item opens the Settings view. */
  onTrayOpenSettings?(listener: () => void): Promise<Unsubscribe>;
  /** Tray context menu "Add folder…" item opens the folder dialog (R155). */
  onTrayAddFolder?(listener: () => void): Promise<Unsubscribe>;
  /** Global shortcut pressed: switch to Search and focus the query input. */
  onShortcutFocusSearch?(listener: () => void): Promise<Unsubscribe>;
  /** SPEC-0014-R110: true when launched with `--autostart` (stay in tray). */
  getStartedHidden?(): Promise<boolean>;
}

/** `auto`, `cpu`, or `webgpu` (SPEC-0012-R12). Other names are not this command. */
export type ProviderPolicyName = "auto" | "cpu" | "webgpu";

/**
 * Fixed project links the About page may open in the user's browser through the
 * narrow `open_external_link` shell command (ADR-0006).
 */
export type ExternalLinkId =
  | "repository"
  | "website"
  | "releases"
  | "issues"
  | "documentation"
  | "license"
  | "author";

/**
 * One recorded search as `list_search_history` returns it (SPEC-0002 §11.4.2,
 * SPEC-0014 §4.17). The query is user text and is only ever rendered as a text
 * node; `filters` is the same wire shape `start_search` takes.
 */
export type SearchHistoryEntry = {
  /** Decimal string of the row id; never reused, never zero. */
  id: string;
  /** The query text, byte for byte as it was recorded. */
  query: string;
  /** The stored filters. */
  filters: MetadataFilter;
  /** UTC Unix milliseconds. */
  recorded_at_ms: number;
};

/**
 * The search-history subset (SPEC-0014-R72-R78, §4.17, ADR-0045). Every method
 * is one shell command, which is one engine call: the desktop keeps no history
 * of its own and writes none to webview storage.
 */
export interface HistoryApi {
  /**
   * R75: record one committed search. `true` when a row was written; the
   * engine answers `false` for an empty query, disabled history, or an unknown
   * enabled value, and writes nothing.
   */
  recordSearch(query: string, filters: MetadataFilter | null): Promise<boolean>;
  /** R72: the entries, in the engine's order (newest first). */
  listSearchHistory(): Promise<SearchHistoryEntry[]>;
  /** R77: delete one entry by id. */
  deleteSearchHistory(id: string): Promise<void>;
  /** R77: delete every entry; the enabled flag is unchanged. */
  clearSearchHistory(): Promise<void>;
  /**
   * R75/R76: the engine's enabled flag. Only a literal `true` counts as
   * enabled, so an absent or unknown answer never records anything (R56).
   */
  searchHistoryEnabled(): Promise<boolean>;
  /**
   * R76: `false` stops recording and deletes every entry in one transaction.
   * The shown value is re-read through `searchHistoryEnabled`, never taken
   * optimistically from this call.
   */
  setSearchHistoryEnabled(enabled: boolean): Promise<void>;
}

/** A stored entry, or `null` when the payload cannot be rendered safely. */
export function parseHistoryEntry(value: unknown): SearchHistoryEntry | null {
  if (value === null || typeof value !== "object") return null;
  const entry = value as {
    id?: unknown;
    query?: unknown;
    filters?: unknown;
    recorded_at_ms?: unknown;
  };
  if (typeof entry.id !== "string" || entry.id === "") return null;
  if (typeof entry.query !== "string") return null;
  if (typeof entry.recorded_at_ms !== "number") return null;
  if (!Number.isFinite(entry.recorded_at_ms)) return null;
  const filters =
    entry.filters === null || typeof entry.filters !== "object"
      ? {}
      : (entry.filters as MetadataFilter);
  return {
    id: entry.id,
    query: entry.query,
    filters,
    recorded_at_ms: entry.recorded_at_ms,
  };
}

/** The diagnostics and snapshot subset the settings controller depends on. */
/** The levels `log_ui_event` accepts (SPEC-0017-R14). */
export type UiLogLevel = "info" | "warn" | "error";

export interface SettingsApi {
  /** R42: `EngineConfigSnapshot`, read only when the disclosure opens. */
  configSnapshot(): Promise<ConfigSnapshotView>;
  /** R43: the initial provider diagnostics read. */
  getProviderDiagnostics(): Promise<ProviderDiagnostics>;
  getGpuDevicePreferences?(): Promise<GpuDevicePreferences>;
  setGpuDevicePreference?(token: string | null): Promise<void>;
  /** R43: the push; one versioned envelope per provider event. */
  onProviderDiagnostics(
    listener: (diagnostics: ProviderDiagnostics) => void,
  ): Promise<Unsubscribe>;
  /**
   * R46: the capabilities projection, packs included. Callers that only need
   * states keep using `getCapabilities`, which returns the list alone.
   */
  getCapabilitiesProjection(): Promise<CapabilitiesProjection>;
  /** R45: the deterministic notices document. No network. */
  getNotices(): Promise<ThirdPartyNotices>;
  /** R63: the engine's `index.code_indexing` value. Off by default. */
  getCodeIndexing(): Promise<boolean>;
  /** R63: persist the setting. The reply is the engine's value. */
  setCodeIndexing(enabled: boolean): Promise<boolean>;
  /** R99 (ADR-0078): the engine's `index.image_ocr` value. Off by default. */
  getImageOcr(): Promise<boolean>;
  /** R99 (ADR-0078): persist `index.image_ocr`. The reply is the engine's value. */
  setImageOcr(enabled: boolean): Promise<boolean>;
  /** WP-4.8 / U5 (D-0177): the engine's `search.reranking_enabled` value. Off by default. */
  getRerankingEnabled(): Promise<boolean>;
  /** WP-4.8 / U5 (D-0177): persist the opt-in reranking setting. */
  setRerankingEnabled(enabled: boolean): Promise<boolean>;
  /** WP-3.8 slice 4 (ADR-0049): read `ocr.enabled` (on by default). */
  getOcrEnabled(): Promise<boolean>;
  /** WP-3.8 slice 4 (ADR-0049): persist `ocr.enabled`. */
  setOcrEnabled(enabled: boolean): Promise<boolean>;
  /**
   * SPEC-0017-R15: the redacted log excerpt "Copy diagnostics" puts on the
   * clipboard. Nothing is sent anywhere (R16).
   */
  getDiagnosticsText?(): Promise<string>;
  /** SPEC-0017-R15: reveal the log folder; never opens a file. */
  openLogsFolder?(): Promise<void>;
  /** Open one allowlisted project URL in the user's default browser. */
  openExternalLink?(link: ExternalLinkId): Promise<void>;
  /** SPEC-0017-R6: whether "Detailed logging" is on for this run. */
  getDetailedLogging?(): Promise<boolean>;
  /** SPEC-0017-R6: turn "Detailed logging" on or off for this run only. */
  setDetailedLogging?(enabled: boolean): Promise<boolean>;
  /** SPEC-0014-R108/R109: read configured global shortcut and OS status. */
  getGlobalShortcut?(): Promise<GlobalShortcutStatus>;
  /** SPEC-0014-R109: set or disable (`null`) the global shortcut. */
  setGlobalShortcut?(shortcut: string | null): Promise<GlobalShortcutStatus>;
  /** SPEC-0014-R110: read OS start-at-login registration state. */
  getAutostart?(): Promise<AutostartStatus>;
  /** SPEC-0014-R110: enable or disable OS start-at-login (`--autostart`). */
  setAutostart?(enabled: boolean): Promise<AutostartStatus>;
  /** R62: persist dismissal of the GPU-tier offer. Nothing is downloaded. */
  dismissWebgpuPackOffer(): Promise<boolean>;
  /** R62: clear the dismissal so the engine may raise the offer again. */
  resetWebgpuPackOffer(): Promise<boolean>;
  /** R80-R81: install the opt-in WebGPU pack. The reply is `installed`. */
  installWebgpuPack(): Promise<boolean>;
  /** R80-R81: remove the installed WebGPU pack. The reply is `installed`. */
  removeWebgpuPack(): Promise<boolean>;
  /** SPEC-0012-R4, R5: run quick CPU vs WebGPU speed check and persist measurements. */
  benchmarkProviders?(): Promise<ProviderBenchmarkReport>;
  /** ADR-0073 Decision 6: discard measurements written by onboarding calibration. */
  discardCalibration?(): Promise<void>;
  /** WP-4.8 / D-0177: install the opt-in CPU reranker pack. */
  installRerankerPack(): Promise<boolean>;
  /** WP-4.8 / D-0177: remove the installed opt-in CPU reranker pack. */
  removeRerankerPack(): Promise<boolean>;
  /**
   * R157: start the update of a replaced OCR pack now. Resolves when the update
   * has ended.
   */
  updateOcrPack(): Promise<void>;
  /** R83: read `providers.use_gpu_for_background_indexing` (default off). */
  getUseGpuForBackgroundIndexing(): Promise<boolean>;
  /** R83: persist `providers.use_gpu_for_background_indexing`. */
  setUseGpuForBackgroundIndexing(enabled: boolean): Promise<boolean>;
  /** R43: policy for new sessions. Does not register a WebGPU provider. */
  setProviderPolicy(policy: ProviderPolicyName): Promise<ProviderPolicyView>;
  /** R46: a capability transition re-reads the projection (§4.8.2). */
  onCapabilitiesChanged(listener: () => void): Promise<Unsubscribe>;
  /** Tray context menu "Settings" item opens the Settings view. */
  onTrayOpenSettings?(listener: () => void): Promise<Unsubscribe>;
  /** Tray context menu "Add folder…" item opens the folder dialog (R155). */
  onTrayAddFolder?(listener: () => void): Promise<Unsubscribe>;
  /** Global shortcut pressed: switch to Search and focus the query input. */
  onShortcutFocusSearch?(listener: () => void): Promise<Unsubscribe>;
  /** SPEC-0014-R110: true when launched with `--autostart` (stay in tray). */
  getStartedHidden?(): Promise<boolean>;
  /** R156: the tray menu takes the language of the window. */
  setTrayLocale(locale: CatalogLocale): Promise<void>;
  /**
   * ADR-0095: resolves when the shell finished opening the engine; rejects
   * when the open failed, with `{ code: "index-damaged", folders }` or
   * `{ code: "failed" }` (SPEC-0014-R150). Safe to call before the engine is
   * managed.
   */
  awaitEngineReady(): Promise<void>;
  /**
   * SPEC-0014-R150: rebuilds a damaged index. `withoutFolders` is that the
   * user agreed to start without folders. Rejects with a code.
   */
  rebuildDamagedIndex(withoutFolders: boolean): Promise<void>;
  /** R81: live byte-level progress on `provisioning-progress` (§4.16). */
  onPackProgress?(
    listener: (progress: ProvisioningProgress) => void,
  ): Promise<Unsubscribe>;
}

/** The excluded subfolders and patterns (SPEC-0014 R128, R129; ADR-0101). */
export interface ExclusionsApi {
  getExclusions(): Promise<Exclusions>;
  /** What `change` would take out of the index. Nothing is saved. */
  previewExclusions(change: ExclusionChange): Promise<ExclusionPreview>;
  /** Saves `change`, unless an entry of it is refused. */
  setExclusions(change: ExclusionChange): Promise<ExclusionsSaved>;
}

/** The typed surface the shell renders: one method per declared item. */
export interface DesktopApi
  extends SearchApi, SettingsApi, IndexingApi, HistoryApi, ExclusionsApi {
  getStatus(): Promise<Status>;
  listRoots(): Promise<Root[]>;
  /** The v1 command keeps taking the path the native dialog returned. */
  addRoot(path: string): Promise<Root>;
  removeRoot(id: string): Promise<void>;
  setRootWatching(id: string, enabled: boolean): Promise<Root>;
  startIndex(path: string): Promise<IndexSummary>;
  cancelIndex(): Promise<void>;
  getDocument(id: string): Promise<DocumentView | null>;
  getPreviewContext?(
    id: string,
    chunkId: number | null,
    snippetStartUtf8: number | null,
    snippetEndUtf8: number | null,
    maxBytes?: number,
  ): Promise<TextContextWindow | null>;
  getPreviewInfo?(id: string): Promise<PreviewInfo | null>;
  getPreviewPage?(
    id: string,
    page: number,
    maxWidth: number,
  ): Promise<Uint8Array>;
  getPreviewPageHighlights?(
    id: string,
    page: number,
    marks: Mark[],
  ): Promise<PreviewPageHighlights | null>;
  getPreviewMarkdown?(
    id: string,
    maxBytes?: number,
  ): Promise<PreviewSource | null>;
  getPreviewHtml?(
    id: string,
    marks: Mark[],
    maxBytes?: number,
    passage?: string,
  ): Promise<PreviewHtml | null>;
  /**
   * Bounded structured Office/ODF preview (SPEC-0002-R68, ADR-0089): the
   * document id plus locator-derived 1-based hints, never a path.
   */
  getPreviewOffice?(
    id: string,
    sheetHint: number | null,
    rowHint: number | null,
    slideHint: number | null,
  ): Promise<PreviewOffice | null>;
  probeBackend(backend: string): Promise<ProbeResult>;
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
  /**
   * Copies an indexed document's file reference to the OS clipboard so the user
   * can paste the file into the file manager, email, or chat.
   */
  copyDocumentFile(documentId: string): Promise<void>;
  /**
   * The OS default icon for a file type (SPEC-0014-R88, §4.18): PNG bytes, or
   * empty bytes for none. It takes the extension only, never a path.
   */
  getFileTypeIcon(extension: string): Promise<Uint8Array>;
  /** The native folder dialog; a component only passes the localized title. */
  pickFolder(title: string, startAt?: string): Promise<string | null>;
  /**
   * SPEC-0017-R14: write one shown error or notice key to the local log. The
   * shell rejects any key outside the en catalog's `errors.*` and
   * `folders.notice.*`; only the key is sent, never its values.
   */
  logUiEvent(level: UiLogLevel, key: string): Promise<void>;
  onIndexProgress(
    listener: (progress: IndexProgress) => void,
  ): Promise<Unsubscribe>;
  onIndexHealth(listener: (health: IndexHealth) => void): Promise<Unsubscribe>;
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
 * Reads one `start_search` channel payload as the SPEC-0002 v2.1
 * `SessionMessage` union (§10.4.1, D-0132). An emission keeps its exact v1
 * shape; a failure carries `{ session_id, cause }`, and its cause is
 * normalized to one of the five categories, so an older client never renders
 * an unknown wire string. Any other shape is not a session message and is
 * discarded, leaving the last list and the session untouched.
 */
export function parseSessionMessage(value: unknown): SessionMessage | null {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    return null;
  }
  const message = value as Record<string, unknown>;
  if (message.cause !== undefined) {
    if (typeof message.cause !== "string") return null;
    const id = message.session_id;
    if (typeof id !== "number" || !Number.isFinite(id) || id < 0) return null;
    const cause: SessionFailureCause = sessionFailureCause(message.cause);
    return { session_id: id, cause };
  }
  if (
    typeof message.stage === "string" &&
    typeof message.sequence === "number" &&
    message.response !== null &&
    typeof message.response === "object"
  ) {
    return value as SearchUpdate;
  }
  return null;
}

/**
 * Minutes from UTC to the local time at `at`, positive to the east, as the
 * engine counts them (SPEC-0002-R72). `getTimezoneOffset` counts the other way.
 */
export function utcOffsetMinutes(at: Date): number {
  return 0 - at.getTimezoneOffset();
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

/** A notices payload is the document, not an error string or a path. */
function isNoticesDocument(value: unknown): value is ThirdPartyNotices {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    return false;
  }
  const document = value as ThirdPartyNotices;
  return (
    typeof document.manifest_id === "string" &&
    Array.isArray(document.assets) &&
    Array.isArray(document.dependencies)
  );
}

/** Builds the typed desktop API over a transport. */
export function createDesktopApi(transport: DesktopTransport): DesktopApi {
  return {
    ...createIndexingApi(transport),
    async awaitEngineReady() {
      await transport.invoke<void>(COMMANDS.awaitEngineReady);
    },
    async rebuildDamagedIndex(withoutFolders: boolean) {
      await transport.invoke<void>(COMMANDS.rebuildDamagedIndex, {
        withoutFolders,
      });
    },
    async getStatus() {
      return transport.invoke<Status>(COMMANDS.getStatus);
    },
    async listRoots() {
      const roots = await transport.invoke<Root[]>(COMMANDS.listRoots);
      return Array.isArray(roots) ? roots : [];
    },
    async addRoot(path) {
      return transport.invoke<Root>(COMMANDS.addRoot, { path });
    },
    async removeRoot(id) {
      await transport.invoke<void>(COMMANDS.removeRoot, { id });
    },
    async setRootWatching(id, enabled) {
      return transport.invoke<Root>(COMMANDS.setRootWatching, { id, enabled });
    },
    async startIndex(path) {
      return transport.invoke<IndexSummary>(COMMANDS.startIndex, { path });
    },
    async cancelIndex() {
      await transport.invoke<void>(COMMANDS.cancelIndex);
    },
    async getDocument(id) {
      return transport.invoke<DocumentView | null>(COMMANDS.getDocument, {
        id,
      });
    },
    async getPreviewContext(
      id,
      chunkId,
      snippetStartUtf8,
      snippetEndUtf8,
      maxBytes,
    ) {
      const reply = await transport.invoke<TextContextWindow | null>(
        COMMANDS.getPreviewContext,
        {
          id,
          chunkId,
          snippetStartUtf8,
          snippetEndUtf8,
          maxBytes: maxBytes ?? null,
        },
      );
      return reply ?? null;
    },
    async getPreviewInfo(id) {
      const reply = await transport.invoke<PreviewInfo | null>(
        COMMANDS.getPreviewInfo,
        { id },
      );
      return reply ?? null;
    },
    async getPreviewPage(id, page, maxWidth) {
      const reply = await transport.invoke<ArrayBuffer | Uint8Array | null>(
        COMMANDS.getPreviewPage,
        { id, page, maxWidth },
      );
      if (reply instanceof Uint8Array) return reply;
      if (reply instanceof ArrayBuffer) return new Uint8Array(reply);
      return new Uint8Array(0);
    },
    async getPreviewPageHighlights(id, page, marks) {
      const reply = await transport.invoke<PreviewPageHighlights | null>(
        COMMANDS.getPreviewPageHighlights,
        { id, page, marks },
      );
      return reply ?? null;
    },
    async getPreviewMarkdown(id, maxBytes) {
      const reply = await transport.invoke<PreviewSource | null>(
        COMMANDS.getPreviewMarkdown,
        { id, maxBytes: maxBytes ?? null },
      );
      return reply ?? null;
    },
    async getPreviewHtml(id, marks, maxBytes, passage) {
      const reply = await transport.invoke<PreviewHtml | null>(
        COMMANDS.getPreviewHtml,
        { id, marks, maxBytes: maxBytes ?? null, passage: passage ?? null },
      );
      return reply ?? null;
    },
    async getPreviewOffice(id, sheetHint, rowHint, slideHint) {
      const reply = await transport.invoke<PreviewOffice | null>(
        COMMANDS.getPreviewOffice,
        { id, sheetHint, rowHint, slideHint },
      );
      return reply ?? null;
    },
    async probeBackend(backend) {
      return transport.invoke<ProbeResult>(COMMANDS.probeBackend, { backend });
    },
    async openDocument(documentId) {
      await transport.invoke<void>(COMMANDS.openDocument, { id: documentId });
    },
    async revealDocument(documentId) {
      await transport.invoke<void>(COMMANDS.revealDocument, { id: documentId });
    },
    async copyDocumentFile(documentId) {
      await transport.invoke<void>(COMMANDS.copyDocumentFile, {
        id: documentId,
      });
    },
    async logUiEvent(level, key) {
      await transport.invoke<void>(COMMANDS.logUiEvent, { level, key });
    },
    async getDiagnosticsText() {
      const value = await transport.invoke<unknown>(
        COMMANDS.getDiagnosticsText,
      );
      if (typeof value !== "string") {
        throw new Error("get_diagnostics_text returned no text");
      }
      return value;
    },
    async openLogsFolder() {
      await transport.invoke<void>(COMMANDS.openLogsFolder);
    },
    async openExternalLink(link) {
      await transport.invoke<void>(COMMANDS.openExternalLink, { link });
    },
    async getDetailedLogging() {
      const value = await transport.invoke<unknown>(
        COMMANDS.getDetailedLogging,
      );
      return value === true;
    },
    async setDetailedLogging(enabled) {
      const value = await transport.invoke<unknown>(
        COMMANDS.setDetailedLogging,
        { enabled },
      );
      if (typeof value !== "boolean") {
        throw new Error("set_detailed_logging returned no value");
      }
      return value;
    },
    async getFileTypeIcon(extension) {
      // A raw `tauri::ipc::Response` reaches `invoke` as an ArrayBuffer
      // (D-0190 note 1); a fake may answer with a typed array.
      const reply = await transport.invoke<ArrayBuffer | Uint8Array | null>(
        COMMANDS.getFileTypeIcon,
        { extension },
      );
      if (reply instanceof Uint8Array) return reply;
      if (reply instanceof ArrayBuffer) return new Uint8Array(reply);
      return new Uint8Array(0);
    },
    pickFolder(title, startAt) {
      return transport.pickDirectory(title, startAt);
    },
    async startSearch(request, onMessage) {
      // The channel is created before the call: messages that arrive while the
      // invocation is still pending are delivered, never buffered by us. The
      // parser is the one place the wire shape becomes a typed message.
      const channel = transport.channel<unknown>((message) => {
        const parsed = parseSessionMessage(message);
        if (parsed !== null) onMessage(parsed);
      });
      const result = await transport.invoke<unknown>(COMMANDS.startSearch, {
        query: request.query,
        limit: request.limit,
        filters: request.filters,
        // Taken here, so every search sends the offset of its own moment.
        utcOffsetMinutes: utcOffsetMinutes(new Date()),
        ...(request.stopAfter != null ? { stopAfter: request.stopAfter } : {}),
        ...(request.typing === true ? { typing: true } : {}),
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
      const capabilities = await transport.invoke<
        ProvisionCapabilities | CapabilitiesProjection
      >(COMMANDS.getCapabilities);
      return capabilitiesOf(capabilities);
    },
    async getCapabilitiesProjection() {
      const value = await transport.invoke<
        ProvisionCapabilities | CapabilitiesProjection
      >(COMMANDS.getCapabilities);
      return {
        capabilities: capabilitiesOf(value),
        packs: packsOf(value),
        ocr_update: ocrUpdateOf(value),
      };
    },
    async getNotices() {
      const document = await transport.invoke<ThirdPartyNotices>(
        COMMANDS.getNotices,
      );
      if (!isNoticesDocument(document)) {
        throw new Error("get_notices returned no document");
      }
      return document;
    },
    async getCodeIndexing() {
      const value = await transport.invoke<unknown>(COMMANDS.getCodeIndexing);
      return value === true;
    },
    async setCodeIndexing(enabled) {
      const value = await transport.invoke<unknown>(COMMANDS.setCodeIndexing, {
        enabled,
      });
      if (typeof value !== "boolean") {
        throw new Error("set_code_indexing returned no value");
      }
      return value;
    },
    getExclusions() {
      return transport.invoke<Exclusions>(COMMANDS.getExclusions);
    },
    previewExclusions(change) {
      return transport.invoke<ExclusionPreview>(COMMANDS.previewExclusions, {
        change,
      });
    },
    setExclusions(change) {
      return transport.invoke<ExclusionsSaved>(COMMANDS.setExclusions, {
        change,
      });
    },
    async getImageOcr() {
      const value = await transport.invoke<unknown>(COMMANDS.getImageOcr);
      return value === true;
    },
    async setImageOcr(enabled) {
      const value = await transport.invoke<unknown>(COMMANDS.setImageOcr, {
        enabled,
      });
      if (typeof value !== "boolean") {
        throw new Error("set_image_ocr returned no value");
      }
      return value;
    },
    async getRerankingEnabled() {
      const value = await transport.invoke<unknown>(
        COMMANDS.getRerankingEnabled,
      );
      return value === true;
    },
    async setRerankingEnabled(enabled) {
      const value = await transport.invoke<unknown>(
        COMMANDS.setRerankingEnabled,
        { enabled },
      );
      if (typeof value !== "boolean") {
        throw new Error("set_reranking_enabled returned no value");
      }
      return value;
    },
    async getOcrEnabled() {
      const value = await transport.invoke<unknown>(COMMANDS.getOcrEnabled);
      return value !== false;
    },
    async setOcrEnabled(enabled) {
      const value = await transport.invoke<unknown>(COMMANDS.setOcrEnabled, {
        enabled,
      });
      if (typeof value !== "boolean") {
        throw new Error("set_ocr_enabled returned no value");
      }
      return value;
    },
    async dismissWebgpuPackOffer() {
      const value = await transport.invoke<unknown>(
        COMMANDS.dismissWebgpuPackOffer,
      );
      return value === true;
    },
    async resetWebgpuPackOffer() {
      const value = await transport.invoke<unknown>(
        COMMANDS.resetWebgpuPackOffer,
      );
      return value === true;
    },
    async installWebgpuPack() {
      const value = await transport.invoke<unknown>(COMMANDS.installWebgpuPack);
      return value === true;
    },
    async removeWebgpuPack() {
      const value = await transport.invoke<unknown>(COMMANDS.removeWebgpuPack);
      return value === true;
    },
    async benchmarkProviders() {
      return transport.invoke<ProviderBenchmarkReport>(
        COMMANDS.benchmarkProviders,
      );
    },
    async discardCalibration() {
      await transport.invoke<void>(COMMANDS.discardCalibration);
    },
    async installRerankerPack() {
      const value = await transport.invoke<unknown>(
        COMMANDS.installRerankerPack,
      );
      return value === true;
    },
    async removeRerankerPack() {
      const value = await transport.invoke<unknown>(
        COMMANDS.removeRerankerPack,
      );
      return value === true;
    },
    async updateOcrPack() {
      await transport.invoke<void>(COMMANDS.updateOcrPack);
    },
    getGpuDevicePreferences() {
      return transport.invoke<GpuDevicePreferences>(
        COMMANDS.getGpuDevicePreferences,
      );
    },
    setGpuDevicePreference(token) {
      return transport.invoke<void>(COMMANDS.setGpuDevicePreference, { token });
    },
    async getUseGpuForBackgroundIndexing() {
      const value = await transport.invoke<unknown>(
        COMMANDS.getUseGpuForBackgroundIndexing,
      );
      return value !== false;
    },
    async setUseGpuForBackgroundIndexing(enabled) {
      const value = await transport.invoke<unknown>(
        COMMANDS.setUseGpuForBackgroundIndexing,
        { enabled },
      );
      return value === true;
    },
    async setProviderPolicy(policy) {
      const view = await transport.invoke<ProviderPolicyView>(
        COMMANDS.setProviderPolicy,
        { policy },
      );
      if (
        view !== null &&
        typeof view === "object" &&
        (view.policy === "auto" ||
          view.policy === "cpu" ||
          view.policy === "webgpu")
      ) {
        return { policy: view.policy };
      }
      return { policy };
    },
    onCapabilitiesChanged(listener) {
      return transport.listen(CAPABILITIES_CHANGED_EVENT, () => listener());
    },
    onPackProgress(listener) {
      return transport.listen<ProvisioningProgress>(
        "provisioning-progress",
        listener,
      );
    },
    onIndexProgress(listener) {
      return transport.listen<IndexProgress>(EVENTS.indexProgress, listener);
    },
    onIndexHealth(listener) {
      return transport.listen<IndexHealth>(EVENTS.indexHealth, listener);
    },
    async configSnapshot() {
      return transport.invoke<ConfigSnapshotView>(COMMANDS.configSnapshot);
    },
    async getProviderDiagnostics() {
      return transport.invoke<ProviderDiagnostics>(
        COMMANDS.getProviderDiagnostics,
      );
    },
    onProviderDiagnostics(listener) {
      return transport.listen<ProviderDiagnostics>(
        EVENTS.providerDiagnostics,
        listener,
      );
    },
    // SPEC-0014-R72-R78: one command per engine history call, so history never
    // passes through a second store, a console, or webview storage.
    async recordSearch(query, filters) {
      const id = await transport.invoke<unknown>(COMMANDS.recordSearch, {
        query,
        filters,
      });
      return typeof id === "string" && id !== "";
    },
    async listSearchHistory() {
      const rows = await transport.invoke<unknown>(COMMANDS.listSearchHistory);
      if (!Array.isArray(rows)) return [];
      const entries: SearchHistoryEntry[] = [];
      for (const row of rows) {
        const entry = parseHistoryEntry(row);
        if (entry !== null) entries.push(entry);
      }
      return entries;
    },
    async deleteSearchHistory(id) {
      await transport.invoke<void>(COMMANDS.deleteSearchHistory, { id });
    },
    async clearSearchHistory() {
      await transport.invoke<void>(COMMANDS.clearSearchHistory);
    },
    async searchHistoryEnabled() {
      const value = await transport.invoke<unknown>(
        COMMANDS.searchHistoryEnabled,
      );
      return value === true;
    },
    async setSearchHistoryEnabled(enabled) {
      await transport.invoke<void>(COMMANDS.setSearchHistoryEnabled, {
        enabled,
      });
    },
    onTrayOpenSettings(listener) {
      return transport.listen<void>(EVENTS.trayOpenSettings, () => listener());
    },
    onTrayAddFolder(listener) {
      return transport.listen<void>(EVENTS.trayAddFolder, () => listener());
    },
    onShortcutFocusSearch(listener) {
      return transport.listen<void>(EVENTS.shortcutFocusSearch, () =>
        listener(),
      );
    },
    async getGlobalShortcut() {
      return transport.invoke<GlobalShortcutStatus>(COMMANDS.getGlobalShortcut);
    },
    async setGlobalShortcut(shortcut) {
      return transport.invoke<GlobalShortcutStatus>(
        COMMANDS.setGlobalShortcut,
        { shortcut },
      );
    },
    async getAutostart() {
      return transport.invoke<AutostartStatus>(COMMANDS.getAutostart);
    },
    async setAutostart(enabled) {
      return transport.invoke<AutostartStatus>(COMMANDS.setAutostart, {
        enabled,
      });
    },
    async getStartedHidden() {
      const value = await transport.invoke<unknown>(COMMANDS.getStartedHidden);
      return value === true;
    },
    async setTrayLocale(locale) {
      await transport.invoke<void>(COMMANDS.setTrayLocale, { locale });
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
  /** Tray context menu "Settings" item opens the Settings view. */
  onTrayOpenSettings?(listener: () => void): Promise<Unsubscribe>;
  /** Tray context menu "Add folder…" item opens the folder dialog (R155). */
  onTrayAddFolder?(listener: () => void): Promise<Unsubscribe>;
  /** Global shortcut pressed: switch to Search and focus the query input. */
  onShortcutFocusSearch?(listener: () => void): Promise<Unsubscribe>;
  /** SPEC-0014-R110: true when launched with `--autostart` (stay in tray). */
  getStartedHidden?(): Promise<boolean>;
  onIndexProgress(
    listener: (progress: IndexProgress) => void,
  ): Promise<Unsubscribe>;
  onIndexHealth(listener: (health: IndexHealth) => void): Promise<Unsubscribe>;
  onIndexEvent(listener: (event: IndexEvent) => void): Promise<Unsubscribe>;
  /** The channel is declared by SPEC-0014 §4.8.2; the shell's forwarding is
   * tracked separately, so a missing channel simply delivers no events. */
  onProvisioningProgress(
    listener: (event: ProvisionEvent | ProvisioningProgress) => void,
  ): Promise<Unsubscribe>;
  /**
   * The first-run default-set plan: what is missing, its size, and its licence
   * (SPEC-0013 §5.1, R6, R43). The reply is parsed by
   * `src/provisioning/first-run.ts`, which is the one place the wire shape
   * becomes render data; an older shell without the command leaves it
   * undefined and the panel stays hidden.
   */
  planFirstRun?(): Promise<unknown>;
  /** Download, verify, and install the default set (SPEC-0013-R8-R11). */
  applyFirstRun?(): Promise<boolean>;
  /** Verify installed assets and repair corrupt/missing files (SPEC-0014-R61). */
  repairAssets?(): Promise<RepairOutcome>;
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
        cpu_stand_in: view.cpu_stand_in ?? null,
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
      const capabilities = await transport.invoke<
        ProvisionCapabilities | CapabilitiesProjection
      >(COMMANDS.getCapabilities);
      return capabilitiesOf(capabilities);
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
      return transport.listen<ProvisionEvent | ProvisioningProgress>(
        INDEX_EVENTS.provisioningProgress,
        listener,
      );
    },
    async planFirstRun() {
      return transport.invoke<unknown>(COMMANDS.planFirstRun);
    },
    async applyFirstRun() {
      return transport.invoke<boolean>(COMMANDS.applyFirstRun);
    },
    async repairAssets() {
      return transport.invoke<RepairOutcome>(COMMANDS.repairAssets);
    },
  };
}
