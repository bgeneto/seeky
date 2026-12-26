# 2026-12-26 — search: how the application finds and orders today (the reference)

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-25-search-ranking](../../../plans/2026-12-25-search-ranking/plan.md), S1.9; SPEC-0003-R46, SPEC-0004-R31 |
| Hypothesis | None. Waves 2 to 8 of the plan are compared with these numbers |
| Gate(s) | None is decided here |
| Decision | No default changes. Numbers from before that came from the pipeline of the prototype are expired ([ADR-0105](../../../adr/0105-a-measurement-names-what-it-measured-and-expires.md)) |
| Commit | `52918168`. The program was built at `40d7a586`; no file of a program changed between the two, or since |
| Config hash | ranking `1bd2f9e4` (the one that ships); configuration `36c2b6b2` |
| Hardware tier | Not budget-eligible (T2 workstation, Windows, 24 logical CPUs). No time is reported |

## 1. Setup

One system: the search of the application with its shipped ranking, `bekko-a8m` on the CPU, and no reranker, unless a
table says otherwise. The engine and the command are those of the commit above. Every index was made new.

| Index | Files | Passages | Scans | Pictures | Recognizer |
|---|---:|---:|---|---|---|
| `sdc-smoke` | 174 | 189 | yes | no | ocr/ppocrv6-tiny@2ba1506c-2612ab37/1 |
| `sdc-smoke`, code and pictures | 200 | 215 | yes | yes | ocr/ppocrv6-tiny@2ba1506c-2612ab37/1 |
| `sdc-context-dev` | 72 | 76 | yes | no | – |
| `code-semantic-distill` | 35 | 90 | yes | no | – |
| `sdc-s` | 8,950 | 9,397 | yes | no | ocr/ppocrv6-tiny@2ba1506c-2612ab37/1 |
| `sdc-s`, code and pictures | 10,000 | 10,447 | yes | yes | ocr/ppocrv6-tiny@2ba1506c-2612ab37/1 |
| `sdc-desk`, code and pictures | 5,999 | 83,896 | yes | yes | ocr/ppocrv6-tiny@2ba1506c-2612ab37/1 |

- **Judged sets**, `dev` split only: `sdc-smoke-v1`, `sdc-v1`, `sdc-v2`, `sdc-v3`, `sdc-context-dev-v1`,
  `code-semantic-distill-v1`, and half A of `sdc-xlang-dev-v1` (86 of its questions). Nobody has read half B or
  a `test` split for this report.
- **Desk check** (`seeky-bench desk-check`, SPEC-0003-R46): questions that a rule makes from the files of an index, in 16
  kinds, up to 200 of each. Each question has one known answer, and no other file has its words. The seed is
  the default one. It ran on two indexes:
  - `sdc-desk`, the public corpus with the proportions of a real desk;
  - a private copy of the index of one person: 49,998 files. Only totals leave it. 10,221 of its files are test
    corpora of this project that lie in an indexed folder. The check asked no question about them
    (`--leave-out`); they stay in the index and compete in every list, as they do for their owner.
- **With the reranker** means `Model reranking` on, without its limit of 500 ms: the application stops at that
  limit, so there the order also depends on how busy the computer is (Wave 7 of the plan).

## 2. Results

### The judged sets

nDCG@10, MRR@10, and recall@100 are × 100. "Mean" is over the questions; "weighted" is the primary number of
the methodology (45 % Portuguese, 45 % English, 10 % questions in one language about a file in the other).

| Set (`dev`) | Questions | nDCG@10, mean | weighted | pt | en | two languages | other | First | MRR@10 | Recall@100 | Not judged |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `sdc-smoke-v1` | 40 | 72.1 | – | 78.5 | 76.6 | 34.7 | – | 80.0 | 83.8 | 89.5 | 61 % |
| `sdc-smoke-v1`, code and pictures | 45 | 76.4 | – | 79.6 | 82.8 | 34.7 | – | 82.2 | 85.8 | 93.5 | 62 % |
| `sdc-v1` | 322 | 68.7 | 65.7 | 71.9 | 74.5 | 9.9 | 86.7 | 71.1 | 74.4 | 69.7 | 73 % |
| `sdc-v2` | 226 | 78.3 | 74.6 | 77.7 | 84.5 | 31.9 | 87.1 | 82.3 | 85.3 | 80.7 | 31 % |
| `sdc-v3` | 168 | 81.8 | 76.8 | 80.3 | 85.6 | 31.2 | 93.9 | 87.5 | 89.1 | 84.8 | 8 % |
| `sdc-v1`, code and pictures | 360 | 71.7 | 65.6 | 71.9 | 79.3 | 9.9 | 86.7 | 73.6 | 76.8 | 72.4 | 74 % |
| `sdc-v2`, code and pictures | 264 | 81.0 | 74.3 | 77.6 | 88.0 | 31.9 | 87.1 | 84.1 | 86.8 | 82.6 | 39 % |
| `sdc-v3`, code and pictures | 206 | 85.1 | 76.8 | 80.3 | 90.0 | 31.2 | 93.9 | 89.8 | 91.1 | 86.5 | 22 % |
| `sdc-context-dev-v1` | 48 | 82.6 | – | 85.5 | 89.1 | 73.1 | – | 66.7 | 78.4 | 100.0 | 0 % |
| `code-semantic-distill-v1` | 28 | 95.1 | – | 96.8 | 93.9 | – | – | 100.0 | 100.0 | 100.0 | 79 % |
| `sdc-xlang-dev-v1`, half A | 86 | 19.7 | – | – | – | 19.7 | – | 16.3 | 25.1 | 49.7 | 0 % |

nDCG@10 by category (number of questions):

| Category | `sdc-v1` | `sdc-v2` | `sdc-v3` | `sdc-v1`, code and pictures |
|---|---:|---:|---:|---:|
| `code_search` | – | – | – | 99.5 (38) |
| `conceptual` | 37.3 (37) | 58.3 (15) | 45.2 (5) | 34.7 (37) |
| `cross_language` | 9.9 (34) | 31.9 (21) | 31.2 (13) | 9.9 (34) |
| `exact_identifier` | 100.0 (40) | 100.0 (40) | 100.0 (35) | 100.0 (40) |
| `exploratory` | 57.7 (35) | 50.9 (7) | 51.2 (3) | 57.7 (35) |
| `filename_partial` | 34.5 (40) | 34.7 (28) | 34.6 (11) | 34.9 (40) |
| `known_item` | 100.0 (44) | 97.6 (41) | 95.4 (39) | 100.0 (44) |
| `mixed_semantic_metadata` | 96.2 (42) | 97.6 (29) | 98.0 (18) | 96.2 (42) |
| `needle_in_haystack` | 91.2 (50) | 88.9 (45) | 81.6 (44) | 91.2 (50) |

### The judged set `sdc-desk-v1`

988 questions of the split `dev`, 52 of each kind, on `sdc-desk` with source code and pictures. The mean over the questions is
the first number of this set (SPEC-0003, §5). Rules made 16 of the kinds from the files, as the desk check does; a model wrote
the last three, and their pools have grades for 11,126 pairs of a question and a file.

| Questions | Number | nDCG@10 | First | MRR@10 | Recall@100 |
|---|---:|---:|---:|---:|---:|
| **All** | 988 | 55.8 | 43.5 | 52.1 | 87.3 |
| Portuguese | 419 | 51.7 | 39.9 | 47.9 | 86.6 |
| English | 462 | 57.0 | 46.1 | 53.8 | 85.3 |
| other languages of one text | 55 | 78.2 | 67.3 | 74.8 | 100.0 |
| two languages | 52 | 54.2 | 25.0 | 46.5 | 96.2 |
| words of the name | 52 | 69.5 | 51.9 | 62.9 | 94.2 |
| name and a detail | 52 | 47.4 | 36.5 | 43.6 | 100.0 |
| title | 52 | 98.3 | 96.2 | 97.8 | 100.0 |
| title and a detail | 52 | 87.0 | 80.8 | 84.8 | 100.0 |
| words of the content | 52 | 55.6 | 46.2 | 52.4 | 100.0 |
| content, singular and plural swapped | 52 | 57.3 | 51.9 | 55.4 | 96.2 |
| content with prepositions and articles | 52 | 38.1 | 30.8 | 35.6 | 94.2 |
| folder and content or name | 52 | 32.2 | 15.4 | 25.4 | 67.3 |
| file without text | 52 | 0.0 | 0.0 | 0.0 | 0.0 |
| scan | 52 | 49.7 | 36.5 | 45.3 | 88.5 |
| one certain copy | 52 | 25.9 | 11.5 | 20.2 | 63.5 |
| data file | 52 | 62.1 | 32.7 | 52.5 | 100.0 |
| code number | 52 | 51.2 | 40.4 | 47.4 | 96.2 |
| quotes and minus | 52 | 83.8 | 73.1 | 81.0 | 94.2 |
| typed filter | 52 | 72.7 | 57.7 | 67.8 | 92.3 |
| other languages | 52 | 77.0 | 65.4 | 73.3 | 100.0 |
| an idea in other words | 52 | 55.0 | 46.2 | 57.3 | 94.2 |
| a question in another language than the file | 52 | 54.2 | 25.0 | 46.5 | 96.2 |
| source code | 52 | 42.5 | 28.8 | 40.2 | 81.1 |

For the kinds that a rule makes, every file outside the pool counts as wrong without a grade: the rule proved that no other file has
the words of the question. That is 74.1 % of the places among the first ten. For the last three kinds each place has a grade.

The 52 questions without an answer never had an empty list: 84 files were shown for each on average, and
41 of them have none of its words.

### The desk check on `sdc-desk`

| Question | Asked | First | In the first 10 | MRR@10 | with the reranker: first | first 10 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| words of the content | 200 | 59.0 % | 77.5 % | 64.7 | 73.5 % | 77.5 % | 75.2 |
| singular and plural swapped | 200 | 60.5 % | 80.5 % | 66.8 | 73.5 % | 80.5 % | 75.9 |
| with `de`, `the`, … | 200 | 51.5 % | 67.0 % | 56.6 | 64.5 % | 67.0 % | 65.4 |
| words of the name | 200 | 48.5 % | 87.5 % | 58.5 | 45.5 % | 87.5 % | 52.6 |
| name and a detail | 200 | 26.0 % | 45.0 % | 31.2 | 31.5 % | 45.0 % | 35.6 |
| words of the title | 200 | 90.0 % | 96.5 % | 92.4 | 94.0 % | 96.5 % | 94.9 |
| title and a detail | 200 | 50.5 % | 81.5 % | 60.1 | 59.5 % | 81.5 % | 67.1 |
| folder and content | 200 | 39.0 % | 66.5 % | 47.4 | 32.0 % | 66.5 % | 39.3 |
| a file without text, by its name | 200 | 0.0 % | 0.0 % | 0.0 | 0.0 % | 0.0 % | 0.0 |
| words of a scan | 200 | 37.5 % | 60.0 % | 43.5 | 55.0 % | 60.0 % | 56.7 |
| a file with copies | 125 | 30.4 % | 79.2 % | 43.1 | 27.2 % | 79.2 % | 36.2 |
| a data file | 200 | 27.5 % | 92.5 % | 45.3 | 83.0 % | 92.5 % | 86.5 |
| a code or number | 200 | 35.5 % | 58.5 % | 42.7 | 50.0 % | 58.5 % | 52.1 |
| quotes, minus | 200 | 63.0 % | 95.5 % | 74.4 | 85.0 % | 95.5 % | 88.4 |
| with `ext:` | 200 | 69.5 % | 94.5 % | 79.1 | 83.0 % | 94.5 % | 88.0 |
| other languages | 162 | 54.9 % | 82.1 % | 65.6 | 82.1 % | 82.1 % | 82.1 |
| **all questions** | 3087 | 46.7 % | 72.5 % | 54.6 | 59.2 % | 72.5 % | 62.6 |
| mean of the kinds | – | 46.5 % | 72.8 % | 54.4 | 58.7 % | 72.8 % | 62.2 |

### The desk check on the copy of a real index

| Question | Asked | First | In the first 10 | MRR@10 | with the reranker: first | first 10 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| words of the content | 200 | 46.0 % | 61.0 % | 51.2 | 56.0 % | 61.0 % | 57.8 |
| singular and plural swapped | 200 | 39.0 % | 59.0 % | 46.0 | 52.0 % | 59.0 % | 54.3 |
| with `de`, `the`, … | 200 | 28.0 % | 48.5 % | 34.6 | 44.0 % | 48.5 % | 45.6 |
| words of the name | 200 | 55.0 % | 77.5 % | 62.4 | 50.0 % | 77.5 % | 57.9 |
| name and a detail | 200 | 24.5 % | 55.0 % | 34.3 | 31.0 % | 55.0 % | 39.2 |
| words of the title | 200 | 67.5 % | 88.0 % | 74.6 | 82.5 % | 88.0 % | 84.7 |
| title and a detail | 200 | 25.0 % | 45.0 % | 31.5 | 30.5 % | 45.0 % | 34.3 |
| folder and content | 200 | 27.5 % | 59.5 % | 35.5 | 33.0 % | 59.5 % | 39.0 |
| a file without text, by its name | 200 | 0.5 % | 2.5 % | 0.8 | 0.5 % | 2.5 % | 0.8 |
| words of a scan | 200 | 38.0 % | 54.0 % | 43.3 | 49.5 % | 54.0 % | 51.3 |
| a file with copies | 108 | 14.8 % | 42.6 % | 21.4 | 13.9 % | 42.6 % | 20.6 |
| a data file | 200 | 61.0 % | 98.0 % | 72.7 | 88.0 % | 98.0 % | 91.3 |
| a code or number | 200 | 42.0 % | 65.5 % | 49.3 | 58.5 % | 65.5 % | 60.7 |
| quotes, minus | 200 | 67.0 % | 91.5 % | 74.2 | 83.5 % | 91.5 % | 86.0 |
| with `ext:` | 200 | 65.5 % | 90.0 % | 73.8 | 79.5 % | 90.0 % | 82.8 |
| other languages | 40 | 37.5 % | 72.5 % | 46.2 | 60.0 % | 72.5 % | 63.9 |
| **all questions** | 2948 | 40.8 % | 63.3 % | 47.8 | 51.4 % | 63.3 % | 54.9 |
| mean of the kinds | – | 39.9 % | 63.1 % | 47.0 | 50.8 % | 63.1 % | 54.4 |

### The two indexes side by side

| Share of the files | Real index | `sdc-desk` | goal of the profile |
|---|---:|---:|---:|
| source code | 9 % | 9 % | 9 % |
| data files | 34 % | 34 % | 34 % |
| documents with glued words in the name | 10 % | 9 % | 10 % |
| documents with a word of letters and digits in the name | 18 % | 19 % | 18 % |
| documents | 28 % | 28 % | 28 % |
| pictures | 29 % | 29 % | 29 % |
| passages that lie in long files (share of the passages) | 80 % | 79 % | 79 % |
| files with the text of another file | 28 % | 27 % | 26 % |
| files without text | 26 % | 26 % | 26 % |

### The new program against the old one

The program that measured before this wave (commit `81fdebd5`, configuration
[`app-pipeline.json`](../2026-12-25-common-words-in-search/app-pipeline.json)) and the one of this
commit, on indexes of the same files, mean nDCG@10:

| Set | Old program | New program |
|---|---:|---:|
| `sdc-v1` | 68.55 | 68.66 |
| `sdc-v2` | 78.13 | 78.34 |
| `sdc-v3` | 81.77 | 81.81 |

The old program asked the engine in its own way; the new one starts a search as the window of the application does. Its
numbers for the application were right within 0.21 points. Without a `ranking` section it measured another pipeline (54.3 for
`sdc-v1`), and that is what most older reports did.

### The application gives the same lists as before the wave

The program of `main` before the wave and the one of this commit made the lists of 1,679 searches without the reranker and
560 with it, on a private copy of a real index (49,998 files). Every list is equal in every field: the same
passages, in the same order, with the same scores.

## 3. Analysis

- **The right file is often in the list and not on top.** On the real index, 63.3 % of the questions have their file in
  the first ten, and 40.8 % have it first. On `sdc-desk` the numbers are 72.5 % and 46.7 %.
- **The reranker orders these ten and cannot bring a file into them.** Without its time limit it puts the right
  file first in 51.4 % of the questions on the real index and in 59.2 % on `sdc-desk`. It reads neither the name nor
  the folder of a file, and makes the words of a name worse (first: 55.0 to 50.0 % and 48.5 to 45.5 %).
- **A file without text is not found by its name**: in the first ten for 2.5 % of the questions on the real index, and for none on
  `sdc-desk`. One file in four has no text (26 %).
- **Who writes more finds less.** On the real index a name alone has its file first in 55.0 % of the questions, and a name
  with one detail of the content in 24.5 %; for a title it is 67.5 % and 25.0 %. With prepositions and
  articles, words of the content fall from 46.0 to 28.0 %, and on `sdc-desk` from 59.0 to 51.5 %.
- **One certain copy of a file**, asked for with words that only its name or folder has, is first in 14.8 % (real
  index) and 30.4 % (`sdc-desk`).
- **A question in one language about a file in another** is the weakest category of the judged sets: 9.9 to 31.9
  points, and 19.7 on half A of `sdc-xlang-dev-v1`.
- **The public corpus is easier than the real index, and weak in much the same places.** Three of the four weakest kinds are
  the same on both: a file without text, a certain copy, a name with a detail. They differ most in data files
  (first: 61.0 % on the real index, 27.5 % on `sdc-desk`) and in a title with a detail (25.0 and 50.5 %).

**Against the first numbers of the plan** ([`evidence.md`](../../../plans/2026-12-25-search-ranking/evidence.md), section 2: other
questions, made from the same index). A full title is first as often as there (67 and 67.5 %). The other kinds are
higher here: words of the name 41 and 55.0 %, content 21 and 46.0 %, a name with a detail 10 and 24.5 %, a title with
a detail 7 and 25.0 %, folder and content 6 and 27.5 %. Those with a detail or a folder are the weakest in both. The questions
are not the same: here, no other file may have all of their words in one place. A later wave is compared with
the numbers of this report, not with those.

**What the judged sets can and cannot say.** In `sdc-v1`, 73 % of the results among the first ten have no judgment and count as
wrong, so its numbers are lower bounds; in `sdc-v3` it is 8 %. *Conceptual* has 37, 15, and 5
questions: too few to decide anything. `sdc-desk-v1` is made for this.

**What the desk check does not see.**

- A document of which another version exists is a target of `content`, `scan`, and `title` only when the versions
  differ in its words: no other file may have them.
- In files that are not in Portuguese, English, Spanish, French, German, or of unknown language, it asks only for
  names, folders, and codes.
- A name without a word of three letters, or one that more than ten documents share, gives no question about
  the name. A file with fewer than three passages gives none of a name or title with a detail.
- Its questions use words of the file itself, which favors the search by words over the one by meaning. The
  judged sets have the questions in other words and in another language.
- One private index and one machine. The public corpus is made so that everyone can repeat the first
  table.

## 4. Decision and follow-ups

- These records are the baseline of the plan. A later wave repeats the same questions: `desk-check --baseline`
  for the desk, `compare` for the judged sets.
- The grades of `sdc-desk-v1` come from models, and no person checked them. A second model changed 235 of the 11,126
  grades of the pool, 218 of them from 1 to 0; a third accepted 226 of these changes and changed 9 more. The line
  between "hardly" (1) and "not at all" (0) is the weak one: nDCG@10 feels it little, recall@100 more.
- What is weak here has its step in the plan: files without text (S2.2 to S2.5), copies (S2.12 to S2.14), prepositions
  and word forms (Wave 3), names, titles, and folders with a detail (Wave 4), two languages (Wave 9), and the reranker
  (Wave 7).

## 5. Reproduction

```text
seeky-bench index --corpus <id> --config tools/seeky-bench/configs/app-cpu.json --data-dir <dir> --output <out> [--code-enabled --with-images]
seeky-bench eval --corpus <id> --split dev --judgment-set <set> --config tools/seeky-bench/configs/app-cpu.json --data-dir <dir> --output <out> [--code-enabled]
seeky-bench desk-check --index <dir of sdc-desk> --output <out> --config no-reranker.json
seeky-bench desk-check --index <dir of sdc-desk> --output <out> --config reranker-without-limit.json
```

`sdc-desk` is built with the commands of [`bench/corpora/sdc/README.md`](../../../../bench/corpora/sdc/README.md).
The questions and grades of `sdc-desk-v1` are in the private repository of the maintainer, `seeky-bench-data`
(decision D31 of the plan). [`sdc-desk-v1.judgment-set.json`](sdc-desk-v1.judgment-set.json) has the hash of each of its files.
The two configurations and the records of the desk check on `sdc-desk` are in this folder; those of the private index
stay on the computer of its owner.
