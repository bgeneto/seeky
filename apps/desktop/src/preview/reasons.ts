// Why a preview scrolls and why it asks again (SPEC-0014-R137). The reasons are
// values: the document, the passage, the view, the page, the width, and the
// marks. A new object, a new render, or a status read is no reason.
import { createContext, useContext, useEffect, useRef, useState } from "react";
import type { HitSnippet, Mark, SearchHit } from "../api/types.ts";
import { isFileOnly } from "../search/noText.ts";
import { marksKey } from "./pages.ts";
import { showPlace } from "./passage.ts";

/** The passage that a preview shows, and what is known of its place. */
export type Passage = {
  docId: string;
  chunkId: number;
  page: number | null;
  snippet: HitSnippet | null;
  /** The line of text of the row. */
  text: string;
  /** The snippet is here, or no list will bring it. */
  known: boolean;
};

/**
 * The passage to show after a list. It stays, with its page and its place,
 * while the row has the same passage; a new one takes over when it is known.
 */
export function followPassage(
  held: Passage | null,
  hit: SearchHit,
  snippet: HitSnippet | null,
  searching: boolean,
): Passage {
  const here: Passage = {
    docId: hit.doc_id,
    chunkId: hit.chunk_id,
    page: hit.page,
    snippet,
    text: hit.snippet,
    known: snippet !== null || !searching || isFileOnly(hit),
  };
  if (held === null || held.docId !== here.docId) return here;
  if (held.chunkId !== here.chunkId) return here.known ? here : held;
  if (!held.known) return here.known ? here : held;
  // Its text can come after the search ended without one.
  return held.text === "" && here.text !== ""
    ? { ...held, text: here.text }
    : held;
}

/** The marks that the HTML preview was last asked with. */
export type SentMarks = {
  passage: string;
  key: string;
  marks: readonly Mark[];
};

/**
 * The HTML preview cannot be changed from the screen, so it is asked again for
 * another passage, or for other marks of a final list.
 */
export function marksToSend(
  sent: SentMarks | null,
  passage: string,
  marks: readonly Mark[],
  final: boolean,
): SentMarks {
  const key = marksKey(marks);
  if (sent !== null && sent.passage === passage) {
    if (!final || sent.key === key) return sent;
  }
  return { passage, key, marks };
}

/** The reply for one value of a request; `value` is null when it failed. */
export type Answer<T> = { key: string; value: T | null };

/** The last request of each kind, and its reply. */
export type LastRequests = Map<
  string,
  { key: string; reply: Promise<unknown> }
>;

/**
 * The preview pane keeps them, so that a view that the person opens again does
 * not ask again. A preview outside a pane keeps its own.
 */
export const Requests = createContext<LastRequests | null>(null);

/**
 * Asks once for each value of `key`, and not at all for null. Returns the reply
 * for the present key, or null while there is none. `failed` is called with a
 * failed reply, in the same render.
 */
export function useAnswer<T>(
  kind: string,
  key: string | null,
  ask: () => Promise<T | null>,
  failed?: () => void,
): Answer<T> | null {
  const [answer, setAnswer] = useState<Answer<T> | null>(null);
  const pane = useContext(Requests);
  const own = useRef<LastRequests>(new Map());
  const latest = useRef({ ask, failed });
  latest.current = { ask, failed };

  useEffect(() => {
    if (key === null) return;
    // The same value as the last time waits for the same reply.
    const requests = pane ?? own.current;
    let request = requests.get(kind);
    if (request?.key !== key) {
      request = { key, reply: latest.current.ask().catch(() => null) };
      requests.set(kind, request);
    }
    let active = true;
    // Every request of one kind has replies of one type.
    void (request.reply as Promise<T | null>).then((value) => {
      if (!active) return;
      setAnswer((last) => (last?.key === key ? last : { key, value }));
      if (value === null) latest.current.failed?.();
    });
    return () => {
      active = false;
    };
  }, [kind, key, pane]);

  return answer !== null && answer.key === key ? answer : null;
}

/**
 * Scrolls the content of a preview once for each `reason`, and once when the
 * content is new. A null reason means that the content is not there yet.
 * `find` gives the place to show, or null for the top.
 */
export function usePassageScroll<E extends HTMLElement>(
  reason: string | null,
  find: (content: E) => Element | Range | null,
) {
  const content = useRef<E>(null);
  const done = useRef<{ reason: string; content: E } | null>(null);

  useEffect(() => {
    const element = content.current;
    if (reason === null || element === null) return;
    const last = done.current;
    if (last !== null && last.reason === reason && last.content === element) {
      return;
    }
    done.current = { reason, content: element };
    const place = find(element);
    if (place !== null) {
      showPlace(place);
    } else if (last?.content === element) {
      // Another passage without a place in what is shown: the top.
      (element.firstElementChild ?? element).scrollIntoView?.({
        block: "start",
      });
    }
  });

  return content;
}
