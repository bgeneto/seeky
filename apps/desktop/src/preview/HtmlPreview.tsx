// Locked-down HTML visual preview using `<iframe sandbox="">` + Blob URL
// (SPEC-0014-R121, ADR-0088).
//
// Receives backend-sanitized HTML with strict inner meta-CSP, pre-injected
// `<mark class="seeky-hit" id="seeky-first-hit">` highlights, and the anchor
// `seeky-passage` where the passage begins. Holds at most
// one active Blob URL and revokes it immediately on hit change or unmount.
import { useEffect, useState } from "react";
import type { Mark, PreviewHtml } from "../api/types.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { marksToSend, useAnswer, type SentMarks } from "./reasons.ts";

export type FetchPreviewHtml = (
  id: string,
  marks: Mark[],
  maxBytes?: number,
  passage?: string,
) => Promise<PreviewHtml | null>;

export type HtmlPreviewProps = {
  docId: string;
  title: string;
  fetchHtml: FetchPreviewHtml;
  /** The words to mark, from the update of the results (R121). */
  marks: readonly Mark[];
  /** The passage of the row: another one shows its place (R137). */
  passageId?: number;
  /** The line of text of the row: where the preview opens (R138). */
  passageText?: string;
  /** Whether the marks are those of a final list (R137). */
  final?: boolean;
  onSwitchToText: () => void;
  onOpenFile?: () => void;
  onFailed: () => void;
};

type Frame = {
  key: string;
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
  passageId = 0,
  passageText,
  final = true,
  onSwitchToText,
  onOpenFile,
  onFailed,
}: HtmlPreviewProps) {
  const { i18n } = useI18n();
  const { t } = i18n;

  const passage = `${docId}\u0001${passageId}`;
  const [held, setHeld] = useState<SentMarks | null>(null);
  const sent = marksToSend(held, passage, marks, final);
  if (sent !== held) setHeld(sent);
  const requestKey = `${sent.passage}\u0001${sent.key}`;
  const answer = useAnswer(
    "html",
    requestKey,
    () => fetchHtml(docId, [...sent.marks], undefined, passageText),
    onFailed,
  );

  const [frame, setFrame] = useState<Frame | null>(null);
  useEffect(() => {
    const payload = answer?.value;
    if (!answer || !payload) return;
    if (typeof URL.createObjectURL !== "function") {
      onFailed();
      return;
    }
    let url: string;
    try {
      const blob = new Blob([payload.html], {
        type: "text/html;charset=utf-8",
      });
      url = URL.createObjectURL(blob);
    } catch {
      onFailed();
      return;
    }
    const anchor = payload.has_passage
      ? "#seeky-passage"
      : payload.has_first_hit
        ? "#seeky-first-hit"
        : "";
    setFrame({
      key: answer.key,
      src: `${url}${anchor}`,
      truncated: payload.truncated,
      bytesRead: payload.bytes_read,
      externalResourcesBlocked: payload.external_resources_blocked === true,
    });
    return () => {
      setFrame(null);
      if (typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
    };
    // One Blob URL for each reply: a new callback must not load the frame again.
  }, [answer]);

  if (frame === null || frame.key !== requestKey) {
    return (
      <div className="preview-page-loading" role="status">
        {t("preview.source.loading")}
      </div>
    );
  }

  return (
    <div className="preview-html-surface">
      {frame.truncated && (
        <div className="preview-source-truncated" role="status">
          <span>
            {t("preview.source.truncated", {
              size: i18n.bytes(frame.bytesRead),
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
      {frame.externalResourcesBlocked && (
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
        src={frame.src}
      />
    </div>
  );
}
