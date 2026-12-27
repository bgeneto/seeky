# 2026-12-27 — search: the application before the plan and at its end

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-25-search-ranking](../../../plans/2026-12-25-search-ranking/plan.md), Wave 10, step S10.2 |
| Hypothesis | The right file is in the index already; one order made of evidence puts it first |
| Gate(s) | Q2, Q3, S1 to S5, R1, R3, R5 |
| Decision | The right file comes first far more often, on the public set and on the copy of a real index. **S5 is missed.** Ideas in other words and scans do not gain. The 30 blind pairs allow the change (16 to 12) and are weak evidence |
| Commit | Before: the application at the end of Wave 1 (built at `40d7a586`); Wave 1 did not change what a search finds. After: `02d6327f` |
| Config hash | the ranking that ships with each commit, no reranker |
| Hardware tier | Quality: T2 workstation, Windows, CPU only. Times: T1-emulated (processors 0 to 7) |

## 1. Setup

Each program made its own indexes. The sets are those of the [reference report](../2026-12-26-search-reference/report.md), half `dev`. nDCG@10,
right file first, and recall@100 are × 100; a difference is in points, with its 95 % interval by bootstrap over the questions.

**`dev` is the half on which the weights of the score were chosen.** The closed half was read once, for Wave 4, which made 21.6 of the
32.4 points (Waves 2 and 3 made 9.9): nDCG@10 59.0 → 81.6 (+22.6 [+20.3, +24.8]) with 936 questions, against Wave 3 ([report](../2026-12-26-search-wave-4/report.md)).
What Waves 6 to 10 changed was measured on `dev` only.

## 2. Results

### The set that looks like a desk: `sdc-desk-v1`, 988 questions over 6,000 files

| Measure | Before | After | Difference |
|---|---:|---:|---|
| nDCG@10 | 55.8 | 88.1 | +32.4 [+29.8, +35.0] |
| right file first | 43.5 | 84.0 | +40.5 [+37.3, +43.7] |
| recall@100 | 87.3 | 98.0 | +10.7 [+8.7, +12.8] |

By kind of question, nDCG@10:

| Kind of question | Number | Before | After | Difference |
|---|---:|---:|---:|---|
| file without text | 52 | 0.0 | 100.0 | +100.0 [+100.0, +100.0] |
| one certain copy | 52 | 25.9 | 100.0 | +74.1 [+64.7, +82.9] |
| folder and content or name | 52 | 32.2 | 100.0 | +67.8 [+57.6, +77.2] |
| name and a detail | 52 | 47.4 | 98.9 | +51.5 [+39.5, +63.5] |
| a code number | 52 | 51.2 | 96.5 | +45.3 [+33.3, +57.0] |
| content with prepositions and articles | 52 | 38.1 | 83.3 | +45.3 [+33.2, +57.7] |
| words of the content | 52 | 55.6 | 96.2 | +40.6 [+28.9, +52.9] |
| value or key in a data file | 52 | 62.1 | 100.0 | +37.9 [+29.6, +46.4] |
| words of the name | 52 | 69.5 | 98.0 | +28.5 [+19.2, +37.8] |
| singular and plural swapped | 52 | 57.3 | 84.3 | +27.0 [+15.4, +38.9] |
| other languages of one text | 52 | 77.0 | 100.0 | +23.0 [+13.5, +32.8] |
| question in one language, file in another | 52 | 54.2 | 74.5 | +20.4 [+13.0, +27.4] |
| typed filter | 52 | 72.7 | 87.1 | +14.4 [+7.5, +21.5] |
| title and a detail | 52 | 87.0 | 99.3 | +12.3 [+5.5, +20.5] |
| source code | 52 | 42.5 | 53.0 | +10.5 [+3.8, +17.0] |
| quotation marks and minus | 52 | 83.8 | 93.5 | +9.7 [+4.3, +15.8] |
| scan | 52 | 49.7 | 53.5 | +3.9 [−0.9, +9.2] |
| title | 52 | 98.3 | 100.0 | +1.7 [0.0, +4.3] |
| an idea in other words | 52 | 55.0 | 56.4 | +1.4 [−4.8, +7.6] |

### The older sets, nDCG@10

| Set, `dev` | Questions | Before | After | Difference |
|---|---:|---:|---:|---|
| `sdc-v1` | 322 | 68.7 | 73.7 | +5.0 [+3.3, +7.0] |
| `sdc-v2` | 226 | 78.3 | 82.1 | +3.8 [+1.9, +5.8] |
| `sdc-v3` | 168 | 81.8 | 83.6 | +1.8 [+0.1, +3.7] |
| `sdc-v1`, code and pictures | 360 | 71.7 | 76.7 | +5.0 [+3.3, +6.8] |
| `sdc-v2`, code and pictures | 264 | 81.0 | 84.7 | +3.7 [+2.0, +5.6] |
| `sdc-v3`, code and pictures | 206 | 85.1 | 86.7 | +1.6 [+0.2, +3.2] |
| `sdc-smoke-v1` | 40 | 72.1 | 78.0 | +6.0 [+0.8, +12.7] |
| `sdc-smoke-v1`, code and pictures | 45 | 76.4 | 83.6 | +7.2 [+1.6, +13.9] |
| `sdc-context-dev-v1` | 48 | 82.6 | 83.6 | +1.1 [−6.7, +8.1] |
| `code-semantic-distill-v1` | 28 | 95.1 | 96.2 | +1.1 [−1.9, +4.1] |

### The desk check

| Questions made by rule, without the reranker | Number | First: before | after | First ten: before | after |
|---|---:|---:|---:|---:|---:|
| Public files (`sdc-desk`) | 3,087 | 46.7 % | 95.8 % | 72.5 % | 99.0 % |
| Copy of a real index | 2,948 | 40.8 % | 92.1 % | 63.3 % | 97.4 % |

### Times and memory

The finished program alone, with text recognition, on an index of `sdc-s` that it made itself; no other work of this plan ran. S1 to S3 are the median of three
rounds, p50 / p95; the other rows are one reading.

| Budget | Limit | Finished |
|---|---|---|
| S1 Instant | 30 ms | 5.4 / 6.7 ms |
| S2 Hybrid | 120 ms | 12.5 / 15.2 ms |
| S3 Refined without a reranker | 400 ms | 13.0 / 15.3 ms |
| S5 search while indexing, ratio | 1.5 | **5.8** [5.4, 6.1], missed |
| R1 idle memory, engine without the window | 300 MB | 73 MB |
| R3 highest memory while indexing | 1.75 GB | 1.69 GB |
| R5 start until names and text can be searched | 1.5 s | 0.19 s |

The table of Wave 6 was read without the pack for text recognition (R1 41 MB, R3 1.01 GB), so R1, R3, and R5 of the two reports do not compare.

On the copy of a real index (617,589 passages), 2,928 searches: median 47 ms, p95 73 ms, maximum 370 ms. Before the plan, with other questions: 69, 166,
and 450 ms for the test queries; 67.5, 113, and 177 ms for the searches of the history.

## 3. Analysis

- **Where the gain comes from.** On the copy of the real index the right file was first in 40.8 % of the questions before the plan, 47.0 after Wave 2, 48.7 after
  Wave 3, 92.3 after Wave 4, and 92.1 at the end. There the one score of Wave 4 is most of it.
- **What did not gain.** An idea in other words (+1.4 [−4.8, +7.6]) and scans (+3.9 [−0.9, +9.2]). Only the meaning can find a file for an idea in other
  words, and the embedding model is the same as before. Why scans do not gain was not examined.
- **What was given up.** Data files are found by their words and names only. Three of four questions that ask for a small table in other words, or in
  another language, lose it from the first ten ([ADR-0116](../../../adr/0116-data-files-are-found-by-their-words.md)).
- **S5.** The ratio depends on the idle search under it. It can be compared with the report of Wave 6 (5.6), and not with the first one of Wave 4
  (10.9): the idle p95 was about 50 ms there, on a busy computer, and is 16 ms here. The p95 while Seeky indexes is 95 ms; it was 169 ms before Wave 6.
- **The reranker** adds +0.7 points and does not finish in time on the small computer, so it stays off ([Wave 7](../2026-12-26-search-wave-7/report.md)).

### What these numbers do not prove

- No person has checked the grades. Models checked them, and they do not always agree.
- The questions of the desk check are made by rule from the files themselves. Real searches are less exact, so 92 % is not how often a person finds a file.
- **The 30 blind pairs of real searches are weak evidence** (S4.13). The maintainer found the new list better in 16, the old one in 12, and 2 equal (sign test, p = 0.57). The new list was on the left in 22 of them, and the left one was chosen more often; with equal weight for both sides the new list has 48 %, a tie.
- R2 was not measured, and an index of 4.6 million passages does not hold S2 ([Wave 6](../2026-12-26-search-wave-6/report.md)).
- Two other embedding models were not compared (S8.2); the maintainer refused the run.

## 4. Decision and follow-ups

- Every line of [`findings.md`](../../../plans/2026-12-25-search-ranking/findings.md) was compared with the state of its step. Each one is done or refused with its reason.
- S5 and the very large index stay open: [2026-12-27-very-large-indexes](../../../plans/2026-12-27-very-large-indexes/plan.md) (draft) has the second one.

## 5. Reproduction

```text
seeky-bench index --corpus sdc-desk --data-dir <index> --code-enabled
seeky-bench eval --corpus sdc-desk --split dev --judgment-set sdc-desk-v1 --config tools/seeky-bench/configs/app-cpu.json --data-dir <index> --output <out> --code-enabled
seeky-bench desk-check --index <dir of sdc-desk> --questions-from <index of Wave 1> --output <out> --config no-reranker.json
seeky-bench perf --corpus sdc-s --config tools/seeky-bench/configs/app-cpu.json --data-dir <index> --tier T1-emulated --cpus 0-7 --output <out>
```

The records are in the private repository `seeky-bench-data` (decision D31 of the plan).
