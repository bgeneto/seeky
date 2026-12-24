// The Settings surface's lifecycle under React StrictMode's development effect
// replay. `main.tsx` mounts the app under `StrictMode`, whose replay runs
// setup, cleanup, setup without remounting, and the App disposes both
// controllers from unmount-only effects. A terminal dispose therefore leaves
// the controller the view keeps rendering inert: the same defect F1 recorded
// for the query field (docs/validation/2026-12-01-desktop-manual-validation.md)
// left Settings reading nothing under `npm run tauri dev`.
// SPEC-0014 R42, R43, R45, R63, §5.11.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { renderApp, resetApp, settle } from "../support/app.tsx";
import { openSettingsPage } from "../support/settings.ts";

const catalog = en as Record<string, string>;

async function openSettings(): Promise<ReturnType<typeof renderApp>["fake"]> {
  const user = userEvent.setup();
  const { fake } = renderApp("en");
  await settle();
  await user.click(
    screen.getByRole("button", { name: catalog["nav.settings"] }),
  );
  await settle();
  return fake;
}

afterEach(() => {
  resetApp();
});

describe("settings lifecycle under Strict Mode", () => {
  test("settings_sources_are_read_after_the_strict_mode_effect_replay", async () => {
    const fake = await openSettings();
    const commands = fake.commands();

    for (const command of [
      "get_provider_diagnostics",
      "get_notices",
      "get_code_indexing",
      "get_reranking_enabled",
      "get_capabilities",
    ]) {
      assert.ok(
        commands.includes(command),
        `${command} runs when the view opens under the replay`,
      );
    }
    await openSettingsPage("performance");
    assert.ok(
      screen.getByText(catalog["settings.provider.title"]),
      "the provider policy card renders from the read state",
    );
  });

  test("the_diagnostics_disclosure_still_reads_the_snapshot", async () => {
    const user = userEvent.setup();
    const fake = await openSettings();

    await user.click(
      screen.getByRole("button", {
        name: catalog["settings.navigation.diagnostics"],
      }),
    );
    await user.click(
      screen.getByRole("button", {
        name: catalog["settings.navigation.configuration"],
      }),
    );
    await settle();

    assert.ok(
      fake.commands().includes("config_snapshot"),
      "opening the disclosure reads config_snapshot through the command (R42)",
    );
    assert.ok(
      screen.getByText(catalog["settings.diagnostics.snapshotTitle"]),
      "the snapshot renders",
    );
  });
});
