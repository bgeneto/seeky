// Pure preview-mode registry (SPEC-0014-R114, ADR-0084, ADR-0088, ADR-0089).
// Maps a file's extension to its preview surface without parsing filesystem
// paths.

export type PreviewMode =
  | "pdf"
  | "image"
  | "markdown"
  | "html"
  | "document"
  | "spreadsheet"
  | "presentation"
  | "text";

/** The structured Office/ODF preview modes (ADR-0089). */
export type OfficePreviewMode = "document" | "spreadsheet" | "presentation";

const IMAGE_EXTENSIONS: ReadonlySet<string> = new Set([
  "png",
  "jpg",
  "jpeg",
  "webp",
  "tif",
  "tiff",
  "bmp",
]);

const MARKDOWN_EXTENSIONS: ReadonlySet<string> = new Set(["md", "markdown"]);

const HTML_EXTENSIONS: ReadonlySet<string> = new Set(["html", "htm"]);

const DOCUMENT_EXTENSIONS: ReadonlySet<string> = new Set(["docx", "odt"]);

const SPREADSHEET_EXTENSIONS: ReadonlySet<string> = new Set([
  "xlsx",
  "xls",
  "ods",
]);

const PRESENTATION_EXTENSIONS: ReadonlySet<string> = new Set(["pptx", "odp"]);

/** Maps an extension (or empty string) to the preview adapter mode. */
export function previewMode(extension: string): PreviewMode {
  const normalized = extension.trim().replace(/^\.+/, "").toLowerCase();
  if (normalized === "pdf") return "pdf";
  if (IMAGE_EXTENSIONS.has(normalized)) return "image";
  if (MARKDOWN_EXTENSIONS.has(normalized)) return "markdown";
  if (HTML_EXTENSIONS.has(normalized)) return "html";
  if (DOCUMENT_EXTENSIONS.has(normalized)) return "document";
  if (SPREADSHEET_EXTENSIONS.has(normalized)) return "spreadsheet";
  if (PRESENTATION_EXTENSIONS.has(normalized)) return "presentation";
  return "text";
}

/** Whether a mode is one of the structured Office/ODF previews (ADR-0089). */
export function isOfficePreviewMode(
  mode: PreviewMode,
): mode is OfficePreviewMode {
  return (
    mode === "document" || mode === "spreadsheet" || mode === "presentation"
  );
}
