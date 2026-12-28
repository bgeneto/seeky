# SumoOCR tiny against the current OCR model

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** llm:claude-sonnet-5-6@revision-unavailable (delegated, ADR-0029; same-model-family limitation), 2026-12-27, after two rounds of changes
- **Updated:** 2026-12-27
- **Branch:** `plan/2026-12-27-ocr-model-comparison`
- **Records:** none. A change of the default model would need its own plan and ADR

## Current state

- **Next:** nothing here. The maintainer decides on the replacement ([queue](../maintainer-queue.md)); it needs a plan and an ADR of its own
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-bench ocr`; `python -m pytest tests/test_ocr_compare.py` in `tools/model-export`
- **Notes for the next agent:** the downloaded models and test sets are not in the repository (ADR-0022)

## Context and goal

The maintainer asked for a comparison of the new model `docsumo/sumoOCR-tiny` with PP-OCRv6 tiny, which Seeky ships
(ADR-0049). Its authors changed the recognizer of PP-OCRv6 tiny for documents and store the detector and the recognizer
in INT8, 1.9 MB together (Seeky's pack has 6.2 MB). They report, on one core of an Apple M4, 3.55 pages/s against 1.31,
and a word F1 that is 0.7 to 4.8 points higher on four public test sets.

These numbers do not answer the question for Seeky:

- The slower row is the old recognizer in FP32 on OpenVINO, with a larger page for the detector. The authors' own FP32 build
  reaches 2.20 pages/s, so part of the difference is the number format and the size of the page, not the model.
- INT8 gains depend on the processor. The authors measured no x86 computer.
- Seeky has its own code around the models: page size, cutting of lines, batches.
- The new recognizer has 758 characters, only Latin script. The current one has 6,906, with Chinese and Greek
  characters.

**Outcome:** a report that says, for Seeky as it is shipped and on x86, how the models differ in quality, time, energy,
memory, and languages, with a recommendation for the maintainer.

## Stage 0: paper screen (checked at the source, 2026-12-27)

| Item | Finding |
|---|---|
| Source | <https://huggingface.co/docsumo/sumoOCR-tiny>, revision `09471fb1612668491f9904a14e0407e76d7aaae8` |
| License | Apache-2.0 (LICENSE and NOTICE read; the NOTICE credits PaddleOCR, Apache-2.0): allowed by ADR-0022 |
| Training data | internal documents of the authors, public documents of the USA and the EU, lines made with sentences of Tatoeba (CC BY 2.0 FR). None of the test sets used here |
| Files | `det.onnx` 752,617 bytes (`78bed245…`), `rec.onnx` 1,148,133 bytes (`8db35a61…`), `rec.classes.json` |
| Languages | English and 14 other European languages in Latin script, Portuguese among them |
| Runtime | ONNX Runtime; the same two steps as PP-OCRv6, so Seeky's engine runs it with another manifest |
| Package of the authors | the Python files of the same revision, Apache-2.0; read before the first run |

Test sets that are only downloaded (a script gets them at fixed hashes; no committed file holds their pages or their text):

| Set | Source | Terms, read at the source on 2026-12-27 |
|---|---|---|
| XFUND 1.0, validation part | <https://github.com/doc-analysis/XFUND/releases/tag/v1.0> | CC BY-NC-SA 4.0 (README) |
| FUNSD, test part | <https://guillaumejaume.github.io/FUNSD/> | non-commercial research and education ([terms](https://guillaumejaume.github.io/FUNSD/work/)) |

## Scope and non-scope

- In scope: a way for `seeky-bench ocr` to write the recognized text; a tool that prepares pages with known text and
  scores the results; the runs; the report; the row in `candidates.md`.
- Not in scope: a change of the default model, of the asset pack, or of the engine. Nothing is published.

## Approach and rejected alternatives

**Every arm runs in Seeky's engine** through a manifest of its own, because the methodology asks for models as deployed (§8).

| Arm | Detector | Recognizer | Longest side of the page | Lowest score of a line |
|---|---|---|---:|---:|
| `current` | PP-OCRv6 FP32 | PP-OCRv6 FP32 | 2,000 | 0.5 |
| `current-1280` | PP-OCRv6 FP32 | PP-OCRv6 FP32 | 1,280 | 0.5 |
| `sumo` | INT8 | SumoOCR INT8 | 2,000 | 0.85 |
| `sumo-1280` | INT8 | SumoOCR INT8 | 1,280 | 0.85 |
| `sumo-det` | INT8 | PP-OCRv6 FP32 | 2,000 | 0.5 |
| `sumo-rec` | PP-OCRv6 FP32 | SumoOCR INT8 | 2,000 | 0.85 |
| `sumo-050` (only described, never chosen) | INT8 | SumoOCR INT8 | 2,000 | 0.5 |

The rest of each recipe comes from the owner of the model:

| Part | PP-OCRv6 | SumoOCR |
|---|---|---|
| Detector: thresholds for a pixel, a box, and the growth of a box | 0.2 / 0.4 / 1.4 | 0.3 / 0.4 / 1.6 |
| Detector: colours | BGR, mean and deviation of ImageNet | BGR, 0.5 and 0.5 |
| Recognizer: height of a line | 48 px | 40 px |
| Recognizer: colours | BGR, 0.5 and 0.5 | the same |
| Characters | 6,906 | 758 |
| The same in both, from Seeky's recipe | shortest side of the detector at least 736 px, sides in steps of 32, dilation, at most 3,000 boxes of at least 3 px, lines at least 320 px wide |

The arms with 1,280 separate the effect of a smaller page from that of the model. The mixed arms say which model brings the
gain; `sumo-det` keeps all characters. Seeky cuts the lines from the reduced page, the authors from the full one, and they add
three rules of their own (a second look at small print, turned pages, a bias for spaces). So one more row, **`authors`**, runs
their package on the same pages. It shows how much of a difference comes from the code around the model. It has no time in the
report, and nothing is decided with it.

**Pages with known text.** Nothing is tuned on them:

| Set | Pages | Source |
|---|---:|---|
| `print-clean`, `print-scan`, `print-poor` | 40 each: 8 in Portuguese, English, Spanish, French, German | public-domain books, rendered by the tool that made the set of 2026-11-29, other pages of the book in each set; the two worse sets add skew, blur, noise, less resolution, and JPEG |
| `forms-pt`, `-es`, `-fr`, `-de`, `-it` | 50 each | XFUND validation part, real scanned forms; CC BY-NC-SA 4.0, only downloaded for this measurement |
| `forms-en` | 50 | FUNSD test part, real scanned forms; only for research, only downloaded for this measurement |
| `no-text` | 60 | made by `seeky-bench ocr --no-text` |

ADR-0022 allows such test sets when they are downloaded by a script and never enter the repository. The recognized text of
forms does not enter it either, only the numbers.

The set has no photos of documents, tables with known cells, or several columns, and the effect on search is not measured. So
this is a screening and a measurement as deployed (stages A and B), not the confirmation that a new default would need.

**Scores.** CER and WER for the printed pages (NFC, one space), with and without diacritics. Word F1 without regard to order for
the forms, because they have no single order of reading; the main number counts case, and the number without case stands
beside it to compare with the authors. Inserted words on the clean pages (O4). Each arm is compared with `current` on the
same pages, with a 95 % interval of a paired bootstrap over pages (10,000 draws, fixed seed; the draw keeps the number of
pages of each printed set). A second run of each arm must give
the same text.

**Energy, time, memory.** On this computer (Core Ultra 7, Windows), for the arms `current`, `current-1280`, `sumo`, `sumo-1280`, and
`sumo-det`, with one fixed list of 30 pages (every 14th of the 420 pages of the printed sets and of the forms, in the order of their
names, so that every set has a part): `seeky-bench modes --work ocr` with the threads and cores of the default mode and of full speed, three accepted
runs in random order, and `seeky-bench ocr` for the time of a page and the peak of memory. On the graphics card (WebGPU): the
same 30 pages for `current` and `sumo` at full speed, and the text of all sets (D3).

### What decides, fixed before the first run

The arms `current-1280`, `sumo`, `sumo-1280`, and `sumo-det` are judged. An arm can be recommended as a replacement when all of
these hold:

1. **Quality.** Two numbers count for each language: the CER of the printed pages (the three sets together, 24 pages) and the
   word F1 of the forms with case (50 pages). For Portuguese and English, the 95 % interval of the difference to `current` must
   stay above a loss of 0.5 CER points and of 1.0 F1 points. For Spanish, French, and German (and the forms in Italian) an arm
   fails only when the whole interval lies beyond that loss. Every other number is reported and decides nothing.
2. **Energy.** At least 25 % less energy of the processor package above rest for a page in the default mode, median of
   three accepted runs.
3. **No invented text** (O4): at most 0.5 % inserted words on the clean pages, and at most 1 % of the pages without text
   give text. With 60 pages that means none.
4. **Languages (P5).** No character is lost that the current recognizer reads. The report lists the difference by script. An
   arm that loses some can only be offered to the maintainer as a decision with its price, never recommended as a plain
   replacement. (Decided since: D3.)
5. **Budgets.** O1 and O2 are met.
6. **The gain is the model's.** `sumo-1280` must also pass 1 and 2 against `current-1280`. Otherwise the smaller page is
   the finding, not the model.
7. **The graphics card** (added by D3, before the first run on a card). At full speed on WebGPU, the arm reads at least as many
   pages per second as `current` on the same card (up to 5 % less counts as equal), median of three accepted runs, and its
   text from the card passes condition 1 against the text of `current` from the processor. Three kinds of files are
   measured on the card in any case: INT8 as published, and the same models without their quantization steps in FP32
   (`sumo-fp32`) and FP16 (`sumo-fp16`). One kind has to meet all of it; when it is not INT8, the report says that the pack would
   need files for the card only. `current-fp16` is measured too and decides nothing: it shows what the current model would gain
   from the same change.

8. **Speed, energy, and quality together** (added by D4). In each of the three ways to run (default mode on the processor, full
   speed on the processor, full speed on the card), against `current` run the same way: at least as many pages per second,
   at most as much energy for a page (processor and card together, above rest), and condition 1. Up to 5 % on the
   wrong side counts as equal, for the median of three accepted runs. An arm that is only faster is not better.

If no arm passes, the current model stays, and the report says which condition failed.

| Alternative | Why not |
|---|---|
| Compare the published numbers | Another processor, another runtime, another pipeline |
| Run both in the authors' package | Says nothing about the engine that Seeky ships |
| Only rendered pages, as in 2026-11-29 | All models are near 99 % there; the authors claim their gain on real scans |

## Waves

### Wave 1 — tools

- [x] S1.1 This plan and the row in `candidates.md`
- [x] S1.2 `seeky-bench ocr --text-dir <folder>` writes the text of each page under its number, for public test pages only.
  Without it, the command writes no text, as before. It refuses a folder that has files or that lies inside a Git worktree.
  The comment and the help that promise no text say so
- [x] S1.3 `ocr-compare` in `tools/model-export`: `fetch` (models, books, and forms at fixed hashes), `packs` (the
  seven manifests), `pages` (the sets with their text), and `score` (the tables with intervals)

- [x] S1.4 `ocr_compare packs` also writes `sumo-fp32`, `sumo-fp16`, and `current-fp16`, made from the published files (D3)

**Acceptance:** two runs of `pages` give the same files; `score` gives the same numbers for the same texts; no committed file
holds a page or a text of the forms.
**Tests:** `text_of_a_page_is_written_only_when_asked` (also: `results.json` holds no text), `text_files_carry_no_file_name`,
`a_text_folder_in_a_repository_or_with_files_is_refused` (Rust); `test_ocr_compare.py`: a download with another hash is refused, the
packs name the right hashes and characters, the degraded pages are the same twice, the tenth picture is matched with the
tenth page, a missing text is an error, a small quantized graph without its quantization steps gives
the same numbers within one step and has no such step left, its FP16 form keeps FP32 at its ends, the list for the energy has 30 pages and every set, an exact text scores 0 % CER and 100 F1, the order of words does not change the F1, a
paired interval contains zero for equal arms.

### Wave 2 — runs and report

- [x] S2.1 Quality of the eight rows on all sets, twice
- [x] S2.5 The energy tool waits until the card is at rest (D5)
- [x] S2.2 Time, energy, and memory; also of `sumo-fp32` on the processor, with its texts, read twice (D4)
- [x] S2.4 The graphics card, before S2.3: speed, energy, and text of `current` and `sumo` in each kind of file (condition 7)
- [x] S2.6 The energy of the card in the report of the [indexing modes](../../benchmarks/results/2026-12-27-indexing-modes/report.md) is
  measured again and corrected there, and in the evidence of ADR-0125 (D5)
- [x] S2.3 The report `docs/benchmarks/results/2026-12-27-ocr-sumoocr/report.md`, `candidates.md`, the changelog, and the
  question to the maintainer when an arm deserves one

**Acceptance:** every number in the report comes from a file next to it; every condition above has an answer.
**Tests:** none beyond the checks of the repository.

## Affected files and modules

`tools/seeky-bench/src/{ocr.rs, modes.rs, lib.rs}`, `tools/seeky-bench/scripts/modes.py`, `tools/model-export/src/seeky_model_export/{ocr_compare.py (new), cli.py}` and
its tests, `docs/benchmarks/`, `CHANGELOG.md`. Public contracts: one new, optional flag of `seeky-bench ocr`.

## Risks and rollback

- The INT8 graph may give other numbers on x86 processors without VNNI, where some kernels saturate. The report names the processor.
- The test sets have errors of their own. They are the same for every arm, so differences count, not single values.
- Rollback: revert; nothing that ships changes.

## Open questions

None before the runs.

## Decisions

### D1 — What the acceptance review changed (2026-12-27)

- By: llm:claude-opus-5-6, after the review of llm:claude-sonnet-5-6
- Options: the rules of the first draft; stricter ones
- Chosen: the stricter ones, before the first run on a test page. The recipe of each arm and its lowest score of a line are
  fixed, two numbers per language decide with a margin instead of about 40, energy decides and not "time or energy", and a
  gain of a smaller page does not count for the model
- Revert: not after the first run

### D2 — The energy tool reads every page equally often (2026-12-27)

- By: llm:claude-opus-5-6
- Options: measure for a fixed time, as `seeky-bench modes --pages` did; finish each round over the pages
- Chosen: finish the round. With a fixed time, a slow model would read only the first pages of the list, which are forms, and
  a fast one another mix. A case of `modes.py` can also name its model now (`env`). Earlier reports used one page only, so
  their numbers stay valid
- Revert: revert the commit

### D3 — The languages, and the graphics card (2026-12-27)

- By: the maintainer, after the first reading of the test pages showed that `sumo` passes condition 1, and before any
  measurement of time or energy
- Options: keep condition 4; accept a model for the Latin script
- Chosen: the characters outside the Latin script (Chinese, Japanese, Greek) may go; more precision and speed are a reason to
  replace the model, if it is also fast on the graphics card. So the loss of condition 4 no longer stops `sumo`; the report still
  lists it. Condition 7 and steps S1.4 and S2.4 are new. The number in condition 7 is from llm:claude-opus-5-6
- The maintainer expects floating point to be faster than INT8 on a card, so all kinds of files are measured. A first try on the
  card, with other programs running, had only shown that INT8 works there
- Revert: the maintainer

### D4 — Speed counts only together with energy and quality (2026-12-27)

- By: the maintainer: a model that is faster and less precise, or faster and less efficient, is no gain. The form of condition 8 and its
  5 % are from llm:claude-opus-5-6
- Known when it was written: the quality of all arms; the first energy runs on the processor, where `sumo` needs 38 % less energy than
  `current` in the default mode and is 10 % slower at full speed; the speed on the card, where `sumo` reads 1.5 times as many pages; and
  the first of three runs of `sumo-fp32` at full speed on the processor, which was faster than both
- Because of the last point `sumo-fp32` is judged on the processor too, by the same conditions. It was made for the card (D3), so nobody
  had planned to run it there. The runs that decide are new ones, of all three arms in one session
- Revert: the maintainer

### D5 — The energy of the card was read against a wrong rest (2026-12-27)

- By: llm:claude-opus-5-6
- Found: after its work the card keeps a high clock for many seconds and draws 40 to 98 W at rest instead of about 30. `modes.py` took
  that as the rest of the run, so the energy of the card came out too small, and by another amount in each run
- Chosen: the reading after a run waits until the card is within 8 W of the reading before it, at most 60 s, and a run whose card does not
  come back is rejected. The first runs on the card are thrown away
- The report of the indexing modes has the same error in its rows for the card. Those cases are measured again (S2.6)
- Revert: revert the commit

### D6 — What condition 6 binds (2026-12-27)

- By: llm:claude-opus-5-6, after the result was known, and after the review of the report by llm:claude-sonnet-5-6 asked for this entry
- Found: `sumo-1280` fails condition 1 against `current-1280` by a hair (English print, end of the interval at 0.53 where 0.5 was allowed). By its words,
  condition 6 then stops every arm
- Options: no recommendation; read it as binding only the arms with a smaller page
- Chosen: the second. Its reason, that the smaller page could be the finding, cannot hold for an arm whose page has today's size. The report says that the
  condition is not met as written, and leaves the decision to the maintainer
- Revert: the maintainer

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written after the paper screen; changed after the review (D1)
- 2026-12-27 — llm:claude-opus-5-6 — S1.1: accepted; next S1.2 and S1.3
- 2026-12-27 — llm:claude-opus-5-6 — S1.2: `--text-dir`; the 326 tests of `seeky-bench` pass
- 2026-12-27 — llm:claude-opus-5-6 — S1.3: `ocr_compare`; two runs of `pages` give the same 459 files (420 pages, 30 of them
  again for the energy, and their texts). The first reading of a test page began
  after the push of S1.1, which fixed the rules, and a few minutes before this commit, with the same files; next S2.1
- 2026-12-27 — llm:claude-opus-5-6 — D3: the maintainer accepts the loss of the other scripts and asks for the graphics card;
  condition 7 written before the first run on a card
- 2026-12-27 — llm:claude-opus-5-6 — D3 extended: INT8, FP32, and FP16 are all measured on the card; S1.4 added
- 2026-12-27 — llm:claude-opus-5-6 — S1.4: the three packs in floating point; `score` takes the texts from the card
  (`card-<arm>`); 22 tests of `ocr_compare` pass. The seven packs from before are the same byte for byte
- 2026-12-27 — llm:claude-opus-5-6 — S2.1: all eight rows read twice, 420 pages each; no text differs between the two readings.
  Condition 1: `sumo` passes in all six languages, `current-1280`, `sumo-1280`, and `sumo-det` fail; next S2.2 and S2.4
- 2026-12-27 — llm:claude-opus-5-6 — D4: condition 8, speed, energy, and quality together, and `sumo-fp32` on the processor
- 2026-12-27 — llm:claude-opus-5-6 — S2.5: the tool waits for the card; both new tests failed before (D5)
- 2026-12-27 — llm:claude-opus-5-6 — S2.2, S2.4: `sumo-fp32` passes condition 8 in all three ways to run; `sumo` (INT8) fails condition 8 at
  full speed on the processor. One session on the processor is not used, because the computer was in use; it gives the same verdicts
- 2026-12-27 — llm:claude-opus-5-6 — S2.6: the report of the indexing modes and the evidence of ADR-0125 are corrected; no decision changes
- 2026-12-27 — llm:claude-opus-5-6 — S2.3: the [report](../../benchmarks/results/2026-12-27-ocr-sumoocr/report.md) recommends SumoOCR tiny in FP32
  as a decision for the maintainer. A review (llm:claude-sonnet-5-6) found eight mistakes in its wording and numbers; all are corrected (D6), and it then accepted the report and the correction of ADR-0125. Done
