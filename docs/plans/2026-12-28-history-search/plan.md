# Search in the history

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-28
- **Updated:** 2026-12-28
- **Branch:** `plan/2026-12-28-history-search`
- **Records:** SPEC-0014 (R158)

## Current state

- **Next:** nothing in the code. The pull request waits for its review and merge; the check in the application is in the maintainer queue.
- **Work in progress:** none.
- **Verify before continuing:** `npm run test:unit` in `apps/desktop`
- **Notes for the next agent:** this goes into 0.8.0 (D1), so the test of the maintainer needs a build of `main` that has it.

## Context and goal

The history keeps up to 1,000 searches, and its list shows about six at a time. The maintainer asked for a search with partial match, below the list, that
shows only when more than 10 searches are saved.

## Scope and non-scope

- In scope: the field, the filter, the keyboard, and the texts in en and pt.
- Not in scope: search by date or by filter, tolerance of typing errors, and suggestions from the history in the main field (R72 forbids them).

## Approach and rejected alternatives

`list_search_history` already returns every entry, so a pure function in `historyList.ts` filters them in the window. An entry stays when its query contains
every word of the text, in any order, as a part of a word too, without case and Latin accents. The list keeps the order of the engine and a fixed height, so
that the field below it does not move while the user types.

| Rejected | Why |
|---|---|
| A command that searches in the engine | At most 1,000 short texts, which the window already has |
| Semantic or fuzzy match | It would show entries without the typed text, and the user could not see why |
| Order by relevance | The newest first is what the list always means (R72) |

## Waves

### Wave 1 — The field

- [x] S1.1 The filter, the field, SPEC-0014-R158, the changelog, and the manual check in the queue
- [x] S1.2 The findings of the review, and the changelog of 0.8.0 (D1)

**Acceptance:** no field with 10 entries, a field with 11; parts of words in any order find the entry; the keyboard alone is enough.
**Tests:** `history_search_matches_parts_of_words_in_any_order`, `history_search_shows_only_above_ten_entries`, `history_search_filters_the_list_without_the_engine`, `history_search_works_from_the_keyboard`, `deleting_a_match_keeps_the_history_search_usable`, `a_new_entry_brings_back_an_empty_history_search`, `escape_of_a_composition_keeps_the_history_open`.

## Affected files and modules

- `apps/desktop/src/search/historyList.ts`, `apps/desktop/src/search/HistoryDisclosure.tsx`, `apps/desktop/src/App.css`, the two catalogs, `apps/desktop/tests/unit/history-view.test.ts`
- `apps/desktop/tests/unit/search-a11y.test.ts` (the list of fields that paint their own focus ring)
- `docs/`: SPEC-0014, its index, `maintainer-queue.md`, this folder; `CHANGELOG.md`

**Public contracts (AGENTS.md §4.2):** none. No command, stored format, or setting changes.

## Risks and rollback

The text of the field stays in the memory of the window and is discarded when the list closes. Rollback: revert the commit.

## Open questions

None.

## Decisions

### D1 — This goes into 0.8.0 (2026-12-28)

- By: maintainer (bgeneto), in chat. The entry of the changelog is under 0.8.0.

## Log

- 2026-12-28 — llm:claude-opus-5-6 — plan written, from a request of the maintainer.
- 2026-12-28 — llm:claude-opus-5-6 — S1.1 landed with its tests. The component was looked at in a browser with invented entries, not in the application.
- 2026-12-28 — llm:claude-opus-5-6 — S1.2 done. A review by a separate agent of the same model family found nothing blocking. Fixed: the old text came back
  with the 11th entry, Escape of a composition closed the list, the selected row could be out of view, and two texts for screen readers.
