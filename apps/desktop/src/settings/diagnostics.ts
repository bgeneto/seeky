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
  PROVIDER_DIAGNOSTICS_SCHEMA_VERSION,
  type ConfigSnapshotView,
  type ProviderDiagnostics,
  type ProviderEvent,
  type ProviderId,
  type ProviderRefusal,
  type ProviderState,
  type Workload,
  type WorkloadMeasurement,
  type WorkloadMetric,
} from "../api/types.ts";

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
  "cuda_frozen",
  "budget_exceeded",
  "not_faster_than_cpu",
  "power_policy",
  "load_failed",
  "licence_refused",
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
    case "cuda_frozen":
      return "settings.provider.refusal.cudaFrozen";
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
  }
}

/** The localized workload label (§4.10 table). */
export function workloadKey(workload: Workload): MessageKey {
  return workload === "query"
    ? "settings.provider.workload.query"
    : "settings.provider.workload.indexing";
}

/** One measured workload of one provider; numbers are never estimated. */
export type MeasurementRow = {
  workload: Workload;
  label: MessageKey;
  /** `null` on an indexing record; exactly one of the three is set. */
  latency: { p50_us: number; p95_us: number } | null;
  /** `null` on a query record. */
  throughput: number | null;
  /**
   * Microjoules per item, exactly as measured, or `null` when the platform
   * has no counter. R43: an unavailable counter is stated, never estimated.
   */
  energy: number | null;
  driver: string | null;
  model_revision: string;
  variant_id: string;
  measured_at_unix_s: number;
};

/** One provider the engine has reported something about. */
export type ProviderRow = {
  /** `kind/supplier/device`; engine data, never translated (R48). */
  id: string;
  provider: ProviderId;
  /** The most specific state an event states (R43). */
  state: MessageKey;
  /** The refusal this provider was last refused for, if it was (R43). */
  refusal: MessageKey | null;
  /** Workloads where this provider was chosen (R43). */
  chosenFor: Workload[];
  driver: string | null;
  /**
   * EP library size from `providers[]`, or `null` when the row comes only from
   * an event (the event has no library size). `0` is the engine's "absent".
   */
  libraryBytes: number | null;
  measurements: MeasurementRow[];
};

export type DiagnosticsView = {
  rows: ProviderRow[];
  /** The provider actually chosen per workload, from `ProviderSelected`. */
  chosen: { workload: Workload; provider: string }[];
  /** The one GPU-tier offer this event stream carries, if any (R44). */
  offer: ProviderId | null;
};

function metricParts(
  metric: WorkloadMetric,
): Pick<MeasurementRow, "latency" | "throughput"> {
  if ("query_latency" in metric) {
    return { latency: metric.query_latency, throughput: null };
  }
  return {
    latency: null,
    throughput: metric.indexing_throughput.items_per_second,
  };
}

function measurementRow(measurement: WorkloadMeasurement): MeasurementRow {
  return {
    workload: measurement.workload,
    label: workloadKey(measurement.workload),
    ...metricParts(measurement.metric),
    energy: measurement.energy.microjoules_per_item,
    driver: measurement.driver_version,
    model_revision: measurement.model_revision,
    variant_id: measurement.variant_id,
    measured_at_unix_s: measurement.measured_at_unix_s,
  };
}

/** The energy statement key; an unavailable counter is stated, not estimated. */
export function energyKey(measurement: MeasurementRow): MessageKey {
  return measurement.energy === null
    ? "settings.provider.energyUnavailable"
    : "settings.provider.energy";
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
  const selected = new Map<string, Set<Workload>>();

  function row(provider: ProviderId): ProviderRow {
    const id = providerLabel(provider);
    let found = rows.get(id);
    if (found === undefined) {
      found = {
        id,
        provider,
        state: "settings.provider.state.detected",
        refusal: null,
        chosenFor: [],
        driver: null,
        libraryBytes: null,
        measurements: [],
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
      const target = row(event.provider_refused.provider);
      target.state = refusalKey(event.provider_refused.reason);
      target.refusal = target.state;
    } else if ("provider_measured" in event) {
      const measurement = event.provider_measured.measurement;
      const target = row(measurement.provider);
      target.state = "settings.provider.state.measured";
      target.measurements.push(measurementRow(measurement));
      if (measurement.driver_version !== null) {
        target.driver = measurement.driver_version;
      }
    } else if ("provider_selected" in event) {
      const selection = event.provider_selected;
      const target = row(selection.provider);
      // A refusal or a measurement is more specific and stays; a choice on a
      // merely detected provider states eligibility.
      if (
        target.refusal === null &&
        target.state === "settings.provider.state.detected"
      ) {
        target.state = "settings.provider.state.eligible";
      }
      const workloads = selected.get(target.id) ?? new Set<Workload>();
      workloads.add(selection.workload);
      selected.set(target.id, workloads);
      target.chosenFor = [...workloads];
    } else if ("gpu_tier_offered" in event) {
      // An offer names a provider but states no roll-up state; "detected"
      // is the only claim the event supports.
      row(event.gpu_tier_offered.provider);
    }
  }

  // Stable measurement order: workload order, then measurement time.
  const order: Record<Workload, number> = { query: 0, indexing: 1 };
  for (const target of rows.values()) {
    target.measurements.sort(
      (a, b) =>
        order[a.workload] - order[b.workload] ||
        a.measured_at_unix_s - b.measured_at_unix_s,
    );
  }

  return [...rows.values()];
}

/** The rows, the provider chosen per workload, and the GPU offer (R43, R44). */
export function diagnosticsView(
  diagnostics: ProviderDiagnostics | null,
): DiagnosticsView {
  return {
    rows: diagnosticRows(diagnostics),
    chosen: chosenProviders(diagnostics),
    offer: offeredProvider(diagnostics),
  };
}

function chosenProviders(
  diagnostics: ProviderDiagnostics | null,
): DiagnosticsView["chosen"] {
  if (diagnostics === null) return [];
  const byWorkload = new Map<Workload, string>();
  for (const event of diagnostics.events) {
    if ("provider_selected" in event) {
      byWorkload.set(
        event.provider_selected.workload,
        providerLabel(event.provider_selected.provider),
      );
    }
  }
  return [...byWorkload.entries()].map(([workload, provider]) => ({
    workload,
    provider,
  }));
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

/** The schema this build understands; anything else hides the detail. */
export function diagnosticsSupported(
  diagnostics: ProviderDiagnostics | null,
): boolean {
  return (
    diagnostics === null ||
    diagnostics.schema_version === PROVIDER_DIAGNOSTICS_SCHEMA_VERSION
  );
}

/** A stable identity for one event, used only to avoid double-listing it. */
function eventKey(event: ProviderEvent): string {
  return JSON.stringify(event);
}

/**
 * Appends one envelope to the retained stream, oldest first, without listing
 * the same event twice (the initial read and the push can overlap) and without
 * growing past the engine's own bound. A newer schema replaces the stream: it
 * is not a schema this build may interpret.
 */
export function mergeProviderDiagnostics(
  current: ProviderDiagnostics | null,
  incoming: ProviderDiagnostics,
): ProviderDiagnostics {
  if (
    incoming.schema_version !== PROVIDER_DIAGNOSTICS_SCHEMA_VERSION ||
    current === null ||
    current.schema_version !== incoming.schema_version
  ) {
    return incoming;
  }
  const seen = new Set(current.events.map(eventKey));
  const events = [...current.events];
  for (const event of incoming.events) {
    const key = eventKey(event);
    if (seen.has(key)) continue;
    seen.add(key);
    events.push(event);
  }
  return {
    schema_version: incoming.schema_version,
    events: events.slice(-RETAINED_PROVIDER_EVENTS),
    // A channel envelope is one event and carries no provider list. Keep the
    // list from the command read (R43).
    providers: incoming.providers ?? current.providers,
  };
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
