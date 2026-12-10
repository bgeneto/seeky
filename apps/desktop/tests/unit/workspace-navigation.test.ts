import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { renderApp, resetApp, settle } from "../support/app.tsx";
import { parentPath } from "../../src/lib/paths.ts";
import { defaultHealth, defaultStatus } from "./desktop-fixtures.ts";
import { sampleHealthIssue } from "./folders-fixtures.ts";

afterEach(resetApp);

test("result_paths_preserve_the_platform_separator", () => {
  assert.equal(parentPath("/archive/notes/report.txt"), "archive/notes");
  assert.equal(parentPath("C:\\archive\\notes\\report.txt"), "archive\\notes");
});

test("local_files_groups_pdf_with_epub_and_describes_opt_in_image_ocr", async () => {
  for (const [locale, catalog, images] of [
    ["en", en, "Images"],
    ["pt", pt, "Imagens"],
  ] as const) {
    resetApp();
    renderApp(locale);
    await settle();
    fireEvent.click(
      screen.getByRole("button", { name: catalog["nav.folders"] }),
    );
    fireEvent.click(screen.getByText(catalog["folders.supported.title"]));

    assert.ok(screen.getByText("PDF / EPUB"));
    assert.equal(screen.queryByText("EPUB", { exact: true }), null);
    const description =
      screen.getByText(images).nextElementSibling?.textContent;
    assert.match(description ?? "", /PNG, JPEG, WebP, TIFF,? (?:and |e )BMP/);
    assert.match(description ?? "", /OCR.+(?:Settings|Configurações)/);
  }
});

// SPEC-0014-R112: the two new destinations belong to the Settings workspace.
test("settings_navigation_keeps_primary_destinations_and_resets_to_preferences", async () => {
  const { fake } = renderApp("en");
  await settle();
  const workspace = screen.getByRole("navigation", { name: "Workspace" });
  const entries = within(workspace).getAllByRole("button");
  assert.deepEqual(
    entries.map((button) => button.textContent),
    ["Search", "Local Files", "Settings"],
  );

  fireEvent.click(entries[2]);
  const preferences = screen.getByRole("heading", { name: "Preferences" });
  assert.equal(document.activeElement, preferences);
  const navigation = screen.getByRole("navigation", { name: "Settings pages" });
  const copy = en["settings.logs.copy"];
  assert.equal(screen.queryByRole("button", { name: copy }), null);
  assert.equal(fake.commands().includes("config_snapshot"), false);

  const diagnostics = within(navigation).getByRole("button", {
    name: "Diagnostics",
  });
  fireEvent.click(diagnostics);
  assert.equal(diagnostics.getAttribute("aria-current"), "page");
  assert.equal(
    document.activeElement,
    screen.getByRole("heading", { name: "Diagnostics" }),
  );
  assert.ok(screen.getByRole("button", { name: copy }));
  assert.equal(fake.commands().includes("config_snapshot"), false);

  fireEvent.click(within(navigation).getByRole("button", { name: "About" }));
  assert.ok(screen.getByText(en["settings.privacy.body"]));
  assert.equal(screen.queryByRole("button", { name: copy }), null);
  assert.equal(document.getElementById("settings-notices"), null);

  act(() => fake.emit("tray-open-settings", undefined));
  await settle();
  assert.equal(
    document.activeElement,
    screen.getByRole("heading", { name: "Preferences" }),
  );

  const user = userEvent.setup();
  await user.tab({ shift: true });
  assert.equal(
    document.activeElement,
    screen.getByRole("button", { name: "About" }),
  );
  await user.keyboard("{Enter}");
  assert.equal(
    document.activeElement,
    screen.getByRole("heading", { name: "About" }),
  );
  fireEvent.click(entries[2]);
  assert.equal(
    document.activeElement,
    screen.getByRole("heading", { name: "Preferences" }),
  );
});

// SPEC-0014-R36, R112: Local Files links directly to the technical index view.
test("folders_index_health_links_to_diagnostic_details", async () => {
  renderApp("pt");
  await settle();
  fireEvent.click(screen.getByRole("button", { name: pt["nav.folders"] }));
  fireEvent.click(
    screen.getByRole("button", { name: "Ver detalhes do índice" }),
  );
  assert.equal(
    document.activeElement,
    screen.getByRole("heading", { name: "Diagnósticos" }),
  );
  assert.equal(
    screen
      .getByRole("button", { name: "Índice" })
      .getAttribute("aria-expanded"),
    "true",
  );
});

// SPEC-0014-R58, R72: browse and reopen history without entering a query.
test("workspace_navigation_keeps_search_scoped_and_keyboard_reachable", async () => {
  renderApp("en", {
    searchHistory: [
      {
        id: "1",
        query: "Atlas",
        filters: {},
        recorded_at_ms: 1_800_000_000_000,
      },
    ],
  });
  await settle();
  const close = screen.queryByRole("button", { name: "Close", exact: true });
  if (close) fireEvent.click(close);
  await settle();

  const input = screen.getByRole("textbox", { name: "Search files" });
  fireEvent.click(screen.getByRole("button", { name: "History" }));
  await settle();
  assert.ok(screen.getByRole("option", { name: /^Atlas/ }));

  fireEvent.click(screen.getByRole("button", { name: "Local Files" }));
  await settle();
  assert.equal(screen.queryByRole("textbox", { name: "Search files" }), null);

  const help = screen.getByRole("button", { name: "Search tips" });
  fireEvent.click(help);
  const tips = screen.getByRole("dialog");
  fireEvent.keyDown(tips, { key: "Escape" });
  assert.equal(document.activeElement, help);
  assert.equal(screen.queryByRole("dialog"), null);

  fireEvent.keyDown(document, { key: "k", ctrlKey: true });
  await settle();
  assert.equal(
    document.activeElement,
    screen.getByRole("textbox", { name: "Search files" }),
  );
  assert.equal(input.id, "search-query");
});
// SPEC-0014-R36, R101: completed or failed indexing must clear stale progress,
// and the bar names a root, never the path the progress event carries.
test("index_status_replaces_progress_when_the_run_finishes", async () => {
  const status = defaultStatus();
  const { fake } = renderApp("en", { status });
  await settle();

  act(() => {
    status.health = defaultHealth({ indexing: true });
    fake.emitHealth(status.health);
    fake.emitProgress({
      phase: "scanning",
      current: 3,
      total: 8,
      file: "/fixtures/corpus",
      message: "",
    });
  });
  await settle();
  // No configured root holds that path, so the reindex shows no name at all
  // instead of the path's last segment.
  assert.ok(screen.getByRole("button", { name: "Reindexing" }));
  assert.equal(screen.queryByRole("button", { name: /corpus/ }), null);

  act(() => {
    status.health = defaultHealth({ issues: [sampleHealthIssue()] });
    fake.emitHealth(status.health);
  });
  await settle();
  assert.equal(screen.queryByRole("button", { name: /Reindexing/ }), null);
  assert.ok(screen.getByRole("button", { name: "Indexing needs attention" }));
});
