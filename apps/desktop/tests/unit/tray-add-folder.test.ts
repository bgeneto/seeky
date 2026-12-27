// SPEC-0014-R155: "Add folder…" in the tray menu.
import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { act, screen } from "@testing-library/react";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { renderApp, resetApp, settle } from "../support/app.tsx";
import type { FakeDesktop } from "./desktop-fixtures.ts";

const FOLDER = "C:\\archive\\notes";

afterEach(resetApp);

async function clickTrayItem(fake: FakeDesktop) {
  act(() => fake.emit("tray-add-folder", undefined));
  await settle();
}

function addedPaths(fake: FakeDesktop) {
  return fake.invocations
    .filter((call) => call.command === "add_root")
    .map((call) => call.args?.path);
}

function currentView(name: string) {
  return screen.getByRole("button", { name }).getAttribute("aria-current");
}

test("the_tray_adds_a_folder_through_the_folder_dialog", async () => {
  for (const [locale, catalog] of [
    ["en", en],
    ["pt", pt],
  ] as const) {
    resetApp();
    const { fake } = renderApp(locale);
    const titles: string[] = [];
    fake.transport.pickDirectory = async (title) => {
      titles.push(title);
      return FOLDER;
    };
    await settle();
    await clickTrayItem(fake);

    assert.deepEqual(titles, [catalog["folders.dialog.addTitle"]]);
    assert.deepEqual(addedPaths(fake), [FOLDER]);
    assert.equal(currentView(catalog["nav.folders"]), "page");
  }
});

test("a_cancelled_folder_dialog_from_the_tray_changes_nothing", async () => {
  const { fake } = renderApp("en");
  await settle();
  await clickTrayItem(fake);

  assert.deepEqual(addedPaths(fake), []);
  assert.notEqual(currentView(en["nav.folders"]), "page");
});

test("a_second_click_does_not_open_a_second_folder_dialog", async () => {
  const { fake } = renderApp("en");
  const answers: ((folder: string | null) => void)[] = [];
  fake.transport.pickDirectory = () =>
    new Promise((resolve) => answers.push(resolve));
  await settle();
  await clickTrayItem(fake);
  await clickTrayItem(fake);
  assert.equal(answers.length, 1);

  // The next click after the answer opens it again.
  answers[0](null);
  await settle();
  await clickTrayItem(fake);
  assert.equal(answers.length, 2);
});
