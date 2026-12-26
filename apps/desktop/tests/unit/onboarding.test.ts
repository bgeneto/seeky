// The first-run welcome tour and its single download figure (ADR-0018): one
// bar for the whole default set, a tour the user can always close, and search
// tips taken only from the catalogs.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { createElement } from "react";
import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { Onboarding } from "../../src/onboarding/Onboarding.tsx";
import {
  SEARCH_TIPS,
  calibrateOffered,
  calibrateView,
  downloadView,
  onboardingDue,
  onboardingSteps,
  webgpuMeasured,
  type DownloadView,
  type OnboardingStep,
} from "../../src/onboarding/onboarding.ts";
import type {
  ComponentRoutingEntry,
  GpuInfo,
  ProviderBenchmarkReport,
  ProviderDiagnostics,
  ProviderId,
} from "../../src/api/types.ts";
import type { MessageKey } from "../../src/i18n/messages.ts";
import type { FirstRunPlanView } from "../../src/provisioning/first-run.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { I18nProvider } from "../../src/i18n/I18nProvider.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

const catalog = en as Record<string, string>;

function plan(downloadBytes: number): FirstRunPlanView {
  return {
    manifestId: "stable",
    rows: [],
    downloadCount: downloadBytes > 0 ? 2 : 0,
    downloadBytes,
    complete: downloadBytes === 0,
    skipped: [],
  };
}

function webgpuPlan(coreInstalled: boolean, gpuInstalled: boolean) {
  const rows = [
    {
      id: "core",
      classKey: "provisioning.firstRun.class.embeddingModel" as MessageKey,
      version: "1",
      spdx: "MIT",
      bytes: 185,
      installed: coreInstalled,
    },
    {
      id: "gpu",
      classKey: "provisioning.firstRun.class.executionProvider" as MessageKey,
      version: "1",
      spdx: "MIT",
      bytes: 42,
      installed: gpuInstalled,
    },
  ];
  const missing = rows.filter((row) => !row.installed);
  return {
    manifestId: "stable",
    rows,
    downloadCount: missing.length,
    downloadBytes: missing.reduce((sum, row) => sum + row.bytes, 0),
    complete: missing.length === 0,
    skipped: [],
  } satisfies FirstRunPlanView;
}

const idle: DownloadView = {
  ready: false,
  busy: false,
  received: 0,
  total: 1000,
  coreBytes: 1000,
  coreReceived: 0,
  webgpuBytes: null,
  webgpuReceived: 0,
  webgpu: "none",
  percent: null,
  errorKey: null,
};

describe("single download figure", () => {
  test("assets_sum_into_one_progress_value", () => {
    const view = downloadView({
      plan: plan(1000),
      busy: true,
      errorKey: null,
      provisioning: {
        assets: [
          {
            id: "a",
            state: "installed",
            received: 0,
            total: 600,
            percent: null,
          },
          {
            id: "b",
            state: "downloading",
            received: 100,
            total: 400,
            percent: 25,
          },
        ],
        failure: null,
      },
    });
    assert.equal(view.received, 700);
    assert.equal(view.total, 1000);
    assert.equal(view.percent, 70);
    assert.equal(view.ready, false);
  });

  test("a_complete_plan_is_ready_and_shows_no_bar", () => {
    const view = downloadView({
      plan: plan(0),
      busy: false,
      errorKey: null,
      provisioning: { assets: [], failure: null },
    });
    assert.equal(view.ready, true);
    assert.equal(view.percent, null);
  });

  test("a_provisioning_failure_becomes_the_error", () => {
    const view = downloadView({
      plan: plan(1000),
      busy: false,
      errorKey: null,
      provisioning: {
        assets: [],
        failure: { kind: "offline", key: "provisioning.error.offline" },
      },
    });
    assert.equal(view.errorKey, "provisioning.error.offline");
  });

  test("the_bar_counts_the_webgpu_pack_with_the_search_set", () => {
    // The engine budgets only the search set (185); the WebGPU companion (42)
    // follows as its own operation, and the one bar covers both (ADR-0073).
    const started = downloadView({
      plan: webgpuPlan(false, false),
      busy: true,
      errorKey: null,
      provisioning: { assets: [], total: 185, failure: null },
    });
    assert.equal(started.total, 227);
    assert.equal(started.coreBytes, 185);
    assert.equal(started.webgpuBytes, 42);

    const midway = downloadView({
      plan: webgpuPlan(false, false),
      busy: true,
      errorKey: null,
      provisioning: {
        total: 185,
        failure: null,
        assets: [
          {
            id: "core",
            state: "installed",
            received: 185,
            total: 185,
            percent: 100,
          },
          {
            id: "gpu",
            state: "downloading",
            received: 21,
            total: 42,
            percent: 50,
          },
        ],
      },
    });
    assert.equal(midway.total, 227);
    assert.equal(midway.received, 206);
    assert.equal(midway.coreReceived, 185);
    assert.equal(midway.webgpuReceived, 21);
    assert.equal(midway.percent, 90);
    assert.equal(midway.ready, false);
  });

  test("the_webgpu_pack_state_follows_the_plan", () => {
    const view = (core: boolean, gpu: boolean) =>
      downloadView({
        plan: webgpuPlan(core, gpu),
        busy: false,
        errorKey: null,
        provisioning: { assets: [], failure: null },
      });
    const both = view(true, true);
    assert.equal(both.ready, true);
    assert.equal(both.webgpu, "installed");
    // A WebGPU install that did not land never holds back semantic search.
    const cpuOnly = view(true, false);
    assert.equal(cpuOnly.ready, true);
    assert.equal(cpuOnly.webgpu, "missing");
    assert.equal(cpuOnly.total, 42);
    assert.equal(view(false, false).ready, false);
    assert.equal(
      downloadView({
        plan: plan(0),
        busy: false,
        errorKey: null,
        provisioning: { assets: [], failure: null },
      }).webgpu,
      "none",
    );
  });

  test("the_tour_is_due_until_it_is_done", () => {
    assert.equal(onboardingDue(null), true);
    assert.equal(onboardingDue("done"), false);
  });

  test("every_tip_exists_in_both_catalogs", () => {
    for (const tip of SEARCH_TIPS) {
      for (const locale of [en, pt] as Record<string, string>[]) {
        assert.equal(typeof locale[tip.example], "string", tip.example);
        assert.equal(typeof locale[tip.description], "string");
      }
    }
  });
});

describe("welcome tour", () => {
  afterEach(resetDom);

  function mount(
    download: DownloadView,
    calls: string[],
    initialStep?: OnboardingStep,
  ) {
    renderLocalized(
      createElement(Onboarding, {
        initialStep,
        download,
        downloadAvailable: true,
        folderCount: 0,
        calibrate: false,
        benchmark: { running: false, report: null, error: null },
        onCalibrate: () => calls.push("calibrate"),
        onDownload: () => calls.push("download"),
        onAddFolder: () => calls.push("folder"),
        onClose: () => calls.push("close"),
      }),
    );
  }

  test("tour_walks_to_one_download_button", async () => {
    const calls: string[] = [];
    mount(idle, calls);
    assert.ok(screen.getByRole("dialog"));
    assert.ok(screen.getByText(catalog["search.tour.welcome.title"]));
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", { name: catalog["search.tour.action.next"] }),
    );
    assert.ok(screen.getByText(catalog["search.tour.tips.ext.example"]));
    assert.ok(screen.getByText(catalog["search.tour.tips.chips"]));
    await user.click(
      screen.getByRole("button", { name: catalog["search.tour.action.next"] }),
    );
    const downloads = screen.getAllByRole("button", {
      name: catalog["search.tour.download.action"],
    });
    assert.equal(downloads.length, 1, "exactly one download button");
    await user.click(downloads[0]);
    assert.deepEqual(calls, ["download"]);
  });

  test("a_running_download_shows_one_progress_bar", () => {
    mount({ ...idle, busy: true, received: 250, percent: 25 }, [], "download");
    const bars = screen.getAllByRole("progressbar");
    assert.equal(bars.length, 1);
    assert.equal(bars[0].getAttribute("aria-valuenow"), "25");
  });

  test("the_bar_marks_preparation_and_finishing_separately", () => {
    mount({ ...idle, busy: true }, [], "download");
    assert.equal(
      screen.getByRole("progressbar").hasAttribute("aria-valuenow"),
      false,
    );
    assert.ok(
      screen
        .getByRole("status")
        .textContent?.includes(
          catalog["provisioning.download.state.preparing"],
        ),
    );
    resetDom();
    mount(
      { ...idle, busy: true, received: 1000, percent: 100 },
      [],
      "download",
    );
    assert.equal(
      screen.getByRole("progressbar").getAttribute("aria-valuenow"),
      "100",
    );
    assert.ok(
      screen
        .getByRole("status")
        .textContent?.includes(
          catalog["provisioning.download.state.finalizing"],
        ),
    );
  });

  test("escape_and_finish_close_the_tour", async () => {
    const calls: string[] = [];
    mount(idle, calls, "folder");
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", {
        name: catalog["search.tour.action.finish"],
      }),
    );
    await user.keyboard("{Escape}");
    assert.deepEqual(calls, ["close", "close"]);
  });
});

// ADR-0073, plan S6.3: the tour calibrates the machine once the assets are
// there, between the download and the first folder. Auto-start (D3), but the
// step is always skippable and never blocks the tour (ADR-0018, P1).
describe("hardware calibration step (ADR-0073)", () => {
  afterEach(resetDom);

  const CPU: ProviderId = {
    kind: "cpu",
    supplier: "native",
    device_index: 0,
  };
  const WEBGPU: ProviderId = {
    kind: "webgpu",
    supplier: "native",
    device_index: 0,
  };
  const RTX_3090: GpuInfo = {
    vendor: "nvidia",
    is_discrete: true,
    device_index: 0,
    device_name: "NVIDIA GeForce RTX 3090",
    driver_version: null,
  };
  const ROUTING: ComponentRoutingEntry[] = [
    {
      role: "query_embedding",
      status: "active",
      model_id: "bekko-a8m",
      variant_id: "int8",
      provider: CPU,
      gpu_device: null,
    },
    {
      role: "indexing_embedding",
      status: "active",
      model_id: "bekko-a8m",
      variant_id: "int8",
      provider: WEBGPU,
      gpu_device: RTX_3090,
    },
    {
      role: "reranking",
      status: "disabled",
      model_id: "hs-rerank-1",
      variant_id: "int8",
      provider: null,
      gpu_device: null,
    },
    {
      role: "ocr",
      status: "ready",
      model_id: "ppocrv6-tiny",
      variant_id: "fp32",
      provider: CPU,
      gpu_device: null,
    },
  ];

  function report(): ProviderBenchmarkReport {
    return {
      winner: "web_gpu",
      weighted_speedup: 2.1,
      elapsed_ms: 900,
      embedder_winners: { query: "cpu", indexing: "web_gpu" },
      gpu_device: RTX_3090,
      routing: ROUTING,
      components: [
        {
          component: "embedder",
          weight: 0.8,
          cpu: { median_ms: 340, samples: 5, capped: false },
          webgpu: { median_ms: 160, samples: 5, capped: false },
          speedup_ratio: 2.1,
          winner: "web_gpu",
          model_id: "bekko-a8m",
        },
        {
          component: "ocr",
          weight: 0.2,
          cpu: { median_ms: 112, samples: 5, capped: false },
          webgpu: { median_ms: 112, samples: 5, capped: false },
          speedup_ratio: 1,
          winner: "tie",
          model_id: "ppocrv6-tiny",
        },
      ],
    };
  }

  const ready: DownloadView = {
    ready: true,
    busy: false,
    received: 0,
    total: 0,
    coreBytes: 0,
    webgpuBytes: null,
    percent: null,
    errorKey: null,
  };

  function mountCalibrate(options: {
    calls?: string[];
    download?: DownloadView;
    initialStep?: OnboardingStep;
    calibrate?: boolean;
    running?: boolean;
    report?: ProviderBenchmarkReport | null;
    error?: MessageKey | null;
    onSkipCalibration?: () => void;
  }) {
    const calls = options.calls ?? [];
    renderLocalized(
      createElement(Onboarding, {
        initialStep: options.initialStep ?? "calibrate",
        download: options.download ?? ready,
        downloadAvailable: true,
        folderCount: 0,
        calibrate: options.calibrate ?? true,
        benchmark: {
          running: options.running ?? false,
          report: options.report ?? null,
          error: options.error ?? null,
        },
        onCalibrate: () => calls.push("calibrate"),
        onSkipCalibration:
          options.onSkipCalibration ?? (() => calls.push("skip")),
        onDownload: () => calls.push("download"),
        onAddFolder: () => calls.push("folder"),
        onClose: () => calls.push("close"),
      }),
    );
    return calls;
  }

  test("onboarding_inserts_calibrate_step_between_download_and_folder_when_gpu_unmeasured", async () => {
    assert.deepEqual(
      onboardingSteps(true),
      ["welcome", "search", "download", "calibrate", "folder"],
      "the calibrate step sits between the download and the first folder",
    );
    assert.equal(
      calibrateOffered({
        availableBackends: ["cpu", "webgpu"],
        webgpuInstalled: true,
        measured: false,
      }),
      true,
      "a supported GPU with the pack installed and no measurement calibrates",
    );

    mountCalibrate({ initialStep: "download" });
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", { name: catalog["search.tour.action.next"] }),
    );
    assert.ok(
      screen.getByText(catalog["search.tour.calibrate.title"]),
      "the download step leads to calibrate",
    );
    await user.click(
      screen.getByRole("button", { name: catalog["search.tour.action.next"] }),
    );
    assert.ok(
      screen.getByText(catalog["search.tour.folder.title"]),
      "calibrate leads to the first folder",
    );
  });

  test("onboarding_skips_calibrate_step_on_cpu_only_or_already_measured_host", async () => {
    assert.equal(
      calibrateOffered({
        availableBackends: ["cpu"],
        webgpuInstalled: true,
        measured: false,
      }),
      false,
      "a CPU-only host has nothing to calibrate",
    );
    assert.equal(
      calibrateOffered({
        availableBackends: ["cpu", "webgpu"],
        webgpuInstalled: false,
        measured: false,
      }),
      false,
      "no installed WebGPU pack means no calibration",
    );
    // ADR-0073 decisions 7 and 9, SPEC-0014-R105: the engine answers whether a
    // measurement for this machine's current runtime tuple exists, and the tour
    // reads that. The event-based approximation is only the fallback for a
    // payload that predates the field.
    const measuredOnThisHost: ProviderDiagnostics = {
      schema_version: 2,
      events: [],
      measured_for_current_fingerprint: true,
    };
    assert.equal(
      calibrateOffered({
        availableBackends: ["cpu", "webgpu"],
        webgpuInstalled: true,
        measured: measuredOnThisHost.measured_for_current_fingerprint === true,
      }),
      false,
      "an existing measurement for the current tuple is not repeated",
    );
    assert.deepEqual(
      onboardingSteps(false),
      ["welcome", "search", "download", "folder"],
      "the step is omitted, not disabled",
    );

    // A measurement event observed from another fingerprint is not a
    // measurement of this host: the engine says unmeasured, so the step shows.
    const measuredElsewhere: ProviderDiagnostics = {
      schema_version: 2,
      events: [
        {
          provider_measured: {
            measurement: {
              schema_version: 1,
              provider: WEBGPU,
              workload: "query",
              model_revision: "r1",
              variant_id: "int8",
              ort_version: "1.20.0",
              device_fingerprint: "gpu-from-an-older-driver",
              driver_version: null,
              metric: { query_latency: { p50_us: 900, p95_us: 1100 } },
              peak_rss_bytes: null,
              energy: { microjoules_per_item: null },
              measured_at_unix_s: 1_700_000_000,
            },
          },
        },
      ],
      measured_for_current_fingerprint: false,
    };
    assert.equal(
      calibrateOffered({
        availableBackends: ["cpu", "webgpu"],
        webgpuInstalled: true,
        measured: measuredElsewhere.measured_for_current_fingerprint === true,
      }),
      true,
      "the engine's answer wins over an event from another tuple",
    );
    assert.equal(
      webgpuMeasured(measuredElsewhere, null),
      true,
      "which is exactly what the event approximation got wrong",
    );
    assert.equal(
      webgpuMeasured({ schema_version: 1, events: [] }, null),
      false,
      "no measurement means the host is unmeasured",
    );
    // A payload from a shell that predates the field falls back to the
    // approximation, so an older bundle keeps the tour it had.
    const olderPayload: ProviderDiagnostics = {
      schema_version: 2,
      events: measuredElsewhere.events,
    };
    assert.equal(
      olderPayload.measured_for_current_fingerprint ??
        webgpuMeasured(olderPayload, null),
      true,
      "a missing field keeps the event approximation",
    );

    const calls = mountCalibrate({
      calls: [],
      calibrate: false,
      initialStep: "download",
    });
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", { name: catalog["search.tour.action.next"] }),
    );
    assert.ok(screen.getByText(catalog["search.tour.folder.title"]));
    assert.equal(
      screen.queryByText(catalog["search.tour.calibrate.title"]),
      null,
      "a host that skips calibration never sees the step",
    );
    assert.deepEqual(calls, [], "and no speed test is started");
  });

  test("onboarding_calibrate_step_is_skippable_and_displays_per_role_combo", async () => {
    const base = {
      step: "calibrate" as const,
      downloadReady: true,
      started: false,
      running: false,
      report: null,
      error: null,
    };
    assert.equal(calibrateView(base).start, true, "arriving starts the check");
    assert.equal(calibrateView({ ...base, downloadReady: false }).start, false);
    assert.equal(calibrateView({ ...base, started: true }).start, false);
    assert.equal(calibrateView({ ...base, running: true }).start, false);
    assert.equal(calibrateView({ ...base, report: report() }).start, false);
    assert.equal(
      calibrateView({ ...base, error: "settings.benchmark.error" }).start,
      false,
      "a failed check is not restarted behind the user's back",
    );

    // D3: entering the step starts the check by itself, once.
    const calls = mountCalibrate({ calls: [] });
    assert.deepEqual(calls, ["calibrate"], "the check starts on entering");
    assert.ok(
      screen.getByText(catalog["search.tour.calibrate.starting"]),
      "the step states that it is starting while the engine reports nothing",
    );
    resetDom();

    // The assets are not there yet: the step waits instead of measuring.
    const unready = mountCalibrate({
      calls: [],
      download: { ...ready, ready: false },
    });
    assert.deepEqual(
      unready,
      [],
      "an unfinished download never starts a check",
    );
    assert.ok(
      screen.getByText(catalog["search.tour.calibrate.waiting"]),
      "and the step says what it is waiting for",
    );
    assert.ok(
      screen.getByRole("button", { name: catalog["search.tour.action.next"] }),
      "the tour is not blocked by the missing download either",
    );
    resetDom();

    // Running: one progress indicator, and Skip is offered at all times.
    mountCalibrate({ running: true });
    const progress = screen.getByRole("status");
    assert.equal(
      progress.textContent,
      catalog["settings.benchmark.running"],
      "the check states what it is doing",
    );
    assert.ok(
      progress.querySelector(".spinner"),
      "and shows a progress indicator",
    );
    assert.ok(
      screen.getByRole("button", {
        name: catalog["search.tour.calibrate.skip"],
      }),
      "Skip (use CPU) is offered while the check runs",
    );
    resetDom();

    // Done: capability-level per-role CPU/GPU summary, no model IDs or scores.
    mountCalibrate({ report: report() });
    assert.ok(screen.getByText(catalog["search.tour.calibrate.summaryTitle"]));
    assert.ok(
      screen.getByText("Query embedding: CPU"),
      "query embedding runs on the CPU",
    );
    assert.ok(
      screen.getByText("Indexing embedding: GPU"),
      "indexing embedding runs on the GPU",
    );
    assert.ok(
      screen.getByText("Reranking: Disabled"),
      "a disabled role is stated, not invented",
    );
    assert.ok(screen.getByText("OCR: CPU"), "OCR runs on the CPU");
    assert.equal(
      screen.queryByRole("button", {
        name: catalog["search.tour.calibrate.skip"],
      }),
      null,
      "Skip (use CPU) is hidden once calibration finishes",
    );

    // Skip discards calibration measurements and advances to the folder step.
    const skipped: string[] = [];
    resetDom();
    mountCalibrate({ calls: skipped, running: true });
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", {
        name: catalog["search.tour.calibrate.skip"],
      }),
    );
    assert.ok(
      screen.getByText(catalog["search.tour.folder.title"]),
      "Skip goes straight to the first folder",
    );
    assert.deepEqual(
      skipped,
      ["skip"],
      "Skip discards calibration and never closes the tour",
    );
  });

  test("onboarding_next_advances_to_folder_after_calibration_flips_measured_true", async () => {
    const props = {
      initialStep: "calibrate" as const,
      download: ready,
      downloadAvailable: true,
      folderCount: 0,
      calibrate: true,
      benchmark: { running: true, report: null, error: null },
      onCalibrate: () => undefined,
      onSkipCalibration: () => undefined,
      onDownload: () => undefined,
      onAddFolder: () => undefined,
      onClose: () => undefined,
    };
    const { rerender } = renderLocalized(createElement(Onboarding, props));
    // Calibration finishes: App.tsx sees measured=true so calibrate flips false
    // while Onboarding is still on step="calibrate".
    rerender(
      createElement(
        I18nProvider,
        null,
        createElement(Onboarding, {
          ...props,
          calibrate: false,
          benchmark: { running: false, report: report(), error: null },
        }),
      ),
    );
    assert.ok(
      screen.getByText(catalog["search.tour.calibrate.summaryTitle"]),
      "stays on calibrate summary after measured flips true",
    );
    assert.ok(
      screen.getByRole("button", { name: catalog["search.tour.action.back"] }),
      "Back stays visible on calibrate",
    );
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", { name: catalog["search.tour.action.next"] }),
    );
    assert.ok(
      screen.getByText(catalog["search.tour.folder.title"]),
      "Next advances cleanly to folder instead of jumping back to search",
    );
  });

  test("the_done_step_says_whether_gpu_acceleration_is_installed", () => {
    const view = (gpu: boolean) =>
      downloadView({
        plan: webgpuPlan(true, gpu),
        busy: false,
        errorKey: null,
        provisioning: { assets: [], failure: null },
      });
    mountCalibrate({
      initialStep: "download",
      download: view(true),
      calibrate: false,
    });
    assert.ok(
      screen.getByText(catalog["search.tour.download.webgpuInstalled"]),
    );
    resetDom();
    mountCalibrate({
      initialStep: "download",
      download: view(false),
      calibrate: false,
    });
    assert.ok(screen.getByText(catalog["search.tour.download.webgpuMissing"]));
  });

  test("onboarding_download_itemizes_webgpu_pack_and_bytes_before_start", () => {
    const withWebgpu: FirstRunPlanView = {
      manifestId: "stable",
      rows: [
        {
          id: "ort-cpu",
          classKey: "provisioning.firstRun.class.runtime",
          version: "1.0.0",
          spdx: "MIT",
          bytes: 30_000_000,
          installed: false,
        },
        {
          id: "bekko-a8m",
          classKey: "provisioning.firstRun.class.embeddingModel",
          version: "1.0.0",
          spdx: "Apache-2.0",
          bytes: 70_000_000,
          installed: false,
        },
        {
          id: "ort-webgpu",
          classKey: "provisioning.firstRun.class.executionProvider",
          version: "1.0.0",
          spdx: "MIT",
          bytes: 40_000_000,
          installed: false,
        },
      ],
      downloadCount: 3,
      downloadBytes: 140_000_000,
      complete: false,
      skipped: [],
    };
    const view = downloadView({
      plan: withWebgpu,
      busy: false,
      errorKey: null,
      provisioning: { assets: [], failure: null },
    });
    assert.equal(view.webgpuBytes, 40_000_000);
    assert.equal(view.coreBytes, 100_000_000);

    const cpuOnly = downloadView({
      plan: {
        ...withWebgpu,
        rows: withWebgpu.rows.slice(0, 2),
        downloadCount: 2,
        downloadBytes: 100_000_000,
      },
      busy: false,
      errorKey: null,
      provisioning: { assets: [], failure: null },
    });
    assert.equal(cpuOnly.webgpuBytes, null);
    assert.equal(cpuOnly.coreBytes, 100_000_000);

    mountCalibrate({
      initialStep: "download",
      download: view,
      calibrate: false,
    });
    assert.ok(
      screen.getByText(catalog["search.tour.download.itemWebgpu"]),
      "WebGPU pack is itemized before starting download",
    );
    assert.ok(
      screen.getAllByText(catalog["search.tour.download.itemCore"]).length >= 1,
      "core bundle is itemized alongside WebGPU",
    );
    assert.ok(
      screen.getByText("38 MB"),
      "WebGPU pack displays its own byte count",
    );
    assert.ok(
      screen.getByText("95 MB"),
      "core bundle displays its own byte count",
    );
  });

  test("onboarding_skip_calibration_discards_measurements_and_summary_is_capability_level", async () => {
    let discarded = 0;
    mountCalibrate({
      running: true,
      onSkipCalibration: () => {
        discarded += 1;
      },
    });
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", {
        name: catalog["search.tour.calibrate.skip"],
      }),
    );
    assert.equal(
      discarded,
      1,
      "Skip (use CPU) invokes discardCalibration before advancing",
    );
    assert.ok(screen.getByText(catalog["search.tour.folder.title"]));

    resetDom();
    mountCalibrate({ report: report() });
    const dialogText = screen.getByRole("dialog").textContent ?? "";
    assert.ok(dialogText.includes("Query embedding: CPU"));
    assert.ok(dialogText.includes("Indexing embedding: GPU"));
    assert.ok(dialogText.includes("Reranking: Disabled"));
    assert.ok(dialogText.includes("OCR: CPU"));
    assert.equal(
      dialogText.includes("bekko-a8m"),
      false,
      "onboarding summary omits embedder model ID",
    );
    assert.equal(
      dialogText.includes("hs-rerank-1"),
      false,
      "onboarding summary omits reranker model ID",
    );
    assert.equal(
      dialogText.includes("ppocrv6-tiny"),
      false,
      "onboarding summary omits OCR model ID",
    );
    assert.equal(
      dialogText.includes("GPU #0"),
      false,
      "onboarding summary omits GPU device index",
    );
    assert.equal(
      dialogText.includes("%"),
      false,
      "onboarding summary omits percentage speedup scores",
    );
  });

  test("onboarding_calibrate_failure_states_the_cpu_fallback", () => {
    mountCalibrate({ error: "settings.benchmark.error" });
    assert.ok(
      screen.getByText(catalog["search.tour.calibrate.failed"]),
      "a failed check states the CPU fallback",
    );
    assert.ok(
      screen.getByRole("button", {
        name: catalog["search.tour.calibrate.skip"],
      }),
      "and the user can still continue",
    );
    assert.ok(
      screen.getByRole("button", { name: catalog["search.tour.action.next"] }),
      "the tour is never blocked by a failed check",
    );
  });
});
