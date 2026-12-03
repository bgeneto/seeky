// The preview pane: one hit's snippet highlighted from the engine's byte
// ranges, its localized locator, and the two file actions (SPEC-0014-R49-R52).
//
// It renders the pure modules' view models and dispatches intents; it builds
// no markup from the snippet (the text is always a text node), derives no
// locator from offsets, and calls no IPC (the app owns the two commands).
import type { ReactNode } from "react";
import type { HitSnippet, SearchHit } from "../api/types.ts";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { cleanPath, basename, parentPath } from "../lib/paths.ts";
import type { DocumentView } from "../types.ts";
import { matchTags } from "../search/emissions.ts";
import { partialReasonKey } from "../search/partial.ts";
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
  /** The surrounding document text, when the shell offered it. */
  document: DocumentView | null;
  onClose: () => void;
  onOpen: () => void;
  onReveal: () => void;
};

export function PreviewPane({
  hit,
  snippet,
  document: documentView,
  onClose,
  onOpen,
  onReveal,
}: PreviewPaneProps) {
  const { i18n } = useI18n();
  const { t } = i18n;

  // R51: the locator the engine supplied always wins; the v1 page field is
  // only a fallback, and neither is derived from an offset.
  const place = placeLabel(snippet?.locator ?? null, hit.page);
  const segments =
    snippet === null ? null : toSegments(hit.snippet, snippet.highlights);
  const markers =
    snippet === null
      ? { leading: null, trailing: null }
      : truncationMarkers(snippet);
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

  /** The snippet as text nodes and `<mark>`s; never parsed as markup (R49). */
  const body = (): ReactNode => {
    if (segments === null) {
      // No structured snippet yet (Instant/Hybrid emissions carry none): the
      // shell's document text is plain, with no client-side highlighting.
      return documentView === null
        ? null
        : documentView.content.slice(0, 12000);
    }
    const nodes: ReactNode[] = [];
    if (markers.leading !== null) {
      nodes.push(
        <span key="leading-marker" className="snippet-marker">
          {t(markers.leading)}
        </span>,
      );
    }
    segments.forEach((segment, index) => {
      const label = highlightLabel(segment.kind);
      const key = `segment-${index}`;
      nodes.push(
        label === null ? (
          <span key={key}>{segment.text}</span>
        ) : (
          // The accessible label differs for exact and folded matches; the
          // style token does the same visually (§4.11).
          <mark key={key} className={segmentClass(segment.kind)}>
            {segment.text}
            <span className="sr-only">{t(label)}</span>
          </mark>
        ),
      );
    });
    if (markers.trailing !== null) {
      nodes.push(
        <span key="trailing-marker" className="snippet-marker">
          {t(markers.trailing)}
        </span>,
      );
    }
    return nodes;
  };

  return (
    <>
      <div className="preview-head">
        <div>
          <div className="preview-kicker">{t("preview.kicker")}</div>
          <h3>{hit.title}</h3>
          <div className="preview-path" title={cleanPath(hit.path)}>
            <span className="preview-file">{basename(hit.path)}</span>
            <span className="preview-dir">{parentPath(hit.path)}</span>
          </div>
        </div>
        <button
          className="icon-button"
          onClick={onClose}
          aria-label={t("preview.action.close")}
        >
          <Icon name="x" />
        </button>
      </div>
      <div className="preview-meta">
        <span>{hit.ext.toUpperCase()}</span>
        {documentView !== null && <span>{i18n.bytes(documentView.size)}</span>}
        {documentView !== null && (
          <span>{i18n.date(documentView.modified)}</span>
        )}
        {place !== null && <span>{t(place.key, place.values)}</span>}
        {partialDetail !== null && (
          <span className="preview-partial">{partialDetail}</span>
        )}
        {/* The row no longer carries a bare 0-1 float; relevance is named
            and read as a percentage where the evidence lives (F12). */}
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
      <div className="preview-body">{body()}</div>
      <div className="preview-foot">
        <div className="preview-actions">
          <button className="primary" onClick={onOpen}>
            {t("preview.action.openFile")}
            <Icon name="arrow" />
          </button>
          <button className="secondary" onClick={onReveal}>
            {t("preview.action.reveal")}
          </button>
        </div>
      </div>
    </>
  );
}
