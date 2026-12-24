// The pages of Settings (SPEC-0014-R112), over the real App.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import type { CatalogLocale } from "../../src/i18n/locale.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { renderApp, resetApp, settle } from "../support/app.tsx";
import {
  openSettingsPage,
  PAGE_LABELS,
  PAGES,
  settingsNavigation,
  type PageName,
} from "../support/settings.ts";
import {
  defaultCapabilities,
  defaultStatus,
  type FakeDesktop,
  type FakeTransportOptions,
} from "./desktop-fixtures.ts";

const PACKS = {
  webgpu: {
    id: "ep/webgpu/fake",
    kind: "webgpu",
    bytes: 20_000_000,
    installed_bytes: 20_000_000,
    spdx: "MIT",
    installed: false,
  },
  rerank: {
    id: "rerank/fake",
    kind: "rerank",
    bytes: 186_000_000,
    installed_bytes: 186_000_000,
    spdx: "MIT",
    installed: false,
  },
} as const;

/** The real App on the first page that Settings opens. */
async function openSettings(
  locale: CatalogLocale = "en",
  options: FakeTransportOptions = {},
  prepare: (fake: FakeDesktop) => void = () => undefined,
): Promise<FakeDesktop> {
  const { fake } = renderApp(locale, options);
  prepare(fake);
  await settle();
  const catalog = locale === "pt" ? pt : en;
  fireEvent.click(
    screen.getByRole("button", { name: catalog["nav.settings"] }),
  );
  await settle();
  return fake;
}

function withPacks(
  packs: readonly { kind: string }[],
): NonNullable<FakeTransportOptions["capabilities"]> {
  return { capabilities: defaultCapabilities(), packs: [...packs] } as never;
}

const GPU_OFFER = {
  schema_version: 1,
  events: [
    {
      gpu_tier_offered: {
        provider: { kind: "webgpu", supplier: "native", device_index: 0 },
      },
    },
  ],
} as const;

function replyWithPatterns(fake: FakeDesktop, patterns: string[]): void {
  const exclusions = { patterns, patterns_unreadable: false, folders: [] };
  fake.setReply("get_exclusions", exclusions);
  fake.setReply("preview_exclusions", { files: 0, examples: [], refused: [] });
  fake.setReply("set_exclusions", { refused: [], exclusions });
}

describe("Settings pages", () => {
  afterEach(resetApp);

  // SPEC-0014-R112
  test("settings_open_on_general_from_the_bar_and_the_tray", async () => {
    for (const [locale, catalog] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      const fake = await openSettings(locale);
      const buttons = within(settingsNavigation(locale)).getAllByRole("button");
      assert.deepEqual(
        buttons.map((button) => button.textContent),
        Object.values(PAGE_LABELS).map((key) => catalog[key]),
      );
      const general = catalog["settings.navigation.general"];
      const isGeneral = () => {
        const title = screen.getByRole("heading", { level: 2, name: general });
        assert.ok(document.activeElement === title);
        assert.equal(
          within(settingsNavigation(locale))
            .getByRole("button", { name: general })
            .getAttribute("aria-current"),
          "page",
        );
      };
      isGeneral();

      await openSettingsPage("packs", locale);
      act(() => fake.emit("tray-open-settings", undefined));
      await settle();
      isGeneral();
      resetApp();
    }
  });

  // SPEC-0014-R112: the control of each setting, and the page that holds it.
  test("each_setting_is_on_exactly_one_page", async () => {
    const homes: [string, PageName][] = [
      [en["settings.locale.label"], "general"],
      [en["settings.theme.label"], "general"],
      [en["settings.shortcut.label"], "general"],
      [en["settings.autostart.label"], "general"],
      [en["settings.search.limit.label"], "search"],
      [en["settings.search.reranking.label"], "search"],
      [en["settings.history.switch"], "search"],
      [en["settings.indexing.ocr.label"], "indexing"],
      [en["settings.indexing.imageOcr.label"], "indexing"],
      [en["settings.indexing.code.label"], "indexing"],
      [en["settings.indexing.ignore.label"], "indexing"],
      [en["settings.gpuDevice.label"], "performance"],
      [en["settings.packs.webgpu.backgroundIndexing.label"], "performance"],
    ];
    await openSettings(
      "en",
      {
        status: defaultStatus({ available_backends: ["cpu", "webgpu"] }),
        capabilities: withPacks([
          { ...PACKS.webgpu, installed: true },
          { ...PACKS.rerank, installed: true },
        ]),
      },
      (fake) => {
        replyWithPatterns(fake, []);
        fake.setReply("get_gpu_device_preferences", {
          choices: [
            { token: "a", name: "GPU A" },
            { token: "b", name: "GPU B" },
          ],
          saved_token: null,
          unavailable: false,
          restart_required: false,
          active_name: null,
        });
      },
    );
    const found = new Map<string, PageName[]>();
    const seen = new Map<PageName, number>();
    for (const page of PAGES) {
      await openSettingsPage(page);
      for (const [label] of homes) {
        if (screen.queryAllByLabelText(label, { exact: true }).length > 0)
          found.set(label, [...(found.get(label) ?? []), page]);
      }
      const controls = document.querySelectorAll(
        ".settings-workspace :is(select, textarea, input, [role=switch], .shortcut-recorder)",
      );
      seen.set(page, controls.length);
    }
    assert.deepEqual(
      [...found],
      homes.map(([label, page]) => [label, [page]]),
    );
    // A new control has to be added to the list above.
    for (const page of [
      "general",
      "search",
      "indexing",
      "performance",
    ] as const)
      assert.equal(
        seen.get(page),
        homes.filter(([, home]) => home === page).length,
        page,
      );
    assert.equal(seen.get("packs"), 0);
  });

  // SPEC-0014-R44, R112
  test("the_gpu_offer_shows_on_general_and_performance", async () => {
    const fake = await openSettings("en", {
      capabilities: withPacks([PACKS.webgpu]),
      providerDiagnostics: GPU_OFFER as never,
    });
    const offer = () => screen.queryByText(en["settings.gpuTier.title"]);
    assert.ok(offer());
    await openSettingsPage("search");
    assert.ok(offer() === null);
    await openSettingsPage("general");
    fireEvent.click(
      screen.getByRole("button", { name: en["settings.gpuTier.open"] }),
    );
    await settle();
    assert.ok(
      document.activeElement ===
        screen.getByRole("heading", {
          level: 2,
          name: en["settings.navigation.performance"],
        }),
    );
    assert.ok(offer());
    assert.ok(
      screen.queryByRole("button", { name: en["settings.gpuTier.open"] }) ===
        null,
    );
    fireEvent.click(
      screen.getByRole("button", { name: en["common.action.dismiss"] }),
    );
    await settle();
    assert.ok(offer() === null);
    assert.ok(screen.getByText(en["settings.gpuTier.dismissed"]));
    await openSettingsPage("general");
    assert.ok(offer() === null);
    assert.ok(screen.queryByText(en["settings.gpuTier.dismissed"]) === null);
    assert.equal(fake.commands().includes("install_webgpu_pack"), false);
  });

  // SPEC-0014-R44: the offer has nothing left to ask.
  test("the_gpu_offer_goes_away_once_the_pack_is_installed", async () => {
    const fake = await openSettings("en", {
      capabilities: withPacks([PACKS.webgpu]),
      providerDiagnostics: GPU_OFFER as never,
    });
    assert.ok(screen.queryByText(en["settings.gpuTier.title"]) !== null);
    fake.setReply(
      "get_capabilities",
      withPacks([{ ...PACKS.webgpu, installed: true }]),
    );
    await openSettingsPage("performance");
    fireEvent.click(screen.getByRole("button", { name: /^WebGPU/ }));
    await settle();
    assert.ok(fake.commands().includes("install_webgpu_pack"));
    for (const page of ["performance", "general"] as const) {
      await openSettingsPage(page);
      assert.ok(screen.queryByText(en["settings.gpuTier.title"]) === null);
    }
  });

  // SPEC-0014-R46, R112
  test("the_packs_page_says_when_there_is_no_pack", async () => {
    for (const [locale, catalog] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      await openSettings(locale, { capabilities: withPacks([]) });
      await openSettingsPage("packs", locale);
      assert.ok(screen.getByText(catalog["settings.packs.empty"]));
      resetApp();

      const refused = Promise.reject(new Error("engine text"));
      refused.catch(() => undefined);
      await openSettings(locale, { capabilities: refused as never });
      await openSettingsPage("packs", locale);
      assert.ok(screen.queryByText(catalog["settings.packs.empty"]) === null);
      assert.equal(
        screen.getByRole("alert").textContent,
        catalog["errors.settings.packs"],
      );
      resetApp();
    }
  });

  // SPEC-0014-R83
  test("background_indexing_gpu_switch_is_on_performance", async () => {
    await openSettings("en", {
      capabilities: withPacks([{ ...PACKS.webgpu, installed: true }]),
    });
    const name = en["settings.packs.webgpu.backgroundIndexing.label"];
    await openSettingsPage("packs");
    assert.ok(screen.queryByRole("switch", { name }) === null);
    await openSettingsPage("performance");
    assert.ok(screen.getByRole("switch", { name }));
  });

  // SPEC-0014-R81: the card that starts the download is on Performance.
  test("performance_shows_the_download_that_its_card_starts", async () => {
    const fake = await openSettings("en", {
      capabilities: withPacks([PACKS.webgpu, PACKS.rerank]),
    });
    const card = () =>
      screen.getByRole("button", { name: /^WebGPU/ }) as HTMLButtonElement;
    let refuse: (error: Error) => void = () => undefined;
    const pending = () =>
      new Promise((_resolve, reject) => {
        refuse = reject;
      });

    // A download of the reranker does not look like one of the GPU pack.
    fake.setReply("install_reranker_pack", pending());
    await openSettingsPage("packs");
    fireEvent.click(
      screen.getByRole("button", {
        name: en["settings.packs.rerank.action.install"],
      }),
    );
    await openSettingsPage("performance");
    assert.ok(screen.queryByRole("progressbar") === null);
    assert.equal(card().disabled, true);
    assert.ok(within(card()).getByText(en["settings.backend.webgpu.install"]));
    assert.ok(screen.getByText(en["settings.packs.otherBusy"]));
    refuse(new Error("engine text"));
    await settle();
    assert.ok(screen.queryByRole("alert") === null);

    fake.setReply("install_webgpu_pack", pending());
    assert.ok(screen.queryByText(en["settings.packs.otherBusy"]) === null);
    fireEvent.click(card());
    await settle();
    assert.ok(screen.getByRole("progressbar"));
    assert.ok(screen.queryByText(en["settings.packs.otherBusy"]) === null);

    // Search has a control for the reranker, which has to wait too.
    await openSettingsPage("search");
    const enable = screen.getByRole<HTMLButtonElement>("button", {
      name: /^Install & enable/,
    });
    assert.equal(enable.disabled, true);
    assert.ok(screen.getByText(en["settings.packs.otherBusy"]));
    assert.ok(screen.queryByRole("progressbar") === null);
    await openSettingsPage("performance");
    refuse(new Error("engine text"));
    await settle();
    assert.ok(screen.queryByRole("progressbar") === null);
    assert.equal(
      screen.getByRole("alert").textContent,
      en["errors.settings.pack"],
    );
  });

  // SPEC-0014-R76: the question pauses the recording of searches, so it cannot
  // stay open on a page that is no longer shown.
  test("leaving_the_search_page_cancels_the_history_question", async () => {
    const fake = await openSettings("en");
    await openSettingsPage("search");
    fireEvent.click(
      screen.getByRole("switch", { name: en["settings.history.switch"] }),
    );
    await settle();
    assert.ok(screen.getByRole("dialog"));
    act(() => fake.emit("tray-open-settings", undefined));
    await settle();
    await openSettingsPage("search");
    assert.ok(screen.queryByRole("dialog") === null);
    assert.equal(fake.commands().includes("set_search_history_enabled"), false);
  });

  // SPEC-0014-R129
  test("an_unsaved_pattern_draft_survives_a_change_of_page", async () => {
    const fake = await openSettings("en", {}, (desktop) =>
      replyWithPatterns(desktop, ["*.tmp"]),
    );
    const user = userEvent.setup();
    const field = () =>
      screen.getByRole<HTMLTextAreaElement>("textbox", {
        name: en["settings.indexing.ignore.label"],
      });
    await openSettingsPage("indexing");
    await user.type(field(), "{Enter}backup/");
    await openSettingsPage("search");
    await openSettingsPage("indexing");
    assert.equal(field().value, "*.tmp\nbackup/");
    assert.equal(fake.commands().includes("set_exclusions"), false);

    // Saved, the field shows the list the engine keeps, here and on return.
    replyWithPatterns(fake, ["backup/"]);
    await user.click(
      screen.getByRole("button", { name: en["settings.indexing.ignore.save"] }),
    );
    await settle();
    assert.equal(field().value, "backup/");
    await openSettingsPage("search");
    await openSettingsPage("indexing");
    assert.equal(field().value, "backup/");
  });
});
