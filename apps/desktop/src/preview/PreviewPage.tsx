// Pure-driven page image viewer for PDF and standalone image previews
// (SPEC-0014-R115..R119). Renders PNG bytes fetched via the injected typed API
// as a `data:image/png` URL with an optional `<svg>` highlight overlay slot;
// builds no HTML and holds no layout/width math of its own.
import type { Mark, PreviewPageHighlights } from "../api/types.ts";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import {
  marksKey,
  NO_MARKS,
  pageCacheKey,
  stepPage,
  type PreviewPageCache,
  type PreviewZoom,
} from "./pages.ts";
import { useAnswer } from "./reasons.ts";

export type PreviewHighlightRect = {
  x: number;
  y: number;
  width: number;
  height: number;
};

export type FetchPreviewPage = (
  id: string,
  page: number,
  maxWidth: number,
) => Promise<Uint8Array>;

export type FetchPreviewPageHighlights = (
  id: string,
  page: number,
  marks: Mark[],
) => Promise<PreviewPageHighlights | null>;

export type PreviewPageProps = {
  docId: string;
  title: string;
  kind: "pdf" | "image";
  page: number;
  pageCount: number;
  zoom: PreviewZoom;
  widthPx: number;
  fetchPage: FetchPreviewPage;
  cache: PreviewPageCache;
  /** Optional SVG highlight fetcher for the marks (PDF only). */
  fetchHighlights?: FetchPreviewPageHighlights;
  /** The words to mark, from the update of the results (R118). */
  marks?: readonly Mark[];
  /** Optional static highlight rects (useful for isolated view tests). */
  highlightRects?: readonly PreviewHighlightRect[];
  onPageChange: (nextPage: number) => void;
  onZoomChange: (nextZoom: PreviewZoom) => void;
  onPageFailed?: () => void;
};

export function PreviewPage({
  docId,
  title,
  kind,
  page,
  pageCount,
  zoom,
  widthPx,
  fetchPage,
  cache,
  fetchHighlights,
  marks = NO_MARKS,
  highlightRects,
  onPageChange,
  onZoomChange,
  onPageFailed,
}: PreviewPageProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const key = pageCacheKey(docId, page, widthPx);
  const cached = cache.get(key);
  // An image that the cache holds is not asked for again.
  const image = useAnswer(
    "page",
    cached === null ? key : null,
    async () => {
      const bytes = await fetchPage(docId, page, widthPx);
      return bytes.length === 0 ? null : cache.put(key, bytes);
    },
    onPageFailed,
  );
  const highlighted =
    highlightRects === undefined &&
    kind === "pdf" &&
    fetchHighlights !== undefined &&
    marks.length > 0;
  const highlights = useAnswer(
    "highlights",
    highlighted ? `${docId}\0${page}\0${marksKey(marks)}` : null,
    async () => (await fetchHighlights?.(docId, page, [...marks])) ?? null,
  );

  const activeUrl = cached ?? image?.value ?? null;
  const failed = cached === null && image !== null && image.value === null;
  const loading = activeUrl === null && !failed;
  const total = pageCount > 0 ? pageCount : 1;
  const activeHighlightRects: readonly PreviewHighlightRect[] =
    highlightRects ??
    (highlights?.value?.has_text_layer ? highlights.value.rects : []);

  return (
    <div className="preview-page-viewer">
      <div className="preview-page-toolbar">
        {/* A picture can have pages too: a TIFF. */}
        {kind === "pdf" || total > 1 ? (
          <div className="preview-page-nav">
            <button
              type="button"
              className="preview-page-nav-button"
              aria-label={t("preview.page.previous")}
              disabled={page <= 1}
              onClick={() => onPageChange(stepPage(page, -1, total))}
            >
              <Icon name="chevronLeft" />
            </button>
            <span className="preview-page-counter">
              {t("preview.page.counter", { page, total })}
            </span>
            <button
              type="button"
              className="preview-page-nav-button"
              aria-label={t("preview.page.next")}
              disabled={page >= total}
              onClick={() => onPageChange(stepPage(page, 1, total))}
            >
              <Icon name="chevronRight" />
            </button>
          </div>
        ) : (
          <span className="preview-page-counter">
            {t("preview.page.counter", { page: 1, total: 1 })}
          </span>
        )}

        <div
          className="preview-page-zoom"
          role="group"
          aria-label={t("preview.zoom.label")}
        >
          <button
            type="button"
            className={`preview-zoom-button${zoom === "fit" ? " active" : ""}`}
            aria-pressed={zoom === "fit"}
            onClick={() => onZoomChange("fit")}
          >
            {t("preview.zoom.fit")}
          </button>
          <button
            type="button"
            className={`preview-zoom-button${zoom === "100" ? " active" : ""}`}
            aria-pressed={zoom === "100"}
            onClick={() => onZoomChange("100")}
          >
            {t("preview.zoom.percent", { percent: 100 })}
          </button>
          <button
            type="button"
            className={`preview-zoom-button${zoom === "150" ? " active" : ""}`}
            aria-pressed={zoom === "150"}
            onClick={() => onZoomChange("150")}
          >
            {t("preview.zoom.percent", { percent: 150 })}
          </button>
        </div>
      </div>

      {failed && (
        <div className="preview-page-notice" role="status">
          {t("preview.page.unavailable")}
        </div>
      )}

      {loading && (
        <div className="preview-page-loading" role="status" aria-busy="true">
          {t("preview.page.loading")}
        </div>
      )}

      {activeUrl !== null && (
        <div className={`preview-page-stage zoom-${zoom}`}>
          <div className="preview-page-canvas">
            <img
              className="preview-page-image"
              src={activeUrl}
              alt={t("preview.page.alt", { title, page })}
            />
            {activeHighlightRects.length > 0 && (
              <svg
                className="preview-highlight-overlay"
                viewBox="0 0 1 1"
                preserveAspectRatio="none"
                aria-hidden="true"
              >
                {activeHighlightRects.map((rect, index) => (
                  <rect
                    key={`${index}-${rect.x}-${rect.y}`}
                    className="preview-highlight-rect"
                    x={rect.x}
                    y={rect.y}
                    width={rect.width}
                    height={rect.height}
                  />
                ))}
              </svg>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
