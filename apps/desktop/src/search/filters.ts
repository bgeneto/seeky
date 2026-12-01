// Filter drafts, validation, chips, and `FilterReport` copy (SPEC-0014
// R37-R41, §5.8). This is the one pure module that converts what the user
// entered into the engine's `MetadataFilter` (SPEC-0002 §9.4.3): the desktop
// never filters a list itself. Dates become UTC day boundaries, sizes become
// exact binary bytes, and a folder becomes a root-relative POSIX prefix.
import type {
  FilterKind,
  FilterMode,
  FilterReport,
  FolderFilter,
  MetadataFilter,
} from "../api/types.ts";
import type { I18n, MessageKey } from "../i18n/messages.ts";

/** The local validation findings of R38, in the §4.9 union. */
export type FilterError =
  "empty" | "dateOrder" | "sizeOrder" | "extensionGrammar" | "folderPrefix";

/** Every validation finding, for exhaustive recovery tests (R59). */
export const FILTER_ERRORS: readonly FilterError[] = [
  "empty",
  "dateOrder",
  "sizeOrder",
  "extensionGrammar",
  "folderPrefix",
];

/** The control that caused a validation finding; focus returns to it (R59). */
export type FilterErrorControl =
  "extension" | "modifiedAfter" | "sizeMin" | "folderPrefix";

export function filterErrorControl(error: FilterError): FilterErrorControl {
  switch (error) {
    case "empty":
      return "extension";
    case "extensionGrammar":
      return "extension";
    case "dateOrder":
      return "modifiedAfter";
    case "sizeOrder":
      return "sizeMin";
    case "folderPrefix":
      return "folderPrefix";
  }
}

/** Binary size units the user can pick (R38, §5.8.3). */
export const SIZE_UNITS = ["KB", "MB", "GB"] as const;
export type SizeUnit = (typeof SIZE_UNITS)[number];

export type SizeDraft = { value: string; unit: SizeUnit };

/** Everything the filter form holds; in memory only, never persisted (R41). */
export type FilterDraft = {
  /** Raw extension tokens; normalised and deduplicated on conversion. */
  extensions: string[];
  /** `YYYY-MM-DD` in the locale date input, converted to UTC day bounds. */
  modifiedAfter: string;
  modifiedBefore: string;
  /** A root id from `list_roots`; the prefix is root-relative. */
  folderRootId: string;
  folderPrefix: string;
  minSize: SizeDraft;
  maxSize: SizeDraft;
};

/** One rendered filter chip (§5.8.1, R40). */
export type FilterChip =
  | { id: string; kind: "extension"; extension: string }
  | {
      id: "date";
      kind: "modified";
      after: string;
      before: string;
    }
  | { id: "folder"; kind: "folder"; rootId: string; prefix: string }
  | {
      id: "size";
      kind: "size";
      minBytes: number | null;
      maxBytes: number | null;
    };

export type ToMetadataFilterResult =
  { ok: true; filter: MetadataFilter } | { ok: false; errors: FilterError[] };

const EXTENSION_PATTERN = /^[a-z0-9+_-]{1,24}$/;
const ISO_DATE_PATTERN = /^(\d{4})-(\d{2})-(\d{2})$/;
const DAY_MS = 86_400_000;
const NS_PER_MS = 1_000_000;
const SIZE_BYTES: Record<SizeUnit, number> = {
  KB: 1024,
  MB: 1024 * 1024,
  GB: 1024 * 1024 * 1024,
};

/** A fresh, empty draft; never a shared mutable object. */
export function emptyFilterDraft(): FilterDraft {
  return {
    extensions: [],
    modifiedAfter: "",
    modifiedBefore: "",
    folderRootId: "",
    folderPrefix: "",
    minSize: { value: "", unit: "MB" },
    maxSize: { value: "", unit: "MB" },
  };
}

/** Splits a typed extension field into tokens (commas or whitespace). */
export function extensionTokens(input: string): string[] {
  return input
    .split(/[\s,;]+/)
    .map((token) => token.trim())
    .filter((token) => token !== "");
}

/** Lowercase, dot-stripped extension, or null when outside §9.4.3's grammar. */
export function normaliseExtension(raw: string): string | null {
  const trimmed = raw.trim().toLowerCase();
  if (trimmed === "") return null;
  const bare = trimmed.startsWith(".") ? trimmed.slice(1) : trimmed;
  return EXTENSION_PATTERN.test(bare) ? bare : null;
}

/** The display value of an extension chip (normalised when possible). */
function chipExtension(raw: string): string {
  return normaliseExtension(raw) ?? raw.trim().toLowerCase();
}

/**
 * The UTC nanoseconds of the inclusive start of `value`'s day, or null for a
 * malformed date. Day starts are multiples of 1e9 ns, so a JS number holds
 * them exactly (no sub-microsecond rounding at epoch scale).
 */
export function dayStartUtcNs(value: string): number | null {
  const match = ISO_DATE_PATTERN.exec(value.trim());
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const ms = Date.UTC(year, month - 1, day);
  if (!Number.isFinite(ms)) return null;
  const check = new Date(ms);
  if (
    check.getUTCFullYear() !== year ||
    check.getUTCMonth() !== month - 1 ||
    check.getUTCDate() !== day
  ) {
    return null;
  }
  return ms * NS_PER_MS;
}

/** Exact bytes of one size field, or null when it is empty or unreadable. */
export function sizeBytes(size: SizeDraft): number | null {
  const text = size.value.trim().replace(",", ".");
  if (text === "") return null;
  const value = Number(text);
  if (!Number.isFinite(value) || value < 0) return null;
  return Math.round(value * SIZE_BYTES[size.unit]);
}

/**
 * Normalises a root-relative folder prefix to POSIX with a trailing slash.
 * An empty prefix scopes the predicate to the root itself (the engine's
 * `relative_prefix: ""`); an absolute path, a drive letter, or a `.`/`..`
 * segment is refused (R38, §5.8.4).
 */
export function normaliseFolderPrefix(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed === "") return "";
  if (
    trimmed.startsWith("/") ||
    trimmed.startsWith("\\") ||
    /^[A-Za-z]:/.test(trimmed)
  ) {
    return null;
  }
  if (trimmed.includes("\u0000")) return null;
  const segments = trimmed.replaceAll("\\", "/").split("/");
  const kept: string[] = [];
  for (const segment of segments) {
    if (segment === "") continue;
    if (segment === "." || segment === "..") return null;
    kept.push(segment);
  }
  if (kept.length === 0) return null;
  return `${kept.join("/")}/`;
}

/** Whether the draft holds at least one predicate the user entered. */
export function isFilterDraftEmpty(draft: FilterDraft): boolean {
  return (
    !draft.extensions.some((token) => token.trim() !== "") &&
    draft.modifiedAfter.trim() === "" &&
    draft.modifiedBefore.trim() === "" &&
    draft.folderRootId.trim() === "" &&
    draft.folderPrefix.trim() === "" &&
    draft.minSize.value.trim() === "" &&
    draft.maxSize.value.trim() === ""
  );
}

function uniqueErrors(errors: readonly FilterError[]): FilterError[] {
  return [...new Set(errors)];
}

/**
 * The single conversion + validation point (R37, R38). An all-empty draft is
 * `empty`; the controller deliberately treats a plain query as unfiltered
 * before calling this, so only an explicit filtered search is refused.
 */
export function toMetadataFilter(draft: FilterDraft): ToMetadataFilterResult {
  const errors: FilterError[] = [];
  const extensions: string[] = [];
  for (const token of draft.extensions) {
    if (token.trim() === "") continue;
    const extension = normaliseExtension(token);
    if (extension === null) errors.push("extensionGrammar");
    else if (!extensions.includes(extension)) extensions.push(extension);
  }
  extensions.sort();

  const after = dayStartUtcNs(draft.modifiedAfter);
  const beforeStart = dayStartUtcNs(draft.modifiedBefore);
  const before = beforeStart === null ? null : beforeStart + DAY_MS * NS_PER_MS;
  if (after !== null && before !== null && after >= before) {
    errors.push("dateOrder");
  }

  const minBytes = sizeBytes(draft.minSize);
  const maxBytes = sizeBytes(draft.maxSize);
  if (draft.minSize.value.trim() !== "" && minBytes === null) {
    errors.push("sizeOrder");
  }
  if (draft.maxSize.value.trim() !== "" && maxBytes === null) {
    errors.push("sizeOrder");
  }
  if (minBytes !== null && maxBytes !== null && minBytes > maxBytes) {
    errors.push("sizeOrder");
  }

  const rootId = draft.folderRootId.trim();
  let folder: FolderFilter | null = null;
  if (rootId !== "") {
    const prefix = normaliseFolderPrefix(draft.folderPrefix);
    if (prefix === null) errors.push("folderPrefix");
    else folder = { root_id: rootId, relative_prefix: prefix };
  } else if (draft.folderPrefix.trim() !== "") {
    errors.push("folderPrefix");
  }

  const hasPredicate =
    extensions.length > 0 ||
    after !== null ||
    before !== null ||
    folder !== null ||
    minBytes !== null ||
    maxBytes !== null;
  if (!hasPredicate && errors.length === 0) errors.push("empty");

  if (errors.length > 0) return { ok: false, errors: uniqueErrors(errors) };
  return {
    ok: true,
    filter: {
      extensions,
      modified_after_ns: after,
      modified_before_ns: before,
      folder,
      min_bytes: minBytes,
      max_bytes: maxBytes,
    },
  };
}

/** Whether an engine filter carries a predicate of `kind` (R39). */
export function filterHasKind(
  filter: MetadataFilter | null,
  kind: FilterKind,
): boolean {
  if (filter === null) return false;
  switch (kind) {
    case "extension":
      return (filter.extensions?.length ?? 0) > 0;
    case "modified":
      return (
        (filter.modified_after_ns !== null &&
          filter.modified_after_ns !== undefined) ||
        (filter.modified_before_ns !== null &&
          filter.modified_before_ns !== undefined)
      );
    case "folder":
      return filter.folder !== null && filter.folder !== undefined;
    case "size":
      return (
        (filter.min_bytes !== null && filter.min_bytes !== undefined) ||
        (filter.max_bytes !== null && filter.max_bytes !== undefined)
      );
  }
}

/** The chips of a draft, in a stable kind order (§5.8.1, R40). */
export function filterChips(draft: FilterDraft): FilterChip[] {
  const chips: FilterChip[] = [];
  const seen = new Set<string>();
  for (const token of draft.extensions) {
    if (token.trim() === "") continue;
    const extension = chipExtension(token);
    if (seen.has(extension)) continue;
    seen.add(extension);
    chips.push({
      id: `extension:${extension}`,
      kind: "extension",
      extension,
    });
  }
  if (draft.modifiedAfter.trim() !== "" || draft.modifiedBefore.trim() !== "") {
    chips.push({
      id: "date",
      kind: "modified",
      after: draft.modifiedAfter,
      before: draft.modifiedBefore,
    });
  }
  if (draft.folderRootId.trim() !== "") {
    chips.push({
      id: "folder",
      kind: "folder",
      rootId: draft.folderRootId.trim(),
      prefix: draft.folderPrefix,
    });
  }
  if (draft.minSize.value.trim() !== "" || draft.maxSize.value.trim() !== "") {
    const minBytes = sizeBytes(draft.minSize);
    const maxBytes = sizeBytes(draft.maxSize);
    if (minBytes !== null || maxBytes !== null) {
      chips.push({
        id: "size",
        kind: "size",
        minBytes,
        maxBytes,
      });
    }
  }
  return chips;
}

/** The last chip a Backspace removes (§4.12, R41). */
export function lastChip(draft: FilterDraft): FilterChip | null {
  const chips = filterChips(draft);
  return chips.length === 0 ? null : chips[chips.length - 1];
}

/** Clears exactly the predicate a chip represents. */
export function removeChip(draft: FilterDraft, chip: FilterChip): FilterDraft {
  switch (chip.kind) {
    case "extension":
      return {
        ...draft,
        extensions: draft.extensions.filter(
          (token) => chipExtension(token) !== chip.extension,
        ),
      };
    case "modified":
      return { ...draft, modifiedAfter: "", modifiedBefore: "" };
    case "folder":
      return { ...draft, folderRootId: "", folderPrefix: "" };
    case "size":
      return {
        ...draft,
        minSize: { ...draft.minSize, value: "" },
        maxSize: { ...draft.maxSize, value: "" },
      };
  }
}

/** Clears every predicate of one kind (the R39 "remove this filter" action). */
export function removeKind(draft: FilterDraft, kind: FilterKind): FilterDraft {
  switch (kind) {
    case "extension":
      return { ...draft, extensions: [] };
    case "modified":
      return { ...draft, modifiedAfter: "", modifiedBefore: "" };
    case "folder":
      return { ...draft, folderRootId: "", folderPrefix: "" };
    case "size":
      return {
        ...draft,
        minSize: { ...draft.minSize, value: "" },
        maxSize: { ...draft.maxSize, value: "" },
      };
  }
}

/** Removes the last chip; a no-op on an empty draft. */
export function removeLastChip(draft: FilterDraft): FilterDraft {
  const chip = lastChip(draft);
  return chip === null ? draft : removeChip(draft, chip);
}

/** The localized message key of a local validation finding (R38). */
export function filterErrorKey(error: FilterError): MessageKey {
  switch (error) {
    case "empty":
      return "search.filter.error.empty";
    case "dateOrder":
      return "search.filter.error.dateOrder";
    case "sizeOrder":
      return "search.filter.error.sizeOrder";
    case "extensionGrammar":
      return "search.filter.error.extensionGrammar";
    case "folderPrefix":
      return "search.filter.error.folderPrefix";
  }
}

/** The localized label of a predicate kind (chips and the R39 explanation). */
export function filterLabelKey(kind: FilterKind): MessageKey {
  switch (kind) {
    case "extension":
      return "search.filter.extension.label";
    case "modified":
      return "search.filter.date.label";
    case "folder":
      return "search.filter.folder.label";
    case "size":
      return "search.filter.size.label";
  }
}

/** The localized label of the applied filter mode (R40). */
export function filterModeKey(mode: FilterMode): MessageKey {
  return mode === "pushdown"
    ? "search.filter.mode.pushdown"
    : "search.filter.mode.post";
}

/** `FilterReport` counts, localized with grouped numbers (R40). */
export function filterReportText(i18n: I18n, report: FilterReport): string {
  return i18n.t("search.filter.report", {
    examined: report.examined,
    matched: report.matched,
    returned: report.returned,
  });
}

/**
 * The predicate kind an engine `MetadataUnavailable` names, or null. The shell
 * may deliver the typed error or its display text (`metadata unavailable:
 * extension`); neither text is ever shown as UI copy (R8, R39).
 */
export function metadataUnavailableKind(error: unknown): FilterKind | null {
  let field: string | null = null;
  if (error !== null && typeof error === "object") {
    const record = error as {
      kind?: unknown;
      field?: unknown;
      message?: unknown;
    };
    if (
      record.kind === "metadataUnavailable" ||
      record.kind === "metadata_unavailable" ||
      record.kind === "MetadataUnavailable"
    ) {
      if (typeof record.field === "string") field = record.field;
    }
    if (
      field === null &&
      typeof record.field === "string" &&
      /metadata unavailable/i.test(String(record.message ?? ""))
    ) {
      field = record.field;
    }
  }
  const text =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : String(error);
  if (field === null) {
    const match = /metadata unavailable:\s*([A-Za-z0-9_.]+)/i.exec(text);
    if (match) field = match[1];
  }
  if (field === null) return null;
  switch (field.trim().toLowerCase()) {
    case "extension":
    case "extensions":
      return "extension";
    case "modified":
    case "modified_after_ns":
    case "modified_before_ns":
      return "modified";
    case "folder":
    case "root_id":
    case "relative_prefix":
      return "folder";
    case "size":
    case "min_bytes":
    case "max_bytes":
      return "size";
    default:
      return null;
  }
}

/** Whether an engine filter carries at least one predicate (R74). */
export function hasFilterPredicates(
  filter: MetadataFilter | null | undefined,
): boolean {
  if (filter === null || filter === undefined) return false;
  return (
    (Array.isArray(filter.extensions) && filter.extensions.length > 0) ||
    (filter.modified_after_ns !== null &&
      filter.modified_after_ns !== undefined) ||
    (filter.modified_before_ns !== null &&
      filter.modified_before_ns !== undefined) ||
    (filter.folder !== null && filter.folder !== undefined) ||
    (filter.min_bytes !== null && filter.min_bytes !== undefined) ||
    (filter.max_bytes !== null && filter.max_bytes !== undefined)
  );
}

function utcDayFromNs(
  ns: number | null | undefined,
  subtractDay: boolean,
): string {
  if (typeof ns !== "number" || !Number.isFinite(ns)) return "";
  const ms = Math.trunc(ns / NS_PER_MS) - (subtractDay ? DAY_MS : 0);
  const date = new Date(ms);
  if (Number.isNaN(date.getTime())) return "";
  return date.toISOString().slice(0, 10);
}

function sizeDraftFromBytes(bytes: number | null | undefined): SizeDraft {
  if (typeof bytes !== "number" || !Number.isFinite(bytes) || bytes < 0) {
    return { value: "", unit: "MB" };
  }
  if (bytes > 0 && bytes % SIZE_BYTES.GB === 0) {
    return { value: String(bytes / SIZE_BYTES.GB), unit: "GB" };
  }
  if (bytes > 0 && bytes % SIZE_BYTES.MB === 0) {
    return { value: String(bytes / SIZE_BYTES.MB), unit: "MB" };
  }
  if (bytes % SIZE_BYTES.KB === 0) {
    return { value: String(bytes / SIZE_BYTES.KB), unit: "KB" };
  }
  return {
    value: String(Number((bytes / SIZE_BYTES.KB).toFixed(3))),
    unit: "KB",
  };
}

/**
 * Converts a stored `MetadataFilter` back into a `FilterDraft` so activating a
 * history entry puts its filters into the filter form (SPEC-0014-R74).
 */
export function fromMetadataFilter(
  filter: MetadataFilter | null | undefined,
): FilterDraft {
  if (!hasFilterPredicates(filter)) return emptyFilterDraft();
  const f = filter!;
  return {
    extensions: Array.isArray(f.extensions) ? [...f.extensions] : [],
    modifiedAfter: utcDayFromNs(f.modified_after_ns, false),
    modifiedBefore: utcDayFromNs(f.modified_before_ns, true),
    folderRootId: f.folder?.root_id ?? "",
    folderPrefix: f.folder?.relative_prefix ?? "",
    minSize: sizeDraftFromBytes(f.min_bytes),
    maxSize: sizeDraftFromBytes(f.max_bytes),
  };
}
