// The filters that the engine read in the typed words (SPEC-0014-R141). The
// engine reports each piece with its bytes (SPEC-0002-R77); nothing here reads
// the query.
import type { TypedFilter } from "../api/types.ts";
import { isListOld, type SearchState } from "./store.ts";

/** The typed filters of the list on screen; an old list shows none (R143). */
export function shownTypedFilters(state: SearchState): readonly TypedFilter[] {
  return isListOld(state) ? [] : (state.view?.typedFilters ?? []);
}

/** The text of a search without these pieces of it, its spaces made single. */
export function withoutPieces(
  text: string,
  pieces: readonly TypedFilter[],
): string {
  const kept = new TextEncoder()
    .encode(text)
    .filter((_, at) =>
      pieces.every((piece) => at < piece.start_utf8 || at >= piece.end_utf8),
    );
  return new TextDecoder().decode(kept).replace(/\s+/g, " ").trim();
}
