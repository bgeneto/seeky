// A scripted engine for the exclusion controls (SPEC-0014 R128, R129).
import type { ExclusionsApi } from "../../src/api/desktop.ts";
import type {
  ExclusionChange,
  ExclusionPreview,
  Exclusions,
  RefusedExclusion,
} from "../../src/api/types.ts";
import {
  createExclusionsController,
  type ExclusionsController,
} from "../../src/exclusions/controller.ts";

export type FakeExclusions = {
  controller: ExclusionsController;
  /** Every change that reached the save command. */
  saved: ExclusionChange[];
  previewed: ExclusionChange[];
};

export function fakeExclusions(
  options: {
    exclusions?: Partial<Exclusions>;
    preview?: Partial<ExclusionPreview>;
    failure?: boolean;
  } = {},
): FakeExclusions {
  const saved: ExclusionChange[] = [];
  const previewed: ExclusionChange[] = [];
  let exclusions: Exclusions = {
    patterns: [],
    patterns_unreadable: false,
    folders: [{ root_id: "root-1", subfolders: [], unreadable: false }],
    ...options.exclusions,
  };

  function apply(change: ExclusionChange): Exclusions {
    if (change.kind === "patterns") {
      return {
        ...exclusions,
        patterns: change.patterns.map((line) => line.trim()).filter(Boolean),
        patterns_unreadable: false,
      };
    }
    return {
      ...exclusions,
      folders: exclusions.folders.map((folder) => {
        if (folder.root_id !== change.root_id) return folder;
        switch (change.kind) {
          case "add_subfolder": {
            const name = change.path.split("\\").at(-1) ?? "";
            return { ...folder, subfolders: [...folder.subfolders, name] };
          }
          case "remove_subfolder":
            return {
              ...folder,
              subfolders: folder.subfolders.filter(
                (name) => name !== change.subfolder,
              ),
            };
          case "clear_subfolders":
            return { ...folder, subfolders: [], unreadable: false };
        }
      }),
    };
  }

  const refused: RefusedExclusion[] = options.preview?.refused ?? [];
  const api: ExclusionsApi = {
    getExclusions: () => Promise.resolve(exclusions),
    previewExclusions: (change) => {
      previewed.push(change);
      if (options.failure) return Promise.reject(new Error("engine text"));
      return Promise.resolve({
        files: 0,
        examples: [],
        refused,
        ...options.preview,
      });
    },
    setExclusions: (change) => {
      saved.push(change);
      if (refused.length === 0) exclusions = apply(change);
      return Promise.resolve({ refused, exclusions });
    },
  };
  return { controller: createExclusionsController(api), saved, previewed };
}
