// React binding for the search controller (SPEC-0014 §4.9, R53). The view
// subscribes to the store; the controller owns every IPC call.
import { useSyncExternalStore } from "react";
import type { SearchController } from "./controller.ts";
import type { SearchState } from "./store.ts";

export function useSearchState(controller: SearchController): SearchState {
  return useSyncExternalStore(controller.subscribe, controller.getState);
}
