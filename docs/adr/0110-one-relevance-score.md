# ADR-0110 — One relevance score

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029;
  same-model-family limitation; plan `2026-12-25-search-ranking`, step S4.1; corrected after the reading)
- **Date:** 2026-12-26
- **Amends / Supersedes:** supersedes [ADR-0054](0054-query-class-weighted-fusion-default.md) (weights by type of
  query), [ADR-0086](0086-filename-digit-terms-and-navigational-rerun.md) decision 2 (the `Navigational` row), and, in
  the application, the fusion by positions of [ADR-0003](0003-hybrid-retrieval-rrf.md); changes
  [ADR-0013](0013-hierarchical-multilingual-retrieval.md) (a document is worth its best candidate),
  [ADR-0035](0035-fusion-default.md) (decision 3: decisions 13 and 14 below are the conditions for this default),
  [ADR-0046](0046-bm25-parameters-with-the-query.md) (`b` also divides the counts of the score; `k1` only selects the
  candidates by text), [ADR-0070](0070-query-time-high-df-lexical-pruning.md) and
  [ADR-0104](0104-function-words-leave-the-full-text-query.md) (a word that a limit leaves out still counts in the
  candidates that have it), [ADR-0081](0081-rerank-reaggregation-s6-budget-and-ocr-context.md) decision 2 (the reranker
  adds to the score), [ADR-0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md) decisions 3 and 7
  (identifier clause, class weights), [ADR-0106](0106-every-file-can-be-found.md) decision 1 (no second count for a
  name, no fixed place among reranked documents), and [ADR-0109](0109-the-words-of-a-query-are-read-once.md) decision 8
  (a code is no longer required in the text; and the digits of a date such as `2024-03-15` make no code, as those of a
  year do not: SPEC-0010-R83, so since Wave 3). The other decisions of these ADRs stay in force. Everything else that
  this ADR changes stays as it is until step S4.11
- **Changed by:** [ADR-0112](0112-equal-passages-take-one-place.md) (decision 7: a depth counts places; decisions 2 and 3:
  what a search for common words only counts)
- **Related:** [ADR-0105](0105-a-measurement-names-what-it-measured-and-expires.md); SPEC-0002, SPEC-0005, SPEC-0006,
  SPEC-0010, SPEC-0014; plan [`2026-12-25-search-ranking`](../plans/2026-12-25-search-ranking/plan.md), Wave 4

## Context

The order of today is made in steps. Three lists (text, meaning, names) are joined by their positions, with weights that
depend on the type that a rule gives the query. A document layer then adds signals of its own, and the reranker, when it
is on, replaces the order. The measurements of the plan
([`evidence.md`](../plans/2026-12-25-search-ranking/evidence.md), sections 2 to 4) show what this costs:

- One more `de` or a fourth word changes the type of a query, and with it the weights.
- A position says nothing about how good a match is. A passage with one of four words can stand before one with all
  four.
- A name counts for little when the query is a question, so a file is not found by the words of its name.
- With the score of this ADR, computed in the lab and given to the engine, the mean reciprocal rank of ten kinds of
  search over a copy of a real index was 65.9, against 31.8 today. The searches were made from words of the files that
  they look for, which favours words over meaning. So the values are fitted and judged on other questions (decisions 13
  and 14).

Vision: P5 (no language gets worse silently), P4 (the cost is measured), P7 (the values are fitted and tested on data),
P8 (no constant of a model).

## Decision

1. **One score orders every query.** The type of a query (SPEC-0010-R19) changes no weight and no order. It only says
   how long a search may take and whether the reranker may run.

2. **The words and their weights.** The words are the concepts of the query (SPEC-0010-R78), with no second rule: a
   function word is one only where R78 and R81 make it one, and an excluded term is none. The end of a word that is
   being typed counts like a form. A concept `k` has the weight `w_k = ln(1 + (N − n + 0.5) / (n + 0.5))`, with:

   | The word | `N` | `n` |
   |---|---|---|
   | some passage has it | passages of the text index | passages that have one of its forms |
   | only names or folders have it | files of the table of names | files whose name or folders have it |
   | a limit of ADR-0070 or ADR-0104 left it out of the search | passages of the text index | the share of that limit (0.1 for a function word, 0.5 for any other) times `N` |
   | no file has it | it takes no part: it is in no sum and not in the cover | |

   Filters do not change `N` and `n`.

3. **The evidence.** For each candidate and each concept:

   | Symbol | What is counted | Comes from |
   |---|---|---|
   | `p` | places of the word in the passage | the one pass of the full text (SPEC-0006-R73); for a word that a limit left out, the matcher of `seeky-core` over the text of the candidate |
   | `n_name` | words of the file name, without its extension, that have it | the table of names, in memory |
   | `n_folder` | folders below the registered folder that have it | the same |
   | `d` | places in all passages of the file | the rows of the pass, summed over the passages of the file; 0 for a word that a limit left out |

   One word of a name counts once for a concept, also when several of its pieces match. A form of several tokens in a
   row counts once for the row. A folder counts once. A path that R83 calls a code and that matches counts once in the
   name. The extension is one more word of the name only when the query has it as a word (plan step S3.7). A file
   without a passage has `p = d = 0`.

4. **Lengths.** A count is divided by `L = 1 − b + b · length / average`, with `b = length.bm25_b` (0.75), and `L = 1`
   when the average is 0.

   | Count | Length | Average |
   |---|---|---|
   | `p` | tokens of the passage in the text index; the average for a passage that the pass did not match | tokens of all passages divided by their number |
   | `n_name` | words of the name | words of all names divided by the number of files |
   | `n_folder` | none | none |
   | `d` | passages of the file | passages of the index divided by the files that have one |

   No new column and no schema change. The number of passages of a file is the measure of its length, because the index
   stores no number of words of a document.

5. **The formula.**

   ```text
   y       = d / L_document
   x       = p / L_passage + 40 · n_name / L_name + 3 · n_folder + 0.1 · y
   has     = 1 when p + n_name + n_folder > 0, else y / (y + 1.2)
   text    = ( Σ w · x / (x + 0.3)  /  Σ w )²                                  0 when Σ w = 0
   cover   = largest Σ w · has / Σ w among the candidates of this list         0 when Σ w = 0
   a       = the smaller of 0.8 and 0.1 + 3 · (1 − cover)
   meaning = 0.5 · (cosine − lowest) / the larger of (highest − lowest) and u
   score   = a · meaning + (1 − a) · text
   ```

   The sums run over the concepts, and their terms are added in the byte order of the first form of each concept, so
   that the order of the words of a query changes no bit. `lowest` and `highest` are the cosines of the list by meaning.
   `u` is the usual difference of the model (decision 11), and 0 without it. When the divisor is 0, `meaning = 0`.
   `text`, `meaning`, `score`, and `cover` are numbers from 0 to 1, computed in `f64`, by one pure function.

   In words: one more of the words is worth more than any repetition of the others, for up to four words of the same
   rarity in a passage of the average length. When some candidate has all words, text decides (90 %). The more of the
   words all candidates lack, the more meaning weighs, up to 80 %. When none has any, meaning alone gives the order.

6. **The cases without a value.**

   | Case | Rule |
   |---|---|
   | The candidate has no vector: a file without text, or a passage that still waits | `score = text` |
   | It has a vector and is not in the list by meaning | `meaning = 0` |
   | No candidate has any of the words | `cover = 0` and `text = 0`: meaning orders |
   | There is no list by meaning (no model, switched off, failed, or the quick list) | `score = text` |
   | A filter or a small index cuts the list by meaning short | the divisor is never smaller than `u` |
   | The manifest of the model has no `u` | the divisor is `highest − lowest` |
   | The names are not available (SPEC-0010-R77) | `n_name = n_folder = 0`, and `L_document = 1` |
   | The full text is not available | `p = d = 0`, and the weights are those of names and folders |

   Whether a candidate outside the list has a vector is asked of the vector index once for all of them.

7. **Candidates and documents.** The candidates stay: the best 200 passages by text (SPEC-0006-R73), 200 by meaning, and
   40 names. Each candidate of one source gets the evidence of the others. A passage that only the meaning found gets
   its counts from the pass, the names, and the matcher. The index is not read once per candidate. A document, and a
   group of copies, is worth its best candidate; its other passages add nothing. `passages_per_document` (8) passages
   are kept for the snippet and the preview. The factor for repeated text (SPEC-0010-R32) multiplies the score of a
   passage before the document takes its best.

   What it costs: the pass is the search by text itself (prototype: median 5.1 ms, p95 32 ms; as built in Wave 3 it was
   not slower than the function of FTS5 that it replaced). Its p95 alone is at the limit of S1 (30 ms), so S1 is at
   risk, as it is today. The names are in memory
   and read again after a commit (59 to 69 ms for 39,563 files). One new statement reads the passage IDs of all
   candidate files. That statement, the matcher, and the score are not timed in the engine; the gates of the wave do it
   (S1 30 ms, S2 120 ms).

8. **Files that have a code of the query come first.** A file has a code (SPEC-0010-R83) when a passage of it, its
   name, or a folder of it has one of the forms. The order is: the number of the codes of the query that the file has
   (most first), then the score, then decision 9. A code that no candidate file has changes nothing. So that these files
   are among the candidates, the cut of the 200 passages and of the 40 names takes those with more codes first. The
   search by text no longer requires the code: the others stay, below. No limit leaves out a code (SPEC-0010-R63), so
   every passage that has one is known. A quoted phrase chooses which passage of a document is shown, not the place of
   the document. Diversity (SPEC-0010-R51, off by default) reorders only files with the same number of codes.

9. **Equal scores.** Scores are compared as computed, never rounded. Equal scores: the newer file first (modification
   time), then the better path (fewest folders, then shortest relative path, then its byte order), then the full path in
   byte order, then, inside one file, the start, the end, and the number of the passage. No hash and no identifier of
   the database decides the order of a list that the person sees.

10. **The quick list** has the same score without meaning, over the candidates by text and by name, puts the code files
    first, and joins copies like the final list. It stays within S1.

11. **The usual difference of meaning** of a model, `u`, is an optional field of its manifest, `usual_cosine_range`
    (finite, above 0, at most 2). `seeky-bench` measures it as the median, over the `dev` questions of `sdc-desk`, of
    `highest − lowest` of a full list of 200. A build before this field refuses a manifest that has it (SPEC-0005-R1
    rejects unknown fields). So the field enters only a manifest that a build which reads it pins, SPEC-0005 names it
    before step S4.5, and the maintainer publishes the changed asset (AGENTS §4.5). The `revision` of the model stays,
    because its vectors do: a new one would make every vector again. Without the field the rule is off, and so it is in
    an installation that has not fetched the changed manifest.

12. **With the reranker on, its result is added to the score.** For each document that it reads,
    `final = score + weight · r`, where `r` is the highest probability of its read passages: the output of a manifest
    with `sigmoid`, or `1 / (1 + e^−z)` of the logit `z` of a manifest with `none`, times the factor of SPEC-0010-R36.
    The other results keep `score`, so one of them may stay above. Code files stay first. The weight (`rerank.weight`)
    is fitted on `dev` from 0.1, 0.2, 0.35, and 0.5. A file without text is not read and keeps its score. Whether the
    reranker is on by default is decided in Wave 7.

13. **The fit (step S4.8).** The grid of the appendix is written down before it runs. It is fitted on the `dev`
    questions of `sdc-desk-v1` with nDCG@10, the mean of the kinds of question. A setting passes when, on every kind
    with at least 50 distinct questions, it loses no more than gate Q2 against the order of today; *conceptual*
    questions lose at most 2 points; and questions in another language are not below today. Among the settings that pass
    and lie within 1 point of the best of them, the one in the middle is taken, not the best one: for each value of the
    grid the median position among these settings is taken, and the setting with the smallest sum of distances to these
    positions, in steps of the grid, wins; then the one with the higher nDCG@10. When no setting passes, the default
    does not change before Wave 9 of the plan.

14. **The proof (step S4.12).** The report has `sdc-desk` `test`, read once, the old sets, the desk check, the gates,
    and 30 blind pairs of lists that the maintainer judges. When the pairs disagree with the numbers, the default does
    not change and the plan returns to the maintainer.

15. **Configuration and compatibility.** `RankingConfig` gets a section `score` (`enabled`, `saturation`, `name_weight`,
    `folder_weight`, `document_weight`, `text_power`, `meaning_height`, `share_min`, `share_slope`, `share_max`,
    `cover_saturation`), and step S4.10 adds `rerank.weight`. `version` becomes 3 with the first step that changes the
    shape (S4.6) and stays 3 for the wave. Until step S4.11 `score.enabled` is false and only the tools turn it on. From
    S4.11 the score is the only order, `score.enabled` leaves, and so do `fusion` (the four strategies, `k`, the
    weights, and the table by type), `document.enabled`, `document.topk_k`, `document.weights`,
    `document.absolute_title_signal`, `document.order_non_reranked_by_document_score`, `length.reference_tokens`,
    `length.prior_gamma`, `query.identifier_context`, and `query.class_rules.conceptual_min_terms` with the class
    `conceptual` (its queries are `mixed`, which has the same time budget). The tools refuse a document of version 2 by
    its version, and a removed knob by its name. No ranking configuration is saved by the application: its only setting
    of this kind, `search.reranking_enabled`, stays, so an old settings file loads as before. No database changes.

16. **The parts of the score are reported, and nothing is called weak.** The diagnostics carry `cover`, `a`, the highest
    and lowest cosine of the list, `u`, and the parts of each result. There is no rule today for a list without a good
    answer, and this ADR sets no threshold: none is measured. `cover = 0` means that no candidate has a word of the
    query. A later rule reads `cover` and the highest cosine, and takes its thresholds from the data of step S4.8.

## Consequences

- The order changes for most queries. The version of the pipeline rises (ADR-0105), the golden files and the baseline of
  the CI are captured again (step S4.11), and the gates Q1 to Q4, Q7, S1, S2, S3, S6, R1, and R2 are measured.
- People know the order of today. In the lab, for 69 searches of the history, half of the first ten results stayed, and
  the first one in 51 %.
- Two identical queries of different types now give the same order.
- A filter for one file, or a small index, leaves meaning a small weight when the model has `u`, and the full weight of
  its list when it has not.
- A word that a limit left out has an estimated `n`, at its lowest possible value, so its weight is at most a little too
  high. It has no evidence of the whole document.
- The cut of the candidates at 200 and 40 keeps its own order for equal scores (the passage ID in the full text, then
  the title and the file ID in the names). Which of two equal candidates at the edge of the cut is read can differ
  between two indexes of the same files.
- The score shown in the answer is still scaled inside its own list (SPEC-0002), so it says nothing about how good the
  best result is.
- A file with a code stands above every file without it, also when the other file is a much better match of the words.
- `text` goes up to 1 and `meaning` up to 0.5, and a file without a vector is worth its `text`. So of two files that have
  the words equally well, the one without text, or whose passages still wait for their vectors, stands before the one
  with a vector when `text` is above 0.5: at `a` = 0.1, a name that has all words gives 0.98 to the one and 0.88 to 0.93
  to the other. Its meaning is unknown, and a lower value would put files without text below every passage that only
  meaning found. The kinds of question in the fit and in the proof show both sides.
- The fit is on synthetic searches. The guards, the middle of the flat area, and the blind pairs are the check.
- A visual channel (ADR-0023) would need its own scaling inside its own list before it enters. It is not designed here.

## Alternatives considered

| Alternative | Why not |
|---|---|
| Repair the table of weights (`de` does not count, other weights) | The case of `de` recovers (30 → 65 % in the first ten), four real words do not (44 %, against 75 % with equal weights). Every set asks for other weights |
| A fixed share for meaning | With 0.3, questions in another language lose 12.1 points; with 0.5 the average falls from +28.1 to +23.1 |
| Trust meaning alone when few words match | *Conceptual* fell from 43.5 to 36.8, and none of 720 settings brought it within 2 points |
| Saturation 1.2, the usual one of BM25 | *Conceptual* −2.5, average 1.4 points lower; repetition beats one more word |
| Join by positions with equal weights | It loses how strong a match is |
| Let the reranker decide the order | 65.9 → 56.2; added with a weight it gives 64.7 |
| A learned ranking model | Needs judgments that do not exist; a model for one corpus |
| Another full-text engine | The function inside FTS5 gives the evidence in 5 ms median |
| Word stems in the index, or more candidates | A new index for everybody; 200, 200, and 40 were enough |

## Evidence / Revert

- Evidence: [`evidence.md`](../plans/2026-12-25-search-ranking/evidence.md), sections 2 to 4, 6, and 8. 1,296 settings
  were tried in the lab; 911 are within 1 point of the best average, and 410 keep every guard. The report of step S4.12
  is the proof of the fitted values.
- Revert: until step S4.11, `score.enabled` false is the order of today. After it, the pull request of the wave is
  reverted. Nothing in the index or the settings changes.

## Appendix: the grid of step S4.8

| Value | Grid | Start |
|---|---|---|
| `saturation` | 0.2, 0.3, 0.5, 0.8 | 0.3 |
| `name_weight` | 10, 20, 40, 80 | 40 |
| `folder_weight` | 1, 3, 6 | 3 |
| `document_weight` | 0, 0.05, 0.1, 0.2 | 0.1 |
| `text_power` | 1, 2 | 2 |
| `share_min` | 0.1, 0.2 | 0.1 |
| `share_slope` | 2, 3, 4 | 3 |
| `share_max` | 0.6, 0.8, 0.9 | 0.8 |
| `meaning_height` | 0.5, 0.7 | 0.5 |
| The full text | with and without the limits of ADR-0070 and ADR-0104 | with |

These are 27,648 settings. `b` (0.75) and `cover_saturation` (1.2) are not fitted.
