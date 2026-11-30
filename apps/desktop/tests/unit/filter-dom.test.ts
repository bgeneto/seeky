// WP-7.5's deferred DOM rows and the WP-7.8 filter tests (SPEC-0014 R40,
// R41). The real `FilterBar` is mounted inside the real `SearchView` over the
// fake transport; chips and validation messages are asserted as a user (mouse
// and keyboard) reaches them, never as implementation details.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import {
  emptyFilterDraft,
  type FilterDraft,
} from "../../src/search/filters.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { fakeSearch } from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const action = en as Record<string, string>;

function draftWith(patch: Partial<FilterDraft>): FilterDraft {
  return { ...emptyFilterDraft(), ...patch };
}

function mountFilters(draft: FilterDraft) {
  const { fake, controller } = fakeSearch();
  controller.setDraft("needle");
  controller.setFilterDraft(draft);
  const view = renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [
        { id: "root-1", path: "/docs", documents: 3, watch_enabled: true },
      ],
    }),
  );
  return { fake, controller, view };
}

function chipButtons(): HTMLElement[] {
  return screen.queryAllByRole("button", {
    name: new RegExp(
      action["search.filter.action.remove"].split("{")[0].trim(),
      "i",
    ),
  });
}

describe("filter chips (SPEC-0014 R40, R41)", () => {
  afterEach(resetDom);

  test("active_chips_are_visible_and_removable", async () => {
    const { controller } = mountFilters(
      draftWith({
        extensions: ["pdf"],
        modifiedAfter: "2026-01-01",
        modifiedBefore: "2026-02-01",
        minSize: { value: "1", unit: "MB" },
      }),
    );
    assert.equal(chipButtons().length, 3, "one chip per predicate");

    const user = userEvent.setup();
    const pdf = chipButtons().find((button) =>
      (button.getAttribute("aria-label") ?? "").includes("PDF"),
    );
    assert.ok(pdf, "the extension chip is visible");
    await user.click(pdf);

    assert.equal(chipButtons().length, 2);
    assert.equal(controller.getState().filterDraft.extensions.length, 0);
    assert.equal(controller.getState().filterDraft.modifiedAfter, "2026-01-01");

    // Clear-all removes every remaining predicate; filters stay in memory.
    await user.click(
      screen.getByRole("button", {
        name: action["search.filter.action.clearAll"],
      }),
    );
    assert.equal(chipButtons().length, 0);
    assert.equal(controller.getState().filterDraft.modifiedAfter, "");
    assert.equal(controller.getState().filterDraft.minSize.value, "");
  });

  test("chip_remove_is_keyboard_reachable", async () => {
    const { controller } = mountFilters(
      draftWith({
        extensions: ["pdf"],
        modifiedAfter: "2026-01-01",
      }),
    );
    const user = userEvent.setup();
    assert.equal(chipButtons().length, 2);

    // Each remove control is a real button and takes DOM focus.
    const button = chipButtons()[0];
    assert.equal(button.tagName, "BUTTON");
    button.focus();
    assert.equal(document.activeElement, button, "the chip is reachable");
    await user.keyboard("{Enter}");
    assert.equal(chipButtons().length, 1, "Enter removes the chip");

    // Backspace on the chip row removes the last chip (§4.12).
    const row = screen.getByRole("list", {
      name: action["search.filter.active.label"],
    });
    row.focus();
    assert.equal(document.activeElement, row);
    await user.keyboard("{Backspace}");
    assert.equal(chipButtons().length, 0);
    assert.equal(controller.getState().filterDraft.extensions.length, 0);
    assert.equal(controller.getState().filterDraft.modifiedAfter, "");
  });

  test("filter_errors_are_announced_and_linked", async () => {
    const { controller } = mountFilters(
      draftWith({
        modifiedAfter: "2026-03-10",
        modifiedBefore: "2026-03-01",
        minSize: { value: "10", unit: "MB" },
        maxSize: { value: "1", unit: "MB" },
      }),
    );
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", { name: action["search.filter.action.show"] }),
    );
    await user.click(
      screen.getByRole("button", {
        name: action["search.filter.action.apply"],
      }),
    );
    assert.equal(controller.getState().filterErrors.length > 0, true);

    // Each error is an alert with a stable id ...
    for (const key of [
      "search.filter.error.dateOrder",
      "search.filter.error.sizeOrder",
    ]) {
      const message = screen.getByText(action[key]);
      assert.equal(message.getAttribute("role"), "alert");
      assert.ok(message.id.startsWith("search-filter-error-"));
    }

    // ... and the control that caused it points at its message.
    const after = screen.getByLabelText(
      action["search.filter.date.afterLabel"],
    );
    const before = screen.getByLabelText(
      action["search.filter.date.beforeLabel"],
    );
    for (const input of [after, before]) {
      assert.equal(input.getAttribute("aria-invalid"), "true");
      assert.match(
        input.getAttribute("aria-describedby") ?? "",
        /search-filter-error-dateOrder/,
      );
    }
    for (const label of [
      action["search.filter.size.minLabel"],
      action["search.filter.size.maxLabel"],
    ]) {
      const input = screen.getByLabelText(label);
      assert.equal(input.getAttribute("aria-invalid"), "true");
      assert.match(
        input.getAttribute("aria-describedby") ?? "",
        /search-filter-error-sizeOrder/,
      );
    }
  });

  test("empty_filter_error_is_linked_to_its_group", async () => {
    mountFilters(draftWith({}));
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", { name: action["search.filter.action.show"] }),
    );
    await user.click(
      screen.getByRole("button", {
        name: action["search.filter.action.apply"],
      }),
    );

    const message = screen.getByText(action["search.filter.error.empty"]);
    assert.equal(message.getAttribute("role"), "alert");
    const panel = document.getElementById("search-filter-panel");
    assert.ok(panel);
    assert.match(
      panel.getAttribute("aria-describedby") ?? "",
      new RegExp(message.id),
      "the group is described by the validation message",
    );
  });
});

describe("filter chip semantics (SPEC-0014 R40)", () => {
  afterEach(resetDom);

  test("active_chip_row_is_a_keyboard_stop", () => {
    mountFilters(draftWith({ extensions: ["pdf", "docx"] }));
    const row = screen.getByRole("list", {
      name: action["search.filter.active.label"],
    });
    assert.equal(row.getAttribute("tabindex"), "0");
    assert.equal(within(row).getAllByRole("listitem").length, 2);
  });
});
