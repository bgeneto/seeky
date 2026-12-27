// Markdown preview pure helpers & DOM tests (SPEC-0014-R120, ADR-0088).
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { waitFor } from "@testing-library/react";

import type { Mark } from "../../src/api/types.ts";
import {
  createMarker,
  parseMarkdownBlocks,
} from "../../src/preview/markdown.ts";
import { MarkdownPreview } from "../../src/preview/MarkdownPreview.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

function mark(text: string): Mark {
  return { text, start: false };
}

type Example = {
  name: string;
  marks: Mark[];
  text?: string;
  /** The text nodes of a preview, each matched by itself. */
  parts?: string[];
  marked: string[];
};

describe("markdown preview pure helpers (SPEC-0014 R120)", () => {
  // SPEC-0002-R76: the engine's matcher passes the same file.
  test("marks_follow_the_shared_examples", async () => {
    const examples = JSON.parse(
      await readFile(
        new URL(
          "../../../../crates/seeky-core/tests/fixtures/marks.json",
          import.meta.url,
        ),
        "utf8",
      ),
    ) as Example[];
    assert.ok(examples.length > 0);
    for (const example of examples) {
      const split = createMarker(example.marks);
      const parts = example.parts ?? [example.text ?? ""];
      const found = parts.flatMap((part) => {
        const segments = split(part);
        assert.equal(segments.map((s) => s.text).join(""), part, example.name);
        return segments.filter((s) => s.highlighted).map((s) => s.text);
      });
      assert.deepEqual(found, example.marked, example.name);
    }
  });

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
    const split = createMarker([mark("orcamento"), mark("STRASSE")]);
    const segs = split("O Orçamento na Straße é anual.");
    assert.deepEqual(
      segs.filter((s) => s.highlighted).map((s) => s.text),
      ["Orçamento", "Straße"],
    );
  });
});

describe("MarkdownPreview component (SPEC-0014 R120)", () => {
  afterEach(resetDom);

  // SPEC-0014-R120
  test("markdown_preview_renders_gfm_tables_task_lists_and_code_blocks_safely", async () => {
    const content = [
      "# Project Status",
      "",
      "- [x] Indexed",
      "- [ ] Reviewed",
      "",
      "| Metric | Value |",
      "|:-------|------:|",
      "| Recall | 98%   |",
      "",
      "```ts",
      "export const ready = true;",
      "```",
    ].join("\n");

    const view = renderLocalized(
      createElement(MarkdownPreview, {
        docId: "md-1",
        fetchMarkdown: async () => ({
          kind: "markdown",
          content,
          truncated: false,
          bytes_read: content.length,
        }),
        marks: [],
        onSwitchToText: () => undefined,
        onFailed: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector("h1"));
    });
    assert.equal(
      view.container.querySelector("h1")?.textContent,
      "Project Status",
    );
    const checkboxes = view.container.querySelectorAll(
      'input[type="checkbox"]',
    );
    assert.equal(checkboxes.length, 2);
    assert.equal((checkboxes[0] as HTMLInputElement).checked, true);
    assert.equal((checkboxes[1] as HTMLInputElement).checked, false);
    assert.ok(view.container.querySelector("table.preview-md-table"));
    assert.ok(view.container.querySelector("pre.preview-md-code code"));
    assert.equal(view.container.querySelector("iframe"), null);
  });

  // SPEC-0014-R120
  test("markdown_preview_renders_github_alerts_and_obsidian_callouts", async () => {
    const content = [
      "> [!CAUTION]",
      "> Never bypass the sanitizer.",
      "",
      "> [!tip]- Extra Details",
      "> Collapsed by default.",
      "",
      "> [!note]+ Open Summary",
      "> Expanded by default.",
    ].join("\n");

    const view = renderLocalized(
      createElement(MarkdownPreview, {
        docId: "md-2",
        fetchMarkdown: async () => ({
          kind: "markdown",
          content,
          truncated: false,
          bytes_read: content.length,
        }),
        marks: [],
        onSwitchToText: () => undefined,
        onFailed: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(
        view.container.querySelector("aside.preview-md-callout--caution"),
      );
    });
    const details = view.container.querySelectorAll(
      "details.preview-md-callout",
    );
    assert.equal(details.length, 2);
    assert.equal((details[0] as HTMLDetailsElement).open, false);
    assert.equal(
      details[0].querySelector("summary")?.textContent,
      "Extra Details",
    );
    assert.equal((details[1] as HTMLDetailsElement).open, true);
    assert.equal(
      details[1].querySelector("summary")?.textContent,
      "Open Summary",
    );
  });

  // SPEC-0014-R120
  test("markdown_preview_escapes_raw_html_and_blocks_remote_images", async () => {
    const content = [
      "<script>window.__pwned = true;</script>",
      "",
      "Inline <b>raw</b> html and ![Remote photo](https://evil.example/a.png).",
    ].join("\n");

    const view = renderLocalized(
      createElement(MarkdownPreview, {
        docId: "md-3",
        fetchMarkdown: async () => ({
          kind: "markdown",
          content,
          truncated: false,
          bytes_read: content.length,
        }),
        marks: [],
        onSwitchToText: () => undefined,
        onFailed: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector(".preview-markdown-body"));
    });
    assert.equal(view.container.querySelector("script"), null);
    assert.equal(view.container.querySelector("img"), null);
    assert.ok(
      view.container.textContent?.includes(
        "<script>window.__pwned = true;</script>",
      ),
      "raw HTML stays visible as escaped text",
    );
    assert.ok(
      view.container.textContent?.includes("[Image: Remote photo]"),
      "remote image renders as alt placeholder only",
    );
  });

  // SPEC-0014-R120
  test("markdown_preview_marks_a_plural_and_no_part_of_a_word", async () => {
    const view = renderLocalized(
      createElement(MarkdownPreview, {
        docId: "md-5",
        fetchMarkdown: async () => ({
          kind: "markdown",
          content: "Os **contratos**, o atacado e a data.",
          truncated: false,
          bytes_read: 40,
        }),
        marks: [mark("contratos"), mark("ata")],
        onSwitchToText: () => undefined,
        onFailed: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector("mark.snippet-hit"));
    });
    assert.deepEqual(
      Array.from(view.container.querySelectorAll("mark.snippet-hit")).map(
        (m) => m.textContent,
      ),
      ["contratos"],
    );
  });

  // SPEC-0014-R120
  test("markdown_preview_highlights_folded_terms_across_inline_nodes", async () => {
    const content =
      "O **Orçamento** anual e o *orcamento* em `orcamento_2026` estão prontos.";

    const view = renderLocalized(
      createElement(MarkdownPreview, {
        docId: "md-4",
        fetchMarkdown: async () => ({
          kind: "markdown",
          content,
          truncated: true,
          bytes_read: 512 * 1024,
        }),
        marks: [mark("orcamento")],
        onSwitchToText: () => undefined,
        onFailed: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector("mark.snippet-hit"));
    });
    const marks = Array.from(
      view.container.querySelectorAll("mark.snippet-hit"),
    );
    assert.deepEqual(
      marks.map((m) => m.textContent),
      ["Orçamento", "orcamento", "orcamento"],
    );
    // Truncated notice appears when source.truncated is true.
    assert.ok(view.container.querySelector(".preview-source-truncated"));
  });
});
