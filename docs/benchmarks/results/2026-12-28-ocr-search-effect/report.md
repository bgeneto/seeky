# 2026-12-28 — OCR: the effect of SumoOCR tiny on search

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-27-sumoocr-default](../../../plans/2026-12-27-sumoocr-default/plan.md), step S3.3; SPEC-0009, ADR-0130 |
| Hypothesis | With the texts of SumoOCR tiny (FP32) in the index, search is not worse than with those of PP-OCRv6 tiny |
| Gate(s) | Q2 (no group of at least 50 questions loses more than 2.0 points of nDCG@10); the second condition of the plan (printed pages); O1 to O4 |
| Decision | Both conditions of the plan hold. SumoOCR tiny becomes the default (ADR-0130) |
| Commit | `seeky-bench` for the search: `0c1a4db7`; for O1, O2, O4, and the energy: the same engine code for OCR (`c39ccd38`) |
| Config hash | `ef65fe7a` (PP-OCRv6 tiny), `c698fcd7` (SumoOCR tiny); they differ only in the name of the model. The ranking is the one that ships (`a370d479`) |
| Hardware tier | T2 workstation: Intel Core Ultra 7 270K Plus (8 performance and 16 efficient cores), RTX 3090, Windows 11 |

## 1. The answer

**Search gets better with the new model on scans, and stays the same everywhere else.** On the desk corpus nDCG@10 rises by 2.3 points [+1.4, +3.3] over all
988 questions, and by 19.9 points [+9.5, +30.8] on the 52 questions about a scanned page. No group loses more than 2.0 points. On the pages of printed books the place of the right page
is the same for all 240 questions: both models read them well enough.

## 2. Setup

- **One index for each model, nothing else different**: the same program, the same files, a new index each time, on the processor. Both indexes hold 5,999
  documents, 83,896 passages, and 545 pages read by OCR. The models give the same text on 160 of these 545 pages.
- **(a) The desk corpus**: `sdc-desk` with pictures and code, 988 questions of the `dev` split of `sdc-desk-v1`. 52 of them are of the kind `scan`: some words of
  a scanned page. In other kinds, 58 more questions have a scan as the right answer.
- **(b) The printed pages**: the same corpus and the 120 printed pages of the [comparison of the models](../2026-12-27-ocr-sumoocr/report.md) (books in the public domain; clean, scanned, and
  poor; 24 for each of five languages). Two questions for each page, made by a rule that was fixed before the first run
  (`tools/seeky-bench/scripts/ocr_search.py`): `words`, the three rarest words of the first half; `piece`, six words in a row of the second half.
- **Neither set favors a model.** Both make their questions from the true text of the page, not from what a model has read. (The plan had said that the `scan` questions of (a) came from
  text of the old model. That is wrong; D10 of the plan.)
- The two models run with step S3.5 of the plan: the text of a line no longer depends on the other lines of its batch.

## 3. Results

### (a) The desk corpus

| Questions | Number | nDCG@10, PP-OCRv6 | SumoOCR | Difference, points |
|---|---:|---:|---:|---:|
| all | 988 | 88.1 | 90.4 | **+2.3** [+1.4, +3.3] |
| Portuguese | 419 | 85.3 | 89.1 | +3.8 [+1.9, +5.8] |
| English | 462 | 90.7 | 92.2 | +1.5 [+0.6, +2.6] |
| kind `scan` | 52 | 53.8 | 73.7 | **+19.9** [+9.5, +30.8] |
| kind `number_swapped` | 52 | 83.8 | 94.2 | +10.4 [+3.5, +18.7] |
| kind `function_words` | 52 | 83.3 | 92.1 | +8.8 [+2.2, +16.7] |
| kind `content` | 52 | 96.2 | 100.0 | +3.8 [0.0, +9.6] |
| kind `quotes_and_minus` | 52 | 93.1 | 96.2 | +3.0 [0.0, +8.0] |
| kind `typed_filter` | 52 | 86.6 | 84.7 | −1.8 [−5.8, +0.3] |
| the other 13 kinds | 676 | | | 0.0 |

- **Q2 passes.** No group loses more than 2.0 points. The only loss is of one question of `typed_filter`, whose page falls from the first place to the 55th.
- The right page is first for 65 % of the `scan` questions, not 40 %. All 52 are found among the first 100, not 50.
- **Only questions about scans change**: 42 of the 988, and each of them has a scanned page as its answer. 38 get better and 4 worse.
- **The reason is plain: the new model reads more of the words.** The 52 `scan` questions have 234 words of three letters or more. In the index with the old model the right page has 141 of them, with the
  new one 196. All words are there for 6 and 22 questions. 21 of the 23 questions whose page moves up have more words than before.

### (b) The printed pages

240 questions, two for each of 120 pages. The interval draws pages, because the two questions of a page depend on each other.

| Questions | Number | nDCG@10, both models | Difference | Recall@10, both models |
|---|---:|---:|---:|---:|
| all | 240 | 94.8 | 0.0 [0.0, 0.0] | 98.3 |
| `words` | 120 | 100.0 | 0.0 | 100.0 |
| `piece` | 120 | 89.5 | 0.0 | 96.7 |

- **The condition holds**: the lower end of the interval is 0.0, and the limit is −2.0.
- **An exact zero looks like an error, so it was checked.** The indexes are different: 114 of the 120 pages have another text, and the lists of results differ for 237 of the 239 questions that have
  one. But the right page keeps its place in each of them.
- **The reason is that these pages are easy.** Of their 36,263 different words the old model misses 0.28 % and the new one 0.14 % (without regard to case, accents, and punctuation, as
  the search sees them). Of the 1,080 words in the questions the old one has 1,079 and the new one 1,078. So this set can show a loss, but it could hardly show a gain.

### Speed, memory, and energy with today's code

The change of S3.5 makes smaller batches, so speed and energy were measured again, for both models, on a quiet computer (19 to 26 W at rest): 30 pages, 3 accepted runs of at least 20 s in random order.
One run was rejected, because the card was still cooling down.

| How it runs | Model | Pages/s | Processor above rest | Card above rest | Processor + card, kJ per 1,000 pages |
|---|---|---:|---:|---:|---:|
| Default mode, processor | PP-OCRv6 tiny | 2.09 | 27 W | 2 W | 13.6 (13.3 to 13.7) |
| | SumoOCR tiny | **2.78** (+33 %) | 26 W | 1 W | **9.7** (8.4 to 10.1), −29 % |
| Full speed, processor | PP-OCRv6 tiny | 2.99 | 82 W | 1 W | 28.1 (27.6 to 29.1) |
| | SumoOCR tiny | **3.90** (+31 %) | 82 W | 1 W | **21.3** (21.0 to 21.4), −24 % |
| Full speed, card | PP-OCRv6 tiny | 3.61 | 21 W | 76 W | 27.1 (26.6 to 27.2) |
| | SumoOCR tiny | **5.34** (+48 %) | 20 W | 80 W | **18.6** (18.3 to 18.7), −31 % |

Time of a page and memory, median of 3 runs over the same 30 pages, with all threads:

| Model | On | Page, median | Page, p95 (O1, at most 2,000 ms) | Memory added (O2, at most 1,000 MB) | Empty pages with text (O4b) |
|---|---|---:|---:|---:|---:|
| PP-OCRv6 tiny | processor | 346 ms | 491 ms | 819 MB | 0 of 60 |
| SumoOCR tiny | processor | 267 ms | 365 ms | 700 MB | 0 of 60 |
| PP-OCRv6 tiny | card | 270 ms | 405 ms | 920 MB | 0 of 60 |
| SumoOCR tiny | card | 185 ms | 254 ms | 536 MB | 0 of 60 |

**O1 to O4 hold** on this computer (T2; their tier is T1, which was not measured): the pack has 4.3 MB (O3, at most 150 MB), and the new model adds no word on the 40 clean pages (O4a, at most 0.5 %; the old one 0.01 %).
O2 has no sample after the idle unload, and 60 empty pages cannot resolve the 1 % of O4b.

### The text of a line no longer depends on its batch (S3.5)

The 420 public pages of the comparison (120 printed pages and 300 real forms), with each model before and after the change. Quality is the same or slightly better in every language, and the card now
reads what the processor reads:

| | PP-OCRv6, before | after | SumoOCR, before | after |
|---|---:|---:|---:|---:|
| Pages that the processor and the card read differently, of 420 | 278 | 9 | 239 | 5 |
| Wrong characters, print | 0.39 % | 0.39 % | 0.14 % | 0.14 % |
| Wrong words, print | 1.89 % | 1.87 % | 0.59 % | 0.59 % |
| Word F1, forms: Portuguese | 91.1 | 91.4 | 91.8 | 91.7 |
| English | 73.4 | 73.5 | 77.2 | 77.2 |
| Spanish | 93.5 | 93.6 | 93.9 | 93.9 |
| French | 86.1 | 86.1 | 87.2 | 87.3 |
| German | 93.6 | 93.7 | 93.9 | 94.0 |
| Italian | 90.5 | 90.6 | 91.7 | 91.9 |

## 4. Analysis

- **Why the desk corpus shows a gain and the printed pages do not.** The scans of the desk corpus are harder to read: the old model has 60 % of the words of their questions, the new one 84 %. On the printed
  pages both have more than 99 %. A better model pays where the page is bad.
- **The old model starts lower than its earlier numbers.** The [report of the search plan](../2026-12-27-search-plan-end/report.md) has 53.5 for `scan` and this one 53.8, so nothing has made the old model worse here.
- The gain is not one of the ranking: both runs use the same one, and the questions that do not ask for a scan have the same score to the last digit.

### What these numbers do not prove

- (a) has only 52 questions about scans alone, and its scans are **made**: clean text that a program drew, turned, and blurred. The interval is wide.
- Not measured, from methodology §8.8: photos of documents, tables, several columns, and the damage of real old scans beyond the 300 forms of the first comparison. Those forms were
  scored by their words, not by a search.
- One computer, and one index for each model. The ranking was tuned with the texts of the old model; nothing was tuned here.
- The numbers of (a) are not comparable with earlier reports on `sdc-desk-v1` that did not read pictures.

## 5. Decision and follow-ups

- **SumoOCR tiny in FP32 becomes the default** (ADR-0130). The files wait for the maintainer, who publishes the asset release (`maintainer-queue.md`).
- What was read with the old model stays as it is (ADR-0129). So an existing index keeps the old texts of its scans, and gets this gain only for new and changed files.
- Worth a plan of its own, as before: cut the lines from the full page.

## 6. Reproduction

```text
python tools/seeky-bench/scripts/ocr_search.py corpus ...        (the root of (b): sdc-desk, the 120 pages, and their questions)
SEEKY_OCR_DIR=<pack> seeky-bench index --corpus sdc-desk --config tools/seeky-bench/configs/app-cpu.json --with-images --code-enabled --fresh ...
seeky-bench eval --corpus sdc-desk --split dev --code-enabled --judgment-set <sdc-desk-v1|ocr-print-v1> ...
seeky-bench compare --baseline <old> --candidate <new> --allow-config-change ADR-0130 ...
python tools/seeky-bench/scripts/ocr_search.py scores --pair <old>,<new> ...
seeky-bench ocr --pages <30 pages> --no-text 60 --repetitions 1 --seed 2026-12-27 --backend <cpu|webgpu> ...
python tools/seeky-bench/scripts/modes.py --bench <seeky-bench> --cases <the cases of energy.json> --rounds 3 --quiet-watts 32 ...
```

The comparisons as the tool wrote them: [`compare-desk.json`](compare-desk.json), [`compare-print.json`](compare-print.json), [`scores.json`](scores.json). Every run of the energy: [`energy.json`](energy.json); time and memory:
[`time-memory.json`](time-memory.json); quality before and after S3.5, with O4a: [`quality-batches.json`](quality-batches.json). The questions and the answers of both sets are not
published, only their numbers.
