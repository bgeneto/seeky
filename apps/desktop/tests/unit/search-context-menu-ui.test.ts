import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, fireEvent, screen } from "@testing-library/react";

import { COMMANDS } from "../../src/api/desktop.ts";
import type { SearchHit } from "../../src/api/types.ts";
import type { ResultMenuAction } from "../../src/search/contextMenu.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { defaultStatus, fakeSearch } from "./desktop-fixtures.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { renderApp, resetApp, settle } from "../support/app.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

const copy = en as Record<string, string>;

function sampleHits(): SearchHit[] {
  return [
    makeHit("doc-1", 1, 0.92, {
      path: "\\\\?\\C:\\Users\\demo\\docs\\conta-luz.pdf",
      title: "conta-luz",
      ext: "pdf",
      snippet: "DANFE - DOCUMENTO AUXILIAR",
      page: 1,
    }),
    makeHit("doc-2", 2, 0.71, {
      path: "\\\\?\\C:\\Users\\demo\\docs\\empty-snippet.txt",
      title: "empty-snippet",
      ext: "txt",
      snippet: "   ",
    }),
  ];
}

async function mountSearchWithResults(
  onResultAction: (action: ResultMenuAction, docId: string) => void = () =>
    undefined,
) {
  const { fake, controller } = fakeSearch();
  controller.setDraft("conta");
  const view = renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      onResultAction: (action, row) => onResultAction(action, row.hit.doc_id),
      roots: [
        {
          id: "r1",
          path: "C:\\Users\\demo\\docs",
          documents: 2,
          watch_enabled: true,
        },
      ],
    }),
  );
  await act(async () => {
    await controller.submit();
  });
  act(() => {
    fake.emitSearch(
      0,
      makeUpdate({
        session_id: 1,
        stage: "Instant",
        hits: sampleHits(),
        is_final: true,
      }),
    );
  });
  return { fake, controller, view };
}

describe("search result context menu UI", () => {
  afterEach(() => {
    resetApp();
    resetDom();
  });

  test("right_click_on_result_selects_row_and_opens_context_menu", async () => {
    await mountSearchWithResults();

    const rows = screen.getAllByRole("option");
    assert.equal(rows.length, 2);
    assert.equal(rows[0].getAttribute("aria-selected"), "false");
    assert.equal(rows[1].getAttribute("aria-selected"), "false");

    // Right-click the second row (blank snippet -> 5 actions, no Copy snippet).
    const event = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
      clientX: 140,
      clientY: 220,
    });
    act(() => {
      rows[1].dispatchEvent(event);
    });
    assert.equal(event.defaultPrevented, true);
    assert.equal(rows[1].getAttribute("aria-selected"), "true");

    const menu = screen.getByRole("menu", {
      name: copy["search.contextMenu.label"],
    });
    assert.ok(menu);
    const items = screen.getAllByRole("menuitem");
    assert.deepEqual(
      items.map((el) => el.textContent),
      [
        copy["search.contextMenu.open"],
        copy["search.contextMenu.reveal"],
        copy["search.contextMenu.copyFile"],
        copy["search.contextMenu.copyPath"],
        copy["search.contextMenu.copyFileName"],
      ],
    );

    // Right-click the first row (has snippet -> includes Copy snippet).
    fireEvent.contextMenu(rows[0], { clientX: 120, clientY: 160 });
    assert.equal(rows[0].getAttribute("aria-selected"), "true");
    assert.equal(screen.getAllByRole("menuitem").length, 6);
    assert.ok(
      screen.getByRole("menuitem", {
        name: copy["search.contextMenu.copySnippet"],
      }),
    );
  });

  test("context_menu_closes_on_escape_and_outside_click", async () => {
    await mountSearchWithResults();
    const firstRow = screen.getAllByRole("option")[0];

    fireEvent.contextMenu(firstRow, { clientX: 100, clientY: 100 });
    const menu = screen.getByRole("menu");
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    fireEvent.keyDown(menu, { key: "Escape" });
    assert.equal(screen.queryByRole("menu"), null);

    fireEvent.contextMenu(firstRow, { clientX: 100, clientY: 100 });
    assert.ok(screen.getByRole("menu"));
    fireEvent.mouseDown(document.body);
    assert.equal(screen.queryByRole("menu"), null);
  });

  test("context_menu_actions_dispatch_ipc_and_clipboard_with_toast", async () => {
    const copiedTexts: string[] = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (text: string) => {
          copiedTexts.push(text);
        },
      },
    });

    const { fake } = renderApp("en", {
      status: defaultStatus({
        roots: [
          {
            id: "r1",
            path: "C:\\Users\\demo\\docs",
            documents: 2,
            watch_enabled: true,
          },
        ],
      }),
    });
    await settle();

    const searchInput =
      document.querySelector<HTMLInputElement>(".searchbox input")!;
    assert.ok(searchInput, "search input renders");
    fireEvent.change(searchInput, { target: { value: "conta" } });
    fireEvent.keyDown(searchInput, { key: "Enter" });
    await settle();

    act(() => {
      fake.emitSearch(
        0,
        makeUpdate({
          session_id: 1,
          stage: "Instant",
          hits: sampleHits(),
          is_final: true,
        }),
      );
    });
    await settle();

    const firstRow = screen.getAllByRole("option")[0];

    // 1. Open
    fireEvent.contextMenu(firstRow, { clientX: 100, clientY: 100 });
    fireEvent.click(
      screen.getByRole("menuitem", { name: copy["search.contextMenu.open"] }),
    );
    await settle();
    assert.ok(
      fake.invocations.some(
        (call) =>
          call.command === COMMANDS.openDocument &&
          (call.args as { id?: string })?.id === "doc-1",
      ),
    );

    // 2. Show in folder
    fireEvent.contextMenu(firstRow, { clientX: 100, clientY: 100 });
    fireEvent.click(
      screen.getByRole("menuitem", { name: copy["search.contextMenu.reveal"] }),
    );
    await settle();
    assert.ok(
      fake.invocations.some(
        (call) =>
          call.command === COMMANDS.revealDocument &&
          (call.args as { id?: string })?.id === "doc-1",
      ),
    );

    // 3. Copy file -> IPC + toast
    fireEvent.contextMenu(firstRow, { clientX: 100, clientY: 100 });
    fireEvent.click(
      screen.getByRole("menuitem", {
        name: copy["search.contextMenu.copyFile"],
      }),
    );
    await settle();
    assert.ok(
      fake.invocations.some(
        (call) =>
          call.command === COMMANDS.copyDocumentFile &&
          (call.args as { id?: string })?.id === "doc-1",
      ),
    );
    assert.ok(
      screen.getAllByText(copy["search.contextMenu.copiedFile"]).length > 0,
    );

    // 4. Copy path, Copy file name, Copy snippet
    fireEvent.contextMenu(firstRow, { clientX: 100, clientY: 100 });
    fireEvent.click(
      screen.getByRole("menuitem", {
        name: copy["search.contextMenu.copyPath"],
      }),
    );
    await settle();

    fireEvent.contextMenu(firstRow, { clientX: 100, clientY: 100 });
    fireEvent.click(
      screen.getByRole("menuitem", {
        name: copy["search.contextMenu.copyFileName"],
      }),
    );
    await settle();

    fireEvent.contextMenu(firstRow, { clientX: 100, clientY: 100 });
    fireEvent.click(
      screen.getByRole("menuitem", {
        name: copy["search.contextMenu.copySnippet"],
      }),
    );
    await settle();

    assert.deepEqual(copiedTexts, [
      "C:\\Users\\demo\\docs\\conta-luz.pdf",
      "conta-luz.pdf",
      "DANFE - DOCUMENTO AUXILIAR",
    ]);
  });

  test("suppresses_default_context_menu_on_non_editable_surfaces", async () => {
    renderApp("en");
    await settle();

    const chromeEvent = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    document.body.dispatchEvent(chromeEvent);
    assert.equal(chromeEvent.defaultPrevented, true);

    const searchInput =
      document.querySelector<HTMLInputElement>(".searchbox input")!;
    assert.ok(searchInput);
    const inputEvent = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    searchInput.dispatchEvent(inputEvent);
    assert.equal(inputEvent.defaultPrevented, false);
  });
});
