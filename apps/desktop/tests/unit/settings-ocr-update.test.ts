// The OCR pack on the page Optional packs while it is updated
// (SPEC-0014-R157), over the real App and the fake transport.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { act, fireEvent, screen, within } from "@testing-library/react";

import type { CatalogLocale } from "../../src/i18n/locale.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { renderApp, resetApp, settle } from "../support/app.tsx";
import { openSettingsPage } from "../support/settings.ts";
import { defaultCapabilities, type FakeDesktop } from "./desktop-fixtures.ts";

const OCR = {
  id: "ocr/fake",
  kind: "ocr",
  bytes: 5_000_000,
  installed_bytes: 5_000_000,
  spdx: "Apache-2.0",
  installed: true,
};

function projection(ocrUpdate?: string) {
  return {
    capabilities: defaultCapabilities(),
    packs: [OCR],
    ...(ocrUpdate === undefined ? {} : { ocr_update: ocrUpdate }),
  };
}

async function openPacks(
  ocrUpdate: string | undefined,
  locale: CatalogLocale = "en",
): Promise<FakeDesktop> {
  const { fake } = renderApp(locale, {
    capabilities: projection(ocrUpdate) as never,
  });
  await settle();
  const catalog = locale === "pt" ? pt : en;
  fireEvent.click(
    screen.getByRole("button", { name: catalog["nav.settings"] }),
  );
  await settle();
  await openSettingsPage("packs", locale);
  return fake;
}

/** The engine says that the update began or ended. */
async function changed(fake: FakeDesktop, ocrUpdate: string): Promise<void> {
  fake.setReply("get_capabilities", projection(ocrUpdate));
  act(() => fake.emit("capabilities-changed", null));
  await settle();
}

function row(): HTMLElement {
  const found = document.querySelector<HTMLElement>(".pack-row");
  assert.ok(found, "the OCR row");
  return found;
}

function state(): string | null | undefined {
  return row().querySelector(".pill")?.textContent;
}

function updateButton(locale: CatalogLocale = "en"): HTMLButtonElement | null {
  const catalog = locale === "pt" ? pt : en;
  return within(row()).queryByRole("button", {
    name: catalog["settings.packs.ocr.action.update"],
  }) as HTMLButtonElement | null;
}

/** What the app shows as an error. */
function alerts(): string[] {
  return screen.queryAllByRole("alert").map((alert) => alert.textContent ?? "");
}

function count(fake: FakeDesktop, command: string): number {
  return fake.commands().filter((name) => name === command).length;
}

describe("the update of the OCR pack in Settings (SPEC-0014 R157)", () => {
  afterEach(resetApp);

  // SPEC-0014-R157
  test("the_packs_page_shows_the_state_of_the_ocr_update", async () => {
    for (const [locale, catalog] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      // Absent and unknown read as "none".
      for (const absent of [undefined, "none", "something else"]) {
        await openPacks(absent, locale);
        assert.equal(state(), catalog["settings.packs.state.installed"]);
        assert.ok(updateButton(locale) === null, "no button");
        resetApp();
      }

      const fake = await openPacks("waiting", locale);
      assert.equal(state(), catalog["settings.packs.state.updateWaits"]);
      assert.ok(updateButton(locale));
      assert.ok(screen.getByText(catalog["settings.packs.note"]));
      // The update begins, and ends.
      await changed(fake, "running");
      assert.equal(state(), catalog["settings.packs.state.updating"]);
      assert.ok(updateButton(locale) === null, "no button");
      await changed(fake, "none");
      assert.equal(state(), catalog["settings.packs.state.installed"]);
      resetApp();
    }

    // An answer to the start that comes after the answer to the end does not
    // stay on the screen.
    const fake = await openPacks("waiting");
    let answer: (value: unknown) => void = () => undefined;
    fake.setReply(
      "get_capabilities",
      new Promise((resolve) => {
        answer = resolve;
      }),
    );
    act(() => fake.emit("capabilities-changed", null));
    await settle();
    await changed(fake, "none");
    await act(async () => answer(projection("running")));
    await settle();
    assert.equal(state(), en["settings.packs.state.installed"]);
  });

  // SPEC-0014-R157
  test("the_update_button_starts_the_update", async () => {
    const fake = await openPacks("waiting");
    let end: (value: unknown) => void = () => undefined;
    fake.setReply(
      "update_ocr_pack",
      new Promise((resolve) => {
        end = resolve;
      }),
    );
    assert.equal(count(fake, "update_ocr_pack"), 0);

    fireEvent.click(updateButton()!);
    await settle();
    assert.equal(count(fake, "update_ocr_pack"), 1);
    assert.equal(updateButton()?.disabled, true, "one request at a time");
    await changed(fake, "running");
    assert.equal(state(), en["settings.packs.state.updating"]);

    fake.setReply("get_capabilities", projection("none"));
    await act(async () => end(null));
    await settle();
    assert.equal(state(), en["settings.packs.state.installed"]);
    assert.ok(updateButton() === null, "no button");
  });

  // SPEC-0014-R157
  test("a_failed_ocr_update_shows_no_error", async () => {
    const fake = await openPacks("waiting");
    fake.failNext("update_ocr_pack", "provision failed: offline");
    const reads = count(fake, "get_capabilities");
    const before = alerts();

    fireEvent.click(updateButton()!);
    await settle();

    assert.equal(count(fake, "update_ocr_pack"), 1);
    assert.ok(count(fake, "get_capabilities") > reads, "the state is read");
    assert.equal(state(), en["settings.packs.state.updateWaits"]);
    assert.equal(updateButton()?.disabled, false);
    assert.deepEqual(alerts(), before);

    // The progress of the update is not the progress of an action of the user.
    fireEvent.click(screen.getByRole("button", { name: en["nav.folders"] }));
    await settle();
    const panels = () => document.querySelectorAll(".provision-panel").length;
    assert.equal(panels(), 0);
    const onFolders = alerts();
    for (const event of [
      { asset_id: "", stage: "planned", total: 100 },
      { asset_id: "ocr/new", stage: "downloading", received: 1, total: 100 },
      { asset_id: "ocr/new", stage: "failed", error: "offline" },
    ]) {
      act(() =>
        fake.emit("provisioning-progress", {
          ...event,
          operation: "ocr_update",
        }),
      );
    }
    await settle();
    assert.deepEqual(alerts(), onFolders);
    assert.equal(
      document.querySelectorAll(".provision-panel").length,
      0,
      "panel",
    );
    assert.equal(
      screen.queryAllByText(en["provisioning.error.offline"]).length,
      0,
    );
  });

  // SPEC-0013-R48, SPEC-0014-R157: repair fetches no replaced pack, and says
  // where to start the update.
  test("a_repair_of_a_damaged_replaced_ocr_pack_says_where_to_update_it", async () => {
    for (const offered of [true, false]) {
      const { fake } = renderApp("en");
      fake.setReply("repair_assets", {
        assets: [
          {
            id: "ocr/old",
            status: "failed",
            files: null,
            bytes: null,
            reason: "repairrequired",
          },
        ],
        bytes_downloaded: 0,
        ocr_update_offered: offered,
      });
      await settle();
      fireEvent.click(screen.getByRole("button", { name: en["nav.folders"] }));
      await settle();
      act(() =>
        fake.emit("provisioning-progress", {
          provision_failed: { id: "ocr/old", error: "checksum_mismatch" },
        }),
      );
      fireEvent.click(
        screen.getByRole("button", { name: en["provisioning.action.repair"] }),
      );
      await settle();
      assert.equal(
        screen.queryByText(en["provisioning.repair.ocrReplaced"]) !== null,
        offered,
      );
      resetApp();
    }
  });
});
