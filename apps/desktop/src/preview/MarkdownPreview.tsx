// Pure-React Markdown visual preview (SPEC-0014-R120, ADR-0088).
//
// Renders `parseMarkdownBlocks()` into safe React elements — never raw HTML
// DOM injection, never an iframe, never remote image loads, and
// never external link navigation. Highlights folded query terms and scrolls
// the first `<mark>` into view on load.
import { useMemo, type ReactNode } from "react";
import type { Mark, PreviewSource } from "../api/types.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import {
  createMarker,
  markdownText,
  parseMarkdownBlocks,
  type MarkdownBlockNode,
  type MarkdownInlineNode,
} from "./markdown.ts";
import { passagePlace } from "./passage.ts";
import { useAnswer, usePassageScroll } from "./reasons.ts";

export type FetchPreviewMarkdown = (
  id: string,
  maxBytes?: number,
) => Promise<PreviewSource | null>;

export type MarkdownPreviewProps = {
  docId: string;
  fetchMarkdown: FetchPreviewMarkdown;
  /** The words to mark, from the update of the results (R120). */
  marks: readonly Mark[];
  /** The passage of the row: another one scrolls to its place (R137). */
  passageId?: number;
  /** The line of text of the row: where the preview opens (R138). */
  passageText?: string;
  onSwitchToText: () => void;
  onFailed: () => void;
};

export function MarkdownPreview({
  docId,
  fetchMarkdown,
  marks,
  passageId = 0,
  passageText = "",
  onSwitchToText,
  onFailed,
}: MarkdownPreviewProps) {
  const { i18n } = useI18n();
  const { t } = i18n;

  const source =
    useAnswer("markdown", docId, () => fetchMarkdown(docId), onFailed)?.value ??
    null;

  const blocks = useMemo(
    () => (source === null ? [] : parseMarkdownBlocks(source.content)),
    [source],
  );

  const containerRef = usePassageScroll<HTMLDivElement>(
    `${docId}\0${passageId}`,
    (surface) => {
      const body = surface.querySelector(".preview-markdown-body") ?? surface;
      // An image has a label of the screen, not of the file.
      const skip = ".preview-md-image-placeholder";
      return (
        passagePlace(body, markdownText(passageText), skip) ??
        // Code is shown as it is written, and so is a passage of it.
        passagePlace(body, passageText, skip) ??
        surface.querySelector("mark.snippet-hit")
      );
    },
  );

  const split = useMemo(() => createMarker(marks), [marks]);

  const renderText = (text: string, keyPrefix: string): ReactNode => {
    const segments = split(text);
    if (segments.length === 1 && !segments[0].highlighted) {
      return segments[0].text;
    }
    return segments.map((segment, idx) =>
      segment.highlighted ? (
        <mark key={`${keyPrefix}-m-${idx}`} className="snippet-hit">
          {segment.text}
        </mark>
      ) : (
        <span key={`${keyPrefix}-t-${idx}`}>{segment.text}</span>
      ),
    );
  };

  const renderInlines = (
    nodes: readonly MarkdownInlineNode[],
    keyPrefix: string,
  ): ReactNode[] =>
    nodes.map((node, index) => {
      const key = `${keyPrefix}-${index}`;
      switch (node.kind) {
        case "text":
          return <span key={key}>{renderText(node.text, key)}</span>;
        case "strong":
          return <strong key={key}>{renderInlines(node.children, key)}</strong>;
        case "em":
          return <em key={key}>{renderInlines(node.children, key)}</em>;
        case "del":
          return <del key={key}>{renderInlines(node.children, key)}</del>;
        case "codespan":
          return (
            <code key={key} className="preview-md-inline-code">
              {renderText(node.text, key)}
            </code>
          );
        case "br":
          return <br key={key} />;
        case "link": {
          const tooltip = [node.title, node.href]
            .filter((part): part is string => Boolean(part))
            .join(" — ");
          return (
            <span
              key={key}
              className="preview-md-link"
              title={tooltip.length > 0 ? tooltip : undefined}
            >
              {renderInlines(node.children, key)}
            </span>
          );
        }
        case "image_placeholder": {
          const label =
            node.alt.length > 0
              ? t("preview.markdown.imageAlt", { alt: node.alt })
              : t("preview.markdown.imagePlaceholder");
          return (
            <span
              key={key}
              className="preview-md-image-placeholder"
              title={node.title ?? undefined}
            >
              {label}
            </span>
          );
        }
        case "raw_html":
          return (
            <span key={key} className="preview-md-raw-html">
              {node.text}
            </span>
          );
      }
    });

  const renderBlocks = (
    items: readonly MarkdownBlockNode[],
    keyPrefix: string,
  ): ReactNode[] =>
    items.map((block, index) => {
      const key = `${keyPrefix}-b-${index}`;
      switch (block.kind) {
        case "heading": {
          const children = renderInlines(block.children, key);
          switch (block.depth) {
            case 1:
              return <h1 key={key}>{children}</h1>;
            case 2:
              return <h2 key={key}>{children}</h2>;
            case 3:
              return <h3 key={key}>{children}</h3>;
            case 4:
              return <h4 key={key}>{children}</h4>;
            case 5:
              return <h5 key={key}>{children}</h5>;
            case 6:
              return <h6 key={key}>{children}</h6>;
          }
          break;
        }
        case "paragraph":
          return <p key={key}>{renderInlines(block.children, key)}</p>;
        case "code":
          return (
            <pre
              key={key}
              className="preview-md-code"
              data-lang={block.lang ?? undefined}
            >
              <code>{renderText(block.text, key)}</code>
            </pre>
          );
        case "blockquote":
          return (
            <blockquote key={key} className="preview-md-quote">
              {renderBlocks(block.blocks, key)}
            </blockquote>
          );
        case "callout": {
          const toneClass = `preview-md-callout preview-md-callout--${block.tone}`;
          if (block.fold !== null) {
            return (
              <details
                key={key}
                className={toneClass}
                data-callout-type={block.calloutType}
                open={block.fold === "open"}
              >
                <summary className="preview-md-callout-title">
                  {renderText(block.title, `${key}-title`)}
                </summary>
                <div className="preview-md-callout-body">
                  {renderBlocks(block.blocks, key)}
                </div>
              </details>
            );
          }
          return (
            <aside
              key={key}
              className={toneClass}
              data-callout-type={block.calloutType}
            >
              <div className="preview-md-callout-title">
                {renderText(block.title, `${key}-title`)}
              </div>
              <div className="preview-md-callout-body">
                {renderBlocks(block.blocks, key)}
              </div>
            </aside>
          );
        }
        case "list": {
          const listItems = block.items.map((item, itemIdx) => {
            const itemKey = `${key}-li-${itemIdx}`;
            return (
              <li
                key={itemKey}
                className={
                  item.checked !== null ? "preview-md-task-item" : undefined
                }
              >
                {item.checked !== null && (
                  <input
                    type="checkbox"
                    checked={item.checked}
                    readOnly
                    disabled
                    aria-hidden="true"
                  />
                )}
                <div className="preview-md-list-content">
                  {renderBlocks(item.blocks, itemKey)}
                </div>
              </li>
            );
          });
          return block.ordered ? (
            <ol key={key} start={block.start !== 1 ? block.start : undefined}>
              {listItems}
            </ol>
          ) : (
            <ul key={key}>{listItems}</ul>
          );
        }
        case "table":
          return (
            <div key={key} className="preview-md-table-wrap">
              <table className="preview-md-table">
                <thead>
                  <tr>
                    {block.header.map((cell, cellIdx) => (
                      <th
                        key={`${key}-th-${cellIdx}`}
                        style={
                          block.align[cellIdx]
                            ? { textAlign: block.align[cellIdx] ?? undefined }
                            : undefined
                        }
                      >
                        {renderInlines(cell.children, `${key}-th-${cellIdx}`)}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {block.rows.map((row, rowIdx) => (
                    <tr key={`${key}-tr-${rowIdx}`}>
                      {row.map((cell, cellIdx) => (
                        <td
                          key={`${key}-td-${rowIdx}-${cellIdx}`}
                          style={
                            block.align[cellIdx]
                              ? {
                                  textAlign: block.align[cellIdx] ?? undefined,
                                }
                              : undefined
                          }
                        >
                          {renderInlines(
                            cell.children,
                            `${key}-td-${rowIdx}-${cellIdx}`,
                          )}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          );
        case "hr":
          return <hr key={key} className="preview-md-hr" />;
        case "raw_html":
          return (
            <pre key={key} className="preview-md-raw-html-block">
              <code>{block.text}</code>
            </pre>
          );
      }
    });

  if (source === null) {
    return (
      <div className="preview-page-loading" role="status">
        {t("preview.source.loading")}
      </div>
    );
  }

  return (
    <div className="preview-markdown-surface" ref={containerRef}>
      {source.truncated && (
        <div className="preview-source-truncated" role="status">
          <span>
            {t("preview.source.truncated", {
              size: i18n.bytes(source.bytes_read),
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
      <article className="preview-markdown-body">
        {renderBlocks(blocks, "root")}
      </article>
    </div>
  );
}
