# 2026-12-28 — indexing: the two speeds at the end of the plan

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-27-economical-and-full-speed-modes](../../../plans/2026-12-27-economical-and-full-speed-modes/plan.md), S4.2 and S5.1; SPEC-0007 R2, R3, R6 |
| Hypothesis | The targets of the plan, in the whole engine: a default with at most 40 % of the power, and a full speed with at least 2 times the speed of that default on the processor and 1.3 times the old one with a graphics card |
| Gate(s) | S5, I3, R3 (all reported; the computer is T2, so no budget is verified) |
| Decision | Keep both modes. **S5 meets its budget for the first time. Missed: the power of the default with small text files and with scans (49 and 50 % instead of 40 %), and full speed with a graphics card for mixed files and scans (1.05 and 1.13 times instead of 1.3), and on the processor for scans (1.7 times instead of 2)** |
| Commit | Now: `b43ad3a6`. End of Wave 3: `7be8c9bc`. Before: `65f9e71e` |
| Config hash | none; the models that ship (text `bekko-a8m`, OCR PP-OCRv6 tiny) |
| Hardware tier | T2 workstation: Intel Core Ultra 7 270K Plus (8 performance and 16 efficient cores, 24 logical processors), RTX 3090, Windows 11 |

## 1. Setup

- `seeky-bench modes --work engine`: a new index of one folder by the whole engine, 28 cases that take turns in a random order. The program of before and of now run in the
  same session.
- Three folders: **text** (901 small files that give one job for the model), **mixed** (1,576 files with 35,215 passages; 771 are PDF files), and **scans** (12 PDF files with
  120 pages for OCR).
- Values are the median of the accepted runs: 2 for most cases, 5 for one, 1 for five. **The session was stopped in its third round**, because the speeds of the first two agree
  within 6 %. Differences in speed below 6 % are ties here; the power varies more (its range is in the summary). 4 runs were rejected, because the power at rest moved by more than 8 W.
- **"Before" is not 0.7.9.** It is the engine after Wave 1, whose threads no longer spin while they wait. 0.7.9 needs more power than that, so the savings of the default
  are a lower bound.
- W and J are above the power at rest unless the text says otherwise. No other program ran, and nothing was built.
- All runs: [`runs.json`](runs.json). The table of all 28 cases: [`summary.md`](summary.md).

## 2. Results

### The targets of the plan

| Target | Text | Mixed | Scans | |
|---|---:|---:|---:|---|
| **Default:** power of the processor, at most 40 % of before | 49 % | 35 % | 50 % | **missed** for text and scans |
| Default: energy for a file, not above before (above rest) | 78 % | 79 % | 75 % | met |
| Default: dedicated card within 3 W of rest | 0.3 to 1.2 W; one run 21 W | −0.1 to 1.5 W | −2.2 to 1.5 W | met, but for one run (section 3) |
| Default: at least 80 % on the efficient cores | 97 % | 98 % | 95 % | met |
| **Full speed**, processor: at least 2 times the default of now | 3.0 | 2.7 | 1.7 | **missed** for scans |
| Full speed, card: at least 1.3 times the default of before with the card | 3.2 | 1.05 | 1.13 | **missed** for mixed files and scans |
| Full speed: never slower than the default of before | 2.1; card 3.2 | 1.27; card 1.05 | 1.20; card 1.13 | met |
| S5: not above before; the budget is 1.5 | 1.1 to 1.2 | not measured | not measured | **met** |

### Speed and energy

| Folder, choice of the processor | | Files/s | Processor | Card | Energy for 1,000 files | The same with the power at rest |
|---|---|---:|---:|---:|---:|---:|
| Text, CPU | default before | 84.6 | 72 W | 0 W | 0.85 kJ | 1.43 kJ |
| | **default now** | 59.9 | 35 W | 1 W | 0.66 kJ | 1.50 kJ |
| | full speed before | 82.9 | 74 W | 1 W | 0.90 kJ | 1.50 kJ |
| | **full speed now** | 179 | 144 W | 1 W | 0.81 kJ | 1.08 kJ |
| Text, WebGPU | default before | 82.4 | 31 W | 98 W | 1.56 kJ | 2.17 kJ |
| | **default now** | 60.0 | 35 W | 1 W | 0.60 kJ | 1.50 kJ |
| | full speed before | 84.2 | 20 W | 86 W | 1.26 kJ | 1.86 kJ |
| | **full speed now** | 261 | 27 W | 127 W | 0.59 kJ | 0.78 kJ |
| Mixed, CPU | default before | 3.79 | 104 W | 0 W | 27.0 kJ | 40.0 kJ |
| | **default now** | 1.75 | 36 W | 1 W | 21.3 kJ | 47.1 kJ |
| | full speed before | 4.45 | 124 W | 0 W | 27.7 kJ | 39.4 kJ |
| | **full speed now** | 4.80 | 135 W | 0 W | 28.1 kJ | 38.5 kJ |
| Mixed, WebGPU | default before | 9.03 | 19 W | 195 W | 23.7 kJ | 29.5 kJ |
| | **default now** | 1.75 | 33 W | 0 W | 18.8 kJ | 47.2 kJ |
| | full speed before | 9.04 | 18 W | 195 W | 23.6 kJ | 29.4 kJ |
| | **full speed now** | 9.48 | 21 W | 198 W | 23.0 kJ | 28.1 kJ |
| Scans, CPU | default before | 0.179 | 58 W | 1 W | 328 kJ | 612 kJ |
| | **default now** | 0.123 | 29 W | 1 W | 246 kJ | 629 kJ |
| | full speed before | 0.188 | 69 W | 1 W | 372 kJ | 622 kJ |
| | **full speed now** | 0.214 | 73 W | 1 W | 342 kJ | 588 kJ |
| Scans, WebGPU | default before | 0.199 | 22 W | 72 W | 473 kJ | 723 kJ |
| | **default now** | 0.125 | 27 W | 0 W | 208 kJ | 606 kJ |
| | full speed before | 0.200 | 21 W | 74 W | 477 kJ | 744 kJ |
| | **full speed now** | 0.225 | 20 W | 75 W | 420 kJ | 654 kJ |

One scan has 10 pages. At the end of Wave 3, before the waits were taken away, full speed gave 83.5 files/s for text on the processor and 84.7 on the card.

### A search while Seeky indexes (S5)

`seeky-bench perf`, hybrid stage, 1,200 searches without a break, 3 runs each, warm and cold cache of queries. All values:
[`search-while-indexing.json`](search-while-indexing.json).

| Mode, cache | p95 without indexing, now | p95 while indexing, before | now | Ratio before | Ratio now (budget 1.5) |
|---|---:|---:|---:|---:|---:|
| Default, warm | 6.0 ms | 15.5 ms | 7.2 ms | 2.6 | **1.2** (1.2 to 1.3) |
| Default, cold | 6.6 ms | 16.3 ms | 7.5 ms | 2.5 | **1.1** (1.1 to 1.1) |
| Full speed, warm | 6.0 ms | 15.2 ms | 6.3 ms | 2.5 | **1.0** (1.0 to 1.1) |
| Full speed, cold | 6.6 ms | 18.3 ms | 7.2 ms | 2.8 | **1.1** (1.1 to 1.1) |

**This has a price: while the searches do not stop, the indexing nearly does.** The model finished 35 to 61 passages in the 6 to 8 s of a run.

Real searches have gaps. The same engine with and without the pause of [ADR-0132](../../../adr/0132-indexing-waits-a-moment-after-a-search.md), cold cache, 2 runs each with 85 to 300 searches:

| Gap between two searches | Mode | p95 without the pause | with it | Passages/s without the pause | with it |
|---|---|---:|---:|---:|---:|
| 150 ms (somebody types) | default | 21.5 ms | 7.5 ms | 59 | 1 |
| | full speed | 47.5 ms | 7.4 ms | 161 | 1 |
| 500 ms (single searches) | default | 20.0 ms | 20.8 ms | 63 | 57 |
| | full speed | 50.5 ms | 40.7 ms | 174 | 91 |

A single search every 500 ms finds a lane that has started its next unit already. Its ratio is 3.1 in the default mode and 6.0 at full speed, so **S5 would be missed with such gaps**. It
still takes 21 and 41 ms, a third of the budget of a hybrid search (S2, 120 ms).

### The first index (I3) and the peak of memory

I3 asks for about 100,000 passages in at most 30 minutes, on the processor alone, at full speed. **No corpus of that size was indexed here**: `sdc-s` has 9,397 passages today, not the
100,000 of the methodology, and they are short (187 tokens on average; 370 in the mixed folder).

| Folder | Mode | Before | Now | By proportion, for 100,000 passages |
|---|---|---:|---:|---:|
| Mixed, 35,215 passages | full speed | 355 s | **329 s** | **15.5 minutes** |
| | default | 416 s | 900 s | 43 minutes |
| `sdc-s`, 9,397 passages | full speed | 108 s | **60 s** | 10.6 minutes |
| | default | 107 s | 163 s | 29 minutes |

So full speed is within I3 on this computer, by projection. The peak of the working set over `sdc-s`, one run each: 1,623 MB at full speed (before: 1,651) and 1,687 MB in the default
mode (before: 1,612). R3 allows 1.75 GB with `sdc-m`, which does not exist here, so R3 is not verified. Values: [`first-index.json`](first-index.json).

### Where the time goes (S4.2)

`modes --stages`, one run each. The share of the time in which the thread that feeds the model does each thing; all spans: [`stages.json`](stages.json).

| Case | Text model | OCR model | Drawing | Preparing (tokens, titles) | Waiting for the store | Loading a model |
|---|---:|---:|---:|---:|---:|---:|
| Text, full speed, CPU | 92 % | | | 6 % | 0 % | |
| Text, full speed, card | 60 % | | | 5 % | 0 % | 33 % |
| Text, default, CPU | 97 % | | | 2 % | 0 % | |
| Mixed, full speed, CPU | 81 % | 11 % | 1 % | 3 % | 3 % | |
| Mixed, full speed, card | 75 % | 14 % | 2 % | 5 % | 2 % | 1 % |
| Scans, full speed, CPU | 3 % | 94 % | in parallel | | | |
| Scans, full speed, card | 2 % | 92 % | in parallel | | | 2 % |
| Scans, default, CPU | 4 % | 90 % | 4 % | | | |

The lane that reads and splits the files rests in 49 to 93 % of the time at full speed. For scans the OCR column is the thread that reads (83 to 85 %) and the page that the lane reads by
itself (9 %).

## 3. Analysis

- **The two modes differ now, which was the reason for the plan.** At full speed, the processor does 3.0 times (text), 2.7 times (mixed), and 1.7 times (scans) as much as in the default mode, with
  about 4 times the power for text and mixed files.
- **Small files gained most**, 2.1 times on the processor and 3.2 times on the card, because the lanes waited after every file (S4.7, S4.8). Large files gained little: there the engine already kept
  the model at work, so the model itself is the limit. **That is why the card misses 1.3 times for mixed files and scans:** the models already
  work in about 90 % of the time, so without any other work it would be at most 1.2 times.
- **The default saves energy only on a computer that is on anyway.** Above the power at rest a file costs 21 to 25 % less on the processor. With the power at rest counted, text costs 5 % and scans
  3 % more (ties), and **mixed files 18 % more**, because the work takes 2.2 times as long. What the default gives there is less heat, less noise, and free cores.
- **For mixed files the default takes more than twice as long.** The earlier report said 1.4 times; that holds for small text files and scans.
- **The card against 4 efficient cores for text** (question of ADR-0125): above rest they are equal, 0.59 against 0.60 to 0.66 kJ. With the power at rest counted the card needs half, because it is done
  4 times as fast. For mixed files it needs 8 to 23 % more above rest and 40 % less with the rest, and for scans 70 to 100 % more above rest.
- **The run with the card at 21 W** was the first of the five of "text, default, CPU". Its engine may not use a card at all, the time and the processor were the same, and the other four show
  0.3 to 1.1 W. Something else in Windows woke the card. The run stays in the table.
- Full speed asks for fast cores and does not name them. Windows then gave 52 to 63 % of the work on the processor to the 16 efficient cores, which are two thirds of all cores.
- Quality was not measured again: both modes use the same model, the same batches, and the same passages, and every run embedded all files of its folder without a failed job.

Threats to validity: one computer; few runs for each case; no processor with one class of core, no notebook, no Windows 10 ([checks for the
maintainer](../../../plans/2026-12-27-economical-and-full-speed-modes/other-computers.md)).

## 4. Decision and follow-ups

- **ADR-0125 stays, also the rule that the default leaves the card alone.** For text the card would now save energy on a computer that is on only for the index, but it draws 127 W, and a quiet default is
  what the maintainer asked for. Who wants the card has the switch and full speed.
- **S4.3 and S4.5 of the plan are not built.** Preparing the next window ahead can save at most the 3 to 6 % that preparing takes, and the lane that reads files already waits for the model.
- The methodology says that `sdc-s` has about 100,000 passages. With the splitting of today it has 9,397. The next measurement of I3 on T1 needs a larger corpus; this report uses the mixed folder.
- What would make mixed files and scans faster is a faster model. The next OCR model is measured in its own [report](../2026-12-27-ocr-sumoocr/report.md).

## 5. Reproduction

`tools/seeky-bench/scripts/modes.py` with the cases in `runs.json` and `--quiet-watts 32`; `seeky-bench perf --suite interference` with `--indexing-mode` and `--search-gap`;
`seeky-bench modes --work engine --stages`. Release builds of the commits above; the program of before is `65f9e71e` with the `seeky-bench` of `b8e5e191`. The build without the pause sets
`QUERY_PAUSE` to zero. The folders come from the public corpora `sdc-s` and `sdc-desk`.
