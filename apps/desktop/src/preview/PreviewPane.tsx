// The preview pane: backend-projected text context around one hit's snippet,
// collapsible file-details header, mode switch (Page / Rendered / Text) with
// PDF/image page viewer, Markdown/HTML and structured Office/ODF previews, and
// localized fallback (SPEC-0014-R49-R52, R114-R123).
//
// It renders the pure modules' view models and dispatches intents; it builds
// no markup from the snippet or context (text is always rendered as text nodes),
// derives no locator from offsets, and calls no IPC directly.
import { useCallback, useMemo, useRef, useState, type ReactNode } from "react";
import {
  followPassage,
  Requests,
  usePassageScroll,
  type LastRequests,
  type Passage,
} from "./reasons.ts";
import type {
  HitSnippet,
  Mark,
  PreviewInfo,
  SearchHit,
  TextContextWindow,
} from "../api/types.ts";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { cleanPath, basename, parentPath } from "../lib/paths.ts";
import type { DocumentView } from "../types.ts";
import { copiesView } from "../search/copies.ts";
import { matchTags } from "../search/emissions.ts";
import { isFileOnly, noTextKey } from "../search/noText.ts";
import { partialReasonKey } from "../search/partial.ts";
import { isOfficePreviewMode, previewMode } from "./adapters.ts";
import { HtmlPreview, type FetchPreviewHtml } from "./HtmlPreview.tsx";
import { placeLabel } from "./locator.ts";
import { passagePlace } from "./passage.ts";
import {
  MarkdownPreview,
  type FetchPreviewMarkdown,
} from "./MarkdownPreview.tsx";
import { officePreviewHints } from "./office.ts";
import { OfficePreview, type FetchPreviewOffice } from "./OfficePreview.tsx";
import {
  clampPage,
  createPreviewPageCache,
  initialPreviewPage,
  MIN_PREVIEW_PAGE_WIDTH,
  NO_MARKS,
  widthBucket,
  type PreviewPageCache,
  type PreviewZoom,
} from "./pages.ts";
import {
  PreviewPage,
  type FetchPreviewPage,
  type FetchPreviewPageHighlights,
} from "./PreviewPage.tsx";
import { relevancePercent } from "./relevance.ts";
import {
  highlightLabel,
  segmentClass,
  toSegments,
  truncationMarkers,
} from "./segments.ts";

export type PreviewPaneProps = {
  hit: SearchHit;
  /** The `HitSnippet` aligned to this hit in the current emission, if any. */
  snippet: HitSnippet | null;
  /** The words to mark, from the update whose results are shown (R76). */
  marks?: readonly Mark[];
  /** Whether that update is the last list of its search (R137). */
  final?: boolean;
  /** Whether a list can still bring the snippet of the row (R137). */
  searching?: boolean;
  /** The surrounding document metadata/text fallback, when the shell offered it. */
  document: DocumentView | null;
  /** Backend-projected neighbor-passage context window (SPEC-0002-R63). */
  textContext?: TextContextWindow | null;
  /** Capability and page count reported by `get_preview_info` (SPEC-0002-R64). */
  previewInfo?: PreviewInfo | null;
  /** Current preview pane CSS width from the desktop layout state. */
  previewPaneWidth?: number;
  /** Typed API wrapper for fetching encoded PNG preview page bytes. */
  fetchPreviewPage?: FetchPreviewPage;
  /** Typed API wrapper for fetching PDF SVG highlight rectangles. */
  fetchPreviewPageHighlights?: FetchPreviewPageHighlights;
  /** Typed API wrapper for fetching bounded Markdown source (SPEC-0002-R67). */
  fetchPreviewMarkdown?: FetchPreviewMarkdown;
  /** Typed API wrapper for fetching sanitized + highlighted HTML (SPEC-0002-R67). */
  fetchPreviewHtml?: FetchPreviewHtml;
  /** Typed API wrapper for fetching structured Office/ODF previews (SPEC-0002-R68). */
  fetchPreviewOffice?: FetchPreviewOffice;
  onClose: () => void;
  onOpen: () => void;
  onReveal: () => void;
  /** The same two actions for another file with the same text (R132). */
  onOpenCopy: (docId: string) => void;
  onRevealCopy: (docId: string) => void;
};

export function PreviewPane({
  hit,
  snippet,
  marks = NO_MARKS,
  final = true,
  searching = false,
  document: documentView,
  textContext = null,
  previewInfo = null,
  previewPaneWidth = MIN_PREVIEW_PAGE_WIDTH,
  fetchPreviewPage,
  fetchPreviewPageHighlights,
  fetchPreviewMarkdown,
  fetchPreviewHtml,
  fetchPreviewOffice,
  onClose,
  onOpen,
  onReveal,
  onOpenCopy,
  onRevealCopy,
}: PreviewPaneProps) {
  const { i18n } = useI18n();
  const { t } = i18n;

  // The page and the place of a passage stay while the row has it (R137).
  const [held, setHeld] = useState<Passage | null>(null);
  const passage = followPassage(held, hit, snippet, searching);
  if (passage !== held) setHeld(passage);

  // The view, the zoom, and the details belong to the document, so a better
  // passage keeps them (R136).
  const docKey = hit.doc_id;
  const [expandedKey, setExpandedKey] = useState<string | null>(null);
  const detailsExpanded = expandedKey === docKey;

  // A file without text shows its pages or says why it has no text (R131):
  // there is no passage for any other preview, and no text to switch to.
  const fileOnly = isFileOnly(hit);
  const copies = copiesView(hit.copies);
  const adapterMode = previewMode(hit.ext);
  const officeMode = isOfficePreviewMode(adapterMode) ? adapterMode : null;
  const isSourceVisual =
    adapterMode === "markdown" || adapterMode === "html" || officeMode !== null;
  const supportsVisualMode = adapterMode !== "text";

  const [modeChoice, setModeChoice] = useState<{
    key: string;
    mode: "text" | "visual";
  } | null>(null);
  const [pageChoice, setPageChoice] = useState<{
    key: string;
    chunkId: number;
    page: number;
  } | null>(null);
  // A new passage shows its own page, also when an earlier one comes back.
  if (pageChoice?.key === docKey && pageChoice.chunkId !== passage.chunkId) {
    setPageChoice(null);
  }
  const [zoomChoice, setZoomChoice] = useState<{
    key: string;
    zoom: PreviewZoom;
  } | null>(null);
  const [visualFailedKey, setVisualFailedKey] = useState<string | null>(null);

  // A document that is shown again is read again: its file may have changed.
  const requests = useMemo<LastRequests>(() => new Map(), [docKey]);
  const pageCacheRef = useRef<PreviewPageCache | null>(null);
  if (pageCacheRef.current === null) {
    pageCacheRef.current = createPreviewPageCache(2);
  }

  const pageKind: "pdf" | "image" | null =
    previewInfo !== null &&
    (previewInfo.kind === "pdf" || previewInfo.kind === "image")
      ? previewInfo.kind
      : null;
  const pageCount = previewInfo?.pages ?? 0;
  const pageAvailable =
    (adapterMode === "pdf" || adapterMode === "image") &&
    pageKind !== null &&
    pageCount >= 1 &&
    fetchPreviewPage !== undefined &&
    visualFailedKey !== docKey;

  const markdownAvailable =
    !fileOnly &&
    adapterMode === "markdown" &&
    fetchPreviewMarkdown !== undefined &&
    (previewInfo === null || previewInfo.kind === "markdown") &&
    visualFailedKey !== docKey;

  const htmlAvailable =
    !fileOnly &&
    adapterMode === "html" &&
    fetchPreviewHtml !== undefined &&
    (previewInfo === null || previewInfo.kind === "html") &&
    visualFailedKey !== docKey;

  const officeAvailable =
    !fileOnly &&
    officeMode !== null &&
    fetchPreviewOffice !== undefined &&
    (previewInfo === null || previewInfo.kind === officeMode) &&
    visualFailedKey !== docKey;

  const visualAvailable =
    pageAvailable || markdownAvailable || htmlAvailable || officeAvailable;

  // Visual-capable hits default to visual mode once supported; explicit user
  // choice overrides between modes without losing hit state.
  const activeMode: "text" | "visual" = visualAvailable
    ? !fileOnly && modeChoice?.key === docKey
      ? modeChoice.mode
      : "visual"
    : "text";

  const showUnavailableNotice =
    !fileOnly &&
    supportsVisualMode &&
    (visualFailedKey === docKey ||
      (previewInfo !== null && previewInfo.kind === "text") ||
      (modeChoice?.key === docKey &&
        modeChoice.mode === "visual" &&
        !visualAvailable));

  const currentZoom: PreviewZoom =
    zoomChoice?.key === docKey ? zoomChoice.zoom : "fit";
  const currentPage = clampPage(
    pageChoice?.key === docKey
      ? pageChoice.page
      : initialPreviewPage(passage, passage.snippet),
    pageCount > 0 ? pageCount : 1,
  );
  const dpr = typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1;
  const targetWidthPx = widthBucket(previewPaneWidth, dpr, currentZoom);

  const handleVisualFailed = useCallback(() => {
    setVisualFailedKey(docKey);
  }, [docKey]);

  const handleSwitchToText = useCallback(() => {
    setModeChoice({ key: docKey, mode: "text" });
  }, [docKey]);

  // ADR-0089: sheet/row/slide hints come from the engine's locator only.
  const officeHints =
    officeMode === null
      ? null
      : officePreviewHints(officeMode, passage.snippet?.locator ?? null);

  // R51: the locator the engine supplied always wins; the v1 page field is
  // only a fallback, and neither is derived from an offset.
  const place = placeLabel(passage.snippet?.locator ?? null, passage.page);
  const relevance = relevancePercent(hit.score);
  // The persisted projection is authoritative when the shell offered it;
  // otherwise the hit's additive flag carries the reason (ADR-0058 decision 9).
  const partialReason =
    documentView?.coverage?.reason ?? hit.partial_reason ?? null;
  const partialDetail =
    hit.partial === true || documentView?.coverage?.complete === false
      ? t("search.result.partial.detail", {
          reason: t(partialReasonKey(partialReason)),
        })
      : null;

  /** Renders highlighted snippet segments as text nodes and `<mark>`s (R49). */
  const renderHighlightedSnippet = (
    text: string,
    highlights: HitSnippet["highlights"],
  ): ReactNode[] => {
    const segments = toSegments(text, highlights);
    return segments.map((segment, index) => {
      const label = highlightLabel(segment.kind);
      const key = `segment-${index}`;
      return label === null ? (
        <span key={key}>{segment.text}</span>
      ) : (
        <mark key={key} className={segmentClass(segment.kind)}>
          {segment.text}
          <span className="sr-only">{t(label)}</span>
        </mark>
      );
    });
  };

  /** The text context or snippet as text nodes and `<mark>`s; never HTML (R49). */
  const body = (): ReactNode => {
    if (fileOnly) return t(noTextKey(hit.no_text));

    if (textContext !== null && textContext.aligned) {
      const nodes: ReactNode[] = [];
      if (textContext.leading_truncated) {
        nodes.push(
          <span key="leading-marker" className="snippet-marker">
            {t("preview.truncation.leading")}
          </span>,
        );
      }
      if (textContext.before.length > 0) {
        nodes.push(
          <span key="context-before" className="preview-context-before">
            {textContext.before}
          </span>,
        );
      }
      nodes.push(
        <span key="passage" className="preview-passage">
          {snippet === null ? (
            <span className="preview-context-snippet">
              {textContext.snippet}
            </span>
          ) : (
            renderHighlightedSnippet(textContext.snippet, snippet.highlights)
          )}
        </span>,
      );
      if (textContext.after.length > 0) {
        nodes.push(
          <span key="context-after" className="preview-context-after">
            {textContext.after}
          </span>,
        );
      }
      if (textContext.trailing_truncated) {
        nodes.push(
          <span key="trailing-marker" className="snippet-marker">
            {t("preview.truncation.trailing")}
          </span>,
        );
      }
      return nodes;
    }

    if (snippet !== null) {
      const markers = truncationMarkers(snippet);
      const nodes: ReactNode[] = [];
      if (markers.leading !== null) {
        nodes.push(
          <span key="leading-marker" className="snippet-marker">
            {t(markers.leading)}
          </span>,
        );
      }
      nodes.push(...renderHighlightedSnippet(hit.snippet, snippet.highlights));
      if (markers.trailing !== null) {
        nodes.push(
          <span key="trailing-marker" className="snippet-marker">
            {t(markers.trailing)}
          </span>,
        );
      }
      return nodes;
    }

    if (textContext !== null) {
      const nodes: ReactNode[] = [
        <span key="context-after" className="preview-context-after">
          {textContext.after}
        </span>,
      ];
      if (textContext.trailing_truncated) {
        nodes.push(
          <span key="trailing-marker" className="snippet-marker">
            {t("preview.truncation.trailing")}
          </span>,
        );
      }
      return nodes;
    }

    // No structured snippet or text context yet: plain fallback from document.
    return documentView === null ? null : documentView.content.slice(0, 12000);
  };

  // The Text view opens at the passage once its context is there.
  const textRef = usePassageScroll<HTMLDivElement>(
    textContext === null ? null : `${docKey}\0${passage.chunkId}`,
    (body) =>
      body.querySelector(".preview-passage") ??
      // Another text than the context window: the passage is looked for.
      passagePlace(body, passage.text, ".snippet-marker, .sr-only") ??
      body.querySelector("mark"),
  );

  return (
    <Requests.Provider value={requests}>
      <div className="preview-head">
        <div>
          <div className="preview-kicker">{t("preview.kicker")}</div>
          <h3>{hit.title}</h3>
        </div>
        <button
          type="button"
          className="icon-button"
          onClick={onClose}
          aria-label={t("preview.action.close")}
        >
          <Icon name="x" />
        </button>
      </div>

      <div className="preview-details">
        <button
          type="button"
          className="preview-details-toggle"
          aria-expanded={detailsExpanded}
          aria-label={t(
            detailsExpanded ? "preview.details.hide" : "preview.details.show",
          )}
          onClick={() => setExpandedKey(detailsExpanded ? null : docKey)}
        >
          <span className="preview-details-summary">
            <span>{hit.ext.toUpperCase()}</span>
            {place !== null && <span>{t(place.key, place.values)}</span>}
            {documentView !== null && (
              <span>{i18n.bytes(documentView.size)}</span>
            )}
            {documentView !== null && (
              <span>{i18n.date(documentView.modified)}</span>
            )}
          </span>
          <span className="preview-details-chevron" aria-hidden="true">
            <Icon name="chevronDown" />
          </span>
        </button>
        {partialDetail !== null && (
          <div className="preview-partial preview-partial-banner">
            {partialDetail}
          </div>
        )}
        {detailsExpanded && (
          <div className="preview-details-panel">
            <div className="preview-path" title={cleanPath(hit.path)}>
              <span className="preview-file">{basename(hit.path)}</span>
              <span className="preview-dir">{parentPath(hit.path)}</span>
            </div>
            <div className="preview-meta">
              {relevance !== null && (
                <span>
                  {t("preview.meta.relevance", { percent: relevance })}
                </span>
              )}
            </div>
            {matchTags(hit).length > 0 && (
              <div className="preview-modes">
                {t("preview.meta.matched", {
                  modes: matchTags(hit)
                    .map((tag) => t(tag.key))
                    .join(" · "),
                })}
              </div>
            )}
          </div>
        )}
      </div>

      {copies !== null && (
        <section className="preview-copies">
          <h4 id="preview-copies-title">{t("preview.copies.title")}</h4>
          <ul aria-labelledby="preview-copies-title">
            {copies.files.map((file) => {
              const named = { name: file.name, folder: file.folder };
              return (
                <li key={file.docId}>
                  <span className="preview-copy-place" title={file.path}>
                    <span className="preview-file">{file.name}</span>
                    <span className="preview-dir">{file.folder}</span>
                  </span>
                  <button
                    type="button"
                    className="link-button"
                    aria-label={t("preview.copies.openNamed", named)}
                    onClick={() => onOpenCopy(file.docId)}
                  >
                    {t("search.contextMenu.open")}
                  </button>
                  <button
                    type="button"
                    className="link-button"
                    aria-label={t("preview.copies.revealNamed", named)}
                    onClick={() => onRevealCopy(file.docId)}
                  >
                    {t("search.contextMenu.reveal")}
                  </button>
                </li>
              );
            })}
          </ul>
          {copies.more > 0 && (
            <p className="preview-copies-more">
              {t("preview.copies.more", { count: copies.more })}
            </p>
          )}
        </section>
      )}

      {supportsVisualMode && !fileOnly && (
        <div
          className="preview-mode-bar"
          role="group"
          aria-label={t("preview.mode.label")}
        >
          <button
            type="button"
            className={`preview-mode-button${activeMode === "visual" ? " active" : ""}`}
            aria-pressed={activeMode === "visual"}
            onClick={() => setModeChoice({ key: docKey, mode: "visual" })}
          >
            {t(isSourceVisual ? "preview.mode.rendered" : "preview.mode.page")}
          </button>
          <button
            type="button"
            className={`preview-mode-button${activeMode === "text" ? " active" : ""}`}
            aria-pressed={activeMode === "text"}
            onClick={() => setModeChoice({ key: docKey, mode: "text" })}
          >
            {t("preview.mode.text")}
          </button>
        </div>
      )}

      {showUnavailableNotice && (
        <div className="preview-page-notice" role="status">
          {t(
            isSourceVisual
              ? "preview.source.unavailable"
              : "preview.page.unavailable",
          )}
        </div>
      )}

      {activeMode === "visual" && !passage.known ? (
        // It opens at its passage, so it waits for it.
        <div className="preview-page-loading" role="status">
          {t("preview.source.loading")}
        </div>
      ) : activeMode === "visual" &&
        pageAvailable &&
        pageKind !== null &&
        fetchPreviewPage !== undefined ? (
        <PreviewPage
          docId={hit.doc_id}
          title={hit.title}
          kind={pageKind}
          page={currentPage}
          pageCount={pageCount}
          zoom={currentZoom}
          widthPx={targetWidthPx}
          fetchPage={fetchPreviewPage}
          cache={pageCacheRef.current}
          fetchHighlights={fetchPreviewPageHighlights}
          marks={marks}
          onPageChange={(nextPage) =>
            setPageChoice({
              key: docKey,
              chunkId: passage.chunkId,
              page: nextPage,
            })
          }
          onZoomChange={(nextZoom) =>
            setZoomChoice({ key: docKey, zoom: nextZoom })
          }
          onPageFailed={handleVisualFailed}
        />
      ) : activeMode === "visual" &&
        markdownAvailable &&
        fetchPreviewMarkdown !== undefined ? (
        <MarkdownPreview
          docId={hit.doc_id}
          fetchMarkdown={fetchPreviewMarkdown}
          marks={marks}
          passageId={passage.chunkId}
          passageText={passage.text}
          onSwitchToText={handleSwitchToText}
          onFailed={handleVisualFailed}
        />
      ) : activeMode === "visual" &&
        htmlAvailable &&
        fetchPreviewHtml !== undefined ? (
        <HtmlPreview
          docId={hit.doc_id}
          title={hit.title}
          fetchHtml={fetchPreviewHtml}
          marks={marks}
          passageId={passage.chunkId}
          passageText={passage.text}
          final={final}
          onSwitchToText={handleSwitchToText}
          onOpenFile={onOpen}
          onFailed={handleVisualFailed}
        />
      ) : activeMode === "visual" &&
        officeAvailable &&
        officeMode !== null &&
        officeHints !== null &&
        fetchPreviewOffice !== undefined ? (
        <OfficePreview
          docId={hit.doc_id}
          title={hit.title}
          mode={officeMode}
          sheetHint={officeHints.sheetHint}
          rowHint={officeHints.rowHint}
          slideHint={officeHints.slideHint}
          fetchOffice={fetchPreviewOffice}
          marks={marks}
          passageId={passage.chunkId}
          passageText={passage.text}
          onSwitchToText={handleSwitchToText}
          onFailed={handleVisualFailed}
        />
      ) : (
        <div className="preview-body" ref={textRef}>
          {body()}
        </div>
      )}

      <div className="preview-foot">
        <div className="preview-actions">
          <button type="button" className="primary" onClick={onOpen}>
            {t("preview.action.openFile")}
            <Icon name="arrow" />
          </button>
          <button type="button" className="secondary" onClick={onReveal}>
            {t("preview.action.reveal")}
          </button>
        </div>
      </div>
    </Requests.Provider>
  );
}
