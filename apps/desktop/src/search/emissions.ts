// `SearchUpdate` -> `ResultView` (SPEC-0014 §4.9, R19, R24, R25). Pure: it
// never sorts, re-scores, merges, deduplicates, reads a clock, formats a
// number, or throws. Rows keep the engine's order; a row is known by its
// document, so a better passage does not make another row (R136).
import type {
  HitSnippet,
  HitWhy,
  Mark,
  MissingMeaning,
  RankingEvent,
  SearchHit,
  SearchUpdate,
  TypedFilter,
  StageName,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";
import type { BadgeTone } from "./formatBadge.ts";
import { isFileOnly } from "./noText.ts";
import { rowReasons, type RowReasons } from "./rowReasons.ts";

/**
 * One rendered row: a stable key, the engine hit, its structured snippet, and
 * why it is there (`null` when the update does not say).
 */
export type ResultRow = {
  key: string;
  hit: SearchHit;
  snippet: HitSnippet | null;
  reasons: RowReasons | null;
};

/** The last applied emission, rendered as is (SPEC-0014 §4.9). */
export type ResultView = {
  rows: ResultRow[];
  stage: StageName;
  sequence: number;
  took_ms: number;
  is_final: boolean;
  filter: SearchUpdate["filter"];
  /** How many rows the search asked for, and how many it gave. */
  depth: { requested: number; returned: number };
  /** The words to mark in the previews of these rows (R118, R120). */
  marks: Mark[];
  /** The filters read in that text (R141). */
  typedFilters: TypedFilter[];
  /** What the search by meaning did not cover (R144). */
  meaning: MissingMeaning | null;
  /** No file that the search may return has any word of it (R139). */
  noWord: boolean;
  /** The parts that did not answer in this emission (R134). */
  notSearched: SearchPart[];
};

/** A part of the search that can fail to answer (SPEC-0002-R74). */
export type SearchPart = "text" | "names" | "meaning";

const PART_REASONS: readonly [string, SearchPart][] = [
  ["no_lexical", "text"],
  ["no_names", "names"],
  ["no_vectors", "meaning"],
];

/**
 * Each part that the events report as not answering, once and in a fixed
 * order. A part that is switched off is not reported by the engine.
 */
export function unsearchedParts(
  events: readonly RankingEvent[] | undefined,
): SearchPart[] {
  const reasons = new Set(
    (events ?? []).map((event) =>
      event.kind === "degraded" ? event.reason : null,
    ),
  );
  return PART_REASONS.filter(([reason]) => reasons.has(reason)).map(
    ([, part]) => part,
  );
}

/**
 * The key of each row of one list, in its order (R19, R136): the document.
 * Only a ranking without the document layer gives a second hit of a document;
 * that one is a row of its own, known by document and passage.
 */
export function rowKeys(
  hits: readonly Pick<SearchHit, "doc_id" | "chunk_id">[],
): string[] {
  const seen = new Set<string>();
  return hits.map((hit) => {
    if (seen.has(hit.doc_id)) return `${hit.doc_id}\0${hit.chunk_id}`;
    seen.add(hit.doc_id);
    return hit.doc_id;
  });
}

/** The document that a row key names. */
export function docOfKey(key: string): string {
  return key.split("\0", 1)[0];
}

/** Maps the wire stage to one of the four emissions, or `unknown` (R24). */
export function stageName(value: unknown): StageName {
  return value === "instant" ||
    value === "hybrid" ||
    value === "refined" ||
    value === "reranked"
    ? value
    : "unknown";
}

/** The localized label key of a stage; an unknown value never renders raw. */
export function stageKey(stage: StageName): MessageKey {
  switch (stage) {
    case "instant":
      return "search.stage.instant";
    case "hybrid":
      return "search.stage.hybrid";
    case "refined":
      return "search.stage.refined";
    case "reranked":
      return "search.stage.reranked";
    default:
      return "search.stage.unknown";
  }
}

/** One match tag: its localized label key and the tone it is painted with. */
export type MatchTag = { key: MessageKey; tone: BadgeTone };

/**
 * The match tags the result row renders, from the engine's `matched` list.
 * Each kind gets its own existing tint pair (§4.11, no new palette); the label
 * still names the kind, so colour is never the only cue.
 */
const MATCH_TAGS: Record<string, MatchTag> = {
  bm25: { key: "search.tag.bm25", tone: "info" },
  semantic: { key: "search.tag.semantic", tone: "success" },
  filename: { key: "search.tag.filename", tone: "warning" },
};

/**
 * The localized tags of one hit. Unknown engine values are dropped rather
 * than echoed (v1 §4.6); the component renders keys, never raw strings.
 */
export function matchTags(hit: SearchHit): MatchTag[] {
  return hit.matched
    .filter((kind) => Object.hasOwn(MATCH_TAGS, kind))
    .map((kind) => MATCH_TAGS[kind]);
}

/** Aligns a snippet to its hit by `hit_index`, dropping an out-of-range one. */
function snippetIndex(update: SearchUpdate, hits: readonly SearchHit[]) {
  const byIndex = new Map<number, HitSnippet>();
  const snippets = Array.isArray(update?.snippets) ? update.snippets : [];
  for (const snippet of snippets) {
    const index = Number(snippet?.hit_index);
    if (!Number.isInteger(index) || index < 0 || index >= hits.length) continue;
    if (!byIndex.has(index)) byIndex.set(index, snippet);
  }
  return byIndex;
}

/** The line of each row, aligned by `hit_index` like the snippets. */
function reasonsIndex(update: SearchUpdate, hits: readonly SearchHit[]) {
  const byIndex = new Map<number, RowReasons>();
  const words = update?.words;
  const why: HitWhy[] = Array.isArray(update?.why) ? update.why : [];
  if (!Array.isArray(words)) return byIndex;
  for (const entry of why) {
    const hit = hits[entry?.hit_index];
    if (hit === undefined || !Array.isArray(entry.words)) continue;
    byIndex.set(
      entry.hit_index,
      rowReasons(words, entry, hit.matched, isFileOnly(hit)),
    );
  }
  return byIndex;
}

/**
 * Converts one emission into render data. Total: a malformed payload yields an
 * empty list rather than an exception, and the rows are never reordered.
 */
export function applyUpdate(
  _previous: ResultView | null,
  update: SearchUpdate,
): ResultView {
  const response = update?.response;
  const hits = Array.isArray(response?.hits) ? response.hits : [];
  const byIndex = snippetIndex(update, hits);
  const reasons = reasonsIndex(update, hits);
  const keys = rowKeys(hits);
  const rows: ResultRow[] = hits.map((hit, index) => ({
    key: keys[index],
    hit,
    snippet: byIndex.get(index) ?? null,
    reasons: reasons.get(index) ?? null,
  }));
  return {
    rows,
    stage: stageName(update?.stage),
    sequence: Number(update?.sequence) || 0,
    took_ms: Number(response?.took_ms) || 0,
    is_final: update?.is_final === true,
    filter: update?.filter ?? null,
    depth: {
      requested: Number(update?.depth?.requested_hits) || 0,
      returned: Number(update?.depth?.returned_hits) || 0,
    },
    marks: Array.isArray(update?.marks) ? update.marks : [],
    typedFilters: Array.isArray(update?.typed_filters)
      ? update.typed_filters
      : [],
    meaning: update?.meaning ?? null,
    noWord: update?.no_word === true,
    notSearched: unsearchedParts(update?.events),
  };
}
