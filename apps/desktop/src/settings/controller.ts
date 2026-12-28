// The settings controller: intents -> `DesktopApi` calls + a small pure state
// (SPEC-0014 R42-R44, §4.8.2, §4.9). It owns the provider-diagnostics
// subscription, the initial `get_provider_diagnostics` read, the capability
// list the optional packs render, the on-demand `config_snapshot` read, and
// the one GPU-tier offer of this app session. The view only dispatches
// intents and renders this state.
import type {
  ExternalLinkId,
  HistoryApi,
  ProviderPolicyName,
  SettingsApi,
  Unsubscribe,
} from "../api/desktop.ts";
import type { MessageKey } from "../i18n/messages.ts";
import type {
  AutostartStatus,
  ConfigSnapshotView,
  GlobalShortcutStatus,
  GpuDevicePreferences,
  OcrUpdate,
  OptionalPack,
  ProviderBenchmarkReport,
  ProviderDiagnostics,
  ProviderId,
  ProvisionCapabilities,
  ThirdPartyNotices,
} from "../api/types.ts";
import {
  updateProvisionView,
  type ProvisionView,
} from "../provisioning/status.ts";
import {
  setKnownHistoryEnabled,
  setTurnOffDialogOpen,
} from "../search/historyGate.ts";
import {
  diagnosticsSupported,
  mergeProviderDiagnostics,
} from "./diagnostics.ts";
import { shortcutErrorKey } from "./shortcut.ts";

/** A switch whose new value the engine saves and reports back. */
export type SavedSwitch =
  "codeIndexing" | "imageOcr" | "reranking" | "ocr" | "backgroundGpu";

/** Everything the settings view renders (R42-R44, R46). */
export type SettingsState = {
  /** The retained provider event stream; `null` before the first read. */
  diagnostics: ProviderDiagnostics | null;
  /** A localized fallback when the initial read failed (v1 R8). */
  diagnosticsError: MessageKey | null;
  /** A schema newer than this build: show the notice, no detail (§4.8.2). */
  diagnosticsUnsupported: boolean;
  /** The capability list; `null` until the first read (R46). */
  capabilities: ProvisionCapabilities | null;
  /** Optional packs from the same read. `null` until it returns (R46). */
  packs: OptionalPack[] | null;
  /** The update of a replaced OCR pack, from the same read (R157). */
  ocrUpdate: OcrUpdate;
  /** True while the request of the update button has no answer. */
  ocrUpdateRequested: boolean;
  /** Why `packs` could not be read. */
  packsError: MessageKey | null;
  /** The schema-2 snapshot, read only when the disclosure opens (R42). */
  snapshot: ConfigSnapshotView | null;
  snapshotLoading: boolean;
  snapshotError: MessageKey | null;
  /** The notices document, or `null` before the read (R45). */
  notices: ThirdPartyNotices | null;
  noticesError: MessageKey | null;
  /**
   * The engine's code-indexing value. `null` until `get_code_indexing`
   * returns; the view treats that as the off default (R63).
   */
  codeIndexing: boolean | null;
  codeIndexingError: MessageKey | null;
  /** R99 (ADR-0078): `index.image_ocr`. `null` until `get_image_ocr` answers. */
  imageOcr: boolean | null;
  imageOcrError: MessageKey | null;
  /**
   * The engine's progressive reranking value. `null` until
   * `get_reranking_enabled` returns; off by default (WP-4.8 / U5, D-0177).
   */
  rerankingEnabled: boolean | null;
  rerankingError: MessageKey | null;
  /** WP-3.8 slice 4 (ADR-0049): `ocr.enabled`, on by default. */
  ocrEnabled: boolean | null;
  ocrError: MessageKey | null;
  /**
   * The engine's `search_history_enabled()` value. `null` until read; never
   * updated optimistically (SPEC-0014-R76).
   */
  searchHistoryEnabled: boolean | null;
  searchHistoryError: MessageKey | null;
  /** True while the turn-off confirmation dialog is open (R76). */
  searchHistoryDisableDialogOpen: boolean;
  /** A failed `set_provider_policy` (R43). */
  policyError: MessageKey | null;
  /** The in-flight optional pack action (R80–R81, D-0177), or `null`. */
  packAction: "install" | "remove" | null;
  /** Which optional pack has an in-flight action, or `null`. */
  packActionKind: "webgpu" | "rerank" | null;
  /** Live byte-level progress while installing a pack (R81), or `null`. */
  packProgress: ProvisionView | null;
  /** A failed optional pack action. */
  packError: MessageKey | null;
  /** Whether the user must restart to pick up the installed/removed pack. */
  packRestart: boolean;
  /** R83: `providers.use_gpu_for_background_indexing`, default off. */
  useGpuForBackgroundIndexing: boolean | null;
  useGpuForBackgroundIndexingError: MessageKey | null;
  /** The one GPU-tier offer of this app session, if the engine sent one. */
  offer: ProviderId | null;
  offerDismissed: boolean;
  offerError: MessageKey | null;
  /** True while the quick CPU-vs-WebGPU speed check is running. */
  benchmarkRunning: boolean;
  /** Result of the most recent CPU-vs-WebGPU speed check, or `null`. */
  benchmarkReport: ProviderBenchmarkReport | null;
  /** Localized error key if the speed check failed. */
  benchmarkError: MessageKey | null;
  /**
   * SPEC-0017-R6: "Detailed logging" for this run. `null` until read; never
   * updated optimistically.
   */
  detailedLogging: boolean | null;
  /** SPEC-0017-R15: true once "Copy diagnostics" put the text on the clipboard. */
  diagnosticsCopied: boolean;
  /** A failed log action (open folder, copy, switch). */
  logsError: MessageKey | null;
  /** SPEC-0014-R108/R109: global shortcut configuration and OS status. */
  globalShortcut: GlobalShortcutStatus | null;
  /** Switches whose change the engine has not confirmed yet. */
  savingSwitches: readonly SavedSwitch[];
  globalShortcutBusy: boolean;
  globalShortcutError: MessageKey | null;
  /** SPEC-0014-R110: OS start-at-login state. */
  autostart: AutostartStatus | null;
  autostartBusy: boolean;
  autostartError: MessageKey | null;
  /** A failed About external link open. */
  externalLinkError: MessageKey | null;
};

export interface SettingsController {
  gpuDevicePreferences(): Promise<GpuDevicePreferences | null>;
  setGpuDevicePreference(token: string | null): Promise<void>;
  getState(): SettingsState;
  subscribe(listener: () => void): Unsubscribe;
  /** Idempotent: initial provider read + both push channels. */
  start(): void;
  /** Applies one envelope from the `provider-diagnostics` channel. */
  acceptDiagnostics(diagnostics: ProviderDiagnostics): void;
  /** Reads `config_snapshot` the first time the disclosure opens (R42). */
  openDiagnostics(): Promise<void>;
  /** Re-reads provider diagnostics and model/device routing (SPEC-0014-R104). */
  refreshRouting(): Promise<void>;
  /** Re-reads the capability projection after `capabilities-changed`. */
  refreshCapabilities(): Promise<void>;
  /**
   * Dismisses the offer for this session and persists it (R62). Nothing is
   * downloaded. The post-1.0 install confirmation is not this action.
   */
  dismissGpuOffer(): void;
  /** Clears the persisted dismissal so a later offer may be shown (R62). */
  resetGpuOffer(): void;
  /** R43: `set_provider_policy` for a new session. No restart. */
  setPolicy(policy: string): Promise<void>;
  /** SPEC-0017-R6: `set_detailed_logging`; the reply replaces the value. */
  setDetailedLogging(enabled: boolean): Promise<void>;
  /** SPEC-0014-R109: update or disable (`null`) the global shortcut. */
  setGlobalShortcut(shortcut: string | null): Promise<boolean>;
  /** SPEC-0014-R110: enable or disable start-at-login in the OS. */
  setAutostart(enabled: boolean): Promise<void>;
  /** SPEC-0017-R15: reveal the log folder. */
  openLogsFolder(): Promise<void>;
  /** Open an allowlisted project link in the user's default browser. */
  openExternalLink(link: ExternalLinkId): Promise<void>;
  /**
   * SPEC-0017-R15: read the diagnostics text and hand it to `write` (the
   * view passes the clipboard). Nothing is sent anywhere.
   */
  copyDiagnostics(write: (text: string) => Promise<void>): Promise<void>;
  /** R63: `set_code_indexing`. The reply replaces the shown value. */
  setCodeIndexing(enabled: boolean): Promise<void>;
  /** R99 (ADR-0078): `set_image_ocr`. The reply replaces the shown value. */
  setImageOcr(enabled: boolean): Promise<void>;
  /** WP-4.8 / U5 (D-0177): `set_reranking_enabled`. The reply replaces the shown value. */
  setRerankingEnabled(enabled: boolean): Promise<void>;
  /** WP-3.8 slice 4 (ADR-0049): `set_ocr_enabled`. The reply replaces the shown value. */
  setOcrEnabled(enabled: boolean): Promise<void>;
  /** R76: opens the turn-off dialog and stops recording immediately. */
  requestDisableSearchHistory(): void;
  /** R76: closes the turn-off dialog, keeps entries, and resumes recording. */
  cancelDisableSearchHistory(): void;
  /** R76: calls `set_search_history_enabled(false)` and re-reads the engine flag. */
  confirmDisableSearchHistory(): Promise<void>;
  /** R76: calls `set_search_history_enabled(true)` and re-reads the engine flag. */
  enableSearchHistory(): Promise<void>;
  /** R80–R81: install the opt-in WebGPU pack. */
  installWebgpuPack(): Promise<void>;
  /** R80–R81: remove the installed WebGPU pack. */
  removeWebgpuPack(): Promise<void>;
  /** WP-4.8 / D-0177: install the opt-in CPU reranker pack. */
  installRerankerPack(): Promise<void>;
  /** WP-4.8 / D-0177: install the reranker pack and turn progressive reranking on. */
  installAndEnableRerankerPack(): Promise<void>;
  /** WP-4.8 / D-0177: remove the installed opt-in CPU reranker pack. */
  removeRerankerPack(): Promise<void>;
  /** R157: start the update of a replaced OCR pack now. */
  updateOcrPack(): Promise<void>;
  /** R83: persist `providers.use_gpu_for_background_indexing`. */
  setUseGpuForBackgroundIndexing(enabled: boolean): Promise<void>;
  /** SPEC-0012-R4, R5: run quick CPU-vs-WebGPU speed check and persist measurements. */
  runProviderBenchmark(): Promise<void>;
  /** Discard persisted provider calibration and refresh routing/diagnostics. */
  discardCalibration(): Promise<void>;
  /**
   * Teardown: drops both push subscriptions and ignores later calls.
   * Reversible through `start()`, because React StrictMode's development
   * effect replay runs setup, cleanup, setup without remounting.
   */
  stop(): void;
}

export function initialSettingsState(): SettingsState {
  return {
    diagnostics: null,
    diagnosticsError: null,
    diagnosticsUnsupported: false,
    capabilities: null,
    packs: null,
    ocrUpdate: "none",
    ocrUpdateRequested: false,
    packsError: null,
    snapshot: null,
    snapshotLoading: false,
    snapshotError: null,
    notices: null,
    noticesError: null,
    codeIndexing: null,
    codeIndexingError: null,
    imageOcr: null,
    imageOcrError: null,
    rerankingEnabled: null,
    rerankingError: null,
    ocrEnabled: null,
    ocrError: null,
    searchHistoryEnabled: null,
    searchHistoryError: null,
    searchHistoryDisableDialogOpen: false,
    policyError: null,
    packAction: null,
    packActionKind: null,
    packProgress: null,
    packError: null,
    packRestart: false,
    useGpuForBackgroundIndexing: null,
    useGpuForBackgroundIndexingError: null,
    offer: null,
    offerDismissed: false,
    offerError: null,
    benchmarkRunning: false,
    benchmarkReport: null,
    benchmarkError: null,
    detailedLogging: null,
    diagnosticsCopied: false,
    logsError: null,
    globalShortcut: null,
    savingSwitches: [],
    globalShortcutBusy: false,
    globalShortcutError: null,
    autostart: null,
    autostartBusy: false,
    autostartError: null,
    externalLinkError: null,
  };
}

function isPolicyName(policy: string): policy is ProviderPolicyName {
  return policy === "auto" || policy === "cpu" || policy === "webgpu";
}

/** Builds the controller over the typed client; tests pass the fake. */
export function createSettingsController(
  api: SettingsApi &
    Partial<HistoryApi> & { discardCalibration?: () => Promise<void> },
): SettingsController {
  let state = initialSettingsState();
  let started = false;
  let stopped = false;
  let diagnosticsSeq = 0;
  const listeners = new Set<() => void>();
  const unlisteners: Unsubscribe[] = [];

  function publish(next: SettingsState) {
    if (next === state) return;
    state = next;
    for (const listener of [...listeners]) listener();
  }

  function offerOf(
    current: SettingsState,
    diagnostics: ProviderDiagnostics,
  ): ProviderId | null {
    if (current.offerDismissed || current.offer !== null) return current.offer;
    for (const event of diagnostics.events) {
      if ("gpu_tier_offered" in event) return event.gpu_tier_offered.provider;
    }
    return null;
  }

  function accept(diagnostics: ProviderDiagnostics) {
    if (stopped) return;
    if (!diagnosticsSupported(diagnostics)) {
      // A newer schema is shown as a localized notice, never guessed at.
      publish({
        ...state,
        diagnostics,
        diagnosticsUnsupported: true,
        diagnosticsError: null,
      });
      return;
    }
    const merged = mergeProviderDiagnostics(state.diagnostics, diagnostics);
    publish({
      ...state,
      diagnostics: merged,
      diagnosticsUnsupported: false,
      diagnosticsError: null,
      offer: offerOf(state, merged),
    });
  }

  async function readDiagnostics() {
    const seq = ++diagnosticsSeq;
    try {
      const diagnostics = await api.getProviderDiagnostics();
      if (stopped || seq !== diagnosticsSeq) return;
      accept(diagnostics);
    } catch {
      if (stopped || seq !== diagnosticsSeq) return;
      publish({ ...state, diagnosticsError: "errors.settings.diagnostics" });
    }
  }

  /**
   * SPEC-0014-R104 (plan S6.2): **Model & device routing** must state what the
   * engine is doing now, so every action that can change it re-reads the
   * snapshot instead of leaving the one read at startup on screen. A failed
   * read states the error and keeps the last rows (`readDiagnostics`), so a
   * refresh never fails the action that caused it.
   */
  async function refreshRouting() {
    if (stopped) return;
    await readDiagnostics();
  }

  /**
   * One read after the other: the update of the OCR pack can begin and end at
   * once, and the older answer must not stay.
   */
  let capabilitiesRead: Promise<void> = Promise.resolve();
  function refreshCapabilities(): Promise<void> {
    capabilitiesRead = capabilitiesRead.then(readCapabilities);
    return capabilitiesRead;
  }

  async function readCapabilities() {
    try {
      const projection = await api.getCapabilitiesProjection();
      if (!stopped) {
        publish({
          ...state,
          capabilities: projection.capabilities,
          packs: projection.packs,
          ocrUpdate: projection.ocr_update ?? "none",
          packsError: null,
        });
      }
    } catch {
      // A failed read invents no pack (R46).
      if (!stopped) publish({ ...state, packsError: "errors.settings.packs" });
    }
  }

  async function readNotices() {
    try {
      const notices = await api.getNotices();
      if (!stopped) publish({ ...state, notices, noticesError: null });
    } catch {
      if (!stopped) {
        publish({ ...state, noticesError: "errors.settings.notices" });
      }
    }
  }

  async function readCodeIndexing() {
    try {
      const codeIndexing = await api.getCodeIndexing();
      if (!stopped) {
        publish({ ...state, codeIndexing, codeIndexingError: null });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          codeIndexing: false,
          codeIndexingError: "errors.settings.codeIndexing",
        });
      }
    }
  }

  async function readImageOcr() {
    try {
      const imageOcr = await api.getImageOcr();
      if (!stopped) {
        publish({ ...state, imageOcr, imageOcrError: null });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          imageOcr: false,
          imageOcrError: "errors.settings.imageOcr",
        });
      }
    }
  }

  async function readRerankingEnabled() {
    try {
      const rerankingEnabled = await api.getRerankingEnabled();
      if (!stopped) {
        publish({ ...state, rerankingEnabled, rerankingError: null });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          rerankingEnabled: false,
          rerankingError: "errors.settings.reranking",
        });
      }
    }
  }

  async function readSearchHistoryEnabled() {
    if (!api.searchHistoryEnabled) return;
    try {
      const enabled = await api.searchHistoryEnabled();
      if (!stopped) {
        setKnownHistoryEnabled(enabled);
        publish({
          ...state,
          searchHistoryEnabled: enabled,
          searchHistoryError: null,
        });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          searchHistoryEnabled: false,
          searchHistoryError: "settings.history.error",
        });
      }
    }
  }

  async function readDetailedLogging() {
    if (!api.getDetailedLogging) return;
    try {
      const detailedLogging = await api.getDetailedLogging();
      if (!stopped) publish({ ...state, detailedLogging });
    } catch {
      if (!stopped) publish({ ...state, detailedLogging: false });
    }
  }

  async function setDetailedLogging(enabled: boolean) {
    if (stopped || !api.setDetailedLogging) return;
    try {
      const detailedLogging = await api.setDetailedLogging(enabled);
      if (!stopped) publish({ ...state, detailedLogging, logsError: null });
    } catch {
      if (!stopped) publish({ ...state, logsError: "errors.settings.logs" });
    }
  }

  async function openLogsFolder() {
    if (stopped || !api.openLogsFolder) return;
    try {
      await api.openLogsFolder();
      if (!stopped) publish({ ...state, logsError: null });
    } catch {
      if (!stopped) publish({ ...state, logsError: "errors.settings.logs" });
    }
  }

  async function copyDiagnostics(write: (text: string) => Promise<void>) {
    if (stopped || !api.getDiagnosticsText) return;
    publish({ ...state, diagnosticsCopied: false });
    try {
      const text = await api.getDiagnosticsText();
      await write(text);
      if (!stopped) {
        publish({ ...state, diagnosticsCopied: true, logsError: null });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          diagnosticsCopied: false,
          logsError: "errors.settings.logs",
        });
      }
    }
  }

  async function readOcrEnabled() {
    if (!api.getOcrEnabled) return;
    try {
      const ocrEnabled = await api.getOcrEnabled();
      if (!stopped) {
        publish({ ...state, ocrEnabled, ocrError: null });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          ocrEnabled: true,
          ocrError: "errors.settings.ocr",
        });
      }
    }
  }

  async function readUseGpuForBackgroundIndexing() {
    if (!api.getUseGpuForBackgroundIndexing) return;
    try {
      const enabled = await api.getUseGpuForBackgroundIndexing();
      if (!stopped) {
        publish({
          ...state,
          useGpuForBackgroundIndexing: enabled,
          useGpuForBackgroundIndexingError: null,
        });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          useGpuForBackgroundIndexing: false,
          useGpuForBackgroundIndexingError: null,
        });
      }
    }
  }

  async function readGlobalShortcut() {
    if (!api.getGlobalShortcut) return;
    try {
      const globalShortcut = await api.getGlobalShortcut();
      if (!stopped) {
        publish({ ...state, globalShortcut, globalShortcutError: null });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          globalShortcutError: "settings.shortcut.error.failed",
        });
      }
    }
  }

  async function readAutostart() {
    if (!api.getAutostart) return;
    try {
      const autostart = await api.getAutostart();
      if (!stopped) {
        publish({ ...state, autostart, autostartError: null });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          autostartError: "settings.autostart.error.failed",
        });
      }
    }
  }

  async function setGlobalShortcut(shortcut: string | null): Promise<boolean> {
    if (stopped || !api.setGlobalShortcut || state.globalShortcutBusy) {
      return false;
    }
    publish({
      ...state,
      globalShortcutBusy: true,
      globalShortcutError: null,
    });
    try {
      const next = await api.setGlobalShortcut(shortcut);
      if (!stopped) {
        publish({
          ...state,
          globalShortcut: next,
          globalShortcutBusy: false,
          globalShortcutError: null,
        });
      }
      return true;
    } catch (error) {
      if (!stopped) {
        publish({
          ...state,
          globalShortcutBusy: false,
          globalShortcutError: shortcutErrorKey(error),
        });
      }
      return false;
    }
  }

  async function setAutostart(enabled: boolean): Promise<void> {
    if (stopped || !api.setAutostart || state.autostartBusy) return;
    publish({ ...state, autostartBusy: true, autostartError: null });
    try {
      const next = await api.setAutostart(enabled);
      if (!stopped) {
        publish({
          ...state,
          autostart: next,
          autostartBusy: false,
          autostartError: null,
        });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          autostartBusy: false,
          autostartError: "settings.autostart.error.failed",
        });
      }
    }
  }

  function start() {
    // Idempotent per mount, and the way back from `stop()` after a replay.
    if (started && !stopped) return;
    started = true;
    stopped = false;
    // Subscribe first, then read, so no event between the two is lost; the
    // merge drops an event the initial read already carried (§4.8.2).
    void api
      .onProviderDiagnostics(accept)
      .then((off) => {
        if (stopped) off();
        else unlisteners.push(off);
      })
      .catch(() => undefined);
    void api
      .onCapabilitiesChanged(() => {
        void refreshCapabilities();
      })
      .then((off) => {
        if (stopped) off();
        else unlisteners.push(off);
      })
      .catch(() => undefined);
    if (api.onPackProgress) {
      void api
        .onPackProgress((progress) => {
          if (stopped || state.packAction !== "install") return;
          if (!progress || typeof progress !== "object") return;
          const active = state.packActionKind;
          if (
            progress.operation !== undefined
              ? progress.operation !== active
              : !state.packs?.some(
                  (pack) =>
                    pack.kind === active && pack.id === progress.asset_id,
                )
          )
            return;
          const current = state.packProgress ?? { assets: [], failure: null };
          const next = updateProvisionView(current, progress);
          if (next !== current) publish({ ...state, packProgress: next });
        })
        .then((off) => {
          if (stopped) off();
          else unlisteners.push(off);
        })
        .catch(() => undefined);
    }
    void readDiagnostics();
    void refreshCapabilities();
    void readNotices();
    void readCodeIndexing();
    void readImageOcr();
    void readRerankingEnabled();
    void readOcrEnabled();
    void readDetailedLogging();
    void readSearchHistoryEnabled();
    void readUseGpuForBackgroundIndexing();
    void readGlobalShortcut();
    void readAutostart();
  }

  async function openDiagnostics() {
    // Every expansion re-reads the routing (R104, plan S6.2), so the section
    // never shows what startup happened to catch.
    await refreshRouting();
    // The snapshot is fetched only here, never on startup or per search
    // (R42, §4.8.2), and a second open reuses the value already read.
    if (stopped || state.snapshot !== null || state.snapshotLoading) return;
    publish({ ...state, snapshotLoading: true, snapshotError: null });
    try {
      const snapshot = await api.configSnapshot();
      if (stopped) return;
      publish({ ...state, snapshot, snapshotLoading: false });
    } catch {
      if (stopped) return;
      publish({
        ...state,
        snapshotLoading: false,
        snapshotError: "errors.settings.snapshot",
      });
    }
  }

  function dismissGpuOffer() {
    if (stopped || state.offerDismissed) return;
    const offer = state.offer;
    // Hide immediately so one session shows the offer once (R44), then persist
    // (R62). A failed write puts the offer back; nothing is downloaded.
    publish({ ...state, offer: null, offerDismissed: true, offerError: null });
    void api.dismissWebgpuPackOffer().catch(() => {
      if (stopped) return;
      publish({
        ...state,
        offer,
        offerDismissed: false,
        offerError: "errors.settings.gpuOffer",
      });
    });
  }

  function resetGpuOffer() {
    if (stopped) return;
    void api
      .resetWebgpuPackOffer()
      .then((stillDismissed) => {
        if (stopped) return;
        publish({
          ...state,
          offerDismissed: stillDismissed,
          offerError: null,
        });
      })
      .catch(() => {
        if (stopped) return;
        publish({ ...state, offerError: "errors.settings.gpuOffer" });
      });
  }

  async function setPolicy(policy: string) {
    if (stopped || !isPolicyName(policy)) return;
    try {
      await api.setProviderPolicy(policy);
      if (!stopped) publish({ ...state, policyError: null });
      await refreshRouting();
    } catch {
      if (!stopped) {
        publish({ ...state, policyError: "errors.settings.policy" });
      }
    }
  }

  /**
   * Saves one switch. The switch shows that it is saving from the click on;
   * the reply decides its value, so a failure leaves the confirmed one.
   */
  async function saveSwitch(
    name: SavedSwitch,
    save: () => Promise<boolean>,
    saved: (value: boolean) => Partial<SettingsState>,
    failed: Partial<SettingsState>,
  ): Promise<boolean> {
    if (stopped || state.savingSwitches.includes(name)) return false;
    publish({ ...state, savingSwitches: [...state.savingSwitches, name] });
    let ok = true;
    let outcome: Partial<SettingsState>;
    try {
      outcome = saved(await save());
    } catch {
      ok = false;
      outcome = failed;
    }
    publish({
      ...state,
      ...(stopped ? {} : outcome),
      savingSwitches: state.savingSwitches.filter((other) => other !== name),
    });
    return ok;
  }

  async function setCodeIndexing(enabled: boolean) {
    if (state.codeIndexing === null) return;
    await saveSwitch(
      "codeIndexing",
      () => api.setCodeIndexing(enabled),
      (codeIndexing) => ({ codeIndexing, codeIndexingError: null }),
      { codeIndexingError: "errors.settings.codeIndexing" },
    );
  }

  async function setImageOcr(enabled: boolean) {
    if (state.imageOcr === null) return;
    await saveSwitch(
      "imageOcr",
      () => api.setImageOcr(enabled),
      (imageOcr) => ({ imageOcr, imageOcrError: null }),
      { imageOcrError: "errors.settings.imageOcr" },
    );
  }

  async function setRerankingEnabled(enabled: boolean) {
    if (state.rerankingEnabled === null) return;
    const saved = await saveSwitch(
      "reranking",
      () => api.setRerankingEnabled(enabled),
      (rerankingEnabled) => ({ rerankingEnabled, rerankingError: null }),
      { rerankingError: "errors.settings.reranking" },
    );
    if (saved) await refreshRouting();
  }

  async function setOcrEnabled(enabled: boolean) {
    const save = api.setOcrEnabled;
    if (!save) return;
    const saved = await saveSwitch(
      "ocr",
      () => save(enabled),
      (ocrEnabled) => ({ ocrEnabled, ocrError: null }),
      { ocrError: "errors.settings.ocr" },
    );
    // With OCR off no update is due (R157).
    if (saved) await Promise.all([refreshRouting(), refreshCapabilities()]);
  }

  async function updateOcrPack() {
    if (stopped || state.ocrUpdateRequested) return;
    publish({ ...state, ocrUpdateRequested: true });
    try {
      await api.updateOcrPack();
    } catch {
      // R157: a failed update shows nothing; the state says that one waits.
    }
    await refreshCapabilities();
    if (!stopped) publish({ ...state, ocrUpdateRequested: false });
    await refreshRouting();
  }

  async function installWebgpuPack() {
    if (stopped || state.packAction !== null) return;
    publish({
      ...state,
      packAction: "install",
      packActionKind: "webgpu",
      packProgress: null,
      packError: null,
    });
    try {
      await api.installWebgpuPack();
      await refreshCapabilities();
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
          // The pack is usable at once (SPEC-0012-R39): no restart notice.
          packRestart: false,
        });
      }
      await refreshRouting();
    } catch {
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
          packError: "errors.settings.pack",
        });
      }
    }
  }

  async function removeWebgpuPack() {
    if (stopped || state.packAction !== null) return;
    publish({
      ...state,
      packAction: "remove",
      packActionKind: "webgpu",
      packProgress: null,
      packError: null,
    });
    try {
      await api.removeWebgpuPack();
      await refreshCapabilities();
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
          packRestart: true,
        });
      }
      await refreshRouting();
    } catch {
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
          packError: "errors.settings.pack",
        });
      }
    }
  }

  async function installRerankerPack() {
    if (stopped || state.packAction !== null || !api.installRerankerPack)
      return;
    publish({
      ...state,
      packAction: "install",
      packActionKind: "rerank",
      packProgress: null,
      packError: null,
    });
    try {
      await api.installRerankerPack();
      await refreshCapabilities();
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
        });
      }
      await refreshRouting();
    } catch {
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
          packError: "errors.settings.rerankPack",
        });
      }
    }
  }

  async function installAndEnableRerankerPack() {
    if (stopped || state.packAction !== null || !api.installRerankerPack)
      return;
    publish({
      ...state,
      packAction: "install",
      packActionKind: "rerank",
      packProgress: null,
      packError: null,
      rerankingError: null,
    });
    try {
      await api.installRerankerPack();
      await refreshCapabilities();
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
        });
        await setRerankingEnabled(true);
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
          packError: "errors.settings.rerankPack",
        });
      }
    }
  }

  async function removeRerankerPack() {
    if (stopped || state.packAction !== null || !api.removeRerankerPack) return;
    publish({
      ...state,
      packAction: "remove",
      packActionKind: "rerank",
      packProgress: null,
      packError: null,
    });
    try {
      await api.removeRerankerPack();
      await refreshCapabilities();
      if (!stopped) {
        publish({
          ...state,
          rerankingEnabled: false,
          packAction: null,
          packActionKind: null,
          packProgress: null,
        });
      }
      await refreshRouting();
    } catch {
      if (!stopped) {
        publish({
          ...state,
          packAction: null,
          packActionKind: null,
          packProgress: null,
          packError: "errors.settings.rerankPack",
        });
      }
    }
  }

  async function setUseGpuForBackgroundIndexing(enabled: boolean) {
    const save = api.setUseGpuForBackgroundIndexing;
    if (!save) return;
    const saved = await saveSwitch(
      "backgroundGpu",
      () => save(enabled),
      (useGpuForBackgroundIndexing) => ({
        useGpuForBackgroundIndexing,
        useGpuForBackgroundIndexingError: null,
      }),
      { useGpuForBackgroundIndexingError: "errors.settings.backgroundGpu" },
    );
    if (saved) await refreshRouting();
  }

  function requestDisableSearchHistory() {
    if (stopped || state.searchHistoryEnabled !== true) return;
    // R76: opening the turn-off dialog stops recording immediately without
    // calling the engine or deleting entries.
    setTurnOffDialogOpen(true);
    publish({
      ...state,
      searchHistoryDisableDialogOpen: true,
      searchHistoryError: null,
    });
  }

  function cancelDisableSearchHistory() {
    if (stopped || !state.searchHistoryDisableDialogOpen) return;
    // R76: cancelling leaves every entry in place and resumes recording.
    setTurnOffDialogOpen(false);
    publish({ ...state, searchHistoryDisableDialogOpen: false });
  }

  async function confirmDisableSearchHistory() {
    if (stopped || !api.setSearchHistoryEnabled || !api.searchHistoryEnabled) {
      return;
    }
    try {
      await api.setSearchHistoryEnabled(false);
      const enabled = await api.searchHistoryEnabled();
      setTurnOffDialogOpen(false);
      if (!stopped) {
        setKnownHistoryEnabled(enabled);
        publish({
          ...state,
          searchHistoryEnabled: enabled,
          searchHistoryDisableDialogOpen: false,
          searchHistoryError: null,
        });
      }
    } catch {
      setTurnOffDialogOpen(false);
      if (!stopped) {
        publish({
          ...state,
          searchHistoryDisableDialogOpen: false,
          searchHistoryError: "settings.history.error",
        });
      }
    }
  }

  async function enableSearchHistory() {
    if (stopped || !api.setSearchHistoryEnabled || !api.searchHistoryEnabled) {
      return;
    }
    try {
      await api.setSearchHistoryEnabled(true);
      const enabled = await api.searchHistoryEnabled();
      if (!stopped) {
        setKnownHistoryEnabled(enabled);
        publish({
          ...state,
          searchHistoryEnabled: enabled,
          searchHistoryError: null,
        });
      }
    } catch {
      if (!stopped) {
        publish({
          ...state,
          searchHistoryError: "settings.history.error",
        });
      }
    }
  }

  async function runProviderBenchmark() {
    if (stopped || state.benchmarkRunning || !api.benchmarkProviders) return;
    publish({
      ...state,
      benchmarkRunning: true,
      benchmarkError: null,
    });
    try {
      const report = await api.benchmarkProviders();
      if (!stopped) {
        const updatedDiagnostics =
          state.diagnostics !== null &&
          report.routing !== undefined &&
          report.routing.length > 0
            ? {
                ...state.diagnostics,
                routing: report.routing,
              }
            : state.diagnostics;
        publish({
          ...state,
          benchmarkRunning: false,
          benchmarkReport: report,
          benchmarkError: null,
          diagnostics: updatedDiagnostics,
        });
        await readDiagnostics();
      }
    } catch (error) {
      if (!stopped) {
        const benchmarkError =
          error === "model_unavailable"
            ? "settings.benchmark.errorModel"
            : error === "webgpu_unavailable"
              ? "settings.benchmark.errorWebGpu"
              : error === "runtime_unavailable"
                ? "settings.benchmark.errorRuntime"
                : "settings.benchmark.error";
        publish({
          ...state,
          benchmarkRunning: false,
          benchmarkError,
        });
      }
    }
  }

  async function discardCalibration() {
    if (stopped) return;
    await api.discardCalibration?.();
    if (stopped) return;
    publish({
      ...state,
      benchmarkReport: null,
      benchmarkError: null,
    });
    await readDiagnostics();
  }

  async function openExternalLink(link: ExternalLinkId) {
    if (stopped || !api.openExternalLink) return;
    if (state.externalLinkError !== null) {
      publish({ ...state, externalLinkError: null });
    }
    try {
      await api.openExternalLink(link);
    } catch {
      if (!stopped) {
        publish({ ...state, externalLinkError: "errors.settings.openLink" });
      }
    }
  }

  function stop() {
    if (stopped) return;
    stopped = true;
    if (state.searchHistoryDisableDialogOpen) {
      setTurnOffDialogOpen(false);
    }
    for (const off of unlisteners.splice(0)) off();
  }

  return {
    getState: () => state,
    async gpuDevicePreferences() {
      const value = await api.getGpuDevicePreferences?.();
      if (
        value &&
        (value.choices.length || value.unavailable || value.restart_required)
      ) {
        return value;
      }
      return null;
    },
    setGpuDevicePreference: (token) =>
      api.setGpuDevicePreference?.(token) ?? Promise.resolve(),
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    start,
    acceptDiagnostics: accept,
    openDiagnostics,
    refreshRouting,
    refreshCapabilities,
    dismissGpuOffer,
    resetGpuOffer,
    setPolicy,
    setCodeIndexing,
    setImageOcr,
    setRerankingEnabled,
    setOcrEnabled,
    setDetailedLogging,
    setGlobalShortcut,
    setAutostart,
    openLogsFolder,
    openExternalLink,
    copyDiagnostics,
    requestDisableSearchHistory,
    cancelDisableSearchHistory,
    confirmDisableSearchHistory,
    enableSearchHistory,
    installWebgpuPack,
    removeWebgpuPack,
    installRerankerPack,
    installAndEnableRerankerPack,
    removeRerankerPack,
    updateOcrPack,
    setUseGpuForBackgroundIndexing,
    runProviderBenchmark,
    discardCalibration,
    stop,
  };
}
