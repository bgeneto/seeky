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

  test("roots_are_published_before_slow_status", async () => {
    // Plan 2026-12-22 S1.3: `list_roots` answers in milliseconds, so the
    // folders never wait for the status and coverage reads.
    const fake = fakeIndexingApi();
    const gates: (() => void)[] = [];
    const held = () => new Promise<void>((resolve) => gates.push(resolve));
    const controller = createIndexingController({
      ...fake.api,
      getStatus: () => held().then(() => fake.api.getStatus()),
      getIndexStatus: () => held().then(() => fake.api.getIndexStatus()),
    });
    assert.equal(controller.getState().rootsLoaded, false);

    const started = controller.start();
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
    assert.equal(controller.getState().rootsLoaded, true);
    assert.equal(controller.getState().roots.length, 1);
    assert.equal(controller.getState().status, null);
    assert.equal(controller.getState().index, null);

    for (const open of gates) open();
    await started;
    assert.ok(controller.getState().status);
    assert.ok(controller.getState().index);
    assert.equal(controller.getState().error, null);
    controller.stop();
  });

  test("unloaded_folders_are_not_empty", async () => {
    // Plan 2026-12-22 S1.3: "No folders yet" is a claim about the index. Until
    // the engine has answered, the view says that it is loading.
    const input = {
      roots: [],
      coverage: [],
      index: null,
      health: null,
      capabilities: [],
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    };
    const waiting = viewOf({ ...input, rootsLoaded: false });
    assert.equal(waiting.loading, true);
    assert.equal(waiting.empty, false);
    const answered = viewOf({ ...input, rootsLoaded: true });
    assert.equal(answered.loading, false);
    assert.equal(answered.empty, true);

    // A failed first read is an error, not an empty index.
    const fake = fakeIndexingApi();
    const controller = createIndexingController({
      ...fake.api,
      listRoots: () => Promise.reject(new Error("busy")),
    });
    await controller.refresh();
    assert.equal(controller.getState().rootsLoaded, false);
    assert.equal(controller.getState().error, "errors.status.refresh");
  });

  test("remove_root_tracks_in_flight_state_and_blocks_duplicate_calls", async () => {
    const fake = fakeIndexingApi();
    let finishRemove: (() => void) | null = null;
    const api = {
      ...fake.api,
      removeRoot(id: string) {
        return new Promise<void>((resolve) => {
          finishRemove = () => {
            void fake.api.removeRoot(id).then(resolve);
          };
        });
      },
    };
    const controller = createIndexingController(api);
    await controller.start();
    const root = controller.getState().roots[0];

    const first = controller.removeRoot(root);
    assert.deepEqual(controller.getState().removingRootIds, [root.id]);

    // Duplicate remove, watch toggle, and per-root reindex are ignored while in flight.
    await controller.removeRoot(root);
    await controller.setWatching(root);
    await controller.reindex(root.id);
    assert.equal(fake.lastCall("set_root_watching"), undefined);
    assert.equal(fake.lastCall("reindex"), undefined);

    assert.ok(finishRemove);
    (finishRemove as () => void)();
    await first;

    assert.deepEqual(controller.getState().removingRootIds, []);
    assert.equal(controller.getState().roots.length, 0);
    assert.equal(controller.getState().notice?.key, "folders.notice.removed");
    assert.equal(
      fake.calls.filter((call) => call.command === "remove_root").length,
      1,
    );
    controller.stop();
  });

  test("remove_root_failure_clears_removing_state_and_reports_error", async () => {
    const fake = fakeIndexingApi();
    const api = {
      ...fake.api,
      async removeRoot() {
        throw new Error("sqlite busy");
      },
    };
    const controller = createIndexingController(api);
    await controller.start();
    const root = controller.getState().roots[0];

    await controller.removeRoot(root);

    assert.deepEqual(controller.getState().removingRootIds, []);
    assert.equal(controller.getState().error, "errors.folders.remove");
    assert.equal(controller.getState().roots.length, 1);
    controller.stop();
  });
});
