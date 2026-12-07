// Localized replacements for raw IPC errors and untyped engine strings
// (SPEC-0014 §4.6, §4.7, R8). Raw error text is diagnostic data, never UI.
import type { MessageKey } from "./messages.ts";

export const OPERATION_ERROR_KEYS = {
  refresh: "errors.status.refresh",
  search: "errors.search.failed",
  addFolder: "errors.folders.add",
  removeFolder: "errors.folders.remove",
  watch: "errors.folders.watch",
  startIndex: "errors.indexing.start",
  cancelIndex: "errors.indexing.cancel",
  probeBackend: "errors.settings.probeBackend",
  loadPreview: "errors.preview.load",
  openFile: "errors.preview.open",
  copyFile: "errors.preview.copyFile",
  copyText: "errors.preview.copyText",
} as const satisfies Record<string, MessageKey>;

export type Operation = keyof typeof OPERATION_ERROR_KEYS;

/** The shell's stable `add_root`/`start_index` code for a refused network
 * (UNC or device) folder (ADR-0052). */
export const NETWORK_ROOT_ERROR = "network-root-refused";

/** A rejected `add_root` gets its own message when the engine refused a
 * network folder, and the generic add-folder message otherwise. */
export function addFolderErrorKey(error: unknown): MessageKey {
  return String(error) === NETWORK_ROOT_ERROR
    ? "errors.folders.networkRoot"
    : OPERATION_ERROR_KEYS.addFolder;
}

export function operationErrorKey(operation: string): MessageKey {
  return Object.hasOwn(OPERATION_ERROR_KEYS, operation)
    ? OPERATION_ERROR_KEYS[operation as Operation]
    : "common.error.generic";
}

const PHASE_KEYS: Record<string, MessageKey> = {
  scan: "indexing.progress.scanning",
  extract: "indexing.progress.extracting",
  done: "common.state.applyingChanges",
};

/** Known progress phases get a localized label; anything else is generic. */
export function progressPhaseKey(phase: string | null | undefined): MessageKey {
  return phase && Object.hasOwn(PHASE_KEYS, phase)
    ? PHASE_KEYS[phase]
    : "common.state.working";
}
