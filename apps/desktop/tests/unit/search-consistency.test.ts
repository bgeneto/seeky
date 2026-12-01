// F4 of docs/validation/2026-12-01-desktop-manual-validation.md: after a
// Folders round trip the retained list sat beside "No results yet", and
// clearing the query left the previous preview on the empty search screen.
// These tests drive the app composition root under Strict Mode and assert that
// the list, the status line, the empty state, and the preview agree
// (SPEC-0014 R25, R50, R59, §5.6, §5.10).
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { renderApp, resetApp, settle } from "../support/app.tsx";

const catalog = en as Record<string, string>;

function rows(): HTMLElement[] {
  return [
    ...document.querySelectorAll<HTMLElement>(
      '[role="listbox"] [role="option"]',
    ),
  ];
}

function previewPane(): Element | null {
  return document.querySelector(".preview");
}

function clearButton(): HTMLElement {
  const button = document.querySelector<HTMLElement>(
    `button[aria-label="${catalog["search.input.action.clear"]}"]`,
  );
  assert.ok(button, "the clear control renders while a draft exists");
  return button;
}

function headLine(): string | null {
  return document.querySelector(".results-head")?.textContent ?? null;
}

async function searchWithTwoHits(): Promise<
  ReturnType<typeof renderApp>["fake"]
> {
  const user = userEvent.setup();
  const { fake } = renderApp("en");
  await settle();
  const input = screen.getByPlaceholderText(
    catalog["search.input.placeholder"],
  );
  await user.type(input, "renewal{Enter}");
  await settle();
  act(() => {
    fake.emitSearch(
      0,
      makeUpdate({
        is_final: true,
        stage: "refined",
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
  });
  await settle();
  return fake;
}

async function openFirstPreview(): Promise<void> {
  const user = userEvent.setup();
  const list = screen.getByRole("listbox");
  list.focus();
  await user.keyboard("{ArrowDown}{Enter}");
  await settle();
}

afterEach(() => {
  resetApp();
});

describe("search surface consistency (F4)", () => {
  test("a_retained_list_is_not_announced_as_no_results_yet", async () => {
    const user = userEvent.setup();
    await searchWithTwoHits();
    assert.equal(rows().length, 2, "the emission rendered two rows");

    await user.click(
      screen.getByRole("button", { name: catalog["nav.folders"] }),
    );
    await settle();
    await user.click(
      screen.getByRole("button", { name: catalog["nav.search"] }),
    );
    await settle();

    assert.equal(rows().length, 2, "the list survived the round trip");
    assert.equal(
      screen.queryByText(catalog["search.status.noResultsYet"]) === null,
      true,
      "a retained list is never announced as no results yet",
    );
    assert.notEqual(
      headLine(),
      catalog["search.status.noResultsYet"],
      "the header agrees with the rows",
    );
  });

  test("clearing_the_query_discards_the_preview", async () => {
    const user = userEvent.setup();
    await searchWithTwoHits();
    await openFirstPreview();
    assert.ok(previewPane(), "the preview opened");

    await user.click(clearButton());
    await settle();

    assert.equal(rows().length, 0, "the clear emptied the list");
    assert.equal(
      previewPane() === null,
      true,
      "the preview does not outlive the row it followed",
    );
  });

  test("a_late_document_reply_does_not_reopen_a_cleared_preview", async () => {
    const user = userEvent.setup();
    const fake = await searchWithTwoHits();
    let release: (value: unknown) => void = () => undefined;
    fake.setReply(
      "get_document",
      new Promise((resolve) => {
        release = resolve;
      }),
    );

    await openFirstPreview();
    assert.ok(previewPane(), "the row's snippet renders the preview at once");

    await user.click(clearButton());
    await settle();

    // The shell answers after the clear: the reply must not reopen the pane.
    await act(async () => {
      release({
        id: "a",
        title: "title-a",
        path: "/docs/a.pdf",
        ext: "pdf",
        size: 1024,
        modified: 1_700_000_000,
        content: "late body",
      });
      await Promise.resolve();
    });
    await settle();

    assert.equal(
      previewPane() === null,
      true,
      "a document reply for a discarded selection is ignored",
    );
  });
});
