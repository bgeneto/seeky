// SPEC-0014-R31: roots render exactly what the engine returned, and the watch
// toggle goes through `set_root_watching` and shows the engine's reply.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { createIndexingController } from "../../src/indexing/controller.ts";
import { foldersView } from "../../src/indexing/folders.ts";
import {
  fakeIndexingApi,
  sampleCapabilities,
  sampleCoverage,
  sampleHealth,
  sampleIndexStatus,
  sampleRoot,
} from "./folders-fixtures.ts";

function viewOf(
  input: Parameters<typeof foldersView>[0],
): ReturnType<typeof foldersView> {
  return foldersView(input);
}

describe("folders roots (SPEC-0014-R31)", () => {
  test("root_rows_render_from_engine_data", () => {
    // SPEC-0014-R31: ids, paths, document counts, watch state, and row order
    // are the engine's values, not values the view derived or corrected.
    const roots = [
      sampleRoot({
        id: "root-a",
        path: "\\\\?\\C:\\Users\\example\\Alpha",
        documents: 42,
        watch_enabled: true,
      }),
      sampleRoot({
        id: "root-b",
        path: "C:/data/Beta",
        documents: 0,
        watch_enabled: false,
      }),
    ];
    const view = viewOf({
      roots,
      coverage: [
        sampleCoverage({
          root_id: "root-a",
          passages_total: 42,
          passages_embedded: 21,
          coverage: 0.5,
        }),
      ],
      index: sampleIndexStatus(),
      health: sampleHealth(),
      capabilities: sampleCapabilities({
        filename: "ready",
        lexical: "ready",
        semantic: "ready",
      }),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });

    assert.equal(view.rows.length, 2);
    assert.deepEqual(
      view.rows.map((row) => row.id),
      ["root-a", "root-b"],
    );
    const [alpha, beta] = view.rows;
    // `cleanPath` only strips a Windows verbatim prefix for display.
    assert.equal(alpha.path, "C:\\Users\\example\\Alpha");
    assert.equal(alpha.name, "Alpha");
    assert.equal(alpha.documents, 42);
    assert.equal(alpha.watching, true);
    assert.equal(beta.documents, 0);
    assert.equal(beta.watching, false);
    // A root the shell reported no coverage for is unknown, never "0 %".
    assert.equal(beta.coverage.state, "unknown");
    assert.equal(view.empty, false);
  });

  test("root_watch_toggle_calls_set_root_watching", async () => {
    // SPEC-0014-R31: the toggle is one `set_root_watching` call with the
    // inverted engine value; nothing is written locally.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await controller.start();
    const root = controller.getState().roots[0];
    assert.equal(root.watch_enabled, true);

    await controller.setWatching(root);

    const call = fake.lastCall("set_root_watching");
    assert.ok(call, "set_root_watching was called");
    assert.deepEqual(call.args, { id: "root-1", enabled: false });
    controller.stop();
  });

  test("watch_state_comes_from_the_engine_reply", async () => {
    // SPEC-0014-R31: the engine may refuse the change; the row and the notice
    // follow the reply, never the requested value.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await controller.start();
    const root = controller.getState().roots[0];

    // Requested pause, engine keeps watching.
    fake.setWatchReply({ ...root, watch_enabled: true });
    await controller.setWatching(root);

    assert.equal(controller.getState().roots[0].watch_enabled, true);
    assert.equal(
      controller.getState().notice?.key,
      "folders.notice.watchResumed",
    );
    controller.stop();
  });

  test("network_root_refusal_shows_a_localized_message", async () => {
    // ADR-0052 §3: the shell's stable code becomes its own localized
    // message; any other failure keeps the generic add-folder message.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await controller.start();

    fake.failAddRoot("network-root-refused");
    await controller.addRoot("//server/share");
    assert.equal(controller.getState().error, "errors.folders.networkRoot");
    assert.equal(controller.getState().roots.length, 1, "nothing was added");

    fake.failAddRoot("io error: access denied");
    await controller.addRoot("C:\\locked");
    assert.equal(controller.getState().error, "errors.folders.add");
    controller.stop();
  });
});
