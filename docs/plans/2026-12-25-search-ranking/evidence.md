# Evidence behind the search-ranking plan

Measured on 2026-12-25. These numbers justify the plan. They are **not** gates and no
claim for a release: the scripts that made them are not in the repository, and step S1.7
builds the tool that measures the same things again.

**Rules that were kept.** The real index was read on a copy. Only totals are written here:
no query, title, folder, or document text. The `test` splits and half B of
`sdc-xlang-dev-v1` were not read.

**How to read it.** The score is MRR@10 × 100 for searches with one known answer (100 = always
first), and nDCG@10 × 100 for judged questions. An interval in brackets is the 95 % confidence
interval of the difference; when it holds zero, the two are tied. Intervals count **distinct
questions**: the 360 questions of `sdc-v1` contain all those of `sdc-v2` (264) and `sdc-v3`
(206), and counting them three times made earlier intervals too narrow.

## 1. The real index and the test sets do not look alike

| | Real index (39,768 files, 547,144 passages)¹ | Main test set (`sdc-s`, `sdc-v1`) |
|---|---:|---:|
| Files that are documents / code / data / images | 28 / 9 / 34 / 29 % | 100 / 0 / 0 / 0 % |
| Files with an identical copy² | 34 % | 15 % |
| Files without any text | 26 % | 0 % |
| Passages that are in long files | 79 % | 0 % |
| Words in a query, median | 3 | 7 |

¹ Without the folder of this repository, which holds the test sets themselves. The whole
index has 49,998 files, 617,589 passages, and 597,600 vectors.

² Corrected on 2026-12-26; the first text said 60 %. That number compared the hash of the text,
which is the same for every file without text. An index does not keep the hash of the bytes, so
this one is an estimate: 26 % of the files have text and share text, type, and size with another
file. Another 9 % have no text and share type and size (more than 2 KB) with another; about 1.5
points of these can be chance. By kind: documents 17 %, source code 16 %, data 58 %, images 28 %.

Judged questions of the test sets, asked inside the real index instead of alone (today's
application): `sdc-v1` 40.3 → 24.3, `sdc-v2` 53.1 → 31.9, `sdc-v3` 55.2 → 42.5, `scifact`
71.5 → 69.2, `mldr-pt` 86.9 → 85.6. A set measured alone hides most of the problem.

## 2. The new score against today's order, in the real engine, without the reranker

The score of the plan was computed outside and given to the engine, which then did everything
else (copies, limits, document layer). Searches are made from the documents of the index itself.

| Search | n | First: today → new | In the first 10 | MRR | Difference |
|---|---:|---:|---:|---:|---:|
| 3 or 4 words of the content | 360 | 21 → 55 % | 59 → 85 % | 31.0 → 64.4 | [+29.7, +37.3] |
| the same, singular and plural swapped | 347 | 10 → 55 % | 29 → 86 % | 14.6 → 64.8 | [+45.6, +54.5] |
| full title | 205 | 67 → 81 % | 81 → 96 % | 72.1 → 86.5 | [+9.0, +19.7] |
| short title | 205 | 56 → 74 % | 76 → 92 % | 62.2 → 80.1 | [+12.3, +23.4] |
| title, singular and plural swapped | 121 | 21 → 67 % | 50 → 89 % | 29.4 → 74.2 | [+37.0, +52.3] |
| words of the file name | 200 | 41 → 80 % | 82 → 98 % | 52.5 → 86.7 | [+29.2, +40.0] |
| title and one detail of the content | 198 | 7 → 24 % | 14 → 64 % | 8.7 → 36.4 | [+22.5, +33.1] |
| file name and one detail of the content | 198 | 10 → 51 % | 32 → 87 % | 15.5 → 62.7 | [+41.1, +52.8] |
| folder and words of the content | 120 | 6 → 28 % | 22 → 54 % | 9.4 → 37.7 | [+21.6, +35.6] |
| folder and file name | 120 | 10 → 42 % | 49 → 82 % | 18.5 → 53.3 | [+28.4, +41.5] |
| **average of the ten** | | | | **31.8 → 65.9** | |

**Stability.** First 10 results in common when the wording of a query from the history
changes: without its prepositions 70 → 99 % (22 queries); singular and plural swapped
49 → 91 % (49 queries).

**Change for the user.** For 69 searches of the history, half of the first 10 results stay, and
the first result stays in 51 %.

**Repetition**, 63 searches of the history with two or more words, today → new: one of the first
three results only repeats one word, 9 → 5 searches; a result with more of the words is below one
of the first three, 29 → 11 searches; words of the query that the first result has, 85 → 95 %.

**Code in the results.** In one search of four words, 7 of the first 10 results are source files
today, and none with the new score.

**Bias.** These searches use words of their own target, which favors text over meaning.
The judged questions of section 3 and the blind comparison (S1.8) are the counterweight.

## 3. The same score in the lab

The lab holds the candidates of every search and computes any score in seconds. It has no
filters and no choice between copies. On the ten searches of section 2 it differs from the engine
by 0.4 points at most, except folder and file name (50.9, and 53.3 in the engine).

| Set | Questions (distinct) | today → new | Difference |
|---|---:|---:|---:|
| files without text, by name: PDF (in the first 10: 0 → 100 %) | 100 | 0 → 99.5 | |
| files without text, by name: image (in the first 10: 0 → 100 %) | 100 | 0 → 94.0 | |
| judged questions inside the real index: `sdc-v1` | 123 | 24.3 → 28.9 | [+0.9, +8.4] |
| `sdc-v2` | 56 | 31.9 → 40.3 | [+3.2, +14.4] |
| `sdc-v3` | 34 | 42.5 → 57.1 | [+7.5, +22.8] |
| `scifact` | 200 | 69.2 → 72.1 | [+0.2, +5.9] |
| `mldr-pt` | 171 | 85.5 → 85.7 | [−2.4, +3.1] |
| question in one language, document in the other (half A) | 86 | 19.8 → 27.0 | [+4.8, +9.9] |
| judged questions alone: natural language | 213 (123) | 46.0 → 51.1 | [+1.0, +9.1] |
| judged questions alone: identifiers | 336 (118) | 96.3 → 96.0 | [−0.6, +0.1] |
| judged questions alone: file names | 78 (39) | 35.1 → 57.8 | [+14.0, +31.3] |

By category, judged questions alone:

| Category | Questions (distinct) | today → new | Difference |
|---|---:|---:|---:|
| conceptual | 57 (37) | 43.5 → 45.4 | [−3.7, +8.3] |
| another language | 68 (34) | 20.3 → 20.0 | [−7.7, +5.4] |
| exact identifier | 115 (40) | 100 → 100 | |
| exploratory | 45 (35) | 56.2 → 65.4 | [+1.5, +18.5] |
| part of a name | 79 (40) | 34.7 → 57.1 | [+14.0, +30.8] |
| needle in a haystack | 139 (50) | 87.4 → 91.3 | [+0.5, +8.3] |
| known item | 124 (44) | 97.8 → 97.4 | [−1.1, +0.1] |

The groups are small. For *conceptual* and *another language* the old sets can only say that no
large loss is visible. This is why S1.6 asks for at least 50 distinct questions of each kind.

**How firm the setting is.**

- 1,296 settings were tried. 911 are within 1 point of the best average (+28.4; the plan starts
  from +28.1), and 410 keep every guard: each category within 2 points, and the other language
  not below today.
- Setting chosen without the measured group, for each of the 21 sets: 19 gain outside the
  interval, 1 is tied (`mldr-pt`, −0.3 [−3.2, +2.8]), and 1 loses (identifiers, −0.3 [−0.7, −0.0]).

**What each part is worth.** Average of the 21 sets, and the worst one, against today:

| Variant | Average | Worst | Conceptual | Half A | Title and detail |
|---|---:|---:|---:|---:|---:|
| the score of the plan | +28.1 | −0.4 | +1.9 | +7.2 | +27.6 |
| saturation 1.2, the usual one of BM25, instead of 0.3 | +26.7 | −2.5 | −2.5 | +10.1 | +13.4 |
| fixed share of meaning, 0.3 | +26.1 | −12.1 | −0.0 | −12.1 | +34.4 |
| fixed share of meaning, 0.5 | +23.1 | −3.9 | −2.7 | −3.2 | +20.8 |
| words that no file has count against the files | +26.4 | −9.5 | −6.2 | +7.2 | +27.6 |
| no evidence of the whole document in the cover | +27.0 | −1.1 | +1.9 | +7.2 | +6.4 |
| a passage outside the list by meaning is worth its text only | +26.0 | −9.5 | +1.2 | +1.2 | +34.9 |
| without folders | +25.4 | −3.9 | −1.0 | +7.6 | +28.6 |
| without names | +11.7 | −23.5 | +1.5 | +7.3 | +26.3 |
| text only | +25.0 | −19.4 | −12.4 | −19.4 | +37.8 |
| meaning only | +3.9 | −29.2 | −7.2 | +15.1 | −2.7 |

**Two earlier forms of the score failed**, and the plan keeps the reason:

- The first one trusted meaning alone when few words match. *Conceptual* questions fell from 43.5
  to 36.8, and none of 720 settings brought them within 2 points: there, text and meaning are
  worth more together than alone.
- The second one saturated slowly (1.2). One word 13 times was worth more than both words once
  (0.310 against 0.306). With 0.3, one more word is worth more than any repetition, for up to four
  words of the same rarity.

**Measured with the first form, not repeated.** 200 passages by text, 200 by meaning, and 40 names
are enough candidates; without the names the average gain falls from 25.6 to 14.1. Identifiers as
ordinary words fall from 96.3 to 79.0. A word that only matches as the start of another makes no
difference (17.78, 17.79, 17.72).

## 4. The reranker, in the real engine

It reorders the first ten documents only, so it cannot bring a document into them.

**On today's order it helps**, most of all with words of the content:

| Search | First: without → with | MRR | Difference |
|---|---:|---:|---:|
| words of the content | 21 → 39 % | 31.0 → 46.1 | [+11.7, +18.6] |
| the same, singular and plural swapped | 10 → 17 % | 14.6 → 20.8 | [+3.5, +8.8] |
| full title | 67 → 68 % | 72.1 → 72.4 | [−1.3, +2.0] |
| short title | 56 → 60 % | 62.2 → 64.9 | [+0.0, +5.3] |

**On the new score it does not**, average of the ten searches of section 2:

| Order of the first 10 | Average |
|---|---:|
| today, without the reranker | 31.8 |
| new score, without the reranker | **65.9** |
| new score, the reranker replaces the order (how it works today) | 56.2 |
| new score plus the reranker, weight 0.2 / 0.35 / 0.5 | 64.7 / 63.3 / 61.4 |

With weight 0.2 it still helps with words of the content (+2.7) and titles (+3.6 to +5.1), and it
hurts words of the name (−7.0), name and detail (−4.6), and folder and name (−17.4). It reads
neither the name nor the folder of the file. S7.1 tries it with both.

## 5. Files that no search shows

- **2,801 files with recognized text share one content identity** (the one of the empty
  text), so the results keep only one of them. In 10,275 result lists 7,586 had none and
  2,689 had exactly one; never two. About 74 % of the queries had two or more among the
  candidates.
- **10,432 files without text** (26 % of the 39,768 files of section 1) are not in the table of
  names: 9,285 images, 847 PDFs, 158 HTML, 39 text files, and 103 others. In 200 searches with
  words of their names, 0 found the file. Of the 847 PDFs, 699 are smaller than 1 KB and 148 are
  not; 42 are larger than 50 KB. 841 have no record of text recognition.
- **Why these PDFs have no text** (S2.6, checked with two other readers): the 699 small ones hold only zero
  bytes. Of the 148, 128 need a password; 8 have some bytes before `%PDF-` and were refused by mistake; 3 are scans with
  a few signs and no letter on their pages, and were taken for empty; 5 are scans with a page too large to be drawn
  (three of A0 size, two stored at 72 dots per inch); 1 holds a single letter; 3 are damaged.
- **Other files that were refused by mistake**: 12 of 654 RTF (S2.15), and 26 TIFF in a fax compression; 1,242 later
  pages of 89 TIFF files were never read (S2.16).
- **Copies**: 7 % of the first 10 results of the history are files with copies; in 51 % of
  these the copy shown is not the newest with the best path.

## 6. Speed

| | median | p95 | max |
|---|---:|---:|---:|
| Before pull request 233, 318 searches | 171 ms | 1,018 ms | |
| With pull request 233, the same searches | 70 ms | 150 ms | |
| Results on screen, history, with 233, no reranker | 67.5 ms | 113 ms | 177 ms |
| the same, all 4,937 test queries | 69 ms | 166 ms | 450 ms |
| Full text today (219 queries) | 4.9 ms | 49 ms | 865 ms |
| Full text with evidence per word, in FTS5, prototype | 5.1 ms | 32 ms | 77 ms |
| the same, whole words and forms only | 4.4 ms | 27 ms | 70 ms |

The prototype gives the same first passage and the same rows as the lab in every query. The rest
of the new score was not timed inside the engine; the gates of Wave 4 do that. The table of names
is read again after each commit: 59 to 69 ms for 39,563 files. A search for `de` alone takes 387 ms.

## 7. Other numbers used in the plan

- **Class rule.** The same three-word search with one more `de`: the right document in the
  first 10 falls from 66.7 % to 30.0 %; 64.6 % when function words are not counted. Four real
  words: 43.6 %, and 75.2 % with equal weights.
- **Minified code**: 899 of 27,318 code vectors. **Data and configuration files**: 41 to 46 %
  of the passages. Removing code from the vectors costs code search 95 → 65.
- **Repeated work**: 19 % of 597,600 vectors are equal to another; equal passages take 7 to
  9 % of the candidate slots (median), 20 to 23 % at the 90th percentile.
- **Names of documents**: 10 % are glued (`WordWord`), and 18 % have a word of letters and digits.
  (Of PDF and office files alone: 10 and 21 %. Of all files: 6 and 15 %.)
- **Codes.** Names hold 10,451 words that today's rule calls a code. 4,511 of them have only one or
  two digits, like `aula10`; 5,398 have three or more; 542 are a hash or a UUID. All 37 codes in the
  questions of `sdc-v1` have three digits or more.
- **Dates.** 230 names have an ISO date. In 85 searches of the history nobody typed a relative date
  or an ISO date, and four had a year.
- **Typing errors**: 3 of 205 content words of the history are not in the index; 1 looks like
  a typing error.
- **Reading singular and plural as one word**, text only, 200 Portuguese questions: 85.8 with
  the original words, 62.8 with the number swapped; 86.0 and 85.4 with the forms as one word.
  27,744 words of real text against a dictionary: 99.9 % of the plurals find their singular;
  0.1 % of the words bring more noise than hits. Joining verbs and word families as well
  (full lemmatization) was a tie (87.6 against 86.6).

## 8. How the forms of a word are searched (2026-12-26)

Full text only: no names, no meaning, no reranker. `dev` questions, nDCG@10. The questions of the desk are those of
`sdc-desk-v1` before its last checks. The first row is the order of SQLite as it is; in the others a script counts
BM25 (`k1` 1.2, `b` 0.75), and all forms of a word count as one word, except in the last row.

| Rule | desk (1,519) | `sdc-v1` (318) | `sdc-v2` (235) | `sdc-v3` (188) |
|---|---:|---:|---:|---:|
| Today: every word as the start of a word | 61.8 | 45.6 | 52.9 | 56.3 |
| Whole words and forms; the start only of a word that is unknown or has no other form (chosen) | 62.1 | 48.3 | 54.4 | 56.9 |
| The start of every word, and its forms | 61.7 | 48.1 | 54.4 | 57.0 |
| The start only of unknown words | 62.2 | 47.5 | 53.6 | 56.3 |
| The chosen rule while the last word is typed | 62.0 | | | |
| The chosen rule, each form as its own word in SQLite's `bm25()` | 57.1 | | | |

- **Languages**, today and the chosen rule. Desk: Portuguese 55.2 and 55.8, English 63.0 and 62.9; German, Spanish, and
  French 100 in both. In the old sets Portuguese wins 5.3, 2.9, and 1.7 points, and no language loses, except French in
  `sdc-v3` (92.5 and 90.6, 8 questions).
- **Kinds of the desk.** Swapped number 90.6 and 92.7, an idea in other words 10.8 and 12.2, code 27.4 and 29.0, data 98.8 and
  99.4, function words 89.6 and 89.9. Two lose more than 2 points in the text alone: a name with a detail (66.5 and
  63.9) and scans (59.8 and 57.5). Gate Q2 looks at them in the whole search.
- **Recall** in the first 100 of the desk is the same for all rules (73.0 to 73.1).
- **Capitals.** Of 49,998 names of the real index, 492 have a function word in capitals that is not typed with Caps Lock.
- **The pairs that the test of the rules holds**, in both directions, typed with and without accents. From a grammar table: sala
  salas, animal animais, papel papéis, farol faróis, homem homens, flor flores, pão pães, coração corações, cidadão cidadãos, mal
  males, lápis lápis. Hard ones: mão mãos, mãe mães, cão cães, alemão alemães, irmão irmãos, reunião reuniões, mês
  meses, país países, pai pais, gás gases, português portugueses, herói heróis, réptil répteis, fácil fáceis, funil funis, barril
  barris, imóvel imóveis, azul azuis, sol sóis, caráter caracteres, cônsul cônsules, juiz juízes, luz luzes, item itens, álbum
  álbuns, hífen hifens, índice índices, nível níveis, órgão órgãos, vez vezes, analysis analyses, box boxes, city cities, child children,
  person people, index indices, matrix matrices, leaf leaves, foot feet, class classes, process processes, man men, criterion
  criteria, policy policies.
