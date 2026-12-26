// Locked-down HTML visual preview using `<iframe sandbox="">` + Blob URL
// (SPEC-0014-R121, ADR-0088).
//
// Receives backend-sanitized HTML with strict inner meta-CSP and pre-injected
// `<mark class="seeky-hit" id="seeky-first-hit">` highlights. Holds at most
// one active Blob URL and revokes it immediately on hit change or unmount.
import { useEffect, useState } from "react";
import type { Mark, PreviewHtml } from "../api/types.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { marksKey } from "./pages.ts";

export type FetchPreviewHtml = (
  id: string,
  marks: Mark[],
  maxBytes?: number,
) => Promise<PreviewHtml | null>;

export type HtmlPreviewProps = {
  docId: string;
  title: string;
  fetchHtml: FetchPreviewHtml;
  /** The words to mark, from the update of the results (R121). */
  marks: readonly Mark[];
  onSwitchToText: () => void;
  onOpenFile?: () => void;
  onFailed: () => void;
};

type HtmlState =
  | { status: "loading"; key: string }
  | {
      status: "ready";
      key: string;
      blobUrl: string;
      src: string;
      truncated: boolean;
      bytesRead: number;
      externalResourcesBlocked: boolean;
    };

export function HtmlPreview({
  docId,
  title,
  fetchHtml,
  marks,
  onSwitchToText,
  onOpenFile,
  onFailed,
}: HtmlPreviewProps) {
  const { i18n } = useI18n();
  const { t } = i18n;

  const requestKey = `${docId}\u0001${marksKey(marks)}`;

  const [state, setState] = useState<HtmlState>({
    status: "loading",
    key: requestKey,
  });

  useEffect(() => {
    let active = true;
    let createdUrl: string | null = null;
    setState({ status: "loading", key: requestKey });

    void fetchHtml(docId, [...marks])
      .then((payload) => {
        if (!active) return;
        if (payload === null || typeof URL.createObjectURL !== "function") {
          onFailed();
          return;
        }
        try {
          const blob = new Blob([payload.html], {
            type: "text/html;charset=utf-8",
          });
          createdUrl = URL.createObjectURL(blob);
        } catch {
          onFailed();
          return;
        }
        const src = payload.has_first_hit
          ? `${createdUrl}#seeky-first-hit`
          : createdUrl;
        setState({
          status: "ready",
          key: requestKey,
          blobUrl: createdUrl,
          src,
          truncated: payload.truncated,
          bytesRead: payload.bytes_read,
          externalResourcesBlocked: payload.external_resources_blocked === true,
        });
      })
      .catch(() => {
        if (!active) return;
        onFailed();
      });

    return () => {
      active = false;
      if (createdUrl !== null && typeof URL.revokeObjectURL === "function") {
        URL.revokeObjectURL(createdUrl);
      }
    };
  }, [docId, requestKey, fetchHtml, onFailed]);

  if (state.status === "loading" || state.key !== requestKey) {
    return (
      <div className="preview-page-loading" role="status">
        {t("preview.source.loading")}
      </div>
    );
  }

  return (
    <div className="preview-html-surface">
      {state.truncated && (
        <div className="preview-source-truncated" role="status">
          <span>
            {t("preview.source.truncated", {
              size: i18n.bytes(state.bytesRead),
            })}
          </span>
          <button
            type="button"
            className="preview-source-switch-btn"
            onClick={onSwitchToText}
          >
            {t("preview.source.switchToText")}
          </button>
        </div>
      )}
      {state.externalResourcesBlocked && (
        <div className="preview-html-external-notice" role="status">
          <span>{t("preview.html.externalBlocked")}</span>
          {onOpenFile !== undefined && (
            <button
              type="button"
              className="preview-source-switch-btn"
              onClick={onOpenFile}
            >
              {t("preview.html.openInBrowser")}
            </button>
          )}
        </div>
      )}
      <iframe
        className="preview-html-frame"
        sandbox=""
        referrerPolicy="no-referrer"
        title={t("preview.html.frameTitle", { title })}
        src={state.src}
      />
    </div>
  );
}
