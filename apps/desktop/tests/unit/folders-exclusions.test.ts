// "Ignored subfolders" in Local Files (SPEC-0014-R128, ADR-0101).
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { createElement } from "react";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { FoldersView as FoldersScreen } from "../../src/indexing/FoldersView.tsx";
import { foldersView } from "../../src/indexing/folders.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { fakeExclusions, type FakeExclusions } from "./exclusions-fixtures.ts";
import {
  sampleCapabilities,
  sampleHealth,
  sampleIndexStatus,
  sampleRoot,
} from "./folders-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const FOLDER = "D:\\Work";

async function renderFolders(
  fake: FakeExclusions,
  options: { picked?: string | null; locale?: CatalogLocale } = {},
) {
  const startedAt: string[] = [];
  const view = foldersView({
    roots: [
      sampleRoot({ id: "root-1", path: `\\\\?\\${FOLDER}`, documents: 20 }),
    ],
    coverage: [],
    index: sampleIndexStatus(),
    health: sampleHealth(),
    capabilities: sampleCapabilities(),
    provisioning: { assets: [], failure: null },
    pendingScope: null,
  });
  const nothing = () => undefined;
  await act(async () => {
    renderLocalized(
      createElement(FoldersScreen, {
        view,
        busy: false,
        onAdd: nothing,
        onRemove: nothing,
        onToggleWatch: nothing,
        onReindexRoot: nothing,
        onReindexAll: nothing,
        onPause: nothing,
        onResume: nothing,
        onFullSpeed: nothing,
        onApplyFirstRun: nothing,
        exclusions: fake.controller,
        onPickSubfolder: (path: string) => {
          startedAt.push(path);
          return Promise.resolve(options.picked ?? null);
        },
      }),
      options.locale,
    );
  });
  // Keyboard alone: open the list from its summary.
  const catalog = options.locale === "pt" ? pt : en;
  const summary = screen.getByText(
    (text, element) =>
      element?.tagName === "SUMMARY" &&
      text.startsWith(catalog["folders.exclusions.title"]),
  );
  summary.closest("details")?.setAttribute("open", "");
  return { startedAt, summary };
}

function button(name: string) {
  return screen.getByRole("button", { name });
}

/** Reach a control with the keyboard and press it. */
async function press(target: HTMLElement) {
  const user = userEvent.setup();
  target.focus();
  assert.equal(document.activeElement, target, "the control takes the focus");
  await user.keyboard("{Enter}");
}

describe("ignored subfolders", () => {
  afterEach(resetDom);

  // SPEC-0014-R128
  test("the_confirmation_names_the_number_of_files", async () => {
    const examples = Array.from(
      { length: 10 },
      (_, n) => `\\\\?\\${FOLDER}\\Temp\\${n}.txt`,
    );
    const fake = fakeExclusions({ preview: { files: 1234, examples } });
    const { startedAt, summary } = await renderFolders(fake, {
      picked: `${FOLDER}\\Temp`,
    });
    const add = button(en["folders.exclusions.add"]);
    await press(add);
    assert.deepEqual(startedAt, [FOLDER], "the dialog starts in the folder");
    let dialog = screen.getByRole("dialog");
    assert.match(dialog.textContent ?? "", /Remove 1,234 files/);
    assert.match(dialog.textContent ?? "", /on disk are not touched/);
    assert.equal(
      dialog.querySelector("li")?.textContent,
      `${FOLDER}\\Temp\\0.txt`,
    );
    assert.match(dialog.textContent ?? "", /and 1,224 more/);
    assert.deepEqual(fake.saved, [], "nothing is saved before confirming");

    const user = userEvent.setup();
    await user.keyboard("{Escape}");
    assert.equal(screen.queryByRole("dialog"), null);
    assert.equal(document.activeElement, add);
    assert.deepEqual(fake.saved, []);

    await press(add);
    dialog = screen.getByRole("dialog");
    await press(button(en["folders.exclusions.confirm.confirm"]));
    assert.deepEqual(fake.saved, [
      {
        kind: "add_subfolder",
        root_id: "root-1",
        path: `${FOLDER}\\Temp`,
      },
    ]);
    assert.equal(document.activeElement, summary);
    assert.match(summary.textContent ?? "", /\(1\)/);
  });

  test("ignoring_a_subfolder_without_indexed_files_is_saved_at_once", async () => {
    const fake = fakeExclusions();
    await renderFolders(fake, { picked: `${FOLDER}\\Temp` });
    await press(button(en["folders.exclusions.add"]));
    assert.equal(screen.queryByRole("dialog"), null);
    assert.equal(fake.saved.length, 1);
  });

  // SPEC-0014-R128
  test("taking_a_subfolder_off_the_list_asks_first", async () => {
    for (const [locale, label, title, effect] of [
      ["en", "Stop ignoring a\\b", /^Stop ignoring a\\b\?/, /starts indexing/],
      [
        "pt",
        "Deixar de ignorar a\\b",
        /^Deixar de ignorar a\\b\?/,
        /volta a indexar/,
      ],
    ] as const) {
      const fake = fakeExclusions({
        exclusions: {
          folders: [
            { root_id: "root-1", subfolders: ["a/b", "c"], unreadable: false },
          ],
        },
      });
      const { summary } = await renderFolders(fake, { locale });
      const remove = button(label);
      const user = userEvent.setup();
      await user.click(remove);
      const dialog = screen.getByRole("dialog");
      assert.match(dialog.textContent ?? "", title);
      assert.match(dialog.textContent ?? "", effect);
      assert.ok(dialog.textContent?.includes(`${FOLDER}\\a\\b`));
      const catalog = locale === "pt" ? pt : en;
      assert.equal(
        document.activeElement,
        button(catalog["folders.exclusions.stop.cancel"]),
        "a second Enter does no harm",
      );
      assert.deepEqual(fake.saved, [], "nothing is saved before confirming");

      await user.keyboard("{Escape}");
      assert.equal(screen.queryByRole("dialog"), null);
      assert.equal(document.activeElement, remove);
      assert.deepEqual(fake.saved, []);

      await press(remove);
      await press(button(catalog["folders.exclusions.stop.confirm"]));
      assert.equal(screen.queryByRole("dialog"), null);
      assert.deepEqual(fake.saved, [
        { kind: "remove_subfolder", root_id: "root-1", subfolder: "a/b" },
      ]);
      assert.equal(document.activeElement, summary, "the used button is gone");
      assert.match(summary.textContent ?? "", /\(1\)/);
      resetDom();
    }
  });

  test("a_cancelled_folder_dialog_changes_nothing", async () => {
    const fake = fakeExclusions();
    await renderFolders(fake, { picked: null });
    await press(button(en["folders.exclusions.add"]));
    assert.deepEqual(fake.previewed, []);
    assert.deepEqual(fake.saved, []);
  });

  // SPEC-0014-R128
  test("a_subfolder_outside_the_folder_is_refused", async () => {
    for (const [locale, reason] of [
      ["en", /D:\\Other is not inside this folder/],
      ["pt", /D:\\Other não fica dentro desta pasta/],
    ] as const) {
      const fake = fakeExclusions({
        preview: {
          refused: [{ text: "D:\\Other", reason: "outside_folder" }],
        },
      });
      await renderFolders(fake, { picked: "D:\\Other", locale });
      const catalog = locale === "pt" ? pt : en;
      await press(button(catalog["folders.exclusions.add"]));
      assert.match(screen.getByRole("alert").textContent ?? "", reason);
      assert.deepEqual(fake.saved, []);
      resetDom();
    }
  });

  // SPEC-0014-R128
  test("an_unreadable_list_is_shown_as_an_error", async () => {
    const fake = fakeExclusions({
      exclusions: {
        folders: [{ root_id: "root-1", subfolders: [], unreadable: true }],
      },
    });
    await renderFolders(fake);
    assert.match(
      screen.getByRole("alert").textContent ?? "",
      /can’t be read.*adds nothing new/,
    );
    assert.equal(
      screen.queryByRole("button", { name: en["folders.exclusions.add"] }),
      null,
      "nothing is added to a list that nobody can read",
    );
    await press(button(en["folders.exclusions.startOver"]));
    assert.deepEqual(fake.saved, [
      { kind: "clear_subfolders", root_id: "root-1" },
    ]);
    assert.equal(screen.queryByRole("alert"), null);
    assert.ok(button(en["folders.exclusions.add"]));
  });

  test("a_failed_change_shows_a_localized_error", async () => {
    const fake = fakeExclusions({ failure: true });
    await renderFolders(fake, { picked: `${FOLDER}\\Temp` });
    await press(button(en["folders.exclusions.add"]));
    assert.equal(
      screen.getByRole("alert").textContent,
      en["errors.exclusions.save"],
    );
  });
});
