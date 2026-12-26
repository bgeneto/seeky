// SPEC-0014-R142: the filter bar shows what is applied. A choice applies at
// once, a typed field on Enter or when the focus leaves it, an invalid value
// keeps only its own predicate out, and a day is a day of the computer.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import {
  emptyFilterDraft,
  fromMetadataFilter,
  toMetadataFilter,
  type FilterDraft,
} from "../../src/search/filters.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { createSearchController } from "../../src/search/controller.ts";
import { fakeSearchApi } from "./search-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";

const text = en as Record<string, string>;
const NS = 1_000_000;

function draft(patch: Partial<FilterDraft>): FilterDraft {
  return { ...emptyFilterDraft(), ...patch };
}

/** The instant of an ISO time in the nanoseconds of the engine. */
function ns(iso: string): number {
  return Date.parse(iso) * NS;
}

/** Runs `body` on a computer in `zone`. */
async function inZone(zone: string, body: () => void | Promise<void>) {
  const before = process.env.TZ;
  process.env.TZ = zone;
  try {
    await body();
  } finally {
    if (before === undefined) delete process.env.TZ;
    else process.env.TZ = before;
  }
}

function bounds(patch: Partial<FilterDraft>) {
  const { filter } = toMetadataFilter(draft(patch));
  return [filter?.modified_after_ns, filter?.modified_before_ns];
}

async function mountBar(query = "needle") {
  const fake = fakeSearchApi();
  const controller = createSearchController(fake.api);
  controller.setDraft(query);
  renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [
        { id: "root-1", path: "/docs", documents: 3, watch_enabled: true },
      ],
    }),
  );
  const user = userEvent.setup();
  await user.click(
    screen.getByRole("button", { name: text["search.filter.action.show"] }),
  );
  const field = (key: string) =>
    screen.getByLabelText<HTMLInputElement>(text[key]);
  const sent = () => fake.calls.at(-1)?.request.filters ?? null;
  return { fake, controller, user, field, sent };
}

function chipLabels(): string[] {
  const list = screen.queryByRole("list", {
    name: text["search.filter.active.label"],
  });
  if (list === null) return [];
  return within(list)
    .getAllByRole("listitem")
    .map((item) => item.textContent ?? "");
}

describe("the filter bar shows what is applied (SPEC-0014-R142)", () => {
  afterEach(resetDom);

  test("a_valid_filter_applies_at_once", async () => {
    const { fake, user, field, sent } = await mountBar();
    // Compared as booleans: a failed comparison of DOM nodes takes minutes.
    assert.ok(
      screen.queryByRole("button", { name: "Apply filters" }) === null,
      "no button applies",
    );

    // A date applies when it changes.
    fireEvent.change(field("search.filter.date.afterLabel"), {
      target: { value: "2024-01-05" },
    });
    assert.equal(fake.calls.length, 1);
    assert.equal(
      sent()?.modified_after_ns,
      new Date(2024, 0, 5).getTime() * NS,
    );

    // A typed field waits for Enter...
    await user.type(field("search.filter.extension.label"), "pdf");
    assert.equal(fake.calls.length, 1, "typing applies nothing");
    await user.keyboard("{Enter}");
    assert.equal(fake.calls.length, 2);
    assert.deepEqual(sent()?.extensions, ["pdf"]);

    // ...or for the focus to leave it, and applies once.
    await user.type(field("search.filter.size.minLabel"), "2");
    assert.equal(fake.calls.length, 2);
    await user.tab();
    assert.equal(fake.calls.length, 3);
    assert.equal(sent()?.min_bytes, 2 * 1024 * 1024);
    await user.click(field("search.filter.size.minLabel"));
    await user.keyboard("{Enter}");
    await user.tab();
    assert.equal(fake.calls.length, 3, "an unchanged value searches nothing");

    // A choice applies at once.
    await user.selectOptions(field("search.filter.size.minUnit"), "KB");
    assert.equal(fake.calls.length, 4);
    assert.equal(sent()?.min_bytes, 2048);
    await user.selectOptions(field("search.filter.folder.label"), "root-1");
    assert.equal(fake.calls.length, 5);
    await user.type(field("search.filter.folder.prefix"), "reports");
    assert.equal(fake.calls.length, 5);
    await user.keyboard("{Enter}");
    assert.deepEqual(sent()?.folder, {
      root_id: "root-1",
      relative_prefix: "reports/",
    });
    assert.equal(chipLabels().length, 4);
  });

  test("an_invalid_filter_says_so", async () => {
    const { user, field, sent } = await mountBar();

    await user.type(field("search.filter.extension.label"), "tar.gz{Enter}");
    await user.type(field("search.filter.size.minLabel"), "10{Enter}");
    await user.type(field("search.filter.size.maxLabel"), "1{Enter}");
    assert.ok(
      document.activeElement === field("search.filter.size.maxLabel"),
      "the focus stays on the field that was wrong",
    );
    fireEvent.change(field("search.filter.date.afterLabel"), {
      target: { value: "2026-03-10" },
    });
    fireEvent.change(field("search.filter.date.beforeLabel"), {
      target: { value: "2026-03-01" },
    });

    // Each message is announced, stands at its field, and is linked to it.
    const expected: [string, string[]][] = [
      ["extensionGrammar", ["search.filter.extension.label"]],
      [
        "sizeOrder",
        ["search.filter.size.minLabel", "search.filter.size.maxLabel"],
      ],
      [
        "dateOrder",
        ["search.filter.date.afterLabel", "search.filter.date.beforeLabel"],
      ],
    ];
    for (const [error, labels] of expected) {
      const message = screen.getByText(text[`search.filter.error.${error}`]);
      assert.equal(message.getAttribute("role"), "alert");
      for (const label of labels) {
        const input = field(label);
        assert.equal(input.getAttribute("aria-invalid"), "true", label);
        assert.equal(input.getAttribute("aria-describedby"), message.id, label);
        assert.ok(
          message.closest(".filter-field")?.contains(input),
          `${error} stands at ${label}`,
        );
      }
    }

    // Nothing of it is applied, so nothing of it is a chip.
    assert.equal(sent()?.extensions?.length ?? 0, 0);
    assert.equal(sent()?.min_bytes ?? null, null);
    assert.equal(sent()?.max_bytes ?? null, null);
    assert.equal(sent()?.modified_before_ns ?? null, null);
    assert.deepEqual(chipLabels(), []);
  });

  test("a_typed_search_goes_on_with_the_valid_filters", async () => {
    const { fake, controller, sent } = await mountBar("");
    await controller.setFilterDraft(
      draft({
        extensions: ["pdf"],
        modifiedAfter: "2026-03-10",
        modifiedBefore: "2026-03-01",
        folderRootId: "root-1",
        folderPrefix: "..",
      }),
    );
    assert.equal(fake.calls.length, 0, "no text, no search");

    controller.inputDraft("needle", "paste");
    assert.equal(fake.calls.length, 1);
    assert.deepEqual(sent(), {
      extensions: ["pdf"],
      modified_after_ns: null,
      modified_before_ns: null,
      folder: null,
      min_bytes: null,
      max_bytes: null,
    });

    // Another text: Enter does not start the running search again (R148).
    controller.setDraft("needles");
    await controller.submit();
    assert.equal(fake.calls.length, 2);
    assert.deepEqual(sent()?.extensions, ["pdf"]);
  });

  test("date_bounds_are_local_days", async () => {
    // São Paulo, three hours west of UTC.
    await inZone("America/Sao_Paulo", () => {
      assert.deepEqual(
        bounds({ modifiedAfter: "2024-01-01", modifiedBefore: "2024-01-02" }),
        [ns("2024-01-01T03:00Z"), ns("2024-01-03T03:00Z")],
      );
      // While it changed its clock: two hours west in summer. Midnight of 4
      // November 2018 did not exist, so that day starts at one o'clock.
      assert.deepEqual(
        bounds({ modifiedAfter: "2018-11-04", modifiedBefore: "2019-02-16" }),
        [ns("2018-11-04T03:00Z"), ns("2019-02-17T03:00Z")],
      );
    });
    // A day of 23 hours and one of 25: each bound has the offset of its day.
    await inZone("America/New_York", () => {
      assert.deepEqual(
        bounds({ modifiedAfter: "2024-03-10", modifiedBefore: "2024-03-10" }),
        [ns("2024-03-10T05:00Z"), ns("2024-03-11T04:00Z")],
      );
      assert.deepEqual(
        bounds({ modifiedAfter: "2024-11-03", modifiedBefore: "2024-11-03" }),
        [ns("2024-11-03T04:00Z"), ns("2024-11-04T05:00Z")],
      );
    });
    // A year that is still being typed is no day yet: the engine holds
    // nanoseconds of the years 1677 to 2262 only.
    for (const value of [
      "0002-01-01",
      "0202-01-01",
      "2024-02-30",
      "9999-01-01",
    ]) {
      assert.deepEqual(toMetadataFilter(draft({ modifiedAfter: value })), {
        filter: null,
        errors: [],
      });
    }
  });

  test("a_stored_utc_day_is_shown_as_the_same_day", async () => {
    await inZone("America/Sao_Paulo", async () => {
      // As an entry of the history that was stored as days of UTC.
      const stored = {
        extensions: ["pdf"],
        modified_after_ns: ns("2024-01-01T00:00Z"),
        modified_before_ns: ns("2024-02-01T00:00Z"),
        folder: null,
        min_bytes: null,
        max_bytes: null,
      };
      const shown = fromMetadataFilter(stored);
      assert.equal(shown.modifiedAfter, "2024-01-01");
      assert.equal(shown.modifiedBefore, "2024-01-31");
      // A day of the computer comes back as the same day.
      const local = fromMetadataFilter({
        modified_after_ns: ns("2024-01-01T03:00Z"),
        modified_before_ns: ns("2024-02-01T03:00Z"),
      });
      assert.equal(local.modifiedAfter, "2024-01-01");
      assert.equal(local.modifiedBefore, "2024-01-31");

      const { fake, controller, user, field, sent } = await mountBar();
      await controller.activateHistory({
        id: "1",
        query: "needle",
        filters: stored,
        recorded_at_ms: 0,
      });
      assert.deepEqual(sent(), stored);

      // Another filter changes: the stored bounds go as they are.
      await user.clear(field("search.filter.extension.label"));
      await user.type(field("search.filter.extension.label"), "txt{Enter}");
      assert.equal(sent()?.modified_after_ns, stored.modified_after_ns);
      assert.equal(sent()?.modified_before_ns, stored.modified_before_ns);
      assert.ok(chipLabels().some((label) => label.includes("Jan 31, 2024")));

      // The person changes a date: from then on both are days of the computer.
      fireEvent.change(field("search.filter.date.afterLabel"), {
        target: { value: "2024-01-02" },
      });
      assert.equal(sent()?.modified_after_ns, ns("2024-01-02T03:00Z"));
      assert.equal(sent()?.modified_before_ns, ns("2024-02-01T03:00Z"));
      assert.ok(fake.calls.length >= 3);
    });
  });
});
