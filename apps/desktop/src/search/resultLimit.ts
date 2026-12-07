// SPEC-0014-R113: the desktop preference stays inside the engine's 1–50 range.
export const MIN_SEARCH_LIMIT = 10;
export const MAX_SEARCH_LIMIT = 50;
export const DEFAULT_SEARCH_LIMIT = 24;
export const SEARCH_LIMIT_KEY = "seeky.ui.searchLimit.v1";

export function parseSearchLimit(stored: string | null): number {
  if (stored === null || !/^\d+$/.test(stored)) return DEFAULT_SEARCH_LIMIT;

  const limit = Number(stored);
  return limit >= MIN_SEARCH_LIMIT && limit <= MAX_SEARCH_LIMIT
    ? limit
    : DEFAULT_SEARCH_LIMIT;
}
