# 2026-12-26 — search: one score is the order of the results

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-25-search-ranking](../../../plans/2026-12-25-search-ranking/plan.md), Wave 4 |
| Hypothesis | One score, made of the words, the place where they stand, and the meaning, orders the results better than joined lists, and no kind of question loses |
| Gate(s) | Q2, Q3, Q4, S1, S2, R1, R3, R5 |
| Decision | Adopt, when the maintainer has judged the 30 blind pairs |
| Commit | Before: Waves 1, 2, 3, and 5 (`d403d82d`). After: `6bd0d313` |
| Config hash | the ranking that ships with each commit, no reranker |
| Hardware tier | Quality: T2 workstation, Windows, CPU only. Times: see section 2 |

## 1. Setup

Both programs read **the same indexes** and answer the same questions, so every difference comes from the order. "Before" is the
program with Waves 1, 2, 3, and 5. The sets and the desk check are those of the
[reference report](../2026-12-26-search-reference/report.md); the private index is the copy that it describes. The commit that the
records name is the one of the folder with the test files, not the one of the measured programs.

The settings of the score were chosen on the half `dev` of `sdc-desk-v1` only
([ADR-0115](../../../adr/0115-a-word-that-no-file-has-is-missing.md)). The half `test` was closed until this report. Each
program read it once, by one declaration (`sdc-desk-v1-search-ranking-wave-4`) that names both. Four things about these runs:

- The declaration first had the hashes of the `dev` runs, and the tool refused both programs before any question. The hashes were
  corrected; nothing else changed.
- The program of before ran first. The tool then refused the other one, because it could never finish a confirmation with two systems
  (finding C63). That was corrected in `03e11d53`, and the program of after was built from that commit; its order is the one of
  `6bd0d313`. The results of the first run were not looked at in between.
- For the first run a setting of Git hid the ledger of the readings from the check for a clean tree. It should have been committed
  instead. It is now in the repository (`bench/exposures/sdc-desk.jsonl`).
- No setting was changed after the first run.

## 2. Results

### `sdc-desk-v1`, the closed half

936 questions that no choice of this plan has seen. nDCG@10 × 100; the differences are in points, with their 95 % interval.
The tool refuses source code in a run of a closed half (SPEC-0003 §4.11), so this index has none and the 52 questions for source code are
not asked.

| Questions | Number | Before | After | Difference |
|---|---:|---:|---:|---:|
| **All** | 936 | 59.0 | 81.6 | +22.6 [+20.3, +24.8] |
| Portuguese | 362 | 61.3 | 85.6 | +24.3 [+20.6, +28.0] |
| English | 468 | 57.8 | 78.3 | +20.5 [+17.4, +23.7] |
| other languages of one text | 54 | 72.5 | 100.0 | +27.5 [+16.4, +39.5] |
| two languages | 52 | 39.5 | 63.6 | +24.1 [+17.8, +30.5] |
| words of the name | 52 | 55.1 | 88.3 | +33.2 [+24.2, +42.3] |
| name and a detail | 52 | 33.3 | 86.5 | +53.2 [+40.7, +65.6] |
| title | 52 | 97.9 | 98.1 | +0.1 [-1.7, +2.1] |
| title and a detail | 52 | 91.5 | 99.3 | +7.8 [+2.6, +13.9] |
| words of the content | 52 | 55.0 | 82.2 | +27.2 [+16.6, +38.6] |
| content, singular and plural swapped | 52 | 42.9 | 69.8 | +26.9 [+16.0, +38.4] |
| content with prepositions and articles | 52 | 46.4 | 88.3 | +41.9 [+31.2, +52.8] |
| folder and content or name | 52 | 56.7 | 85.8 | +29.2 [+20.4, +38.4] |
| file without text | 52 | 95.6 | 99.0 | +3.4 [-0.7, +8.0] |
| scan | 52 | 44.2 | 50.1 | +5.9 [-1.6, +14.3] |
| one certain copy | 52 | 53.8 | 87.8 | +33.9 [+24.1, +44.0] |
| data file | 52 | 49.4 | 100.0 | +50.6 [+43.5, +57.6] |
| code number | 52 | 67.0 | 88.5 | +21.5 [+11.8, +31.7] |
| quotes and minus | 52 | 65.2 | 71.8 | +6.6 [+2.6, +11.0] |
| typed filter | 52 | 58.9 | 70.4 | +11.5 [+4.6, +18.6] |
| other languages | 52 | 71.4 | 100.0 | +28.6 [+17.3, +40.8] |
| an idea in other words | 52 | 38.4 | 38.9 | +0.6 [-2.9, +4.1] |
| a question in another language than the file | 52 | 39.5 | 63.6 | +24.1 [+17.8, +30.5] |

Right file first: 46.0 → 79.3 %; recall@100: 90.0 → 89.9.

### `sdc-desk-v1`, the open half

| Questions | Number | Before | After | Difference |
|---|---:|---:|---:|---:|
| **All** | 988 | 65.7 | 87.3 | +21.6 [+19.4, +23.8] |
| Portuguese | 419 | 60.7 | 84.0 | +23.4 [+19.7, +27.0] |
| English | 462 | 70.2 | 90.4 | +20.2 [+17.1, +23.4] |
| other languages of one text | 55 | 78.5 | 100.0 | +21.5 [+12.9, +31.1] |
| two languages | 52 | 52.3 | 72.5 | +20.2 [+12.6, +27.5] |
| words of the name | 52 | 71.3 | 100.0 | +28.7 [+20.0, +37.7] |
| name and a detail | 52 | 49.8 | 97.0 | +47.2 [+35.5, +59.3] |
| title | 52 | 99.3 | 100.0 | +0.7 [+0.0, +2.1] |
| title and a detail | 52 | 86.6 | 99.0 | +12.5 [+5.4, +20.6] |
| words of the content | 52 | 57.7 | 95.4 | +37.7 [+25.6, +50.0] |
| content, singular and plural swapped | 52 | 58.7 | 83.0 | +24.4 [+12.8, +36.7] |
| content with prepositions and articles | 52 | 52.0 | 83.4 | +31.4 [+20.4, +42.6] |
| folder and content or name | 52 | 65.9 | 100.0 | +34.1 [+24.9, +43.4] |
| file without text | 52 | 94.2 | 100.0 | +5.8 [+2.1, +10.3] |
| scan | 52 | 49.0 | 51.0 | +1.9 [-3.1, +7.6] |
| one certain copy | 52 | 63.1 | 100.0 | +36.9 [+26.2, +47.6] |
| data file | 52 | 58.8 | 100.0 | +41.2 [+32.3, +50.2] |
| code number | 52 | 61.5 | 98.3 | +36.9 [+26.0, +48.2] |
| quotes and minus | 52 | 83.7 | 93.1 | +9.5 [+3.9, +15.8] |
| typed filter | 52 | 69.5 | 88.1 | +18.6 [+9.9, +27.5] |
| other languages | 52 | 77.3 | 100.0 | +22.7 [+13.8, +32.4] |
| an idea in other words | 52 | 54.1 | 53.2 | -0.9 [-7.0, +4.9] |
| a question in another language than the file | 52 | 52.3 | 72.5 | +20.2 [+12.6, +27.5] |
| source code | 52 | 43.0 | 44.4 | +1.3 [-5.1, +7.9] |

Right file first: 51.8 → 84.2 %; recall@100: 97.8 → 97.7.

### The desk check on `sdc-desk`

Percent of the questions, without the reranker.

| Questions | First: before | After | In the first ten: before | After |
|---|---:|---:|---:|---:|
| **All** | 54.4 | 95.5 | 83.7 | 98.8 |
| words of the name | 49.0 | 97.5 | 89.0 | 100.0 |
| file without text | 89.0 | 99.5 | 100.0 | 100.0 |
| name and a detail | 27.5 | 96.5 | 49.0 | 98.0 |
| title | 90.0 | 99.0 | 97.0 | 100.0 |
| title and a detail | 49.0 | 63.0 | 80.5 | 87.0 |
| folder and content or name | 60.5 | 99.5 | 89.5 | 99.5 |
| one certain copy | 33.6 | 98.4 | 84.8 | 100.0 |
| scan | 37.0 | 97.5 | 63.0 | 99.5 |
| data file | 24.0 | 100.0 | 91.5 | 100.0 |
| quotes and minus | 64.5 | 93.0 | 94.5 | 98.5 |
| other languages | 59.3 | 100.0 | 84.0 | 100.0 |
| words of the content | 58.0 | 99.0 | 78.5 | 100.0 |
| content, singular and plural swapped | 58.5 | 98.0 | 79.0 | 100.0 |
| content with prepositions and articles | 55.5 | 98.0 | 85.5 | 100.0 |
| code number | 52.5 | 95.0 | 78.5 | 99.5 |
| typed filter | 56.0 | 96.5 | 95.5 | 99.5 |

### The desk check on the copy of a real index

| Questions | First: before | After | In the first ten: before | After |
|---|---:|---:|---:|---:|
| **All** | 48.7 | 92.3 | 76.7 | 97.5 |
| words of the name | 59.5 | 94.0 | 90.0 | 100.0 |
| file without text | 87.5 | 99.0 | 100.0 | 100.0 |
| name and a detail | 29.5 | 97.0 | 57.5 | 99.0 |
| title | 69.0 | 97.0 | 87.0 | 99.0 |
| title and a detail | 25.5 | 49.0 | 46.5 | 74.5 |
| folder and content or name | 42.5 | 97.5 | 88.5 | 100.0 |
| one certain copy | 25.9 | 81.5 | 71.3 | 88.0 |
| scan | 35.5 | 95.5 | 60.0 | 99.5 |
| data file | 60.0 | 99.0 | 97.5 | 100.0 |
| quotes and minus | 66.0 | 94.5 | 92.0 | 99.0 |
| other languages | 40.0 | 97.5 | 70.0 | 100.0 |
| words of the content | 45.0 | 97.0 | 63.0 | 100.0 |
| content, singular and plural swapped | 40.0 | 95.0 | 61.0 | 100.0 |
| content with prepositions and articles | 28.0 | 94.0 | 59.0 | 99.0 |
| code number | 52.0 | 92.5 | 83.0 | 99.5 |
| typed filter | 55.5 | 95.5 | 92.5 | 99.5 |

The questions of both checks are made by rule from the files themselves. Real searches are less exact, so these numbers say
how the two orders differ and not how often a person finds a file.

### The older judged sets

Mean nDCG@10 × 100, `dev`.

| Set | Before | After |
|---|---:|---:|
| `sdc-smoke-v1` | 72.1 | 77.8 |
| `sdc-smoke-v1`, code and pictures | 76.5 | 83.5 |
| `sdc-v1` | 68.8 | 73.6 |
| `sdc-v2` | 78.8 | 82.0 |
| `sdc-v3` | 81.4 | 83.4 |
| `sdc-v1`, code and pictures | 71.9 | 76.7 |
| `sdc-v2`, code and pictures | 81.5 | 84.7 |
| `sdc-v3`, code and pictures | 84.7 | 86.6 |
| `sdc-context-dev-v1` | 83.4 | 88.4 |
| `code-semantic-distill-v1` | 94.1 | 96.2 |

### Gates of quality

- **Q2 holds** in every group of `sdc-desk-v1` with 50 questions or more (the lowest is -0.9), and in each such group, by kind or by language, of each older set
  (the lowest is +1.1, English in `sdc-v3` with code and pictures; the values by group are in the records and not in this report). On the older sets together: all +4.4 [+2.8, +6.0]; Portuguese +7.8 [+4.2, +11.7]; English +4.1 [+2.1, +6.3]; exact questions +0.3 [-0.9, +1.5]; questions about content +2.9 [+1.0, +5.0] points.
- **Q3, recall@100** (limit 95):

| Set | By name | By code | One detail |
|---|---|---|---|
| `sdc-desk-v1` | 98.9 → 98.9 | 100.0 → 100.0 | 98.7 → 98.7 |
| `sdc-v1` | 100.0 → 100.0 | 100.0 → 100.0 | 83.7 → 95.6 |
| `sdc-v2` | 99.6 → 98.3 | 100.0 → 100.0 | 85.4 → 96.0 |
| `sdc-v3` | 98.3 → 97.0 | 100.0 → 100.0 | 81.3 → 90.9 |

It holds on every set but `sdc-v3` (one detail), which missed it before too and by more.
- **Q4, copies in the first ten** (limit 5 %): `sdc-desk-v1` 0.1 → 0.6, `sdc-v1` 3.2 → 3.2, `sdc-v2` 3.3 → 3.3, `sdc-v3` 3.2 → 3.5.
- **On the open half, the losses of Wave 2 are won back.** Typed filters: 72.7 → 66.9 → 69.5 → **88.1**; two languages: 54.2 → 52.0 → 52.3
  → **72.5** (Waves 1, 2, 3, 4). The settings were chosen on this half. The closed half has other questions and no numbers for Waves 1 and 2;
  there the same two kinds go from 58.9 to 70.4 and from 39.5 to 63.6.

### Times and memory

Tier T1-emulated (`sdc-s`, processors 0 to 7), CPU only, both programs on the same index, in turns. **The computer also built an index
and asked other questions on its other processors.** Because of that the times of S2 and S3 are about three times those of the
[report of Waves 2 and 3](../2026-12-26-search-waves-2-3/report.md) for the same program, and only the difference between the two columns
says something about this wave. Each value of S1 to S3 is the median of three rounds, p50 / p95 in ms.

| Budget | Limit | Before | After |
|---|---|---|---|
| S1 Instant | 30 ms | 3.7 / 4.9 | 5.1 / 6.5 |
| S2 Hybrid | 120 ms | 40.3 / 50.2 | 38.6 / 47.3 |
| S3 Refined without a reranker | 400 ms | 43.1 / 52.4 | 40.0 / 48.8 |
| S5 search while indexing, ratio | 1.5 | **7.93** [7.53, 9.01] | **10.89** [9.91, 11.40] |
| R1 idle memory, engine without the window | 300 MB | 48 MB | 52 MB |
| R3 highest memory while indexing | 1.75 GB | 0.97 GB | 0.98 GB |
| R5 start until names and text can be searched | 1.5 s | 0.42 s | 0.50 s |

- S1, S2, S3, R1, R3, and R5 hold. The quick list takes 1.4 ms longer: it now computes the score as well.
- **S5 is missed, by more than before.** While Seeky indexes, p95 of the hybrid stage was 398 ms before and 521 ms after. Each program
  had one run on this busy computer, so how much of the difference comes from this wave is not known. Wave 6 works on exactly this and
  measures it again.
- **R2 was not measured**: it needs an index of `sdc-m`.

## 3. Analysis

- **What the score does better.** On the closed half the largest gains are a name and a detail (+53.2), data files (+50.6), and content
  with prepositions and articles (+41.9). The old order joined lists by their positions, and a file with one of two words could pass a file with both.
- **Conceptual questions do not gain.** They have no word of the file, so only the meaning can find it, and the old order gave that list a
  fixed share. The difference is inside the interval in both halves.
- **The first fit failed.** No setting passed the guards, because a word that no file has took away the share of the
  words that files do have. ADR-0115 changed that rule, and the fit ran again (decision D35).
- What the reference report says about the limits of the grades holds here too: no person has checked them.

## 4. Decision and follow-ups

- The new order is adopted under one condition: the maintainer judges 30 pairs of real searches without knowing which side is new
  (maintainer queue). The pairs were made from the copy of the real index and stay on that computer.
- The share of the reranker is 0.35 ([ADR-0110](../../../adr/0110-one-relevance-score.md)), and it stays off by default. Wave 7 decides.
- `usual_cosine_range` of `bekko-a8m` is 0.1357 [0.1314, 0.1415], measured on 946 questions of `dev`. No published model names it yet; all runs here
  are without it.

## 5. Reproduction

```text
seeky-bench eval --corpus sdc-desk --split dev --judgment-set sdc-desk-v1 --config tools/seeky-bench/configs/app-cpu.json --data-dir <index> --output <out> --code-enabled
seeky-bench eval --corpus sdc-desk --split test --config tools/seeky-bench/configs/app-cpu.json --data-dir <index without source code> --output <out> --confirmation <declaration>
seeky-bench compare --pair <before>,<after> --allow-config-change ADR-0110 --output <out>
seeky-bench desk-check --index <dir of sdc-desk> --questions-from <index of Wave 1> --output <out> --config no-reranker.json
```

The records, the declaration, and the entry of the closed half are in the private repository `seeky-bench-data` (decision D31 of the plan).
