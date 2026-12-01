// SPEC-0014-R30 (F8): the search input disables native WebView autocomplete
// so focusing an empty search field after a restart never suggests prior
// queries outside the engine-owned history surface.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

describe("search input autocomplete (SPEC-0014 R30, F8)", () => {
  test("search_input_disables_native_webview_autocomplete", async () => {
    const source = await readFile(join(desktop, "src", "App.tsx"), "utf8");
    const match = source.match(/<input[\s\S]*?id="search-query"[\s\S]*?\/>/);
    assert.ok(match, "expected #search-query input in App.tsx");
    const input = match[0];
    assert.match(input, /autoComplete="off"/);
    assert.match(input, /autoCorrect="off"/);
    assert.match(input, /autoCapitalize="off"/);
    assert.match(input, /aria-autocomplete="none"/);
  });
});
