// The settings controller: intents -> `DesktopApi` calls + a small pure state
// (SPEC-0014 R42-R44, §4.8.2, §4.9). It owns the provider-diagnostics
// subscription, the initial `get_provider_diagnostics` read, the capability
// list the optional packs render, the on-demand `config_snapshot` read, and
// the one GPU-tier offer of this app session. The view only dispatches
// intents and renders this state.
import type { SettingsApi, Unsubscribe } from "../api/desktop.ts";
import type { MessageKey } from "../i18n/messages.ts";
import type {
  ConfigSnapshotView,
  ProviderDiagnostics,
  ProviderId,
  ProvisionCapabilities,
} from "../api/types.ts";
import {
  diagnosticsSupported,
  mergeProviderDiagnostics,
} from "./diagnostics.ts";

/** Everything the settings view renders (R42-R44, R46). */
export type SettingsState = {
  /** The retained provider event stream; `null` before the first read. */
  diagnostics: ProviderDiagnostics | null;
  /** A localized fallback when the initial read failed (v1 R8). */
  diagnosticsError: MessageKey | null;
  /** A schema newer than this build: show the notice, no detail (§4.8.2). */
  diagnosticsUnsupported: boolean;
  /** The optional-pack source; `null` until the first read (R46). */
  capabilities: ProvisionCapabilities | null;
  /** The schema-2 snapshot, read only when the disclosure opens (R42). */
  snapshot: ConfigSnapshotView | null;
  snapshotLoading: boolean;
  snapshotError: MessageKey | null;
  /** The one GPU-tier offer of this app session, if the engine sent one. */
  offer: ProviderId | null;
  offerDismissed: boolean;
};

export interface SettingsController {
  getState(): SettingsState;
  subscribe(listener: () => void): Unsubscribe;
  /** Idempotent: initial provider read + both push channels. */
  start(): void;
  /** Applies one envelope from the `provider-diagnostics` channel. */
  acceptDiagnostics(diagnostics: ProviderDiagnostics): void;
  /** Reads `config_snapshot` the first time the disclosure opens (R42). */
  openDiagnostics(): Promise<void>;
  /** Re-reads the capability list after `capabilities-changed`. */
  refreshCapabilities(): Promise<void>;
  /** Dismisses the one offer for this app session; nothing is stored (R44). */
  dismissGpuOffer(): void;
  dispose(): void;
}

export function initialSettingsState(): SettingsState {
  return {
    diagnostics: null,
    diagnosticsError: null,
    diagnosticsUnsupported: false,
    capabilities: null,
    snapshot: null,
    snapshotLoading: false,
    snapshotError: null,
    offer: null,
    offerDismissed: false,
  };
}

/** Builds the controller over the typed client; tests pass the fake. */
export function createSettingsController(api: SettingsApi): SettingsController {
  let state = initialSettingsState();
  let started = false;
  let disposed = false;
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
    if (disposed) return;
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
    try {
      const diagnostics = await api.getProviderDiagnostics();
      if (disposed) return;
      accept(diagnostics);
    } catch {
      if (disposed) return;
      publish({ ...state, diagnosticsError: "errors.settings.diagnostics" });
    }
  }

  async function refreshCapabilities() {
    try {
      const capabilities = await api.getCapabilities();
      if (!disposed) {
        publish({
          ...state,
          capabilities: Array.isArray(capabilities) ? capabilities : [],
        });
      }
    } catch {
      // The command may not exist yet (WP-4.3): the packs section is simply
      // not claimed, and no pack is invented (R46).
    }
  }

  function start() {
    if (started || disposed) return;
    started = true;
    // Subscribe first, then read, so no event between the two is lost; the
    // merge drops an event the initial read already carried (§4.8.2).
    void api
      .onProviderDiagnostics(accept)
      .then((off) => {
        if (disposed) off();
        else unlisteners.push(off);
      })
      .catch(() => undefined);
    void api
      .onCapabilitiesChanged(() => {
        void refreshCapabilities();
      })
      .then((off) => {
        if (disposed) off();
        else unlisteners.push(off);
      })
      .catch(() => undefined);
    void readDiagnostics();
    void refreshCapabilities();
  }

  async function openDiagnostics() {
    // The snapshot is fetched only here, never on startup or per search
    // (R42, §4.8.2), and a second open reuses the value already read.
    if (disposed || state.snapshot !== null || state.snapshotLoading) return;
    publish({ ...state, snapshotLoading: true, snapshotError: null });
    try {
      const snapshot = await api.configSnapshot();
      if (disposed) return;
      publish({ ...state, snapshot, snapshotLoading: false });
    } catch {
      if (disposed) return;
      publish({
        ...state,
        snapshotLoading: false,
        snapshotError: "errors.settings.snapshot",
      });
    }
  }

  function dismissGpuOffer() {
    if (disposed) return;
    publish({ ...state, offer: null, offerDismissed: true });
  }

  function dispose() {
    disposed = true;
    for (const off of unlisteners.splice(0)) off();
  }

  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    start,
    acceptDiagnostics: accept,
    openDiagnostics,
    refreshCapabilities,
    dismissGpuOffer,
    dispose,
  };
}
