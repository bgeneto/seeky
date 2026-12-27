# ADR-0119 — The reranker stays off by default

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-27
- **Amends / Supersedes:** answers the question that [ADR-0027](0027-progressive-reranking-budget.md) decision 5 left to gate Q6, for the
  score of [ADR-0110](0110-one-relevance-score.md). It amends one sentence of that decision: `vision.md` §5.1 is about what is downloaded,
  and the reranker stays in that download, so the vision does not change. It changes no default
- **Related:** SPEC-0010-R44, R45, R91, R97, SPEC-0003-R25; [ADR-0081](0081-rerank-reaggregation-s6-budget-and-ocr-context.md) (limit
  S6); [ADR-0105](0105-a-measurement-names-what-it-measured-and-expires.md); plan
  [`2026-12-25-search-ranking`](../plans/2026-12-25-search-ranking/plan.md), Wave 7

## Context

Gate Q6: the reranker is on by default on the processor only when it adds at least 3.0 points of nDCG@10, significant, within S6 (500 ms
from the query, at the 95th percentile, on the small computer). The numbers before this plan are of an order that no longer exists, so they have
expired (ADR-0105). The score of ADR-0110 puts the right file first in 84 % of the questions of the new set by itself. That leaves
less for a reranker to repair.

Measured again on `sdc-desk-v1` (`dev`, 988 questions), without the time limit, so that the computer does not decide the order:

- With what the application uses today (10 documents, one passage each, weight 0.35): **+0.7 points [+0.2, +1.3]**, and right file first
  +1.0 [−0.1, +2.2]. No kind of question loses beyond gate Q2. Scans (+5.9), source code (+4.7), conceptual questions (+4.0), and questions with
  function words (+3.1) gain.
- With more to read, and with the name of the file: with 30 documents and the name, the mean over the kinds of question rises by +1.5 at the weight 0.35 and by
  +1.6 at 0.5 (calculated; the limit is 3.0). With 20 documents it is +1.4 and with 10 +1.0, both at 0.5.
- Time on the emulated small computer with 10 documents and one passage each, four rounds: the median was 454 to 777 ms and the 95th percentile 624 to 1,141 ms.
  S6 is 500 ms. The rounds are too few for a formal budget reading, but none was within the limit.
- On the copy of a real index (2,948 questions made by rule) it changes nothing: the right file is first in 92.4 % with it and without it.
  Some kinds gain, and a name with a detail (98.5 → 94.0 %) and one certain copy (81.5 → 77.8 %) lose.
- With the limit of the application, 19 and 21 of 204 searches that ask for the reranker got it in time, in two rounds.

## Decision

1. **The reranker stays off by default.** The gain alone fails Q6. The time was above S6 in every round as well.
2. **It stays in the application as an option**, with its 10 documents, one passage each, and the weight 0.35. It gains a little, and on `sdc-desk-v1` no kind of
   question loses beyond Q2. Whether a faster computer finishes it within S6 was not measured.
3. **`rerank.with_name` stays off** (SPEC-0010-R97). With 10 documents the name of the file gives +0.2 points [−0.1, +0.6] over the reranker without it: a tie, and a tie keeps
   what exists.
4. The question opens again with another reranker, which must be about twice as fast and add more, or with a neural processor (ADR-0027 decision
   5). Another weight or depth does not open it.

## Consequences

- Nothing changes for a person who did not switch it on. No stored file and no setting changes.
- With the option on, the order can depend on how busy the computer is, because the time limit skips the reranker (finding E11). On a slow
  computer it is skipped in most searches, so the option does little there.

## Alternatives considered

| Alternative | Why not |
|---|---|
| On by default | Q6 fails, and a small computer would pay the time and rarely get the result |
| Read 20 or 30 documents | The time grows with the number: a median of 0.8 and 1.5 seconds |
| Raise the limit of S6 | A budget is a promise to the person who waits. The gain does not ask for it |
| Remove the reranker | It helps with scans, source code, and questions in other words, and it is ready for a neural processor |

## Evidence / Revert

[Report of Wave 7](../benchmarks/results/2026-12-26-search-wave-7/report.md). There is nothing to revert: the decision keeps the default.
