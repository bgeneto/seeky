// Pure Markdown AST and folded highlight helpers for MarkdownPreview
// (SPEC-0014-R120, ADR-0088).
//
// Uses `marked.lexer()` only — never `marked.parse()` HTML strings and never
// `dangerouslySetInnerHTML`. Raw HTML tokens stay plain text, remote images
// become alt-only placeholders, and GitHub Alerts / Obsidian Callouts are
// promoted to structured callout blocks.
import { marked, type Token, type Tokens } from "marked";

export const MAX_MD_HIGHLIGHT_TERMS = 8;
export const MAX_MD_HIGHLIGHT_TERM_CHARS = 64;

export type CalloutTone = "note" | "tip" | "important" | "warning" | "caution";

export type CalloutFold = "open" | "closed" | null;

export type MarkdownInlineNode =
  | { kind: "text"; text: string }
  | { kind: "strong"; children: MarkdownInlineNode[] }
  | { kind: "em"; children: MarkdownInlineNode[] }
  | { kind: "del"; children: MarkdownInlineNode[] }
  | { kind: "codespan"; text: string }
  | { kind: "br" }
  | {
      kind: "link";
      href: string | null;
      title: string | null;
      children: MarkdownInlineNode[];
    }
  | { kind: "image_placeholder"; alt: string; title: string | null }
  | { kind: "raw_html"; text: string };

export type MarkdownTableCell = {
  children: MarkdownInlineNode[];
};

export type MarkdownListItem = {
  checked: boolean | null;
  blocks: MarkdownBlockNode[];
};

export type MarkdownBlockNode =
  | {
      kind: "heading";
      depth: 1 | 2 | 3 | 4 | 5 | 6;
      children: MarkdownInlineNode[];
    }
  | { kind: "paragraph"; children: MarkdownInlineNode[] }
  | { kind: "code"; lang: string | null; text: string }
  | { kind: "blockquote"; blocks: MarkdownBlockNode[] }
  | {
      kind: "callout";
      calloutType: string;
      tone: CalloutTone;
      title: string;
      fold: CalloutFold;
      blocks: MarkdownBlockNode[];
    }
  | {
      kind: "list";
      ordered: boolean;
      start: number;
      items: MarkdownListItem[];
    }
  | {
      kind: "table";
      align: Array<"left" | "center" | "right" | null>;
      header: MarkdownTableCell[];
      rows: MarkdownTableCell[][];
    }
  | { kind: "hr" }
  | { kind: "raw_html"; text: string };

export type HighlightSegment = {
  text: string;
  highlighted: boolean;
};

/** Parses Markdown source with `marked.lexer` (GFM) into a safe pure tree. */
export function parseMarkdownBlocks(source: string): MarkdownBlockNode[] {
  if (source.length === 0) return [];
  const tokens = marked.lexer(source, { gfm: true, breaks: false });
  return convertBlocks(tokens);
}

function convertBlocks(tokens: readonly Token[]): MarkdownBlockNode[] {
  const blocks: MarkdownBlockNode[] = [];
  for (const token of tokens) {
    const converted = convertBlock(token);
    if (converted !== null) {
      blocks.push(converted);
    }
  }
  return blocks;
}

function convertBlock(token: Token): MarkdownBlockNode | null {
  switch (token.type) {
    case "space":
      return null;
    case "heading": {
      const heading = token as Tokens.Heading;
      const depth = Math.min(6, Math.max(1, heading.depth)) as
        1 | 2 | 3 | 4 | 5 | 6;
      return {
        kind: "heading",
        depth,
        children: convertInlines(heading.tokens ?? [], heading.text),
      };
    }
    case "paragraph": {
      const para = token as Tokens.Paragraph;
      return {
        kind: "paragraph",
        children: convertInlines(para.tokens ?? [], para.text),
      };
    }
    case "text": {
      const text = token as Tokens.Text;
      return {
        kind: "paragraph",
        children: convertInlines(text.tokens ?? [], text.text),
      };
    }
    case "code": {
      const code = token as Tokens.Code;
      const lang = code.lang?.trim() || null;
      return {
        kind: "code",
        lang,
        text: code.text,
      };
    }
    case "blockquote": {
      const bq = token as Tokens.Blockquote;
      return convertBlockquoteOrCallout(bq);
    }
    case "list": {
      const list = token as Tokens.List;
      const start =
        typeof list.start === "number" && Number.isFinite(list.start)
          ? list.start
          : 1;
      return {
        kind: "list",
        ordered: list.ordered,
        start,
        items: list.items.map((item) => ({
          checked: item.task ? Boolean(item.checked) : null,
          blocks: convertBlocks(item.tokens ?? []),
        })),
      };
    }
    case "table": {
      const table = token as Tokens.Table;
      return {
        kind: "table",
        align: table.align.map((a) =>
          a === "left" || a === "center" || a === "right" ? a : null,
        ),
        header: table.header.map((cell) => ({
          children: convertInlines(cell.tokens ?? [], cell.text),
        })),
        rows: table.rows.map((row) =>
          row.map((cell) => ({
            children: convertInlines(cell.tokens ?? [], cell.text),
          })),
        ),
      };
    }
    case "hr":
      return { kind: "hr" };
    case "html": {
      const html = token as Tokens.HTML;
      const raw = html.raw.trim();
      return raw.length > 0 ? { kind: "raw_html", text: raw } : null;
    }
    default: {
      const raw = typeof token.raw === "string" ? token.raw.trim() : "";
      return raw.length > 0
        ? { kind: "paragraph", children: [{ kind: "text", text: raw }] }
        : null;
    }
  }
}

const CALLOUT_HEADER_RE =
  /^\[!([A-Za-z][A-Za-z0-9_-]{0,24})\]([+-])?(?:[ \t]+([^\r\n]*))?(?:\r?\n([\s\S]*))?$/;

function mapCalloutTone(typeLower: string): CalloutTone {
  switch (typeLower) {
    case "note":
    case "info":
    case "abstract":
    case "summary":
    case "tldr":
    case "todo":
      return "note";
    case "tip":
    case "hint":
    case "success":
    case "check":
    case "done":
      return "tip";
    case "important":
    case "question":
    case "help":
    case "faq":
    case "example":
    case "quote":
    case "cite":
      return "important";
    case "warning":
    case "attention":
      return "warning";
    case "caution":
    case "danger":
    case "error":
    case "failure":
    case "fail":
    case "missing":
    case "bug":
      return "caution";
    default:
      return "note";
  }
}

function defaultCalloutTitle(calloutType: string): string {
  if (calloutType.length === 0) return "Note";
  return (
    calloutType.charAt(0).toUpperCase() + calloutType.slice(1).toLowerCase()
  );
}

function convertBlockquoteOrCallout(bq: Tokens.Blockquote): MarkdownBlockNode {
  const innerTokens = bq.tokens ?? [];
  const first = innerTokens[0];
  if (first !== undefined && first.type === "paragraph") {
    const firstPara = first as Tokens.Paragraph;
    const match = CALLOUT_HEADER_RE.exec(firstPara.text.trimStart());
    if (match !== null) {
      const rawType = match[1];
      const foldMarker = match[2] ?? null;
      const customTitle = (match[3] ?? "").trim();
      const remainder = (match[4] ?? "").trim();
      const fold: CalloutFold =
        foldMarker === "+" ? "open" : foldMarker === "-" ? "closed" : null;
      const bodyBlocks: MarkdownBlockNode[] = [];
      if (remainder.length > 0) {
        bodyBlocks.push(...parseMarkdownBlocks(remainder));
      }
      if (innerTokens.length > 1) {
        bodyBlocks.push(...convertBlocks(innerTokens.slice(1)));
      }
      return {
        kind: "callout",
        calloutType: rawType.toLowerCase(),
        tone: mapCalloutTone(rawType.toLowerCase()),
        title:
          customTitle.length > 0 ? customTitle : defaultCalloutTitle(rawType),
        fold,
        blocks: bodyBlocks,
      };
    }
  }
  return {
    kind: "blockquote",
    blocks: convertBlocks(innerTokens),
  };
}

function convertInlines(
  tokens: readonly Token[],
  fallbackText: string,
): MarkdownInlineNode[] {
  if (tokens.length === 0) {
    return fallbackText.length > 0
      ? [{ kind: "text", text: fallbackText }]
      : [];
  }
  const nodes: MarkdownInlineNode[] = [];
  for (const token of tokens) {
    switch (token.type) {
      case "text": {
        const text = token as Tokens.Text;
        if (text.tokens && text.tokens.length > 0) {
          nodes.push(...convertInlines(text.tokens, text.text));
        } else if (text.text.length > 0) {
          nodes.push({ kind: "text", text: decodeInlineEntities(text.text) });
        }
        break;
      }
      case "escape": {
        const esc = token as Tokens.Escape;
        nodes.push({ kind: "text", text: esc.text });
        break;
      }
      case "strong": {
        const strong = token as Tokens.Strong;
        nodes.push({
          kind: "strong",
          children: convertInlines(strong.tokens ?? [], strong.text),
        });
        break;
      }
      case "em": {
        const em = token as Tokens.Em;
        nodes.push({
          kind: "em",
          children: convertInlines(em.tokens ?? [], em.text),
        });
        break;
      }
      case "del": {
        const del = token as Tokens.Del;
        nodes.push({
          kind: "del",
          children: convertInlines(del.tokens ?? [], del.text),
        });
        break;
      }
      case "codespan": {
        const code = token as Tokens.Codespan;
        nodes.push({ kind: "codespan", text: decodeInlineEntities(code.text) });
        break;
      }
      case "br":
        nodes.push({ kind: "br" });
        break;
      case "link": {
        const link = token as Tokens.Link;
        nodes.push({
          kind: "link",
          href: sanitizeLinkTooltip(link.href),
          title: link.title ?? null,
          children: convertInlines(link.tokens ?? [], link.text),
        });
        break;
      }
      case "image": {
        const img = token as Tokens.Image;
        nodes.push({
          kind: "image_placeholder",
          alt: img.text.trim(),
          title: img.title ?? null,
        });
        break;
      }
      case "html": {
        const html = token as Tokens.HTML;
        nodes.push({ kind: "raw_html", text: html.raw });
        break;
      }
      default: {
        const raw = typeof token.raw === "string" ? token.raw : "";
        if (raw.length > 0) {
          nodes.push({ kind: "text", text: raw });
        }
        break;
      }
    }
  }
  return nodes;
}

/** Filters dangerous schemes from link tooltips; links never navigate inside the webview. */
function sanitizeLinkTooltip(href: string | undefined): string | null {
  if (!href) return null;
  const trimmed = href.trim();
  if (trimmed.length === 0) return null;
  const schemeCheck = trimmed.replace(/[\s\u0000-\u001f]+/g, "").toLowerCase();
  if (
    schemeCheck.startsWith("javascript:") ||
    schemeCheck.startsWith("vbscript:") ||
    schemeCheck.startsWith("data:")
  ) {
    return null;
  }
  return trimmed;
}

function decodeInlineEntities(text: string): string {
  if (!text.includes("&")) return text;
  return text.replace(
    /&(amp|lt|gt|quot|apos|#39|#x27);/g,
    (match, name: string) => {
      switch (name) {
        case "amp":
          return "&";
        case "lt":
          return "<";
        case "gt":
          return ">";
        case "quot":
          return '"';
        case "apos":
        case "#39":
        case "#x27":
          return "'";
        default:
          return match;
      }
    },
  );
}

/** Unicode NFD + combining-mark strip + case fold matching `seeky-core::normalize::fold`. */
export function foldText(input: string): string {
  return input
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/ß/g, "ss")
    .replace(/æ/g, "ae")
    .replace(/œ/g, "oe")
    .replace(/ø/g, "o")
    .replace(/đ/g, "d")
    .replace(/ł/g, "l");
}

function foldChar(ch: string): string {
  return foldText(ch);
}

/**
 * Splits `text` into plain and highlighted segments using bounded folded term
 * matching (at most 8 terms, ≤ 64 chars each, zero regex compilation from user
 * input).
 */
export function splitFoldedHighlights(
  text: string,
  terms: readonly string[],
): HighlightSegment[] {
  if (text.length === 0 || terms.length === 0) {
    return text.length > 0 ? [{ text, highlighted: false }] : [];
  }

  const needles: string[] = [];
  for (const raw of terms.slice(0, MAX_MD_HIGHLIGHT_TERMS)) {
    const collapsed = raw.trim().replace(/\s+/g, " ");
    const truncated = Array.from(collapsed)
      .slice(0, MAX_MD_HIGHLIGHT_TERM_CHARS)
      .join("");
    const folded = foldText(truncated);
    if (folded.length > 0 && !needles.includes(folded)) {
      needles.push(folded);
    }
  }
  if (needles.length === 0) {
    return [{ text, highlighted: false }];
  }

  // Build folded string alongside original UTF-16 code-unit span per folded char.
  const chars = Array.from(text);
  const foldedChars: string[] = [];
  const origStart: number[] = [];
  const origEnd: number[] = [];

  let offset = 0;
  for (const ch of chars) {
    const start = offset;
    const end = offset + ch.length;
    offset = end;
    const mapped = foldChar(ch);
    for (const fc of mapped) {
      foldedChars.push(fc);
      origStart.push(start);
      origEnd.push(end);
    }
  }

  const foldedText = foldedChars.join("");
  if (foldedText.length === 0) {
    return [{ text, highlighted: false }];
  }

  const ranges: Array<[number, number]> = [];
  for (const needle of needles) {
    let cursor = 0;
    while (cursor <= foldedText.length - needle.length) {
      const idx = foldedText.indexOf(needle, cursor);
      if (idx === -1) break;
      const start = origStart[idx];
      const end = origEnd[idx + needle.length - 1];
      if (start !== undefined && end !== undefined && start < end) {
        ranges.push([start, end]);
      }
      cursor = idx + needle.length;
    }
  }

  if (ranges.length === 0) {
    return [{ text, highlighted: false }];
  }

  ranges.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const merged: Array<[number, number]> = [];
  for (const [start, end] of ranges) {
    const last = merged[merged.length - 1];
    if (last !== undefined && start <= last[1]) {
      last[1] = Math.max(last[1], end);
    } else {
      merged.push([start, end]);
    }
  }

  const segments: HighlightSegment[] = [];
  let cursor = 0;
  for (const [start, end] of merged) {
    if (start > cursor) {
      segments.push({ text: text.slice(cursor, start), highlighted: false });
    }
    segments.push({ text: text.slice(start, end), highlighted: true });
    cursor = end;
  }
  if (cursor < text.length) {
    segments.push({ text: text.slice(cursor), highlighted: false });
  }
  return segments;
}
