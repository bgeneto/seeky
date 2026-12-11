// ADR-0095: the startup gate's state machine.
//
// The gate starts once, while the shell opens the engine off the main thread.
// `ready` and `failed` are terminal: a late resolution (for example a StrictMode
// effect replay) can never move the gate backwards.

export type StartupPhase = "starting" | "ready" | "failed";

export type StartupEvent = "ready" | "failed";

export function nextStartupPhase(
  current: StartupPhase,
  event: StartupEvent,
): StartupPhase {
  return current === "starting" ? event : current;
}
