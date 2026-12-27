// SPEC-0014-R35: lane counts and throughput, the reconcile state, Pause/Resume
// through `set_index_mode`, the engine's reply, and the temporary Full speed
// toggle that turns itself off and is never stored.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import { createElement } from "react";
import { screen } from "@testing-library/react";

import { createIndexingController } from "../../src/indexing/controller.ts";
import { FoldersView as FoldersScreen } from "../../src/indexing/FoldersView.tsx";
import { foldersView } from "../../src/indexing/folders.ts";
import { governorView } from "../../src/indexing/status.ts";
import type { LaneStatus } from "../../src/api/types.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import {
  fakeIndexingApi,
  sampleCapabilities,
  sampleGovernor,
  sampleHealth,
  sampleIndexView,
  sampleCoverage,
  sampleIndexStatus,
} from "./folders-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const catalog = en as Record<string, string>;

/** One lane with work in flight; each test adds what it is about. */
function workingLane(overrides: Partial<LaneStatus> = {}): LaneStatus {
  return {
    lane: "semantic",
    pending: 2,
    in_flight: 1,
    failed: 0,
    throughput_per_s: 3.25,
    eta_s: null,
    paused: null,
    ...overrides,
  };
}

/** The Folders screen over these lanes, and its lane cells in engine order. */
function renderLanes(lanes: LaneStatus[], locale: "en" | "pt" = "en") {
  const view = foldersView({
    roots: [],
    coverage: [],
    index: sampleIndexStatus({ lanes }),
    health: sampleHealth(),
    capabilities: sampleCapabilities(),
    provisioning: { assets: [], failure: null },
    pendingScope: null,
  });
  renderLocalized(
    createElement(FoldersScreen, {
      view,
      busy: false,
      onAdd: () => undefined,
      onRemove: () => undefined,
      onToggleWatch: () => undefined,
      onReindexRoot: () => undefined,
      onReindexAll: () => undefined,
      onPause: () => undefined,
      onResume: () => undefined,
      onFullSpeed: () => undefined,
    }),
    locale,
  );
  return {
    view,
    cells: Array.from(document.querySelectorAll(".lane-cell")),
  };
}

const HINTS = {
  en: {
    cpu: "This work runs on the processor (CPU). Settings > Diagnostics shows the model and the device.",
    gpu: "This work runs on the graphics processor (GPU). Settings > Diagnostics shows the model and the device.",
  },
  pt: {
    cpu: "Esta etapa roda no processador (CPU). O modelo e o dispositivo estão em Configurações > Diagnósticos.",
    gpu: "Esta etapa roda no processador gráfico (GPU). O modelo e o dispositivo estão em Configurações > Diagnósticos.",
  },
} as const;

describe("governor and lanes (SPEC-0014-R35)", () => {
  test("status polling backs off when idle and refreshes when shown", async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const fake = fakeIndexingApi();
    fake.setIndexView(
      sampleIndexView({ status: sampleIndexStatus({ lanes: [] }) }),
    );
    const visibility = document.createDocumentFragment();
    let hidden = false;
    let reads = 0;
    const controller = createIndexingController(
      {
        ...fake.api,
        getStatus: () => {
          reads += 1;
          return fake.api.getStatus();
        },
      },
      {
        visibility: {
          get hidden() {
            return hidden;
          },
          addEventListener: visibility.addEventListener.bind(visibility),
          removeEventListener: visibility.removeEventListener.bind(visibility),
        },
      },
    );
    await controller.start();
    assert.equal(reads, 1);
    t.mock.timers.tick(2_000);
    assert.equal(reads, 1);
    hidden = true;
    visibility.dispatchEvent(new Event("visibilitychange"));
    t.mock.timers.tick(30_000);
    assert.equal(reads, 1);
    hidden = false;
    visibility.dispatchEvent(new Event("visibilitychange"));
    assert.equal(reads, 2);
    controller.stop();
  });

  test("status_is_polled_often_while_counting", async (t) => {
    // SPEC-0014-R32: the end of the count sends no event, so an idle index
    // would keep saying "counting" until the slow poll.
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const fake = fakeIndexingApi();
    fake.setIndexView(
      sampleIndexView({
        status: sampleIndexStatus({ lanes: [] }),
        coverage: [sampleCoverage({ counting: true })],
      }),
    );
    let reads = 0;
    const controller = createIndexingController(
      {
        ...fake.api,
        getStatus: () => {
          reads += 1;
          return fake.api.getStatus();
        },
      },
      {
        visibility: {
          hidden: false,
          addEventListener: () => undefined,
          removeEventListener: () => undefined,
        },
      },
    );
    await controller.start();
    assert.equal(reads, 1);
    t.mock.timers.tick(2_000);
    assert.equal(reads, 2);
    controller.stop();
  });

  test("lane_status_renders_pending_and_throughput", () => {
    // SPEC-0014-R35: one row per engine lane with its exact counts, its
    // throughput, and a localized paused reason when the engine reports one.
    const view = governorView(
      sampleIndexStatus({
        lanes: [
          {
            lane: "fast",
            pending: 4,
            in_flight: 1,
            failed: 0,
            throughput_per_s: 12.5,
            eta_s: null,
            paused: "user_paused",
          },
          {
            lane: "semantic",
            pending: 0,
            in_flight: 2,
            failed: 3,
            throughput_per_s: 3.25,
            eta_s: null,
            paused: null,
          },
          {
            lane: "visual",
            pending: 0,
            in_flight: 0,
            failed: 0,
            throughput_per_s: 0,
            eta_s: null,
            paused: "not-a-reason",
          },
        ],
        reconcile: { walking: { scanned: 9 } },
      }),
    );
    assert.deepEqual(
      view.lanes.map((lane) => lane.lane),
      ["fast", "semantic", "visual"],
    );
    assert.equal(view.lanes[0].pending, 4);
    assert.equal(view.lanes[0].inFlight, 1);
    assert.equal(view.lanes[0].throughputPerSecond, 12.5);
    assert.equal(view.lanes[0].pausedKey, "folders.pause.userPaused");
    assert.equal(view.lanes[1].failed, 3);
    assert.equal(view.lanes[1].pausedKey, null);
    // An unknown reason is localized generically, never echoed.
    assert.equal(view.lanes[2].pausedKey, "folders.pause.unknown");
    assert.equal(view.reconcile.state, "walking");
    assert.equal(view.reconcile.scanned, 9);
  });

  // SPEC-0014-R102: laneView maps the engine's OCR and embedding counts into
  // the view, and a malformed row is hidden rather than rendered.
  test("lane_view_maps_ocr_and_embedding_activity", () => {
    const view = governorView(
      sampleIndexStatus({
        lanes: [
          {
            lane: "semantic",
            pending: 2,
            in_flight: 1,
            failed: 0,
            throughput_per_s: 3.25,
            eta_s: null,
            paused: null,
            activity: { stage: "ocr", page: 3, total_pages: 120 },
          },
          {
            lane: "fast",
            pending: 1,
            in_flight: 1,
            failed: 0,
            throughput_per_s: 8,
            eta_s: null,
            paused: null,
            activity: { stage: "embedding", done: 4, total: 9 },
          },
          {
            lane: "visual",
            pending: 0,
            in_flight: 1,
            failed: 0,
            throughput_per_s: 0,
            eta_s: null,
            paused: null,
            activity: { stage: "ocr", page: 0, total_pages: 0 },
          },
        ],
      }),
    );
    assert.deepEqual(view.lanes[0].activity, {
      stage: "ocr",
      page: 3,
      total: 120,
    });
    assert.deepEqual(view.lanes[1].activity, {
      stage: "embedding",
      done: 4,
      total: 9,
    });
    assert.equal(view.lanes[2].activity, null, "malformed counts are hidden");
  });

  // SPEC-0014-R102: the Folders secondary line names the OCR page while the
  // engine's real throughput stays visible above it.
  test("lane_activity_line_keeps_the_engine_rate", () => {
    const view = foldersView({
      roots: [],
      coverage: [],
      index: sampleIndexStatus({
        lanes: [
          {
            lane: "semantic",
            pending: 2,
            in_flight: 1,
            failed: 0,
            throughput_per_s: 3.25,
            eta_s: null,
            paused: null,
            activity: { stage: "ocr", page: 3, total_pages: 120 },
          },
        ],
      }),
      health: sampleHealth(),
      capabilities: sampleCapabilities(),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });
    const rendered = renderLocalized(
      createElement(FoldersScreen, {
        view,
        busy: false,
        onAdd: () => undefined,
        onRemove: () => undefined,
        onToggleWatch: () => undefined,
        onReindexRoot: () => undefined,
        onReindexAll: () => undefined,
        onPause: () => undefined,
        onResume: () => undefined,
        onFullSpeed: () => undefined,
      }),
    );
    const cell = document.querySelector(".lane-cell");
    assert.ok(cell, "the semantic lane cell renders");
    assert.equal(
      cell.querySelector(".lane-activity")?.textContent,
      "Running OCR — page 3 of 120",
    );
    assert.match(
      cell.querySelector(".lane-throughput")?.textContent ?? "",
      /3\.3\/s/,
      "the engine's throughput is not replaced by the activity line",
    );
    rendered.unmount();
    resetDom();
  });

  // SPEC-0014-R149
  test("lane_badge_names_the_processor", () => {
    for (const locale of ["en", "pt"] as const) {
      const { cells } = renderLanes(
        [
          workingLane({ lane: "fast", processor: "cpu" }),
          workingLane({
            processor: "gpu",
            activity: { stage: "embedding", done: 40, total: 120 },
          }),
        ],
        locale,
      );
      try {
        for (const [index, processor, label] of [
          [0, "cpu", "CPU"],
          [1, "gpu", "GPU"],
        ] as const) {
          const badges = cells[index].querySelectorAll(".lane-processor");
          assert.equal(badges.length, 1, `${locale}: one badge per card`);
          assert.equal(badges[0].className, `lane-processor ${processor}`);
          const word = badges[0].querySelector('[aria-hidden="true"]');
          assert.equal(word?.textContent, label);
          assert.equal(word?.getAttribute("title"), HINTS[locale][processor]);
        }
        assert.deepEqual(
          Array.from(
            cells[1].querySelector(".lane-work")?.children ?? [],
            (child) => child.className,
          ),
          ["lane-activity", "lane-processor gpu"],
          "the badge follows the activity text",
        );
      } finally {
        resetDom();
      }
    }
  });

  // SPEC-0014-R149
  test("no_badge_without_a_processor", () => {
    const { view, cells } = renderLanes([
      workingLane({ lane: "fast" }),
      workingLane({
        processor: null,
        activity: { stage: "embedding", done: 40, total: 120 },
      }),
    ]);
    try {
      assert.deepEqual(
        view.governor.lanes.map((lane) => lane.processor),
        [null, null],
      );
      assert.equal(document.querySelector(".lane-processor"), null);
      // With neither an activity nor a processor there is no line at all.
      assert.equal(cells[0].querySelector(".lane-work"), null);
      assert.equal(
        cells[1].querySelector(".lane-work")?.textContent,
        "Embedding passages — 40 of 120",
      );
    } finally {
      resetDom();
    }
  });

  // SPEC-0014-R149
  test("an_unknown_processor_has_no_badge", () => {
    for (const value of ["npu", "GPU", "", "toString", 1, {}]) {
      const { view } = renderLanes([
        workingLane({
          processor: value as unknown as LaneStatus["processor"],
        }),
      ]);
      try {
        const name = JSON.stringify(value);
        assert.equal(view.governor.lanes[0].processor, null, name);
        assert.equal(document.querySelector(".lane-processor"), null, name);
        assert.equal(document.querySelector(".lane-work"), null, name);
      } finally {
        resetDom();
      }
    }
  });

  // SPEC-0014-R149
  test("the_badge_stands_alone_without_an_activity", () => {
    const { cells } = renderLanes([
      workingLane({ lane: "fast", processor: "cpu", eta_s: 120 }),
    ]);
    try {
      assert.equal(cells[0].querySelector(".lane-activity"), null);
      const line = cells[0].querySelector(".lane-work");
      assert.equal(line?.children.length, 1);
      assert.ok(line?.firstElementChild?.matches(".lane-processor"));
      // In the place of the activity line: after the rate, before the estimate.
      assert.ok(line?.previousElementSibling?.matches(".lane-throughput"));
      assert.ok(line?.nextElementSibling?.matches(".lane-eta"));
    } finally {
      resetDom();
    }
  });

  // SPEC-0014-R149
  test("the_badge_says_its_sentence_to_a_screen_reader", () => {
    for (const locale of ["en", "pt"] as const) {
      for (const processor of ["cpu", "gpu"] as const) {
        renderLanes([workingLane({ processor })], locale);
        try {
          const badge = document.querySelector(".lane-processor");
          assert.ok(badge, "the badge renders");
          assert.equal(
            badge.querySelector(".sr-only")?.textContent,
            HINTS[locale][processor],
          );
          assert.equal(
            badge.querySelector('[aria-hidden="true"]')?.textContent,
            processor.toUpperCase(),
          );
          // A label, never a control.
          assert.equal(badge.closest("button, a"), null);
          assert.equal(badge.querySelector("button, a, [tabindex]"), null);
        } finally {
          resetDom();
        }
      }
    }
  });

  test("pause_and_resume_call_set_index_mode", async () => {
    // SPEC-0014-R35: Pause sends `paused`; Resume returns to `default`, never
    // to the temporary full speed.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await controller.start();

    await controller.pause();
    assert.deepEqual(fake.lastCall("set_index_mode")?.args, { mode: "paused" });

    await controller.resume();
    assert.deepEqual(fake.lastCall("set_index_mode")?.args, {
      mode: "default",
    });
    controller.stop();
  });

  test("mode_control_shows_the_engine_reply", async () => {
    // SPEC-0014-R35: the control renders the returned `GovernorStatus`, so a
    // refusal (for example on battery) is visible instead of an optimistic
    // toggle.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await controller.start();

    fake.setModeReply(
      sampleGovernor({ mode: "full_speed", reason: "user", power: "ac" }),
    );
    await controller.toggleFullSpeed();
    let view = governorView(
      controller.getState().index?.status ?? null,
      controller.getState().governor,
    );
    assert.equal(view.mode, "full_speed");
    assert.equal(view.fullSpeedActive, true);

    // The engine answers another mode: show that answer, not the request.
    fake.setModeReply(
      sampleGovernor({ mode: "default", reason: "backlog_drained" }),
    );
    await controller.toggleFullSpeed();
    view = governorView(
      controller.getState().index?.status ?? null,
      controller.getState().governor,
    );
    assert.equal(view.mode, "default");
    assert.equal(view.fullSpeedActive, false);
    controller.stop();
  });

  test("full_speed_toggle_requests_default_when_active", async () => {
    // SPEC-0014-R35: Full speed is a toggle. From another mode it asks the
    // engine for `full_speed`; while the engine reports `full_speed`, the same
    // control asks for `default`, so a user at a busy CPU can go back without
    // waiting for the backlog to drain or unplugging the charger.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await controller.start();

    fake.setModeReply(sampleGovernor({ mode: "full_speed" }));
    await controller.toggleFullSpeed();
    assert.deepEqual(fake.lastCall("set_index_mode")?.args, {
      mode: "full_speed",
    });

    fake.setModeReply(sampleGovernor({ mode: "default" }));
    await controller.toggleFullSpeed();
    assert.deepEqual(fake.lastCall("set_index_mode")?.args, {
      mode: "default",
    });
    controller.stop();
  });

  test("full_speed_toggle_stays_enabled_while_active", () => {
    // SPEC-0014-R35: the control is a pressed toggle, never a disabled button,
    // so the way back to the default speed is always reachable.
    const view = foldersView({
      roots: [],
      coverage: [],
      index: sampleIndexStatus({
        governor: sampleGovernor({ mode: "full_speed" }),
      }),
      health: sampleHealth(),
      capabilities: sampleCapabilities(),
      provisioning: { assets: [], failure: null },
      pendingScope: null,
    });
    let presses = 0;
    renderLocalized(
      createElement(FoldersScreen, {
        view,
        busy: false,
        onAdd: () => undefined,
        onRemove: () => undefined,
        onToggleWatch: () => undefined,
        onReindexRoot: () => undefined,
        onReindexAll: () => undefined,
        onPause: () => undefined,
        onResume: () => undefined,
        onFullSpeed: () => {
          presses += 1;
        },
      }),
    );
    const toggle = screen.getByRole("button", {
      name: catalog["folders.governor.action.fullSpeed"],
    });
    assert.equal(toggle.getAttribute("aria-pressed"), "true");
    assert.equal(toggle.hasAttribute("disabled"), false, "not disabled");
    toggle.click();
    assert.equal(presses, 1, "the pressed toggle dispatches its action");
    resetDom();
  });

  test("indexing_controls_offer_pause_and_resume_without_cancel", () => {
    // SPEC-0014-R35: active indexing offers Pause or Resume in both locales.
    for (const [locale, messages, cancelLabel] of [
      ["en", en, "Cancel indexing"],
      ["pt", pt, "Cancelar indexação"],
    ] as const) {
      for (const mode of ["default", "paused"] as const) {
        const action = mode === "paused" ? "resume" : "pause";
        const calls: string[] = [];
        renderLocalized(
          createElement(FoldersScreen, {
            view: foldersView({
              roots: [],
              coverage: [],
              index: sampleIndexStatus({ governor: sampleGovernor({ mode }) }),
              health: sampleHealth({ indexing: true }),
              capabilities: sampleCapabilities(),
              provisioning: { assets: [], failure: null },
              pendingScope: null,
            }),
            busy: false,
            onAdd: () => undefined,
            onRemove: () => undefined,
            onToggleWatch: () => undefined,
            onReindexRoot: () => undefined,
            onReindexAll: () => undefined,
            onPause: () => calls.push("pause"),
            onResume: () => calls.push("resume"),
            onFullSpeed: () => undefined,
          }),
          locale,
        );

        try {
          assert.ok(
            !screen.queryByRole("button", { name: cancelLabel }),
            cancelLabel,
          );
          screen
            .getByRole("button", {
              name: messages[`folders.governor.action.${action}`],
            })
            .click();
          assert.deepEqual(calls, [action]);
        } finally {
          resetDom();
        }
      }
    }
  });

  test("full_speed_is_shown_only_while_the_engine_reports_it", () => {
    // SPEC-0014-R35: `full_speed` is active only for that exact engine value;
    // an unknown or default mode never shows it as active.
    for (const mode of ["default", "paused", "not-a-mode"]) {
      const view = governorView(
        sampleIndexStatus({ governor: sampleGovernor({ mode }) }),
      );
      assert.equal(view.fullSpeedActive, false, `${mode} is not full speed`);
    }
    const active = governorView(
      sampleIndexStatus({ governor: sampleGovernor({ mode: "full_speed" }) }),
    );
    assert.equal(active.fullSpeedActive, true);
  });

  test("mode_change_event_reverts_the_control", async () => {
    // SPEC-0014-R35: a `ModeChanged` reporting another mode reverts the
    // control without a new command.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api);
    await controller.start();
    fake.setModeReply(sampleGovernor({ mode: "full_speed" }));
    await controller.toggleFullSpeed();
    assert.equal(
      governorView(
        controller.getState().index?.status ?? null,
        controller.getState().governor,
      ).fullSpeedActive,
      true,
    );

    fake.emitIndexEvent({
      mode_changed: {
        status: sampleGovernor({ mode: "default", reason: "power_lost" }),
        reason: "power_lost",
      },
    });
    const view = governorView(
      controller.getState().index?.status ?? null,
      controller.getState().governor,
    );
    assert.equal(view.mode, "default");
    assert.equal(view.fullSpeedActive, false);
    controller.stop();
  });

  test("full_speed_is_never_persisted", () => {
    // SPEC-0014-R35: the mode lives only in the engine's reply; the indexing
    // modules touch no storage and define no preference key.
    const sources = [
      "src/indexing/controller.ts",
      "src/indexing/status.ts",
      "src/indexing/folders.ts",
    ].map((file) => readFileSync(join(desktop, file), "utf8"));
    for (const [index, source] of sources.entries()) {
      assert.equal(
        /localStorage|sessionStorage|\bpreferenceStore\b|seeky\.[a-z]/i.test(
          source,
        ),
        false,
        `${sources[index]} stores no mode`,
      );
    }
  });

  test("full_speed_on_battery_is_stated", () => {
    // SPEC-0014-R35: while on battery the condition is stated, distinctly when
    // full speed is running.
    const fullSpeed = governorView(
      sampleIndexStatus({
        governor: sampleGovernor({ mode: "full_speed", power: "battery" }),
      }),
    );
    assert.equal(fullSpeed.onBattery, true);
    assert.equal(
      fullSpeed.batteryNoteKey,
      "folders.governor.note.fullSpeedBattery",
    );

    const normal = governorView(
      sampleIndexStatus({
        governor: sampleGovernor({ mode: "default", power: "battery" }),
      }),
    );
    assert.equal(normal.batteryNoteKey, "folders.governor.note.battery");

    const ac = governorView(
      sampleIndexStatus({
        governor: sampleGovernor({ mode: "full_speed", power: "ac" }),
      }),
    );
    assert.equal(ac.onBattery, false);
    assert.equal(ac.batteryNoteKey, null);
  });

  test("job_finished_and_backlog_drained_refresh_status_live", async (t) => {
    // The clock stands still, so a slow computer opens no second window.
    t.mock.timers.enable({ apis: ["setTimeout", "Date"] });
    const answered = () => new Promise((resolve) => setImmediate(resolve));
    // Regression: resumed semantic indexing and watcher jobs must update
    // lane counts and coverage automatically from `index-event` without
    // requiring the user to click Reindex.
    const fake = fakeIndexingApi();
    const controller = createIndexingController(fake.api, {
      refreshIntervalMs: 10,
    });
    await controller.start();

    const initialCalls = fake.calls.filter(
      (call) => call.command === "get_index_status",
    ).length;
    assert.equal(initialCalls, 1);

    // Update the fake engine snapshot to simulate semantic progress.
    fake.setIndexView({
      status: sampleIndexStatus({
        lanes: [
          {
            lane: "fast",
            pending: 0,
            in_flight: 0,
            failed: 0,
            throughput_per_s: 0,
            eta_s: null,
            paused: null,
          },
          {
            lane: "semantic",
            pending: 5,
            in_flight: 1,
            failed: 0,
            throughput_per_s: 4.5,
            eta_s: 1,
            paused: null,
          },
          {
            lane: "visual",
            pending: 0,
            in_flight: 0,
            failed: 0,
            throughput_per_s: 0,
            eta_s: null,
            paused: null,
          },
        ],
      }),
      coverage: [
        {
          root_id: "root-1",
          generation_id: 7,
          passages_total: 1000,
          passages_embedded: 600,
          coverage: 0.6,
        },
      ],
    });

    // Rapid burst of job_finished events is coalesced into a throttled refresh.
    fake.emitIndexEvent({ job_finished: { lane: "semantic", outcome: {} } });
    fake.emitIndexEvent({ job_finished: { lane: "semantic", outcome: {} } });
    fake.emitIndexEvent({ job_finished: { lane: "semantic", outcome: {} } });
    t.mock.timers.tick(10);
    await answered();

    assert.equal(
      controller.getState().index?.coverage[0].passages_embedded,
      600,
    );
    const afterBurst = fake.calls.filter(
      (call) => call.command === "get_index_status",
    ).length;
    assert.equal(afterBurst, 2, "burst coalesced to a single refresh");

    // `backlog_drained` refreshes immediately without waiting for throttle.
    fake.setIndexView({
      status: sampleIndexStatus({
        lanes: [
          {
            lane: "fast",
            pending: 0,
            in_flight: 0,
            failed: 0,
            throughput_per_s: 0,
            eta_s: null,
            paused: null,
          },
          {
            lane: "semantic",
            pending: 0,
            in_flight: 0,
            failed: 0,
            throughput_per_s: 0,
            eta_s: null,
            paused: null,
          },
          {
            lane: "visual",
            pending: 0,
            in_flight: 0,
            failed: 0,
            throughput_per_s: 0,
            eta_s: null,
            paused: null,
          },
        ],
      }),
      coverage: [
        {
          root_id: "root-1",
          generation_id: 7,
          passages_total: 1000,
          passages_embedded: 1000,
          coverage: 1.0,
        },
      ],
    });
    fake.emitIndexEvent({ backlog_drained: { lane: "semantic" } });
    await answered();

    assert.equal(
      controller.getState().index?.coverage[0].passages_embedded,
      1000,
    );
    assert.equal(controller.getState().index?.status.lanes[1].pending, 0);
    controller.stop();
  });
});
