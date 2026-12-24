// React binding for the exclusions controller (SPEC-0014 R128, R129).
import { useSyncExternalStore } from "react";
import type { ExclusionsController, ExclusionsState } from "./controller.ts";

export function useExclusionsState(
  controller: ExclusionsController,
): ExclusionsState {
  return useSyncExternalStore(controller.subscribe, controller.getState);
}
