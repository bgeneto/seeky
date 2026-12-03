// Removing a folder deletes its indexed documents, so the remove button asks
// for confirmation first; nothing reaches `remove_root` until the user
// confirms, and Cancel or Escape leave the folder untouched.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { createElement } from "react";
import { fireEvent, screen } from "@testing-library/react";

import { FoldersView as FoldersScreen } from "../../src/indexing/FoldersView.tsx";
import { foldersView } from "../../src/indexing/folders.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import {
  sampleCapabilities,
  sampleHealth,
  sampleIndexStatus,
  sampleRoot,
} from "./folders-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const CATALOGS = { en, pt } as unknown as Record<
  CatalogLocale,
  Record<string, string>
>;

function renderFolders(removed: string[], locale: CatalogLocale = "en") {
  const view = foldersView({
    roots: [
      sampleRoot({
        id: "root-1",
        path: "C:\\Users\\example\\Bernhard",
        documents: 624,
      }),
    ],
    coverage: [],
    index: sampleIndexStatus(),
    health: sampleHealth(),
    capabilities: sampleCapabilities(),
    provisioning: { assets: [], failure: null },
    pendingScope: null,
  });
  return renderLocalized(
    createElement(FoldersScreen, {
      view,
      busy: false,
      onAdd: () => undefined,
      onRemove: (id: string) => removed.push(id),
      onToggleWatch: () => undefined,
      onReindexRoot: () => undefined,
      onReindexAll: () => undefined,
      onCancel: () => undefined,
      onPause: () => undefined,
      onResume: () => undefined,
      onFullSpeed: () => undefined,
      onApplyFirstRun: () => undefined,
    }),
    locale,
  );
}

function removeButton(locale: CatalogLocale = "en") {
  return screen.getByRole("button", {
    name: CATALOGS[locale]["folders.root.action.remove"],
  });
}

describe("folder removal asks for confirmation", () => {
  afterEach(resetDom);

  test("remove_button_opens_a_dialog_without_removing", () => {
    const removed: string[] = [];
    renderFolders(removed);
    fireEvent.click(removeButton());

    const dialog = screen.getByRole("dialog");
    assert.equal(dialog.getAttribute("aria-modal"), "true");
    assert.match(dialog.textContent ?? "", /Remove Bernhard\?/);
    assert.match(dialog.textContent ?? "", /624 indexed documents/);
    assert.match(dialog.textContent ?? "", /not touched/);
    assert.deepEqual(removed, [], "nothing is removed before confirming");
    assert.equal(
      document.activeElement?.textContent,
      en["folders.remove.cancel"],
      "focus starts on the safe choice",
    );
  });

  test("cancel_and_escape_keep_the_folder", () => {
    const removed: string[] = [];
    renderFolders(removed);

    fireEvent.click(removeButton());
    fireEvent.click(
      screen.getByRole("button", { name: en["folders.remove.cancel"] }),
    );
    assert.equal(screen.queryByRole("dialog"), null);
    assert.equal(document.activeElement, removeButton(), "focus returns");

    fireEvent.click(removeButton());
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    assert.equal(screen.queryByRole("dialog"), null);
    assert.deepEqual(removed, []);
  });

  test("confirm_removes_the_folder_once", () => {
    const removed: string[] = [];
    renderFolders(removed);
    fireEvent.click(removeButton());
    const dialog = screen.getByRole("dialog");
    const confirm = Array.from(dialog.querySelectorAll("button")).find(
      (button) => button.textContent === en["folders.remove.confirm"],
    );
    assert.ok(confirm);
    fireEvent.click(confirm);
    assert.deepEqual(removed, ["root-1"]);
    assert.equal(screen.queryByRole("dialog"), null);
  });

  test("the_dialog_is_localized_in_portuguese", () => {
    renderFolders([], "pt");
    fireEvent.click(removeButton("pt"));
    const dialog = screen.getByRole("dialog");
    assert.match(dialog.textContent ?? "", /Remover Bernhard\?/);
    assert.match(dialog.textContent ?? "", /Cancelar/);
  });
});
