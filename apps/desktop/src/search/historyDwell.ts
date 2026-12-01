// The 2,000 ms dwell scheduler for search-history recording (SPEC-0014-R75).
// Kept separate from the search-submission modules so R23's no-timer rule
// stays strict on controller.ts, store.ts, SearchView.tsx, and historyCommit.ts.
// Never imports transport or triggers a search session.

export type DwellScheduler = (
  callback: () => void,
  delayMs: number,
) => () => void;

/** Default timer for the R75 dwell; tests inject their own clock/scheduler. */
export const browserDwellScheduler: DwellScheduler = (callback, delayMs) => {
  const handle = globalThis.setTimeout(callback, delayMs);
  return () => globalThis.clearTimeout(handle);
};
