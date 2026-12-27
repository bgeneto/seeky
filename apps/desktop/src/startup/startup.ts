// ADR-0095: the startup gate's state machine.
//
// The gate starts once, while the shell opens the engine off the main thread.
// `ready` and `failed` are terminal for a reply of `await_engine_ready`: a late
// resolution (for example a StrictMode effect replay) can never move the gate
// backwards. Only a confirmed rebuild of a damaged index starts it again
// (ADR-0123).
import type { MessageKey } from "../i18n/messages.ts";
import { cleanPath } from "../lib/paths.ts";

export type StartupPhase = "starting" | "ready" | "failed";

export type StartupEvent = "ready" | "failed";

export function nextStartupPhase(
  current: StartupPhase,
  event: StartupEvent,
): StartupPhase {
  return current === "starting" ? event : current;
}

/** The dialog lists this many folders and counts the rest (SPEC-0014-R150). */
const LISTED_FOLDERS = 10;

/** The codes of `rebuild_damaged_index` that the surface answers. */
export type RebuildRefusal =
  "index-in-use" | "disk-full" | "folders-unreadable" | "rebuild-failed";

export interface StartupState {
  phase: StartupPhase;
  /**
   * Set when the open failed on damage, the one failure with an action.
   * `folders` are those a rebuild keeps, `null` when they cannot be read.
   */
  damage: { folders: string[] | null } | null;
  confirming: boolean;
  rebuilding: boolean;
  /** Why the last rebuild did not happen. */
  refusal: RebuildRefusal | null;
}

export type StartupAction =
  | { type: "opened" }
  | { type: "open-failed"; error: unknown }
  | { type: "rebuild-asked" }
  | { type: "rebuild-cancelled" }
  | { type: "rebuild-started" }
  | { type: "rebuild-refused"; error: unknown };

export const INITIAL_STARTUP: StartupState = {
  phase: "starting",
  damage: null,
  confirming: false,
  rebuilding: false,
  refusal: null,
};

/** Reads the reason of `await_engine_ready`; an unknown shape is no damage. */
function damageOf(error: unknown): StartupState["damage"] {
  if (typeof error !== "object" || error === null) return null;
  const { code, folders } = error as { code?: unknown; folders?: unknown };
  if (code !== "index-damaged") return null;
  if (folders === null) return { folders: null };
  if (!Array.isArray(folders)) return null;
  return folders.every((folder) => typeof folder === "string")
    ? { folders }
    : null;
}

/** `rebuild-refused` only answers a second call, which shows nowhere. */
function refusalOf(error: unknown): RebuildRefusal | null {
  switch (error) {
    case "index-in-use":
    case "disk-full":
    case "folders-unreadable":
      return error;
    case "rebuild-refused":
      return null;
    default:
      return "rebuild-failed";
  }
}

export function nextStartup(
  state: StartupState,
  action: StartupAction,
): StartupState {
  switch (action.type) {
    case "opened":
    case "open-failed": {
      const phase = nextStartupPhase(
        state.phase,
        action.type === "opened" ? "ready" : "failed",
      );
      if (phase === state.phase) return state;
      const damage =
        action.type === "open-failed" ? damageOf(action.error) : null;
      // R150: after this code the dialog opens again, in its second form.
      const again = damage !== null && state.refusal === "folders-unreadable";
      return {
        ...state,
        phase,
        damage: again ? { folders: null } : damage,
        confirming: again,
        rebuilding: false,
      };
    }
    case "rebuild-asked":
      return state.damage === null ? state : { ...state, confirming: true };
    case "rebuild-cancelled":
      return { ...state, confirming: false };
    case "rebuild-started":
      // The shell's gate goes back to starting, and so does this one.
      return { ...INITIAL_STARTUP, rebuilding: true };
    case "rebuild-refused":
      return { ...state, refusal: refusalOf(action.error) };
  }
}

const REFUSAL_KEYS: Record<RebuildRefusal, MessageKey | null> = {
  "index-in-use": "startup.rebuild.indexInUse",
  "disk-full": "startup.rebuild.diskFull",
  // The dialog of the second form says it.
  "folders-unreadable": null,
  "rebuild-failed": "startup.rebuild.failed",
};

export function refusalKey(state: StartupState): MessageKey | null {
  return state.refusal === null ? null : REFUSAL_KEYS[state.refusal];
}

export interface RebuildDialogView {
  bodyKey: MessageKey;
  folders: string[];
  /** The folders that the list does not name. */
  more: number;
  /** Only the form that says the folders are lost agrees to lose them. */
  withoutFolders: boolean;
}

export function rebuildDialogView(
  state: StartupState,
): RebuildDialogView | null {
  if (!state.confirming || state.damage === null) return null;
  const { folders } = state.damage;
  if (folders === null) {
    return {
      bodyKey: "startup.rebuild.bodyUnreadable",
      folders: [],
      more: 0,
      withoutFolders: true,
    };
  }
  return {
    bodyKey: "startup.rebuild.bodyKept",
    folders: folders.slice(0, LISTED_FOLDERS).map(cleanPath),
    more: Math.max(0, folders.length - LISTED_FOLDERS),
    withoutFolders: false,
  };
}
