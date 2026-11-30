// React binding for the Folders controller (SPEC-0014 §4.9, R53).
import { useSyncExternalStore } from "react";
import type { IndexingController } from "./controller.ts";
import type { IndexingState } from "./controller.ts";

export function useIndexingState(
  controller: IndexingController,
): IndexingState {
  return useSyncExternalStore(controller.subscribe, controller.getState);
}
