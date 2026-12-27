# Decisions that rest on a measurement

A number is valid only as long as the search, the corpus, and the kinds of questions are those that it
measured ([ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md), decision 6).
This table says which decisions still have a valid number behind them.

**An expired number does not switch a decision off.** The decision stays in force until it is measured
again. But nobody may use the number as a reason for a new decision, as a baseline, or to say how
good Seeky is.

| State | Meaning |
|---|---|
| not affected | The measurement did not run the ranking, and what it did run has not changed |
| expired | The search, the corpus, or the kinds of questions are no longer those of the measurement |
| replaced | A later ADR decides it |

A decision with two measurements has a state for each.

Two searches are named below. The **first search** is the one of the prototype. The application left it
when the search sessions came (SPEC-0002 v2), but `seeky-bench` still measured it whenever a
configuration had no `ranking` section. The **application of a day** is the ranking that a user had on
that day.

The old sets are parts of one another: `sdc-v1` has 322 questions about documents, `sdc-v2` has 226 of
them, and `sdc-v3` has 168 of those. None has code beside the documents, data files, files without
text, or a question with singular and plural swapped.

## Order of the results, and what goes into the index

State at the end of the plan [`2026-12-25-search-ranking`](../plans/2026-12-25-search-ranking/plan.md). Steps are
those of this plan.

| ADR | What it decides | What was measured | State | Measured again |
|---|---|---|---|---|
| [0027](../adr/0027-progressive-reranking-budget.md), [0081](../adr/0081-rerank-reaggregation-s6-budget-and-ocr-context.md) | The reranker is optional. It reads 10 documents, 512 tokens each | Application of 2026-12-07; 40 to 168 questions of the old sets. Its time for 10 documents was measured apart | measured again with the score of 0110, and answered by [0119](../adr/0119-the-reranker-stays-off-by-default.md): off by default | [Wave 7](results/2026-12-26-search-wave-7/report.md) |
| [0030](../adr/0030-lexical-engine-and-analyzer.md) | The text index ignores accents and does not reduce words to a stem | The text index alone; 40 questions. None had singular and plural swapped | measured again; amended by 0109: the forms of a word come with the query, and the index stays without a stem | [Waves 2 and 3](results/2026-12-26-search-waves-2-3/report.md). Accents need no measurement: people type without them |
| [0031](../adr/0031-filename-index.md) | How a file name matches | | replaced by 0083 | |
| [0033](../adr/0033-chunking-recipe-and-context-header.md), [0068](../adr/0068-structure-aware-chunking-default.md) | Longer passages that follow the structure of a document | | replaced by 0069 | |
| [0035](../adr/0035-fusion-default.md) | The lists are joined by position, not by score | The first search; 40 questions | replaced by 0110 as the default | [Wave 4](results/2026-12-26-search-wave-4/report.md) |
| [0036](../adr/0036-q4-gate-counts-collapsible-duplicates.md) | Gate Q4 counts only the copies that the application may hide | The first search; 24 questions of `sdc-smoke` with many copies | the reason is a rule of the application, not a number: not affected; the rates of copies are measured again | [Wave 4](results/2026-12-26-search-wave-4/report.md): 0.6 % on `sdc-desk-v1`, limit 5 % |
| [0043](../adr/0043-default-text-embedding-model.md), [0048](../adr/0048-1-0-default-stack-confirmed-on-dev.md) | The embedding model `bekko-a8m` | Vectors alone, on `mldr-pt` and `beir-scifact`. The comparison of the three finalists in the application was planned and never made: its [report](results/2026-11-30-embedding-stage-c/report.md) is an empty form | vectors alone: not affected; as the choice for a real desk: never measured | S8.2 waits for the maintainer (queue) |
| [0048](../adr/0048-1-0-default-stack-confirmed-on-dev.md) | The set of defaults of version 1.0 | The first search; `sdc-v2` | replaced by the decisions of its parts: 0109, 0110, 0112, 0116, 0118; the embedding model stays | [Wave 4](results/2026-12-26-search-wave-4/report.md) |
| [0051](../adr/0051-progressive-ranking-default.md) | No step that spreads the results over more subjects | Application of 2026-11-30; `sdc-v2` | measured again, and replaced by 0118: the option leaves | [Wave 8](results/2026-12-26-search-wave-8/report.md) |
| [0054](../adr/0054-query-class-weighted-fusion-default.md) | The weight of names, text, and meaning depends on the type of the query | Application of 2026-12-01; `sdc-v3` and 40 questions | replaced by 0110 | [Wave 4](results/2026-12-26-search-wave-4/report.md) |
| [0069](../adr/0069-defer-structure-chunking-default.md) | Passages of 1,200 characters that share 200 | The first search, text only; 40 questions, and the loss came from a group of 5 | measured again: smaller windows lose 5.3 and 5.4 points, so it stays | [Wave 8](results/2026-12-26-search-wave-8/report.md) |
| [0070](../adr/0070-query-time-high-df-lexical-pruning.md) | A word that is in more than half of the passages leaves the text query | The first search, text only; `sdc-v1`, `mldr-pt`, `beir-scifact` | measured again with the score of 0110; amended by 0109, 0110, and 0112 | [Wave 4](results/2026-12-26-search-wave-4/report.md) (the fit with and without the limits, ADR-0115) |
| [0075](../adr/0075-code-semantic-distillation.md) | Source code gets vectors for comments and declarations only | Number of vectors and time. Its effect on the results was never measured | size not affected; quality measured: a tie with whole code, so it stays | [Wave 8](results/2026-12-26-search-wave-8/report.md) |
| [0077](../adr/0077-document-context-enrichment.md) | Dates in words and table headers are added to the first passage | A program outside the engine, with one passage for each document; 48 and 40 questions | measured together with 0075: a tie, so it stays | [Wave 8](results/2026-12-26-search-wave-8/report.md) |
| [0083](../adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md) | Names match by the number of words covered; words around a code are optional | Application of 2026-12-07; `sdc-v3` | replaced by 0109 (which names match) and 0110 (what a name is worth) | [Waves 2 and 3](results/2026-12-26-search-waves-2-3/report.md); [Wave 4](results/2026-12-26-search-wave-4/report.md) |
| [0085](../adr/0085-navigational-filename-fusion-weight.md) | More weight for names, tried and not adopted | Application of 2026-12-08; `sdc-v3` and three small sets | expired; no default rests on it | |
| [0086](../adr/0086-filename-digit-terms-and-navigational-rerun.md) | A digit is a word of a name; more weight for names when the query looks like a name | Application of 2026-12-08; `sdc-v3` and three small sets | replaced by 0109 and 0110 | [Wave 4](results/2026-12-26-search-wave-4/report.md) |
| [0090](../adr/0090-short-document-passage-floor.md) | A very short document gets one passage | The reason needs no ranking: before, no search found these files. Its effect on the order was guarded with the first search | reason not affected; its effect on the order was not measured apart. The sets of today have files of this kind | — |
| [0104](../adr/0104-function-words-leave-the-full-text-query.md) | Prepositions and articles leave the text query | Application of 2026-12-25; the old sets. Time on a real index | measured again; amended by 0109, 0110, and 0112; time not affected | [Wave 4](results/2026-12-26-search-wave-4/report.md) (the fit with and without the limits, ADR-0115) |
| [0110](../adr/0110-one-relevance-score.md), [0115](../adr/0115-a-word-that-no-file-has-is-missing.md) | One score for every candidate; a word that no file has counts as missing | Application of 2026-12-26 (versions 15 and 16); 988 and 936 questions of `sdc-desk-v1`, the old sets, and a copy of a real index | valid; the choice between the two orders by a person is open (S4.13) | [Wave 4](results/2026-12-26-search-wave-4/report.md) |
| [0116](../adr/0116-data-files-are-found-by-their-words.md) | Data files have no vectors | Application of 2026-12-26 (version 17); 988 questions of `sdc-desk-v1`, the old sets, and a copy of a real index | valid. The loss is measured on four questions for a table in other words: three leave the first ten (decision D42) | [Wave 8](results/2026-12-26-search-wave-8/report.md) |
| [0112](../adr/0112-equal-passages-take-one-place.md) | Equal passages take one place, and one file at most 8 | Application of 2026-12-26 (version 17); 988 questions of `sdc-desk-v1`, the old sets, and a copy of a real index | valid: no set changes beyond its interval | [Wave 6](results/2026-12-26-search-wave-6/report.md) |
| [0118](../adr/0118-two-options-that-gain-nothing-leave.md) | Diversity and the length corrections are gone | Application of 2026-12-26 (version 17); 988 questions of `sdc-desk-v1` | valid | [Wave 8](results/2026-12-26-search-wave-8/report.md) |
| [0119](../adr/0119-the-reranker-stays-off-by-default.md) | The reranker is off by default | Application of 2026-12-26 (version 17); 988 questions of `sdc-desk-v1`, and a copy of a real index | valid for `hs-rerank-1` on the processor | [Wave 7](results/2026-12-26-search-wave-7/report.md) |

The reason of [0044](../adr/0044-structured-extraction-default.md) (one extractor for every format) is that
it reads 2,521 files that the old one skipped. That does not depend on the ranking: not affected.

## Not affected

These measured something other than the order of the results. Each one expires when the thing in the
second column changes.

[0040](../adr/0040-locked-budgets-v1.md) locks the budgets for time and memory. A budget is a goal, so no
measurement can make it expire. The numbers beside the goals are of the prototype and of its search: they no
longer say how fast Seeky is. The
reports of [Wave 6](results/2026-12-26-search-wave-6/report.md) and of the
[end of the plan](results/2026-12-27-search-plan-end/report.md) measure S1 to S5 again.

| ADR | What was measured |
|---|---|
| [0067](../adr/0067-mmap-int8-flat-vector-backend.md) (replaced 0034) | How many of the nearest vectors the small index finds, its size, and its time |
| [0056](../adr/0056-indexing-batch-window-default.md), [0057](../adr/0057-webgpu-pack-ships-at-measured-ratio.md), [0061](../adr/0061-speed-test-methodology-and-auto-tie-rule.md), [0073](../adr/0073-first-run-webgpu-and-onboarding-calibration.md), [0103](../adr/0103-the-cpu-takes-over-from-a-busy-card.md) | Speed of the CPU and of the graphics card, and equal vectors from both |
| [0058](../adr/0058-large-document-work-budgets.md), [0060](../adr/0060-incremental-ocr-passes.md) | Time and memory for large files and for text recognition |
| [0064](../adr/0064-memory-pressure-relief.md), [0066](../adr/0066-compact-sqlite-v11-storage.md), [0071](../adr/0071-memory-footprint-and-pressure-liveness.md), [0095](../adr/0095-startup-critical-path.md) to [0102](../adr/0102-idle-lanes-sleep-until-an-event-or-a-deadline.md) | Memory, size on disk, and time to open, index, idle, and exit |

## Versions of the order

`PIPELINE_VERSION` in `crates/seeky-search/src/lib.rs` rises with each change that can move a result in any index
(ADR-0105, decision 3). A record of `seeky-bench` names its version, and `compare` refuses two different ones.

| Version | What it changed | Decided by |
|---|---|---|
| 3 | The golden files hold the order of the application, from every entry point | [0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md) |
| 4 | A day begins at the midnight of the person, not of UTC. A date filters only with a word such as `after:`, `before:`, or `date:`, and a range includes its last day | [0106](../adr/0106-every-file-can-be-found.md), decisions 5 and 6 |
| 5 | Scans with different text are different documents: until now a list kept only one of them. The recognized pages of a file stand in the order of its pages | [0106](../adr/0106-every-file-can-be-found.md), decision 2 |
| 6 | A filter that is typed (`ext:pdf`, `after:2024`) acts before each index cuts its list, as a filter of the screen does. Until now it acted after the cut, and files that match could be missing | [0106](../adr/0106-every-file-can-be-found.md), decision 4 |
| 7 | A file without text is found by its name and can stand among the first; the scores as computed decide the order, not the rounded ones | [0106](../adr/0106-every-file-can-be-found.md), decision 1 |
| 8 | `in:` takes the name of a folder, at any depth and below any registered folder, without regard to case and accents. Until now it needed the exact path from the only registered folder | [0106](../adr/0106-every-file-can-be-found.md), decision 7 |
| 9 | Quotes, `+`, `-`, `AND`, and `OR` also read the name of a file, its extension, and the names of its folders below the registered one. Until now they read the text only | [0106](../adr/0106-every-file-can-be-found.md), decision 8 |
| 10 | Files with the same text are joined before the lists are fused: they take one place, give their evidence together, and the one whose name was searched, else the newest, is shown. Equal passages of different documents both stay, and a text counts as repeated by different documents only | [0106](../adr/0106-every-file-can-be-found.md), decision 9 |
| 11 | What makes a query a search for a code or for a name: a code has at least three digits that are no year and no date; only the name of a file with its extension, a path to one, and snake case ask for names; four different words make a question. Until now `aula10`, `covid-19`, `e/ou`, `java`, and `GitHub` changed the weights, and function words and repeated words counted | [0109](../adr/0109-the-words-of-a-query-are-read-once.md), decisions 8 and 9 |
| 12 | The text of files is searched for the words of the query with their forms (singular and plural in Portuguese and English, pieces, joined spellings) as whole words, and a word counts once however it is spelled. The start of a word is searched only while it is typed, and for a word that the index does not have, or has in one form only. Until now every word also matched every longer one, and `contratos` did not find `contrato` | [0109](../adr/0109-the-words-of-a-query-are-read-once.md), decisions 2, 3, 5, 6, and 7 |
| 13 | The text of a result, its marks, the coverage of a document, and the choice of further passages read the same words as the full text: singular and plural are one word, a function word is none, a repeated word counts once, and a code counts. Until now each of them split the query again, with rules and lists of its own | [0109](../adr/0109-the-words-of-a-query-are-read-once.md), decisions 1, 2, 6, and 10 |
| 14 | The names are searched by the words of the query with their forms: singular and plural, the pieces of a glued name, codes in every spelling, and the extension as a word. A word is no longer found in the middle or at the start of a longer one, except while it is typed or when no name has it | [0109](../adr/0109-the-words-of-a-query-are-read-once.md), decisions 1 to 9 |
| 15 | A word followed by an extension of the index makes the type *navigational* again, as before version 11 | ADR-0109, decision 9; finding C57 |
| 16 | One score for every candidate instead of the ranks of three lists: each word counts in the passage, the name, the folders, and the whole file, and meaning gets a larger share when words are missing (step S4.11) | ADR-0110, ADR-0115 |
| 17 | The lists by text and by meaning count places: equal passages share one, and one file holds at most 8. A search for common words only reads the newest 20,000 passages that have one (steps S6.5 and S6.7) | ADR-0112 |
| 18 | Data files (`json`, `xml`, `csv`, `log`, and others) have no vectors, so they are found by their words and their name only (step S8.4) | ADR-0116 |
| 19 | Quotes, `+`, `-`, `AND`, and `OR` find a word with `ß`, `ø`, `đ`, or `ł` in the text, as typed and written out, as a plain search does (step S10.1) | ADR-0070; finding B37 |

## How to keep this table

- The commit that moves the golden files, or a default of the ranking, updates the rows that it touches
  (ADR-0105, decision 7), and a new version of the order gets its row.
- A row leaves *expired* only with a link to a report that names its pipeline, its corpus, and its
  questions.
- A new decision with a number gets a row in the commit that accepts it.
