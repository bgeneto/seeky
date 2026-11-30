// SPEC-0014-R60: the v2 closure — en/pt parity and key grammar with the two
// new first segments, no palette literal outside `tokens.ts`, and every new
// semantic pair enumerated and AA in both themes.
import assert from "node:assert/strict";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, test } from "node:test";

import {
  KEY_PATTERN,
  NAMESPACES,
  checkCatalogs,
  runCheck,
} from "../../scripts/check-i18n.mjs";
import {
  NONTEXT_PAIRS,
  TEXT_PAIRS,
  checkContrast,
  checkSources,
  runCheck as runThemeCheck,
} from "../../scripts/check-theme.mjs";
import { dark, light } from "../../src/theme/tokens.ts";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const locales = join(desktop, "src", "i18n", "locales");
const src = join(desktop, "src");
const themes = { light, dark };

const base = { "common.error.generic": "Something went wrong." };
const basePt = { "common.error.generic": "Algo deu errado." };

describe("v2 catalog closure (SPEC-0014 R60)", () => {
  test("new_catalogs_pass_parity_and_key_grammar", async () => {
    // The shipped catalogs pass the same gate CI runs.
    assert.deepEqual(await runCheck({ localesDir: locales, srcDir: src }), []);

    // §4.10 adds exactly these two first segments.
    for (const namespace of ["provisioning", "notices"]) {
      assert.ok(NAMESPACES.has(namespace), `${namespace} is allowed`);
    }
    for (const key of [
      "provisioning.asset.downloading",
      "provisioning.action.repair",
      "notices.title",
    ]) {
      assert.match(key, KEY_PATTERN);
    }
    assert.deepEqual(
      checkCatalogs(
        {
          ...base,
          "provisioning.action.repair": "Repair",
          "notices.title": "Notices",
        },
        {
          ...basePt,
          "provisioning.action.repair": "Reparar",
          "notices.title": "Avisos",
        },
      ),
      [],
    );

    // A key outside the grammar or the fixed namespace set still fails.
    const errors = checkCatalogs(
      { ...base, "unknown.space": "x", "Bad.key": "x" },
      { ...basePt, "unknown.space": "x", "Bad.key": "x" },
    );
    assert.ok(errors.some((error: string) => error.includes("unknown.space")));
    assert.ok(errors.some((error: string) => error.includes("Bad.key")));
  });
});

describe("v2 theme closure (SPEC-0014 R60)", () => {
  test("no_new_palette_literals_outside_tokens", async () => {
    // Palette literals live only in `theme/tokens.ts`; CSS consumes tokens.
    assert.deepEqual(await checkSources(src), []);
    const result = await runThemeCheck({
      cssFiles: [join(src, "App.css")],
      sourceDir: src,
    });
    assert.deepEqual(result.errors, []);
  });

  test("new_token_pairs_meet_aa", () => {
    // Every §4.11 v2 role/pair is in the declared matrix.
    const required: {
      where: string;
      fg: string;
      on: string[];
      kind: "text" | "nontext";
    }[] = [
      {
        where: "selected chip text",
        fg: "text",
        on: ["selected"],
        kind: "text",
      },
      { where: "listbox row text", fg: "text", on: ["selected"], kind: "text" },
      { where: "listbox row hover", fg: "text", on: ["hover"], kind: "text" },
      {
        where: "stage badge on panelRaised",
        fg: "muted",
        on: ["panelRaised"],
        kind: "text",
      },
      {
        where: "provider detail on panelRaised",
        fg: "subtle",
        on: ["panelRaised"],
        kind: "text",
      },
      {
        where: "notice text on infoBg",
        fg: "info",
        on: ["bg", "infoBg"],
        kind: "text",
      },
      {
        where: "notice text on warningBg",
        fg: "warning",
        on: ["bg", "warningBg"],
        kind: "text",
      },
      {
        where: "notice text on dangerBg",
        fg: "danger",
        on: ["bg", "dangerBg"],
        kind: "text",
      },
      {
        where: "notice text on successBg",
        fg: "success",
        on: ["bg", "successBg"],
        kind: "text",
      },
      {
        where: "highlighted text on mark",
        fg: "onMark",
        on: ["panel", "mark"],
        kind: "text",
      },
      {
        where: "progress fill",
        fg: "accent",
        on: ["border"],
        kind: "nontext",
      },
      {
        where: "focused row indicator",
        fg: "focusRing",
        on: ["selected"],
        kind: "nontext",
      },
    ];

    for (const pair of required) {
      const declared = [...TEXT_PAIRS, ...NONTEXT_PAIRS].some(
        (candidate: { fg: string; on: string[] }) =>
          candidate.fg === pair.fg &&
          candidate.on.at(-1) === pair.on.at(-1) &&
          candidate.on.length === pair.on.length,
      );
      assert.ok(
        declared,
        `${pair.where}: ${pair.fg} on ${pair.on.join("+")} is enumerated`,
      );
      assert.deepEqual(
        checkContrast(themes, [pair]),
        [],
        `${pair.where} meets its AA target in both themes`,
      );
    }

    // The whole declared matrix still passes in both themes.
    assert.deepEqual(checkContrast(themes, TEXT_PAIRS), []);
    assert.deepEqual(checkContrast(themes, NONTEXT_PAIRS), []);
  });
});
