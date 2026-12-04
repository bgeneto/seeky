// SPEC-0014-R61: when a provisioning failure is shown, the desktop offers a
// repair action that calls `repair_assets` and reports the per-asset outcome
// without interrupting search.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { createIndexingApi } from "../../src/api/desktop.ts";
import type { RepairOutcome } from "../../src/api/types.ts";
import { createIndexingController } from "../../src/indexing/controller.ts";
import { fakeDesktopTransport } from "./desktop-fixtures.ts";

describe("asset repair (SPEC-0014 R61)", () => {
  test("repair_action_requests_a_repair_and_reports_the_outcome", async () => {
    const outcome: RepairOutcome = {
      assets: [
        {
          id: "embed/bekko-a8m/c721113d",
          status: "repaired",
          files: 1,
          bytes: 4096,
          reason: null,
        },
        {
          id: "runtime/ort/1.32.0",
          status: "valid",
          files: null,
          bytes: null,
          reason: null,
        },
      ],
      bytes_downloaded: 4096,
    };
    const fake = fakeDesktopTransport();
    fake.setReply("repair_assets", outcome);

    const api = createIndexingApi(fake.transport);
    const controller = createIndexingController(api);
    await controller.start();

    fake.emit("provisioning-progress", {
      provision_failed: {
        id: "embed/bekko-a8m/c721113d",
        error: "checksum_mismatch",
      },
    });
    assert.ok(controller.getState().provisioning.failure);

    const repair = controller.repairAssets();
    fake.emit("provisioning-progress", {
      operation: "repair",
      stage: "planned",
      asset_id: "",
      total: 4096,
    });
    fake.emit("provisioning-progress", {
      operation: "repair",
      stage: "downloading",
      asset_id: outcome.assets[0].id,
      received: 2048,
      total: 4096,
    });
    assert.equal(controller.getState().provisioning.total, 4096);
    assert.equal(controller.getState().provisioning.assets[0].received, 2048);
    await repair;

    assert.equal(
      fake.commands().filter((command) => command === "repair_assets").length,
      1,
    );
    assert.deepEqual(controller.getState().repairOutcome, outcome);
    assert.equal(controller.getState().provisioning.failure, null);
    assert.equal(controller.getState().repairing, false);
    controller.stop();
  });
});
