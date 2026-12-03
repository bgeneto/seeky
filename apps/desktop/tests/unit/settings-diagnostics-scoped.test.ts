// SPEC-0014-R98–R100 (WP-5.12): schema-2 provider diagnostics. Refusals carry
// the component and workload they were decided for, events carry the
// engine's sequence number, and a card lists the latest refusal per scope.
// Engine values and message keys only; nothing here starts an engine.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import type {
  ProviderDiagnostics,
  ProviderEvent,
  ProviderId,
  ProviderRefusal,
  Workload,
} from "../../src/api/types.ts";
import {
  diagnosticRows,
  diagnosticsSupported,
  mergeProviderDiagnostics,
} from "../../src/settings/diagnostics.ts";
import { CPU, diagnostics } from "./settings-fixtures.ts";

const WEBGPU: ProviderId = {
  kind: "webgpu",
  supplier: "native",
  device_index: 0,
};

function scoped(
  reason: ProviderRefusal,
  workload: Workload,
  component = "text",
  model_id = "bekko-a8m",
): ProviderEvent {
  return {
    provider_refused: {
      provider: WEBGPU,
      reason,
      scope: { model_id, revision: "r1", component, workload },
    },
  };
}

function unscoped(reason: ProviderRefusal): ProviderEvent {
  return { provider_refused: { provider: WEBGPU, reason } };
}

function selected(provider: ProviderId, workload: Workload): ProviderEvent {
  return {
    provider_selected: {
      model_id: "bekko-a8m",
      revision: "r1",
      component: "text",
      workload,
      provider,
    },
  };
}

function schema2(
  first_seq: number,
  events: ProviderEvent[],
): ProviderDiagnostics {
  return { schema_version: 2, first_seq, events };
}

function gpuRow(view: ProviderDiagnostics) {
  const row = diagnosticRows(view).find((r) => r.id === "webgpu/native/0");
  assert.ok(row, "the WebGPU card is listed");
  return row;
}

describe("schema 2 (SPEC-0014 R98)", () => {
  test("diagnostics_schema_2_is_supported", () => {
    assert.equal(diagnosticsSupported(schema2(0, [])), true);
    assert.equal(diagnosticsSupported(diagnostics([])), true, "schema 1 too");
    assert.equal(
      diagnosticsSupported({ schema_version: 3, events: [] }),
      false,
      "any other version still hides the detail",
    );
  });

  test("schema_1_envelope_renders_its_refusals_unscoped", () => {
    const row = gpuRow(diagnostics([unscoped("not_faster_than_cpu")]));
    assert.equal(row.state, "settings.provider.refusal.notFasterThanCpu");
    assert.deepEqual(row.refusals, [
      {
        scope: null,
        workload: null,
        reason: "settings.provider.refusal.notFasterThanCpu",
      },
    ]);
  });

  test("schema_2_merge_keeps_a_repeated_event_and_drops_overlap_by_sequence", () => {
    // The command read holds events 10..11.
    const read = schema2(10, [
      selected(CPU, "query"),
      selected(WEBGPU, "query"),
    ]);
    // The push stream overlaps the read at 11, then repeats event 10's
    // content as a new event 12 (a rebuild reporting the same choice).
    let merged = mergeProviderDiagnostics(
      read,
      schema2(11, [selected(WEBGPU, "query")]),
    );
    assert.equal(merged.events.length, 2, "event 11 is not listed twice");
    merged = mergeProviderDiagnostics(
      merged,
      schema2(12, [selected(CPU, "query")]),
    );
    assert.equal(
      merged.events.length,
      3,
      "an identical event with a new number is kept",
    );
    assert.equal(merged.first_seq, 10);
    assert.deepEqual(merged.events.at(-1), selected(CPU, "query"));
    // A read that arrives after the push keeps the held events, once each.
    const later = mergeProviderDiagnostics(
      schema2(12, [selected(CPU, "query")]),
      read,
    );
    assert.equal(later.first_seq, 10);
    assert.equal(later.events.length, 3);
  });

  test("schema_change_replaces_the_stream", () => {
    const merged = mergeProviderDiagnostics(
      diagnostics([unscoped("not_provisioned")]),
      schema2(4, [selected(CPU, "query")]),
    );
    assert.equal(merged.schema_version, 2);
    assert.equal(merged.events.length, 1);
  });
});

describe("refusal list per scope (SPEC-0014 R100)", () => {
  test("scoped_refusals_are_listed_per_scope", () => {
    const row = gpuRow(
      schema2(0, [
        scoped("not_faster_than_cpu", "query"),
        scoped("workload_split", "indexing", "rec", "ppocr"),
      ]),
    );
    assert.deepEqual(row.refusals, [
      {
        scope: "bekko-a8m · text",
        workload: "settings.provider.workload.query",
        reason: "settings.provider.refusal.notFasterThanCpu",
      },
      {
        scope: "ppocr · rec",
        workload: "settings.provider.workload.indexing",
        reason: "settings.provider.refusal.workloadSplit",
      },
    ]);
    assert.equal(
      row.state,
      "settings.provider.refusal.workloadSplit",
      "a provider not in use keeps its latest refusal as the pill",
    );
  });

  test("latest_refusal_per_scope_wins", () => {
    const row = gpuRow(
      schema2(0, [
        scoped("not_measured", "query"),
        scoped("not_measured", "indexing"),
        scoped("not_faster_than_cpu", "query"),
        selected(WEBGPU, "indexing"),
      ]),
    );
    assert.deepEqual(
      row.refusals.map((line) => [line.workload, line.reason]),
      [
        [
          "settings.provider.workload.query",
          "settings.provider.refusal.notFasterThanCpu",
        ],
        [
          "settings.provider.workload.indexing",
          "settings.provider.refusal.notMeasured",
        ],
      ],
      "first-refused order, latest reason",
    );
    assert.equal(row.inUse, true);
    assert.equal(row.state, "settings.provider.state.inUse");
  });

  test("unscoped_refusal_is_one_line", () => {
    const row = gpuRow(
      schema2(0, [unscoped("not_provisioned"), unscoped("not_provisioned")]),
    );
    assert.deepEqual(row.refusals, [
      {
        scope: null,
        workload: null,
        reason: "settings.provider.refusal.notProvisioned",
      },
    ]);
  });
});
