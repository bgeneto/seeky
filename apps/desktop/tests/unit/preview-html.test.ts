// Locked-down HTML preview tests (SPEC-0014-R121, ADR-0088).
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { waitFor } from "@testing-library/react";

import { HtmlPreview } from "../../src/preview/HtmlPreview.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

describe("HtmlPreview component (SPEC-0014 R121)", () => {
  afterEach(resetDom);

  // SPEC-0014-R121
  test("html_preview_renders_in_locked_sandbox_iframe_with_blob_fragment_and_revokes_url", async () => {
    const originalCreate = URL.createObjectURL;
    const originalRevoke = URL.revokeObjectURL;
    const created: string[] = [];
    const revoked: string[] = [];
    let counter = 0;

    URL.createObjectURL = () => {
      counter += 1;
      const url = `blob:seeky-test-${counter}`;
      created.push(url);
      return url;
    };
    URL.revokeObjectURL = (url: string) => {
      revoked.push(url);
    };

    try {
      const view = renderLocalized(
        createElement(HtmlPreview, {
          docId: "html-1",
          title: "Quarterly Report",
          fetchHtml: async () => ({
            html: '<!DOCTYPE html><html><head><meta http-equiv="Content-Security-Policy" content="default-src \'none\'"></head><body><mark class="seeky-hit" id="seeky-first-hit">Report</mark></body></html>',
            truncated: true,
            bytes_read: 512 * 1024,
            match_count: 1,
            has_first_hit: true,
          }),
          highlightTerms: ["report"],
          onSwitchToText: () => undefined,
          onFailed: () => undefined,
        }),
        "en",
      );

      await waitFor(() => {
        assert.ok(view.container.querySelector("iframe.preview-html-frame"));
      });

      const iframe = view.container.querySelector(
        "iframe.preview-html-frame",
      ) as HTMLIFrameElement;
      assert.equal(iframe.getAttribute("sandbox"), "");
      assert.equal(iframe.getAttribute("referrerpolicy"), "no-referrer");
      assert.equal(iframe.getAttribute("title"), "Preview of Quarterly Report");
      assert.equal(
        iframe.getAttribute("src"),
        "blob:seeky-test-1#seeky-first-hit",
      );
      assert.ok(view.container.querySelector(".preview-source-truncated"));
      assert.deepEqual(created, ["blob:seeky-test-1"]);
      assert.deepEqual(revoked, []);

      view.unmount();
      assert.deepEqual(revoked, ["blob:seeky-test-1"]);
    } finally {
      URL.createObjectURL = originalCreate;
      URL.revokeObjectURL = originalRevoke;
    }
  });

  // SPEC-0014-R121
  test("html_preview_failure_falls_back_to_text_mode", async () => {
    let failedCount = 0;
    const view = renderLocalized(
      createElement(HtmlPreview, {
        docId: "html-bad",
        title: "Broken Page",
        fetchHtml: async () => {
          throw new Error("read failed");
        },
        highlightTerms: ["broken"],
        onSwitchToText: () => undefined,
        onFailed: () => {
          failedCount += 1;
        },
      }),
      "en",
    );

    await waitFor(() => {
      assert.equal(failedCount, 1);
    });
    assert.equal(view.container.querySelector("iframe"), null);
  });
});
