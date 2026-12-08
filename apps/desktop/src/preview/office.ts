// Pure view-model helpers for the structured Office/ODF preview
// (SPEC-0014-R123, SPEC-0002-R68, ADR-0089).
//
// Hints come from the locator the engine supplied and nothing else: never
// from an offset. Image sources are accepted only as raster base64 data URLs,
// so nothing in the preview can reach the network or a file.
import type {
  Locator,
  OfficeDocBlock,
  OfficeSheet,
  OfficeSlideItem,
  OfficeTextRun,
} from "../api/types.ts";
import type { OfficePreviewMode } from "./adapters.ts";

/** 1-based hints `get_preview_office` takes; `null` when the locator has none. */
export type OfficePreviewHints = {
  sheetHint: number | null;
  rowHint: number | null;
  slideHint: number | null;
};

const NO_HINTS: OfficePreviewHints = {
  sheetHint: null,
  rowHint: null,
  slideHint: null,
};

function nonNegativeInteger(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) && value >= 0
    ? value
    : null;
}

/**
 * The hints for one hit. A `sheet_cell` locator carries a 1-based sheet and a
 * 0-based row (row 0 is the header row), so the 1-based row hint is `row + 1`;
 * a `slide` locator carries the 1-based slide number. Any other or malformed
 * locator yields no hint and the preview opens on its first sheet or slide.
 */
export function officePreviewHints(
  mode: OfficePreviewMode,
  locator: Locator | null | undefined,
): OfficePreviewHints {
  if (locator === null || locator === undefined) return NO_HINTS;
  const payload = locator as Record<string, unknown>;
  if (mode === "spreadsheet" && payload.kind === "sheet_cell") {
    const sheet = nonNegativeInteger(payload.sheet);
    const row = nonNegativeInteger(payload.row);
    if (sheet === null || sheet < 1) return NO_HINTS;
    return {
      sheetHint: sheet,
      rowHint: row === null ? null : row + 1,
      slideHint: null,
    };
  }
  if (mode === "presentation" && payload.kind === "slide") {
    const slide = nonNegativeInteger(payload.slide);
    if (slide === null || slide < 1) return NO_HINTS;
    return { sheetHint: null, rowHint: null, slideHint: slide };
  }
  return NO_HINTS;
}

/** A nested list built from the flat `list_item` blocks of a document. */
export type OfficeListNode = {
  ordered: boolean;
  items: OfficeListEntry[];
};

/** One list entry: its runs and any deeper lists under it. */
export type OfficeListEntry = {
  runs: OfficeTextRun[];
  children: OfficeListNode[];
};

/** Document blocks with consecutive list items folded into nested lists. */
export type OfficeDocGroup =
  | { kind: "block"; block: Exclude<OfficeDocBlock, { kind: "list_item" }> }
  | { kind: "list"; list: OfficeListNode };

type FlatListItem = Extract<OfficeDocBlock, { kind: "list_item" }>;

function nestListItems(items: readonly FlatListItem[]): OfficeListNode {
  const first = items[0];
  const root: OfficeListNode = { ordered: first?.ordered ?? false, items: [] };
  const stack: { depth: number; node: OfficeListNode }[] = [
    { depth: first?.depth ?? 0, node: root },
  ];
  for (const item of items) {
    let top = stack[stack.length - 1];
    while (top !== undefined && stack.length > 1 && item.depth < top.depth) {
      stack.pop();
      top = stack[stack.length - 1];
    }
    if (top === undefined) break;
    if (item.depth > top.depth) {
      const parent = top.node.items[top.node.items.length - 1];
      if (parent !== undefined) {
        const child: OfficeListNode = { ordered: item.ordered, items: [] };
        parent.children.push(child);
        stack.push({ depth: item.depth, node: child });
        top = stack[stack.length - 1];
      }
    }
    top?.node.items.push({ runs: item.runs, children: [] });
  }
  return root;
}

/**
 * Folds each run of consecutive `list_item` blocks into one nested list (by
 * `depth`) so ordered numbering restarts only where the document's list does.
 */
export function groupOfficeDocBlocks(
  blocks: readonly OfficeDocBlock[],
): OfficeDocGroup[] {
  const groups: OfficeDocGroup[] = [];
  let pending: FlatListItem[] = [];
  const flush = () => {
    if (pending.length > 0) {
      groups.push({ kind: "list", list: nestListItems(pending) });
      pending = [];
    }
  };
  for (const block of blocks) {
    if (block.kind === "list_item") {
      pending.push(block);
      continue;
    }
    flush();
    groups.push({ kind: "block", block });
  }
  flush();
  return groups;
}

/** Slide items with consecutive bullets folded into one list. */
export type OfficeSlideGroup =
  | { kind: "paragraph"; text: string }
  | { kind: "bullets"; bullets: { depth: number; text: string }[] }
  | { kind: "table"; rows: string[][] };

export function groupOfficeSlideItems(
  items: readonly OfficeSlideItem[],
): OfficeSlideGroup[] {
  const groups: OfficeSlideGroup[] = [];
  for (const item of items) {
    if (item.kind === "bullet") {
      const last = groups[groups.length - 1];
      if (last !== undefined && last.kind === "bullets") {
        last.bullets.push({ depth: item.depth, text: item.text });
      } else {
        groups.push({
          kind: "bullets",
          bullets: [{ depth: item.depth, text: item.text }],
        });
      }
      continue;
    }
    groups.push(item);
  }
  return groups;
}

/** Raster formats the preview may show inline (ADR-0089: never SVG). */
const RASTER_MIMES: ReadonlySet<string> = new Set([
  "image/png",
  "image/jpeg",
  "image/gif",
  "image/webp",
  "image/bmp",
]);

const BASE64_BODY = /^[A-Za-z0-9+/]+={0,2}$/;

/** A `data:` URL for an embedded raster image, or null when it is not one. */
export function officeImageSource(
  mime: string,
  dataBase64: string,
): string | null {
  const normalized = mime.trim().toLowerCase();
  if (!RASTER_MIMES.has(normalized)) return null;
  if (dataBase64.length === 0 || !BASE64_BODY.test(dataBase64)) return null;
  return `data:${normalized};base64,${dataBase64}`;
}

const DATA_URL = /^data:(image\/[a-z]+);base64,([A-Za-z0-9+/]+={0,2})$/;

/** The thumbnail when it is a raster base64 data URL, else null. */
export function officeThumbnailSource(
  dataUrl: string | null | undefined,
): string | null {
  if (typeof dataUrl !== "string") return null;
  const match = DATA_URL.exec(dataUrl);
  if (match === null) return null;
  const mime = match[1] ?? "";
  const body = match[2] ?? "";
  return officeImageSource(mime, body);
}

/** Clamps a heading level to the six HTML heading levels. */
export function officeHeadingLevel(level: number): 1 | 2 | 3 | 4 | 5 | 6 {
  if (!Number.isFinite(level) || level <= 1) return 1;
  if (level >= 6) return 6;
  return Math.floor(level) as 2 | 3 | 4 | 5;
}

/** The sheet index to open first, clamped into `0..sheets.length`. */
export function initialSheetIndex(
  activeSheet: number,
  sheetCount: number,
): number {
  if (sheetCount <= 0) return 0;
  if (!Number.isInteger(activeSheet) || activeSheet < 0) return 0;
  return Math.min(activeSheet, sheetCount - 1);
}

/** Data rows shown vs. data rows in the sheet (the header row excluded). */
export function sheetRowSummary(sheet: OfficeSheet): {
  shown: number;
  total: number;
} {
  const header = sheet.headers.length > 0 ? 1 : 0;
  const total = Math.max(sheet.rows.length, sheet.total_rows - header);
  return { shown: sheet.rows.length, total };
}

/** The 1-based column count the grid renders (the widest header or row). */
export function sheetColumnCount(sheet: OfficeSheet): number {
  let count = sheet.headers.length;
  for (const row of sheet.rows) {
    if (row.cells.length > count) count = row.cells.length;
  }
  return count;
}
