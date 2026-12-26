// Pure-driven page image viewer for PDF and standalone image previews
// (SPEC-0014-R115..R119). Renders PNG bytes fetched via the injected typed API
// as a `data:image/png` URL with an optional `<svg>` highlight overlay slot;
// builds no HTML and holds no layout/width math of its own.
import { useEffect, useState } from "react";
import type { PreviewPageHighlights } from "../api/types.ts";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import {
  pageCacheKey,
  stepPage,
  type PreviewPageCache,
  type PreviewZoom,
} from "./pages.ts";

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
  terms: string[],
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
  /** Optional SVG highlight fetcher for literal/folded snippet terms (PDF only). */
  fetchHighlights?: FetchPreviewPageHighlights;
  /** Bounded literal/folded terms extracted from the active hit snippet. */
  highlightTerms?: readonly string[];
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
  highlightTerms = [],
  highlightRects,
  onPageChange,
  onZoomChange,
  onPageFailed,
}: PreviewPageProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const key = pageCacheKey(docId, page, widthPx);
  const termsKey = `${docId}\0${page}\0${highlightTerms.join("\0")}`;
  const [state, setState] = useState<{
    key: string;
    url: string | null;
    error: boolean;
  }>(() => {
    const cached = cache.get(key);
    return { key, url: cached, error: false };
  });
  const [fetchedHighlights, setFetchedHighlights] = useState<{
    key: string;
    rects: PreviewHighlightRect[];
  }>({ key: "", rects: [] });

  useEffect(() => {
    const cached = cache.get(key);
    if (cached !== null) {
      setState({ key, url: cached, error: false });
      return;
    }

    let cancelled = false;
    setState((current) => ({
      key,
      url: current.key === key ? current.url : null,
      error: false,
    }));

    fetchPage(docId, page, widthPx)
      .then((bytes) => {
        if (cancelled) return;
        if (bytes.length === 0) {
          setState({ key, url: null, error: true });
          onPageFailed?.();
          return;
        }
        const url = cache.put(key, bytes);
        setState({ key, url, error: false });
      })
      .catch(() => {
        if (cancelled) return;
        setState({ key, url: null, error: true });
        onPageFailed?.();
      });

    return () => {
      cancelled = true;
    };
  }, [cache, docId, fetchPage, key, onPageFailed, page, widthPx]);

  useEffect(() => {
    if (
      highlightRects !== undefined ||
      kind !== "pdf" ||
      fetchHighlights === undefined ||
      highlightTerms.length === 0
    ) {
      return;
    }

    let cancelled = false;
    fetchHighlights(docId, page, [...highlightTerms])
      .then((reply) => {
        if (cancelled) return;
        const rects = reply !== null && reply.has_text_layer ? reply.rects : [];
        setFetchedHighlights({ key: termsKey, rects });
      })
      .catch(() => {
        if (cancelled) return;
        setFetchedHighlights({ key: termsKey, rects: [] });
      });

    return () => {
      cancelled = true;
    };
  }, [
    docId,
    fetchHighlights,
    highlightRects,
    highlightTerms,
    kind,
    page,
    termsKey,
  ]);

  const activeUrl = state.key === key ? state.url : cache.get(key);
  const failed = state.key === key && state.error;
  const loading = activeUrl === null && !failed;
  const total = pageCount > 0 ? pageCount : 1;
  const activeHighlightRects: readonly PreviewHighlightRect[] =
    highlightRects ??
    (kind === "pdf" &&
    highlightTerms.length > 0 &&
    fetchedHighlights.key === termsKey
      ? fetchedHighlights.rects
      : []);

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
