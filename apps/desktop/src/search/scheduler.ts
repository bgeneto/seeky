// The timer of the live search (SPEC-0014-R23), kept apart from the modules
// that submit searches, which hold none. Tests inject their own.

export type Scheduler = (callback: () => void, delayMs: number) => () => void;

export const browserScheduler: Scheduler = (callback, delayMs) => {
  const handle = globalThis.setTimeout(callback, delayMs);
  return () => globalThis.clearTimeout(handle);
};
