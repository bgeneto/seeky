// The progressive search view (SPEC-0014 §5.6-§5.7, R18-R30). It renders the
// store's view model and dispatches intents; it formats no scores, sorts no
// hit, and calls no IPC (R54's rule, applied early). The stage narrative is
// one polite live region, the list is one tab stop, and the empty, busy, and
// failed states each have one localized message.
import {
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import {
  ContextMenu,
  type ContextMenuEntry,
} from "../components/ContextMenu.tsx";
import { Icon, type IconName } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { I18n, MessageKey } from "../i18n/messages.ts";
import { parentPath } from "../lib/paths.ts";
import type { Root } from "../types.ts";
import {
  buildResultMenuEntries,
  type ResultMenuAction,
} from "./contextMenu.ts";
import type { SearchController } from "./controller.ts";
import { copiesView } from "./copies.ts";
import { stageKey, type ResultRow, type SearchPart } from "./emissions.ts";
import { FilterBar } from "./FilterBar.tsx";
import type { FileIconStore } from "./fileIcons.ts";
import { formatBadge } from "./formatBadge.ts";
import { HistoryDisclosure } from "./HistoryDisclosure.tsx";
import { rowSentenceKey } from "./noText.ts";
import { partialReasonKey } from "./partial.ts";
import { ResultIcon } from "./ResultIcon.tsx";
import { reasonLine } from "./rowReasons.ts";
import { DEFAULT_PAGE_SIZE, type SelectionKey } from "./selection.ts";
import {
  isEmptyResult,
  isListOld,
  isSearching,
  isStopped,
  meaningNotice,
  noticeKeys,
  notSearchedParts,
  noWordNotice,
  offersMore,
  resultRows,
  searchOfResult,
  statusLine,
  textWasNotSearched,
  type SearchRun,
  type SearchState,
} from "./store.ts";
import { useSearchState } from "./useSearchState.ts";

const PAGE_KEYS: Record<string, SelectionKey> = {
  ArrowDown: "down",
  ArrowUp: "up",
  Home: "home",
  End: "end",
  PageDown: "pageDown",
  PageUp: "pageUp",
};

const MENU_LABEL_KEYS: Record<ResultMenuAction, MessageKey> = {
  open: "search.contextMenu.open",
  reveal: "search.contextMenu.reveal",
  copyFile: "search.contextMenu.copyFile",
  copyPath: "search.contextMenu.copyPath",
  copyFileName: "search.contextMenu.copyFileName",
  copySnippet: "search.contextMenu.copySnippet",
};

const MENU_ICONS: Record<ResultMenuAction, IconName> = {
  open: "externalLink",
  reveal: "folder",
  copyFile: "file",
  copyPath: "copy",
  copyFileName: "clipboard",
  copySnippet: "fileText",
};

const PART_KEYS: Record<SearchPart, MessageKey> = {
  text: "search.notSearched.text",
  names: "search.notSearched.names",
  meaning: "search.notSearched.meaning",
};

type SearchViewProps = {
  controller: SearchController;
  /**
   * Enter on the selected row, or a click, opens its preview. The whole row
   * travels so the preview renders the snippet aligned to that hit (R50).
   */
  onOpenPreview: (row: ResultRow) => void;
  /** Dispatches an action chosen from a result row's context menu. */
  onResultAction?: (action: ResultMenuAction, row: ResultRow) => void;
  /** The roots the folder filter can scope to. */
  roots: readonly Root[];
  idle?: ReactNode;
  /** Trailing control rendered on the right side of the filter bar. */
  toolbarEnd?: ReactNode;
  /** OS file-type icons (R90); without it every row keeps the glyph. */
  icons?: FileIconStore;
};

function pageSizeOf(list: HTMLDivElement | null): number {
  const first = list?.querySelector<HTMLElement>("[role='option']");
  if (!list || !first) return DEFAULT_PAGE_SIZE;
  const row = first.getBoundingClientRect().height;
  if (row <= 0) return DEFAULT_PAGE_SIZE;
  return Math.max(1, Math.floor(list.clientHeight / row));
}

function statusText(i18n: I18n, state: SearchState) {
  const line = statusLine(state);
  if (line === null) return null;
  switch (line.key) {
    case "search.status.refining":
      return i18n.t(line.key, {
        count: line.count,
        stage: i18n.t(stageKey(line.stage)),
      });
    case "search.results.count":
      return i18n.t(line.key, {
        count: line.count,
        elapsedMs: i18n.number(line.elapsedMs, { useGrouping: false }),
      });
    default:
      return i18n.t(line.key);
  }
}

function meaningText(i18n: I18n, state: SearchState): string | null {
  const key = meaningNotice(state);
  return key === null ? null : i18n.t(key);
}

function noWordText(i18n: I18n, state: SearchState): string | null {
  const key = noWordNotice(state);
  return key === null ? null : i18n.t(key);
}

function notSearchedText(i18n: I18n, state: SearchState): string | null {
  const parts = notSearchedParts(state);
  if (parts.length === 0) return null;
  return i18n.t("search.notSearched.notice", {
    parts: i18n.list(parts.map((part) => i18n.t(PART_KEYS[part]))),
  });
}

export function SearchView({
  controller,
  onOpenPreview,
  onResultAction,
  roots,
  idle,
  toolbarEnd,
  icons,
}: SearchViewProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const state = useSearchState(controller);
  const rows = resultRows(state);
  const searching = isSearching(state);
  const old = isListOld(state);
  const empty = isEmptyResult(state);
  const notices = noticeKeys(state);
  const selectedIndex = rows.findIndex(
    (row) => row.key === state.selection.selected,
  );

  const listRef = useRef<HTMLDivElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const [contextMenu, setContextMenu] = useState<{
    row: ResultRow;
    x: number;
    y: number;
    /** The search that made the row when the menu opened (R147). */
    search: SearchRun | null;
  } | null>(null);

  useEffect(() => {
    if (selectedIndex >= 0 && document.activeElement === listRef.current) {
      document
        .getElementById(`search-row-${selectedIndex}`)
        ?.scrollIntoView?.({ block: "nearest" });
    }
  }, [selectedIndex]);

  // R58: one polite live region, announced once per stage settle and once for
  // the final count. The visible line may update with every emission, but the
  // announcement does not, so a screen reader is not flooded.
  const [announcement, setAnnouncement] = useState<string | null>(null);
  const lastAnnounced = useRef<string | null>(null);

  useEffect(() => {
    if (state.status === "starting") {
      lastAnnounced.current = null;
      setAnnouncement(null);
      return;
    }
    const stage = state.stage;
    // Nothing describes an old list (R143).
    if (stage === null || isListOld(state)) return;
    // "Show more" ends at the same stage with another count.
    const more = state.shown?.more === true ? ":more" : "";
    const key = `${stage.stage}:${stage.is_final ? "final" : "live"}${more}`;
    if (lastAnnounced.current === key) return;
    lastAnnounced.current = key;
    setAnnouncement(
      [
        statusText(i18n, state),
        notSearchedText(i18n, state),
        meaningText(i18n, state),
        noWordText(i18n, state),
      ]
        .filter((text) => text !== null)
        .join(". "),
    );
  }, [i18n, state]);

  // R59/§5.12: a failed session focuses its one next action, the retry button.
  useEffect(() => {
    if (notices.error !== null && notices.retry !== null) {
      retryRef.current?.focus();
    }
  }, [notices.error, notices.retry]);

  function move(key: SelectionKey) {
    if (key === "pageUp" || key === "pageDown") {
      controller.setPageSize(pageSizeOf(listRef.current));
    }
    controller.move(key);
  }

  function onListKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    // The list is one tab stop with roving focus (R28): the container keeps
    // DOM focus and `aria-activedescendant` names the selected option.
    const key = PAGE_KEYS[event.key];
    if (key !== undefined) {
      event.preventDefault();
      move(key);
      return;
    }
    if (event.key === "Enter") {
      const row = controller.selectedRow();
      if (row !== null) {
        event.preventDefault();
        controller.select(row.key);
        controller.recordAction(controller.getState().shown);
        onOpenPreview(row);
      }
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      const historyWasOpen = controller.getState().historyOpen;
      void controller.escape();
      if (historyWasOpen) {
        document.getElementById("search-history-toggle")?.focus();
      }
    }
  }

  function open(rowKey: string, row: ResultRow) {
    setContextMenu(null);
    listRef.current?.focus();
    controller.select(rowKey);
    controller.recordAction(controller.getState().shown);
    onOpenPreview(row);
  }

  function openContextMenu(
    event: ReactMouseEvent<HTMLDivElement>,
    row: ResultRow,
  ) {
    event.preventDefault();
    event.stopPropagation();
    controller.select(row.key);
    if (onResultAction !== undefined) {
      const { shown: search } = controller.getState();
      setContextMenu({ row, x: event.clientX, y: event.clientY, search });
    }
  }

  const line = statusText(i18n, state);
  const notSearched = notSearchedText(i18n, state);
  const meaning = meaningText(i18n, state);
  const noWord = noWordText(i18n, state);
  const textUnavailable = textWasNotSearched(state);
  const hasQuery = state.draft.trim() !== "";
  const openMenu = hasQuery && rows.length > 0 ? contextMenu : null;
  // The menu acts on its row as the list now shows it (R136).
  const activeContextMenu =
    openMenu === null
      ? null
      : {
          ...openMenu,
          row: rows.find((row) => row.key === openMenu.row.key) ?? openMenu.row,
          search: searchOfResult(state, openMenu.row.key, openMenu.search),
        };
  const menuEntries: readonly ContextMenuEntry<ResultMenuAction>[] =
    activeContextMenu === null
      ? []
      : buildResultMenuEntries(activeContextMenu.row).map((entry) =>
          entry.kind === "separator"
            ? entry
            : {
                kind: "item",
                id: entry.action,
                label: t(MENU_LABEL_KEYS[entry.action]),
                icon: MENU_ICONS[entry.action],
              },
        );

  return (
    <div className="search-view">
      <FilterBar
        controller={controller}
        roots={roots}
        history={<HistoryDisclosure controller={controller} />}
        trailing={toolbarEnd}
      />
      {!hasQuery && idle}

      {notices.busy !== null && (
        <div className="banner notice" role="status">
          <span>{t(notices.busy)}</span>
          {/* R59/§5.12: the visible next action for a busy engine. */}
          <button
            type="button"
            onClick={() => void controller.searchAgain("retry")}
          >
            {t("search.action.retry")}
          </button>
          <button type="button" onClick={() => controller.dismissBusy()}>
            {t("common.action.dismiss")}
          </button>
        </div>
      )}
      {notices.error !== null && (
        <div className="banner error" role="alert">
          <span>{t(notices.error)}</span>
          {notices.retry !== null && (
            <button
              ref={retryRef}
              type="button"
              onClick={() => void controller.retry()}
            >
              {t(notices.retry)}
            </button>
          )}
        </div>
      )}

      {/* R58: the live region announces a stage change and the final count,
          never every intermediate emission of the same stage. */}
      <span className="sr-only" role="status" aria-live="polite">
        {old ? null : announcement}
      </span>

      {hasQuery && (
        <div className="results-head">
          <h2>{t("search.results.label")}</h2>
          <div className="result-meta">
            <span>{line}</span>
            {notSearched !== null && (
              <span className="result-notice">{notSearched}</span>
            )}
            {meaning !== null && (
              <span className="result-notice">{meaning}</span>
            )}
            {searching && <span className="spinner" aria-hidden="true" />}
            {searching && (
              <button
                type="button"
                className="link-button"
                onClick={() => void controller.cancel()}
              >
                {t("search.action.stop")}
              </button>
            )}
          </div>
        </div>
      )}

      {hasQuery && noWord !== null && (
        <p className="result-no-word">{noWord}</p>
      )}

      {searching && rows.length === 0 && (
        <div className="empty-state" aria-busy="true">
          <span className="spinner" />
          <p>{t("search.status.searching")}</p>
        </div>
      )}

      {empty && (
        <div className="empty-state">
          <Icon name="search" />
          <h3>
            {t(
              textUnavailable
                ? "search.empty.textUnavailable.title"
                : "search.empty.title",
            )}
          </h3>
          <p>
            {t(
              textUnavailable
                ? "search.empty.textUnavailable.body"
                : "search.empty.body",
            )}
          </p>
        </div>
      )}

      {/* A cancelled session is a terminal state with a next action, never a
          blank pane (F2 of the 2026-12-03 critique). */}
      {isStopped(state) && (
        <div className="empty-state">
          <Icon name="search" />
          <h3>{t("search.stopped.title")}</h3>
          <p>{t("search.stopped.body")}</p>
          <button
            type="button"
            className="secondary"
            onClick={() => void controller.searchAgain("retry")}
          >
            {t("search.action.retry")}
          </button>
        </div>
      )}

      {hasQuery && rows.length > 0 && (
        <div
          ref={listRef}
          id="search-results"
          className={old ? "result-list old" : "result-list"}
          role="listbox"
          aria-label={t("search.results.label")}
          aria-busy={old || searching}
          aria-activedescendant={
            selectedIndex >= 0 ? `search-row-${selectedIndex}` : undefined
          }
          tabIndex={0}
          onKeyDown={onListKeyDown}
          onCopy={() => controller.recordAction(controller.getState().shown)}
        >
          {rows.map((row, index) => {
            const hit = row.hit;
            const selected = row.key === state.selection.selected;
            const badge = formatBadge(hit.ext);
            const partialDetail =
              hit.partial === true || hit.partial_reason !== undefined
                ? t("search.result.partial.detail", {
                    reason: t(partialReasonKey(hit.partial_reason)),
                  })
                : null;
            const copies = copiesView(hit.copies);
            const why = reasonLine(i18n, row.reasons);
            const whyId = why === null ? undefined : `search-row-${index}-why`;
            const sentence = rowSentenceKey(hit, row.reasons?.noneInText);
            return (
              // The key is the row's, so a reorder moves the node
              // instead of remounting it (R20, R29).
              <div
                key={row.key}
                id={`search-row-${index}`}
                role="option"
                aria-selected={selected}
                aria-describedby={whyId}
                className={selected ? "result selected" : "result"}
                onClick={() => open(row.key, row)}
                onContextMenu={(event) => openContextMenu(event, row)}
              >
                <ResultIcon extension={hit.ext} icons={icons} />
                <div className="result-body">
                  <div className="result-title-row">
                    <span className="result-title" title={hit.title}>
                      {hit.title}
                    </span>
                    {badge !== null && (
                      <span className={`format-badge tone-${badge.tone}`}>
                        {badge.label}
                      </span>
                    )}
                    {partialDetail !== null && (
                      <span
                        className="format-badge tone-warning"
                        title={partialDetail}
                        aria-label={partialDetail}
                      >
                        {t("search.result.partial")}
                      </span>
                    )}
                  </div>
                  <div className="result-detail">
                    {hit.page
                      ? t("search.result.page", {
                          page: i18n.number(hit.page, { useGrouping: false }),
                        })
                      : null}
                    <span className="result-path" title={hit.path}>
                      {parentPath(hit.path)}
                    </span>
                    {copies !== null && (
                      <span className="result-copies">
                        {t("search.result.copies", { count: copies.count })}
                      </span>
                    )}
                  </div>
                  {/* The engine's snippet is plain text: no markup, no
                      client-side re-slicing (WP-7.7 adds segments). */}
                  <p className="result-snippet">
                    {sentence === null ? hit.snippet : t(sentence)}
                  </p>
                  {why !== null && (
                    <p id={whyId} className="result-why">
                      {why}
                    </p>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
      {offersMore(state) && (
        <button
          type="button"
          className="secondary show-more"
          onClick={() => {
            listRef.current?.focus();
            void controller.showMore();
          }}
        >
          {t("search.results.action.showMore")}
        </button>
      )}
      {activeContextMenu !== null && onResultAction !== undefined && (
        <ContextMenu
          x={activeContextMenu.x}
          y={activeContextMenu.y}
          ariaLabel={t("search.contextMenu.label")}
          entries={menuEntries}
          onSelect={(action) => {
            controller.recordAction(activeContextMenu.search);
            onResultAction(action, activeContextMenu.row);
          }}
          onClose={() => setContextMenu(null)}
        />
      )}
    </div>
  );
}
