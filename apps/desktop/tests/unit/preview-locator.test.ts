// SPEC-0014-R51: a locator is rendered as a localized label for its kind, is
// never derived or shifted from a character/byte offset, and "open at locator"
// is offered only for a format the shell can actually open at.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import type { Locator } from "../../src/api/types.ts";
import {
  LOCATOR_KINDS,
  OPEN_AT_LOCATOR_KINDS,
  locatorKind,
  locatorLabel,
  locatorView,
  placeLabel,
  supportsOpenAtLocator,
} from "../../src/preview/locator.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const locales = join(desktop, "src", "i18n", "locales");

const KINDS: [Locator, string, Record<string, string | number>][] = [
  [{ kind: "page", page: 4 }, "preview.locator.page", { page: 4 }],
  [{ kind: "slide", slide: 7 }, "preview.locator.slide", { slide: 7 }],
  [
    { kind: "sheet_cell", sheet: 2, row: 5, col: 3 },
    "preview.locator.sheetCell",
    { sheet: 2, cell: "5:3" },
  ],
  [{ kind: "line", line: 120 }, "preview.locator.line", { line: 120 }],
  [
    { kind: "region", page: 3, x: 10, y: 20, width: 30, height: 40 },
    "preview.locator.region",
    {},
  ],
];

async function catalog(name: string): Promise<Record<string, unknown>> {
  return JSON.parse(await readFile(join(locales, `${name}.json`), "utf8"));
}

describe("preview locators (SPEC-0014 R51)", () => {
  test("locator_labels_are_localized_per_kind", async () => {
    for (const [locator, key, values] of KINDS) {
      assert.equal(locatorKind(locator), locator.kind);
      assert.equal(locatorLabel(locator), key);
      assert.deepEqual(locatorView(locator)?.values, values);
    }
    // Every kind owns a message, and the catalogs carry it in both locales.
    const [en, pt] = await Promise.all([catalog("en"), catalog("pt")]);
    for (const [, key] of KINDS) {
      assert.equal(Object.hasOwn(en, key), true, `${key} in en`);
      assert.equal(Object.hasOwn(pt, key), true, `${key} in pt`);
    }
    // A localized label is copy, not an identifier: pt differs where the word
    // does, and no label leaks the raw kind token.
    assert.notEqual(en["preview.locator.page"], pt["preview.locator.page"]);
    assert.notEqual(en["preview.locator.region"], pt["preview.locator.region"]);
    for (const [, key] of KINDS) {
      assert.doesNotMatch(en[key] as string, /sheet_cell|region\b/);
    }
    // A malformed locator renders no label at all.
    assert.equal(locatorView(null), null);
    assert.equal(locatorView({ kind: "page" }), null);
    assert.equal(locatorView({ kind: "page", page: "four" }), null);
    assert.equal(locatorView({ kind: "nonsense" }), null);
    assert.equal(locatorLabel({} as Locator), "preview.locator.unknown");
  });

  test("locator_is_never_derived_from_offsets", async () => {
    // The label comes from the locator alone: a hit-like object carrying only
    // offsets is not a locator and yields nothing.
    assert.equal(locatorView({ start: 100, end: 300 } as never), null);
    assert.equal(
      locatorView({ start_utf8: 100, end_utf8: 300 } as never),
      null,
    );
    // A locator is passed through unchanged, not shifted by any offset.
    assert.deepEqual(locatorView({ kind: "page", page: 4 })?.values, {
      page: 4,
    });
    assert.deepEqual(locatorView({ kind: "line", line: 9 })?.values, {
      line: 9,
    });
    // When a locator exists it is shown even if the v1 page field disagrees.
    assert.deepEqual(placeLabel({ kind: "page", page: 4 }, 99), {
      key: "preview.locator.page",
      values: { page: 4 },
    });
    // Without a locator the v1 page field is a label, never a derived locator.
    assert.deepEqual(placeLabel(null, 3), {
      key: "search.result.page",
      values: { page: 3 },
    });
    assert.equal(placeLabel(null, null), null);
    // The module never reads an offset field.
    const source = await readFile(
      join(desktop, "src", "preview", "locator.ts"),
      "utf8",
    );
    const code = source
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/[^\n]*/g, "");
    assert.doesNotMatch(code, /start_utf8|end_utf8|\boffsets?\b/);
  });

  test("open_at_locator_is_offered_only_where_supported", () => {
    // §7.4 Q7: no shell mechanism passes a page or cell to an OS handler yet,
    // so today no format is offered.
    assert.deepEqual([...OPEN_AT_LOCATOR_KINDS], []);
    for (const [locator] of KINDS) {
      assert.equal(supportsOpenAtLocator(locator), false);
    }
    assert.equal(supportsOpenAtLocator(null), false);
    // The gate is the declared per-format list, not a hardcoded kind.
    assert.equal(
      supportsOpenAtLocator({ kind: "page", page: 1 }, ["page"]),
      true,
    );
    assert.equal(
      supportsOpenAtLocator({ kind: "page", page: 1 }, ["line"]),
      false,
    );
    // Every kind is addressable by the same closed list the labels use.
    assert.deepEqual([...LOCATOR_KINDS].sort(), [
      "line",
      "page",
      "region",
      "sheet_cell",
      "slide",
    ]);
  });
});
