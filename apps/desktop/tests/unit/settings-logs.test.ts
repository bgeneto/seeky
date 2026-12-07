// SPEC-0017-R6, R14, R15 (WP-8.6): the local log in Settings — the detailed
// logging switch, "Open logs folder", "Copy diagnostics" — and the UI notices
// the shell logs by message key only.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { createDesktopApi } from "../../src/api/desktop.ts";
import { uiLogEntry } from "../../src/app/viewModel.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { createSettingsController } from "../../src/settings/controller.ts";
import { SettingsView } from "../../src/settings/SettingsView.tsx";
import {
  defaultHealthView,
  defaultStatus,
  fakeDesktopTransport,
} from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

async function settle(): Promise<void> {
  await act(async () => {
    for (let step = 0; step < 12; step += 1) await Promise.resolve();
  });
}

function startController(detailed = false) {
  const fake = fakeDesktopTransport();
  fake.setReply("get_detailed_logging", detailed);
  const controller = createSettingsController(createDesktopApi(fake.transport));
  controller.start();
  return { fake, controller };
}

async function mountSettings(locale: "en" | "pt", detailed = false) {
  const { fake, controller } = startController(detailed);
  const view = renderLocalized(
    createElement(SettingsView, {
      controller,
      status: defaultStatus(),
      health: defaultHealthView(),
      preference: "system",
      onPreference: () => undefined,
      themePreference: "system",
      onThemePreference: () => undefined,
      searchLimit: 24,
      onSearchLimitChange: () => undefined,
      probing: null,
      onChoosePolicy: () => undefined,
    }),
    locale,
  );
  await settle();
  const strings = locale === "en" ? en : pt;
  await userEvent.click(
    screen.getByRole("button", {
      name: strings["settings.navigation.diagnostics"],
    }),
  );
  await settle();
  return { fake, controller, view, strings };
}

describe("settings controller: local log (SPEC-0017 R6, R15)", () => {
  // SPEC-0017-R6: the switch reads the shell's value and the reply wins.
  test("detailed_logging_is_read_at_start_and_set_by_reply", async () => {
    const { fake, controller } = startController(true);
    await settle();
    assert.equal(controller.getState().detailedLogging, true);

    fake.setReply("set_detailed_logging", false);
    await controller.setDetailedLogging(false);
    assert.equal(controller.getState().detailedLogging, false);
    const call = fake.invocations.find(
      (entry) => entry.command === "set_detailed_logging",
    );
    assert.deepEqual(call?.args, { enabled: false });
  });

  // SPEC-0017-R15: the text goes only to the writer the view passes.
  test("copy_diagnostics_hands_the_text_to_the_writer", async () => {
    const { fake, controller } = startController();
    await settle();
    fake.setReply("get_diagnostics_text", "## Startup record\nos=windows");
    const written: string[] = [];
    await controller.copyDiagnostics(async (text) => {
      written.push(text);
    });
    assert.deepEqual(written, ["## Startup record\nos=windows"]);
    assert.equal(controller.getState().diagnosticsCopied, true);
    assert.equal(controller.getState().logsError, null);
  });

  // SPEC-0017-R15: a failed read or write is a localized error, not a throw.
  test("copy_and_open_failures_show_the_logs_error", async () => {
    const { fake, controller } = startController();
    await settle();
    await controller.copyDiagnostics(async () => {
      throw new Error("clipboard denied");
    });
    assert.equal(controller.getState().diagnosticsCopied, false);
    assert.equal(controller.getState().logsError, "errors.settings.logs");

    await controller.openLogsFolder();
    assert.equal(controller.getState().logsError, null);
    assert.ok(fake.commands().includes("open_logs_folder"));

    fake.failNext("open_logs_folder", "no folder");
    await controller.openLogsFolder();
    assert.equal(controller.getState().logsError, "errors.settings.logs");
  });
});

describe("settings view: local log (SPEC-0017 R6, R15)", () => {
  afterEach(resetDom);

  for (const locale of ["en", "pt"] as const) {
    test(`logs_block_renders_switch_and_actions_${locale}`, async () => {
      const { fake, view, strings } = await mountSettings(locale);
      assert.ok(
        screen.getByRole("heading", { name: strings["settings.logs.title"] }),
      );
      const sw = screen.getByRole("switch", {
        name: strings["settings.logs.detailed"],
      });
      assert.equal(sw.getAttribute("aria-checked"), "false");
      assert.ok(
        screen.getByRole("button", {
          name: strings["settings.logs.openFolder"],
        }),
      );
      assert.ok(
        screen.getByRole("button", { name: strings["settings.logs.copy"] }),
      );

      // SPEC-0017-R6: toggling sends the inverse and shows the reply.
      fake.setReply("set_detailed_logging", true);
      await userEvent.click(sw);
      await settle();
      assert.deepEqual(
        fake.invocations.find((call) => call.command === "set_detailed_logging")
          ?.args,
        { enabled: true },
      );
      assert.equal(
        screen
          .getByRole("switch", { name: strings["settings.logs.detailed"] })
          .getAttribute("aria-checked"),
        "true",
      );
      view.unmount();
    });
  }

  test("open_logs_folder_failure_shows_an_alert", async () => {
    const { fake, view, strings } = await mountSettings("en");
    fake.failNext("open_logs_folder", "no folder");
    await userEvent.click(
      screen.getByRole("button", { name: strings["settings.logs.openFolder"] }),
    );
    await settle();
    assert.equal(
      screen.getByRole("alert").textContent,
      strings["errors.settings.logs"],
    );
    view.unmount();
  });
});

describe("ui notices in the log (SPEC-0017 R14)", () => {
  // SPEC-0017-R14: only the key and a level reach the log, never values.
  test("ui_log_entry_maps_errors_and_folder_notices_by_key", () => {
    assert.deepEqual(uiLogEntry("errors.settings.logs"), {
      level: "error",
      key: "errors.settings.logs",
    });
    assert.deepEqual(
      uiLogEntry({
        key: "folders.notice.removed",
        values: { folder: "C:/private/folder" },
      } as never),
      { level: "info", key: "folders.notice.removed" },
    );
    assert.equal(uiLogEntry("search.placeholder" as never), null);
    const logged = JSON.stringify(
      uiLogEntry({
        key: "folders.notice.removed",
        values: { folder: "C:/private/folder" },
      } as never),
    );
    assert.ok(!logged.includes("private"), "a notice value reached the entry");
  });
});
