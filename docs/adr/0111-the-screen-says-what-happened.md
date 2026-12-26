# ADR-0111 — The screen says what happened

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029;
  same-model-family limitation; plan `2026-12-25-search-ranking`, step S5.1; corrected after the reading)
- **Date:** 2026-12-26
- **Amends / Supersedes:** changes
  [ADR-0045](0045-local-search-history.md) decision 3 (a search is no longer recorded after a time on the screen),
  [ADR-0082](0082-desktop-search-result-limit.md) (more rows on request; the setting stays, for the first rows),
  [ADR-0088](0088-markdown-and-html-preview.md) decisions 2 and 3 (a preview opens at the passage that matched, not at
  the first mark), and
  [ADR-0089](0089-structured-office-and-odf-preview.md) decision 3 (where an Office preview opens).
  The other decisions of these ADRs stay in force
- **Related:** [ADR-0012](0012-two-themes-minimal-ui-en-pt.md), [ADR-0015](0015-engine-first-architecture.md),
  [ADR-0027](0027-progressive-reranking-budget.md), [ADR-0084](0084-preview-rendering-boundary.md),
  [ADR-0106](0106-every-file-can-be-found.md), [ADR-0109](0109-the-words-of-a-query-are-read-once.md);
  [SPEC-0002](../specs/SPEC-0002-engine-api.md) (R30, R39, R67, R77 to R81),
  [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) §5.1, [SPEC-0011](../specs/SPEC-0011-snippet-engine.md) R30,
  [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) (R136 to R147 and the requirements that they change);
  plan [`2026-12-25-search-ranking`](../plans/2026-12-25-search-ranking/plan.md), Wave 5, and its
  [`findings.md`](../plans/2026-12-25-search-ranking/findings.md), G1 to G18 and A26

## Context

The audit of the screen found that it often says less than it knows, or something that is not so:

- A preview closes, or the selection jumps to another file, when the best passage of a document changes, because a row
  is known by its passage (G1, G2). Previews scroll back by themselves and ask for a page again (G3).
- Markdown, HTML, and Office previews open at the first marked word, not at the passage that matched (G4).
- A row never says why it is there. The "Relevance" percentage in the details is the position in the list (G5, G6).
- The line of text of a row is empty until the last stage, and stays empty for a code or a version number, because
  such a query ends before the stage that makes snippets (G7, G18).
- A date word or `ext:` in the text filters without a sign (G10). The filter bar shows what was typed, not what was
  applied, and an invalid value makes typing do nothing (G11).
- Old rows stay under a new text, and "No matches" stays over an empty box (G12). A search by meaning that is missing,
  partial, or failed is said only when the list is empty (G13).
- Enter after a live search starts it again (G14). No row can be seen beyond the limit of the setting (G15). The
  history keeps half-typed text (G16), and an old timer can search text that was held back (G17).

This serves the vision (a search engine that a person can trust and check) and ADR-0012 (a minimal screen): nothing
here adds a panel, a chart, or a badge of a model.

## Decision

The engine tells the screen what it needs to know; the screen keeps no rule of ranking or of filtering. The numbers of
requirements are those of SPEC-0014 unless another spec is named.

1. **A row is a document.** A row, the selection, the keyboard position, and the open preview are known by the
   document. A better passage changes what the row shows, not which row is selected. An open preview then asks for the
   new passage once. While a list is not yet final, a preview stays also when that list lacks its document. When a
   final list lacks the document, or the list is removed, its selection and its preview end.
2. **A preview scrolls when it opens and when its passage changes**, and at no other time: not after a status read, a
   new render, or a list with the same passage. It asks for each page, and for the marks of a page, once.
3. **Every preview opens at the passage that matched.** The place is found by the first 200 characters of the snippet
   of the row, compared without regard to case, accents, and runs of white space. Without that place the preview opens
   at the first mark, without a mark at the top. A Markdown preview reads the snippet with the same reader as the
   file, so that the signs of the syntax do not count. The HTML preview cannot be read by the screen, so the engine
   puts the anchor into the HTML. Where a sheet, a row, or a slide is known from the locator, it decides, as today.
4. **A row says why it is there**: which words of the query it has in its name, its folder, or its text, which it
   lacks, or that it was found by meaning. A row that only its name found, in a document whose text has a word of the
   query, shows a passage with that word; without such a passage it says so and shows no other text. When no file has
   any word, one line above the list says so. **No score or percentage of a result is shown**, also not in the details.
5. **Every list has its line of text.** The snippets are made in every list, also the first. The first list and the
   list after the search by meaning use the heuristic scorer, which needs no model and no second reading of the index:
   the passages are already read. The list after diversity and the reranked list use the scorer of the settings. So a
   code or a version number has snippets like any other word.
6. **A typed filter is a chip.** The engine names each filter that it read out of the text, with its kind, its value,
   and its place. The chip stands with the chips of the filter bar. Removing it removes that piece of the text and
   searches again. Words such as `hoje`, `ontem`, and `last week` become a chip too, and the tour says so.
7. **The filter bar shows what is applied.** A value is applied at once. An invalid value is explained at its field
   and is not applied, while the search goes on with the valid ones. A day of the filter bar is a day of the time zone
   of the computer.
8. **Old rows are marked as old**, from the first change of the text or of a filter until the first list of the new
   search. "No matches" leaves at once.
9. **Missing meaning is said above the results** as well as for an empty list, in one line: not ready, only part of
   the files, or it did not work. The engine says which.
10. **Enter keeps the finished list** of the same text, filters, and settings, unless a word of it counted by its start
    because the person was typing. It only writes the history then.
11. **"Show more"** stands below a final list that is as long as the setting asks for. The screen hides no row that the
    engine sends, so it searches again with the largest limit of the engine, 50.
12. **The history keeps finished searches only.** A search enters it when the person presses Enter or the Search
    button, repeats it from the history, or opens, previews, reveals, or copies from one of its results. Time alone
    records nothing. What an entry stores, how long it stays, and SPEC-0002-R50 to R59 do not change.
13. **An old timer starts nothing.** A change of the text, an empty text, and a text that is held back cancel every
    search that waits for its delay.

### Steps and requirements

| Step | Decision | Builds |
|---|---|---|
| S5.2 | 1 | R136; the changes of R19, R20, R28, R50 |
| S5.3 | 2 | R137; the changes of R117, R118, R120, R123 |
| S5.4 | 3 | R138, SPEC-0002-R81; the changes of SPEC-0002-R67 and of R115, R120, R121, R123 |
| S5.5 (after Wave 4) | 4 | R139, SPEC-0002-R79; the changes of R7 |
| S5.6 | 5 | R140, SPEC-0002-R80; the changes of SPEC-0002-R30 and R39, SPEC-0010 §5.1, SPEC-0011-R30 |
| S5.7 | 6 | R141, SPEC-0002-R77 |
| S5.8 | 7 | R142; the changes of R37 and R38 |
| S5.9 | 8 | R143; the changes of R22 and R25 |
| S5.10 | 9 | R144, SPEC-0002-R78; the changes of R25 and R134 |
| S5.11 | 10 | R145; the changes of R23 |
| S5.12 | 11 | R146; the changes of R113 |
| S5.13 | 12, 13 | R147; the changes of R23 and R75 |

## Consequences

- The result list, the selection, and the preview no longer depend on the order in which the stages find passages.
- Every list carries snippets, so each list is a little longer to build and to send. The heuristic scorer took 0.81 ms
  (p95) for 50 results in the report
  [`2026-11-29-snippets`](../benchmarks/results/2026-11-29-snippets/report.md), before ADR-0109 and on
  passages of at most 108 characters; those of a real index are longer. S5.6 measures S1 and S2 with and without it,
  and records the result.
- A query for a code or a version number now has snippets in its last list. Its results and their order do not change.
- A search update gets four optional parts: the typed filters, the state of the search by meaning, and, with S5.5,
  the words of the query and why each row is there. `Engine::search` and the v1 JSON shapes keep their form.
- `get_preview_html` gets one optional argument, the passage. It is text of a document and is never logged.
- A search that stays on the screen is no longer recorded. People who read a result in the list without acting on it
  find no entry in the history.
- A day of the filter bar was a day in UTC. A stored filter keeps its bounds; the screen shows each as the day that it
  stood for, except in time zones 12 hours or more east of UTC, where an old entry shows the next day.
- The HTML preview is a frame without scripts. When the marked words of the same passage change, it is loaded again,
  and it then shows the passage again.
- Nothing is indexed again. No setting, database table, or stored format changes.
- Forbidden: a score or a percentage of a result on the screen; a filter, a selection rule, or a count that the screen
  computes from the list; a search that enters the history by time.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep a row known by its passage and move the preview to the new row | Two rows of one document are not two results, and each stage would still rebuild the preview |
| Close the preview as soon as one list lacks the document | The first list has no search by meaning, so a document that meaning finds would close and be gone |
| Let the first row show the start of its passage until the snippet comes | The text would change under the eyes of the person, and it would mark no word; the heuristic scorer needs no model and no second reading |
| Raise the stage budget for codes so that they reach the snippet stage | Diversity would then reorder the answer of an exact search, and the first lists would still be empty |
| Find the passage in the HTML preview from the screen | The frame has no scripts and another origin, on purpose (ADR-0088) |
| Let the screen work out partial meaning from the coverage of the folders | A failure of one search is not in the coverage, and the rule would live in the screen |
| Load all 50 rows at once and hide some | The setting would no longer say how many rows the engine is asked for, and every search would pay for them |
| Keep a dwell time, but a longer one | No time tells a finished search from a pause between two words |

## Evidence / Revert

- Evidence: [`findings.md`](../plans/2026-12-25-search-ranking/findings.md), G1 to G18 and A26, and the code of the
  screen on the day of this decision.
- Revert: each decision has its own requirement and step, and can be taken back alone. Nothing that is stored depends
  on any of them.
