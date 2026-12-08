// The preview pane: backend-projected text context around one hit's snippet,
// collapsible file-details header, mode shell (Text / Page), localized locator,
// and the two file actions (SPEC-0014-R49-R52, R114-R119).
//
// It renders the pure modules' view models and dispatches intents; it builds
// no markup from the snippet or context (text is always rendered as text nodes),
// derives no locator from offsets, and calls no IPC.
import { useState, type ReactNode } from "react";
import type { HitSnippet, SearchHit, TextContextWindow } from "../api/types.ts";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { cleanPath, basename, parentPath } from "../lib/paths.ts";
import type { DocumentView } from "../types.ts";
import { matchTags } from "../search/emissions.ts";
import { partialReasonKey } from "../search/partial.ts";
import { previewMode } from "./adapters.ts";
import { placeLabel } from "./locator.ts";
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
  /** The surrounding document metadata/text fallback, when the shell offered it. */
  document: DocumentView | null;
  /** Backend-projected neighbor-passage context window (SPEC-0002-R63). */
  textContext?: TextContextWindow | null;
  onClose: () => void;
  onOpen: () => void;
  onReveal: () => void;
};

export function PreviewPane({
  hit,
  snippet,
  document: documentView,
  textContext = null,
  onClose,
  onOpen,
  onReveal,
}: PreviewPaneProps) {
  const { i18n } = useI18n();
  const { t } = i18n;

  const hitKey = `${hit.doc_id}:${hit.chunk_id}`;
  const [expandedKey, setExpandedKey] = useState<string | null>(null);
  const detailsExpanded = expandedKey === hitKey;

  const adapterMode = previewMode(hit.ext);
  const supportsPageMode = adapterMode !== "text";
  const [modeChoice, setModeChoice] = useState<{
    key: string;
    mode: "text" | "page";
  } | null>(null);
  const activeMode: "text" | "page" =
    supportsPageMode && modeChoice?.key === hitKey ? modeChoice.mode : "text";

  // R51: the locator the engine supplied always wins; the v1 page field is
  // only a fallback, and neither is derived from an offset.
  const place = placeLabel(snippet?.locator ?? null, hit.page);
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
      if (snippet !== null && textContext.snippet === hit.snippet) {
        nodes.push(
          ...renderHighlightedSnippet(textContext.snippet, snippet.highlights),
        );
      } else if (snippet !== null) {
        nodes.push(
          ...renderHighlightedSnippet(textContext.snippet, snippet.highlights),
        );
      } else {
        nodes.push(
          <span key="context-snippet" className="preview-context-snippet">
            {textContext.snippet}
          </span>,
        );
      }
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

  return (
    <>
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

      <div className="preview-details-bar">
        <button
          type="button"
          className="preview-details-toggle"
          aria-expanded={detailsExpanded}
          aria-label={t(
            detailsExpanded ? "preview.details.hide" : "preview.details.show",
          )}
          onClick={() => setExpandedKey(detailsExpanded ? null : hitKey)}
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
          <span className="preview-details-chevron">
            <Icon name={detailsExpanded ? "chevronUp" : "chevronDown"} />
          </span>
        </button>
        {partialDetail !== null && (
          <div className="preview-partial preview-partial-banner">
            {partialDetail}
          </div>
        )}
      </div>

      {detailsExpanded && (
        <div className="preview-details-panel">
          <div className="preview-path" title={cleanPath(hit.path)}>
            <span className="preview-file">{basename(hit.path)}</span>
            <span className="preview-dir">{parentPath(hit.path)}</span>
          </div>
          <div className="preview-meta">
            <span>{hit.ext.toUpperCase()}</span>
            {documentView !== null && (
              <span>{i18n.bytes(documentView.size)}</span>
            )}
            {documentView !== null && (
              <span>{i18n.date(documentView.modified)}</span>
            )}
            {place !== null && <span>{t(place.key, place.values)}</span>}
            {partialDetail !== null && (
              <span className="preview-partial">{partialDetail}</span>
            )}
            {relevance !== null && (
              <span>{t("preview.meta.relevance", { percent: relevance })}</span>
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

      {supportsPageMode && (
        <div
          className="preview-mode-bar"
          role="group"
          aria-label={t("preview.mode.label")}
        >
          <button
            type="button"
            className={`preview-mode-button${activeMode === "page" ? " active" : ""}`}
            aria-pressed={activeMode === "page"}
            onClick={() => setModeChoice({ key: hitKey, mode: "page" })}
          >
            {t("preview.mode.page")}
          </button>
          <button
            type="button"
            className={`preview-mode-button${activeMode === "text" ? " active" : ""}`}
            aria-pressed={activeMode === "text"}
            onClick={() => setModeChoice({ key: hitKey, mode: "text" })}
          >
            {t("preview.mode.text")}
          </button>
        </div>
      )}

      {activeMode === "page" && supportsPageMode && (
        <div className="preview-page-notice" role="status">
          {t("preview.page.unavailable")}
        </div>
      )}

      <div className="preview-body">{body()}</div>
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
    </>
  );
}
