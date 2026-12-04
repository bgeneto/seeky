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
  downloadView,
  onboardingDue,
  type DownloadView,
} from "../../src/onboarding/onboarding.ts";
import type { FirstRunPlanView } from "../../src/provisioning/first-run.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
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

const idle: DownloadView = {
  ready: false,
  busy: false,
  received: 0,
  total: 1000,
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
    initialStep?: "welcome" | "search" | "download" | "folder",
  ) {
    renderLocalized(
      createElement(Onboarding, {
        initialStep,
        download,
        downloadAvailable: true,
        folderCount: 0,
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
