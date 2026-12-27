// SPEC-0014-R59: every v2 action is keyboard reachable and every error state
// is recoverable in place with one next action and a deterministic focus
// destination (§5.12). The views mount over the fake transport.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { PreviewPane } from "../../src/preview/PreviewPane.tsx";
import { SearchView } from "../../src/search/SearchView.tsx";
import {
  FILTER_ERRORS,
  emptyFilterDraft,
  filterErrorKey,
  type FilterDraft,
} from "../../src/search/filters.ts";
import { makeHit } from "./search-fixtures.ts";
import { fakeSearch } from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const catalog = en as Record<string, string>;

function mountFilters(draft: Partial<FilterDraft> = {}) {
  const { fake, controller } = fakeSearch();
  controller.setDraft("needle");
  controller.setFilterDraft({ ...emptyFilterDraft(), ...draft });
  const view = renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [],
    }),
  );
  return { fake, controller, view };
}

function interactive(container: HTMLElement): HTMLElement[] {
  return [
    ...container.querySelectorAll<HTMLElement>(
      "button, input, select, textarea, a[href], [tabindex]",
    ),
  ];
}

function accessibleName(element: HTMLElement): string {
  return (
    element.getAttribute("aria-label") ||
    element.getAttribute("title") ||
    element.textContent ||
    ""
  ).trim();
}

describe("keyboard reachability (SPEC-0014 R59)", () => {
  afterEach(resetDom);

  test("every_v2_action_is_keyboard_reachable", async () => {
    const { view } = mountFilters({ extensions: ["pdf"] });
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", {
        name: catalog["search.filter.action.show"],
      }),
    );

    const elements = interactive(view.container);
    assert.ok(elements.length > 0);
    for (const element of elements) {
      assert.notEqual(
        element.getAttribute("tabindex"),
        "-1",
        `${element.tagName.toLowerCase()} is not removed from the tab order`,
      );
      assert.ok(
        !/^[1-9]/.test(element.getAttribute("tabindex") ?? ""),
        "no positive tab index",
      );
      if (element.tagName === "BUTTON") {
        assert.notEqual(
          accessibleName(element),
          "",
          `every button has an accessible name: ${element.outerHTML}`,
        );
      }
    }

    // The chip row and the result list are each one explicit tab stop (R41,
    // R28), and the icon-only controls carry a localized name.
    assert.equal(
      screen.getAllByRole("button", {
        name: new RegExp(catalog["search.filter.action.remove"].split("{")[0]),
      }).length,
      1,
    );

    const preview = renderLocalized(
      createElement(PreviewPane, {
        hit: makeHit("a", 1),
        snippet: null,
        document: null,
        onClose: () => undefined,
        onOpen: () => undefined,
        onReveal: () => undefined,
      }),
    );
    for (const button of preview.container.querySelectorAll("button")) {
      assert.notEqual(accessibleName(button), "");
    }
    preview.unmount();
  });
});

describe("error recovery (SPEC-0014 R59, §5.12)", () => {
  afterEach(resetDom);

  test("error_focus_returns_to_the_originating_control", async () => {
    // A refused value leaves the focus on the field that caused it (R142).
    mountFilters({});
    const user = userEvent.setup();
    await user.click(
      screen.getByRole("button", {
        name: catalog["search.filter.action.show"],
      }),
    );
    const extension = screen.getByLabelText(
      catalog["search.filter.extension.label"],
    );
    await user.type(extension, "tar.gz{Enter}");
    assert.ok(
      screen.getByText(catalog["search.filter.error.extensionGrammar"]),
    );
    assert.ok(
      document.activeElement === extension,
      "focus stays on the offending field",
    );

    // A failed session focuses its retry button (§5.12).
    resetDom();
    const { fake, controller } = fakeSearch();
    controller.setDraft("needle");
    renderLocalized(
      createElement(SearchView, {
        controller,
        onOpenPreview: () => undefined,
        roots: [],
      }),
    );
    fake.failNext("start_search", new Error("engine failure"));
    await act(async () => {
      await controller.submit();
    });
    assert.equal(
      document.activeElement,
      screen.getByRole("button", { name: catalog["search.action.retry"] }),
      "focus returns to the retry action",
    );
  });

  test("every_error_state_offers_a_next_action", async () => {
    // The catalogs carry the message of every local validation finding.
    for (const error of FILTER_ERRORS) {
      assert.equal(typeof catalog[filterErrorKey(error)], "string");
    }
    assert.equal(
      catalog["search.filter.action.removeUnavailable"].length > 0,
      true,
    );

    // SearchBusy: a visible retry action, never only a modal (R26, R59).
    {
      const { fake, controller } = fakeSearch();
      controller.setDraft("needle");
      renderLocalized(
        createElement(SearchView, {
          controller,
          onOpenPreview: () => undefined,
          roots: [],
        }),
      );
      fake.failNext("start_search", { kind: "busy" });
      await act(async () => {
        await controller.submit();
      });
      assert.ok(screen.getByText(catalog["search.notice.busy"]));
      assert.ok(
        screen.getByRole("button", { name: catalog["search.action.retry"] }),
        "the busy notice offers the explicit retry",
      );
      resetDom();
    }

    // A failed session: one message, one retry action.
    {
      const { fake, controller } = fakeSearch();
      controller.setDraft("needle");
      renderLocalized(
        createElement(SearchView, {
          controller,
          onOpenPreview: () => undefined,
          roots: [],
        }),
      );
      fake.failNext("start_search", new Error("engine failure"));
      await act(async () => {
        await controller.submit();
      });
      assert.ok(screen.getByText(catalog["search.error.sessionFailed"]));
      assert.ok(
        screen.getByRole("button", { name: catalog["search.action.retry"] }),
      );
      resetDom();
    }

    // A predicate the index cannot serve: one explanation, one removal action.
    {
      const { fake, controller } = fakeSearch();
      controller.setDraft("needle");
      controller.setFilterDraft({
        ...emptyFilterDraft(),
        extensions: ["pdf"],
      });
      renderLocalized(
        createElement(SearchView, {
          controller,
          onOpenPreview: () => undefined,
          roots: [],
        }),
      );
      fake.failNext("start_search", {
        kind: "metadataUnavailable",
        field: "extension",
      });
      // Another text: Enter does not start the running search again (R148).
      controller.setDraft("needles");
      await act(async () => {
        await controller.submit();
      });
      assert.ok(
        screen.getByText(
          catalog["search.filter.error.unavailable"].split("{")[0],
          { exact: false },
        ),
      );
      assert.ok(
        screen.getByRole("button", {
          name: catalog["search.filter.action.removeUnavailable"],
        }),
      );
    }
  });
});
