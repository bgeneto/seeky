# ADR-0116 — Data files are found by their words, not by meaning

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-26
- **Amends / Supersedes:** SPEC-0007 (what the semantic lane embeds) for data files
- **Related:** SPEC-0008-R39, SPEC-0006-R81; [ADR-0075](0075-code-semantic-distillation.md) (source code gets vectors for comments and declarations
  only); [ADR-0110](0110-one-relevance-score.md) (a file without a vector is worth its text)

## Context

Seeky gives every passage of every document a vector. A data file is a document in this sense: `json`, `xml`, `yaml`, `csv`, a log.
In a copy of a real index the data files hold 308,243 of 597,600 vectors, 52 %; without the test files of this project it is 48 %. Each of
them costs time while Seeky indexes, 384 bytes, and a part of every search.

A person looks for such a file by its name, by a key, or by a value. Those are words, and words need no vector. The passages of a data
file, on the other side, lie near many questions "by meaning" without being an answer.

Measured with the order of Wave 6 on the same index; the vectors of data files were hidden from the search, or not. A hidden file had the
score of a file without a vector: its text, not a meaning of 0:

| Questions of `sdc-desk-v1`, `dev` | Number | With vectors | Without | Difference |
|---|---:|---:|---:|---:|
| all, nDCG@10 | 988 | 87.4 | 88.1 | **+0.7 [+0.3, +1.2]** |
| all, recall@100 | 988 | 97.9 | 98.0 | +0.1 [-0.5, +0.8] |
| source code | 52 | 45.2 | 52.5 | +7.3 [+3.4, +11.9] |
| two languages | 52 | 71.0 | 74.5 | +3.5 [+0.5, +7.0] |
| an idea in other words, nDCG@10 | 52 | 53.2 | 56.4 | +3.1 [-1.3, +7.3] |
| an idea in other words, recall@100 | 52 | 95.2 | 91.9 | **-3.3 [-7.2, -0.3]** |
| data files | 52 | 100.0 | 100.0 | +0.0 |
| the worst kind: a code number | 52 | 98.3 | 96.5 | -1.8 [-4.3, +0.0] |

On the copy of a real index (2,948 questions made by rule) it is a tie: the right file is first in 92.1 instead of 92.4 %
(-0.3 [-0.7, +0.0]; 10 questions better, 19 worse), and in the first ten in 97.4 % both times. `sdc-v1` to `sdc-v3` have no data files and do not change. A third candidate, vectors for the first 16 passages of each data file, gave
+0.1 [-0.3, +0.4] and took the right file from the first place in 1.1 % of the questions.

## Decision

1. **A file with one of these extensions gets no vector:** `json`, `jsonl`, `xml`, `yaml`, `yml`, `toml`, `csv`, `tsv`, `log`. The list stands
   once, beside the table of Appendix A of SPEC-0008 in `seeky-core`. Spreadsheets (`xlsx`, `ods`) are not in it: they were not part of
   the measurement.
2. Its full text, its name, its passages, its snippets, and its preview stay as they are. In the score it is worth its text (ADR-0110).
3. **It is complete without vectors.** No semantic job is made for it, the state of a folder does not wait for it, and the message that
   the search by meaning does not cover everything yet does not count it.
4. **An index that exists loses these vectors in the background**, in small batches, and other work goes first. Nothing is read or
   embedded again. The search works during all of it; a file that has lost a part of its vectors is found by the rest and by its words. When
   the program ends in the middle, the next start goes on.
5. A new index and a change of the model do not embed these files at all. The gate that compares the coverage of a new generation with the
   active one (SPEC-0006-R35) leaves data files out of both counts, so a new model does not wait until the old vectors are gone.
6. There is no new setting.

## Consequences

- About half of the vectors of a computer with many data files go. Indexing them takes only the time of the text.
- A search by meaning compares fewer vectors.
- The reason for this change is the cost, at the same quality. It is not a promise of better results on every computer.
- For an idea in other words the first 100 results lose 3.3 points of recall [0.3, 7.2]; their order does not get worse.
- **What is lost:** a data file that a person describes in other words than its own ("the settings of the printer" for a file with
  `spooler`) is not found by meaning any more. The same holds for a question in one language and a data file with
  sentences in another, for example the translations of a program. Measured after the decision: of the four questions of
  `sdc-context-dev-v1` that ask for a table in other words, three lose it from the first ten. How much a question in
  another language loses is still not measured. The name and the folder still count.
- An older version of Seeky that opens the index afterwards sees files without vectors and embeds them again. Nothing breaks.
- The order of some searches changes, so the version of the order rises.

## Alternatives considered

| Alternative | Why not |
|---|---|
| Vectors for the first 16 passages of each data file | Gains nothing measurable, loses the first place more often, and keeps a part of the cost |
| Vectors for the first passage of each data file, or for whole files of up to 2 or 4 passages (measured after the decision) | Each brings those tables back, and each loses 4.0 points [1.4, 7.1] for the words of a name, more than gate Q2 allows |
| Leave data files out of the list by meaning at search time only | The same results, and the disk and the indexing time stay |
| Read all files again with a new recipe | Hours of work on each computer to delete something |
| A setting | Nobody can judge it, and the default would be this |
| No vectors for minified code (step S8.3) | 840 of 597,600 vectors, 0.14 %. A rule and its errors cost more than they give |

## Evidence / Revert

Records `s84-*` and `s8x-*` in the private repository `seeky-bench-data`; the report of Wave 8. Revert: empty the list. The next start then queues the
files that lack a vector, as after a change of the model.
