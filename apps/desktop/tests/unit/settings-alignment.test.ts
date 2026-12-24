// One layout for every Settings row: text on the left, and each control, status
// pill, and action on the same right edge. jsdom has no layout, so these tests
// read the rules that set the edge and the classes the real page renders.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import {
  defaultCapabilities,
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
} from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { openSettingsPage, PAGES } from "../support/settings.ts";

const css = readFileSync(new URL("../../src/App.css", import.meta.url), "utf8");

/** The declarations of the first rule whose selector list is `selector`. */
function rule(selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(
    `(?:^|\\})\\s*${escaped}\\s*\\{([^}]*)\\}`,
    "m",
  ).exec(css.replace(/\/\*[\s\S]*?\*\//g, ""));
  assert.ok(match, `App.css has a rule for ${selector}`);
  return match[1] ?? "";
}

async function settle(): Promise<void> {
  await act(async () => {
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
  });
}

async function mountPerformance() {
  const fake = fakeDesktopTransport({
    capabilities: {
      capabilities: defaultCapabilities(),
      packs: [
        {
          id: "ocr/fake",
          kind: "ocr",
          bytes: 6_000_000,
          installed_bytes: 6_000_000,
          spdx: "Apache-2.0",
          installed: true,
        },
        {
          id: "rerank/fake",
          kind: "rerank",
          bytes: 186_000_000,
          installed_bytes: 186_000_000,
          spdx: "MIT",
          installed: true,
        },
      ],
    },
  });
  fake.setReply("get_gpu_device_preferences", {
    choices: [{ token: "gpu-0", name: "NVIDIA GeForce RTX 3090" }],
    saved_token: "gpu-0",
    unavailable: false,
    restart_required: true,
    active_name: "NVIDIA GeForce RTX 3090",
  });
  fake.setReply("benchmark_providers", {
    winner: "web_gpu",
    weighted_speedup: 4.3,
    components: [],
    elapsed_ms: 100,
  });
  renderLocalized(
    createElement(SettingsView, {
      controller: createSettingsController(createDesktopApi(fake.transport)),
      status: defaultStatus({ available_backends: ["cpu", "webgpu"] }),
      health: defaultHealthView(),
      preference: "system",
      onPreference: () => undefined,
      themePreference: "system",
      onThemePreference: () => undefined,
      searchLimit: 24,
      onSearchLimitChange: () => undefined,
      probing: null,
      onChoosePolicy: () => undefined,
      onRefreshStatus: () => undefined,
    }),
  );
  await settle();
  await openSettingsPage("performance");
  await userEvent
    .setup()
    .click(
      screen.getByRole("button", { name: en["settings.benchmark.action"] }),
    );
  await settle();
}

describe("Settings alignment", () => {
  afterEach(resetDom);

  test("settings_controls_share_the_right_edge", () => {
    assert.match(rule(".setting-row > :last-child"), /justify-self:\s*end/);
    assert.match(rule(".shortcut-controls"), /justify-content:\s*flex-end/);
    assert.match(rule(".exclusion-actions"), /flex-direction:\s*row-reverse/);
    // Fields fill the same column, so their left edges line up too.
    const columns = /grid-template-columns:\s*minmax\(0, 1fr\) 280px/;
    assert.match(rule(".setting-row"), columns);
    assert.match(rule(".preference-row"), columns);
  });

  test("provider_cards_start_their_text_at_the_top", () => {
    // A button centres its content, which put a two-line card lower than a
    // three-line one.
    const card = rule(".backend-option");
    assert.match(card, /flex-direction:\s*column/);
    assert.match(card, /justify-content:\s*flex-start/);
  });

  test("settings_pages_use_only_classes_with_a_style", async () => {
    await mountPerformance();
    const unstyled = new Set<string>();
    for (const page of PAGES) {
      await openSettingsPage(page);
      for (const element of document.querySelectorAll(
        ".settings-preference-group [class]",
      )) {
        for (const name of element.classList) {
          if (!new RegExp(`\\.${name}(?![\\w-])`).test(css))
            unstyled.add(`${page}: ${name}`);
        }
      }
    }
    assert.deepEqual([...unstyled], []);
  });

  test("gpu_device_row_is_titled_like_every_other_row", async () => {
    await mountPerformance();
    const label = screen.getByText(en["settings.gpuDevice.label"]);
    assert.ok(label.classList.contains("setting-row-label"));
    assert.equal(
      screen.getByLabelText(en["settings.gpuDevice.label"]).tagName,
      "SELECT",
    );
  });

  test("speed_test_buttons_sit_together_in_the_control_column", async () => {
    await mountPerformance();
    const run = screen.getByRole("button", {
      name: en["settings.benchmark.action"],
    });
    const results = screen.getByRole("button", {
      name: en["settings.navigation.viewSpeedTest"],
    });
    // Compared with ===: a failed deep diff of two DOM trees never ends.
    assert.ok(results.parentElement === run.parentElement);
    assert.ok(
      run.closest(".setting-row")?.lastElementChild === run.parentElement,
    );
  });

  test("pack_action_sits_beside_the_pack_details", async () => {
    await mountPerformance();
    await openSettingsPage("packs");
    const action = screen.getByRole("button", {
      name: en["settings.packs.rerank.action.remove"],
    });
    const foot = action.parentElement;
    assert.ok(foot?.classList.contains("pack-row-foot"));
    assert.ok(foot.lastElementChild === action);
    assert.ok(within(foot).getByText("MIT"));
    assert.match(rule(".pack-row-foot"), /justify-content:\s*space-between/);
  });
});
