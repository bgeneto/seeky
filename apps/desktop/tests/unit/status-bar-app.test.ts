// SPEC-0014-R101: the footer the user sees. The pure projection is covered by
// `status-bar.test.ts`; here the real `App` runs over the fake transport, so
// these tests prove the wiring — that the legacy `index-progress` /
// `IndexHealth.current_file` fallback is gone, that the footer leaves
// "Watching · applying changes…" as soon as the engine reports lanes, and that
// every state reaches the DOM in both catalogs.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { act, fireEvent, screen } from "@testing-library/react";

import { renderApp, resetApp, settle } from "../support/app.tsx";
import { defaultHealth, defaultStatus } from "./desktop-fixtures.ts";
import {
  sampleCoverage,
  sampleGovernor,
  sampleHealth,
  sampleHealthIssue,
  sampleIndexStatus,
  sampleIndexView,
  sampleRoot,
} from "./folders-fixtures.ts";
import { settingsNavigation } from "../support/settings.ts";
import type { CpuStandIn, LaneStatus } from "../../src/api/types.ts";
import type { IndexProgress } from "../../src/types.ts";

afterEach(resetApp);

function lane(overrides: Partial<LaneStatus>): LaneStatus {
  return {
    lane: "fast",
    pending: 0,
    in_flight: 0,
    failed: 0,
    throughput_per_s: 0,
    eta_s: null,
    paused: null,
    ...overrides,
  };
}

/** The footer's button: the only one carrying the dot and the status text. */
function statusButton(): HTMLElement {
  const button = document.querySelector(".statusbar .status-left");
  assert.ok(button instanceof HTMLElement, "expected the status bar button");
  return button;
}

function statusText(): string {
  return statusButton().textContent ?? "";
}

function dotClass(): string {
  const dot = document.querySelector(".statusbar .dot");
  assert.ok(dot instanceof HTMLElement, "expected the status dot");
  return dot.className;
}

function barWidth(): number | null {
  const fill = document.querySelector<HTMLElement>(
    ".statusbar .progress > div",
  );
  if (fill === null) return null;
  return Number.parseFloat(fill.style.width);
}

describe("status bar wiring (SPEC-0014-R101)", () => {
  test("status_bar_mounted_footer_follows_the_engine_state", async () => {
    const { fake } = renderApp("en", {
      status: defaultStatus({ health: defaultHealth({ indexing: true }) }),
      roots: [sampleRoot({ path: "C:\\Users\\example\\Documents" })],
      indexView: sampleIndexView({
        status: sampleIndexStatus({
          lanes: [lane({ lane: "fast", pending: 37, in_flight: 1 })],
        }),
      }),
    });
    await settle();

    // The regression this step fixes: `health.indexing` is true and
    // `health.current_file` is null, which used to leave the footer on
    // "Watching · applying changes…" for the whole backlog.
    assert.equal(statusText(), "Indexing files · 37 remaining");
    assert.doesNotMatch(statusText(), /Watching|applying changes/);
    assert.match(dotClass(), /\bbusy\b/);
    assert.equal(barWidth(), null);

    // The engine drains the lanes: the footer switches to the searchable count.
    act(() => {
      fake.setReply(
        "get_index_status",
        sampleIndexView({
          status: sampleIndexStatus({ lanes: [lane({ lane: "fast" })] }),
        }),
      );
      fake.emit("index-event", { backlog_drained: { lane: "fast" } });
    });
    await settle();
    assert.equal(statusText(), "0 files searchable");
    assert.doesNotMatch(dotClass(), /\bbusy\b/);
  });

  test("status_bar_mounted_footer_shows_ocr_pages_and_truncated_coverage", async () => {
    const { fake } = renderApp("en", {
      status: defaultStatus({ health: defaultHealth({ indexing: true }) }),
      roots: [sampleRoot()],
      indexView: sampleIndexView({
        status: sampleIndexStatus({
          lanes: [
            lane({
              lane: "semantic",
              pending: 9,
              in_flight: 1,
              activity: { stage: "ocr", page: 3, total_pages: 120 },
            }),
          ],
        }),
        coverage: [
          sampleCoverage({ passages_total: 1000, passages_embedded: 999 }),
        ],
      }),
    });
    await settle();

    // The engine's page and pending counts, and the coverage bar next to them.
    assert.equal(statusText(), "Running OCR · page 3/120 (9 files left)");
    assert.equal(barWidth(), 99);

    // With the activity absent (every install until the engine reports it),
    // the same lane reads as embedding, at the truncated coverage.
    act(() => {
      fake.setReply(
        "get_index_status",
        sampleIndexView({
          status: sampleIndexStatus({
            lanes: [lane({ lane: "semantic", pending: 9, in_flight: 1 })],
          }),
          coverage: [
            sampleCoverage({ passages_total: 1000, passages_embedded: 999 }),
          ],
        }),
      );
      fake.emit("index-event", { backlog_drained: { lane: "semantic" } });
    });
    await settle();
    assert.equal(statusText(), "Semantic indexing · 99.9% (9 files left)");
    assert.doesNotMatch(statusText(), /100/);
  });

  test("status_bar_mounted_footer_speaks_portuguese", async () => {
    // The same state through the pt catalog: the footer is one message, so a
    // missing translation would fall back to English here.
    renderApp("pt", {
      status: defaultStatus({ health: defaultHealth({ indexing: true }) }),
      roots: [sampleRoot()],
      indexView: sampleIndexView({
        status: sampleIndexStatus({
          lanes: [lane({ lane: "semantic", pending: 9, in_flight: 1 })],
        }),
        coverage: [sampleCoverage({ passages_total: 2, passages_embedded: 1 })],
      }),
    });
    await settle();
    assert.equal(
      statusText(),
      "Indexação semântica · 50% (9 arquivos restantes)",
    );
  });

  test("status_bar_mounted_footer_pauses_neutral_and_reindexes_the_root", async () => {
    const { fake } = renderApp("en", {
      status: defaultStatus(),
      roots: [
        sampleRoot({ id: "root-1", path: "C:\\Users\\example\\Documents" }),
      ],
      indexView: sampleIndexView({
        status: sampleIndexStatus({
          governor: sampleGovernor({ mode: "paused" }),
          lanes: [lane({ lane: "semantic", pending: 12, in_flight: 0 })],
        }),
      }),
    });
    await settle();

    // Paused: a neutral dot, the remaining count, no bar.
    assert.equal(statusText(), "Indexing paused · 12 remaining");
    assert.doesNotMatch(dotClass(), /\bbusy\b/);
    assert.equal(barWidth(), null);

    // An explicit root reindex takes over: the root's name, and the phase bar
    // from the v1 progress event.
    act(() => {
      const progress: IndexProgress = {
        phase: "scanning",
        current: 3,
        total: 8,
        file: "C:\\Users\\example\\Documents\\notes\\draft.txt",
        message: "engine detail that is never copy",
      };
      fake.emitProgress(progress);
    });
    await settle();
    assert.equal(statusText(), "Reindexing Documents");
    assert.doesNotMatch(statusText(), /draft|notes|Users|\\/);
    assert.equal(barWidth(), 37);
    assert.match(dotClass(), /\bbusy\b/);
  });

  test("status_bar_mounted_footer_keeps_the_issue_state", async () => {
    const status = defaultStatus({
      counts: { documents: 12, chunks: 240, roots: 1, embeddings: 200 },
      health: defaultHealth({ issues: [sampleHealthIssue()] }),
    });
    const { fake } = renderApp("en", {
      status,
      roots: [sampleRoot()],
      indexView: sampleIndexView({
        status: sampleIndexStatus({ lanes: [lane({ lane: "fast" })] }),
      }),
    });
    await settle();

    assert.equal(statusText(), "Indexing needs attention");
    assert.match(dotClass(), /\bissue\b/);
    assert.equal(screen.queryByText(/files searchable/), null);

    // A later health read without the error returns to the searchable count;
    // the next `get_status` reports the same, so the refresh keeps it.
    act(() => {
      status.health = sampleHealth({
        errors: 0,
        issues: [],
        indexing: false,
      });
      fake.emitHealth(status.health);
    });
    await settle();
    assert.equal(statusText(), "12 files searchable");
  });
});

// SPEC-0014-R130
describe("the notice that the CPU replaces the GPU", () => {
  const notice = () => document.querySelector(".statusbar .status-cpu");
  const show = async (locale: "en" | "pt", reason?: CpuStandIn | null) => {
    renderApp(locale, {
      status: defaultStatus({
        counts: { documents: 12, chunks: 240, roots: 1, embeddings: 240 },
      }),
      roots: [sampleRoot()],
      indexView: sampleIndexView({
        status: sampleIndexStatus({ lanes: [lane({ lane: "fast" })] }),
        cpu_stand_in: reason,
      }),
    });
    await settle();
  };

  test("cpu_notice_names_the_reason", async () => {
    const texts = {
      en: "Using the CPU · restart Seeky to go back to the GPU",
      pt: "Usando a CPU · reinicie o Seeky para voltar à GPU",
    };
    const reasons = {
      en: {
        failed: /stopped working.*speed test/,
        slower: /slower than the CPU.*speed test.*Auto or CPU/,
        low_memory: /memory.*speed test/,
      },
      pt: {
        failed: /parou de funcionar.*teste de velocidade/,
        slower: /mais lenta que a CPU.*teste de velocidade.*Automático ou CPU/,
        low_memory: /memória.*teste de velocidade/,
      },
    };
    for (const locale of ["en", "pt"] as const) {
      for (const reason of ["failed", "slower", "low_memory"] as const) {
        await show(locale, reason);
        const button = notice();
        assert.ok(button instanceof HTMLButtonElement);
        assert.equal(button.textContent, texts[locale]);
        assert.match(button.title, reasons[locale][reason]);
        // It stands next to the state, and never in its place.
        assert.match(statusText(), /12/);
        fireEvent.click(button);
        await settle();
        // The page with the speed test and the backend that it advises.
        assert.equal(
          settingsNavigation(locale).querySelector("[aria-current='page']")
            ?.textContent,
          { en: "Performance", pt: "Desempenho" }[locale],
        );
        resetApp();
      }
    }
  });

  test("no_cpu_notice_without_a_stand_in", async () => {
    for (const reason of [undefined, null]) {
      await show("en", reason);
      assert.match(statusText(), /12/);
      assert.equal(notice(), null);
      resetApp();
    }
  });

  test("cpu_notice_ignores_an_unknown_reason", async () => {
    for (const reason of ["future", "toString", ""]) {
      await show("en", reason as CpuStandIn);
      assert.match(statusText(), /12/);
      assert.equal(notice(), null);
      resetApp();
    }
  });
});
