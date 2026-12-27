// Locked-down HTML preview & PreviewPane integration tests (SPEC-0014-R121, R122, ADR-0088).
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { fireEvent, waitFor } from "@testing-library/react";

import enCatalog from "../../src/i18n/locales/en.json" with { type: "json" };
import ptCatalog from "../../src/i18n/locales/pt.json" with { type: "json" };
import { HtmlPreview } from "../../src/preview/HtmlPreview.tsx";
import { PreviewPane } from "../../src/preview/PreviewPane.tsx";
import type { SearchHit } from "../../src/api/types.ts";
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
            external_resources_blocked: false,
          }),
          marks: [{ text: "report", start: false }],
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
        marks: [{ text: "broken", start: false }],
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

  // SPEC-0014-R121
  test("html_preview_shows_external_resources_notice_with_open_action", async () => {
    const originalCreate = URL.createObjectURL;
    const originalRevoke = URL.revokeObjectURL;
    URL.createObjectURL = () => "blob:seeky-external-notice";
    URL.revokeObjectURL = () => undefined;

    try {
      let opened = 0;
      const view = renderLocalized(
        createElement(HtmlPreview, {
          docId: "html-ext",
          title: "CDN Page",
          fetchHtml: async () => ({
            html: "<!DOCTYPE html><html><head></head><body><p>Hello</p></body></html>",
            truncated: false,
            bytes_read: 66,
            match_count: 0,
            has_first_hit: false,
            external_resources_blocked: true,
          }),
          marks: [],
          onSwitchToText: () => undefined,
          onOpenFile: () => {
            opened += 1;
          },
          onFailed: () => undefined,
        }),
        "en",
      );

      await waitFor(() => {
        assert.ok(
          view.container.querySelector(".preview-html-external-notice"),
        );
      });

      const notice = view.container.querySelector(
        ".preview-html-external-notice",
      )!;
      assert.ok(
        notice.textContent?.includes("External styles or scripts were omitted"),
      );
      const openBtn = notice.querySelector("button") as HTMLButtonElement;
      assert.ok(openBtn);
      assert.equal(openBtn.textContent, "Open");
      fireEvent.click(openBtn);
      assert.equal(opened, 1);
      view.unmount();

      // When external_resources_blocked is false, the notice is not rendered.
      const cleanView = renderLocalized(
        createElement(HtmlPreview, {
          docId: "html-clean",
          title: "Local Page",
          fetchHtml: async () => ({
            html: "<!DOCTYPE html><html><head></head><body><p>Local</p></body></html>",
            truncated: false,
            bytes_read: 66,
            match_count: 0,
            has_first_hit: false,
            external_resources_blocked: false,
          }),
          marks: [],
          onSwitchToText: () => undefined,
          onOpenFile: () => undefined,
          onFailed: () => undefined,
        }),
        "en",
      );

      await waitFor(() => {
        assert.ok(
          cleanView.container.querySelector("iframe.preview-html-frame"),
        );
      });
      assert.equal(
        cleanView.container.querySelector(".preview-html-external-notice"),
        null,
      );
      cleanView.unmount();
    } finally {
      URL.createObjectURL = originalCreate;
      URL.revokeObjectURL = originalRevoke;
    }
  });
});

describe("PreviewPane Markdown & HTML integration (SPEC-0014 R117, R122)", () => {
  afterEach(resetDom);

  // SPEC-0014-R117, R122
  test("markdown_and_html_modes_switch_to_text_without_losing_hit", async () => {
    const originalCreate = URL.createObjectURL;
    const originalRevoke = URL.revokeObjectURL;
    URL.createObjectURL = () => "blob:seeky-switch-test";
    URL.revokeObjectURL = () => undefined;

    try {
      const mdHit: SearchHit = {
        chunk_id: 1,
        doc_id: "doc-md-1",
        title: "Design Notes",
        path: "notes/design.md",
        ext: "md",
        snippet: "Search engine architecture overview",
        score: 0.92,
        page: null,
        start: 0,
        end: 35,
        matched: ["lexical"],
      };

      const mdView = renderLocalized(
        createElement(PreviewPane, {
          hit: mdHit,
          snippet: {
            text: "Search engine architecture overview",
            highlights: [{ start: 0, end: 6, kind: "exact" }],
            truncated_start: false,
            truncated_end: false,
            locator: null,
            start_utf8: 0,
            end_utf8: 35,
          },
          document: null,
          previewInfo: { kind: "markdown", pages: null },
          fetchPreviewMarkdown: async () => ({
            kind: "markdown",
            content: "# Design Notes\n\nSearch engine architecture overview.",
            truncated: false,
            bytes_read: 52,
          }),
          onClose: () => undefined,
          onOpen: () => undefined,
          onReveal: () => undefined,
        }),
        "en",
      );

      await waitFor(() => {
        assert.ok(mdView.container.querySelector(".preview-markdown-body"));
      });
      assert.equal(
        mdView.container.querySelector("h3")?.textContent,
        "Design Notes",
      );

      const textBtn = Array.from(
        mdView.container.querySelectorAll("button.preview-mode-button"),
      ).find((b) => b.textContent === "Text");
      assert.ok(textBtn, "Text mode button present");
      fireEvent.click(textBtn);

      await waitFor(() => {
        assert.ok(mdView.container.querySelector(".preview-body"));
      });
      assert.equal(
        mdView.container.querySelector("h3")?.textContent,
        "Design Notes",
        "switching to Text preserves active hit",
      );

      mdView.unmount();

      const htmlHit: SearchHit = {
        chunk_id: 2,
        doc_id: "doc-html-1",
        title: "Annual Report",
        path: "reports/annual.html",
        ext: "html",
        snippet: "Annual financial report",
        score: 0.88,
        page: null,
        start: 0,
        end: 23,
        matched: ["lexical"],
      };

      const htmlView = renderLocalized(
        createElement(PreviewPane, {
          hit: htmlHit,
          snippet: {
            text: "Annual financial report",
            highlights: [{ start: 0, end: 6, kind: "exact" }],
            truncated_start: false,
            truncated_end: false,
            locator: null,
            start_utf8: 0,
            end_utf8: 23,
          },
          document: null,
          previewInfo: { kind: "html", pages: null },
          fetchPreviewHtml: async () => ({
            html: "<!DOCTYPE html><html><head></head><body><p>Annual financial report</p></body></html>",
            truncated: false,
            bytes_read: 84,
            match_count: 1,
            has_first_hit: true,
            external_resources_blocked: false,
          }),
          onClose: () => undefined,
          onOpen: () => undefined,
          onReveal: () => undefined,
        }),
        "en",
      );

      await waitFor(() => {
        assert.ok(
          htmlView.container.querySelector("iframe.preview-html-frame"),
        );
      });

      const htmlTextBtn = Array.from(
        htmlView.container.querySelectorAll("button.preview-mode-button"),
      ).find((b) => b.textContent === "Text");
      assert.ok(htmlTextBtn);
      fireEvent.click(htmlTextBtn);

      await waitFor(() => {
        assert.ok(htmlView.container.querySelector(".preview-body"));
      });
      assert.equal(
        htmlView.container.querySelector("h3")?.textContent,
        "Annual Report",
      );
    } finally {
      URL.createObjectURL = originalCreate;
      URL.revokeObjectURL = originalRevoke;
    }
  });

  // SPEC-0014-R122
  test("markdown_and_html_preview_strings_exist_in_en_and_pt", () => {
    const requiredKeys = [
      "preview.mode.rendered",
      "preview.source.loading",
      "preview.source.truncated",
      "preview.source.switchToText",
      "preview.source.unavailable",
      "preview.markdown.imageAlt",
      "preview.markdown.imagePlaceholder",
      "preview.html.frameTitle",
      "preview.html.externalBlocked",
      "preview.html.openInBrowser",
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
