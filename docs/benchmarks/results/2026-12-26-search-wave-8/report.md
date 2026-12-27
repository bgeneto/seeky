# 2026-12-26 — what goes into the index: window, vectors of data files, and options that gain nothing

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-25-search-ranking](../../../plans/2026-12-25-search-ranking/plan.md), Wave 8 |
| Hypothesis | Smaller passages, fewer vectors, or a simpler recipe find as well or better |
| Gate(s) | Q2, Q3, and the cost: size of the index and time to make it |
| Decision | Data files get no vectors ([ADR-0116](../../../adr/0116-data-files-are-found-by-their-words.md)); diversity and the length corrections leave ([ADR-0118](../../../adr/0118-two-options-that-gain-nothing-leave.md)); everything else stays |
| Commit | Before: `f92e3417` (Wave 6). Compared: one change at a time on that program; see each table. After: `02d6327f` (all waves together) |
| Config hash | the ranking that ships with each commit, no reranker |
| Hardware tier | T2 workstation, Windows, CPU only; it did other work at the same time, so the times to make an index are not budget times |

## 1. Setup

Half `dev` of `sdc-desk-v1` (988 questions over 6,000 files), and the half `dev` of `sdc-v1`, `sdc-v2`, and `sdc-v3` on `sdc-s`. The closed
half was read once for Wave 4 and was not used here. nDCG@10, right file first, and recall@100 are × 100; a difference is in points,
with its 95 % interval by bootstrap over the questions.

## 2. Results

### The window of the passages (S8.1)

One index was made with each window; the questions and the score are the same.

| Window | Passages of `sdc-desk` | Index | Time to make it | nDCG@10 | First | recall@100 |
|---|---:|---:|---:|---|---|---|
| today | 83,896 | 524 MB | 46 min | 87.4 | 83.9 | 97.9 |
| `structure-384-48` | 425,702 | 716 MB | 77 min | 82.0: −5.4 [−6.5, −4.3] | 77.4: −6.5 [−8.3, −4.8] | 96.2: −1.7 [−2.7, −0.8] |
| `structure-256-32` | 448,521 | 755 MB | 134 min | 82.1: −5.3 [−6.4, −4.2] | 77.8: −6.1 [−7.8, −4.4] | 95.9: −2.0 [−2.8, −1.2] |

nDCG@10 on the older sets:

| Window | `sdc-v1` (322) | `sdc-v2` (226) | `sdc-v3` (168) |
|---|---|---|---|
| today | 73.6 | 82.0 | 83.5 |
| `structure-384-48` | 0.0 [−0.7, +0.7] | −0.6 [−1.6, +0.3] | −0.7 [−1.6, +0.1] |
| `structure-256-32` | +0.1 [−0.6, +1.0] | −1.0 [−2.1, +0.1] | −1.3 [−2.2, −0.3] |

### Minified code (S8.3)

840 of the 597,600 vectors of the copy of a real index belong to minified code, 0.14 %. No comparison was made.

### Data files without vectors (S8.4)

The same index; the vectors of the data files are hidden, and such a file has the score of a file without a vector.

| Questions of `sdc-desk-v1` | Number | With vectors | Without | Difference |
|---|---:|---:|---:|---|
| all, nDCG@10 | 988 | 87.4 | 88.1 | +0.7 [+0.3, +1.2] |
| all, right file first | 988 | 83.9 | 83.9 | 0.0 [−0.9, +0.9] |
| source code, nDCG@10 | 52 | 45.2 | 52.5 | +7.3 [+3.3, +11.8] |
| two languages, nDCG@10 | 52 | 71.0 | 74.5 | +3.5 [+0.4, +7.2] |
| data files, nDCG@10 | 52 | 100.0 | 100.0 | 0.0 |
| conceptual, nDCG@10 | 52 | 53.2 | 56.4 | +3.1 [−1.2, +7.3] |
| conceptual, recall@100 | 52 | 95.2 | 91.9 | −3.3 [−7.3, −0.3] |

- `sdc-v1`, `sdc-v2`, and `sdc-v3` give the same results, because their index has few data files.
- On the copy of the real index the right file is first in 92.4 → 92.1 % (−0.3 [−0.7, 0.0]) and in the first ten in 97.4 % both times.
- To keep the vectors only for the data files of 16 passages or fewer was measured too: +0.1 [−0.3, +0.5], and right file first −1.1 [−2.0, −0.3].

**The loss, measured.** `sdc-context-dev-v1` has 48 questions, and four of them ask for a table (CSV) in other words than its own, one of them in another
language ("credit card statement may 2026"). Three of the four files leave the first ten: nDCG@10 of the set 88.4 → 83.6
(−4.8 [−11.0, +0.1]). So three other rules were tried, on the same indexes:

| Data files with vectors | `sdc-context-dev-v1` | `sdc-desk-v1`, all | words of the name (52) | Copy of the real index, first |
|---|---|---|---|---:|
| none (the rule) | −4.8 [−11.0, +0.1] | +0.7 [+0.3, +1.2] | −1.3 [−3.3, 0.0] | 92.1 |
| the first passage of each file | 0.0 | +0.4 [−0.1, +0.9] | **−4.0 [−7.1, −1.4]** | 92.1 |
| files of up to 2 passages, whole | 0.0 | +0.4 [−0.1, +0.9] | **−4.0 [−7.3, −1.2]** | 92.1 |
| files of up to 4 passages, whole | 0.0 | +0.3 [−0.1, +0.8] | **−4.0 [−7.1, −1.4]** | 92.1 |

Each of the three brings the tables back, and each breaks Q2 for the words of a name. The likely reason: the score compares a data file with a meaning and
one without, and the one that has it goes first. The rule stays, with its loss.

What the index costs, with this change in the program:

| | With vectors | Without the vectors of data files |
|---|---:|---:|
| `sdc-desk`, made new: passages | 83,896 | 83,896 |
| vectors | 83,389 | 41,396 |
| vectors in the search index | 38.8 MB | 17.1 MB |
| database | 224.8 MB | 177.2 MB |
| time to make it | 46 min | 25 min |
| copy of a real index, after the update: vectors | 597,600 | 289,357 |
| its vectors in the search index | 272 MB | 139 MB |
| its database | 1,852 MB | 1,861 MB |

- The computer did other work in both times, so the time is not a measurement of this change alone.
- The update of the real copy took 45 s in 155 steps (median 295 ms, longest 1.1 s), during which a search is answered. The
  database does not shrink: the stored embeddings stay as spare ones until the rule of
  [ADR-0065](../../../adr/0065-embedding-cache-orphan-grace.md) drops them. Afterwards, the check whether something is left takes 6 ms at a start.

### The recipe for source code and the hidden context (S8.4, S8.5)

One index was made with whole code instead of its comments and declarations **and** without the hidden context of documents and recognized text: 0.0
[−0.5, +0.4] over all questions, source code +3.9 [−3.5, +11.4]. Both are ties, so both recipes stay.

### Diversity, short passages, repeated text (S8.5)

| Option | nDCG@10 | Questions with another list | Other effect |
|---|---|---:|---|
| Diversity (MMR) on | −0.0 [−0.2, +0.1] | 520 of 988 | recall@100 −3.3 [−4.3, −2.2] |
| Correction for very short passages on | 0.0 | 5 of 988 | the older sets: 2, 6, and 3 questions, 0.0 |
| Factor for repeated text off | 0.0 | 0 of 988 | — |

### The finished program

The program with all steps of Waves 7, 8, and 10, on indexes that it made itself, against Wave 6:

| Set, `dev` | Questions | Wave 6 | Finished | Difference |
|---|---:|---:|---:|---|
| `sdc-desk-v1`, nDCG@10 | 988 | 87.4 | 88.1 | +0.8 [+0.3, +1.2] |
| `sdc-desk-v1`, right file first | 988 | 83.9 | 84.0 | +0.1 [−0.9, +1.1] |
| `sdc-desk-v1`, recall@100 | 988 | 97.9 | 98.0 | +0.1 [−0.5, +0.8] |
| `sdc-v1` | 322 | 73.6 | 73.7 | +0.1 [−0.1, +0.3] |
| `sdc-v2` | 226 | 82.0 | 82.1 | +0.1 [−0.3, +0.4] |
| `sdc-v3` | 168 | 83.5 | 83.6 | +0.1 [0.0, +0.3] |
| `sdc-smoke-v1` | 40 | 77.8 | 78.0 | +0.2 [0.0, +0.7] |
| `sdc-context-dev-v1` | 48 | 88.4 | 83.6 | −4.8 [−11.0, +0.1] |
| `code-semantic-distill-v1` | 28 | 96.2 | 96.2 | 0.0 |

`sdc-v1` to `sdc-v3` with source code and pictures do not change. **Q2 holds** in every group of `sdc-desk-v1` with 50 questions or more; the largest loss is that of the code
numbers, −1.8 [−4.3, 0.0]. Q3 holds: 98.0.

The desk check without the reranker: 95.7 → 95.8 % first and 98.9 → 99.0 % in the first ten (3,087 questions, public files); on the copy of the real index 92.4 → 92.1 %
and 97.4 % both times (2,948 questions).

## 3. Analysis

- **Smaller passages lose most where only the meaning can find the file**: two languages −16.4 [−22.9, −10.1], conceptual questions −15.1
  [−21.3, −8.9], and scans −13.8 [−19.3, −8.9]. Data files lose nothing. The index gets five times as many passages. The score was fitted with the window of today and was not fitted again for the others. So these numbers say what a change would do now, and not
  which window is best by nature. The size and the time decide the same.
- **What is lost without the vectors of data files.** A question in other words, or in another language than the file, no longer reaches a data
  file by its meaning. A small table such as the statement of a card is the case that a person would notice. Four questions are too few to give the loss a size for
  all data files; three of four is what was seen.
- **Conceptual questions lose recall@100**, not places in the first ten.
- What the [reference report](../2026-12-26-search-reference/report.md) says about the limits of the grades holds here too: no person has checked them.

## 4. Decision and follow-ups

- Decision D40 of the plan has the reasons of each step.
- S8.2, two other embedding models, waits for the maintainer: their files are not on this computer (maintainer queue).
- The hyphen of DOCX that must not break (B25) goes in with the next change of that reader.

## 5. Reproduction

```text
seeky-bench index --corpus sdc-desk --config <config with the window> --data-dir <index> --code-enabled
seeky-bench eval --corpus sdc-desk --split dev --judgment-set sdc-desk-v1 --config tools/seeky-bench/configs/app-cpu.json --data-dir <index> --output <out> --code-enabled
```

The comparison of S8.4 was made with a changed copy of the program that hides the vectors; it is not in the repository. The records and that
change are in the private repository `seeky-bench-data`.
