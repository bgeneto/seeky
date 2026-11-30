// The third-party notices document as selectable plain text (SPEC-0014-R45,
// SPEC-0013-R26). Surrounding headings are localized by the view. This module
// copies engine fields only: no path, timestamp, host name, or account, and
// no translation of names, SPDX identifiers, or upstream project names.
import type { NoticeEntry, ThirdPartyNotices } from "../api/types.ts";

function entryLines(entry: NoticeEntry): string[] {
  const lines = [
    entry.kind,
    entry.name,
    entry.version,
    entry.spdx,
    entry.status,
  ];
  if (entry.upstream_url !== null && entry.upstream_url !== "") {
    lines.push(entry.upstream_url);
  }
  return lines;
}

/**
 * The document, assets then dependencies, in the order the engine sent.
 * The same document always produces the same text.
 */
export function noticesText(document: ThirdPartyNotices): string {
  const lines = [String(document.format), document.manifest_id];
  for (const entry of document.assets) lines.push(...entryLines(entry));
  for (const entry of document.dependencies) lines.push(...entryLines(entry));
  return lines.join("\n");
}

/** Whether the document covers any subject. An empty installation is valid. */
export function noticesAreEmpty(document: ThirdPartyNotices): boolean {
  return document.assets.length === 0 && document.dependencies.length === 0;
}
