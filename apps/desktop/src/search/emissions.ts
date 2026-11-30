// `SearchUpdate` -> `ResultView` (SPEC-0014 §4.9, R19, R24, R25). Pure: it
// never sorts, re-scores, merges, deduplicates, reads a clock, formats a
// number, or throws. Rows keep the engine's order; identity is
// `(doc_id, chunk_id)` so an emission that repeats a hit keeps one row.
import type {
  HitSnippet,
  SearchHit,
  SearchUpdate,
  StageName,
} from "../api/types.ts";
import type { MessageKey } from "../i18n/messages.ts";

/** One rendered row: a stable key, the engine hit, and its structured snippet. */
export type ResultRow = {
  key: string;
  hit: SearchHit;
  snippet: HitSnippet | null;
};

/** The last applied emission, rendered as is (SPEC-0014 §4.9). */
export type ResultView = {
  rows: ResultRow[];
  stage: StageName;
  sequence: number;
  took_ms: number;
  is_final: boolean;
  filter: SearchUpdate["filter"];
};

/** The row identity: one hit identity per `(doc_id, chunk_id)` (R19, R20). */
export function rowKey(hit: Pick<SearchHit, "doc_id" | "chunk_id">): string {
  return `${hit.doc_id}:${hit.chunk_id}`;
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

/** The match tags the result row renders, from the engine's `matched` list. */
const MATCH_TAGS: Record<string, MessageKey> = {
  semantic: "search.tag.semantic",
  filename: "search.tag.filename",
  bm25: "search.tag.bm25",
};

/**
 * The localized tag keys of one hit. Unknown engine values are dropped rather
 * than echoed (v1 §4.6); the component renders keys, never raw strings.
 */
export function matchTagKeys(hit: SearchHit): MessageKey[] {
  return hit.matched
    .filter((kind) => kind in MATCH_TAGS)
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
  const rows: ResultRow[] = hits.map((hit, index) => ({
    key: rowKey(hit),
    hit,
    snippet: byIndex.get(index) ?? null,
  }));
  return {
    rows,
    stage: stageName(update?.stage),
    sequence: Number(update?.sequence) || 0,
    took_ms: Number(response?.took_ms) || 0,
    is_final: update?.is_final === true,
    filter: update?.filter ?? null,
  };
}
