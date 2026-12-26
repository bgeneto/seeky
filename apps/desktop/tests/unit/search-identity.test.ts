// SPEC-0014-R136: a row, the selection, and the open preview are known by the
// document. The real App runs over the fake transport, and each test pushes the
// lists that the engine would send.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { act, fireEvent, screen } from "@testing-library/react";
import { createElement } from "react";

import { COMMANDS } from "../../src/api/desktop.ts";
import type { TextContextWindow } from "../../src/api/types.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { SearchView } from "../../src/search/SearchView.tsx";
import { fakeSearch } from "./desktop-fixtures.ts";
import {
  makeHit,
  makeSnippet,
  makeUpdate,
  type UpdateOptions,
} from "./search-fixtures.ts";
import { renderApp, resetApp, settle, submitQuery } from "../support/app.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]);

function searchInput(): HTMLElement {
  return screen.getByLabelText(en["search.input.label"]);
}

async function startApp() {
  const { fake } = renderApp();
  await settle();
  let sequence = 0;

  return {
    fake,
    /** One list of the newest session. */
    async emit(options: UpdateOptions) {
      const index = fake.channels.length - 1;
      sequence += 1;
      await act(async () => {
        fake.emitSearch(
          index,
          makeUpdate({ session_id: index + 1, sequence, ...options }),
        );
      });
      await settle();
    },
    /** The arguments of every call of one command, in order. */
    sent(command: string): Record<string, unknown>[] {
      return fake.invocations
        .filter((call) => call.command === command)
        .map((call) => call.args ?? {});
    },
  };
}

function row(title: string): HTMLElement {
  const found = screen
    .getAllByRole("option")
    .find((option) => option.textContent?.includes(title));
  assert.ok(found, `no row ${title}`);
  return found;
}

function selectedTitles(): string[] {
  return screen
    .queryAllByRole("option")
    .filter((option) => option.getAttribute("aria-selected") === "true")
    .map((option) => option.querySelector(".result-title")?.textContent ?? "");
}

function preview(): HTMLElement | null {
  return screen.queryByRole("complementary");
}

function previewTitle(): string {
  return preview()?.querySelector("h3")?.textContent ?? "";
}

function previewText(): string {
  return preview()?.querySelector(".preview-body")?.textContent ?? "";
}

function button(name: string): HTMLElement {
  return screen.getByRole("button", { name });
}

function pressed(name: string): string | null {
  return button(name).getAttribute("aria-pressed");
}

async function click(element: HTMLElement) {
  fireEvent.click(element);
  await settle();
}

function window_(snippet: string): TextContextWindow {
  return {
    before: "",
    snippet,
    after: "",
    leading_truncated: false,
    trailing_truncated: false,
    aligned: true,
  };
}

/** A snippet on one page, with a window that a request can be told by. */
function onPage(hitIndex: number, page: number) {
  return makeSnippet(hitIndex, [], {
    start_utf8: page,
    end_utf8: page + 100,
    locator: { kind: "page", page },
  });
}

describe("a row is a document (SPEC-0014 R136)", () => {
  afterEach(() => {
    resetApp();
    resetDom();
  });

  test("a_better_passage_keeps_selection_and_preview", async () => {
    const app = await startApp();
    app.fake.setReply(COMMANDS.getPreviewInfo, { kind: "pdf", pages: 9 });
    app.fake.setReply(COMMANDS.getPreviewPage, PNG);
    // The context of the first passage answers late.
    let answerFirst: (window: TextContextWindow) => void = () => undefined;
    app.fake.setReply(
      COMMANDS.getPreviewContext,
      new Promise<TextContextWindow>((resolve) => {
        answerFirst = resolve;
      }),
    );

    await submitQuery("needle");
    await app.emit({
      hits: [makeHit("b", 5), makeHit("a", 1)],
      snippets: [onPage(1, 2)],
    });
    await click(row("title-a"));
    const selectedRow = row("title-a");
    await click(button("150%"));
    await click(button(en["preview.details.show"]));
    await click(button(en["preview.mode.text"]));

    app.fake.setReply(COMMANDS.getPreviewContext, window_("second passage"));
    await app.emit({
      stage: "hybrid",
      hits: [makeHit("a", 2), makeHit("b", 5)],
      snippets: [onPage(0, 7)],
    });

    assert.deepEqual(selectedTitles(), ["title-a"]);
    assert.equal(row("title-a"), selectedRow, "the row is not remounted");
    assert.equal(
      screen.getByRole("listbox").getAttribute("aria-activedescendant"),
      row("title-a").id,
      "the keyboard position stays on the document",
    );
    assert.equal(previewTitle(), "title-a");
    assert.equal(pressed(en["preview.mode.text"]), "true", "the view stays");
    assert.ok(button(en["preview.details.hide"]), "the details stay open");
    assert.match(previewText(), /second passage/);

    await act(async () => {
      answerFirst(window_("first passage"));
    });
    await settle();
    assert.doesNotMatch(previewText(), /first passage/);
    assert.match(previewText(), /second passage/);

    // The same passage again asks for nothing.
    await app.emit({
      stage: "refined",
      hits: [makeHit("a", 2), makeHit("b", 5)],
      snippets: [onPage(0, 7)],
    });

    assert.deepEqual(
      app.sent(COMMANDS.getPreviewContext).map((args) => args.chunkId),
      [1, 2],
    );
    assert.equal(app.sent(COMMANDS.getDocument).length, 1);
    assert.equal(app.sent(COMMANDS.getPreviewInfo).length, 1);

    await click(button(en["preview.mode.page"]));
    assert.equal(pressed("150%"), "true", "the zoom stays");
    assert.equal(app.sent(COMMANDS.getPreviewPage).at(-1)?.page, 7);
  });

  test("a_better_passage_without_a_snippet_yet_is_asked_for_with_it", async () => {
    const app = await startApp();
    app.fake.setReply(COMMANDS.getPreviewContext, window_("first passage"));
    await submitQuery("needle");
    await app.emit({ hits: [makeHit("a", 1)], snippets: [onPage(0, 2)] });
    await click(row("title-a"));
    assert.match(previewText(), /first passage/);

    await app.emit({ stage: "hybrid", hits: [makeHit("a", 2)] });
    assert.doesNotMatch(previewText(), /first passage/);
    assert.equal(app.sent(COMMANDS.getPreviewContext).length, 1);

    app.fake.setReply(COMMANDS.getPreviewContext, window_("second passage"));
    await app.emit({
      stage: "refined",
      is_final: true,
      hits: [makeHit("a", 2)],
      snippets: [onPage(0, 7)],
    });

    assert.match(previewText(), /second passage/);
    assert.deepEqual(
      app
        .sent(COMMANDS.getPreviewContext)
        .map((args) => [args.chunkId, args.snippetStartUtf8]),
      [
        [1, 2],
        [2, 7],
      ],
    );
  });

  test("a_new_passage_shows_its_own_page", async () => {
    const app = await startApp();
    app.fake.setReply(COMMANDS.getPreviewInfo, { kind: "pdf", pages: 9 });
    app.fake.setReply(COMMANDS.getPreviewPage, PNG);
    const shownPage = () => app.sent(COMMANDS.getPreviewPage).at(-1)?.page;
    const passage = async (chunkId: number, page: number) => {
      await app.emit({
        hits: [makeHit("a", chunkId)],
        snippets: [onPage(0, page)],
      });
    };
    await submitQuery("needle");
    await passage(1, 2);
    await click(row("title-a"));
    await click(button(en["preview.page.next"]));
    assert.equal(shownPage(), 3, "the person turned the page");

    // The same passage keeps the page that the person chose.
    await passage(1, 2);
    assert.match(preview()?.textContent ?? "", /Page 3 of 9/);
    await passage(2, 7);
    assert.equal(shownPage(), 7);
    await passage(1, 2);
    assert.match(preview()?.textContent ?? "", /Page 2 of 9/);
  });

  test("a_quick_list_without_the_document_keeps_its_preview", async () => {
    const app = await startApp();
    await submitQuery("needle");
    await app.emit({
      is_final: true,
      hits: [makeHit("a", 1), makeHit("b", 1)],
    });
    await click(row("title-a"));

    await submitQuery("needle more");
    await app.emit({ hits: [makeHit("b", 1)] });
    assert.deepEqual(selectedTitles(), [], "no row is marked");
    assert.equal(
      screen.getByRole("listbox").getAttribute("aria-activedescendant"),
      null,
    );
    assert.equal(previewTitle(), "title-a", "the preview stays");

    await app.emit({
      stage: "hybrid",
      hits: [makeHit("b", 1), makeHit("a", 1)],
    });
    assert.deepEqual(selectedTitles(), ["title-a"]);
    assert.equal(previewTitle(), "title-a");
    assert.equal(app.sent(COMMANDS.getPreviewContext).length, 1);
  });

  test("a_document_that_leaves_takes_its_preview_with_it", async () => {
    const app = await startApp();
    const three = [makeHit("c", 1), makeHit("a", 1), makeHit("b", 1)];

    // A final list lacks it.
    await submitQuery("needle");
    await app.emit({ is_final: true, hits: three });
    await click(row("title-a"));
    await submitQuery("needle more");
    await app.emit({ hits: three });
    button(en["preview.action.close"]).focus();

    await app.emit({
      stage: "refined",
      is_final: true,
      hits: [makeHit("c", 1), makeHit("b", 1), makeHit("d", 1)],
    });
    const list = screen.getByRole("listbox");
    assert.equal(preview(), null);
    assert.deepEqual(selectedTitles(), [], "no other row becomes selected");
    assert.equal(document.activeElement, list, "the focus goes to the list");
    fireEvent.keyDown(list, { key: "ArrowDown" });
    assert.deepEqual(selectedTitles(), ["title-b"], "from the lost place");

    // The search ends without a final list.
    await click(row("title-b"));
    await submitQuery("other");
    await app.emit({ hits: [makeHit("c", 1)] });
    assert.equal(previewTitle(), "title-b");
    await click(button(en["search.action.stop"]));
    assert.equal(preview(), null);
    assert.deepEqual(selectedTitles(), []);

    // The list is removed.
    await click(row("title-c"));
    assert.equal(previewTitle(), "title-c");
    await click(button(en["search.input.action.clear"]));
    assert.equal(preview(), null);
    fireEvent.change(searchInput(), { target: { value: "other" } });
    assert.deepEqual(selectedTitles(), [], "the selection ended with it");
  });

  test("a_selected_copy_moves_to_the_row_that_holds_it", async () => {
    const app = await startApp();
    await submitQuery("needle");
    await app.emit({
      hits: [makeHit("copy", 4), makeHit("original", 3)],
      snippets: [onPage(0, 1)],
    });
    await click(row("title-copy"));

    const copies = {
      count: 1,
      files: [{ doc_id: "copy", path: "C:\\docs\\copy.pdf" }],
    };
    // This list has no snippets yet: the context waits for the passage.
    const hits = [makeHit("x", 1), makeHit("original", 3, 1, { copies })];
    await app.emit({ stage: "hybrid", hits });
    assert.equal(app.sent(COMMANDS.getPreviewContext).at(-1)?.id, "copy");
    await app.emit({ stage: "refined", hits, snippets: [onPage(1, 2)] });

    assert.deepEqual(selectedTitles(), ["title-original"]);
    assert.equal(previewTitle(), "title-original");
    assert.equal(app.sent(COMMANDS.getDocument).at(-1)?.id, "original");
    const context = app.sent(COMMANDS.getPreviewContext).at(-1);
    assert.deepEqual([context?.id, context?.chunkId], ["original", 3]);
  });

  test("the_menu_of_a_row_acts_on_its_present_passage", async () => {
    const { fake, controller } = fakeSearch();
    controller.setDraft("needle");
    const copied: string[] = [];
    renderLocalized(
      createElement(SearchView, {
        controller,
        onOpenPreview: () => undefined,
        onResultAction: (_action, chosen) => copied.push(chosen.hit.snippet),
        roots: [],
      }),
    );
    await act(async () => {
      await controller.submit();
    });
    const emit = (sequence: number, chunkId: number, snippet: string) => {
      act(() => {
        fake.emitSearch(
          0,
          makeUpdate({
            sequence,
            hits: [makeHit("a", chunkId, 1, { snippet })],
          }),
        );
      });
    };

    emit(1, 1, "first passage");
    fireEvent.contextMenu(row("title-a"), { clientX: 10, clientY: 10 });
    emit(2, 2, "second passage");
    fireEvent.click(
      screen.getByRole("menuitem", {
        name: en["search.contextMenu.copySnippet"],
      }),
    );

    assert.deepEqual(copied, ["second passage"]);
  });
});
