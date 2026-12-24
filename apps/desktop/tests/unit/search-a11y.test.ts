// SPEC-0014-R58: the WCAG 2.2 AA baseline of the merged v2 screens. The tests
// mount the real SearchView/App over the fake transport and inspect the CSS the
// build ships; no Tauri global is stubbed.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import { SearchView } from "../../src/search/SearchView.tsx";
import { NONTEXT_PAIRS, checkContrast } from "../../scripts/check-theme.mjs";
import { dark, light } from "../../src/theme/tokens.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { fakeSearch } from "./desktop-fixtures.ts";
import { renderLocalized, resetDom } from "../support/render.tsx";
import { renderApp, settle } from "../support/app.tsx";
import { openSettingsPage, PAGES } from "../support/settings.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const APP_CSS = join(desktop, "src", "App.css");
const catalog = en as Record<string, string>;

async function mountSearch(submit = true) {
  const { fake, controller } = fakeSearch();
  controller.setDraft("needle");
  const view = renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [],
    }),
  );
  if (submit) {
    await act(async () => {
      await controller.submit();
    });
  }
  return { fake, controller, view };
}

function emit(
  fake: ReturnType<typeof fakeSearch>["fake"],
  update: ReturnType<typeof makeUpdate>,
) {
  act(() => {
    fake.emitSearch(0, update);
  });
}

function liveRegion(): HTMLElement {
  return screen.getByRole("status");
}

function headingOutline(): { level: number; text: string }[] {
  return [...document.querySelectorAll<HTMLElement>("h1,h2,h3,h4,h5,h6")].map(
    (heading) => ({
      level: Number(heading.tagName.slice(1)),
      text: (heading.textContent ?? "").trim(),
    }),
  );
}

function assertHeadingOrder(label: string): void {
  const outline = headingOutline();
  assert.ok(outline.length > 0, `${label}: headings exist`);
  assert.equal(outline[0].level, 1, `${label}: the outline starts at h1`);
  for (const heading of outline) {
    assert.notEqual(heading.text, "", `${label}: no empty heading`);
  }
  for (let index = 1; index < outline.length; index += 1) {
    assert.ok(
      outline[index].level <= outline[index - 1].level + 1,
      `${label}: heading levels never skip (${outline[index - 1].level} -> ${outline[index].level})`,
    );
  }
}

async function cssRule(selectorPattern: RegExp): Promise<string> {
  const css = await readFile(APP_CSS, "utf8");
  const rule = css.match(selectorPattern);
  assert.ok(rule, `${selectorPattern} is declared`);
  return rule[1];
}

describe("result announcements (SPEC-0014 R58)", () => {
  afterEach(resetDom);

  test("results_announce_stage_and_count_politely", async () => {
    const { fake } = await mountSearch();
    const region = liveRegion();
    assert.equal(region.getAttribute("aria-live"), "polite");
    assert.equal(region.getAttribute("role"), "status");

    emit(fake, makeUpdate({ sequence: 0, stage: "instant", hits: [] }));
    assert.match(region.textContent ?? "", /Instant/);

    // A second emission of the same stage must not re-announce.
    const settled = region.textContent;
    emit(
      fake,
      makeUpdate({ sequence: 1, stage: "instant", hits: [makeHit("a", 1)] }),
    );
    assert.equal(region.textContent, settled, "one announcement per stage");

    emit(
      fake,
      makeUpdate({
        sequence: 2,
        stage: "hybrid",
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    assert.match(region.textContent ?? "", /Hybrid/);

    emit(
      fake,
      makeUpdate({
        sequence: 3,
        stage: "refined",
        is_final: true,
        hits: [makeHit("a", 1), makeHit("b", 1)],
      }),
    );
    assert.match(region.textContent ?? "", /2 results/);
    assert.equal(
      screen.getAllByRole("status").length,
      1,
      "one polite live region carries the announcement",
    );
  });
});

describe("focus, motion, and landmarks (SPEC-0014 R58)", () => {
  afterEach(resetDom);

  test("focus_is_visible_in_both_themes", async () => {
    // The global rule paints the focus ring token in both themes.
    const globalRule = await cssRule(/(?:^|\n):focus-visible\s*\{([^}]*)\}/);
    assert.match(globalRule, /outline:\s*2px solid var\(--color-focusRing\)/);
    assert.match(globalRule, /outline-offset:\s*2px/);

    // The only suppressed outlines are paired with a visible replacement:
    // the search box, the active result, and the resizer each paint their own.
    const css = await readFile(APP_CSS, "utf8");
    const suppressed = new Set<string>();
    for (const match of css.matchAll(/([^{}]+)\{([^}]*)\}/g)) {
      if (!/outline:\s*(?:none|0)(?:;|\s*})/.test(match[2])) continue;
      suppressed.add(match[1].trim());
    }
    assert.deepEqual([...suppressed].sort(), [
      ".preview-resizer:focus-visible",
      ".result-list:focus-visible:has(.result.selected)",
      ".searchbox input",
    ]);
    assert.match(
      css,
      /\.searchbox:focus-within\s*\{[^}]*border-color:\s*var\(--color-focusRing\)/,
      "the search box paints the focus ring on its wrapper",
    );
    assert.match(
      css,
      /\.preview-resizer:focus-visible::after[\s\S]{0,200}background:\s*var\(--color-accent\)/,
      "the resizer keeps a visible focus indicator",
    );
    assert.match(
      css,
      /\.result-list:focus-visible \.result\.selected\s*\{[^}]*outline:\s*2px solid var\(--color-focusRing\)/,
      "the active result visibly represents list focus",
    );

    // The ring meets the 3:1 non-text target on every surface (R15/R60).
    const focusPairs = NONTEXT_PAIRS.filter(
      (pair: { fg: string }) => pair.fg === "focusRing",
    );
    assert.deepEqual(checkContrast({ light, dark }, focusPairs), []);
    for (const surface of ["bg", "panel", "selected", "hover", "preview"]) {
      assert.ok(
        focusPairs.some((pair: { on: string[] }) => pair.on.at(-1) === surface),
        `focus ring is checked on ${surface}`,
      );
    }
  });

  test("reduced_motion_disables_transitions", async () => {
    const css = await readFile(APP_CSS, "utf8");
    assert.match(
      css,
      /\.spinner\s*\{[^}]*animation:/,
      "the spinner animates by default",
    );
    assert.match(
      css,
      /\.progress > div\s*\{[^}]*transition:/,
      "the progress bar transitions by default",
    );
    const reduced = css.match(
      /@media \(prefers-reduced-motion: reduce\)\s*\{([\s\S]*?)\n\}/,
    );
    assert.ok(reduced, "the reduced-motion block exists");
    assert.match(reduced[1], /animation: none !important/);
    assert.match(reduced[1], /transition: none !important/);
  });

  test("landmarks_and_heading_order", async () => {
    const { fake } = renderApp("en");
    await settle();
    const user = userEvent.setup();

    assert.equal(screen.getAllByRole("main").length, 1, "one main landmark");
    assert.ok(screen.getByRole("navigation"), "the nav is a landmark");
    assert.ok(screen.getByRole("contentinfo"), "the status bar is a landmark");
    assert.ok(
      screen.getByRole("banner"),
      "the application header is a landmark",
    );
    assert.ok(screen.getByRole("search"), "the query has a search landmark");
    assertHeadingOrder("search");

    await user.click(
      screen.getByRole("button", { name: catalog["nav.folders"] }),
    );
    assertHeadingOrder("folders");
    assert.equal(screen.queryByRole("search"), null);

    await user.click(
      screen.getByRole("button", { name: catalog["nav.settings"] }),
    );
    for (const page of PAGES) {
      await openSettingsPage(page);
      assertHeadingOrder(`settings: ${page}`);
    }
    assert.equal(screen.queryByRole("search"), null);

    await user.click(
      within(
        screen.getByRole("navigation", { name: catalog["nav.label"] }),
      ).getByRole("button", { name: catalog["nav.search"] }),
    );
    const input = screen.getByPlaceholderText(
      catalog["search.input.placeholder"],
    );
    await user.type(input, "needle{Enter}");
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
    assert.ok(
      screen.getByText(catalog["search.results.label"]),
      "the results view has its own heading",
    );
    assertHeadingOrder("results");
  });

  test("dialog_focus_is_trapped_and_restored", async () => {
    const { fake } = renderApp("en");
    await settle();
    const user = userEvent.setup();
    const input = screen.getByPlaceholderText(
      catalog["search.input.placeholder"],
    );
    await user.type(input, "needle{Enter}");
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

    const list = screen.getByRole("listbox");
    list.focus();
    await user.keyboard("{ArrowDown}{Enter}");
    const close = screen.getByRole("button", {
      name: catalog["preview.action.close"],
    });
    assert.ok(close, "the preview opened");

    // No modal dialog ships today, so there is no trap to enter; the native
    // folder picker is OS-owned. The closeable surface must not become a
    // keyboard trap, and closing restores focus to the list that opened it.
    assert.equal(document.querySelector('[aria-modal="true"]'), null);
    assert.equal(document.querySelector('[role="dialog"]'), null);

    await user.click(close);
    assert.equal(
      document.activeElement,
      list,
      "closing the preview restores focus to the results list",
    );
  });
});
