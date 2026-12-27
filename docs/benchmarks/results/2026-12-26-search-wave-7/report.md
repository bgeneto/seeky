# 2026-12-26 — search: does the reranker earn its place?

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-25-search-ranking](../../../plans/2026-12-25-search-ranking/plan.md), Wave 7 |
| Hypothesis | After the one relevance score, a reranker still adds at least 3 points, within S6 |
| Gate(s) | Q2, Q6, S6 |
| Decision | It stays off by default ([ADR-0119](../../../adr/0119-the-reranker-stays-off-by-default.md)) |
| Commit | The program was built at `78098375` (version 17 of the order). The records name `8712eda9`, the checkout that holds the test files |
| Config hash | the ranking that ships, with the changes of each table |
| Hardware tier | Quality: T2 workstation, Windows, CPU only. Times: T1-emulated, with no other work of this plan on the computer; its owner's programs ran, and the records name one busy process |

## 1. Setup

Reranker `hs-rerank-1`, the one that the application delivers, on the processor. Quality is measured **without the time limit**: with it, the order would depend
on how busy the computer is (finding E11, decision D20). 988 questions of `sdc-desk-v1`, half `dev`, over 6,000 files. The closed half was not used.
Times: `sdc-s`, 322 questions, of which 118 are of a kind that is never reranked (codes and names). They were read again on 2026-12-27, because the first
reading was made on a busy computer and with the name in what the reranker reads, which the application does not do.

Two readings had to be repeated: while they ran, the index was being filled again, because the cleaning of Windows had removed test files. With the
weight 0 they did not give the result of the search without a reranker, which showed the fault.

## 2. Results

### Quality with the settings of the application (10 documents, one passage each, weight 0.35)

nDCG@10 × 100, the difference in points with its 95 % interval, from the official comparison.

| Questions | Number | Without | Difference with the reranker |
|---|---:|---:|---|
| **All** | 988 | 87.4 | **+0.7 [+0.2, +1.3]** |
| All, right file first | 988 | 83.9 | +1.0 [−0.1, +2.2] |
| scans | 52 | 51.4 | +5.9 [+2.2, +10.0] |
| source code | 52 | 45.2 | +4.7 [+1.5, +8.5] |
| an idea in other words | 52 | 53.2 | +4.0 [+1.0, +7.8] |
| content with prepositions and articles | 52 | 83.4 | +3.1 [+0.7, +6.4] |
| typed filter | 52 | 88.6 | +1.5 [−1.5, +4.8] |
| one certain copy | 52 | 100.0 | −0.7 [−2.1, 0.0] |
| title and a detail | 52 | 99.0 | −1.4 [−3.5, 0.0] |
| folder and content or name | 52 | 100.0 | −1.7 [−4.3, 0.0] |
| words of the name | 52 | 99.3 | −1.9 [−4.3, 0.0] |

The kinds that are not in the table change by less than 0.2 points. Q2 holds for each group of 50 questions or more.

### More to read, and the name of the file

Mean of the kinds of question, × 100, by the weight of the reranker (0 = without it). The engine and this calculation gave the same lists.

| Documents / passages of each | without | 0.1 | 0.2 | 0.35 | 0.5 |
|---|---:|---:|---:|---:|---:|
| 5 / 2, with the name | 87.6 | 88.2 | 88.3 | 88.3 | 88.4 |
| 10 / 1, with the name | 87.6 | 88.2 | 88.4 | 88.6 | 88.6 |
| 20 / 1, with the name | 87.6 | 88.4 | 88.7 | 88.9 | 89.0 |
| 30 / 1, with the name | 87.6 | 88.5 | 88.8 | 89.1 | 89.2 |

The rows with 10 and 20 documents come from the reading with 30, cut after the 10th and 20th. The official comparison with 10 documents and the
name gives +1.0 points [+0.5, +1.5] over no reranker, and **+0.2 [−0.1, +0.6] over the reranker without the name**, a tie.

### Time

Without the time limit, with the settings of the application but for the number of documents. 204 searches in each round.

| Documents / passages of each | Rounds | Median | 95th percentile |
|---|---:|---:|---:|
| 10 / 1 | 4 | 454, 545, 562, and 777 ms | 624, 1,063, 1,058, and 1,141 ms |
| 20 / 1 | 1 | 786 ms | 972 ms |
| 30 / 1 | 1 | 1,482 ms | 1,867 ms |

S6 is 500 ms at the 95th percentile, from the submission of the query. **Each round missed it as measured.** The rounds differ much, and the reason is
not known. They are not formal budget readings: the gate asks for 1,000 searches or 30 rounds.

With the limit that the application uses (10 / 1), 19 and 21 of the 204 searches got the reranker in two rounds, each with fewer pairs than
configured. In both, 180 skipped it and 5 and 3 stopped inside it. The number 180 is a rule and not a measurement: when the reranker was too slow once, the
application skips it for 8 searches and then tries again (SPEC-0010-R67). Here, after every new
try, the estimate still said that it did not fit.

### The copy of the real index

2,948 questions made by rule, 10 documents, no time limit. The right file is first in 92.4 % without and 92.4 % with the reranker, and in the first ten in 97.4 and 97.4 %. By kind it moves both ways: quotation marks and minus 94.5 → 98.0, swapped number 95.0 → 98.5, but the
name and a detail 98.5 → 94.0 and one certain copy 81.5 → 77.8.

## 3. Analysis

- **Q6 fails by the gain alone**: it is a quarter of what the gate asks. The time was above the limit in every round too, by a quarter in the best and by
  more than twice in the worst.
- **Where it helps**: scans, source code, questions in other words, and questions with function words. Where the score is already at 100, it can only
  harm, and it takes about one or two points from names and folders. On `sdc-desk-v1` these losses reach 0 with their interval. On the copy of the real index the losses for a name and a detail (−4.5 points) and
  one certain copy (−3.7) have no interval.
- The gate was written when the order without a reranker was much weaker.
- What the [reference report](../2026-12-26-search-reference/report.md) says about the limits of the grades holds here too: no person has checked them.

## 4. Decision and follow-ups

- ADR-0119: off by default, an option of the person as before.
- The question opens again with a faster reranker or a neural processor.

## 5. Reproduction

```text
seeky-bench eval --corpus sdc-desk --split dev --judgment-set sdc-desk-v1 --config <rerank.enabled, latency_budget_ms 3600000> --data-dir <index> --output <out> --code-enabled
seeky-bench compare --baseline <without> --candidate <with> --output <out>
seeky-bench score-inputs --corpus sdc-desk --split dev --judgment-set sdc-desk-v1 --config <documents, passages, name> --data-dir <index> --output <reading> --code-enabled --reranker --limit 300 --seed s71
seeky-bench score-fit --inputs <reading> --grid <file> --baseline <results.json, --limit 300 --seed s71> --output <out>
seeky-bench perf --corpus sdc-s --stage reranked --config <config> --data-dir <index> --output <out>
```

The records are in the private repository `seeky-bench-data`.
