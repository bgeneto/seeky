# ADR-0129 — A new OCR model does not read pages again

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-27
- **Supersedes in part:** [ADR-0060](0060-incremental-ocr-passes.md) (decision 4, only the engine id and revision in the
  "OCR identity"), [ADR-0128](0128-a-scanned-page-has-its-own-time-limit.md) (decision 1, only the words "and this engine")
- **Related:** SPEC-0009-R19, R20, R31, R33, §5.2, §5.3; SPEC-0008-R23; [ADR-0091](0091-extractor-recipe-versions.md);
  [ADR-0130](0130-cpu-ocr-default-sumoocr-tiny.md); plan `2026-12-27-sumoocr-default`

## Context

SPEC-0009-R20 says that a file is read again when its recorded engine id, engine revision, or preprocessing version differs
from that of the active engine. With this rule the update to another OCR model reads every scanned page of the user again,
makes new passages, and embeds them again: hours of work and heat on an index with many scans, for text that the search
already finds. The maintainer decided on 2026-12-27 that this rule is wrong: a change of the OCR model is no reason to read
or to embed again.

The rule has no technical ground either. Recognized text is plain text: it goes through the same chunking, the same full
text index, and the same embedding model whichever OCR model read it. Vectors of two *embedding* models may not be mixed
(ADR-0019), but nothing compares the output of two OCR models. And a model can know fewer characters than the one before it,
so that a second reading can lose text that is in the index today.

## Decision

1. **A page that was read stays as it is when the OCR model changes.** Its text, its passages, and its vectors stay. The
   engine id and the engine revision never decide whether a page counts, whether an unchanged picture keeps its text, or
   whether a file is queued.
2. **The new model reads what has no record of this version of the file**: new files, pages that no pass has reached, pages
   whose picture changed, and pages whose stored text cannot be read. A page without any text on it has a record too. The pages of one file may therefore come from two
   models. Within one pass they still come from one.
3. **A page that failed is not tried again because the model changed.** The rules that try it again stay: the file changed,
   or an update raised the recipe version of the format (SPEC-0009-R33).
4. **`ocr.preprocessing_version` stays the deliberate way to read everything again.** It is raised only by a plan that shows
   that the stored text is harmful, and never together with a model just because the model is new.
5. **Each page keeps the name of the model that read it** (SPEC-0009-R19). The row of the file names the model of the last
   pass that stored something. Nothing is written only to record a new model.

## Consequences

- An update of the OCR model costs the user the download and nothing else. No page is rendered, recognized, or embedded.
- The index holds text of two models. The better reading of a new model reaches only pages that are read from then on, and
  mistakes in the old text stay until the file changes.
- Text that the new model could not read, such as Chinese in a scan that is already indexed, stays searchable.
- A page on which the old model failed for a reason of its own stays without text until decision 3 lets it be tried again.
- Going back to the model before works in the same way: what the new model has read by then stays, also where it is wrong.
- Whoever wants the new reading of an old file removes its folder from Seeky and adds it again. There is no switch for it.
- A measurement that compares OCR models needs a new index for each of them; the old index would keep the old text.
- Forbidden: a comparison of the engine id or revision that queues a file or drops the text of a page.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Read everything again (the rule until now) | Hours of work for no text that the search misses; can lose text |
| Read again slowly, while the computer is idle | The same energy, only later, and passages and vectors change under the user for weeks |
| Ask the user | A question about an internal part that nobody can answer; the answer would be no |
| Read again only pages with a low confidence | The confidence of two models is not on one scale, and no measurement says that it helps |
| Leave the preprocessing version out as well | Then an error of Seeky itself that spoiled the text could not be repaired |

## Evidence

- The maintainer's decision of 2026-12-27, in the plan `2026-12-27-sumoocr-default` (D1).
- The cost of a reading in the default mode with the new model: 6 minutes and 10.3 kJ for 1,000 pages
  ([report](../benchmarks/results/2026-12-27-ocr-sumoocr/report.md)), without the drawing of the pages and the embedding of
  their text.
