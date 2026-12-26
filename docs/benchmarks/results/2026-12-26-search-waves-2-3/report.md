# 2026-12-26 — search: every file can be found, and the words of a query are read once

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-25-search-ranking](../../../plans/2026-12-25-search-ranking/plan.md), Waves 2 and 3 |
| Hypothesis | Wave 2: a file without text, a certain copy, and a filtered search are found. Wave 3: word forms, function words, and codes are found in every spelling, and no other group loses |
| Gate(s) | Q2, Q3, Q4, S1, S2, R1, R2, R5, O2 |
| Decision | Adopt both. Wave 2 misses Q2 in two groups of `sdc-desk-v1`; Wave 3 holds it. Q3 still misses one group of the older sets, as before. Wave 4 has to win the loss back |
| Commit | Wave 1 `40d7a586`, Wave 2 `5b0e190d`, Wave 3 `b5f512e0` |
| Config hash | the ranking that ships with each commit, no reranker |
| Hardware tier | Quality: T2 workstation, Windows, CPU only. Times: see section 2 |

## 1. Setup

The search of the application, `bekko-a8m` on the CPU, `dev` split only, the same files and questions for each wave. Wave 2
has its own indexes, because it reads more files. Wave 3 changes no index and uses those of Wave 2. The sets and the desk check are
those of the [reference report](../2026-12-26-search-reference/report.md); the private index is the copy that it describes.

## 2. Results

### `sdc-desk-v1`

Mean nDCG@10 55.8 → 63.4 → 65.7; right file first 43.5 → 49.8 → 51.8 %; recall@100 87.3 → 97.6 → 97.8 (Wave 1 → 2 → 3). nDCG@10 × 100; the differences are in points,
with their 95 % interval.

| Questions | Number | Wave 1 | Wave 2 | Wave 3 | Wave 2 − Wave 1 | Wave 3 − Wave 2 |
|---|---:|---:|---:|---:|---:|---:|
| **All** | 988 | 55.8 | 63.4 | 65.7 | +7.7 [+5.9, +9.5] | +2.2 [+1.3, +3.2] |
| Portuguese | 419 | 51.7 | 56.8 | 60.7 | +5.1 [+2.7, +7.5] | +3.9 [+2.2, +5.7] |
| English | 462 | 57.0 | 69.0 | 70.2 | +12.0 [+9.1, +15.1] | +1.2 [+0.0, +2.3] |
| other languages of one text | 55 | 78.2 | 78.5 | 78.5 | +0.3 [-0.2, +1.1] | -0.0 [-2.0, +1.8] |
| two languages | 52 | 54.2 | 52.0 | 52.3 | -2.2 [-4.3, -0.6] | +0.3 [-3.4, +4.3] |
| words of the name | 52 | 69.5 | 69.1 | 71.3 | -0.5 [-1.2, +0.2] | +2.2 [-1.2, +6.5] |
| name and a detail | 52 | 47.4 | 46.5 | 49.8 | -0.9 [-2.4, -0.0] | +3.3 [-1.0, +8.5] |
| title | 52 | 98.3 | 98.3 | 99.3 | +0.0 [+0.0, +0.0] | +1.0 [+0.0, +2.6] |
| title and a detail | 52 | 87.0 | 87.0 | 86.6 | +0.0 [-0.3, +0.3] | -0.5 [-2.1, +0.5] |
| words of the content | 52 | 55.6 | 57.1 | 57.7 | +1.6 [+0.1, +3.6] | +0.6 [-0.3, +2.2] |
| content, singular and plural swapped | 52 | 57.3 | 57.1 | 58.7 | -0.2 [-0.5, +0.0] | +1.6 [+0.0, +3.7] |
| content with prepositions and articles | 52 | 38.1 | 38.1 | 52.0 | +0.0 [+0.0, +0.1] | +13.9 [+7.3, +21.3] |
| folder and content or name | 52 | 32.2 | 60.3 | 65.9 | +28.2 [+16.6, +40.5] | +5.5 [-0.4, +12.7] |
| file without text | 52 | 0.0 | 90.6 | 94.2 | +90.6 [+84.6, +95.9] | +3.6 [+0.0, +8.4] |
| scan | 52 | 49.7 | 50.0 | 49.0 | +0.3 [+0.1, +0.7] | -1.0 [-2.7, +0.4] |
| one certain copy | 52 | 25.9 | 63.3 | 63.1 | +37.4 [+25.0, +50.6] | -0.2 [-4.9, +4.5] |
| data file | 52 | 62.1 | 59.3 | 58.8 | -2.8 [-6.3, +0.5] | -0.5 [-2.3, +0.7] |
| code number | 52 | 51.2 | 53.4 | 61.5 | +2.2 [-3.0, +8.6] | +8.1 [+0.9, +16.2] |
| quotes and minus | 52 | 83.8 | 83.7 | 83.7 | -0.2 [-0.6, +0.2] | +0.0 [+0.0, +0.0] |
| typed filter | 52 | 72.7 | 66.9 | 69.5 | -5.8 [-13.1, +1.3] | +2.6 [-1.9, +7.3] |
| other languages | 52 | 77.0 | 77.3 | 77.3 | +0.3 [-0.2, +1.2] | -0.0 [-2.1, +1.9] |
| an idea in other words | 52 | 55.0 | 53.9 | 54.1 | -1.1 [-4.0, +1.0] | +0.2 [-2.4, +3.1] |
| a question in another language than the file | 52 | 54.2 | 52.0 | 52.3 | -2.2 [-4.3, -0.6] | +0.3 [-3.4, +4.3] |
| source code | 52 | 42.5 | 41.5 | 43.0 | -1.0 [-2.9, +0.3] | +1.5 [-2.1, +5.5] |

### The desk check on `sdc-desk`

Percent of the questions, without the reranker.

| Questions | First: Wave 1 | Wave 2 | Wave 3 | In the first ten: Wave 1 | Wave 2 | Wave 3 |
|---|---:|---:|---:|---:|---:|---:|
| **All** | 46.7 | 53.4 | 54.4 | 72.5 | 82.0 | 83.7 |
| words of the name | 48.5 | 48.0 | 49.0 | 87.5 | 87.5 | 89.0 |
| file without text | 0.0 | 87.5 | 89.0 | 0.0 | 99.5 | 100.0 |
| name and a detail | 26.0 | 25.5 | 27.5 | 45.0 | 48.0 | 49.0 |
| title | 90.0 | 89.5 | 90.0 | 96.5 | 97.0 | 97.0 |
| title and a detail | 50.5 | 50.5 | 49.0 | 81.5 | 81.5 | 80.5 |
| folder and content or name | 39.0 | 58.0 | 60.5 | 66.5 | 88.5 | 89.5 |
| one certain copy | 30.4 | 32.8 | 33.6 | 79.2 | 88.8 | 84.8 |
| scan | 37.5 | 37.5 | 37.0 | 60.0 | 62.5 | 63.0 |
| data file | 27.5 | 24.0 | 24.0 | 92.5 | 90.5 | 91.5 |
| quotes and minus | 63.0 | 63.0 | 64.5 | 95.5 | 94.0 | 94.5 |
| other languages | 54.9 | 56.2 | 59.3 | 82.1 | 84.0 | 84.0 |
| words of the content | 59.0 | 59.0 | 58.0 | 77.5 | 78.0 | 78.5 |
| content, singular and plural swapped | 60.5 | 60.0 | 58.5 | 80.5 | 81.0 | 79.0 |
| content with prepositions and articles | 51.5 | 52.0 | 55.5 | 67.0 | 68.0 | 85.5 |
| code number | 35.5 | 51.0 | 52.5 | 58.5 | 73.5 | 78.5 |
| typed filter | 69.5 | 52.5 | 56.0 | 94.5 | 93.0 | 95.5 |

### The desk check on the copy of a real index

| Questions | First: Wave 1 | Wave 2 | Wave 3 | In the first ten: Wave 1 | Wave 2 | Wave 3 |
|---|---:|---:|---:|---:|---:|---:|
| **All** | 40.8 | 47.0 | 48.7 | 63.3 | 72.3 | 76.7 |
| words of the name | 55.0 | 54.5 | 59.5 | 77.5 | 79.0 | 90.0 |
| file without text | 0.5 | 84.5 | 87.5 | 2.5 | 95.5 | 100.0 |
| name and a detail | 24.5 | 25.0 | 29.5 | 55.0 | 55.0 | 57.5 |
| title | 67.5 | 67.5 | 69.0 | 88.0 | 88.0 | 87.0 |
| title and a detail | 25.0 | 24.5 | 25.5 | 45.0 | 46.0 | 46.5 |
| folder and content or name | 27.5 | 38.0 | 42.5 | 59.5 | 73.0 | 88.5 |
| one certain copy | 14.8 | 17.6 | 25.9 | 42.6 | 51.9 | 71.3 |
| scan | 38.0 | 36.0 | 35.5 | 54.0 | 59.5 | 60.0 |
| data file | 61.0 | 61.5 | 60.0 | 98.0 | 97.0 | 97.5 |
| quotes and minus | 67.0 | 66.0 | 66.0 | 91.5 | 92.5 | 92.0 |
| other languages | 37.5 | 37.5 | 40.0 | 72.5 | 67.5 | 70.0 |
| words of the content | 46.0 | 46.0 | 45.0 | 61.0 | 62.5 | 63.0 |
| content, singular and plural swapped | 39.0 | 40.0 | 40.0 | 59.0 | 59.0 | 61.0 |
| content with prepositions and articles | 28.0 | 28.5 | 28.0 | 48.5 | 49.0 | 59.0 |
| code number | 42.0 | 56.0 | 52.0 | 65.5 | 79.5 | 83.0 |
| typed filter | 65.5 | 47.5 | 55.5 | 90.0 | 89.0 | 92.5 |

### The older judged sets

Mean nDCG@10 × 100.

| Set (`dev`) | Wave 1 | Wave 2 | Wave 3 |
|---|---:|---:|---:|
| `sdc-smoke-v1` | 72.1 | 71.5 | 72.2 |
| `sdc-smoke-v1`, code and pictures | 76.4 | 75.8 | 76.5 |
| `sdc-v1` | 68.7 | 68.6 | 68.8 |
| `sdc-v2` | 78.3 | 78.1 | 78.8 |
| `sdc-v3` | 81.8 | 81.8 | 81.4 |
| `sdc-v1`, code and pictures | 71.7 | 71.6 | 71.9 |
| `sdc-v2`, code and pictures | 81.0 | 80.9 | 81.5 |
| `sdc-v3`, code and pictures | 85.1 | 85.1 | 84.7 |
| `sdc-context-dev-v1` | 82.6 | 82.8 | 83.4 |
| `code-semantic-distill-v1` | 95.1 | 95.1 | 94.1 |

### Q2

- **Wave 2 misses it on `sdc-desk-v1`**: two languages −2.2 points and typed filters (category *mixed semantic and metadata*) −5.8,
  where 2.0 is the most that a group may lose.
- Wave 2 on the older sets: all -0.2 [-0.5, +0.2]; pt -0.5 [-1.2, +0.0]; en +0.5 [+0.1, +1.0]; exact -0.0 [-0.8, +0.7]; content -0.1 [-0.5, +0.3]. Every group holds.
- **Wave 3 holds it on every group of both.** On the older sets, against Wave 2: all +0.1 [-0.8, +1.0]; pt +0.1 [-2.0, +2.0]; en +0.1 [-1.0, +1.3]; exact -0.0 [-0.0, +0.0]; content -0.1 [-1.3, +1.1].
- The first version of Wave 3 missed it: −5.1 points for exact questions. Searches such as `annual report pdf` were read as
  questions, where a name counts little. The rule "a name with a format is a search for a name" came back until Wave 4, which
  needs no types of queries (ADR-0109, decision 9).

- **Two languages lose on the older sets too**, with fewer questions than Q2 asks for (34, 21, and 13): nDCG@10
  9.9 → 9.2 → 7.7 on `sdc-v1`, 31.9 → 30.3 → 29.3 on `sdc-v2`, and 31.2 → 29.2 → 27.6 on `sdc-v3`. Every one of the six steps goes down. A
  likely reason: words weigh more after each wave, and such a question has few words in the right file. Not proven.
- **A language without rules** (Spanish, French, German; no list of forms): 78.2 → 78.5 → 78.5 on the 55 questions of
  `sdc-desk-v1`, 86.7 → 86.6 → 88.1 (38), 87.1 → 87.1 → 88.8 (32), and 93.9 → 93.9 → 93.7 (24) on the older sets. The plan named
  `miracl-es` for this. It has 10.4 million documents and no files, so the search of the application cannot index it (decision D34).

### Q3: recall@100 of files searched by name, by code, and by one detail

| Set | By name | By code | One detail |
|---|---|---|---|
| `sdc-desk-v1` | 90.4 → 98.9 → 98.9 | 96.2 → 100 → 100 | 96.8 → 98.7 → 98.7 |
| `sdc-v1` | 100 → 100 → 100 | 100 → 100 → 100 | 83.7 → 83.7 → 83.7 |
| `sdc-v2` | 99.4 → 99.6 → 99.6 | 100 → 100 → 100 | 84.8 → 85.4 → 85.4 |
| `sdc-v3` | 97.7 → 98.3 → 98.3 | 100 → 100 → 100 | 78.9 → 81.3 → 81.3 |

The limit is 95. It holds on `sdc-desk-v1`. On the older sets the questions for one detail miss it, as they did before the plan; no
wave made one worse. Copies in the first ten (Q4) stay between 0 and 3.3 %, below the limit of 5 %.

### Times and memory

Tier T1-emulated (`sdc-s`, processors 0 to 7), CPU only. The computer also built other programs on its other processors, so every
time is an upper bound. Each value of S1 to S3 is the median of three rounds, p50 / p95 in ms. The budgets are formally those of `sdc-m`
on real T1 hardware.

| Budget | Limit | Wave 1 | Wave 2 | Wave 3 |
|---|---|---|---|---|
| S1 Instant | 30 ms | 2.9 / 4.2 | 2.9 / 3.8 | 2.5 / 3.5 |
| S2 Hybrid | 120 ms | 14.6 / 18.0 | 16.0 / 34.0 | 12.4 / 15.7 |
| S3 Refined without a reranker | 400 ms | 16.4 / 20.3 | 13.6 / 16.0 | 13.4 / 15.8 |
| S5 search while indexing, ratio | 1.5 | the search failed (B34) | **3.51** [3.07, 3.85] | **3.10** [2.74, 3.49] |
| R1 idle memory, engine without the window | 300 MB | not measured | 68.5 MB | 67.8 MB |
| R3 highest memory while indexing | 1.75 GB | not measured | 1.66 GB | 1.66 GB |
| R5 start until names and text can be searched | 1.5 s | 0.51 s | 0.56 s | 0.49 s |

- **S5 is missed.** While Seeky indexes, p95 of the hybrid stage goes from about 50 to about 170 ms. That is more than the 120 ms of S2
  and still below the 400 ms of S3. Earlier reports missed it too (1.52 and 1.82). How much of the difference is the other
  work on this computer is not known; Wave 6 measures it again. Wave 1 gives no comparison: its program answered with an error when a search met the
  replaced vector files (finding B34, fixed in S2.7).
- S1, S2, S3, R1, R3, and R5 hold. The first round after the start of a program is slower (S2 up to 45 ms).
- **O2 holds:** at most 986 MB of 1,000 for one page, for every kind of picture that is accepted (ADR-0113). Two kinds of very
  large progressive JPEG are refused, because they do not fit.
- **R2 was not measured**: it needs an index of `sdc-m`.

## 3. Analysis

- **Files without text are found now**: from none to nine in ten by their name on `sdc-desk-v1`.
- **Function words cost nothing any more**: a question with `de` or `the` finds its file about as often as the same question without
  them. On the private index they still cost more than on the public one.
- **Why typed filters lose.** `ext:pdf` acts before the lists are cut, so more files that match the filter compete. The order that
  joins lists by their positions puts files with one of two words above the file with both (finding A35). More files are found (recall),
  and fewer of them are first.
- **How two languages lose.** In 7 of the 52 questions the right file went down one or two places. In nearly all of them the file
  that passed it was already close behind it in Wave 1; new files matter in two. The order joins lists by their positions, so a small move in one list
  changes the places of files that are almost equal. Which change of the wave moved them was not looked for: Wave 4 replaces this order.
- On the private index words of a code number are first less often after Wave 3 (56 to 52 %) and in the first ten more often
  (79.5 to 83 %).
- What the reference report says about the limits of the grades holds here too. The pools were made from the lists of Wave 1.

## 4. Decision and follow-ups

Both waves are adopted. The missed groups go to Wave 4: its report names `typed_filter` and `two_languages` by themselves, against
Wave 1 and Wave 2 (S4.8, S4.12).

## 5. Reproduction

```text
seeky-bench index --corpus <id> --config tools/seeky-bench/configs/app-cpu.json --data-dir <dir> --output <out> [--code-enabled --with-images]
seeky-bench eval --corpus <id> --split dev --judgment-set <set> --config tools/seeky-bench/configs/app-cpu.json --data-dir <dir> --output <out> [--code-enabled]
seeky-bench compare --pair <wave a>,<wave b> --allow-config-change ADR-0106 --output <out>
seeky-bench desk-check --index <dir of sdc-desk> --questions-from <index of Wave 1> --output <out> --config no-reranker.json
```

The records are in the private repository `seeky-bench-data` (decision D31 of the plan).
