// Pure Markdown AST & folded highlight tests (SPEC-0014-R120, ADR-0088).
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import {
  parseMarkdownBlocks,
  splitFoldedHighlights,
} from "../../src/preview/markdown.ts";

describe("markdown preview pure helpers (SPEC-0014 R120)", () => {
  test("parses GFM tables, task lists, code blocks, and headings", () => {
    const md = [
      "# Heading One",
      "",
      "- [x] Done item",
      "- [ ] Open item",
      "",
      "| Col A | Col B |",
      "|:------|------:|",
      "| one   | two   |",
      "",
      "```rust",
      "fn main() {}",
      "```",
    ].join("\n");

    const blocks = parseMarkdownBlocks(md);
    assert.equal(blocks[0]?.kind, "heading");
    assert.equal(blocks[1]?.kind, "list");
    if (blocks[1]?.kind === "list") {
      assert.equal(blocks[1].items[0]?.checked, true);
      assert.equal(blocks[1].items[1]?.checked, false);
    }
    assert.equal(blocks[2]?.kind, "table");
    if (blocks[2]?.kind === "table") {
      assert.deepEqual(blocks[2].align, ["left", "right"]);
      assert.equal(blocks[2].rows.length, 1);
    }
    assert.equal(blocks[3]?.kind, "code");
    if (blocks[3]?.kind === "code") {
      assert.equal(blocks[3].lang, "rust");
      assert.equal(blocks[3].text, "fn main() {}");
    }
  });

  test("parses GitHub Alerts and Obsidian Callouts with fold state and custom title", () => {
    const md = [
      "> [!WARNING]",
      "> Watch out for breaking changes.",
      "",
      "> [!tip]- Collapsible Tip",
      "> Hidden by default.",
      "",
      "> [!info]+ Expanded Note",
      "> Visible by default.",
    ].join("\n");

    const blocks = parseMarkdownBlocks(md);
    assert.equal(blocks.length, 3);

    const [alert, closedCallout, openCallout] = blocks;
    assert.equal(alert?.kind, "callout");
    if (alert?.kind === "callout") {
      assert.equal(alert.tone, "warning");
      assert.equal(alert.title, "Warning");
      assert.equal(alert.fold, null);
    }
    assert.equal(closedCallout?.kind, "callout");
    if (closedCallout?.kind === "callout") {
      assert.equal(closedCallout.tone, "tip");
      assert.equal(closedCallout.title, "Collapsible Tip");
      assert.equal(closedCallout.fold, "closed");
    }
    assert.equal(openCallout?.kind, "callout");
    if (openCallout?.kind === "callout") {
      assert.equal(openCallout.tone, "note");
      assert.equal(openCallout.title, "Expanded Note");
      assert.equal(openCallout.fold, "open");
    }
  });

  test("keeps raw HTML as plain text and converts images to alt placeholders", () => {
    const md = [
      "<script>alert(1)</script>",
      "",
      "![Architecture diagram](https://evil.example/diagram.png)",
      "",
      "[Click](javascript:alert(1))",
    ].join("\n");

    const blocks = parseMarkdownBlocks(md);
    assert.equal(blocks[0]?.kind, "raw_html");
    const imgPara = blocks[1];
    assert.equal(imgPara?.kind, "paragraph");
    if (imgPara?.kind === "paragraph") {
      assert.equal(imgPara.children[0]?.kind, "image_placeholder");
      if (imgPara.children[0]?.kind === "image_placeholder") {
        assert.equal(imgPara.children[0].alt, "Architecture diagram");
      }
    }
    const linkPara = blocks[2];
    assert.equal(linkPara?.kind, "paragraph");
    if (linkPara?.kind === "paragraph") {
      assert.equal(linkPara.children[0]?.kind, "link");
      if (linkPara.children[0]?.kind === "link") {
        assert.equal(linkPara.children[0].href, null);
      }
    }
  });

  test("splits folded highlights across accents, case, and German sharp s", () => {
    const segs = splitFoldedHighlights("O Orçamento na Straße é anual.", [
      "orcamento",
      "STRASSE",
    ]);
    assert.deepEqual(
      segs.filter((s) => s.highlighted).map((s) => s.text),
      ["Orçamento", "Straße"],
    );
  });
});
