// The Search view's History disclosure (SPEC-0014-R72, R73, R74, R77, R78,
// R158, §5.14). Collapsed at first render and never persisted; renders one
// plain row per entry in the engine's order, with roving keyboard focus, a
// search field for a long list, and a focus-trapped confirmation dialog for
// Clear. Calls no IPC directly and writes nothing to webview storage.
import {
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { Icon } from "../components/Icon.tsx";
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { SearchController } from "./controller.ts";
import {
  HISTORY_SEARCH_MIN_ENTRIES,
  deleteFocusTarget,
  filterHistory,
  indexOfEntry,
  moveHistoryFocus,
  recordedAtSeconds,
  type HistoryKey,
} from "./historyList.ts";
import { DEFAULT_PAGE_SIZE } from "./selection.ts";
import { useSearchState } from "./useSearchState.ts";

const HISTORY_KEYS: Record<string, HistoryKey> = {
  ArrowDown: "down",
  ArrowUp: "up",
  Home: "home",
  End: "end",
  PageDown: "pageDown",
  PageUp: "pageUp",
};

type HistoryDisclosureProps = {
  controller: SearchController;
};

function historyPageSize(list: HTMLDivElement | null): number {
  const first = list?.querySelector<HTMLElement>("[role='option']");
  if (!list || !first) return DEFAULT_PAGE_SIZE;
  const rowHeight = first.getBoundingClientRect().height;
  if (rowHeight <= 0 || list.clientHeight <= 0) return DEFAULT_PAGE_SIZE;
  return Math.max(1, Math.floor(list.clientHeight / rowHeight));
}

export function HistoryDisclosure({ controller }: HistoryDisclosureProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const state = useSearchState(controller);
  const saved = state.historyEntries;
  const [searchText, setSearchText] = useState("");
  // R158: a short list has no search field, and then nothing is filtered.
  const searchable = saved.length > HISTORY_SEARCH_MIN_ENTRIES;
  const entries = searchable ? filterHistory(saved, searchText) : saved;
  const [activeId, setActiveId] = useState<string | null>(null);
  const [clearDialogOpen, setClearDialogOpen] = useState(false);

  const disclosureRef = useRef<HTMLButtonElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const clearButtonRef = useRef<HTMLButtonElement>(null);
  const cancelClearRef = useRef<HTMLButtonElement>(null);
  const confirmClearRef = useRef<HTMLButtonElement>(null);

  const rawIndex = indexOfEntry(entries, activeId);
  const activeIndex = rawIndex >= 0 ? rawIndex : entries.length > 0 ? 0 : -1;

  useEffect(() => {
    if (!state.historyOpen) {
      setClearDialogOpen(false);
    }
  }, [state.historyOpen]);

  // R158: the text goes with its field, so a later entry brings back an empty one.
  useEffect(() => {
    if (!state.historyOpen || !searchable) setSearchText("");
  }, [state.historyOpen, searchable]);

  // The row that Enter runs is in view, also after the list was filtered.
  useEffect(() => {
    if (!state.historyOpen || activeIndex < 0) return;
    document
      .getElementById(`history-row-${activeIndex}`)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [state.historyOpen, activeIndex, searchText]);

  useEffect(() => {
    if (clearDialogOpen) {
      cancelClearRef.current?.focus();
    }
  }, [clearDialogOpen]);

  // Clicking away closes the list, as every platform popover does; the clear
  // dialog is modal and keeps its own dismissal (F19).
  useEffect(() => {
    if (!state.historyOpen) return;
    function onPointerDown(event: PointerEvent) {
      const target = event.target as Node | null;
      if (target === null) return;
      if (wrapRef.current?.contains(target)) return;
      if (document.querySelector('[role="dialog"][aria-modal="true"]')) return;
      controller.closeHistory();
    }
    document.addEventListener("pointerdown", onPointerDown, true);
    return () =>
      document.removeEventListener("pointerdown", onPointerDown, true);
  }, [state.historyOpen, controller]);

  function closeListAndRestoreFocus() {
    controller.closeHistory();
    disclosureRef.current?.focus();
  }

  async function deleteRow(index: number, id: string) {
    const remaining = entries.filter((entry) => entry.id !== id);
    const target = deleteFocusTarget(index, entries.length);
    const ok = await controller.deleteHistoryEntry(id);
    if (!ok) return;
    if (target < 0 || remaining.length === 0) {
      setActiveId(null);
      // R158: the last match is gone, but not the history. The search field
      // stays for another search, or goes and leaves the whole short list.
      const left = saved.length - 1;
      const next =
        left > HISTORY_SEARCH_MIN_ENTRIES
          ? searchRef
          : left > 0
            ? listRef
            : disclosureRef;
      next.current?.focus();
      return;
    }
    const nextEntry = remaining[target] ?? remaining[remaining.length - 1];
    setActiveId(nextEntry?.id ?? null);
    listRef.current?.focus();
  }

  function onPanelKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Escape" && !clearDialogOpen) {
      event.preventDefault();
      event.stopPropagation();
      closeListAndRestoreFocus();
    }
  }

  function onSearchKeyDown(event: ReactKeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing || entries.length === 0) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      listRef.current?.focus();
    } else if (event.key === "Enter") {
      event.preventDefault();
      void controller.activateHistory(entries[activeIndex]);
    }
  }

  function onListKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    const moveKey = HISTORY_KEYS[event.key];
    if (moveKey !== undefined) {
      event.preventDefault();
      const next = moveHistoryFocus(
        activeIndex,
        moveKey,
        entries.length,
        historyPageSize(listRef.current),
      );
      if (next >= 0 && entries[next] !== undefined) {
        setActiveId(entries[next].id);
      }
      return;
    }
    if (event.key === "Enter") {
      const entry = activeIndex >= 0 ? entries[activeIndex] : undefined;
      if (entry !== undefined) {
        event.preventDefault();
        setActiveId(entry.id);
        void controller.activateHistory(entry);
      }
      return;
    }
    if (event.key === "Delete") {
      const entry = activeIndex >= 0 ? entries[activeIndex] : undefined;
      if (entry !== undefined) {
        event.preventDefault();
        void deleteRow(activeIndex, entry.id);
      }
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closeListAndRestoreFocus();
    }
  }

  function onClearDialogKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      setClearDialogOpen(false);
      clearButtonRef.current?.focus();
      return;
    }
    if (event.key === "Tab") {
      const focusables = [
        cancelClearRef.current,
        confirmClearRef.current,
      ].filter((el): el is HTMLButtonElement => el !== null);
      if (focusables.length < 2) return;
      const current = document.activeElement;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (event.shiftKey) {
        if (
          current === first ||
          !focusables.includes(current as HTMLButtonElement)
        ) {
          event.preventDefault();
          last.focus();
        }
      } else if (
        current === last ||
        !focusables.includes(current as HTMLButtonElement)
      ) {
        event.preventDefault();
        first.focus();
      }
    }
  }

  function cancelClear() {
    setClearDialogOpen(false);
    clearButtonRef.current?.focus();
  }

  async function confirmClear() {
    setClearDialogOpen(false);
    const ok = await controller.clearHistory();
    if (ok) {
      setActiveId(null);
      disclosureRef.current?.focus();
    } else {
      clearButtonRef.current?.focus();
    }
  }

  return (
    <div className="history-disclosure" ref={wrapRef}>
      <button
        ref={disclosureRef}
        id="search-history-toggle"
        type="button"
        className="ghost-button history-toggle"
        aria-expanded={state.historyOpen}
        aria-controls="search-history-panel"
        onClick={() => void controller.toggleHistory()}
      >
        <Icon name="history" />
        {t("search.history.label")}
      </button>

      {state.historyOpen && (
        <div
          id="search-history-panel"
          className="history-panel"
          onKeyDown={onPanelKeyDown}
        >
          {state.historyError !== null && (
            <p className="history-error" role="alert">
              {t(state.historyError)}
            </p>
          )}

          {saved.length === 0 ? (
            <p className="history-empty">{t("search.history.empty")}</p>
          ) : (
            <>
              {/* Mounted before it has a text, so that the text is announced. */}
              {searchable && (
                <p
                  className={
                    entries.length === 0
                      ? "history-empty history-no-match"
                      : "sr-only"
                  }
                  role="status"
                >
                  {entries.length === 0 && t("search.history.search.noMatch")}
                </p>
              )}
              <div
                ref={listRef}
                id="search-history-list"
                className={
                  searchable ? "history-list searchable" : "history-list"
                }
                hidden={entries.length === 0}
                role="listbox"
                aria-label={t("search.history.label")}
                aria-describedby="search-history-hint"
                aria-activedescendant={
                  activeIndex >= 0 ? `history-row-${activeIndex}` : undefined
                }
                tabIndex={0}
                onFocus={() => {
                  if (activeId === null && entries.length > 0) {
                    setActiveId(entries[0].id);
                  }
                }}
                onKeyDown={onListKeyDown}
              >
                {entries.map((entry, index) => {
                  const active = index === activeIndex;
                  const when = i18n.dateTime(
                    recordedAtSeconds(entry.recorded_at_ms),
                  );
                  return (
                    <div
                      key={entry.id}
                      id={`history-row-${index}`}
                      role="option"
                      aria-selected={active}
                      aria-label={t("search.history.entryLabel", {
                        query: entry.query,
                        when,
                      })}
                      className={
                        active ? "history-row selected" : "history-row"
                      }
                      onClick={() => {
                        setActiveId(entry.id);
                        void controller.activateHistory(entry);
                      }}
                    >
                      <span className="history-query">{entry.query}</span>
                      <span className="history-time">{when}</span>
                      {/* Pointer-only affordance: the listbox option must not
                          contain a focusable control (F25), so Delete on the
                          selected row is the keyboard path and this button is
                          hidden from the accessibility tree. */}
                      <button
                        type="button"
                        className="history-delete"
                        tabIndex={-1}
                        aria-hidden="true"
                        title={t("search.history.action.delete")}
                        onClick={(event) => {
                          event.stopPropagation();
                          void deleteRow(index, entry.id);
                        }}
                      >
                        <Icon name="x" />
                      </button>
                    </div>
                  );
                })}
              </div>
              <span id="search-history-hint" className="sr-only">
                {t("search.history.keyboardHint")}
              </span>
              <div className="history-actions">
                {searchable && (
                  <span id="search-history-search-hint" className="sr-only">
                    {t("search.history.search.hint")}
                  </span>
                )}
                {searchable && (
                  <label className="history-search">
                    <Icon name="search" />
                    <input
                      ref={searchRef}
                      type="text"
                      value={searchText}
                      placeholder={t("search.history.search.label")}
                      aria-label={t("search.history.search.label")}
                      aria-controls="search-history-list"
                      aria-describedby="search-history-search-hint"
                      autoComplete="off"
                      spellCheck={false}
                      onChange={(event) => {
                        setSearchText(event.target.value);
                        setActiveId(null);
                      }}
                      onKeyDown={onSearchKeyDown}
                    />
                  </label>
                )}
                <button
                  ref={clearButtonRef}
                  type="button"
                  className="history-clear"
                  onClick={() => setClearDialogOpen(true)}
                >
                  {t("search.history.action.clear")}
                </button>
              </div>
            </>
          )}

          {clearDialogOpen && (
            <div className="history-dialog-backdrop">
              <div
                role="dialog"
                aria-modal="true"
                aria-labelledby="history-clear-title"
                className="history-dialog"
                onKeyDown={onClearDialogKeyDown}
              >
                <h3 id="history-clear-title">
                  {t("search.history.clear.title")}
                </h3>
                <p>{t("search.history.clear.body")}</p>
                <div className="history-dialog-actions">
                  <button
                    ref={cancelClearRef}
                    type="button"
                    className="secondary"
                    onClick={cancelClear}
                  >
                    {t("search.history.clear.cancel")}
                  </button>
                  <button
                    ref={confirmClearRef}
                    type="button"
                    className="danger"
                    onClick={() => void confirmClear()}
                  >
                    {t("search.history.clear.confirm")}
                  </button>
                </div>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
