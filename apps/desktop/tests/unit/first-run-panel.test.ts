// The Folders setup card must be as easy to spot as a folder card: it carries
// the same leading icon tile, so a user who skipped the onboarding download
// finds "Set up semantic search" without hunting for it.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { createElement } from "react";
import { fireEvent, screen } from "@testing-library/react";

import { FoldersView as FoldersScreen } from "../../src/indexing/FoldersView.tsx";
import { foldersView } from "../../src/indexing/folders.ts";
import { notReadyHint } from "../../src/indexing/status.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import type { FirstRunPlanView } from "../../src/provisioning/first-run.ts";
import {
  sampleCapabilities,
  sampleCoverage,
  sampleHealth,
  sampleIndexStatus,
  sampleRoot,
} from "./folders-fixtures.ts";

import { FirstRunPanel } from "../../src/provisioning/FirstRunPanel.tsx";
import type { DownloadView } from "../../src/onboarding/onboarding.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const catalog = en as Record<string, string>;

const MISSING_PLAN: FirstRunPlanView = {
  manifestId: "m1",
  rows: [
    {
      id: "embedding",
      classKey: "provisioning.firstRun.class.embeddingModel",
      version: "1",
      spdx: "MIT",
      bytes: 1000,
      installed: false,
    },
  ],
  downloadCount: 1,
  downloadBytes: 1000,
  complete: false,
  skipped: [],
};

const IDLE: DownloadView = {
  ready: false,
  busy: false,
  received: 0,
  total: 0,
  coreBytes: 0,
  coreReceived: 0,
  webgpuBytes: null,
  webgpuReceived: 0,
  webgpu: "none",
  percent: null,
  errorKey: null,
};

describe("first-run setup card", () => {
  afterEach(resetDom);

  test("setup_card_has_a_leading_icon_like_folder_cards", () => {
    const { container } = renderLocalized(
      createElement(FirstRunPanel, {
        plan: null,
        download: IDLE,
        onApply: () => {},
      }),
    );
    const tile = container.querySelector(".setup-card .setup-card-icon");
    assert.ok(tile, "the setup card renders an icon tile");
    const svg = tile.querySelector("svg");
    assert.ok(svg, "the tile holds an icon");
    assert.equal(svg.getAttribute("aria-hidden"), "true");
  });
});

describe("semantic not ready hint on a folder row", () => {
  afterEach(resetDom);

  test("skipped_download_offers_the_model_instead_of_promising_it", () => {
    // The user skipped the onboarding download: nothing will start by
    // itself, so the row says what to do and offers the download.
    assert.deepEqual(
      notReadyHint({ ready: false, busy: false, canDownload: true }),
      { detailKey: "folders.coverage.notReadyMissing", offerDownload: true },
    );
  });

  test("running_download_says_semantic_starts_when_it_finishes", () => {
    assert.deepEqual(
      notReadyHint({ ready: false, busy: true, canDownload: true }),
      {
        detailKey: "folders.coverage.notReadyDownloading",
        offerDownload: false,
      },
    );
  });

  test("installed_model_keeps_the_starts_by_itself_note", () => {
    assert.deepEqual(
      notReadyHint({ ready: true, busy: false, canDownload: false }),
      { detailKey: "folders.coverage.notReadyDetail", offerDownload: false },
    );
    // No known plan: no button to offer, the neutral note stays.
    assert.equal(
      notReadyHint({ ready: false, busy: false, canDownload: false })
        .offerDownload,
      false,
    );
  });

  test("not_ready_row_download_button_starts_the_first_run_download", () => {
    let applied = 0;
    const view = foldersView({
      roots: [sampleRoot({ id: "root-1", documents: 4 })],
      coverage: [
        sampleCoverage({
          root_id: "root-1",
          generation_id: null,
          passages_total: 4,
          passages_embedded: 0,
          coverage: 0,
        }),
      ],
      index: sampleIndexStatus(),
      health: sampleHealth(),
      capabilities: sampleCapabilities({
        filename: "ready",
        lexical: "ready",
        semantic: "pending",
      }),
      provisioning: { assets: [], failure: null },
      firstRun: {
        plan: MISSING_PLAN,
        busy: false,
        errorKey: null,
        applied: false,
      },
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
        onCancel: () => undefined,
        onPause: () => undefined,
        onResume: () => undefined,
        onFullSpeed: () => undefined,
        onApplyFirstRun: () => {
          applied += 1;
        },
      }),
    );
    assert.ok(screen.getByText(catalog["folders.coverage.notReadyMissing"]));
    fireEvent.click(
      screen.getByRole("button", {
        name: catalog["folders.coverage.download"],
      }),
    );
    assert.equal(applied, 1);
  });
});
