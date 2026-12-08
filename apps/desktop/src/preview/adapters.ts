// Pure preview-mode registry (SPEC-0014-R114, ADR-0084). Maps a file's
// extension to its preview surface without parsing filesystem paths.

export type PreviewMode = "pdf" | "image" | "text";

const IMAGE_EXTENSIONS: ReadonlySet<string> = new Set([
  "png",
  "jpg",
  "jpeg",
  "webp",
  "tif",
  "tiff",
  "bmp",
]);

/** Maps an extension (or empty string) to the preview adapter mode. */
export function previewMode(extension: string): PreviewMode {
  const normalized = extension.trim().replace(/^\.+/, "").toLowerCase();
  if (normalized === "pdf") return "pdf";
  if (IMAGE_EXTENSIONS.has(normalized)) return "image";
  return "text";
}
