// Display helpers for engine-supplied path strings. Pure string work: the
// desktop never touches the filesystem (ADR-0015), and a path is data, never
// translated or logged (SPEC-0014 §4.6, R30).

/** The last segment of an engine path. */
export function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

/** The last two parent segments of an engine path, for the result subtitle. */
export function parentPath(path: string): string {
  const windows = !path.startsWith("/") && path.includes("\\");
  const parts = windows ? path.split(/[\\/]/) : path.split("/");
  parts.pop();
  return parts.slice(-2).join(windows ? "\\" : "/");
}

/** Strips a Windows verbatim prefix so a displayed path reads normally. */
export function cleanPath(path: string): string {
  if (path.startsWith("\\\\?\\UNC\\")) return "\\\\" + path.slice(8);
  if (path.startsWith("\\\\?\\")) return path.slice(4);
  return path;
}
