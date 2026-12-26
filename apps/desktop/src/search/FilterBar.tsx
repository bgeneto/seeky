// The filter entry (SPEC-0014 §5.8, R37-R41). It renders the in-memory draft
// as native, keyboard-operable controls and removable chips, and dispatches
// intents to the controller; it performs no filtering and formats only through
// the I18n helpers. The list itself is always the engine's.
import {
  useEffect,
  useState,
  type ChangeEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { Icon } from "../components/Icon.tsx";
import type { TypedFilter } from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import { formattingLocale } from "../i18n/locale.ts";
import { basename } from "../lib/paths.ts";
import type { Root } from "../types.ts";
import type { SearchController } from "./controller.ts";
import {
  SIZE_UNITS,
  extensionTokens,
  filterChips,
  filterErrorKey,
  filterLabelKey,
  localDayStartNs,
  localDays,
  toMetadataFilter,
  type FilterChip,
  type FilterDraft,
  type FilterError,
  type SizeUnit,
} from "./filters.ts";
import { filterNotices } from "./store.ts";
import { shownTypedFilters } from "./typedFilters.ts";
import { useSearchState } from "./useSearchState.ts";

const SIZE_UNIT_KEYS: Record<SizeUnit, MessageKey> = {
  KB: "common.unit.kilobyte",
  MB: "common.unit.megabyte",
  GB: "common.unit.gigabyte",
};

function errorId(error: FilterError): string {
  return `search-filter-error-${error}`;
}

/**
 * A field that is typed into: it applies on Enter or when the focus leaves it
 * (R142). `held` is what the draft holds; the field shows it when it changes.
 */
function useTypedField(held: string, apply: (text: string) => void) {
  const [text, setText] = useState(held);
  useEffect(() => setText(held), [held]);
  const commit = () => {
    if (text !== held) apply(text);
  };
  return {
    value: text,
    onChange: (event: ChangeEvent<HTMLInputElement>) =>
      setText(event.target.value),
    onBlur: commit,
    onKeyDown: (event: KeyboardEvent<HTMLInputElement>) => {
      if (event.key !== "Enter") return;
      event.preventDefault();
      commit();
    },
  };
}

type FilterBarProps = {
  controller: SearchController;
  /** The roots the folder predicate can scope to, from `get_status`. */
  roots: readonly Root[];
  history?: ReactNode;
  trailing?: ReactNode;
};

export function FilterBar({
  controller,
  roots,
  history,
  trailing,
}: FilterBarProps) {
  const { i18n } = useI18n();
  const { t } = i18n;
  const state = useSearchState(controller);
  const draft = state.filterDraft;
  const chips = filterChips(draft);
  const notices = filterNotices(state);
  const [open, setOpen] = useState(false);
  const { errors } = toMetadataFilter(draft);

  function update(patch: Partial<FilterDraft>) {
    void controller.setFilterDraft({ ...draft, ...patch });
  }

  const extensionField = useTypedField(draft.extensions.join(", "), (text) =>
    update({ extensions: extensionTokens(text) }),
  );
  const prefixField = useTypedField(draft.folderPrefix, (text) =>
    update({ folderPrefix: text }),
  );
  const minSizeField = useTypedField(draft.minSize.value, (value) =>
    update({ minSize: { ...draft.minSize, value } }),
  );
  const maxSizeField = useTypedField(draft.maxSize.value, (value) =>
    update({ maxSize: { ...draft.maxSize, value } }),
  );

  function rootName(rootId: string): string {
    const root = roots.find((candidate) => candidate.id === rootId);
    return root ? basename(root.path) : rootId;
  }

  function dateText(value: string): string {
    const ns = localDayStartNs(value);
    return ns === null ? value : i18n.date(ns / 1_000_000_000);
  }

  /** The words for a range of days, "" for an open side. */
  function rangeText(after: string, before: string): string {
    if (after !== "" && before !== "") {
      return t("search.filter.chip.dateRange", {
        after: dateText(after),
        before: dateText(before),
      });
    }
    return after !== ""
      ? t("search.filter.chip.after", { date: dateText(after) })
      : t("search.filter.chip.before", { date: dateText(before) });
  }

  function typedText(filter: TypedFilter): string {
    const { value } = filter;
    switch (filter.kind) {
      case "extension":
        return t("search.filter.typed.extension", { value });
      case "folder":
        return t("search.filter.typed.folder", { value });
      case "modified": {
        const { after, before } = localDays(filter.after_ns, filter.before_ns);
        const range =
          after === before ? dateText(after) : rangeText(after, before);
        return t("search.filter.typed.date", { value, range });
      }
    }
  }

  function chipText(chip: FilterChip): string {
    switch (chip.kind) {
      case "extension":
        return chip.extension.toUpperCase();
      case "modified":
        return rangeText(chip.after, chip.before);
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

  /** Marks a field of an invalid value and links its message (R41). */
  function invalid(error: FilterError) {
    return errors.includes(error)
      ? { "aria-invalid": true, "aria-describedby": errorId(error) }
      : {};
  }

  /** The message of an invalid value, shown at its field (R142). */
  function message(error: FilterError) {
    return errors.includes(error) ? (
      <p id={errorId(error)} className="filter-error" role="alert">
        {t(filterErrorKey(error))}
      </p>
    ) : null;
  }

  // The chips of the bar, then those of the typed words.
  const active = [
    ...chips.map((chip) => ({
      id: chip.id,
      label: chipText(chip),
      remove: () => controller.removeFilterChip(chip),
    })),
    ...shownTypedFilters(state).map((filter) => ({
      id: `typed-${filter.start_utf8}`,
      label: typedText(filter),
      remove: () => controller.removeTypedFilter(filter),
    })),
  ];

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

        {active.length > 0 && (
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
            {active.map(({ id, label, remove }) => (
              <span key={id} role="listitem">
                <button
                  type="button"
                  className="filter-chip"
                  aria-label={t("search.filter.action.remove", { label })}
                  title={t("search.filter.action.remove", { label })}
                  onClick={() => void remove()}
                >
                  <span>{label}</span>
                  <Icon name="x" />
                </button>
              </span>
            ))}
          </div>
        )}

        {active.length > 0 && (
          <button
            type="button"
            className="filter-clear"
            onClick={() => void controller.clearFilters()}
          >
            {t("search.filter.action.clearAll")}
          </button>
        )}
        {trailing}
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

      {open && (
        <div
          id="search-filter-panel"
          className="filter-panel"
          role="group"
          aria-label={t("search.filter.panel.label")}
        >
          <div className="filter-fields">
            <div className="filter-field">
              <label>
                <span>{t("search.filter.extension.label")}</span>
                <input
                  type="text"
                  {...extensionField}
                  placeholder={t("search.filter.extension.placeholder")}
                  aria-label={t("search.filter.extension.label")}
                  {...invalid("extensionGrammar")}
                  spellCheck={false}
                />
              </label>
              {message("extensionGrammar")}
            </div>

            <div
              className="filter-field filter-field-pair"
              role="group"
              aria-label={t("search.filter.date.label")}
            >
              <label>
                <span>{t("search.filter.date.afterLabel")}</span>
                <input
                  type="date"
                  lang={formattingLocale(i18n.locale)}
                  value={draft.modifiedAfter}
                  onChange={(event) =>
                    update({
                      modifiedAfter: event.target.value,
                      storedDates: null,
                    })
                  }
                  aria-label={t("search.filter.date.afterLabel")}
                  {...invalid("dateOrder")}
                />
              </label>
              <label>
                <span>{t("search.filter.date.beforeLabel")}</span>
                <input
                  type="date"
                  lang={formattingLocale(i18n.locale)}
                  value={draft.modifiedBefore}
                  onChange={(event) =>
                    update({
                      modifiedBefore: event.target.value,
                      storedDates: null,
                    })
                  }
                  aria-label={t("search.filter.date.beforeLabel")}
                  {...invalid("dateOrder")}
                />
              </label>
              {message("dateOrder")}
            </div>

            <div className="filter-field filter-field-pair">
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
                  {...prefixField}
                  placeholder={t("search.filter.folder.prefixPlaceholder")}
                  disabled={draft.folderRootId === ""}
                  aria-label={t("search.filter.folder.prefix")}
                  {...invalid("folderPrefix")}
                  spellCheck={false}
                />
              </label>
              {message("folderPrefix")}
            </div>

            <div
              className="filter-field filter-field-pair"
              role="group"
              aria-label={t("search.filter.size.label")}
            >
              <label>
                <span>{t("search.filter.size.minLabel")}</span>
                <span className="filter-size-row">
                  <input
                    type="number"
                    min="0"
                    step="any"
                    {...minSizeField}
                    aria-label={t("search.filter.size.minLabel")}
                    {...invalid("sizeOrder")}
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
                <span>{t("search.filter.size.maxLabel")}</span>
                <span className="filter-size-row">
                  <input
                    type="number"
                    min="0"
                    step="any"
                    {...maxSizeField}
                    aria-label={t("search.filter.size.maxLabel")}
                    {...invalid("sizeOrder")}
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
              {message("sizeOrder")}
            </div>
          </div>

          {notices.incomplete && (
            <p className="filter-note">{t("search.filter.incomplete")}</p>
          )}
        </div>
      )}
    </div>
  );
}
