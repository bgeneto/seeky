// The preview's relevance readout, in a pure module so the component renders
// a value instead of formatting one (SPEC-0014-R54, api-boundary test).

/** A hit's 0-1 score as a whole percentage, clamped to [0, 100]. */
export function relevancePercent(score: number): number | null {
  if (!Number.isFinite(score)) return null;
  const clamped = Math.min(1, Math.max(0, score));
  return Math.round(clamped * 100);
}
