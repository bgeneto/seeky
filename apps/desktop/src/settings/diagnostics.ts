// Provider diagnostics and the schema-2 configuration snapshot as pure view
// models (SPEC-0014 §4.9, R42, R43, R48). Nothing here calls IPC, formats a
// locale string, reads a clock, or derives a value the engine did not send:
// the component renders these rows and the `I18n` helpers format them.
//
// The provider snapshot carries events only (SPEC-0012 §4.3). A row's state is
// therefore stated only where an event states it: a refusal reason, a
// measurement, a measurement-backed choice, or a detection offer. A provider
// with no event is not invented.
import type { MessageKey } from "../i18n/messages.ts";
import {
  SUPPORTED_PROVIDER_DIAGNOSTICS_SCHEMAS,
  type ComponentRole,
  type ComponentRoutingEntry,
  type ComponentStatus,
  type ConfigSnapshotView,
  type GpuInfo,
  type JobErrorKind,
  type ProviderDiagnostics,
  type ProviderEvent,
  type ProviderId,
  type ProviderRefusal,
  type ProviderState,
  type Workload,
  type WorkloadMeasurement,
} from "../api/types.ts";
import type { HealthView } from "../indexing/status.ts";
import type { PartialReason } from "../types.ts";

/** The engine's retained-event bound (SPEC-0012 §4.3, 256 events). */
export const RETAINED_PROVIDER_EVENTS = 256;

/** The provider states of SPEC-0012 §4.2, in roll-up order. */
export const PROVIDER_STATES: readonly ProviderState[] = [
  "detected",
  "provisioned",
  "loaded",
  "parity_checked",
  "measured",
  "eligible",
];

/** Every refusal reason of SPEC-0012 §5.9. A closed list, one key each. */
export const PROVIDER_REFUSALS: readonly ProviderRefusal[] = [
  "not_provisioned",
  "not_present",
  "driver_unsupported",
  "parity_failed",
  "budget_exceeded",
  "not_faster_than_cpu",
  "power_policy",
  "load_failed",
  "licence_refused",
  "not_measured",
  "workload_split",
];

/** The stable identifier of a provider; never translated (R48). */
export function providerLabel(provider: ProviderId): string {
  return `${provider.kind}/${provider.supplier}/${provider.device_index}`;
}

/** The localized label of a provider state (R43; one key per enum value). */
export function providerStateKey(state: ProviderState): MessageKey {
  if (typeof state === "object") return refusalKey(state.refused);
  switch (state) {
    case "detected":
      return "settings.provider.state.detected";
    case "provisioned":
      return "settings.provider.state.provisioned";
    case "loaded":
      return "settings.provider.state.loaded";
    case "parity_checked":
      return "settings.provider.state.parityChecked";
    case "measured":
      return "settings.provider.state.measured";
    case "eligible":
      return "settings.provider.state.eligible";
  }
}

/** A refusal is an explanation, not an error state (SPEC-0014 §5.11). */
export function refusalKey(reason: ProviderRefusal): MessageKey {
  switch (reason) {
    case "not_provisioned":
      return "settings.provider.refusal.notProvisioned";
    case "not_present":
      return "settings.provider.refusal.notPresent";
    case "driver_unsupported":
      return "settings.provider.refusal.driverUnsupported";
    case "parity_failed":
      return "settings.provider.refusal.parityFailed";
    case "budget_exceeded":
      return "settings.provider.refusal.budgetExceeded";
    case "not_faster_than_cpu":
      return "settings.provider.refusal.notFasterThanCpu";
    case "power_policy":
      return "settings.provider.refusal.powerPolicy";
    case "load_failed":
      return "settings.provider.refusal.loadFailed";
    case "licence_refused":
      return "settings.provider.refusal.licenceRefused";
    case "not_measured":
      return "settings.provider.refusal.notMeasured";
    case "workload_split":
      return "settings.provider.refusal.workloadSplit";
  }
}

/** The localized workload label (§4.10 table). */
export function workloadKey(workload: Workload): MessageKey {
  return workload === "query"
    ? "settings.provider.workload.query"
    : "settings.provider.workload.indexing";
}

/**
 * One line of a provider card's refusal list (R100): the latest refusal of
 * one scope. An unscoped refusal (schema 1, or not tied to a component) has
 * `scope` and `workload` `null` and reads as the reason alone.
 */
export type RefusalLine = {
  /** `model_id · component`; engine identifiers, never translated (R48). */
  scope: string | null;
  workload: MessageKey | null;
  reason: MessageKey;
};

/** One provider the engine has reported something about. */
export type ProviderRow = {
  /** `kind/supplier/device`; engine data, never translated (R48). */
  id: string;
  provider: ProviderId;
  /**
   * The pill: "In use" while the provider is the latest choice for some
   * model and workload (R95), else its refusal, else the most specific
   * listed or measured state (R43).
   */
  state: MessageKey;
  /** The refusal shown as the pill, when the provider is not in use (R43). */
  refusal: MessageKey | null;
  /** Whether the provider is the latest choice for some tuple (R95). */
  inUse: boolean;
  /** The latest refusal per scope, in first-refused order (R100). */
  refusals: RefusalLine[];
  /** Workloads of the latest choices that name this provider (R95). */
  chosenFor: Workload[];
  driver: string | null;
  /**
   * EP library size from `providers[]`, or `null` when the row comes only from
   * an event (the event has no library size). `0` is the engine's "absent".
   */
  libraryBytes: number | null;
};

/** One latest choice: a model and component, a workload, a provider (R95). */
export type ChosenEntry = {
  /** `model_id · component`; engine identifiers, never translated (R48). */
  model: string;
  workload: Workload;
  provider: string;
};

/** One provider's latest record for a model, variant, and workload (R93). */
export type SpeedCell = {
  provider: string;
  /** `null` on an indexing record. */
  latency: { p50_us: number; p95_us: number } | null;
  /** `null` on a query record. */
  throughput: number | null;
  /** Microjoules per item exactly as measured, or `null` (R96). */
  energy: number | null;
};

/** One workload of one model: a cell per provider column, `null` if none (R94). */
export type SpeedLine = {
  workload: Workload;
  label: MessageKey;
  cells: (SpeedCell | null)[];
};

/** The records of one (`model_revision`, `variant_id`) (R93). */
export type SpeedGroup = {
  /** `model_id · variant_id`, or `revision · variant_id` (R93, R48). */
  model: string;
  lines: SpeedLine[];
};

/** One row of the "Model & device routing" table (SPEC-0014-R104). */
export type RoutingRow = {
  role: ComponentRole;
  roleKey: MessageKey;
  status: ComponentStatus;
  statusKey: MessageKey;
  model: string | null;
  targetKind: "cpu" | "gpu" | "other" | "none";
  targetLabel: string | null;
  providerId: string | null;
};

/** One row of the "Detected GPUs" list (SPEC-0014-R104). */
export type DetectedGpuRow = {
  deviceIndex: number;
  name: string;
  vendor: string;
  classKey: MessageKey;
  selectedForWebGpu: boolean;
};

export type DiagnosticsView = {
  rows: ProviderRow[];
  /** The latest choice per model, component, and workload (R95). */
  chosen: ChosenEntry[];
  /** Complete per-role component routing (SPEC-0014-R104). */
  routing: RoutingRow[];
  /** Indexing on efficient cores as a fraction of 1 (SPEC-0007-R78). */
  efficientCoreShare: number | null;
  /** Detected physical GPUs ordered by preference (SPEC-0014-R104). */
  gpus: DetectedGpuRow[];
  /** The one GPU-tier offer this event stream carries, if any (R44). */
  offer: ProviderId | null;
  /** Column order of the speed tables: providers with a record (R94). */
  speedProviders: string[];
  speed: SpeedGroup[];
  /** Whether any shown record carries an energy sample (R96). */
  energyMeasured: boolean;
};

/** Human-readable GPU adapter label from engine `GpuInfo`; never invented. */
export function formatGpuLabel(gpu: GpuInfo): string {
  const name = gpu.device_name?.trim();
  if (name && name.length > 0) return name;
  return `${gpu.vendor.toUpperCase()} GPU`;
}

/** Localized role label for a `ComponentRole` (SPEC-0014-R104). */
export function componentRoleKey(role: ComponentRole): MessageKey {
  switch (role) {
    case "query_embedding":
      return "settings.diagnostics.role.queryEmbedding";
    case "indexing_embedding":
      return "settings.diagnostics.role.indexingEmbedding";
    case "reranking":
      return "settings.diagnostics.role.reranking";
    case "ocr":
      return "settings.diagnostics.role.ocr";
  }
}

/** Localized status label for a `ComponentStatus` (SPEC-0014-R104). */
export function componentStatusKey(status: ComponentStatus): MessageKey {
  switch (status) {
    case "active":
      return "settings.diagnostics.status.active";
    case "ready":
      return "settings.diagnostics.status.ready";
    case "disabled":
      return "settings.diagnostics.status.disabled";
    case "not_installed":
      return "settings.diagnostics.status.notInstalled";
  }
}

/** Localized discrete vs integrated GPU class label (SPEC-0014-R104). */
export function gpuClassKey(isDiscrete: boolean): MessageKey {
  return isDiscrete
    ? "settings.diagnostics.gpu.discrete"
    : "settings.diagnostics.gpu.integrated";
}

/** Format a single `ComponentRoutingEntry` into a pure `RoutingRow`. */
export function formatRoutingRow(entry: ComponentRoutingEntry): RoutingRow {
  const model =
    entry.model_id && entry.variant_id
      ? `${entry.model_id} · ${entry.variant_id}`
      : (entry.model_id ?? null);
  const provider = entry.provider ?? null;
  if (provider === null) {
    return {
      role: entry.role,
      roleKey: componentRoleKey(entry.role),
      status: entry.status,
      statusKey: componentStatusKey(entry.status),
      model,
      targetKind: "none",
      targetLabel: null,
      providerId: null,
    };
  }
  const providerId = providerLabel(provider);
  if (provider.kind === "cpu") {
    return {
      role: entry.role,
      roleKey: componentRoleKey(entry.role),
      status: entry.status,
      statusKey: componentStatusKey(entry.status),
      model,
      targetKind: "cpu",
      targetLabel: "CPU",
      providerId,
    };
  }
  if (provider.kind === "webgpu") {
    const gpuLabel = entry.gpu_device
      ? formatGpuLabel(entry.gpu_device)
      : "WebGPU";
    return {
      role: entry.role,
      roleKey: componentRoleKey(entry.role),
      status: entry.status,
      statusKey: componentStatusKey(entry.status),
      model,
      targetKind: "gpu",
      targetLabel: gpuLabel,
      providerId,
    };
  }
  return {
    role: entry.role,
    roleKey: componentRoleKey(entry.role),
    status: entry.status,
    statusKey: componentStatusKey(entry.status),
    model,
    targetKind: "other",
    targetLabel: providerId,
    providerId,
  };
}

/** Project `diagnostics.routing` into ordered `RoutingRow`s (SPEC-0014-R104). */
export function routingRows(
  diagnostics: ProviderDiagnostics | null,
): RoutingRow[] {
  return (diagnostics?.routing ?? []).map(formatRoutingRow);
}

/** Project `diagnostics.gpus` into ordered `DetectedGpuRow`s (SPEC-0014-R104). */
export function detectedGpus(
  diagnostics: ProviderDiagnostics | null,
): DetectedGpuRow[] {
  const routing = diagnostics?.routing ?? [];
  return (diagnostics?.gpus ?? []).map((gpu) => ({
    deviceIndex: gpu.device_index,
    name: formatGpuLabel(gpu),
    vendor: gpu.vendor,
    classKey: gpuClassKey(gpu.is_discrete),
    selectedForWebGpu: routing.some(
      (entry) =>
        entry.status === "active" &&
        entry.provider?.kind === "webgpu" &&
        entry.gpu_device?.device_index === gpu.device_index &&
        entry.gpu_device?.device_name != null &&
        entry.gpu_device.device_name === gpu.device_name,
    ),
  }));
}

/** Workload order everywhere in the section: Query, then Indexing. */
const WORKLOAD_ORDER: readonly Workload[] = ["query", "indexing"];

/** The statement key for one cell's energy; never an estimate (R43, R96). */
export function energyKey(cell: { energy: number | null }): MessageKey {
  return cell.energy === null
    ? "settings.provider.energyUnavailable"
    : "settings.provider.energy";
}

/** The engine's microseconds as milliseconds (R97); formatting is `I18n`'s. */
export function latencyMs(microseconds: number): number {
  return microseconds / 1000;
}

/** One value when p50 equals p95, both otherwise (R97). */
export function latencyKey(latency: {
  p50_us: number;
  p95_us: number;
}): MessageKey {
  return latency.p50_us === latency.p95_us
    ? "settings.provider.latencySingle"
    : "settings.provider.latencyMs";
}

type Selection = {
  model_id: string;
  revision: string;
  component: string;
  workload: Workload;
  provider: ProviderId;
};

/** The latest `ProviderSelected` per (model, revision, component, workload). */
function latestSelections(
  diagnostics: ProviderDiagnostics | null,
): Selection[] {
  const latest = new Map<string, Selection>();
  for (const event of diagnostics?.events ?? []) {
    if (!("provider_selected" in event)) continue;
    const selection = event.provider_selected;
    const key = JSON.stringify([
      selection.model_id,
      selection.revision,
      selection.component,
      selection.workload,
    ]);
    // A Map keeps the first insertion's position, so the order is stable.
    latest.set(key, selection);
  }
  return [...latest.values()];
}

/**
 * Every provider the command lists, then any provider an event names that the
 * list did not. List order is kept so a row does not jump while the section
 * is open. The list supplies state, driver, and library size (R43); events
 * add measurements, choices, refusals, and a newer state.
 */
export function diagnosticRows(
  diagnostics: ProviderDiagnostics | null,
): ProviderRow[] {
  if (diagnostics === null) return [];
  const rows = new Map<string, ProviderRow>();
  const refusals = new Map<string, MessageKey>();
  const refusalLines = new Map<string, Map<string, RefusalLine>>();
  const measured = new Set<string>();

  function row(provider: ProviderId): ProviderRow {
    const id = providerLabel(provider);
    let found = rows.get(id);
    if (found === undefined) {
      found = {
        id,
        provider,
        state: "settings.provider.state.detected",
        refusal: null,
        inUse: false,
        refusals: [],
        chosenFor: [],
        driver: null,
        libraryBytes: null,
      };
      rows.set(id, found);
    }
    return found;
  }

  for (const availability of diagnostics.providers ?? []) {
    const target = row(availability.id);
    target.state = providerStateKey(availability.state);
    target.refusal =
      typeof availability.state === "object" ? target.state : null;
    target.driver = availability.driver_version;
    target.libraryBytes = availability.library_bytes;
  }

  for (const event of diagnostics.events) {
    if ("provider_refused" in event) {
      const refused = event.provider_refused;
      const target = row(refused.provider);
      const reason = refusalKey(refused.reason);
      refusals.set(target.id, reason);
      const scope = refused.scope;
      const scopeKey =
        scope === undefined
          ? "unscoped"
          : JSON.stringify([
              scope.model_id,
              scope.revision,
              scope.component,
              scope.workload,
            ]);
      const lines = refusalLines.get(target.id) ?? new Map();
      // A Map keeps the first insertion's position: first-refused order,
      // latest reason (R100).
      lines.set(scopeKey, {
        scope:
          scope === undefined ? null : `${scope.model_id} · ${scope.component}`,
        workload: scope === undefined ? null : workloadKey(scope.workload),
        reason,
      });
      refusalLines.set(target.id, lines);
    } else if ("provider_measured" in event) {
      const measurement = event.provider_measured.measurement;
      const target = row(measurement.provider);
      measured.add(target.id);
      if (measurement.driver_version !== null) {
        target.driver = measurement.driver_version;
      }
    } else if ("provider_selected" in event) {
      row(event.provider_selected.provider);
    } else if ("gpu_tier_offered" in event) {
      // An offer names a provider but states no roll-up state; "detected"
      // is the only claim the event supports.
      row(event.gpu_tier_offered.provider);
    }
  }

  const chosen = new Map<string, Set<Workload>>();
  for (const selection of latestSelections(diagnostics)) {
    const id = providerLabel(selection.provider);
    const workloads = chosen.get(id) ?? new Set<Workload>();
    workloads.add(selection.workload);
    chosen.set(id, workloads);
  }

  for (const target of rows.values()) {
    const workloads = chosen.get(target.id);
    const refusal = refusals.get(target.id) ?? null;
    target.refusals = [...(refusalLines.get(target.id)?.values() ?? [])];
    if (workloads !== undefined) {
      target.inUse = true;
      target.chosenFor = WORKLOAD_ORDER.filter((w) => workloads.has(w));
      target.state = "settings.provider.state.inUse";
      target.refusal = null;
    } else if (refusal !== null) {
      target.state = refusal;
      target.refusal = refusal;
    } else if (measured.has(target.id) && target.refusal === null) {
      target.state = "settings.provider.state.measured";
    }
  }

  return [...rows.values()];
}

/** Provider columns: those with a record, list order first (R94). */
function speedColumns(
  diagnostics: ProviderDiagnostics,
  records: WorkloadMeasurement[],
): string[] {
  const withRecord = new Set(records.map((r) => providerLabel(r.provider)));
  const order: string[] = [];
  const add = (id: string) => {
    if (withRecord.has(id) && !order.includes(id)) order.push(id);
  };
  for (const availability of diagnostics.providers ?? []) {
    add(providerLabel(availability.id));
  }
  for (const record of records) add(providerLabel(record.provider));
  return order;
}

function speedCell(record: WorkloadMeasurement): SpeedCell {
  const metric = record.metric;
  return {
    provider: providerLabel(record.provider),
    latency: "query_latency" in metric ? metric.query_latency : null,
    throughput:
      "indexing_throughput" in metric
        ? metric.indexing_throughput.items_per_second
        : null,
    energy: record.energy.microjoules_per_item,
  };
}

/** The "Measured speed" groups, columns, and energy statement (R93–R96). */
function speedView(
  diagnostics: ProviderDiagnostics | null,
): Pick<DiagnosticsView, "speedProviders" | "speed" | "energyMeasured"> {
  if (diagnostics === null) {
    return { speedProviders: [], speed: [], energyMeasured: false };
  }
  // Latest record per (revision, variant, workload, provider); a tie goes to
  // the later event (R93).
  type Group = {
    revision: string;
    variant: string;
    latest: Map<string, WorkloadMeasurement>;
  };
  const groups = new Map<string, Group>();
  const modelIds = new Map<string, string>();
  for (const event of diagnostics.events) {
    if ("provider_selected" in event) {
      modelIds.set(
        event.provider_selected.revision,
        event.provider_selected.model_id,
      );
      continue;
    }
    if (!("provider_measured" in event)) continue;
    const record = event.provider_measured.measurement;
    const groupKey = JSON.stringify([record.model_revision, record.variant_id]);
    let group = groups.get(groupKey);
    if (group === undefined) {
      group = {
        revision: record.model_revision,
        variant: record.variant_id,
        latest: new Map(),
      };
      groups.set(groupKey, group);
    }
    const cellKey = JSON.stringify([
      record.workload,
      providerLabel(record.provider),
    ]);
    const previous = group.latest.get(cellKey);
    if (
      previous === undefined ||
      record.measured_at_unix_s >= previous.measured_at_unix_s
    ) {
      group.latest.set(cellKey, record);
    }
  }

  const shown = [...groups.values()].flatMap((g) => [...g.latest.values()]);
  const columns = speedColumns(diagnostics, shown);
  const speed: SpeedGroup[] = [...groups.values()].map((group) => {
    const lines: SpeedLine[] = [];
    for (const workload of WORKLOAD_ORDER) {
      const cells = columns.map((provider) => {
        const record = group.latest.get(JSON.stringify([workload, provider]));
        return record === undefined ? null : speedCell(record);
      });
      if (cells.some((cell) => cell !== null)) {
        lines.push({ workload, label: workloadKey(workload), cells });
      }
    }
    const model = modelIds.get(group.revision) ?? group.revision;
    return { model: `${model} · ${group.variant}`, lines };
  });

  return {
    speedProviders: columns,
    speed,
    energyMeasured: shown.some(
      (record) => record.energy.microjoules_per_item !== null,
    ),
  };
}

/** Rows, latest choices, the GPU offer, and the speed tables (R43–R44, R93–R97). */
export function diagnosticsView(
  diagnostics: ProviderDiagnostics | null,
): DiagnosticsView {
  const percent = diagnostics?.efficient_core_share_percent;
  return {
    rows: diagnosticRows(diagnostics),
    chosen: latestSelections(diagnostics).map((selection) => ({
      model: `${selection.model_id} · ${selection.component}`,
      workload: selection.workload,
      provider: providerLabel(selection.provider),
    })),
    routing: routingRows(diagnostics),
    efficientCoreShare: percent === undefined ? null : percent / 100,
    gpus: detectedGpus(diagnostics),
    offer: offeredProvider(diagnostics),
    ...speedView(diagnostics),
  };
}

function offeredProvider(
  diagnostics: ProviderDiagnostics | null,
): ProviderId | null {
  if (diagnostics === null) return null;
  for (const event of diagnostics.events) {
    if ("gpu_tier_offered" in event) return event.gpu_tier_offered.provider;
  }
  return null;
}

/** Schemas 1 and 2 are interpreted; anything else hides the detail (R98). */
export function diagnosticsSupported(
  diagnostics: ProviderDiagnostics | null,
): boolean {
  return (
    diagnostics === null ||
    SUPPORTED_PROVIDER_DIAGNOSTICS_SCHEMAS.includes(diagnostics.schema_version)
  );
}

/** A stable identity for one schema-1 event, used only to avoid double-listing it. */
function eventKey(event: ProviderEvent): string {
  return JSON.stringify(event);
}

/** Schema 1: append unseen events by content (v0.11 behaviour). */
function mergeByContent(
  current: ProviderDiagnostics,
  incoming: ProviderDiagnostics,
): ProviderEvent[] {
  const seen = new Set(current.events.map(eventKey));
  const events = [...current.events];
  for (const event of incoming.events) {
    const key = eventKey(event);
    if (seen.has(key)) continue;
    seen.add(key);
    events.push(event);
  }
  return events.slice(-RETAINED_PROVIDER_EVENTS);
}

/**
 * Schema 2: events are identified by the engine's sequence number, never by
 * content, so a repeated event (the same `ProviderSelected` after a rebuild)
 * is kept and an overlap between the command read and the push stream is
 * dropped (SPEC-0012-R47, SPEC-0014-R98). Held events stay in number
 * order, bounded like the engine's own history. `first_seq` is anchored on
 * the newest held event, so the next push is compared with the right number
 * even if an event was missed between the read and the subscription.
 */
function mergeBySequence(
  current: ProviderDiagnostics,
  incoming: ProviderDiagnostics,
): { first_seq: number; events: ProviderEvent[] } {
  const bySeq = new Map<number, ProviderEvent>();
  const add = (diagnostics: ProviderDiagnostics) => {
    const first = diagnostics.first_seq ?? 0;
    diagnostics.events.forEach((event, index) => {
      if (!bySeq.has(first + index)) bySeq.set(first + index, event);
    });
  };
  add(current);
  add(incoming);
  const kept = [...bySeq.keys()]
    .sort((a, b) => a - b)
    .slice(-RETAINED_PROVIDER_EVENTS);
  const last = kept.at(-1);
  return {
    first_seq:
      last === undefined ? (incoming.first_seq ?? 0) : last - kept.length + 1,
    events: kept.map((seq) => bySeq.get(seq) as ProviderEvent),
  };
}

/**
 * Appends one envelope to the retained stream, oldest first, without listing
 * the same event twice (the initial read and the push can overlap) and without
 * growing past the engine's own bound. An envelope of another schema than the
 * one held replaces the stream (R98).
 */
export function mergeProviderDiagnostics(
  current: ProviderDiagnostics | null,
  incoming: ProviderDiagnostics,
): ProviderDiagnostics {
  if (
    !diagnosticsSupported(incoming) ||
    current === null ||
    current.schema_version !== incoming.schema_version
  ) {
    return incoming;
  }
  // A channel envelope is one event and carries no provider list, GPU list,
  // or routing snapshot. Keep those from the command read (R43, R104).
  const providers = incoming.providers ?? current.providers;
  const gpus = incoming.gpus ?? current.gpus;
  const routing = incoming.routing ?? current.routing;
  // A command read, which carries the routing, also says that there is no
  // share any more.
  const efficient_core_share_percent =
    incoming.routing === undefined
      ? current.efficient_core_share_percent
      : incoming.efficient_core_share_percent;
  const measured_for_current_fingerprint =
    incoming.measured_for_current_fingerprint ??
    current.measured_for_current_fingerprint;
  if (incoming.schema_version === 1) {
    return {
      schema_version: 1,
      events: mergeByContent(current, incoming),
      providers,
      gpus,
      routing,
      ...(efficient_core_share_percent !== undefined
        ? { efficient_core_share_percent }
        : {}),
      ...(measured_for_current_fingerprint !== undefined
        ? { measured_for_current_fingerprint }
        : {}),
    };
  }
  return {
    schema_version: incoming.schema_version,
    ...mergeBySequence(current, incoming),
    providers,
    gpus,
    routing,
    ...(efficient_core_share_percent !== undefined
      ? { efficient_core_share_percent }
      : {}),
    ...(measured_for_current_fingerprint !== undefined
      ? { measured_for_current_fingerprint }
      : {}),
  };
}

// ------------------------------------------------------------- index health

/**
 * One row of the Index health details table (SPEC-0014-R36 v0.17): a group
 * total, then one row per typed reason from the engine's coverage record.
 */
export type IndexHealthRow = {
  label: MessageKey;
  files: number;
  /** A reason row sits indented under its group's total row. */
  nested: boolean;
};

/** Short labels for the partial-indexing reasons (SPEC-0008-R29). */
const PARTIAL_REASON_KEYS: Record<PartialReason, MessageKey> = {
  char_budget: "settings.diagnostics.reason.charBudget",
  page_budget: "settings.diagnostics.reason.pageBudget",
  deadline: "settings.diagnostics.reason.deadline",
  memory_budget: "settings.diagnostics.reason.memoryBudget",
  semantic_budget: "settings.diagnostics.reason.semanticBudget",
  ocr_page_budget: "settings.diagnostics.reason.ocrPageBudget",
  hard_skip: "settings.diagnostics.reason.hardSkip",
};

/** Short labels for the no-indexable-content reasons (SPEC-0008-R26/R29). */
const SKIPPED_REASON_KEYS: Record<JobErrorKind, MessageKey> = {
  encrypted: "settings.diagnostics.reason.encrypted",
  unsupported: "settings.diagnostics.reason.unsupported",
  binary: "settings.diagnostics.reason.binary",
  too_large: "settings.diagnostics.reason.tooLarge",
  empty: "settings.diagnostics.reason.empty",
  image_only: "settings.diagnostics.reason.imageOnly",
  corrupt: "settings.diagnostics.reason.corrupt",
  timeout: "settings.diagnostics.reason.timeout",
  memory_limit: "settings.diagnostics.reason.memoryLimit",
  panic: "settings.diagnostics.reason.panic",
  permission_denied: "settings.diagnostics.reason.permissionDenied",
  vanished: "settings.diagnostics.reason.vanished",
  io: "settings.diagnostics.reason.io",
  busy: "settings.diagnostics.reason.busy",
  model_unavailable: "settings.diagnostics.reason.modelUnavailable",
  store: "settings.diagnostics.reason.store",
  inference: "settings.diagnostics.reason.inference",
};

/** The reason's short label; an unknown engine label stays generic. */
function partialLabelKey(reason: string): MessageKey {
  return Object.hasOwn(PARTIAL_REASON_KEYS, reason)
    ? PARTIAL_REASON_KEYS[reason as PartialReason]
    : "settings.diagnostics.reason.unknown";
}

/** The reason's short label; an unknown engine label stays generic. */
function skippedLabelKey(reason: string): MessageKey {
  return Object.hasOwn(SKIPPED_REASON_KEYS, reason)
    ? SKIPPED_REASON_KEYS[reason as JobErrorKind]
    : "settings.diagnostics.reason.unknown";
}

/**
 * The Index health details rows: no row is invented, and a group appears only
 * when the engine reported at least one reason in it. The totals are the
 * engine's counts, so a reason the engine did not break out stays in the total.
 */
export function indexHealthRows(health: HealthView): IndexHealthRow[] {
  const rows: IndexHealthRow[] = [];
  if (health.partialReasons.length > 0) {
    rows.push({
      label: "folders.health.partial",
      files: health.partialFiles,
      nested: false,
    });
    for (const reason of health.partialReasons) {
      rows.push({
        label: partialLabelKey(reason.reason),
        files: reason.files,
        nested: true,
      });
    }
  }
  if (health.skippedReasons.length > 0) {
    rows.push({
      label: "settings.diagnostics.indexHealthNotIndexed",
      files: health.filesSkipped,
      nested: false,
    });
    for (const reason of health.skippedReasons) {
      rows.push({
        label: skippedLabelKey(reason.reason),
        files: reason.files,
        nested: true,
      });
    }
  }
  return rows;
}

/** One typed health issue row of Settings › Diagnostics › Index (R36 v0.30). */
export type HealthIssueRow = {
  label: MessageKey;
  /** The folder's display name; null for an engine-wide issue. */
  folder: string | null;
  occurrences: number;
  /** Epoch seconds. */
  lastAt: number;
};

const ISSUE_KIND_KEYS: Record<string, MessageKey> = {
  partial: "settings.diagnostics.issueKind.partial",
  unavailable: "settings.diagnostics.issueKind.unavailable",
  resource_limit: "settings.diagnostics.issueKind.resourceLimit",
  internal: "settings.diagnostics.issueKind.internal",
  index_failed: "settings.diagnostics.issueKind.indexFailed",
  index_completed_with_errors:
    "settings.diagnostics.issueKind.indexCompletedWithErrors",
  store_failed: "settings.diagnostics.issueKind.storeFailed",
  database_damaged: "settings.diagnostics.issueKind.databaseDamaged",
  exclusions_unreadable: "settings.diagnostics.issueKind.exclusionsUnreadable",
};

/** The typed issues as localized rows; an unknown kind stays generic. */
export function healthIssueRows(health: HealthView): HealthIssueRow[] {
  return health.issues.map((issue) => ({
    label: Object.hasOwn(ISSUE_KIND_KEYS, issue.kind)
      ? ISSUE_KIND_KEYS[issue.kind]
      : "settings.diagnostics.issueKind.unknown",
    folder: issue.folder,
    occurrences: issue.occurrences,
    lastAt: issue.lastAt,
  }));
}

// ------------------------------------------------------- configuration snapshot

/** One labeled value of the schema-2 snapshot; the value stays raw data. */
export type SnapshotRow = {
  label: MessageKey;
  value: string | number;
};

function record(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function scalar(value: unknown): string | number | null {
  return typeof value === "string" || typeof value === "number" ? value : null;
}

/**
 * The whitelisted schema-2 fields of SPEC-0002 §10.4.6. Only engine values:
 * no field is derived, no hash is computed, and an absent field is skipped
 * rather than shown as a guess.
 */
export function snapshotRows(
  snapshot: ConfigSnapshotView | null,
): SnapshotRow[] {
  if (snapshot === null) return [];
  const document = snapshot.document;
  const rows: SnapshotRow[] = [];
  const add = (label: MessageKey, value: unknown) => {
    const field = scalar(value);
    if (field !== null) rows.push({ label, value: field });
  };

  add("settings.diagnostics.schemaVersion", document.schema_version);
  const execution = record(document.execution);
  if (execution !== null) {
    add("settings.engine.backend", execution.provider);
    add("settings.diagnostics.intraOpThreads", execution.intra_op_threads);
  }
  const models = Array.isArray(document.models) ? document.models : [];
  models.forEach((entry) => {
    const model = record(entry);
    if (model === null) return;
    add("settings.engine.model", model.id);
    add("settings.diagnostics.modelRevision", model.revision);
    add("settings.diagnostics.modelVariant", model.variant);
    add("settings.diagnostics.modelDimension", model.dimension);
  });
  const ranking = record(document.ranking);
  if (ranking !== null) {
    add("settings.diagnostics.rankingVersion", ranking.version);
    add("settings.diagnostics.rankingHash", ranking.sha256);
  }
  add("settings.diagnostics.snapshotHash", snapshot.sha256);
  return rows;
}

/** Whether the snapshot schema is the one this build understands (R42). */
export function snapshotSupported(
  snapshot: ConfigSnapshotView | null,
): boolean {
  return snapshot === null || snapshot.document.schema_version === 2;
}

// --------------------------------------------------------------------- paths

/** The last path segment, the default diagnostics view of a path (R42). */
export function truncatedPath(path: string): string {
  const segments = path.split(/[\\/]+/).filter((segment) => segment !== "");
  return segments.at(-1) ?? "";
}
