// SPEC-0014-R114: pure extension-to-preview-mode registry (ADR-0084).
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import {
  isOfficePreviewMode,
  previewMode,
} from "../../src/preview/adapters.ts";

describe("preview adapters (SPEC-0014 R114)", () => {
  test("preview_adapter_maps_extensions_including_tiff_and_bmp", () => {
    assert.equal(previewMode("pdf"), "pdf");
    assert.equal(previewMode(".PDF"), "pdf");

    for (const ext of [
      "png",
      "jpg",
      "jpeg",
      "webp",
      "tif",
      "tiff",
      "bmp",
      ".TIF",
      "TIFF",
      "BMP",
      " Jpeg ",
    ]) {
      assert.equal(previewMode(ext), "image", `${ext} maps to image`);
    }

    for (const ext of [
      "txt",
      "doc",
      "ppt",
      "rs",
      "ts",
      "gif",
      "avif",
      "unknown",
      "",
    ]) {
      assert.equal(previewMode(ext), "text", `${ext} falls back to text`);
    }
  });

  // SPEC-0014-R114, R120
  test("preview_adapter_maps_markdown_and_html_extensions", () => {
    for (const ext of ["md", ".MD", "markdown", " .Markdown "]) {
      assert.equal(previewMode(ext), "markdown", `${ext} maps to markdown`);
    }
    for (const ext of ["html", ".HTML", "htm", " .Htm "]) {
      assert.equal(previewMode(ext), "html", `${ext} maps to html`);
    }
  });

  // SPEC-0014-R114, R123
  test("preview_adapter_maps_office_and_odf_extensions", () => {
    for (const ext of ["docx", "odt", ".DOCX", " Odt "]) {
      assert.equal(previewMode(ext), "document", `${ext} maps to document`);
    }
    for (const ext of ["xlsx", "xls", "ods", ".XLSX", " .Ods "]) {
      assert.equal(
        previewMode(ext),
        "spreadsheet",
        `${ext} maps to spreadsheet`,
      );
    }
    for (const ext of ["pptx", "odp", ".PPTX", " Odp "]) {
      assert.equal(
        previewMode(ext),
        "presentation",
        `${ext} maps to presentation`,
      );
    }
    for (const mode of ["document", "spreadsheet", "presentation"] as const) {
      assert.equal(isOfficePreviewMode(mode), true);
    }
    for (const mode of ["pdf", "image", "markdown", "html", "text"] as const) {
      assert.equal(isOfficePreviewMode(mode), false);
    }
  });
});
