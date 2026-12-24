// The pages of Settings (SPEC-0014-R112), over the real App.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { renderApp, resetApp, settle } from "../support/app.tsx";
import type { FakeDesktop } from "./desktop-fixtures.ts";

function replyWithPatterns(fake: FakeDesktop, patterns: string[]): void {
  const exclusions = { patterns, patterns_unreadable: false, folders: [] };
  fake.setReply("get_exclusions", exclusions);
  fake.setReply("preview_exclusions", { files: 0, examples: [], refused: [] });
  fake.setReply("set_exclusions", { refused: [], exclusions });
}

describe("Settings pages", () => {
  afterEach(resetApp);

  // SPEC-0014-R129
  test("an_unsaved_pattern_draft_survives_a_change_of_page", async () => {
    const { fake } = renderApp("en");
    replyWithPatterns(fake, ["*.tmp"]);
    await settle();
    const user = userEvent.setup();
    const field = () =>
      screen.getByRole<HTMLTextAreaElement>("textbox", {
        name: en["settings.indexing.ignore.label"],
      });
    const open = async (name: string) => {
      const pages = screen.getByRole("navigation", { name: "Settings pages" });
      await user.click(within(pages).getByRole("button", { name }));
      await settle();
    };

    await user.click(screen.getByRole("button", { name: en["nav.settings"] }));
    await settle();
    await user.type(field(), "{Enter}backup/");
    await open("Diagnostics");
    await open("Preferences");
    assert.equal(field().value, "*.tmp\nbackup/");
    assert.equal(fake.commands().includes("set_exclusions"), false);

    // Saved, the field shows the list the engine keeps, here and on return.
    replyWithPatterns(fake, ["backup/"]);
    await user.click(
      screen.getByRole("button", { name: en["settings.indexing.ignore.save"] }),
    );
    await settle();
    assert.equal(field().value, "backup/");
    await open("Diagnostics");
    await open("Preferences");
    assert.equal(field().value, "backup/");
  });
});
