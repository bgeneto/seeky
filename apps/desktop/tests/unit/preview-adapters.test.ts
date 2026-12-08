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
      "md",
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
});
