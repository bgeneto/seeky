// Pure helpers for the global shortcut recorder and status/error mapping
// (SPEC-0014-R108, R109, ADR-0075). No React or Tauri imports.
import type { ShortcutRegistrationStatus } from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";

export const DEFAULT_GLOBAL_SHORTCUT = "Alt+Space";

/** Minimal keyboard event shape read by the recorder. */
export type ShortcutKeyEvent = {
  key: string;
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
};

export type ShortcutCaptureResult =
  | { kind: "cancel" }
  | { kind: "ignore" }
  | { kind: "invalid" }
  | { kind: "shortcut"; value: string };

const MODIFIER_KEYS = new Set([
  "Control",
  "Alt",
  "AltGraph",
  "Shift",
  "Meta",
  "OS",
]);

const CODE_TO_KEY: Record<string, string> = {
  Space: "Space",
  Tab: "Tab",
  Enter: "Enter",
  Backspace: "Backspace",
  Delete: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  Minus: "Minus",
  Equal: "Equal",
  BracketLeft: "BracketLeft",
  BracketRight: "BracketRight",
  Backslash: "Backslash",
  Semicolon: "Semicolon",
  Quote: "Quote",
  Backquote: "Backquote",
  Comma: "Comma",
  Period: "Period",
  Slash: "Slash",
};

function canonicalKeyFromCode(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-2])$/.test(code)) return code;
  return CODE_TO_KEY[code] ?? null;
}

/**
 * Converts a keydown event during shortcut recording into a canonical shortcut
 * string (`Ctrl+Alt+Shift+Super+<Key>`) or a control result.
 */
export function shortcutFromKeyEvent(
  event: ShortcutKeyEvent,
): ShortcutCaptureResult {
  const hasModifier =
    event.ctrlKey || event.altKey || event.shiftKey || event.metaKey;
  if (event.key === "Escape" && !hasModifier) {
    return { kind: "cancel" };
  }
  if (MODIFIER_KEYS.has(event.key)) {
    return { kind: "ignore" };
  }
  if (!hasModifier) {
    return { kind: "invalid" };
  }
  const key = canonicalKeyFromCode(event.code);
  if (key === null) {
    return { kind: "invalid" };
  }
  const parts: string[] = [];
  if (event.ctrlKey) parts.push("Ctrl");
  if (event.altKey) parts.push("Alt");
  if (event.shiftKey) parts.push("Shift");
  if (event.metaKey) parts.push("Super");
  parts.push(key);
  return { kind: "shortcut", value: parts.join("+") };
}

/** Maps a typed shell shortcut error code to a localized message key. */
export function shortcutErrorKey(error: unknown): MessageKey {
  const text =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : "";
  if (text.includes("shortcut-invalid")) {
    return "settings.shortcut.error.invalid";
  }
  if (text.includes("shortcut-conflict")) {
    return "settings.shortcut.error.conflict";
  }
  if (text.includes("shortcut-unsupported")) {
    return "settings.shortcut.error.unsupportedWayland";
  }
  return "settings.shortcut.error.failed";
}

/** Returns a status notice key when the OS registration is degraded. */
export function shortcutStatusNoticeKey(
  status: ShortcutRegistrationStatus | null,
): MessageKey | null {
  if (status === "conflict") return "settings.shortcut.status.conflict";
  if (status === "unsupported_wayland") {
    return "settings.shortcut.status.unsupportedWayland";
  }
  if (status === "error") return "settings.shortcut.status.error";
  return null;
}
