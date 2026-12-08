// SPEC-0014-R114: pure extension-to-preview-mode registry (ADR-0084).
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import { previewMode } from "../../src/preview/adapters.ts";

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
      "docx",
      "xlsx",
      "pptx",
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
});
