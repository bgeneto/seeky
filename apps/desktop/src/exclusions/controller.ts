// The excluded subfolders and patterns (SPEC-0014 R128, R129; ADR-0101). Local
// Files and Settings share this controller: the engine owns the lists, and this
// only asks, shows what a change would remove, and saves it when confirmed.
import type { ExclusionsApi, Unsubscribe } from "../api/desktop.ts";
import type {
  ExclusionChange,
  ExclusionPreview,
  Exclusions,
  FolderExclusions,
  RefusedExclusion,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";

/** Where a change comes from: a folder id, or the patterns of all folders. */
export type ExclusionScope = string;

export const PATTERNS_SCOPE: ExclusionScope = "patterns";

export function scopeOf(change: ExclusionChange): ExclusionScope {
  return change.kind === "patterns" ? PATTERNS_SCOPE : change.root_id;
}

/** What the last action of one scope left to show. */
export type ExclusionOutcome = {
  scope: ExclusionScope;
  refused: readonly RefusedExclusion[];
  error: MessageKey | null;
  saved: boolean;
};

export type ExclusionsState = {
  /** Null until the engine has answered. */
  exclusions: Exclusions | null;
  loadError: MessageKey | null;
  /** A preview or a save runs. */
  busy: boolean;
  /** A change that removes files and waits for the user. */
  pending: { change: ExclusionChange; preview: ExclusionPreview } | null;
  outcome: ExclusionOutcome | null;
  /**
   * Patterns typed and not saved yet, one per line; null shows the saved list.
   * Kept here so that leaving the page does not lose them.
   */
  patternsDraft: string | null;
};

export interface ExclusionsController {
  getState(): ExclusionsState;
  subscribe(listener: () => void): Unsubscribe;
  load(): Promise<void>;
  /** Keep what the user typed; nothing is saved. */
  editPatterns(draft: string): void;
  /**
   * Save `change`, or stop at `pending` when files would leave the index. True
   * when it is saved.
   */
  propose(change: ExclusionChange): Promise<boolean>;
  confirm(): Promise<boolean>;
  /**
   * Drop the waiting change and what the last action left to show. The draft
   * stays.
   */
  cancel(): void;
}

export const REFUSAL_KEYS: Record<RefusedExclusion["reason"], MessageKey> = {
  no_letter_or_digit: "folders.exclusions.refused.noLetterOrDigit",
  parent_folder: "folders.exclusions.refused.parentFolder",
  absolute: "folders.exclusions.refused.absolute",
  too_long: "folders.exclusions.refused.tooLong",
  too_many: "folders.exclusions.refused.tooMany",
  outside_folder: "folders.exclusions.refused.outsideFolder",
  folder_itself: "folders.exclusions.refused.folderItself",
};

/** The list of one folder; null while the engine has not reported it. */
export function folderExclusions(
  state: ExclusionsState,
  rootId: string,
): FolderExclusions | null {
  return (
    state.exclusions?.folders.find((folder) => folder.root_id === rootId) ??
    null
  );
}

export function createExclusionsController(
  api: ExclusionsApi,
  onSaved: () => void = () => undefined,
): ExclusionsController {
  let state: ExclusionsState = {
    exclusions: null,
    loadError: null,
    busy: false,
    pending: null,
    outcome: null,
    patternsDraft: null,
  };
  // An answer to a read that began before a save is older than the save's own.
  let revision = 0;
  const listeners = new Set<() => void>();

  function publish(next: Partial<ExclusionsState>): void {
    state = { ...state, ...next };
    for (const listener of [...listeners]) listener();
  }

  function outcome(
    change: ExclusionChange,
    result: Partial<ExclusionOutcome>,
  ): ExclusionOutcome {
    return {
      scope: scopeOf(change),
      refused: [],
      error: null,
      saved: false,
      ...result,
    };
  }

  async function save(change: ExclusionChange): Promise<boolean> {
    publish({ busy: true, pending: null });
    try {
      const { refused, exclusions } = await api.setExclusions(change);
      revision += 1;
      const saved = refused.length === 0;
      publish({
        busy: false,
        exclusions,
        loadError: null,
        outcome: outcome(change, { refused, saved }),
        // Once saved, the field shows the list as the engine keeps it.
        ...(saved && change.kind === "patterns" && { patternsDraft: null }),
      });
      if (saved) onSaved();
      return saved;
    } catch {
      publish({
        busy: false,
        outcome: outcome(change, { error: "errors.exclusions.save" }),
      });
      return false;
    }
  }

  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    async load() {
      const asked = ++revision;
      try {
        const exclusions = await api.getExclusions();
        if (asked === revision) publish({ exclusions, loadError: null });
      } catch {
        if (asked === revision) {
          publish({ loadError: "errors.exclusions.load" });
        }
      }
    },
    editPatterns(draft) {
      publish({ patternsDraft: draft });
    },
    async propose(change) {
      if (state.busy) return false;
      publish({ busy: true, pending: null, outcome: null });
      let preview: ExclusionPreview;
      try {
        preview = await api.previewExclusions(change);
      } catch {
        publish({
          busy: false,
          outcome: outcome(change, { error: "errors.exclusions.save" }),
        });
        return false;
      }
      if (preview.refused.length > 0) {
        publish({
          busy: false,
          outcome: outcome(change, { refused: preview.refused }),
        });
        return false;
      }
      if (preview.files > 0) {
        publish({ busy: false, pending: { change, preview } });
        return false;
      }
      return save(change);
    },
    async confirm() {
      if (state.busy || state.pending === null) return false;
      return save(state.pending.change);
    },
    cancel() {
      if (state.pending !== null || state.outcome !== null) {
        publish({ pending: null, outcome: null });
      }
    },
  };
}
