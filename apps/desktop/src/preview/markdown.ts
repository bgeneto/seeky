// Pure Markdown AST and folded highlight helpers for MarkdownPreview
// (SPEC-0014-R120, ADR-0088).
//
// Uses `marked.lexer()` only — never `marked.parse()` HTML strings and never
// raw HTML DOM injection. Raw HTML tokens stay plain text, remote images
// become alt-only placeholders, and GitHub Alerts / Obsidian Callouts are
// promoted to structured callout blocks.
import { marked, type Token, type Tokens } from "marked";
import type { Mark } from "../api/types.ts";

/** The bounds of a list of marks, as the engine sets them (R76). */
const MAX_MARKS = 64;
const MAX_MARK_CHARS = 64;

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

/**
 * The text that the preview shows for Markdown source, without the signs of its
 * syntax: the passage of a result is read with the reader of the file (R138).
 */
export function markdownText(source: string): string {
  return blocksText(parseMarkdownBlocks(source));
}

function blocksText(blocks: readonly MarkdownBlockNode[]): string {
  return blocks
    .map((block) => {
      switch (block.kind) {
        case "heading":
        case "paragraph":
          return inlinesText(block.children);
        case "code":
        case "raw_html":
          return block.text;
        case "blockquote":
          return blocksText(block.blocks);
        case "callout":
          return `${block.title} ${blocksText(block.blocks)}`;
        case "list":
          return block.items.map((item) => blocksText(item.blocks)).join(" ");
        case "table":
          return [block.header, ...block.rows]
            .flat()
            .map((cell) => inlinesText(cell.children))
            .join(" ");
        case "hr":
          return "";
      }
    })
    .join(" ");
}

function inlinesText(nodes: readonly MarkdownInlineNode[]): string {
  return nodes
    .map((node) => {
      switch (node.kind) {
        case "text":
        case "codespan":
        case "raw_html":
          return node.text;
        case "br":
          return " ";
        case "strong":
        case "em":
        case "del":
        case "link":
          return inlinesText(node.children);
        // Its label is written by the screen, not by the file.
        case "image_placeholder":
          return "";
      }
    })
    .join("");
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

/**
 * Case and accent fold of one character, like `seeky-core::normalize::fold`:
 * only Latin letters lose their accents.
 */
export function foldChar(ch: string): string {
  const parts = ch.normalize("NFD");
  return (/^[A-Za-z]/.test(parts) ? parts : ch)
    .toLowerCase()
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/ß/g, "ss")
    .replace(/æ/g, "ae")
    .replace(/œ/g, "oe")
    .replace(/ø/g, "o")
    .replace(/đ/g, "d")
    .replace(/ł/g, "l");
}

/** Thai to Khmer, kana, and Chinese characters: no spaces between words. */
const UNSPACED_RANGES: ReadonlyArray<readonly [number, number]> = [
  [0x0e00, 0x0eff],
  [0x0f00, 0x0fff],
  [0x1000, 0x109f],
  [0x1780, 0x17ff],
  [0x3005, 0x3006],
  [0x3040, 0x30ff],
  [0x31f0, 0x31ff],
  [0x3400, 0x4dbf],
  [0x4e00, 0x9fff],
  [0xf900, 0xfaff],
  [0xff66, 0xff9f],
  [0x20000, 0x3ffff],
];

type Word = {
  /** Its UTF-16 place in the text. */
  start: number;
  end: number;
  folded: string;
  /** A character of a script without spaces. */
  alone: boolean;
};

/** The words of a text: runs of letters and digits with combining marks. */
function words(text: string): Word[] {
  const found: Word[] = [];
  let at = 0;
  for (const ch of text) {
    const start = at;
    at += ch.length;
    const last = found[found.length - 1];
    const code = ch.codePointAt(0) ?? 0;
    if (code >= 0x300 && code <= 0x36f) {
      if (last !== undefined && last.end === start) last.end = at;
      continue;
    }
    // A constant class of characters; no pattern is built from input.
    if (!/[\p{Alphabetic}\p{N}]/u.test(ch)) continue;
    const alone =
      !/\p{N}/u.test(ch) &&
      UNSPACED_RANGES.some(([from, to]) => code >= from && code <= to);
    if (!alone && last !== undefined && last.end === start && !last.alone) {
      last.end = at;
      last.folded += foldChar(ch);
    } else {
      found.push({ start, end: at, folded: foldChar(ch), alone });
    }
  }
  return found;
}

/** The words of one mark after the first one. */
type Pattern = {
  rest: { folded: string; joined: boolean }[];
  start: boolean;
};

/**
 * Makes the function that splits a text into plain and marked segments, by the
 * rules of the engine's matcher (SPEC-0002-R76): whole words, the start of a
 * word where a mark says so, words in a row whatever stands between them, and
 * inside a run of a script without spaces. A mark is never a regular
 * expression.
 */
export function createMarker(
  marks: readonly Mark[],
): (text: string) => HighlightSegment[] {
  const byFirstWord = new Map<string, Pattern[]>();
  const starts: string[] = [];
  for (const mark of marks.slice(0, MAX_MARKS)) {
    if ([...mark.text].length > MAX_MARK_CHARS) continue;
    const [first, ...others] = words(mark.text);
    if (first === undefined) continue;
    if (others.length === 0 && mark.start) {
      starts.push(first.folded);
      continue;
    }
    let before = first.end;
    const rest = others.map((word) => {
      const joined = word.start === before;
      before = word.end;
      return { folded: word.folded, joined };
    });
    const patterns = byFirstWord.get(first.folded) ?? [];
    patterns.push({ rest, start: mark.start });
    byFirstWord.set(first.folded, patterns);
  }

  return (text) => {
    if (text.length === 0) return [];
    if (byFirstWord.size === 0 && starts.length === 0) {
      return [{ text, highlighted: false }];
    }
    const found = words(text);
    const ranges: [number, number][] = [];
    found.forEach((first, at) => {
      let end = starts.some((start) => first.folded.startsWith(start))
        ? first.end
        : 0;
      for (const pattern of byFirstWord.get(first.folded) ?? []) {
        const matches = pattern.rest.every((wanted, n) => {
          const before = found[at + n];
          const word = found[at + n + 1];
          if (word === undefined) return false;
          if (wanted.joined && before.end !== word.start) return false;
          return pattern.start && n + 1 === pattern.rest.length && !word.alone
            ? word.folded.startsWith(wanted.folded)
            : word.folded === wanted.folded;
        });
        if (matches) end = Math.max(end, found[at + pattern.rest.length].end);
      }
      if (end === 0) return;
      const last = ranges[ranges.length - 1];
      if (last !== undefined && first.start <= last[1]) {
        last[1] = Math.max(last[1], end);
      } else {
        ranges.push([first.start, end]);
      }
    });

    const segments: HighlightSegment[] = [];
    let cursor = 0;
    for (const [start, end] of ranges) {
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
  };
}
