// SPEC-0014-R33: lexical-first availability. Search is never gated on
// provisioning, the active capabilities are stated from `get_capabilities`, and
// a capability transition updates that statement without a reload.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import type { CapabilityState } from "../../src/api/types.ts";
import { createIndexingController } from "../../src/indexing/controller.ts";
import {
  capabilityStatement,
  searchAvailability,
} from "../../src/provisioning/status.ts";
import { fakeIndexingApi, sampleCapabilities } from "./folders-fixtures.ts";

const tick = () => new Promise<void>((resolve) => setImmediate(resolve));

describe("lexical-first availability (SPEC-0014-R33)", () => {
  test("search_is_available_while_semantic_is_not_ready", () => {
    // SPEC-0014-R33: filename and lexical are ready at install; the semantic
    // capability being provisioning keeps search enabled and states why.
    const capabilities = sampleCapabilities({
      filename: "ready",
      lexical: "ready",
      semantic: "provisioning",
    });
    const statement = capabilityStatement(capabilities);
    assert.equal(statement.searchAvailable, true);
    assert.equal(statement.semanticReady, false);
    assert.equal(statement.firstRun, true);
    assert.equal(statement.firstRunKey, "provisioning.firstRun.note");
    assert.ok(statement.ready.includes("filename"));
    assert.ok(statement.ready.includes("lexical"));

    const availability = searchAvailability(capabilities);
    assert.equal(availability.available, true);
    assert.equal(availability.noteKey, "search.status.semanticPending");
  });

  test("no_blocking_provisioning_wall", () => {
    // SPEC-0014-R33: no provisioning state blocks the app or hides the folder
    // rows; the availability result has no blocking branch at all.
    const semanticStates: CapabilityState[] = [
      "unavailable",
      "provisioning",
      "ready",
      { failed: { asset_missing: "embed/example/2026.12" } },
    ];
    for (const semantic of semanticStates) {
      const capabilities = sampleCapabilities({
        filename: "ready",
        lexical: "ready",
        semantic,
      });
      const availability = searchAvailability(capabilities);
      assert.equal(availability.blocked, false, "nothing blocks the app");
      assert.equal(availability.available, true, "search stays enabled");
      assert.equal(capabilityStatement(capabilities).searchAvailable, true);
    }

    // Even with every optional capability absent or failed, the app is not
    // gated: filename and lexical are the floor (ADR-0018).
    const minimal = sampleCapabilities({
      filename: "ready",
      lexical: "ready",
      semantic: { failed: { signature_rejected: null } },
      rerank: { failed: { unsupported_platform: null } },
    });
    assert.equal(searchAvailability(minimal).available, true);
    assert.equal(searchAvailability(minimal).blocked, false);
  });

  test("capability_change_updates_the_status_line", async () => {
    // SPEC-0014-R33: `capabilities-changed` triggers a `get_capabilities`
    // re-read, so the statement follows the transition in place.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await controller.start();
    assert.equal(
      capabilityStatement(controller.getState().capabilities).semanticReady,
      false,
    );
    assert.equal(
      capabilityStatement(controller.getState().capabilities).firstRun,
      true,
    );

    fake.setCapabilities(
      sampleCapabilities({
        filename: "ready",
        lexical: "ready",
        semantic: "ready",
      }),
    );
    const reads = fake.calls.filter(
      (call) => call.command === "get_capabilities",
    ).length;
    const statusReads = fake.calls.filter(
      (call) => call.command === "get_index_status",
    ).length;
    fake.emitCapabilitiesChanged();
    await tick();

    const after = capabilityStatement(controller.getState().capabilities);
    assert.equal(after.semanticReady, true);
    assert.equal(after.firstRun, false);
    assert.ok(
      fake.calls.filter((call) => call.command === "get_capabilities").length >
        reads,
      "the transition re-read the capability state",
    );
    assert.ok(
      fake.calls.filter((call) => call.command === "get_index_status").length >
        statusReads,
      "the transition also re-read index status so semantic coverage updates in place",
    );
    controller.stop();
  });

  test("unshipped_npu_and_unavailable_visual_are_omitted_from_rows", () => {
    const capabilities = sampleCapabilities({
      filename: "ready",
      lexical: "ready",
      semantic: "ready",
      ocr: "ready",
      visual: "unavailable",
      npu: "unavailable",
    });
    const kinds = capabilityStatement(capabilities).rows.map((row) => row.kind);
    assert.equal(kinds.includes("npu"), false, "npu is never shown in 1.0");
    assert.equal(
      kinds.includes("visual"),
      false,
      "unavailable visual pack is not shown as a dead chip",
    );
    assert.ok(kinds.includes("filename"));
    assert.ok(kinds.includes("lexical"));
    assert.ok(kinds.includes("semantic"));
    assert.ok(kinds.includes("ocr"));
  });
});
