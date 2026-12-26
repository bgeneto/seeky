// The other files with the same text as a result (SPEC-0014-R132). The engine
// chooses and orders them; this only prepares their names and folders.
import { basename, cleanPath, parentPath } from "../lib/paths.ts";
import type { HitCopies } from "../types.ts";

export type CopyRow = {
  docId: string;
  name: string;
  folder: string;
  path: string;
};

export type CopiesView = {
  count: number;
  files: CopyRow[];
  /** How many copies the list does not hold. */
  more: number;
};

/** The view of a hit's copies, or null when it has none. */
export function copiesView(copies: HitCopies | undefined): CopiesView | null {
  if (copies === undefined || copies.count < 1) return null;
  const files = copies.files.map((file) => {
    const path = cleanPath(file.path);
    return {
      docId: file.doc_id,
      name: basename(path),
      folder: parentPath(path),
      path,
    };
  });
  return {
    count: copies.count,
    files,
    more: Math.max(0, copies.count - files.length),
  };
}
