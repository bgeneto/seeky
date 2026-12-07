// Pure view-model and geometry helpers for the search result context menu.
// No React, no IPC, no locale formatting (SPEC-0014 R54).
import type { SearchHit } from "../api/types.ts";
import { basename, cleanPath } from "../lib/paths.ts";
import type { ResultRow } from "./emissions.ts";

export type ResultMenuAction =
  "open" | "reveal" | "copyFile" | "copyPath" | "copyFileName" | "copySnippet";

export type ResultMenuEntry =
  { kind: "item"; action: ResultMenuAction } | { kind: "separator" };

export type MenuPoint = { x: number; y: number };
export type MenuSize = { width: number; height: number };
export type MenuNavigationKey = "ArrowDown" | "ArrowUp" | "Home" | "End";

export type NativeContextMenuContext = {
  tagName: string | null;
  isContentEditable: boolean;
  hasTextSelection: boolean;
};

const EDITABLE_TAGS = new Set(["INPUT", "TEXTAREA"]);

/**
 * Builds the ordered context menu entries for a search result row.
 * `copySnippet` is included only when the hit has non-empty snippet text.
 */
export function buildResultMenuEntries(
  row: Pick<ResultRow, "hit">,
): readonly ResultMenuEntry[] {
  const entries: ResultMenuEntry[] = [
    { kind: "item", action: "open" },
    { kind: "item", action: "reveal" },
    { kind: "separator" },
    { kind: "item", action: "copyFile" },
    { kind: "item", action: "copyPath" },
    { kind: "item", action: "copyFileName" },
  ];
  if (row.hit.snippet.trim().length > 0) {
    entries.push({ kind: "item", action: "copySnippet" });
  }
  return entries;
}

/**
 * Clamps a context menu's top-left coordinates so it stays inside the viewport
 * with `margin` px of breathing room on every edge.
 */
export function clampMenuPosition(
  anchor: MenuPoint,
  menu: MenuSize,
  viewport: MenuSize,
  margin = 8,
): MenuPoint {
  const maxX = Math.max(margin, viewport.width - menu.width - margin);
  const maxY = Math.max(margin, viewport.height - menu.height - margin);
  return {
    x: Math.min(Math.max(anchor.x, margin), maxX),
    y: Math.min(Math.max(anchor.y, margin), maxY),
  };
}

/**
 * Computes the next active menu item index for WAI-ARIA keyboard navigation.
 * Returns `-1` when the menu has no actionable items.
 */
export function nextMenuIndex(
  currentIndex: number,
  itemCount: number,
  key: MenuNavigationKey,
): number {
  if (itemCount <= 0) return -1;
  switch (key) {
    case "Home":
      return 0;
    case "End":
      return itemCount - 1;
    case "ArrowDown":
      if (currentIndex < 0 || currentIndex >= itemCount - 1) return 0;
      return currentIndex + 1;
    case "ArrowUp":
      if (currentIndex <= 0 || currentIndex >= itemCount) return itemCount - 1;
      return currentIndex - 1;
  }
}

/**
 * Returns `true` only when the browser's native context menu should remain
 * available (editable inputs or a non-empty user text selection).
 */
export function shouldAllowNativeContextMenu(
  context: NativeContextMenuContext,
): boolean {
  if (context.isContentEditable) return true;
  if (
    context.tagName !== null &&
    EDITABLE_TAGS.has(context.tagName.toUpperCase())
  ) {
    return true;
  }
  return context.hasTextSelection;
}

/** Inspects a DOM `contextmenu` event target + current selection text. */
export function isNativeContextMenuTarget(
  target: EventTarget | null,
  selectionText: string,
): boolean {
  const element =
    target !== null &&
    typeof target === "object" &&
    "tagName" in target &&
    typeof (target as { tagName?: unknown }).tagName === "string"
      ? (target as { tagName: string; isContentEditable?: boolean })
      : null;
  return shouldAllowNativeContextMenu({
    tagName: element?.tagName ?? null,
    isContentEditable: element?.isContentEditable === true,
    hasTextSelection: selectionText.trim().length > 0,
  });
}

/** Extracts the plain-text payload for the three text-copy actions. */
export function copyTextForAction(
  action: "copyPath" | "copyFileName" | "copySnippet",
  hit: Pick<SearchHit, "path" | "snippet">,
): string {
  switch (action) {
    case "copyPath":
      return cleanPath(hit.path);
    case "copyFileName":
      return basename(cleanPath(hit.path));
    case "copySnippet":
      return hit.snippet.trim();
  }
}
