// Pure page state, width-bucket calculation, and bounded two-entry PNG data-URL
// cache for the page preview (SPEC-0014-R116..R119, §4.14 / R54).
import type { HitSnippet, SearchHit } from "../api/types.ts";
import { pngDataUrl } from "../search/fileIcons.ts";
import { previewMode } from "./adapters.ts";

export type PreviewZoom = "fit" | "100" | "150";

/** Bounds for computed CSS width (before DPR scaling) and pixel width sent to IPC. */
export const MIN_PREVIEW_PAGE_WIDTH = 480;
export const MAX_PREVIEW_PAGE_WIDTH = 2000;
export const PREVIEW_WIDTH_BUCKET = 64;
export const MAX_PREVIEW_PIXEL_WIDTH = 4096;
export const DEFAULT_PREVIEW_CACHE_CAPACITY = 2;
export const MAX_HIGHLIGHT_TERMS = 8;
export const MAX_HIGHLIGHT_TERM_CHARS = 64;

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder();

/**
 * Extracts bounded literal/folded terms from the already displayed snippet
 * highlight byte ranges (`<= 8` terms, `<= 64` scalar characters each).
 *
 * Semantic-only hits without highlight spans return `[]` so the UI never
 * invents marks.
 */
export function extractHighlightTerms(
  hit: SearchHit,
  snippet: HitSnippet | null,
): string[] {
  if (snippet === null || snippet.highlights.length === 0) return [];
  const rawBytes = utf8Encoder.encode(hit.snippet);
  if (rawBytes.length === 0) return [];

  const terms: string[] = [];
  const seen = new Set<string>();
  for (const span of snippet.highlights) {
    if (terms.length >= MAX_HIGHLIGHT_TERMS) break;
    const start = Math.max(0, Math.min(rawBytes.length, span.start_utf8));
    const end = Math.max(start, Math.min(rawBytes.length, span.end_utf8));
    if (end <= start) continue;
    const rawTerm = utf8Decoder
      .decode(rawBytes.subarray(start, end))
      .replace(/\s+/g, " ")
      .trim();
    if (rawTerm.length === 0) continue;
    const capped = [...rawTerm].slice(0, MAX_HIGHLIGHT_TERM_CHARS).join("");
    if (seen.has(capped)) continue;
    seen.add(capped);
    terms.push(capped);
  }
  return terms;
}

const ZOOM_MIN_CSS_WIDTH: Record<PreviewZoom, number> = {
  fit: MIN_PREVIEW_PAGE_WIDTH,
  "100": 816,
  "150": 1224,
};

const ZOOM_SCALE: Record<PreviewZoom, number> = {
  fit: 1,
  "100": 1,
  "150": 1.5,
};

/** Clamps a 1-based page number to `1..=totalPages` (or `>= 1` when unknown). */
export function clampPage(
  page: number,
  totalPages: number | null | undefined,
): number {
  const base = Number.isFinite(page) ? Math.floor(page) : 1;
  const atLeastOne = Math.max(1, base);
  if (
    totalPages === null ||
    totalPages === undefined ||
    !Number.isFinite(totalPages) ||
    totalPages < 1
  ) {
    return atLeastOne;
  }
  return Math.min(Math.floor(totalPages), atLeastOne);
}

/** Moves one page backward or forward and clamps to valid bounds. */
export function stepPage(
  current: number,
  delta: -1 | 1,
  totalPages: number | null | undefined,
): number {
  return clampPage(current + delta, totalPages);
}

/** Picks the initial 1-based page when opening a preview hit. */
export function initialPreviewPage(
  hit: SearchHit,
  snippet: HitSnippet | null,
): number {
  if (previewMode(hit.ext) === "image") return 1;
  const locatorPage =
    snippet?.locator?.kind === "page" ? snippet.locator.page : null;
  return clampPage(locatorPage ?? hit.page ?? 1, null);
}

/**
 * Computes a quantized pixel width for `get_preview_page`.
 *
 * The effective CSS width is clamped to `480..2000` CSS px, scaled by DPR
 * (clamped to `1..3`), bucketed to multiples of 64 px so minor resizes reuse
 * the cached image, and capped at `MAX_PREVIEW_PIXEL_WIDTH`.
 */
export function widthBucket(
  paneWidthCss: number,
  dpr: number,
  zoom: PreviewZoom,
): number {
  const baseCss =
    Number.isFinite(paneWidthCss) && paneWidthCss > 0
      ? paneWidthCss
      : MIN_PREVIEW_PAGE_WIDTH;
  const zoomedCss = Math.max(
    ZOOM_MIN_CSS_WIDTH[zoom],
    baseCss * ZOOM_SCALE[zoom],
  );
  const clampedCss = Math.min(
    MAX_PREVIEW_PAGE_WIDTH,
    Math.max(MIN_PREVIEW_PAGE_WIDTH, zoomedCss),
  );
  const safeDpr =
    Number.isFinite(dpr) && dpr > 0 ? Math.min(3, Math.max(1, dpr)) : 1;
  const rawPx = clampedCss * safeDpr;
  const bucketed =
    Math.round(rawPx / PREVIEW_WIDTH_BUCKET) * PREVIEW_WIDTH_BUCKET;
  return Math.min(
    MAX_PREVIEW_PIXEL_WIDTH,
    Math.max(MIN_PREVIEW_PAGE_WIDTH, bucketed),
  );
}

/** Stable cache key for one rendered base page image (term/theme independent). */
export function pageCacheKey(
  docId: string,
  page: number,
  widthPx: number,
): string {
  return `${docId}\0${page}\0${widthPx}`;
}

export interface PreviewPageCache {
  get(key: string): string | null;
  put(key: string, bytesOrUrl: Uint8Array | string): string;
  has(key: string): boolean;
  size(): number;
  keys(): string[];
  clear(): void;
}

/** Creates a bounded LRU cache of `data:image/png` URLs (default 2 entries). */
export function createPreviewPageCache(
  capacity = DEFAULT_PREVIEW_CACHE_CAPACITY,
): PreviewPageCache {
  const limit = Math.max(1, Math.floor(capacity));
  const entries = new Map<string, string>();

  function touch(key: string, value: string) {
    entries.delete(key);
    entries.set(key, value);
    while (entries.size > limit) {
      const oldest = entries.keys().next().value;
      if (oldest === undefined) break;
      entries.delete(oldest);
    }
  }

  return {
    get(key) {
      const existing = entries.get(key);
      if (existing === undefined) return null;
      touch(key, existing);
      return existing;
    },
    put(key, bytesOrUrl) {
      const url =
        typeof bytesOrUrl === "string" ? bytesOrUrl : pngDataUrl(bytesOrUrl);
      touch(key, url);
      return url;
    },
    has(key) {
      return entries.has(key);
    },
    size() {
      return entries.size;
    },
    keys() {
      return [...entries.keys()];
    },
    clear() {
      entries.clear();
    },
  };
}
