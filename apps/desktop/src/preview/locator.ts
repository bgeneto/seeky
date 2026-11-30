// Locator -> localized label (SPEC-0014-R51; SPEC-0011-R21).
//
// The label is derived from the locator the engine supplied and nothing else:
// never from a character or byte offset, and never by shifting or recomputing
// a page, slide, cell, line, or region. A malformed locator renders no label.
import type { Locator } from "../api/types.ts";
import type { MessageKey, MessageValues } from "../i18n/messages.ts";

/** The closed set of locator kinds the desktop labels (SPEC-0004/S-0008). */
export type LocatorKind = "page" | "slide" | "sheet_cell" | "line" | "region";

/** Every kind, iterated by tests so a new variant cannot ship unlabelled. */
export const LOCATOR_KINDS: readonly LocatorKind[] = [
  "page",
  "slide",
  "sheet_cell",
  "line",
  "region",
];

/**
 * The formats whose "open at locator" the shell can actually perform.
 *
 * Empty today: no shell mechanism passes a page or cell to an OS handler
 * (§7.4 Q7), so the preview offers only "open" and "reveal" and keeps the
 * locator label visible. A later work package that adds and tests one format
 * adds that kind here.
 */
export const OPEN_AT_LOCATOR_KINDS: readonly LocatorKind[] = [];

/** One renderable place label: a message key plus its values. */
export type LocatorView = {
  kind: LocatorKind;
  key: MessageKey;
  values: MessageValues;
};

/** The place label of a hit: its locator, else the v1 page field, else none. */
export type PlaceLabel = { key: MessageKey; values: MessageValues };

function integer(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) ? value : null;
}

/**
 * The kind of a locator, or null when the value is not exactly one known
 * externally tagged variant (SPEC-0002's `Locator` shape).
 */
export function locatorKind(locator: unknown): LocatorKind | null {
  if (locator === null || typeof locator !== "object") return null;
  const keys = Object.keys(locator);
  if (keys.length !== 1) return null;
  const kind = keys[0];
  return (LOCATOR_KINDS as readonly string[]).includes(kind)
    ? (kind as LocatorKind)
    : null;
}

/**
 * The renderable label of a locator, or null when it is malformed. The
 * function takes only the locator: there is no offset to derive one from.
 */
export function locatorView(locator: unknown): LocatorView | null {
  const kind = locatorKind(locator);
  if (kind === null) return null;
  const payload = (locator as Record<string, unknown>)[kind];
  if (payload === null || typeof payload !== "object") return null;

  switch (kind) {
    case "page": {
      const page = integer((payload as { page?: unknown }).page);
      return page === null
        ? null
        : { kind, key: "preview.locator.page", values: { page } };
    }
    case "slide": {
      const slide = integer((payload as { slide?: unknown }).slide);
      return slide === null
        ? null
        : { kind, key: "preview.locator.slide", values: { slide } };
    }
    case "sheet_cell": {
      const cell = payload as { sheet?: unknown; row?: unknown; col?: unknown };
      const sheet = integer(cell.sheet);
      const row = integer(cell.row);
      const col = integer(cell.col);
      if (sheet === null || row === null || col === null) return null;
      return {
        kind,
        key: "preview.locator.sheetCell",
        values: { sheet, cell: `${row}:${col}` },
      };
    }
    case "line": {
      const line = integer((payload as { line?: unknown }).line);
      return line === null
        ? null
        : { kind, key: "preview.locator.line", values: { line } };
    }
    default:
      // A region's label names the kind only; its geometry is engine data.
      return { kind, key: "preview.locator.region", values: {} };
  }
}

/** The localized message key of a locator's kind (R51). */
export function locatorLabel(locator: Locator): MessageKey {
  return locatorView(locator)?.key ?? "preview.locator.unknown";
}

/** The values that key interpolates, never formatted here (§4.10 rule 3). */
export function locatorValues(locator: Locator): MessageValues {
  return locatorView(locator)?.values ?? {};
}

/**
 * The label the preview shows for a hit's place.
 *
 * A hit with a locator always shows the locator, even when the v1 `page` field
 * disagrees (R51); only a hit without one falls back to the engine's `page`.
 * Neither path reads an offset.
 */
export function placeLabel(
  locator: Locator | null | undefined,
  page: number | null | undefined,
): PlaceLabel | null {
  const view = locatorView(locator ?? null);
  if (view !== null) return { key: view.key, values: view.values };
  const value = integer(page);
  if (value === null || value < 1) return null;
  return { key: "search.result.page", values: { page: value } };
}

/**
 * Whether "open at locator" may be offered for this locator: only for a
 * format in `supported`, which is empty until the shell has a tested
 * mechanism (§5.10, §7.4 Q7).
 */
export function supportsOpenAtLocator(
  locator: unknown,
  supported: readonly LocatorKind[] = OPEN_AT_LOCATOR_KINDS,
): boolean {
  const kind = locatorKind(locator);
  return kind !== null && supported.includes(kind);
}
