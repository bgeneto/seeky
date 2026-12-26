# ADR-0112 — Equal passages take one place, one document at most eight, and a search for common words reads the newest

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family
  limitation)
- **Date:** 2026-12-26
- **Amends / Supersedes:** changes [ADR-0110](0110-one-relevance-score.md) decision 7 (the depths of the text and of
  the meaning count places, not passages) and, for a search for common words only, its decisions 2 and 3 (what the
  counts of a word read); [ADR-0104](0104-function-words-leave-the-full-text-query.md) and
  [ADR-0070](0070-query-time-high-df-lexical-pruning.md) (such a search reads the newest passages, not all). The other
  decisions of these ADRs stay in force
- **Related:** SPEC-0002, SPEC-0010 (R94, R95); plan
  [`2026-12-25-search-ranking`](../plans/2026-12-25-search-ranking/plan.md), Wave 6, steps S6.5 and S6.7; findings D6
  and D8

## Context

The full text and the search by meaning each give their best 200 passages, and only these passages can be ranked. Two
kinds of passages use up these places and bring nothing new:

- passages with the same text, as in copies, templates, and repeated headers: they take 7 to 9 % of the places
  (median), and 20 to 23 % at the 90th percentile;
- the many passages of one long file, which can push every passage of another file out of the list.

19 % of 597,600 vectors are equal to another one ([evidence](../plans/2026-12-25-search-ranking/evidence.md), section
7). A document that does not reach the list cannot be found, however good the rest of the order is. How many places
one long file takes was not measured.

A second waste is time. A query with only words that very many passages have (`de`, `the`, `para que`) reads all of
these passages, because ADR-0104 leaves out common words only when another word is there. It took about 400 ms on the
private copy (finding D8). The words are in so many passages that their weight says little.

Vision: P4 (the cost is measured), P7.

## Decision

1. **Which lists.** The list of the full text and the list by meaning, each by itself, in every emission. The list of
   the names holds each file once already.

2. **A depth counts places.** `candidate.lexical` and `candidate.dense` stay 200, and count places. Each of the two
   retrievers is asked for twice its depth.

3. **The cut.** The list is read in its order, after the filters and the length calibration, with the files that have
   a code of the query first (SPEC-0010-R88). For each passage:
   1. when a passage with the same recorded `text_hash` is kept already, the passage joins its place: it is kept and
      takes no place of its own;
   2. else, when its file holds `candidate.passages_per_document` places already, it is cut;
   3. else, when the list holds as many places as its depth, it is cut; later passages can still join a place;
   4. else it takes a new place.

   A passage without a `text_hash` is equal to none.

4. **No document leaves a list because another one has its text.** All passages of one place stay candidates, each
   with its own file, name, and score. So the second of two documents with one equal page is still found, and the
   copies of a document are still joined as before (SPEC-0010-R76). In the fusion by positions the passages of one
   place have the rank of the place; the score of ADR-0110 reads no rank.

5. **The limit of one document** is the new value `candidate.passages_per_document`, start value 8, the number that
   the document layer keeps for one document (`document.passages_per_document`). It is not fitted.

6. **What every list cut is no candidate.** A passage that one list cut and another kept is a candidate, and keeps the
   cosine that the search by meaning gave it. What is no candidate has no score and is not shown. Its document is
   ranked only when the document, or a copy of it, has another candidate; then the passage still belongs to it: the
   counts of the whole file and the codes of the file read all its passages.

7. **Exact searches.** With a quoted phrase or a strict operator (`+`, `-`, `AND`, `OR`) the limit of one document
   does not act, so that the passage with the phrase is not cut. Equal passages still share a place.

8. **What is said.** A search says that a cap was reached when a retriever returned twice its depth, or when a list
   holds as many places as its depth. The limit of one document says nothing, here and in the document layer: its
   document is in the list.

9. **Configuration.** `candidate.passages_per_document` is a whole number. 0 switches both rules off and asks for the
   depth alone: the order of before, for comparisons. `RankingConfig` gets `version` 4. No application settings file
   holds a `RankingConfig`, so an old one loads as before. The rules hold with the fusion of today and with the score
   of ADR-0110. The step comes after S4.6, whose version is 3.

10. **Common words only.** When every word that the full text searches is one that ADR-0070 or ADR-0104 leaves out of
    a longer query, the full text reads only the 20,000 passages that were stored last among those that have one of
    the words and pass the filters, and says that a cap was reached when there are more. The names are searched as
    before. Quotes and strict operators are not this case. The 20,000 is a constant beside the limits of ADR-0104. The
    counts of ADR-0110 come from the passages that were read; a candidate that was not read is counted by the matcher
    of the highlights. No word of such a search counts as searched in the whole text.

## Consequences

- Results change for searches whose lists hold equal passages, or more than eight passages of one file. The golden
  files are captured again, the hash of the configuration changes, so earlier measurements expire (ADR-0105), and the
  gates Q2, Q3, and S1 to S5 are measured.
- A list can hold up to twice as many passages as today. The vector index rescores more of them, and more passages can
  be read for the candidates. The step measures what this costs.
- A list can end with fewer places than its depth, when one long file has most of the passages that were asked for.
- The files and hashes of the passages of each list are read once more, in one statement.
- A search for common words only shows passages of files that were indexed last, not the best of all. A word in half
  of the passages or more (the name of a company), searched alone, finds an older file only by its name or by meaning.
- Nothing is indexed again, and no schema changes.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| A larger depth | Costs reading for every passage; a long file or a repeated text fills it too |
| Nothing | Equal passages keep 7 to 9 % of the places, 20 to 23 % at the 90th percentile |
| Keep only one of the equal passages | A file whose only match is a text that another file has would disappear |
| Read all passages for common words, as today | 400 ms for an order that says nothing |
| Answer common words with names only | A person who types `de` sees no text at all while typing the next word |
| Share a place only inside one document | Copies and templates are different files: that repetition would stay |

## Evidence / Revert

- [`evidence.md`](../plans/2026-12-25-search-ranking/evidence.md), section 7; finding D6 of the plan. The report of
  the wave comes with its gates.
- Revert: `candidate.passages_per_document = 0`.