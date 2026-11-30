// SPEC-0014 R49 and R50: the preview renders the hit's snippet as plain-text
// segments split by the engine's UTF-8 byte ranges, shows truncation from the
// flags only, and never injects markup or reflows the string.
import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import {
  highlightLabel,
  segmentClass,
  toSegments,
  truncationMarkers,
} from "../../src/preview/segments.ts";
import type { Highlight } from "../../src/api/types.ts";
import { makeHighlight, makeSnippet } from "./search-fixtures.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const srcDir = join(desktop, "src");
const locales = join(srcDir, "i18n", "locales");

/** The UTF-8 byte range of `part` inside `text` (the engine's offset space). */
function range(text: string, part: string, occurrence = 0): [number, number] {
  const encoder = new TextEncoder();
  let from = -1;
  for (let i = 0; i <= occurrence; i += 1) {
    from = text.indexOf(part, from + 1);
    assert.notEqual(from, -1, `fixture: ${part} is not in the text`);
  }
  const start = encoder.encode(text.slice(0, from)).length;
  return [start, start + encoder.encode(part).length];
}

function highlight(text: string, part: string, kind: "exact" | "folded") {
  const [start, end] = range(text, part);
  return makeHighlight(start, end, kind);
}

function textOf(segments: { text: string }[]): string {
  return segments.map((segment) => segment.text).join("");
}

async function sourceFiles(dir: string): Promise<string[]> {
  const out: string[] = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...(await sourceFiles(path)));
    else if (/\.(?:ts|tsx)$/.test(entry.name)) out.push(path);
  }
  return out;
}

async function catalog(name: string): Promise<Record<string, unknown>> {
  return JSON.parse(await readFile(join(locales, `${name}.json`), "utf8"));
}

describe("preview segments (SPEC-0014 R49)", () => {
  test("highlights_render_as_text_segments", () => {
    const text = "O orçamento anual e o budget.";
    const segments = toSegments(text, [
      highlight(text, "orçamento", "folded"),
      highlight(text, "budget", "exact"),
    ]);
    assert.deepEqual(
      segments.map((segment) => segment.kind),
      ["plain", "folded", "plain", "exact", "plain"],
    );
    assert.equal(segments[0].text, "O ");
    assert.equal(segments[1].text, "orçamento");
    assert.equal(segments[2].text, " anual e o ");
    assert.equal(segments[3].text, "budget");
    assert.equal(segments[4].text, ".");
    // Every byte of the snippet lands in exactly one segment, in order.
    assert.equal(textOf(segments), text);
  });

  test("segments_follow_the_byte_offsets_of_multibyte_text", () => {
    // Accents, CJK, and an emoji sequence: the offsets are bytes, not UTF-16
    // code units, so a character-index implementation fails here.
    const text = "café 検索 😀 fim";
    const segments = toSegments(text, [
      highlight(text, "検索", "exact"),
      highlight(text, "😀", "folded"),
    ]);
    assert.deepEqual(
      segments.filter((segment) => segment.kind !== "plain").map((s) => s.text),
      ["検索", "😀"],
    );
    assert.equal(textOf(segments), text);
  });

  test("highlighted_segments_carry_a_style_token_and_a_label", async () => {
    // R49: `Exact` and `Folded` differ only by a style token and an accessible
    // label, never by text the engine or the UI adds.
    assert.notEqual(segmentClass("exact"), segmentClass("folded"));
    assert.notEqual(segmentClass("exact"), segmentClass("plain"));
    assert.equal(highlightLabel("plain"), null);
    const exact = highlightLabel("exact");
    const folded = highlightLabel("folded");
    assert.notEqual(exact, null);
    assert.notEqual(folded, null);
    assert.notEqual(exact, folded);
    // The label is a catalog message in both locales, never hardcoded copy.
    const [en, pt] = await Promise.all([catalog("en"), catalog("pt")]);
    for (const key of [exact, folded] as string[]) {
      assert.equal(Object.hasOwn(en, key), true, `${key} in en`);
      assert.equal(Object.hasOwn(pt, key), true, `${key} in pt`);
    }
  });

  test("no_markup_is_injected_by_the_preview", async () => {
    // Text that looks like markup stays text: it only ever reaches the DOM as
    // a text node, with no entity decoding or tag interpretation.
    const text = '<b>alert("x")</b> & done';
    const segments = toSegments(text, [highlight(text, "alert", "exact")]);
    assert.equal(textOf(segments), text);
    assert.deepEqual(
      segments.map((segment) => Object.keys(segment).sort()),
      [
        ["kind", "text"],
        ["kind", "text"],
        ["kind", "text"],
      ],
    );
    assert.equal(
      segments
        .filter((segment) => segment.kind !== "plain")
        .map((s) => s.text)
        .join(","),
      "alert",
    );
    // The tags stay in plain-text segments; they are never parsed.
    assert.equal(
      segments.some(
        (segment) => segment.kind === "plain" && /<b>|<\/b>/.test(segment.text),
      ),
      true,
    );
    for (const file of await sourceFiles(srcDir)) {
      const source = await readFile(file, "utf8");
      const where = relative(srcDir, file).replaceAll("\\", "/");
      assert.equal(/\bdangerouslySetInnerHTML\b/.test(source), false, where);
      assert.equal(/\.innerHTML\b/.test(source), false, where);
      assert.equal(/insertAdjacentHTML/.test(source), false, where);
    }
  });

  test("truncation_markers_follow_the_flags", () => {
    // R49, SPEC-0011-R5: the flags drive the marker; the string is untouched.
    assert.deepEqual(truncationMarkers(makeSnippet(0)), {
      leading: null,
      trailing: null,
    });
    const both = truncationMarkers(
      makeSnippet(0, [], { leading_truncated: true, trailing_truncated: true }),
    );
    assert.equal(both.leading, "preview.truncation.leading");
    assert.equal(both.trailing, "preview.truncation.trailing");
    const leading = truncationMarkers(
      makeSnippet(0, [], { leading_truncated: true }),
    );
    assert.equal(leading.leading, "preview.truncation.leading");
    assert.equal(leading.trailing, null);
    const trailing = truncationMarkers(
      makeSnippet(0, [], { trailing_truncated: true }),
    );
    assert.equal(trailing.leading, null);
    assert.equal(trailing.trailing, "preview.truncation.trailing");
    // The snippet string itself never gains a marker character.
    const text = "início do trecho";
    const segments = toSegments(text, []);
    assert.equal(textOf(segments), text);
    assert.equal(/[.…]/.test(text), false);
  });
});

describe("invalid highlight ranges (SPEC-0014 R50)", () => {
  test("invalid_ranges_drop_the_highlight_not_the_text", () => {
    const text = "alpha beta gamma";
    const encoder = new TextEncoder();
    const total = encoder.encode(text).length;
    const [start, end] = range(text, "beta");
    const cases: Highlight[] = [
      { start_utf8: start, end_utf8: start, kind: "exact" }, // empty
      { start_utf8: end, end_utf8: start, kind: "exact" }, // inverted
      { start_utf8: -1, end_utf8: end, kind: "exact" }, // before the text
      { start_utf8: start, end_utf8: total + 1, kind: "exact" }, // past the end
      { start_utf8: 0.5, end_utf8: end, kind: "exact" }, // not an integer
      { start_utf8: Number.NaN, end_utf8: end, kind: "exact" },
    ];
    for (const highlightRange of cases) {
      const segments = toSegments(text, [highlightRange]);
      assert.deepEqual(
        segments,
        [{ text, kind: "plain" }],
        JSON.stringify(highlightRange),
      );
    }
    // A range that splits a multi-byte code point is dropped too, so no
    // replacement character ever appears in the rendered text.
    const accented = "café";
    const cafe = range(accented, "é")[0];
    const split = toSegments(accented, [
      { start_utf8: cafe + 1, end_utf8: cafe + 2, kind: "exact" },
    ]);
    assert.deepEqual(split, [{ text: accented, kind: "plain" }]);
    assert.equal(textOf(split), accented);
    // A valid range still highlights after the invalid ones are ignored.
    const mixed = toSegments(text, [
      ...cases,
      { start_utf8: start, end_utf8: end, kind: "folded" },
    ]);
    assert.deepEqual(
      mixed.filter((segment) => segment.kind !== "plain").map((s) => s.text),
      ["beta"],
    );
    assert.equal(textOf(mixed), text);
  });

  test("an_overlapping_range_keeps_the_text_once", () => {
    const text = "alpha beta gamma";
    const [start, end] = range(text, "beta");
    const segments = toSegments(text, [
      { start_utf8: start, end_utf8: end, kind: "exact" },
      { start_utf8: start + 1, end_utf8: end + 1, kind: "folded" },
    ]);
    assert.equal(textOf(segments), text);
    assert.deepEqual(
      segments.filter((segment) => segment.kind !== "plain").map((s) => s.text),
      ["beta"],
    );
  });

  test("an_empty_snippet_or_highlight_list_is_plain", () => {
    assert.deepEqual(toSegments("", [makeHighlight(0, 1)]), []);
    assert.deepEqual(toSegments("hello", []), [
      { text: "hello", kind: "plain" },
    ]);
    assert.deepEqual(toSegments("hello", null as never), [
      { text: "hello", kind: "plain" },
    ]);
  });
});
