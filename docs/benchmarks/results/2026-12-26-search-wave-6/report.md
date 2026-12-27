# 2026-12-26 — search: equal passages take one place, and a search waits less while Seeky indexes

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-25-search-ranking](../../../plans/2026-12-25-search-ranking/plan.md), Wave 6 |
| Hypothesis | A search can read less and wait less, and the results stay the same |
| Gate(s) | Q2, Q3, S1 to S5, R1, R2 |
| Decision | Adopt. The results stay the same, and a search while Seeky indexes takes about half as long as before. **S5 is still missed** (5.6, limit 1.5), and an idle search on a small index is not faster |
| Commit | Before: Wave 4 (`6bd0d313`). After: `f92e3417` for the quality and S1 to S5, `c9a49987` for the times of section 2 that `desk-check` and `large_store` print |
| Config hash | the ranking that ships with each commit, no reranker |
| Hardware tier | Quality: T2 workstation, Windows, CPU only. Times: see section 2 |

## 1. Setup

Both programs read **the same indexes** and answer the same questions. The sets and the desk check are those of the
[reference report](../2026-12-26-search-reference/report.md); the private index is the copy that it describes, with 49,998 files and
617,589 passages. Two changes of the wave may change results ([ADR-0112](../../../adr/0112-equal-passages-take-one-place.md)): equal
passages take one place among the candidates (S6.5), and a search for common words only reads the newest 20,000 passages (S6.7).

## 2. Results

### Quality

nDCG@10 × 100, half `dev` of each set; the differences are in points, with their 95 % interval, from the official comparison.

| Set | Before | After | Difference |
|---|---:|---:|---:|
| `sdc-desk-v1` | 87.3 | 87.4 | +0.1 [-0.2, +0.4] |
| `sdc-smoke-v1` | 77.8 | 77.8 | 0.0 [0.0, 0.0] |
| `sdc-smoke-v1`, code and pictures | 83.5 | 83.6 | 0.0 [-0.8, +0.9] |
| `sdc-v1` | 73.6 | 73.6 | 0.0 [0.0, 0.0] |
| `sdc-v2` | 82.0 | 82.0 | 0.0 [0.0, +0.1] |
| `sdc-v3` | 83.4 | 83.5 | 0.0 [0.0, +0.1] |
| `sdc-v1`, code and pictures | 76.7 | 76.7 | 0.0 [0.0, 0.0] |
| `sdc-v2`, code and pictures | 84.7 | 84.7 | 0.0 [0.0, +0.1] |
| `sdc-v3`, code and pictures | 86.6 | 86.7 | 0.0 [0.0, +0.1] |
| `sdc-context-dev-v1` | 88.4 | 88.4 | 0.0 [0.0, 0.0] |
| `code-semantic-distill-v1` | 96.2 | 96.2 | 0.0 [0.0, 0.0] |

No set gains or loses beyond its interval. **Q2 holds** in every group of `sdc-desk-v1` with 50 questions or more. The largest loss is that
of the questions in one language with the answer in another: −1.5 points [−3.7, −0.0], and the limit is 2.

**Q3**, recall@100 of `sdc-desk-v1`: 97.7 before and 97.9 after (limit 95).

### The desk check

Percent of the questions, without the reranker.

| Files | Questions | First: before | After | In the first ten: before | After |
|---|---:|---:|---:|---:|---:|
| `sdc-desk` | 3,087 | 95.5 | 95.7 | 98.8 | 98.9 |
| the private copy | 2,948 | 92.3 | 92.4 | 97.5 | 97.4 |

### Times on the emulated small computer

Tier T1-emulated (`sdc-s`, processors 0 to 7), CPU only, all programs on the same index, in turns, with no other work of this plan on the
computer. S1 to S3 are the median of three rounds, p50 / p95 in ms; the other rows are one reading. "Wave 5" is the program before the new score.

| Budget | Limit | Wave 5 | Wave 4 (before) | Wave 6 (after) |
|---|---|---|---|---|
| S1 Instant | 30 ms | 3.5 / 4.7 | 4.8 / 6.1 | 5.5 / 6.8 |
| S2 Hybrid | 120 ms | 12.2 / 14.8 | 12.2 / 14.0 | 12.8 / 15.6 |
| S3 Refined without a reranker | 400 ms | 13.3 / 15.4 | 12.4 / 14.1 | 13.3 / 15.8 |
| S5 search while indexing, ratio | 1.5 | **9.5** [8.5, 10.9] | **11.9** [10.5, 12.1] | **5.6** [5.3, 6.3] |
| The p95 of the hybrid stage while indexing | | 145 ms | 169 ms | 92 ms |
| R1 idle memory, engine without the window | 300 MB | 47 MB | 47 MB | 41 MB |
| R3 highest memory while indexing | 1.75 GB | 0.97 GB | 0.97 GB | 1.01 GB |
| R5 start until names and text can be searched | 1.5 s | 0.31 s | 0.56 s | 0.62 s |

**R2 was not measured**: it needs an index of `sdc-m` (about one million passages). In its place, the engine was opened on the copy of the
real index (617,589 passages) and asked five questions. It then kept 502 MB of private memory and used 0.01 s of processor
time in the next 25 s. R2 allows 600 MB at one million passages, so whether it holds there is open.

### Times on the copy of the real index

2,928 searches with the program of this wave, one after the other, processors 0 to 7, without the reranker, two rounds. The two columns on
the left are from section 6 of [`evidence.md`](../../../plans/2026-12-25-search-ranking/evidence.md): other questions, with the program of
before the plan. So this compares sizes and is not a paired measurement.

| | Before: searches of the history | Before: 4,937 test queries | After: round 1 | After: round 2 |
|---|---:|---:|---:|---:|
| Median | 67.5 ms | 69 ms | 73.2 ms | 72.3 ms |
| p95 | 113 ms | 166 ms | 98.6 ms | 97.9 ms |
| Maximum | 177 ms | 450 ms | 404.8 ms | 410.8 ms |

By stage (median / p95 / maximum of round 1, in ms; stages run at the same time, so they do not add up): search by meaning 47 / 64 / 85,
full text 9 / 58 / 362, joining the lists 11 / 24 / 33, choosing the documents 13 / 30 / 51, reading the texts 3 / 6 / 30, names 1 / 2 / 18.

### Times on 4.6 million passages

A synthetic index of 4,588,446 passages on a solid-state disk, 50 timed rounds after 5 to warm up, processors 0 to 7. The second of two
runs; in the first, the files were not yet in memory.

| Read | Median | p95 | Maximum |
|---|---:|---:|---:|
| Search by meaning, all vectors | 173 ms | 175 ms | 175 ms |
| (the same, first run) | 381 ms | 514 ms | 534 ms |
| Full text, 2 / 3 / 4 words of the content | 88 / 94 / 133 ms | 216 / 258 / 280 ms | 261 / 330 / 364 ms |
| Full text, 2 / 3 / 4 words of any kind | 68 / 128 / 128 ms | 877 / 871 / 803 ms | 995 / 1,149 / 1,119 ms |
| Table of names | 3.0 ms | 3.1 ms | 3.2 ms |
| Counts of the candidates | 46 ms | 52 ms | 54 ms |
| Texts of the candidates | 3.7 ms | 5.1 ms | 5.7 ms |

A word of the content is in less than about 10 % of the passages. Words of any kind also hold the most common ones; in a real index most of
those are articles and prepositions, which a search leaves out
([ADR-0104](../../../adr/0104-function-words-leave-the-full-text-query.md)). The first version of this tool searched each word by its start, as
only a word without a plural is, and showed 56 s. The tool was wrong there, not the search.

## 3. Analysis

- **What the wave gives.** The gain is where Seeky is busy: names and vectors that did not change are no longer read again after each commit
  (6.9 instead of 143 ms with 100,000 names, 1.0 instead of 15.6 ms for the vectors), and a replaced search stops in 50 µs (p95). A search
  while Seeky indexes needs 92 ms (p95) and needed 169.
- **What it does not give.** On a small index with nothing else to do, a search takes 0.7 ms (S1) to 1.7 ms (S3) longer at p95 than in Wave 4. All
  limits are far away. Sharing the texts between the lists (S6.9) gave no gain that could be measured.
- **S5.** The goal of 1.5 is not reached. An idle search takes 16 ms, so the ratio allows 24 ms; the lanes that index share the same
  processors.
- **The acceptance of the wave holds in part.** On the copy of the real index p95 is below both earlier values. The maximum is below that of the
  test queries (450 ms) and above that of the history (177 ms). The slowest searches ask for a code with a number, and there the
  full text takes nearly all of the time.
- **At 4.6 million passages S2 fails**, by the search by meaning alone (173 ms, limit 120) and also by the full text. This index is 7.4 times
  the real one.

## 4. Decision and follow-ups

- The wave is adopted. S5 stays reported as missed.
- An index of millions of passages gets its own plan,
  [2026-12-27-very-large-indexes](../../../plans/2026-12-27-very-large-indexes/plan.md) (draft). It takes both the vectors and the full text
  (decision D43 of this plan).

## 5. Reproduction

```text
seeky-bench eval --corpus sdc-desk --split dev --judgment-set sdc-desk-v1 --config tools/seeky-bench/configs/app-cpu.json --data-dir <index> --output <out> --code-enabled
seeky-bench compare --pair <before>,<after> --allow-config-change ADR-0112 --output <out>
seeky-bench desk-check --index <copy of the index> --at-once 1 --config no-reranker.json --output <out>
cargo run --release -p seeky-store --example large_store -- build <empty folder>
cargo run --release -p seeky-store --example large_store -- search <folder>
```

The records are in the private repository `seeky-bench-data` (decision D31 of the plan).
