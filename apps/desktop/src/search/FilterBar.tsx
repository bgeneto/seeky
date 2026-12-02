// The filter entry (SPEC-0014 §5.8, R37-R41). It renders the in-memory draft
// as native, keyboard-operable controls and removable chips, and dispatches
// intents to the controller; it performs no filtering and formats only through
// the I18n helpers. The list itself is always the engine's.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "../components/Icon.tsx";
import type { MessageKey } from "../i18n/messages.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { formattingLocale } from "../i18n/locale.ts";
import { basename } from "../lib/paths.ts";
import type { Root } from "../types.ts";
import type { SearchController } from "./controller.ts";
import {
  SIZE_UNITS,
  dayStartUtcNs,
  extensionTokens,
  filterChips,
  filterErrorControl,
  filterErrorKey,
  filterLabelKey,
  filterModeKey,
  filterReportText,
  type FilterChip,
  type FilterDraft,
  type FilterError,
  type SizeUnit,
} from "./filters.ts";
import { filterNotices } from "./store.ts";
import { useSearchState } from "./useSearchState.ts";

const SIZE_UNIT_KEYS: Record<SizeUnit, MessageKey> = {
  KB: "common.unit.kilobyte",
  MB: "common.unit.megabyte",
  GB: "common.unit.gigabyte",
};

function errorId(error: FilterError): string {
  return `search-filter-error-${error}`;
}

type FilterBarProps = {
  controller: SearchController;
  /** The roots the folder predicate can scope to, from `get_status`. */
  roots: readonly Root[];
  history?: ReactNode;
};

export function FilterBar({ controller, roots, history }: FilterBarProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const state = useSearchState(controller);
  const draft = state.filterDraft;
  const chips = filterChips(draft);
  const notices = filterNotices(state);
  const [open, setOpen] = useState(false);
  const extensionKey = draft.extensions.join("\u0000");
  const [extensionText, setExtensionText] = useState(
    draft.extensions.join(", "),
  );
  const extensionRef = useRef<HTMLInputElement>(null);
  const modifiedAfterRef = useRef<HTMLInputElement>(null);
  const sizeMinRef = useRef<HTMLInputElement>(null);
  const folderPrefixRef = useRef<HTMLInputElement>(null);

  // A chip removal (or a clear-all) rewrites the draft; mirror it in the field.
  useEffect(() => {
    setExtensionText(draft.extensions.join(", "));
  }, [extensionKey]);

  // A rejected apply opens the panel so the inline message is visible.
  useEffect(() => {
    if (state.filterErrors.length > 0) setOpen(true);
  }, [state.filterErrors.length]);

  // R59/§5.12: focus returns to the control that caused the first finding.
  useEffect(() => {
    if (!open || state.filterErrors.length === 0) return;
    const refs = {
      extension: extensionRef,
      modifiedAfter: modifiedAfterRef,
      sizeMin: sizeMinRef,
      folderPrefix: folderPrefixRef,
    };
    refs[filterErrorControl(state.filterErrors[0])].current?.focus();
  }, [open, state.filterErrors]);

  function update(patch: Partial<FilterDraft>) {
    controller.setFilterDraft({ ...draft, ...patch });
  }

  function commitExtensions() {
    const tokens = extensionTokens(extensionText);
    if (tokens.join("\u0000") !== extensionKey) {
      update({ extensions: tokens });
    }
  }

  function apply() {
    commitExtensions();
    void controller.applyFilters();
  }

  function rootName(rootId: string): string {
    const root = roots.find((candidate) => candidate.id === rootId);
    return root ? basename(root.path) : rootId;
  }

  function dateText(value: string): string {
    const ns = dayStartUtcNs(value);
    return ns === null ? value : i18n.date(ns / 1_000_000_000, "UTC");
  }

  function chipText(chip: FilterChip): string {
    switch (chip.kind) {
      case "extension":
        return chip.extension.toUpperCase();
      case "modified": {
        const after = chip.after === "" ? "" : dateText(chip.after);
        const before = chip.before === "" ? "" : dateText(chip.before);
        if (after !== "" && before !== "") {
          return t("search.filter.chip.dateRange", { after, before });
        }
        return after !== ""
          ? t("search.filter.chip.after", { date: after })
          : t("search.filter.chip.before", { date: before });
      }
      case "folder": {
        const root = rootName(chip.rootId);
        const prefix = chip.prefix
          .trim()
          .replaceAll("\\", "/")
          .replace(/^\/+|\/+$/g, "");
        return prefix === ""
          ? t("search.filter.chip.folderRoot", { root })
          : t("search.filter.chip.folder", { root, prefix });
      }
      case "size": {
        const min = chip.minBytes;
        const max = chip.maxBytes;
        if (min !== null && max !== null) {
          return t("search.filter.chip.sizeRange", {
            min: i18n.bytes(min),
            max: i18n.bytes(max),
          });
        }
        return min !== null
          ? t("search.filter.chip.sizeMin", { size: i18n.bytes(min) })
          : t("search.filter.chip.sizeMax", { size: i18n.bytes(max ?? 0) });
      }
    }
  }

  function describedBy(...errors: FilterError[]): string | undefined {
    const ids = errors
      .filter((error) => state.filterErrors.includes(error))
      .map(errorId);
    return ids.length === 0 ? undefined : ids.join(" ");
  }

  const unavailableKind = notices.filterKind;

  return (
    <div className="filter-bar">
      <div className="filter-bar-head">
        <button
          type="button"
          className="ghost-button filter-toggle"
          aria-expanded={open}
          aria-controls="search-filter-panel"
          onClick={() => setOpen((value) => !value)}
        >
          <Icon name="sliders" />
          {t("search.filter.action.show")}
        </button>
        {history}

        {chips.length > 0 && (
          <div
            className="filter-chips"
            role="list"
            aria-label={t("search.filter.active.label")}
            // One tab stop; Backspace removes the last chip (§4.12, R41).
            tabIndex={0}
            onKeyDown={(event) => {
              if (
                event.key === "Backspace" &&
                event.target === event.currentTarget
              ) {
                event.preventDefault();
                void controller.removeLastFilterChip();
              }
            }}
          >
            {chips.map((chip) => {
              const label = chipText(chip);
              return (
                <span key={chip.id} role="listitem">
                  <button
                    type="button"
                    className="filter-chip"
                    aria-label={t("search.filter.action.remove", { label })}
                    title={t("search.filter.action.remove", { label })}
                    onClick={() => void controller.removeFilterChip(chip)}
                  >
                    <span>{label}</span>
                    <Icon name="x" />
                  </button>
                </span>
              );
            })}
          </div>
        )}

        {chips.length > 0 && (
          <button
            type="button"
            className="filter-clear"
            onClick={() => void controller.clearFilters()}
          >
            {t("search.filter.action.clearAll")}
          </button>
        )}
      </div>

      {unavailableKind !== null && notices.unavailable !== null && (
        <div className="banner notice filter-unavailable" role="status">
          <span>
            {t(notices.unavailable, {
              filter: t(filterLabelKey(unavailableKind)),
            })}
          </span>
          <button
            type="button"
            onClick={() => void controller.removeFilterKind(unavailableKind)}
          >
            {t("search.filter.action.removeUnavailable")}
          </button>
        </div>
      )}

      {notices.report !== null && (
        <div className="filter-report">
          <span role="status">
            {filterReportText(i18n, notices.report)} ·{" "}
            {t(filterModeKey(notices.report.mode))}
          </span>
          {notices.incomplete && (
            <span className="filter-hint">{t("search.filter.incomplete")}</span>
          )}
        </div>
      )}

      {open && (
        <div
          id="search-filter-panel"
          className="filter-panel"
          role="group"
          aria-label={t("search.filter.panel.label")}
          aria-describedby={describedBy("empty")}
        >
          <div className="filter-fields">
            <div className="filter-field">
              <label>
                <span>{t("search.filter.extension.label")}</span>
                <input
                  type="text"
                  ref={extensionRef}
                  value={extensionText}
                  placeholder={t("search.filter.extension.placeholder")}
                  onChange={(event) => setExtensionText(event.target.value)}
                  onBlur={commitExtensions}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      event.preventDefault();
                      apply();
                    }
                  }}
                  aria-label={t("search.filter.extension.label")}
                  aria-invalid={
                    state.filterErrors.includes("extensionGrammar") || undefined
                  }
                  aria-describedby={describedBy("extensionGrammar")}
                  spellCheck={false}
                />
              </label>
            </div>

            <fieldset className="filter-field">
              <legend>{t("search.filter.date.label")}</legend>
              <div className="filter-pair">
                <label>
                  <span>{t("search.filter.date.after")}</span>
                  <input
                    type="date"
                    lang={formattingLocale(i18n.locale)}
                    ref={modifiedAfterRef}
                    value={draft.modifiedAfter}
                    onChange={(event) =>
                      update({ modifiedAfter: event.target.value })
                    }
                    aria-label={t("search.filter.date.afterLabel")}
                    aria-invalid={
                      state.filterErrors.includes("dateOrder") || undefined
                    }
                    aria-describedby={describedBy("dateOrder")}
                  />
                </label>
                <label>
                  <span>{t("search.filter.date.before")}</span>
                  <input
                    type="date"
                    lang={formattingLocale(i18n.locale)}
                    value={draft.modifiedBefore}
                    onChange={(event) =>
                      update({ modifiedBefore: event.target.value })
                    }
                    aria-label={t("search.filter.date.beforeLabel")}
                    aria-invalid={
                      state.filterErrors.includes("dateOrder") || undefined
                    }
                    aria-describedby={describedBy("dateOrder")}
                  />
                </label>
              </div>
            </fieldset>

            <div className="filter-field">
              <label>
                <span>{t("search.filter.folder.label")}</span>
                <select
                  value={draft.folderRootId}
                  onChange={(event) =>
                    update({
                      folderRootId: event.target.value,
                      folderPrefix:
                        event.target.value === "" ? "" : draft.folderPrefix,
                    })
                  }
                  aria-label={t("search.filter.folder.label")}
                >
                  <option value="">{t("search.filter.folder.all")}</option>
                  {roots.map((root) => (
                    <option key={root.id} value={root.id}>
                      {basename(root.path)}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                <span>{t("search.filter.folder.prefix")}</span>
                <input
                  type="text"
                  ref={folderPrefixRef}
                  value={draft.folderPrefix}
                  placeholder={t("search.filter.folder.prefixPlaceholder")}
                  disabled={draft.folderRootId === ""}
                  onChange={(event) =>
                    update({ folderPrefix: event.target.value })
                  }
                  aria-label={t("search.filter.folder.prefix")}
                  aria-invalid={
                    state.filterErrors.includes("folderPrefix") || undefined
                  }
                  aria-describedby={describedBy("folderPrefix")}
                  spellCheck={false}
                />
              </label>
            </div>

            <fieldset className="filter-field">
              <legend>{t("search.filter.size.label")}</legend>
              <div className="filter-pair filter-size">
                <label>
                  <span>{t("search.filter.size.min")}</span>
                  <span className="filter-size-row">
                    <input
                      type="number"
                      ref={sizeMinRef}
                      min="0"
                      step="any"
                      value={draft.minSize.value}
                      onChange={(event) =>
                        update({
                          minSize: {
                            ...draft.minSize,
                            value: event.target.value,
                          },
                        })
                      }
                      aria-label={t("search.filter.size.minLabel")}
                      aria-invalid={
                        state.filterErrors.includes("sizeOrder") || undefined
                      }
                      aria-describedby={describedBy("sizeOrder")}
                    />
                    <select
                      value={draft.minSize.unit}
                      onChange={(event) =>
                        update({
                          minSize: {
                            ...draft.minSize,
                            unit: event.target.value as SizeUnit,
                          },
                        })
                      }
                      aria-label={t("search.filter.size.minUnit")}
                    >
                      {SIZE_UNITS.map((unit) => (
                        <option key={unit} value={unit}>
                          {t(SIZE_UNIT_KEYS[unit])}
                        </option>
                      ))}
                    </select>
                  </span>
                </label>
                <label>
                  <span>{t("search.filter.size.max")}</span>
                  <span className="filter-size-row">
                    <input
                      type="number"
                      min="0"
                      step="any"
                      value={draft.maxSize.value}
                      onChange={(event) =>
                        update({
                          maxSize: {
                            ...draft.maxSize,
                            value: event.target.value,
                          },
                        })
                      }
                      aria-label={t("search.filter.size.maxLabel")}
                      aria-invalid={
                        state.filterErrors.includes("sizeOrder") || undefined
                      }
                      aria-describedby={describedBy("sizeOrder")}
                    />
                    <select
                      value={draft.maxSize.unit}
                      onChange={(event) =>
                        update({
                          maxSize: {
                            ...draft.maxSize,
                            unit: event.target.value as SizeUnit,
                          },
                        })
                      }
                      aria-label={t("search.filter.size.maxUnit")}
                    >
                      {SIZE_UNITS.map((unit) => (
                        <option key={unit} value={unit}>
                          {t(SIZE_UNIT_KEYS[unit])}
                        </option>
                      ))}
                    </select>
                  </span>
                </label>
              </div>
            </fieldset>
          </div>

          {state.filterErrors.length > 0 && (
            <div className="filter-errors">
              {state.filterErrors.map((error) => (
                <p key={error} id={errorId(error)} role="alert">
                  {t(filterErrorKey(error))}
                </p>
              ))}
            </div>
          )}

          <div className="filter-actions">
            <button
              type="button"
              className="primary"
              disabled={state.draft.trim() === ""}
              onClick={apply}
            >
              {t("search.filter.action.apply")}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
