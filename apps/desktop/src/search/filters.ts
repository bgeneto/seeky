// Filter drafts, validation, chips, and `FilterReport` copy (SPEC-0014
// R37-R41, §5.8). This is the one pure module that converts what the user
// entered into the engine's `MetadataFilter` (SPEC-0002 §9.4.3): the desktop
// never filters a list itself. A day becomes the boundaries of that day of the
// computer, sizes become exact binary bytes, and a folder becomes a
// root-relative POSIX prefix.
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
  "dateOrder" | "sizeOrder" | "extensionGrammar" | "folderPrefix";

/** Every validation finding, for exhaustive recovery tests (R59). */
export const FILTER_ERRORS: readonly FilterError[] = [
  "dateOrder",
  "sizeOrder",
  "extensionGrammar",
  "folderPrefix",
];

/** Binary size units the user can pick (R38, §5.8.3). */
export const SIZE_UNITS = ["KB", "MB", "GB"] as const;
export type SizeUnit = (typeof SIZE_UNITS)[number];

export type SizeDraft = { value: string; unit: SizeUnit };

/** Everything the filter form holds; in memory only, never persisted (R41). */
export type FilterDraft = {
  /** Raw extension tokens; normalised and deduplicated on conversion. */
  extensions: string[];
  /** `YYYY-MM-DD` in the locale date input, a day of the computer (R142). */
  modifiedAfter: string;
  modifiedBefore: string;
  /**
   * The date bounds of a filter from the history, sent as they are stored
   * until the person changes a date (R142).
   */
  storedDates: { after: number | null; before: number | null } | null;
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

/** What applies of a draft, and what is wrong with the rest (R142). */
export type FilterReading = {
  /** The valid predicates; null when there is none. */
  filter: MetadataFilter | null;
  errors: FilterError[];
};

const EXTENSION_PATTERN = /^[a-z0-9+_-]{1,24}$/;
const ISO_DATE_PATTERN = /^(\d{4})-(\d{2})-(\d{2})$/;
const HALF_DAY_MS = 43_200_000;
/** The first and last whole year whose nanoseconds fit the engine's i64. */
const FIRST_YEAR = 1678;
const LAST_YEAR = 2261;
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
    storedDates: null,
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

/**
 * The instant at which the computer's day `value` (`YYYY-MM-DD`) starts, or
 * the day `daysLater` after it, in nanoseconds: its local midnight, with the
 * offset from UTC of that very day (R142). Null for a text that is no day, and
 * for a year that nanoseconds cannot hold, such as one that is half typed.
 */
export function localDayStartNs(value: string, daysLater = 0): number | null {
  const match = ISO_DATE_PATTERN.exec(value.trim());
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]) - 1;
  const day = Number(match[3]);
  if (year < FIRST_YEAR || year > LAST_YEAR) return null;
  const start = new Date(year, month, day);
  if (start.getMonth() !== month || start.getDate() !== day) return null;
  return new Date(year, month, day + daysLater).getTime() * NS_PER_MS;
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

/**
 * The single conversion + validation point (R37, R38, R142). An invalid value
 * keeps only its own predicate out: both bounds of a pair in the wrong order.
 */
export function toMetadataFilter(draft: FilterDraft): FilterReading {
  const errors = new Set<FilterError>();
  const tokens = draft.extensions.filter((token) => token.trim() !== "");
  const valid = tokens.flatMap((token) => normaliseExtension(token) ?? []);
  if (valid.length < tokens.length) errors.add("extensionGrammar");
  const extensions = errors.has("extensionGrammar")
    ? []
    : [...new Set(valid)].sort();

  let after = draft.storedDates
    ? draft.storedDates.after
    : localDayStartNs(draft.modifiedAfter);
  let before = draft.storedDates
    ? draft.storedDates.before
    : localDayStartNs(draft.modifiedBefore, 1);
  if (after !== null && before !== null && after >= before) {
    errors.add("dateOrder");
    after = before = null;
  }

  let minBytes = sizeBytes(draft.minSize);
  let maxBytes = sizeBytes(draft.maxSize);
  if (
    (draft.minSize.value.trim() !== "" && minBytes === null) ||
    (draft.maxSize.value.trim() !== "" && maxBytes === null)
  ) {
    errors.add("sizeOrder");
  }
  if (minBytes !== null && maxBytes !== null && minBytes > maxBytes) {
    errors.add("sizeOrder");
    minBytes = maxBytes = null;
  }

  const rootId = draft.folderRootId.trim();
  const prefix = normaliseFolderPrefix(draft.folderPrefix);
  let folder: FolderFilter | null = null;
  if (rootId !== "" && prefix !== null) {
    folder = { root_id: rootId, relative_prefix: prefix };
  } else if (rootId !== "" || draft.folderPrefix.trim() !== "") {
    errors.add("folderPrefix");
  }

  const filter: MetadataFilter = {
    extensions,
    modified_after_ns: after,
    modified_before_ns: before,
    folder,
    min_bytes: minBytes,
    max_bytes: maxBytes,
  };
  return {
    filter: hasFilterPredicates(filter) ? filter : null,
    errors: [...errors],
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

/** The date fields of a draft without a date. */
export const NO_DATES = {
  modifiedAfter: "",
  modifiedBefore: "",
  storedDates: null,
} as const;

/** The chips of what applies of a draft, in a stable kind order (R40, R142). */
export function filterChips(draft: FilterDraft): FilterChip[] {
  const { filter } = toMetadataFilter(draft);
  if (filter === null) return [];
  const chips: FilterChip[] = [];
  if ((filter.extensions?.length ?? 0) > 0) {
    // In the order in which they were typed.
    for (const extension of new Set(
      draft.extensions.flatMap((token) => normaliseExtension(token) ?? []),
    )) {
      chips.push({
        id: `extension:${extension}`,
        kind: "extension",
        extension,
      });
    }
  }
  const after = filter.modified_after_ns ?? null;
  const before = filter.modified_before_ns ?? null;
  if (after !== null || before !== null) {
    chips.push({
      id: "date",
      kind: "modified",
      after: after === null ? "" : draft.modifiedAfter,
      before: before === null ? "" : draft.modifiedBefore,
    });
  }
  if (filter.folder) {
    chips.push({
      id: "folder",
      kind: "folder",
      rootId: filter.folder.root_id,
      prefix: draft.folderPrefix,
    });
  }
  const minBytes = filter.min_bytes ?? null;
  const maxBytes = filter.max_bytes ?? null;
  if (minBytes !== null || maxBytes !== null) {
    chips.push({ id: "size", kind: "size", minBytes, maxBytes });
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
          (token) => normaliseExtension(token) !== chip.extension,
        ),
      };
    case "modified":
      return { ...draft, ...NO_DATES };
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
      return { ...draft, ...NO_DATES };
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

/**
 * The days of the computer that a pair of bounds stands for, "" for an open
 * side. Half a day inwards gives that day for a bound at local midnight, and
 * also for one at midnight of another offset from UTC: a filter that was stored
 * as days of UTC (R142), or a date that the engine read in the typed words with
 * today's offset (R141). 12 hours or more east of UTC a day of UTC shows as the
 * next day.
 */
export function localDays(
  after: number | null | undefined,
  before: number | null | undefined,
): { after: string; before: string } {
  return {
    after: localDayOf(after, HALF_DAY_MS),
    before: localDayOf(before, -HALF_DAY_MS),
  };
}

function localDayOf(ns: number | null | undefined, inwardsMs: number): string {
  if (typeof ns !== "number" || !Number.isFinite(ns)) return "";
  const date = new Date(Math.trunc(ns / NS_PER_MS) + inwardsMs);
  if (Number.isNaN(date.getTime())) return "";
  const two = (part: number) => String(part).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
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
  const days = localDays(f.modified_after_ns, f.modified_before_ns);
  return {
    extensions: Array.isArray(f.extensions) ? [...f.extensions] : [],
    modifiedAfter: days.after,
    modifiedBefore: days.before,
    storedDates: {
      after: f.modified_after_ns ?? null,
      before: f.modified_before_ns ?? null,
    },
    folderRootId: f.folder?.root_id ?? "",
    folderPrefix: f.folder?.relative_prefix ?? "",
    minSize: sizeDraftFromBytes(f.min_bytes),
    maxSize: sizeDraftFromBytes(f.max_bytes),
  };
}
