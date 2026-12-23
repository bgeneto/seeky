// The Folders screen's view model (SPEC-0014 §4.9, R31-R36). It joins the
// engine's roots, coverage, status, health, and capabilities into render data
// only: no coverage is aggregated, no count is derived, and no capability gates
// a control. The component renders this model; it does not compute.
import type {
  GovernorStatus,
  IndexStatus,
  ProvisionCapabilities,
  RepairOutcome,
  RootCoverage,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";
import { basename, cleanPath } from "../lib/paths.ts";
import {
  firstRunView,
  type FirstRunState,
  type FirstRunView,
} from "../provisioning/first-run.ts";
import {
  capabilityStatement,
  searchAvailability,
  type CapabilityStatement,
  type ProvisionView,
  type SearchAvailability,
} from "../provisioning/status.ts";
import type { IndexHealth, IndexProgress, Root } from "../types.ts";
import {
  coverageView,
  governorView,
  healthView,
  isReindexPending,
  progressView,
  type CoverageView,
  type GovernorView,
  type HealthView,
  type ProgressView,
} from "./status.ts";

export type FolderRowView = {
  id: string;
  /** The last path segment, for the heading. */
  name: string;
  /** The engine path with a Windows verbatim prefix cleaned for display. */
  path: string;
  /** The engine's exact document count. */
  documents: number;
  watching: boolean;
  watchStateKey: MessageKey;
  watchActionKey: MessageKey;
  indexActionKey: MessageKey;
  /** A reindex for this root is in flight. */
  reindexing: boolean;
  /** `remove_root` for this root is in flight. */
  removing: boolean;
  coverage: CoverageView;
};

export type FoldersView = {
  rows: FolderRowView[];
  /** The engine has not reported its folders yet. */
  loading: boolean;
  /** The engine reported that there are no folders. */
  empty: boolean;
  governor: GovernorView;
  health: HealthView;
  capabilities: CapabilityStatement;
  search: SearchAvailability;
  provisioning: ProvisionView;
  /** The first-run plan panel, or null when this build cannot plan. */
  firstRun: FirstRunView | null;
  /** True while `repair_assets` is in flight (SPEC-0014-R61). */
  repairing: boolean;
  /** Latest per-asset repair outcome (SPEC-0014-R61). */
  repairOutcome: RepairOutcome | null;
  progress: ProgressView | null;
  reindexAllPending: boolean;
};

export type FoldersViewInput = {
  roots: readonly Root[];
  /** False until `list_roots` has answered. */
  rootsLoaded?: boolean;
  coverage: readonly RootCoverage[];
  /** The `get_index_status` status, or null before the first read. */
  index: IndexStatus | null;
  /** A newer engine-reported governor (reply or `ModeChanged`), when present. */
  governor?: GovernorStatus | null;
  health: IndexHealth | null;
  capabilities: ProvisionCapabilities;
  provisioning: ProvisionView;
  /** The first-run state the controller holds (SPEC-0013 §5.1). */
  firstRun?: FirstRunState | null;
  repairing?: boolean;
  repairOutcome?: RepairOutcome | null;
  pendingScope: string | null;
  /** Root ids currently being removed from the index. */
  removingRootIds?: readonly string[];
  progress?: IndexProgress | null;
};

/** Builds the Folders render model from engine values (SPEC-0014-R31-R36). */
export function foldersView(input: FoldersViewInput): FoldersView {
  const coverageByRoot = new Map<string, RootCoverage>();
  for (const entry of input.coverage) {
    if (entry && typeof entry.root_id === "string") {
      coverageByRoot.set(entry.root_id, entry);
    }
  }

  const rootsLoaded = input.rootsLoaded ?? true;
  const removingSet = new Set(input.removingRootIds ?? []);

  const rows = input.roots.map((root): FolderRowView => {
    const path = cleanPath(root.path);
    return {
      id: root.id,
      name: basename(path),
      path,
      documents: root.documents,
      watching: root.watch_enabled,
      watchStateKey: root.watch_enabled
        ? "common.state.watching"
        : "common.state.paused",
      watchActionKey: root.watch_enabled
        ? "folders.root.action.pauseWatching"
        : "folders.root.action.resumeWatching",
      indexActionKey: isReindexPending(input.pendingScope, root.id)
        ? "folders.root.action.indexing"
        : root.documents > 0
          ? "folders.root.action.reindex"
          : "folders.root.action.index",
      reindexing: isReindexPending(input.pendingScope, root.id),
      removing: removingSet.has(root.id),
      coverage: coverageView(
        coverageByRoot.get(root.id) ?? null,
        root.documents,
      ),
    };
  });

  return {
    rows,
    loading: rows.length === 0 && !rootsLoaded,
    empty: rows.length === 0 && rootsLoaded,
    governor: governorView(input.index, input.governor),
    health: healthView(input.health, input.index?.coverage),
    capabilities: capabilityStatement(input.capabilities),
    search: searchAvailability(input.capabilities),
    provisioning: input.provisioning,
    firstRun: firstRunView(input.firstRun),
    repairing: input.repairing ?? false,
    repairOutcome: input.repairOutcome ?? null,
    progress: progressView(input.progress),
    reindexAllPending: isReindexPending(input.pendingScope, "all"),
  };
}
