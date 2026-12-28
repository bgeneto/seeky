# 2026-12-28 — search: the usual difference of meaning, with and without

| Field | Value |
|---|---|
| Work package / spec | plan `2026-12-28-usual-meaning-range`, S1.1 / SPEC-0010 §5, ADR-0110 decision 11 |
| Hypothesis | With `usual_cosine_range` = 0.1357 in the manifest of `bekko-a8m`, short lists found by meaning are ordered better, and full lists are not ordered worse |
| Gate(s) | Q2, with the limits that the plan set before the runs |
| Decision | The limits hold: no harm. The improvement is **not shown**: a tie for full lists, and no difference at all for short ones. The value is not published |
| Commit | `184aa793`, as the bench reports it. The search code is that of `main` at `8727d192`; this branch changes only provisioning |
| Hardware tier | T2; no speed was measured |

## 1. Setup

- One index of `sdc-desk` (5,999 documents, 83,896 passages, corpus hash `2a4d7b91…`), made once and read by both systems. The value
  works at the time of the search, so nothing in the index depends on it.
- `without`: the published pack `embed/bekko-a8m/c721113d`. `with`: the same files, and the field in `model.json`.
- **Full lists**: `sdc-desk-v1`, `dev`, 988 questions, the whole index.
- **Short lists**: the 532 questions of the same set whose answer is in one folder, each asked with a filter on that folder
  (`tools/seeky-bench/scripts/short_lists.py`). Median 47 passages in a folder (quartiles 22, 47, 92).
- **Small indexes**: `sdc-context-dev-v1` (48 questions) and `code-semantic-distill-v1` (28 questions).
- `seeky-bench eval --corpus sdc-desk --split dev --judgment-set <set> --config tools/seeky-bench/configs/webgpu-bekko.json
  --code-enabled`, for each pack, then `compare --allow-config-change ADR-0110`. The questions run with the configuration that made the
  index, on the graphics card; an index accepts no other.

## 2. Results

nDCG@10 in points, `with` minus `without`, paired, with 95 % bootstrap intervals.

| Lists | Questions | `without` | Difference | 95 % interval | Better / worse |
|---|---:|---:|---:|---:|---:|
| Full | 988 | 90.40 | +0.06 | −0.03 to +0.19 | 3 / 1 |
| Short, by folder | 532 | 98.84 | 0.00 | 0.00 to 0.00 | 0 / 0 |
| Small index, `sdc-context-dev-v1` | 48 | 83.64 | 0.00 | 0.00 to 0.00 | 0 / 0 |
| Small index, `code-semantic-distill-v1` | 28 | 96.22 | 0.00 | 0.00 to 0.00 | 0 / 0 |

Groups of at least 50 questions in the full lists: the worst is `conceptual` with −0.25 (−0.76 to +0.02), the best
`function_words` with +0.96 (0.00 to +2.88) and `scan` with +0.39 (0.00 to +1.16), one question each. All others are 0.00.
Portuguese +0.05 (0.00 to +0.15, 419 questions), English +0.08 (−0.09 to +0.32, 462), across languages 0.00 (52).

How often the order of the results changes, whether or not a judged answer is concerned:

| Lists | Lists returned | Any change | In the first 10 | In the first 3 | Another first result |
|---|---:|---:|---:|---:|---:|
| Full | 987 | 252 | 138 | 44 | 2 |
| Short, by folder | 530 | 16 | 16 | 14 | 0 |

Control: a value of 2.0 changes 927 of the 980 lines of the run of `code-semantic-distill-v1`. So the field reaches the search, and the zeros
are real.

## 3. Analysis

- The value only acts where the best and the last candidate differ by less than 0.1357. A folder or a small index usually has passages about
  different things, and there the difference is already larger. Only 16 of 530 short lists change.
- **What this cannot show.** The short lists are nearly perfect without the value (98.84), so there was little to gain. The case the
  field was made for, a handful of candidates with almost the same meaning, is rare in this set.
- The value was measured on questions of the same `dev` set. So the full lists show that it does no harm there, not that it
  would gain anywhere else.

## 4. Decision and follow-ups

- The limits of the plan hold: no group of at least 50 questions loses more than 2.0 points, and the lower end of the interval over all
  questions is above −1.0, for full and for short lists.
- No text for users may name an improvement of the search.
- The maintainer asked for the publication because it "improves the order of short lists found by meaning". That is not confirmed. Asked
  again with these figures, the maintainer left the value out (plan, D2).

## 5. Reproduction

The index, the runs, and the questions with a folder filter stay out of the repository: `sdc-desk-v1` is private. The script makes the
questions again from the private set, always the same ones.
