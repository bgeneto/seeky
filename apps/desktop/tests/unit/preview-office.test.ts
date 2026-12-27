// Structured Office/ODF preview: pure helpers, component DOM tests, and
// PreviewPane integration (SPEC-0014-R123, SPEC-0002-R68, ADR-0089).
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { fireEvent, waitFor } from "@testing-library/react";

import enCatalog from "../../src/i18n/locales/en.json" with { type: "json" };
import ptCatalog from "../../src/i18n/locales/pt.json" with { type: "json" };
import type { PreviewOffice, SearchHit } from "../../src/api/types.ts";
import {
  groupOfficeDocBlocks,
  officeImageSource,
  officePreviewHints,
  officeThumbnailSource,
  sheetRowSummary,
} from "../../src/preview/office.ts";
import { OfficePreview } from "../../src/preview/OfficePreview.tsx";
import { PreviewPane } from "../../src/preview/PreviewPane.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

// A 1×1 transparent PNG (raster, base64).
const PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGBgAAAABQABpfZFQAAAAABJRU5ErkJggg==";

function documentPreview(): PreviewOffice {
  return {
    kind: "document",
    truncated: false,
    bytes_read: 2048,
    blocks: [
      { kind: "heading", level: 1, text: "Quarterly Report" },
      {
        kind: "paragraph",
        runs: [
          { text: "Revenue ", bold: false, italic: false, code: false },
          { text: "grew", bold: true, italic: false, code: false },
          { text: " by ", bold: false, italic: true, code: false },
          { text: "calc()", bold: false, italic: false, code: true },
        ],
      },
      {
        kind: "list_item",
        ordered: true,
        depth: 0,
        runs: [{ text: "First", bold: false, italic: false, code: false }],
      },
      {
        kind: "list_item",
        ordered: false,
        depth: 1,
        runs: [{ text: "Nested", bold: false, italic: false, code: false }],
      },
      {
        kind: "list_item",
        ordered: true,
        depth: 0,
        runs: [{ text: "Second", bold: false, italic: false, code: false }],
      },
      {
        kind: "table",
        rows: [
          ["Region", "Total"],
          ["North", "42"],
        ],
        truncated_rows: true,
      },
      { kind: "image", mime: "image/png", data_base64: PNG_BASE64, alt: null },
      {
        kind: "image",
        mime: "image/svg+xml",
        data_base64: "PHN2Zy8+",
        alt: "vector",
      },
    ],
  };
}

function spreadsheetPreview(): PreviewOffice {
  return {
    kind: "spreadsheet",
    active_sheet: 1,
    truncated: true,
    bytes_read: 4096,
    sheets: [
      {
        name: "Summary",
        headers: ["Item", "Value"],
        rows: [{ row_number: 2, cells: ["Total", "10"] }],
        total_rows: 2,
        truncated_rows: false,
        truncated_cols: false,
      },
      {
        name: "Orçamento",
        headers: ["Item", "Detalhe"],
        rows: [
          { row_number: 229, cells: ["Alpha", "rotina"] },
          { row_number: 230, cells: ["Beta", "Orçamento anual"] },
          { row_number: 231, cells: ["Gamma", "fim"] },
        ],
        total_rows: 500,
        truncated_rows: true,
        truncated_cols: true,
      },
    ],
  };
}

function presentationPreview(): PreviewOffice {
  return {
    kind: "presentation",
    active_slide: 2,
    thumbnail_data_url: `data:image/png;base64,${PNG_BASE64}`,
    truncated: false,
    bytes_read: 8192,
    slides: [
      {
        number: 1,
        title: "Strategy",
        items: [{ kind: "paragraph", text: "Opening remarks" }],
        notes: "Greet the board",
      },
      {
        number: 2,
        title: "Roadmap",
        items: [
          { kind: "bullet", depth: 0, text: "Ship search" },
          { kind: "bullet", depth: 1, text: "Measure recall" },
          {
            kind: "table",
            rows: [
              ["Quarter", "Goal"],
              ["Q1", "Index"],
            ],
          },
        ],
        notes: "Mention the marmot milestone",
      },
    ],
  };
}

describe("office preview pure helpers (SPEC-0014 R123)", () => {
  test("office_preview_hints_come_from_the_locator_only", () => {
    assert.deepEqual(
      officePreviewHints("spreadsheet", {
        kind: "sheet_cell",
        sheet: 2,
        row: 229,
        col: 0,
      }),
      { sheetHint: 2, rowHint: 230, slideHint: null },
    );
    assert.deepEqual(
      officePreviewHints("presentation", { kind: "slide", slide: 7 }),
      { sheetHint: null, rowHint: null, slideHint: 7 },
    );
    for (const [mode, locator] of [
      ["document", { kind: "line", line: 3 }],
      ["spreadsheet", { kind: "slide", slide: 1 }],
      ["presentation", { kind: "page", page: 2 }],
      ["spreadsheet", { kind: "sheet_cell", sheet: 0, row: 1, col: 0 }],
      ["presentation", { kind: "slide", slide: -1 }],
    ] as const) {
      assert.deepEqual(officePreviewHints(mode, locator), {
        sheetHint: null,
        rowHint: null,
        slideHint: null,
      });
    }
    assert.deepEqual(officePreviewHints("spreadsheet", null), {
      sheetHint: null,
      rowHint: null,
      slideHint: null,
    });
  });

  test("office_preview_allows_only_raster_data_urls_and_nests_lists", () => {
    assert.equal(
      officeImageSource("image/png", PNG_BASE64),
      `data:image/png;base64,${PNG_BASE64}`,
    );
    assert.equal(officeImageSource("image/svg+xml", "PHN2Zy8+"), null);
    assert.equal(officeImageSource("image/png", "not base64!"), null);
    assert.equal(officeImageSource("image/png", ""), null);
    assert.equal(
      officeThumbnailSource("data:image/svg+xml;base64,PHN2Zy8+"),
      null,
    );
    assert.equal(officeThumbnailSource("https://example.com/x.png"), null);
    assert.equal(officeThumbnailSource(null), null);

    const doc = documentPreview();
    assert.equal(doc.kind, "document");
    const groups = groupOfficeDocBlocks(
      doc.kind === "document" ? doc.blocks : [],
    );
    const list = groups.find((group) => group.kind === "list");
    assert.ok(list !== undefined && list.kind === "list");
    assert.equal(list.list.ordered, true);
    assert.equal(list.list.items.length, 2, "depth-0 items share one list");
    assert.equal(list.list.items[0]?.children[0]?.items.length, 1);

    assert.deepEqual(
      sheetRowSummary({
        name: "S",
        headers: ["a"],
        rows: [{ row_number: 2, cells: ["b"] }],
        total_rows: 300,
        truncated_rows: true,
        truncated_cols: false,
      }),
      { shown: 1, total: 299 },
    );
  });
});

describe("OfficePreview component (SPEC-0014 R123)", () => {
  afterEach(resetDom);

  // SPEC-0014-R123
  test("office_preview_renders_document_headings_formatting_tables_and_images_safely", async () => {
    const view = renderLocalized(
      createElement(OfficePreview, {
        docId: "docx-1",
        title: "Quarterly Report",
        mode: "document",
        sheetHint: null,
        rowHint: null,
        slideHint: null,
        fetchOffice: async () => documentPreview(),
        marks: [],
        onSwitchToText: () => undefined,
        onFailed: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector(".preview-office-document"));
    });
    const root = view.container;
    assert.equal(root.querySelector("h1")?.textContent, "Quarterly Report");
    assert.equal(root.querySelector("p strong")?.textContent, "grew");
    assert.equal(root.querySelector("p em")?.textContent, " by ");
    assert.equal(
      root.querySelector("p code.preview-office-code")?.textContent,
      "calc()",
    );
    const ol = root.querySelector("ol.preview-office-list");
    assert.ok(ol, "ordered list rendered");
    assert.equal(ol.querySelectorAll(":scope > li").length, 2);
    assert.equal(ol.querySelector("li ul li")?.textContent, "Nested");
    assert.equal(
      root.querySelectorAll("table.preview-office-table td").length,
      4,
    );
    assert.equal(
      root.querySelector(".preview-office-note")?.textContent,
      "More table rows are not shown.",
    );

    const images = root.querySelectorAll("img");
    assert.equal(images.length, 1, "the SVG block is never rendered");
    assert.equal(
      images[0]?.getAttribute("src"),
      `data:image/png;base64,${PNG_BASE64}`,
    );
    assert.equal(images[0]?.getAttribute("alt"), "Embedded image");
    assert.equal(root.querySelector("iframe"), null);
    assert.equal(root.querySelector("script"), null);
  });

  // SPEC-0014-R123
  test("office_preview_renders_spreadsheet_tabs_sticky_grid_and_matched_row", async () => {
    const calls: Array<[string, number | null, number | null, number | null]> =
      [];
    const view = renderLocalized(
      createElement(OfficePreview, {
        docId: "xlsx-1",
        title: "Budget",
        mode: "spreadsheet",
        sheetHint: 2,
        rowHint: 230,
        slideHint: null,
        fetchOffice: async (id, sheet, row, slide) => {
          calls.push([id, sheet, row, slide]);
          return spreadsheetPreview();
        },
        marks: [],
        onSwitchToText: () => undefined,
        onFailed: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector("table.preview-office-grid"));
    });
    assert.deepEqual(calls, [["xlsx-1", 2, 230, null]]);
    const root = view.container;
    const tabs = root.querySelectorAll('[role="tab"]');
    assert.equal(tabs.length, 2);
    assert.equal(tabs[1]?.getAttribute("aria-selected"), "true");
    assert.equal(tabs[1]?.textContent, "Orçamento");
    assert.equal(
      root.querySelector('[role="tablist"]')?.getAttribute("aria-label"),
      "Sheets",
    );

    const headerCells = Array.from(
      root.querySelectorAll("table.preview-office-grid thead th"),
    ).map((cell) => cell.textContent);
    assert.deepEqual(headerCells, ["Row number", "Item", "Detalhe"]);

    const matched = root.querySelector("tr.preview-office-row-matched");
    assert.ok(matched, "the hinted row is emphasized");
    assert.equal(matched.querySelector("th")?.textContent, "230");
    assert.equal(matched.getAttribute("aria-current"), "true");
    assert.equal(
      root.querySelectorAll("tr.preview-office-row-matched").length,
      1,
    );
    const note = root.querySelector(".preview-office-note")?.textContent ?? "";
    assert.match(note, /Showing 3 of 499 rows\./);
    assert.match(note, /Some columns are not shown\./);

    const firstTab = tabs[0];
    assert.ok(firstTab);
    fireEvent.click(firstTab);
    await waitFor(() => {
      assert.equal(
        root.querySelectorAll('[role="tab"]')[0]?.getAttribute("aria-selected"),
        "true",
      );
    });
    assert.equal(
      root.querySelector("tr.preview-office-row-matched"),
      null,
      "the matched row belongs to the hinted sheet only",
    );
    assert.equal(
      root.querySelector("table.preview-office-grid tbody th")?.textContent,
      "2",
    );

    fireEvent.keyDown(root.querySelectorAll('[role="tab"]')[0] as Element, {
      key: "ArrowRight",
    });
    await waitFor(() => {
      assert.equal(
        root.querySelectorAll('[role="tab"]')[1]?.getAttribute("aria-selected"),
        "true",
      );
    });
  });

  // SPEC-0014-R123
  test("office_preview_renders_presentation_slides_thumbnail_and_notes", async () => {
    const view = renderLocalized(
      createElement(OfficePreview, {
        docId: "pptx-1",
        title: "Board Deck",
        mode: "presentation",
        sheetHint: null,
        rowHint: null,
        slideHint: 2,
        fetchOffice: async () => presentationPreview(),
        marks: [{ text: "marmot", start: false }],
        onSwitchToText: () => undefined,
        onFailed: () => undefined,
      }),
      "en",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector(".preview-office-deck"));
    });
    const root = view.container;
    const thumbnail = root.querySelector(".preview-office-thumbnail img");
    assert.ok(thumbnail);
    assert.equal(thumbnail.getAttribute("alt"), "Cover of Board Deck");

    const slides = root.querySelectorAll("section.preview-office-slide");
    assert.equal(slides.length, 2);
    assert.equal(slides[0]?.getAttribute("aria-label"), "Slide 1");
    assert.equal(
      slides[1]?.querySelector(".preview-office-slide-title")?.textContent,
      "Roadmap",
    );
    assert.ok(
      slides[1]?.classList.contains("preview-office-slide-active"),
      "the hinted slide is emphasized",
    );
    assert.equal(
      slides[0]?.classList.contains("preview-office-slide-active"),
      false,
    );
    assert.equal(slides[1]?.querySelectorAll("ul li").length, 2);
    assert.equal(slides[1]?.querySelectorAll("table td").length, 4);

    const notes = root.querySelectorAll("details.preview-office-notes");
    assert.equal(notes.length, 2);
    assert.equal(
      notes[0]?.querySelector("summary")?.textContent,
      "Speaker notes",
    );
    assert.equal(
      (notes[0] as HTMLDetailsElement).open,
      false,
      "notes without a match stay collapsed",
    );
    assert.equal(
      (notes[1] as HTMLDetailsElement).open,
      true,
      "notes holding a match open",
    );
    assert.equal(
      notes[1]?.querySelector("mark.snippet-hit")?.textContent,
      "marmot",
    );
  });

  // SPEC-0014-R123
  test("office_preview_marks_a_plural_and_no_part_of_a_word", async () => {
    const run = { bold: false, italic: false, code: false };
    const view = renderLocalized(
      createElement(OfficePreview, {
        docId: "docx-marks",
        title: "Contracts",
        mode: "document",
        sheetHint: null,
        rowHint: null,
        slideHint: null,
        fetchOffice: async (): Promise<PreviewOffice> => ({
          kind: "document",
          truncated: false,
          bytes_read: 64,
          blocks: [
            {
              kind: "paragraph",
              runs: [{ ...run, text: "Os contratos, o atacado e a data." }],
            },
          ],
        }),
        marks: [
          { text: "contratos", start: false },
          { text: "ata", start: false },
        ],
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
        (mark) => mark.textContent,
      ),
      ["contratos"],
    );
  });

  // SPEC-0014-R123
  test("office_preview_highlights_folded_terms_shows_truncation_and_falls_back_to_text", async () => {
    let switched = 0;
    const scrolled: Element[] = [];
    const proto = window.HTMLElement.prototype as unknown as {
      scrollIntoView?: (options?: unknown) => void;
    };
    const originalScroll = proto.scrollIntoView;
    proto.scrollIntoView = function (this: Element) {
      scrolled.push(this);
    };
    const view = renderLocalized(
      createElement(OfficePreview, {
        docId: "xlsx-2",
        title: "Budget",
        mode: "spreadsheet",
        sheetHint: 2,
        rowHint: 230,
        slideHint: null,
        fetchOffice: async () => spreadsheetPreview(),
        marks: [{ text: "orcamento", start: false }],
        onSwitchToText: () => {
          switched += 1;
        },
        onFailed: () => undefined,
      }),
      "pt",
    );

    await waitFor(() => {
      assert.ok(view.container.querySelector("mark.snippet-hit"));
    });
    const marks = Array.from(
      view.container.querySelectorAll("mark.snippet-hit"),
    ).map((mark) => mark.textContent);
    assert.deepEqual(marks, ["Orçamento", "Orçamento"], "tab and cell");
    await waitFor(() => {
      assert.equal(scrolled.length, 1);
    });
    proto.scrollIntoView = originalScroll;
    assert.equal(scrolled[0]?.tagName, "MARK");
    assert.ok(
      scrolled[0]?.closest("tr.preview-office-row-matched"),
      "auto-scroll lands on the match in the hinted row, not the sheet tab",
    );
    const notice = view.container.querySelector(".preview-source-truncated");
    assert.ok(notice);
    assert.match(notice.textContent ?? "", /Arquivo grande/);
    const switchButton = notice.querySelector("button");
    assert.ok(switchButton);
    assert.equal(switchButton.textContent, "Ver trecho em Texto");
    fireEvent.click(switchButton);
    assert.equal(switched, 1);
    view.unmount();

    // A null payload or a failed read hands the hit back to Text mode.
    let failed = 0;
    renderLocalized(
      createElement(OfficePreview, {
        docId: "docx-bad",
        title: "Broken",
        mode: "document",
        sheetHint: null,
        rowHint: null,
        slideHint: null,
        fetchOffice: async () => {
          throw new Error("read failed");
        },
        marks: [],
        onSwitchToText: () => undefined,
        onFailed: () => {
          failed += 1;
        },
      }),
      "en",
    );
    await waitFor(() => {
      assert.equal(failed, 1);
    });
    resetDom();

    const hit: SearchHit = {
      chunk_id: 7,
      doc_id: "doc-odp-1",
      title: "Board Deck",
      path: "decks/board.odp",
      ext: "odp",
      snippet: "Roadmap milestone review",
      score: 0.9,
      page: null,
      start: 0,
      end: 24,
      matched: ["lexical"],
    };
    const paneProps = {
      hit,
      snippet: {
        text: "Roadmap milestone review",
        highlights: [{ start: 0, end: 7, kind: "exact" as const }],
        truncated_start: false,
        truncated_end: false,
        locator: { kind: "slide" as const, slide: 2 },
        start_utf8: 0,
        end_utf8: 24,
      },
      document: null,
      previewInfo: { kind: "presentation" as const, pages: null },
      onClose: () => undefined,
      onOpen: () => undefined,
      onReveal: () => undefined,
    };

    const requested: Array<number | null> = [];
    const okPane = renderLocalized(
      createElement(PreviewPane, {
        ...paneProps,
        fetchPreviewOffice: async (_id, _sheet, _row, slide) => {
          requested.push(slide);
          return presentationPreview();
        },
      }),
      "en",
    );
    await waitFor(() => {
      assert.ok(okPane.container.querySelector(".preview-office-deck"));
    });
    assert.deepEqual(requested, [2], "the slide hint comes from the locator");
    const renderedButton = Array.from(
      okPane.container.querySelectorAll("button.preview-mode-button"),
    ).find((button) => button.textContent === "Rendered");
    assert.ok(renderedButton, "office previews offer the Rendered mode");
    const textButton = Array.from(
      okPane.container.querySelectorAll("button.preview-mode-button"),
    ).find((button) => button.textContent === "Text");
    assert.ok(textButton);
    fireEvent.click(textButton);
    await waitFor(() => {
      assert.ok(okPane.container.querySelector(".preview-body"));
    });
    assert.equal(
      okPane.container.querySelector("h3")?.textContent,
      "Board Deck",
    );
    okPane.unmount();

    const failPane = renderLocalized(
      createElement(PreviewPane, {
        ...paneProps,
        fetchPreviewOffice: async () => null,
      }),
      "en",
    );
    await waitFor(() => {
      assert.ok(failPane.container.querySelector(".preview-body"));
    });
    assert.equal(
      failPane.container.querySelector(".preview-office-deck"),
      null,
    );
    assert.equal(
      failPane.container.querySelector(".preview-page-notice")?.textContent,
      "Visual preview unavailable — showing extracted text.",
    );
  });

  // SPEC-0014-R123
  test("office_preview_strings_exist_in_en_and_pt", () => {
    const requiredKeys = [
      "preview.office.truncated",
      "preview.office.empty",
      "preview.office.imageAlt",
      "preview.office.moreRows",
      "preview.office.sheets",
      "preview.office.rowNumber",
      "preview.office.rowsShown",
      "preview.office.colsTruncated",
      "preview.office.emptySheet",
      "preview.office.slide",
      "preview.office.notes",
      "preview.office.thumbnailAlt",
      "preview.mode.rendered",
      "preview.source.switchToText",
      "preview.source.unavailable",
    ] as const;

    const en = enCatalog as Record<string, string>;
    const pt = ptCatalog as Record<string, string>;
    for (const key of requiredKeys) {
      assert.ok(
        typeof en[key] === "string" && en[key].trim().length > 0,
        `en.json missing ${key}`,
      );
      assert.ok(
        typeof pt[key] === "string" && pt[key].trim().length > 0,
        `pt.json missing ${key}`,
      );
    }
  });
});
