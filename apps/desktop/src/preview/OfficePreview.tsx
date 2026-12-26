// Pure-React structured Office/ODF preview (SPEC-0014-R123, ADR-0089).
//
// Renders the bounded `PreviewOffice` payload of `get_preview_office` as
// React elements only — never injected markup, never an iframe, never a
// script, and never a remote or file image (raster `data:` URLs only).
// Highlights folded query terms and scrolls the first `<mark>`, else the
// matched row or slide, into view on load.
import {
  Fragment,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type {
  Mark,
  OfficeDocBlock,
  OfficeSheet,
  OfficeSlide,
  OfficeTextRun,
  PreviewOffice,
} from "../api/types.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { OfficePreviewMode } from "./adapters.ts";
import { createMarker } from "./markdown.ts";
import { marksKey } from "./pages.ts";
import {
  groupOfficeDocBlocks,
  groupOfficeSlideItems,
  initialSheetIndex,
  officeHeadingLevel,
  officeImageSource,
  officeThumbnailSource,
  sheetRowSummary,
  type OfficeListNode,
} from "./office.ts";

export type FetchPreviewOffice = (
  id: string,
  sheetHint: number | null,
  rowHint: number | null,
  slideHint: number | null,
) => Promise<PreviewOffice | null>;

export type OfficePreviewProps = {
  docId: string;
  title: string;
  mode: OfficePreviewMode;
  /** 1-based sheet from the hit's `sheet_cell` locator, if any. */
  sheetHint: number | null;
  /** 1-based row (row 1 = header) from the hit's `sheet_cell` locator, if any. */
  rowHint: number | null;
  /** 1-based slide from the hit's `slide` locator, if any. */
  slideHint: number | null;
  fetchOffice: FetchPreviewOffice;
  /** The words to mark, from the update of the results (R123). */
  marks: readonly Mark[];
  onSwitchToText: () => void;
  onFailed: () => void;
};

type LoadState =
  | { status: "loading"; key: string }
  | { status: "ready"; key: string; preview: PreviewOffice };

export function OfficePreview({
  docId,
  title,
  mode,
  sheetHint,
  rowHint,
  slideHint,
  fetchOffice,
  marks,
  onSwitchToText,
  onFailed,
}: OfficePreviewProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const idBase = useId();

  const requestKey = `${docId}|${sheetHint ?? ""}|${rowHint ?? ""}|${slideHint ?? ""}`;
  const [state, setState] = useState<LoadState>({
    status: "loading",
    key: requestKey,
  });
  const [sheetChoice, setSheetChoice] = useState<{
    key: string;
    index: number;
  } | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    let active = true;
    setState({ status: "loading", key: requestKey });
    void fetchOffice(docId, sheetHint, rowHint, slideHint)
      .then((preview) => {
        if (!active) return;
        if (preview === null || preview.kind !== mode) {
          onFailed();
          return;
        }
        setState({ status: "ready", key: requestKey, preview });
      })
      .catch(() => {
        if (!active) return;
        onFailed();
      });
    return () => {
      active = false;
    };
  }, [
    requestKey,
    docId,
    mode,
    sheetHint,
    rowHint,
    slideHint,
    fetchOffice,
    onFailed,
  ]);

  const split = useMemo(() => createMarker(marks), [marks]);
  // A new update with the same words must not scroll again.
  const wanted = marksKey(marks);

  useEffect(() => {
    if (state.status !== "ready") return;
    const container = containerRef.current;
    if (container === null) return;
    // The locator's row or slide wins; a mark in a sheet tab never steals
    // the scroll from the grid.
    const firstContentMark = Array.from(
      container.querySelectorAll("mark.snippet-hit"),
    ).find((mark) => mark.closest(".preview-office-tabs") === null);
    const target =
      container.querySelector(".preview-office-row-matched mark.snippet-hit") ??
      container.querySelector(
        ".preview-office-slide-active mark.snippet-hit",
      ) ??
      container.querySelector(".preview-office-row-matched") ??
      container.querySelector(".preview-office-slide-active") ??
      firstContentMark ??
      null;
    if (target !== null && typeof target.scrollIntoView === "function") {
      target.scrollIntoView({ block: "center" });
    }
  }, [state, wanted]);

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

  const hasHighlight = (text: string): boolean =>
    split(text).some((segment) => segment.highlighted);

  const renderRuns = (
    runs: readonly OfficeTextRun[],
    keyPrefix: string,
  ): ReactNode[] =>
    runs.map((run, index) => {
      const key = `${keyPrefix}-r-${index}`;
      let node: ReactNode = renderText(run.text, key);
      if (run.code) {
        node = <code className="preview-office-code">{node}</code>;
      }
      if (run.italic) node = <em>{node}</em>;
      if (run.bold) node = <strong>{node}</strong>;
      return <Fragment key={key}>{node}</Fragment>;
    });

  const renderList = (list: OfficeListNode, key: string): ReactNode => {
    const items = list.items.map((entry, index) => {
      const itemKey = `${key}-li-${index}`;
      return (
        <li key={itemKey}>
          {renderRuns(entry.runs, itemKey)}
          {entry.children.map((child, childIdx) =>
            renderList(child, `${itemKey}-c-${childIdx}`),
          )}
        </li>
      );
    });
    return list.ordered ? (
      <ol key={key} className="preview-office-list">
        {items}
      </ol>
    ) : (
      <ul key={key} className="preview-office-list">
        {items}
      </ul>
    );
  };

  const renderTable = (
    rows: readonly (readonly string[])[],
    key: string,
    truncatedRows: boolean,
  ): ReactNode => (
    <div key={key} className="preview-office-table-wrap">
      <table className="preview-office-table">
        <tbody>
          {rows.map((row, rowIdx) => (
            <tr key={`${key}-tr-${rowIdx}`}>
              {row.map((cell, cellIdx) => (
                <td key={`${key}-td-${rowIdx}-${cellIdx}`}>
                  {renderText(cell, `${key}-td-${rowIdx}-${cellIdx}`)}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      {truncatedRows && (
        <div className="preview-office-note">
          {t("preview.office.moreRows")}
        </div>
      )}
    </div>
  );

  const renderDocBlock = (
    block: Exclude<OfficeDocBlock, { kind: "list_item" }>,
    key: string,
  ): ReactNode => {
    switch (block.kind) {
      case "heading": {
        const children = renderText(block.text, key);
        switch (officeHeadingLevel(block.level)) {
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
        return null;
      }
      case "paragraph":
        return <p key={key}>{renderRuns(block.runs, key)}</p>;
      case "table":
        return renderTable(block.rows, key, block.truncated_rows);
      case "image": {
        const src = officeImageSource(block.mime, block.data_base64);
        if (src === null) return null;
        const alt =
          block.alt !== null && block.alt.trim().length > 0
            ? block.alt
            : t("preview.office.imageAlt");
        return (
          <figure key={key} className="preview-office-figure">
            <img src={src} alt={alt} />
          </figure>
        );
      }
    }
  };

  const renderDocument = (blocks: readonly OfficeDocBlock[]): ReactNode => {
    const groups = groupOfficeDocBlocks(blocks);
    if (groups.length === 0) {
      return (
        <p className="preview-office-empty">{t("preview.office.empty")}</p>
      );
    }
    return groups.map((group, index) => {
      const key = `doc-${index}`;
      return group.kind === "list"
        ? renderList(group.list, key)
        : renderDocBlock(group.block, key);
    });
  };

  const renderSheetGrid = (
    sheet: OfficeSheet,
    matchedRow: number | null,
    panelId: string,
    tabId: string,
  ): ReactNode => {
    if (sheet.headers.length === 0 && sheet.rows.length === 0) {
      return (
        <div
          className="preview-office-grid-wrap"
          role="tabpanel"
          id={panelId}
          aria-labelledby={tabId}
        >
          <p className="preview-office-empty">
            {t("preview.office.emptySheet")}
          </p>
        </div>
      );
    }
    const summary = sheetRowSummary(sheet);
    return (
      <>
        <div
          className="preview-office-grid-wrap"
          role="tabpanel"
          id={panelId}
          aria-labelledby={tabId}
        >
          <table className="preview-office-grid">
            <thead>
              <tr>
                <th scope="col" className="preview-office-rownum">
                  <span className="sr-only">
                    {t("preview.office.rowNumber")}
                  </span>
                </th>
                {sheet.headers.map((header, colIdx) => (
                  <th key={`th-${colIdx}`} scope="col">
                    {renderText(header, `th-${colIdx}`)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {sheet.rows.map((row) => {
                const matched = matchedRow === row.row_number;
                return (
                  <tr
                    key={`row-${row.row_number}`}
                    className={
                      matched ? "preview-office-row-matched" : undefined
                    }
                    aria-current={matched ? "true" : undefined}
                  >
                    <th scope="row" className="preview-office-rownum">
                      {row.row_number}
                    </th>
                    {row.cells.map((cell, colIdx) => (
                      <td key={`td-${row.row_number}-${colIdx}`}>
                        {renderText(cell, `td-${row.row_number}-${colIdx}`)}
                      </td>
                    ))}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        {(sheet.truncated_rows || sheet.truncated_cols) && (
          <div className="preview-office-note">
            {sheet.truncated_rows && (
              <span>{t("preview.office.rowsShown", summary)}</span>
            )}
            {sheet.truncated_cols && (
              <span>{t("preview.office.colsTruncated")}</span>
            )}
          </div>
        )}
      </>
    );
  };

  const renderSpreadsheet = (
    preview: Extract<PreviewOffice, { kind: "spreadsheet" }>,
    key: string,
  ): ReactNode => {
    const hinted = initialSheetIndex(
      preview.active_sheet,
      preview.sheets.length,
    );
    const selected =
      sheetChoice !== null && sheetChoice.key === key
        ? initialSheetIndex(sheetChoice.index, preview.sheets.length)
        : hinted;
    const sheet = preview.sheets[selected];
    const panelId = `${idBase}-sheet-panel`;
    const tabId = (index: number) => `${idBase}-sheet-tab-${index}`;
    const matchedRow =
      selected === hinted && sheetHint !== null && rowHint !== null
        ? rowHint
        : null;
    return (
      <div className="preview-office-spreadsheet">
        <div
          className="preview-office-tabs"
          role="tablist"
          aria-label={t("preview.office.sheets")}
        >
          {preview.sheets.map((candidate, index) => (
            <button
              key={tabId(index)}
              id={tabId(index)}
              type="button"
              role="tab"
              aria-selected={index === selected}
              aria-controls={panelId}
              tabIndex={index === selected ? 0 : -1}
              className={`preview-office-tab${index === selected ? " active" : ""}`}
              onClick={() => setSheetChoice({ key, index })}
              onKeyDown={(event) => {
                const last = preview.sheets.length - 1;
                let next: number | null = null;
                if (event.key === "ArrowRight") {
                  next = index >= last ? 0 : index + 1;
                } else if (event.key === "ArrowLeft") {
                  next = index <= 0 ? last : index - 1;
                } else if (event.key === "Home") {
                  next = 0;
                } else if (event.key === "End") {
                  next = last;
                }
                if (next === null) return;
                event.preventDefault();
                setSheetChoice({ key, index: next });
                const target = document.getElementById(tabId(next));
                target?.focus();
              }}
            >
              {renderText(candidate.name, `tab-${index}`)}
            </button>
          ))}
        </div>
        {sheet !== undefined &&
          renderSheetGrid(sheet, matchedRow, panelId, tabId(selected))}
      </div>
    );
  };

  const renderSlide = (slide: OfficeSlide, activeSlide: number): ReactNode => {
    const key = `slide-${slide.number}`;
    const active = slideHint !== null && slide.number === activeSlide;
    const label = t("preview.office.slide", { number: slide.number });
    return (
      <section
        key={key}
        className={`preview-office-slide${active ? " preview-office-slide-active" : ""}`}
        aria-label={label}
        aria-current={active ? "true" : undefined}
      >
        <div className="preview-office-slide-number" aria-hidden="true">
          {label}
        </div>
        {slide.title !== null && slide.title.length > 0 && (
          <h4 className="preview-office-slide-title">
            {renderText(slide.title, `${key}-title`)}
          </h4>
        )}
        {groupOfficeSlideItems(slide.items).map((group, index) => {
          const itemKey = `${key}-i-${index}`;
          switch (group.kind) {
            case "paragraph":
              return <p key={itemKey}>{renderText(group.text, itemKey)}</p>;
            case "bullets":
              return (
                <ul key={itemKey} className="preview-office-list">
                  {group.bullets.map((bullet, bulletIdx) => (
                    <li
                      key={`${itemKey}-b-${bulletIdx}`}
                      style={
                        bullet.depth > 0
                          ? { marginInlineStart: `${bullet.depth * 16}px` }
                          : undefined
                      }
                    >
                      {renderText(bullet.text, `${itemKey}-b-${bulletIdx}`)}
                    </li>
                  ))}
                </ul>
              );
            case "table":
              return renderTable(group.rows, itemKey, false);
          }
          return null;
        })}
        {slide.notes !== null && slide.notes.length > 0 && (
          <details
            className="preview-office-notes"
            open={hasHighlight(slide.notes)}
          >
            <summary>{t("preview.office.notes")}</summary>
            <p>{renderText(slide.notes, `${key}-notes`)}</p>
          </details>
        )}
      </section>
    );
  };

  const renderPresentation = (
    preview: Extract<PreviewOffice, { kind: "presentation" }>,
  ): ReactNode => {
    const thumbnail = officeThumbnailSource(preview.thumbnail_data_url);
    return (
      <div className="preview-office-deck">
        {thumbnail !== null && (
          <figure className="preview-office-thumbnail">
            <img
              src={thumbnail}
              alt={t("preview.office.thumbnailAlt", { title })}
            />
          </figure>
        )}
        {preview.slides.map((slide) =>
          renderSlide(slide, preview.active_slide),
        )}
      </div>
    );
  };

  if (state.status === "loading" || state.key !== requestKey) {
    return (
      <div className="preview-page-loading" role="status">
        {t("preview.source.loading")}
      </div>
    );
  }

  const { preview } = state;
  return (
    <div className="preview-office-surface" ref={containerRef}>
      {preview.truncated && (
        <div className="preview-source-truncated" role="status">
          <span>{t("preview.office.truncated")}</span>
          <button
            type="button"
            className="preview-source-switch-btn"
            onClick={onSwitchToText}
          >
            {t("preview.source.switchToText")}
          </button>
        </div>
      )}
      <article
        className={`preview-office-body preview-office-${preview.kind}`}
        aria-label={title}
      >
        {preview.kind === "document"
          ? renderDocument(preview.blocks)
          : preview.kind === "spreadsheet"
            ? renderSpreadsheet(preview, state.key)
            : renderPresentation(preview)}
      </article>
    </div>
  );
}
