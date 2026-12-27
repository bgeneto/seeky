# Search that finds and orders like a person expects

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-25
- **Updated:** 2026-12-27
- **Branch:** plan/2026-12-25-search-ranking (all waves land with one pull request, D44)
- **Records:** see the table [Records](#records). New ADRs: measurements expire (Wave 1); every
  file can be found (Wave 2); one reading of the query (Wave 3); one relevance score (Wave 4,
  supersedes ADR-0054 and decision 2 of ADR-0086); reranker (Wave 7); what goes into the index,
  only for what changes (Wave 8)

## Current state

- **Next:** Nothing. Every step is done or closed. What stays open has its own place: very large indexes in the draft
  plan `2026-12-27-very-large-indexes`, S5 in the final report, and the manual checks in the queue.
- **The corpus:** `sdc-desk` is built with the commands of
  [`bench/corpora/sdc/README.md`](../../../bench/corpora/sdc/README.md) (about 80 seconds, 450 MB).
- **Verify before continuing:** `python tools/plan-status/plan_status.py 2026-12-25-search-ranking`
  and `python tools/spec-tests/spec_tests.py --check`
- **Notes for the next agent:** [`findings.md`](findings.md) ties every finding to a step;
  a step may not be dropped without changing its line there. [`evidence.md`](evidence.md)
  holds the measurements. Pull request 233 is on `main`: this plan uses its list of function
  words. Measure on a copy of an index, never on the data folder of the maintainer.

## Context and goal

The maintainer searches with two to four words, in an index where documents, code, data
files, images, copies, and scans live together. In that index the application finds the
right document and orders it badly:

| Search in a copy of the real index, without the reranker | In the first 10, today | with the new score |
|---|---:|---:|
| 3 or 4 words of the content | 59 % | 85 % |
| the same, singular and plural swapped | 29 % | 86 % |
| words of the file name | 82 % | 98 % |
| file name and one detail of the content | 32 % | 87 % |
| title and one detail of the content | 14 % | 64 % |
| a file without text, by its name | 0 % | 100 %¹ |

¹ In the lab, because the engine cannot show such files yet. Full tables:
[`evidence.md`](evidence.md).

Four causes, all read in the code:

1. **The order comes from positions, not from evidence.** Three lists are joined by position,
   with weights from a table that depends on the "type" of the query
   (`crates/seeky-core/src/ranking.rs:151`). A fourth word, even `de`, changes the type.
   Three ADRs adjusted that table one after another (0054, 0083, 0086), and a fourth tried (0085).
2. **Each part of the application reads the query in its own way.** Full text, names, class,
   snippet, highlight, and preview disagree about function words, word forms, and prefixes.
3. **Some files cannot appear.** All files with recognized text share one identity, so a list
   shows one of them. Files without text are not in the table of names.
4. **The measurements do not see this.** The main test set has only documents, no copies, and
   queries of seven words, and the evaluator measures an old pipeline unless told otherwise.

**Done when** the search without the reranker passes the gates of Wave 4 on the new public
set and on the maintainer's index, no file is hidden for a technical reason, and every line
of [`findings.md`](findings.md) is done or refused with evidence.

## Scope and non-scope

- In scope: evaluation; which files can appear; reading the query; the order; the search
  screen and the preview; the speed of a search; the reranker; passages, embedding model, and
  vectors for data files; questions in one language for documents in another.
- Not in scope, each with its reason in [`findings.md`](findings.md): approximate vector
  search, typing errors, full lemmatization, a model for code, code out of the vectors, the
  opened result in the history, the 47 promised tests of other areas, a comparison with other
  products.
- Waves 1 to 7 and 9 need **no new indexing** of the user's files and no change of the
  database schema: almost everything happens when a query runs. Only Wave 8 can ask for new
  indexing, with its own ADR.

## Approach and rejected alternatives

### One reading of the query

`QueryAnalysis` gets a list of **concepts**. A concept is one content word with its other
forms (`animal`, `animais`), and it knows whether it is a code, or the word that is still
being typed. Function words and repetitions are not concepts. Text, names, folders, snippet,
highlight, and preview all use this list. Quotes, `+` and `-` stay exact.

### One score

For each candidate (a passage, or a file without text) and each concept *k* with weight
*w* (its rarity in the index):

```text
y_k     = tf in the whole document, for the length of the document
x_k     = tf in the passage + 40 · in the name + 3 · in the folder + 0.1 · y_k
          (passage and name are also divided by their length, as BM25F does)
text    = ( Σ w_k · x_k / (x_k + 0.3)  /  Σ w_k )²
meaning = 0.5 · (cosine − lowest cosine of the list) / (highest − lowest)

has_k   = 1 when the word is in the passage, the name, or the folder; else y_k / (y_k + 1.2)
cover   = best Σ w_k · has_k that one candidate reaches, over the words that some file has
a       = 0.1 + 3 · (1 − cover), at most 0.8
score   = a · meaning + (1 − a) · text
```

In words:

- **More of the words beats more of one word.** With 0.3 in the second line of `text`, a
  passage that has one more of the words is worth more than any repetition of the others, for
  up to four words of the same rarity. With 1.2, the usual value of BM25, thirteen repetitions
  of one word are worth as much as two words.
- **Text decides when some file has the words** (90 %). When none has them, meaning weighs up
  to 80 %, and never decides alone. A word that no file has is not counted against the files.
- **The type of the query is not used.** Files that have a code of the query (`XT-6578`) come
  first, and the others stay below.
- A document is worth its best candidate.

The cases without a value have a rule, because a wrong one costs up to 9.5 points:

| Case | Rule |
|---|---|
| The candidate has no vector: a file without text, or a passage that still waits | `score = text` |
| It has a vector and is not in the list by meaning | `meaning = 0`: it is below the lowest |
| No candidate has any of the words | `cover = 0`, `text = 0`: meaning orders |
| There is no list by meaning (no model, or the quick list) | `score = text` |
| A filter or a small index cuts the list by meaning short | the difference `highest − lowest` is never taken as smaller than the usual one of the model, which its manifest says (P8). Without that field the rule is off |

The numbers are starting values from the lab; S4.8 fits them. The parts are known ones: BM25F
adds the fields of a document before it saturates; Lucene scores synonyms as
[one term](https://lucene.apache.org/core/10_3_2/core/org/apache/lucene/search/SynonymQuery.html);
joining by score instead of position is measured in [Bruch et al.](https://arxiv.org/abs/2210.11934).
The share that moves with the cover is ours, and has to prove itself in Wave 4. The optional
image pack (ADR-0023) would enter scaled inside its own list, never with raw scores.

What this replaces: the four fusion strategies, the table of weights by type, the limit of
four words, the weight of names, the title bonus, and the signals of the document layer.

### Rejected

| Alternative | Why not |
|---|---|
| Repair the table (do not count `de`, other weights) | The case of `de` recovers (30 → 65 % in the first 10), four real words do not (44 %, against 75 % with equal weights). Every set asks for other weights |
| A fixed share for meaning | With 0.3, questions in another language lose 12.1 points; with 0.5, the average falls from +28.1 to +23.1 |
| Trust meaning alone when few words match (the first form of this score) | Lost 6.7 points on questions that tell an idea in other words, and none of 720 settings repaired it |
| The usual saturation of BM25 (1.2) | Repetition wins again; conceptual questions lose 2.5 points and the average 1.4 |
| Join by position with equal weights | Loses the strength of a hit: a file with all words is worth as much as one with a weak word |
| Let the reranker decide | It sees ten documents, and neither name nor folder. On top of the new score the average falls from 65.9 to 64.7 when it is added, and to 56.2 when it replaces the order |
| A ranking model learned from data | Needs judged searches from real use, which do not exist; cannot explain a row |
| Another full-text engine | A function inside FTS5 gives the evidence per word in 5 ms (median); a second index costs disk and a rebuild (ADR-0030) |
| Word stems in the index | A rebuild, wrong unions, and quotes stop being exact. Forms at query time need none of this |
| More candidates | The right document is already there; the candidates only miss word forms and names |
| Bonus for coverage, penalty for code, lower weight for names | Patches for symptoms of the first cause |

## Records

Each wave begins with its decisions and amendments, reviewed before the code that needs them
(AGENTS §4.4). An accepted ADR is never edited: "changes" means that the new ADR of the wave
supersedes that decision, in part or whole, and that the index of ADRs says so.

| Wave | ADR | Specs |
|---|---|---|
| 1 | new: measurements expire; how Q2 counts questions; `sdc-desk` with its own `test` split (ADR-0047, decision 6); the end of the frozen pipeline, which ADR-0051, 0054, 0083 (decision 1) and 0086 (decision 1) promise to keep | 0002 (R3, R4, R17, R25, R41, R42, R69, R70), 0003 (R17 to R19, R23, R24, R32, R41 to R49), 0004 (R15, R17, R20 to R22, R24, R28 to R32), 0005 (R19), 0006 (R23, R30, R44), 0008 (R8), 0009 (R2), 0010 (R1, R4, R17, R42, R45, R58, R70) |
| 2 | [ADR-0106](../../adr/0106-every-file-can-be-found.md): every file can be found. Changes 0083 (the table of names also holds files without text), 0055 (quotes and minus read the name), 0078 (every page of a TIFF), and 0091 (a second recipe version for files without text). [ADR-0107](../../adr/0107-a-page-that-is-too-large-is-made-smaller.md), small: a page that is too large is made smaller, not refused; changes 0078 (its limit of pixels) | 0002 (R25, R41, R61, R64, R70 to R74), 0006 (R19, R57, R71, R72), 0007 (R62), 0008 (R8, R26, R27, R33, R36 to R38), 0009 (R17, R21, R38, R39), 0010 (R14, R17, R18, R28, R31 to R33, R61, R71 to R77), 0014 (R131 to R134) |
| 3 | [ADR-0109](../../adr/0109-the-words-of-a-query-are-read-once.md): the words of a query are read once. Word forms are joined when the query runs, so the analyzer of 0030 stays. Changes 0083 and 0086 (names match whole words and their forms), 0046, 0055 (decision 3), 0070, 0084, and 0104 | 0001 (§5.3, `unsafe`), 0002 (R66, R67, R75, R76), 0006 (R44, R45, R57, R73, R74), 0010 (R15, R16, R19, R63, R70, R78 to R83), 0011 (R9, R11, R13), 0014 (R118, R120, R123, R135) |
| 4 | [ADR-0110](../../adr/0110-one-relevance-score.md): one relevance score. Supersedes 0054, decision 2 of 0086, and 0003 in the application; changes 0013, 0035, 0046, 0070, 0081, 0083, 0104, 0106, 0109 | 0002 (R18), 0003 (measures the new field of the manifest), 0005 (the field, R35), 0006 (R30, R57, R72, R75, R76), 0010 (R8, R14, R19, R23 to R25, R34, R41 to R43, R49, R61, R62, R70, R84 to R93, §5.9) |
| 5 | [ADR-0111](../../adr/0111-the-screen-says-what-happened.md): the screen says what happened. Changes 0045 (when a search is recorded), 0082 (more rows on request; the setting stays, for the first rows), 0088 and 0089 (previews open at the passage) | 0002 (R30, R39, R67, R77 to R81), 0010 (§5.1), 0011 (R30), 0014 (R7, R19, R20, R22, R23, R25, R28, R37, R38, R50, R75, R113, R115, R117, R118, R120, R121, R123, R134, R136 to R147) |
| 6 | [ADR-0112](../../adr/0112-equal-passages-take-one-place.md): equal passages take one place, one document at most eight, and a search for common words only reads the newest passages. Changes 0070, 0104, and 0110 (decisions 2, 3, and 7) | 0002 (R17, R31, R32, R34, R79, R82, R83, §9.5.1), 0006 (R10, R46, R57, R73, R77 to R79), 0010 (R3, R5, R10, R63, R87, R93 to R96), 0014 (R23, R145, R148) |
| 7 | new: the reranker on or off, by gate Q6 | 0010 (R45, R49) |
| 8 | new, only for what changes: passages (0033, 0068, 0069), model (0043, 0048), code and data (0075), context and short passages (0077, 0081, 0090) | 0008, 0010 (R32) |
| 9 | new, if adopted | 0010 |

## Waves

Order: 1, 2, 3, 4, 5. They share files in `seeky-search`, `seeky-store`, and the screen, so
one agent at a time works on them; Wave 5 can start beside Wave 4, except S5.5. Waves 6 to 9
come after Wave 4. A bug fix carries a test that fails before it. The first commit of a wave
splits the steps that are still too big for one sitting (AGENTS §4.7).

### Wave 1 — A ruler that looks like a real desk

- [x] S1.1 The ADR of this wave (Records). A measurement names its pipeline, its corpus, and
  its kinds of queries, and expires when one of them changes. A question that is in several
  sets counts once. A group with fewer than 50 distinct questions is reported and joined with
  its parent, and does not decide Q2 alone
- [x] S1.2 The engine has one search. The "frozen" pipeline shares its code with the
  application, so every wave of this plan would change it as well; it is removed, and the golden
  files are made again, once. Every entry point gives the same list as a session. The pipeline
  gets a version number, which the golden files carry and which rises whenever the order
  changes. "Today" is a build of the last commit before Wave 2
- [x] S1.12 A derived set stores the version of its rules, and a caller can wait until it is
  current (brings this part of S3.4 forward: without it a record cannot name the set)
- [x] S1.13 `seeky-bench` runs the search of the application, always, and asks every question
  that a run selects. The `ranking` section of a configuration names only what it changes, and
  variants of the ranking share one index. The record names the pipeline and the version of each
  derived set. `compare` refuses two different ones, unless an ADR is named, and says which
  knobs of the ranking differ, and which commits
- [x] S1.14 `compare` joins several sets and counts a question once, with the judgments of the
  newest set; small groups are joined with their parent; an exact copy counts as the file it
  copies where the set says so. The record gives the kind of each question
- [x] S1.3 The nine configurations that measure the frozen pipeline by accident are repaired or
  deleted, and the quality gate of the CI measures the application. This moves its baseline:
  the pull request names the ADR of S1.1, and the maintainer applies the label (queue)
- [x] S1.4 A table under `docs/benchmarks/` lists the decisions that rest on measurements and
  says which have expired (ADR-0030, 0035, 0043, 0048, 0051, 0054, 0069, 0070, 0077, 0081, 0083)
- [x] S1.5 Corpus, first half: the parts of `sdc-desk` that need no source from outside. The
  generator makes the names, folders, data files, pictures, and files without text of a real
  desk, and every reader of a corpus accepts a file without text
- [x] S1.15 Corpus, second half: the profile `sdc-desk`, built on demand and not committed. It
  puts these parts together with long files, copies, source code, scans, and texts of public
  datasets, with their pins and notices; a test checks the proportions of a real desk
- [x] S1.6 Queries of `sdc-desk` that are made from their target, at least 50 distinct ones of
  each kind in `dev` and in `test`, split by document, with the lengths of real use: name; name
  and detail; title; title and detail; content; number swapped; function words; folder; file
  without text; scan; copies; data file; code number, also in lower case; quotes and minus; typed
  filter; other languages; without an answer
- [x] S1.7 `seeky-bench desk-check`: the same kinds of queries, made from a copy of the user's
  own index. It searches in a scratch copy, which it deletes, writes numbers only, and refuses
  the folder of the application and any path inside a repository. It also gives the proportions
  of that index beside those of `sdc-desk`, so that a set that no longer looks like real use is
  noticed
- [x] S1.8 `seeky-bench blind`: writes one HTML file, which opens without a server, with two lists
  for each query, sides at random, "left / right / the same". The file has names of the user, so
  it follows the rules of S1.7, stays on that computer, and only totals can be exported
- [x] S1.16 Queries that a model writes: *conceptual* (an idea in other words), two languages,
  and code, with the lists of S1.8 as their pool. A second model checks every question, as
  ADR-0026 asks. A hosted model reads the synthetic files only; the local one reads the others.
  The set is published
- [x] S1.10 The eight tests of search, extraction, text recognition, and reranker that specs
  promise and nobody wrote. One that fails today goes to its step in Wave 2 or 7
- [x] S1.11 The promised tests of SPEC-0003 (the evaluation), such as "a filter does not hide a
  cut list": written, or the requirement is amended with the reason
- [x] S1.17 The promised tests of SPEC-0004 (the test data), such as "a document with copies can
  be judged": the same rule
- [x] S1.18 The English texts of `sdc-desk` come from a source that its authors allow for every use
  (D23): the sources, their notice, and the rule in the spec; then the corpus is built again
- [x] S1.9 Report: the application of today on the old sets, `sdc-desk`, and the desk check.
  It is the reference of every later wave

**Acceptance:** the record of every run says what was measured; the desk check gives the
order of size of [`evidence.md`](evidence.md) section 2; no private text in any output.
**Gates:** the search does not change: the lists of the application before and after this wave
are equal.
**Tests:** `every_entry_point_returns_the_list_of_the_session`,
`a_capture_of_another_order_needs_a_new_version`,
`every_command_that_searches_runs_the_app_pipeline`, `a_code_enabled_run_asks_every_question`,
`compare_refuses_two_pipelines_without_an_adr`, `a_question_in_two_sets_counts_once`,
`the_desk_profile_is_deterministic`, `desk_check_writes_numbers_only`,
`desk_check_does_not_write_to_the_index_and_deletes_its_copy`, `desk_check_refuses_a_path_in_a_repository`,
`blind_pairs_hide_which_side_is_new`, and the others that the amended specs name.

### Wave 2 — No file is hidden

- [x] S2.1 The records of this wave, reviewed
- [x] S2.2 Recognized text gives a file its own identity, also in existing indexes: computed
  from the stored passages, without recognizing again. The identity of an empty text is never
  a reason to join two files. When only the date of a scan changes, the identity stays: today
  that update writes the one of the empty text (`crates/seeky-store/src/writer.rs`, the branch
  that keeps the recognized pages). A page that is recognized again keeps its place in the file
- [x] S2.3 The name search returns files, with or without passages (`UnitRef::File`; the table
  of names reads `files` only)
- [x] S2.4 A hit that is a file goes through the whole pipeline: order, limits; no snippet; it
  is not sent to the reranker and keeps its place. When its name holds a word of the query,
  and name and folders together hold every word, the name counts like a text (SPEC-0010-R71,
  D26). The scores as computed decide the
  order, not the rounded ones (SPEC-0010-R8)
- [x] S2.5 The screen shows it with name, folder, and why there is no text; the preview opens
  the file (en, pt)
- [x] S2.6 Find out why 148 PDFs larger than 1 KB have no text, record the exact reason, and
  repair what is ours: a signature that does not stand first, and pages whose text has no
  letter (SPEC-0008-R37)
- [x] S2.7 When one index is not available, the search answers with the others and says so
- [x] S2.8 Typed filters act before the cut, in text, names, and meaning
- [x] S2.9 "Today" is the day of the user: the shell sends its offset from UTC
- [x] S2.10 (two commits: the dates with S2.9, and `in:`, which needs S2.8) `in:` takes the
  name of a folder, without regard to case and accents, with any number of folders. A bare date
  (`2024-03-15`) is text; `after:`, `before:`, and `date:` make it a filter (the screen already
  waits for the first two, and also for a `size:` that does not exist and leaves). `hoje`, `ontem`, `last week`, and the like stay filters, and appear as a
  chip (S5.7)
- [x] S2.11 Quotes, `-`, `+`, AND and OR read the name as well as the text
- [x] S2.12 Copies: documents are compared before passages, so the newest copy is shown and
  two documents with one equal page both stay
- [x] S2.13 A result says how many copies it has and lists their folders (en, pt)
- [x] S2.14 The rule for repeated text counts different documents, not copies
- [x] S2.15 RTF: a group that is not text hides nothing outside itself (SPEC-0008-R37)
- [x] S2.16 TIFF: every page, also of the files whose first page is recognized already (their
  recognition counts as unfinished until then), and fax compression and palettes (SPEC-0009-R39)
- [x] S2.17 The versions of a format follow from one list of its changes, and a change can be
  for files without text only: so an update reads again only what was refused, and no later
  change is lost (SPEC-0008-R38)
- [x] S2.18 Before S2.3, and without a change of behavior: the pipeline names what it ranks as
  a unit (`UnitRef`), not as a passage
- [x] S2.19 A file that is renamed or moved keeps the record of its reading: why it has no text,
  and that its pages wait for recognition (B26)
- [x] S2.20 A page or a picture that is too large for recognition is made smaller, not refused, and
  pages whose recognition failed are tried again once after an update that can read them (B29, B30)

**Acceptance:** in the desk check, files without text and scans are found by name and by
content like any other; two scans appear in one list.
**Gates:** Q2, Q3, and Q4 (copies) on the old sets; S1 and S2; R1, R2, and R5, because the table
of names grows by a third.
**Tests:** `two_scans_with_different_text_are_two_results`,
`the_empty_text_is_no_identity`, `an_older_index_gets_the_identity_of_its_scans_once`,
`a_new_date_keeps_the_identity_of_a_scan`,
`image_only_pdf_keeps_its_filename_entry_with_a_typed_reason` (SPEC-0008-R8),
`a_file_without_text_is_found_by_its_name`, `recognizing_page_one_again_keeps_the_name`,
`a_search_answers_without_the_vector_index`, `a_search_answers_without_the_full_text_index`
(SPEC-0006-R19), `inline_filter_reaches_every_retriever_before_cap` (SPEC-0010-R17),
`today_is_the_local_day_late_in_the_evening`, `a_bare_date_is_text`,
`after_and_before_filter_by_date`, `a_minus_word_in_the_name_excludes_the_file`,
`the_newest_copy_is_shown` (SPEC-0010-R28), `two_documents_with_one_equal_page_are_two_results`,
`copies_do_not_make_a_text_repeated`, and the others that the new requirements name.

### Wave 3 — The query is read once

- [x] S3.1 The records of this wave, reviewed
- [x] S3.2 `QueryAnalysis` holds the concepts; nothing changes yet (characterization tests first)
- [x] S3.3 Singular and plural in Portuguese and English: rules, exceptions, accents. A form
  matches only when it is identical, never as the start of a word
- [x] S3.4 The list of function words moves to `seeky-core`. (That a derived set stores the version
  of the rule that made it, and is made again when that changes, was done in S1.12)
- [x] S3.5 Function words and repetitions count for nothing in names, class, snippet, and
  highlight. The full text keeps the limits of ADR-0070 and ADR-0104 until S4.8 compares them
- [x] S3.6 Pieces: `NotaFiscal123` is three words, `covid-19` is `covid19`, `1º` and `1°`
  are `1o`; in `vitamina c`, `C#` and `aula 5` the last character counts. A glued word also stays whole,
  because the text index holds `getUserName` as one word
- [x] S3.7 A word equal to an extension is a word, and also evidence for files of that type
- [x] S4.2 Full-text evidence per word in one pass: a function inside FTS5, in one audited
  `unsafe` module; the old path for BM25 parameters is removed. (From Wave 4: without it the forms
  of a word lose, D30)
- [x] S3.8 The full text and the names search whole words and their forms. The start of a word
  is still searched for the word being typed (the request says whether the user is typing), for
  a word that the index does not have, and for a word without another form in the index. The
  last two need no guess about the language, and keep the plurals of every other language
- [x] S3.9 Snippet and highlight use the concepts
- [x] S3.10 The previews (PDF, HTML, Markdown, Office) mark whole words and their forms, with no
  limit of eight spellings
- [x] S3.11 What a code is, in upper or lower case: letters together with at least three digits
  (`xt-6578`), a UUID, a hash, a version, an e-mail, a path that ends in a file name. A year glued
  to a word does not count as digits. `aula10`, `e/ou` and `covid-19` are ordinary words, and no
  file must have them exactly

**Acceptance:** what is found is what is highlighted; full text p95 on the desk copy is not
above today's.
**Gates:** Q2 in every language (P5), with `miracl-es` for a language without rules; Q3; S1.
**Tests:** `the_plural_table_of_the_plan_holds_both_ways` (11 pairs of a grammar table and 44
hard ones, with and without accents; section 8 of `evidence.md`), `no_form_is_a_prefix_match`,
`function_words_are_never_a_concept`, `a_query_of_function_words_only_keeps_them`,
`glued_names_split_at_case_and_digits`, `a_glued_word_still_finds_itself_in_the_text`,
`an_extension_word_changes_the_type_only_after_another_word`, `an_extension_word_is_evidence_for_files_of_that_type`,
`a_memo_of_other_rules_is_rebuilt` (S1.12),
`search_snippet_and_preview_agree_on_every_form`, `quotes_stay_exact`,
`half_a_word_still_finds_after_enter`, `a_word_without_forms_keeps_its_prefix_search`,
`a_code_needs_three_digits`, `a_code_in_lower_case_is_a_code`; for S4.2 `fts_evidence_equals_the_reference`,
`one_offset_counts_once_per_concept`, `the_evidence_function_survives_any_match_expression`; and the
other tests that SPEC-0002, SPEC-0010, and SPEC-0014 name for these steps.

### Wave 4 — One score

- [x] S4.1 The records of this wave, reviewed, with the grid of S4.8 written down before it runs
- [x] S4.3 Evidence per word from the name and the folder, for every file
- [x] S4.4 Evidence per word from the whole document, from the pass of S4.2
- [x] S4.5 The score as one pure function, with the rules for the cases without a value. The
  model manifest gets the optional field for the usual difference of meaning, measured by
  `seeky-bench` for each model
- [x] S4.6 The pipeline uses it behind a switch, for every query. The type of a query only
  decides how long a search may take. Files that have a code of the query come first, and the
  others stay below
- [x] S4.7 Equal scores: newer first, then the better path; never a hash
- [x] S4.8 Fit on the `dev` split of `sdc-desk`; the full-text query with the limits of ADR-0070
  and ADR-0104 and without them. Guards, on groups with at least 50 distinct questions: no kind
  of query beyond Q2; *conceptual* questions within 2 points; questions in another language not
  below today. The old sets are reported beside them, and so are questions without an answer.
  Among the settings that pass, take the middle, not the peak
- [x] S4.9 The quick list uses the same score without meaning, and joins copies like the final list
- [x] S4.10 With the reranker on, its result is added to the score and does not replace it; the
  weight comes from `dev`. This comes before the new default: the rule of today would throw the
  new order away, and it uses the name signal that S4.11 removes
- [x] S4.11 The new score is the default and the old path leaves the application: strategies,
  weights by type, unused signals. The baseline of the CI moves as in S1.3
- [x] S4.12 Report: `sdc-desk` (`test`, once), the old sets, the desk check, and the gates; make the
  30 blind pairs
- [x] S4.13 The maintainer judges the 30 blind pairs, before the pull request of this wave is merged (D36).
  New list better in 16, old one in 12, 2 equal (D45)

**Acceptance:** on `sdc-desk` better than today outside the interval, and no kind of query
beyond Q2; the desk check agrees; in the blind pairs the new list is not preferred less often
than the old one. If the blind pairs disagree with the numbers, the default does not change
and the plan returns to the maintainer.
**Gates:** Q1 to Q4 and Q7; S1, S2, S3, and S6 (with the reranker) as the methodology measures
them; on the desk copy, p95 not above today's; R1 and R2.
**Tests:** properties
`one_more_word_beats_repetition_up_to_four_words`, `more_evidence_never_lowers_a_text_score`,
`the_score_does_not_depend_on_the_order_of_words`, `the_score_stays_between_zero_and_one`;
`a_file_without_a_vector_is_worth_its_text`, `a_word_that_no_file_has_counts_as_missing`,
`a_stray_word_of_a_long_document_does_not_move_the_balance`,
`a_short_list_does_not_stretch_meaning`, `without_vectors_the_order_is_the_text_order`,
`one_more_function_word_changes_nothing`, `files_with_the_code_come_first`,
`the_quick_list_shows_a_document_once`,
`ties_prefer_the_newer_file`, `the_reranker_adds_to_the_score`,
`a_document_outside_the_reranked_ones_can_stay_above`,
`an_old_ranking_config_is_refused_by_name`.

### Wave 5 — The screen says what happened

- [x] S5.1 The records of this wave, reviewed
- [x] S5.2 A row is a document: selection and open preview stay when its best passage changes,
  and the preview fetches the new passage
- [x] S5.3 A preview scrolls when it opens and when its passage changes, not by itself, and the
  PDF preview asks for a page once
- [x] S5.4 Markdown, HTML, and Office open at the passage that matched
- [x] S5.5 Each row says why it is there: which words it has, in the text, name, or folder, or
  "by meaning" (needs S4.2 to S4.5). A row found by its name shows its best passage for the query,
  or says that its text has none of the words. When no file has any of the words, the list says so
  first. The percentage leaves the screen
- [x] S5.6 Words with letters and digits get snippets and highlights like any other, and no row
  has an empty text line, also while the list is still being refined
- [x] S5.7 A typed filter appears as a chip that one click removes; the tour says the same
- [x] S5.8 The filter bar shows what is applied, applies it at once, explains an invalid value,
  and uses the local day
- [x] S5.9 Old rows are marked as old until the new ones arrive; "No matches" leaves with the text
- [x] S5.10 A partial, missing, or failed search by meaning is announced also above results
- [x] S5.11 Enter keeps the finished list
- [x] S5.12 "Show more" after the rows that Settings asks for
- [x] S5.13 The history keeps finished searches only; an old timer cannot start a search
- [x] S5.14 A character that a web page writes by its name (`&ccedil;`, `&mdash;`) is read as the character, in the index and in the preview (B38; added on 2026-12-26: both had a short list of their own)

**Acceptance:** the view-model tests; a manual check in both themes and languages (queue).
**Tests:** `a_better_passage_keeps_selection_and_preview`,
`a_status_poll_does_not_scroll_the_preview`, `the_pdf_preview_asks_for_a_page_once`,
`a_row_has_its_text_line_from_the_first_list_on`, `a_row_names_the_words_it_lacks`,
`a_hit_by_name_does_not_show_an_unrelated_text`,
`a_list_without_any_word_says_so_first`, `a_version_number_keeps_the_snippets`,
`a_typed_filter_becomes_a_chip`, `an_invalid_filter_says_so`,
`old_rows_are_marked_until_the_first_new_emission`, `a_partial_index_is_announced_with_results`,
`enter_keeps_a_finished_list`, `half_typed_queries_stay_out_of_the_history`.

### Wave 6 — Faster, and no room wasted

- [x] S6.1 The records of this wave, reviewed
- [x] S6.2 Names, full text, and the embedding of the query start together; none waits for another
- [x] S6.3 The table of names and the list of extensions follow a commit by its difference
- [x] S6.4 A replaced search stops inside SQLite and inside the vector scan; the same text is
  not searched twice; replaced searches never make the engine "busy"
- [x] S6.5 Equal passages take one place among the candidates, and one document only some
- [x] S6.6 A commit does not open again the vector files that did not change (B36). Equal vectors are
  read once only when that saves at least 10 % of the scan without a new format of files; else D7 is
  refused, with the numbers
- [x] S6.7 A search for common words only, whatever their number, reads the newest 20,000 passages
- [x] S6.8 A search with a filter reads only the best passages
- [x] S6.9 Measure the 40 ms outside the full text by stage, and remove the copies of texts
- [x] S6.10 Report S1 to S5 on the tier of the gates, the desk copy (median, p95, maximum), and
  the synthetic index of 4.6 million passages, by stage. If the vector scan alone breaks S2
  there, approximate search gets its own plan; if another stage does, it gets a step in this wave

**Acceptance:** on the desk copy p95 and maximum are below those of
[`evidence.md`](evidence.md) section 6; the results do not change, except in S6.5 and S6.7.
**Gates:** S1 to S5; Q2 and Q3 for S6.5 and S6.7; R1 and R2.
**Tests:** `the_dense_stage_starts_before_the_quick_list_is_sent`,
`a_vector_commit_does_not_reload_names`, `names_after_a_commit_equal_a_full_reload`,
`a_cancelled_search_leaves_sqlite_within_the_budget`,
`equal_passages_take_one_candidate_slot`, `distinct_scan_equals_the_full_scan` (only when S6.6 adopts it),
`enter_does_not_start_a_running_search_again`, and the tests that the new requirements name.

### Wave 7 — A reranker that adds

- [x] S7.1 Compare, within S6: 10, 20, 30 documents; one or two passages; with and without the
  name and folder in what it reads. The order is measured without the time limit (D20). Then count,
  on the emulated T1 machine and on a busy one, how many searches the limit leaves without it (E11)
- [x] S7.2 The promised tests of SPEC-0010-R45 and R49, for the new rule. The blocking search
  gives its snapshot back before the reranker, as a session does
- [x] S7.3 ADR: on or off by default, by gate Q6 (at least 3.0 points, significant, within S6)

**Acceptance:** with the reranker on, no kind of query is worse than without it, beyond Q2.
The first numbers (−1.2 points on average) say that it stays off by default.
**Gates:** Q2, Q6, S6.
**Tests:** `rerank_call_uses_configured_options`, `search_completes_while_reranker_holds_a_barrier`,
`search_completes_while_reranker_holds_a_barrier_blocking`.

### Wave 8 — What goes into the index

Each step is a comparison on the ruler of Wave 1. A change needs its own ADR, because it asks
for new indexing; a tie keeps what exists.

- [x] S8.1 Size of the passages: the window of today, `structure-384-48`, `structure-256-32`.
  This does S5.2 to S5.4 of `2026-12-05-sota-vector-and-storage-engine`
- [x] S8.2 (closed, not run: the maintainer refused it, D46) Embedding model: ADR-0048 made today's model final without running the two other
  finalists again. Run the three as they would be delivered (license first, ADR-0022). Another
  winner supersedes ADR-0043 and ADR-0048
- [x] S8.3 No vectors for minified and generated code
- [x] S8.4 Data and configuration files with and without vectors, and the recipe that turns code
  into comments and declarations: quality, size, indexing time
- [x] S8.5 Hidden context of documents and of recognized text, diversity, very short passages,
  and the factor for repeated text: keep, change, or remove each
- [x] S8.6 The ADRs, and how an existing index changes in the background without a gap. The
  reader of docx then also keeps the hyphen that must not break (B25)

**Acceptance:** one report with every comparison and its interval.
**Gates:** Q1 to Q3; I3, R3, R4, and D2.
**Tests** (D40): `a_data_file_gets_no_vectors`,
`an_old_index_loses_the_vectors_of_data_files_and_embeds_nothing`,
`a_search_answers_while_these_vectors_leave`.

### Wave 9 — A question in one language, a document in the other

- [x] S9.1 On half A of `sdc-xlang-dev-v1`: why meaning alone reaches 34.9 and the whole search
  27.0 (today 19.8)
- [x] S9.2 At most three candidates, written down first; for example, more weight for meaning
  when the best results by meaning are in another language than the question
- [x] S9.3 (closed, half B not read: D39) Half B, once. Adopt, with an ADR, only if nothing else falls beyond Q2

**Acceptance:** better on half B outside the interval, or closed with the reason written down.
**Gates:** Q2.
**Tests:** `a_question_in_another_language_raises_the_share_of_meaning` (if adopted).

### Wave 10 — Close

- [x] S10.1 Table of expired decisions, indexes of ADRs and specs, architecture text, changelog,
  and the items of the maintainer queue that this plan answers (S4.8, S8.1, S8.4) or makes
  obsolete (the check of ADR-0083 on a real weak machine)
- [x] S10.2 Final report: application of today against the end of the plan, on every set, and
  each line of [`findings.md`](findings.md) checked

**Acceptance:** the "Done when" above. **Tests:** the whole suite of AGENTS §5.

## Affected files and modules

- `crates/seeky-core` (`ranking.rs`, `storage.rs`, `snippet.rs`, `normalize.rs`, a module for
  word forms and function words), `crates/seeky-search` (all of it), `crates/seeky-store`
  (`db.rs`, `bm25.rs`, `high_df.rs`, `function_words.rs`, `ocr.rs`, `writer.rs`, `index.rs`,
  `flat_vector.rs`, `history.rs`), `crates/seeky-engine` (`engine.rs`, `session.rs`),
  `crates/seeky-infer` (the manifest), `crates/seeky-extract` (previews), `crates/seeky-eval`,
  `tools/seeky-bench`, `tools/sdc-generator`
- `apps/desktop/src/search`, `preview`, `api`, `i18n`; `apps/desktop/src-tauri/src`
- `bench/`, `.github/workflows/smoke-gate.yml`, `.github/workflows/ci.yml` (D10), `docs/`

| Public contract | Change | An existing install or caller |
|---|---|---|
| `SearchHit` | new fields: the hit is a passage or a file; copies; words found | old fields stay |
| `SearchRequest` | new fields: the user is typing; offset from UTC | absent means today's behavior |
| `SearchUpdate` | new fields: `typed_filters`, `meaning`, and for each row the words that it has and lacks | absent or empty for a caller that does not read them |
| `get_preview_html`, `Engine::preview_html` | an optional argument: the passage | without it as before |
| `Engine::search` | runs the pipeline of the application, not the frozen one | only the evaluator and tests call it |
| `UnitRef`, `LexicalIndex`, `FilenameIndex` | a file as a unit; evidence per word | inside the workspace only |
| `RankingConfig` | version 3 | not saved in any install; `seeky-bench` refuses version 2 by name, as today with an unknown version |
| Query language | a bare date is text; `after:`, `before:`, `date:` are new; `in:` takes a folder name | in the notes of the release |
| Model manifest | an optional field: the usual difference of meaning | absent means that the rule is off |
| `store_meta` | version of derived sets; mark of the identity backfill | computed once, in the background |
| `files.content_hash` of files with recognized text | the identity of the recognized text | written once; an older version reads it |
| `seeky-bench` | `eval` without `ranking` measures the application; two new commands | records say which pipeline ran |
| `Engine::open_for_measurement`, `open_for_measurement_without_model`, `visit_indexed_files` | new, for `seeky-bench` only, never a Tauri command (D15) | nothing that exists changes |

## Risks and rollback

- **A score fitted to searches made from the documents.** Counterweights: judged questions,
  guards in the fit, the blind pairs, and a flat optimum (911 of 1,296 settings are within
  1 point of the best; 410 respect every guard).
- **The guard for conceptual questions is weak today**: the old sets have only 37 of them. S1.6
  brings at least 50 to each split. If S4.8 finds no setting that respects every guard, the plan
  does not trade one kind of question for another: Wave 9 then comes before S4.11. (The first run found none; D35.)
- **People know the order of today**: 50 % of the first ten results of the history stay. This
  is why the blind pairs come before the default changes.
- **`unsafe` code inside FTS5.** One small module, a comment for each block, a reference
  implementation, and tests with random expressions. Without it the evidence is computed from
  the stored passages, which is slower.
- **Files without text add noise.** They only enter with words of the name or folder.
- **Rollback.** Waves 1 to 7 and 9 change neither the schema nor the index: reverting the pull
  request is enough. The new score has a switch until S4.11. The identity of scans can stay
  after a revert.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | May the history remember which result was opened? ADR-0045 forbids it today: no result, no identifier, no path | no; yes, with a new ADR, a step of the database schema (older versions cannot open the index afterwards), and its own pull request | no: the desk check and the blind pairs give what this plan needs without keeping more about the user | nothing |
| 2 | Who judges the 30 blind pairs? | the maintainer; a second person as well | the maintainer | S4.13 |
| 3 | When does a release go out? | after Wave 4; after Wave 5; at the end | after Waves 2, 4 and 5: that is what a user notices | nothing |

## Decisions

### D1 — One plan or several? (2026-12-25)

- By: llm:claude-opus-5-6
- Options: one plan for each subject; one plan with a table of all findings
- Chosen: one plan, because the maintainer asked that nothing be left behind, and the parts
  share the ruler of Wave 1. Each wave is a pull request that can land and stop on its own.
- Revert: split the waves that are not started into plans, and move their lines of `findings.md`

### D2 — Is the reranker on by default? (2026-12-25)

- By: llm:claude-opus-5-6
- Options: on, as proposed to the maintainer before this plan; off until measured again
- Chosen: off until S7.3. For words of the content it raised the first place from 21 to 39 %
  on top of today's order. On top of the new score it takes away 1.2 points on average when it
  is added, and more when it replaces the order.
- Revert: S7.3 decides with the new sets

### D3 — What the review of this plan changed (2026-12-25)

- By: llm:claude-opus-5-6, after a read-only review by an agent that did not write the plan.
  It is not an approval.
- All of its 20 points were checked in the code and accepted. The main ones: the frozen pipeline
  goes first and not last; the old sets repeat their questions, so intervals are now counted by
  distinct question; repetition still won over a second word, so the score saturates faster; the
  cases without a value have rules; the opened result leaves the plan because of ADR-0045; the
  reranker adds to the score before the new default; every wave names its records and gates.

### D4 — How the steps of Wave 1 were split (2026-12-25)

- By: llm:claude-opus-5-6
- S1.2, S1.5, S1.6, and S1.11 were each more than one commit can hold (AGENTS §4.7). They became
  S1.2 + S1.12 + S1.13 + S1.14, S1.5 + S1.15, S1.6 + S1.16, and S1.11 + S1.17. Nothing was dropped.
  The version of a derived set comes from S3.4, because the records of this wave need it; the rest of
  S3.4 stays there.
- Found while reading the code for S1.1: `search_ranked`, the entry point for evaluation, gave a
  typed folder or date to the model as part of the question, and the application does not. S1.2 closes
  it: one search.

### D5 — What the review of S1.1 changed (2026-12-25)

- By: llm:claude-opus-5-6, after a review by an agent that did not write the ADR (17 points; each
  one checked in the code or in the data, and accepted).
- The main ones: the pipeline has a version number, because a record could not say that the code
  had changed the order; a question that is in several sets takes the judgments of the newest one, not
  a mean; a run with code asks every question (it counted the others as zero); `desk-check` and
  `blind` search in a scratch copy, since opening an index writes to it; the questions that a model
  writes have a pool.
- Considered and refused: letting a hosted model read text that is public but not synthetic. ADR-0026
  and ADR-0028 forbid it, this plan was approved with them, and the local model is enough. Only the
  maintainer should loosen a limit of this kind.
- S1.16 comes after S1.8, because its pool is made with the lists of `blind`.

### D6 — The hybrid golden file runs the default model (2026-12-25)

- By: llm:claude-opus-5-6
- Found in S1.2: the file was last captured on the prototype, on 2026-11-27, with the model of another
  product. Seeky may not distribute that model, so nobody else could capture the file, and it had
  not followed the order of the application (C25). From now on each change of the order must capture it.
- Decision: the test opens the pack of the default model (ADR-0043) from `SEEKY_MODEL_DIR`, and
  the file names the model. SPEC-0005-R19 and SPEC-0002 §5.5 say so. A test that needs no model
  compares the numbers of the two files, so CI fails when one of them is forgotten. Accepted by
  an independent reviewer (ADR-0029).
- Not changed: `two_speed_gates` can still take the old model as a fallback when no other is named.

### D7 — The configuration names the reranker (2026-12-25)

- By: llm:claude-opus-5-6
- Found in S1.13: SPEC-0002-R42 asks for one entry per active model, also the reranker, and the
  engine wrote only the text model. Two runs with different rerankers gave one `config_hash`.
- Decision: the engine names the reranker that a search of the present settings runs with. It does
  not say whether the model is in memory, because that is not a setting: the same settings would
  give two records. A pack that failed to load is not named. It is a correction of its own, in its
  own commit, because the technical configuration in Settings shows it too.

### D8 — What makes two measurements two searches (2026-12-25)

- By: llm:claude-opus-5-6
- The accepted text of R43 says that `compare` accepts two records that differ only in knobs of the
  ranking. One knob, `rerank.enabled`, also brings a model and its provider into the configuration.
- Decision: the hash that tells two searches apart leaves out the ranking, the reranker, its
  provider, and the name of the run. When both records have the same `rerank.enabled`, the
  rerankers are compared by themselves, and a difference is refused. The hash of an index leaves out
  the same parts, so an index that the harness made before has to be made again.
- A `ranking` section may leave out its `version`, because it names only what it changes. A ranking
  that reranks is refused while no reranker is loaded: the record would name a search that nobody
  ran.
- `eval --baseline` reads the baseline before it measures. It used to refuse it at the end, after a
  `test` split had lost its only exposure.
- The summary of `compare` never showed the table of paired differences, which only a report with
  its own quality section had. Now it does.
- `idle` and `ocr` have no split and no metrics, so their base hash is not that of an `eval`.

### D9 — Which questions decide, and with which group (2026-12-26)

- By: llm:claude-opus-5-6
- The fields `kind` and `answer` of a question (SPEC-0004-R30) came with S1.14 and not with S1.6:
  the groups and the rule for copies read them. S1.6 only uses them. The hash of every published
  set of questions is the same as before.
- Two sets that hold the same question, while neither replaces the other, are refused. Taking one
  of them would hide which judgments were used.
- All first records of `--pair` are of one system, and all second records as well: the mean of
  two systems is the measurement of neither.
- A family of categories is a row only where a category is too small to decide. Otherwise it says
  again what its categories say.
- Found on the way: a run with source code in it lost its weighted number in every `compare`,
  because the reader gave all its questions the configuration of the run. Fixed, with a test.

### D10 — The CI runs the tests of the data tools (2026-12-26)

- By: llm:claude-opus-5-6
- Found in S1.17: the tests of `tools/sdc-generator`, `dataset-fetch`, `qrels-drafter`, `pool-drafter`,
  `sdc-v2`, and `context-bakeoff` ran on no machine but that of the author. A name in a spec
  proves nothing when nobody runs the test. One of them had failed since `sdc-v2` was published.
- Decision: a step of the job that checks the specs runs them. They need no package, no network, and
  no large file: tried on a clone without the files of Git LFS, in 40 s.
- Corrected the same day: two of the three test files of `context-bakeoff` need NumPy, which the trial had and
  the CI machine does not, so the step failed there from the first day and nobody read it. No spec names a
  test of that finished experiment. Only the test of its corpus runs in the CI now.

### D11 — What a list means that was cut before a filter (2026-12-26)

- By: llm:claude-opus-5-6
- Found in S1.11 by the promised test `post_filtering_does_not_hide_truncated_depth`: the harness took a
  short list for a complete one when the candidates had been cut before a filter. The engine said so
  (`candidate_cap_reached`), and nobody read it.
- Options for a filter that the user typed (`ext:pdf`): stop the run; measure the list as it is.
- Chosen: measure it. A hybrid search always fills its candidate list, so the other rule would stop
  every run of `sdc-desk-v1`, which has these questions, and it would hide the loss that S2.8
  repairs. The record counts the questions. For filters that a question declares the run stops, as R32
  says.

### D12 — Promised tests that fail (2026-12-26)

- By: llm:claude-opus-5-6
- Found in S1.10: of the eight tests, two fail, and a variant of a third one:
  - a filter that is typed (`ext:pdf`, `in:`, `hoje`) reaches none of the three retrievers before
    their lists are cut (finding B7);
  - a PDF without text has its row, its entry, and its reason, and its name does not find it (B3);
  - the blocking `search` keeps its read snapshot while the reranker works, so another call that
    clears the history waits for the reranker (E9). A session, which the application uses, does not.
- Options: `#[ignore]` in the tree; a branch; a patch file with the plan.
- Chosen: patch files in the folder `failing-tests/` of this plan (empty and gone since S7.2). The step that repairs the cause applies
  its file with `git apply`, and the test goes to the tree with the repair, as section 6 of `AGENTS.md`
  asks. The list of excused names says where they are. The status of the requirements says what is open.
- `os_component_tier_loads_no_graph_and_no_session` had nothing to test: no code has a component of
  the operating system as the default recognizer. SPEC-0009-R2 loses that clause, and says when it
  comes back.
- The write in the test of the barrier is the deletion of the history. To index a file would prove
  nothing, because indexing pauses while a query runs (SPEC-0007-R6).

### D13 — A measurement reads PDF files, or says that it does not (2026-12-26)

- By: llm:claude-opus-5-6
- Found in S1.3: `seeky-bench` opened the engine without a PDF reader whenever a run had no model. All 17
  PDF files of `sdc-smoke` were indexed without text, also in the gate of the CI, which downloads a
  reader for them. A note of 2026-11-29 called it a gap that nobody had decided.
- Decision: a run without a model opens the engine as the application does, only without the model
  (`Engine::open_without_model`). `open_lexical` stays without a reader, for tests that must not
  depend on a library of the machine. Both are functions of the engine for tools; no command of the
  application changes, and an old index stays valid.
- An index says what it could read (`readers`), the record of a run repeats it, and it is part of the
  hash of the configuration. A corpus with PDF files and a run without a reader is an error, with a
  flag for who wants that. An index made before has no such entry, so it has to be made again.
- Of the nine configurations, four were copies of one and are deleted, and two have the name of what
  they measure now: `app-cpu` and `app-lexical`. `ci-smoke-lexical` keeps its name, because the workflow
  reads it from two commits.
- With the text of the PDF files, the application scores nDCG@10 69.77 on the 40 questions of the
  gate, not 57.00; first place 72.5 %, not 65; recall@100 83.8 %, not 67.7.

### D14 — How the corpus is divided between S1.5 and S1.15 (2026-12-26)

- By: llm:claude-opus-5-6
- The two steps were divided by what a file is. The profile, though, can only be built when all of its
  parts exist: one plan decides the kind, length, format, name, folder, and copies of every file.
- Decision: S1.5 brings the parts that need no source from outside, S1.15 the sources, the texts, and
  the plan of the whole corpus. Nothing was dropped.
- The renderers of the data files and pictures have a lock file of their own. The hash of the first
  one is in the manifest of `sdc-smoke`, which is committed, and does not change.
- A judgment of a file without text cites no passage. The tools know such a file by its format, or by
  the hash of the empty text where they have no corpus.

### D15 — An engine for a measurement starts nothing by itself (2026-12-26)

- By: llm:claude-opus-5-6
- The folders of a copied index are the real folders of a person. `Engine::open_for_measurement` does not
  list, read, or watch them: no lane, no watcher, no check of the folders, no backfill, no resumed build.
  One value decides this, at the one place where an engine starts its work.
- For the later waves: what a wave adds to existing indexes in a backfill (S2.2, S8.6) is missing in such
  an engine. `wait_for_derived_sets` has to make it, or `desk-check` measures the new build with old
  data.

### D16 — Which model is a local one, and whether it is good enough (2026-12-26)

- By: llm:claude-opus-5-6
- `sdc-desk` has public text that is not synthetic, and only a local model may read it (D5, ADR-0026, ADR-0028). The
  model that was planned for this has a local name, but the proxy passes it to a server with a public address. A question
  with one invented sentence showed it, before any text of the corpus was sent.
- Decision: a name proves nothing. Local means that the program that runs the model is on the machine of the
  maintainer, and answers at its own address (127.0.0.1). The models of the proxy count as hosted, and read synthetic
  files only.
- Such a model was on the computer already: `qwen3.5:9b` (Apache-2.0, 5.6 GB, SHA-256 `02d45dc1cf45…`), a third family
  beside the two hosted ones. It runs in the `llama-server` of the project, on 127.0.0.1, with at most 900 tokens of
  reasoning for each answer.
- Whether it is good enough was measured before it checked anything: three models read the same 117 questions about
  synthetic files, with the first wording of the rules, which had many bad ones.

  | Two checkers | Same verdict | Kappa |
  |---|---:|---:|
  | the two hosted models | 64 % | 0.19 |
  | the local one and `gemini-4-neon` | 69 % | 0.28 |
  | the local one and `deepseek-v4.1-flash` | 81 % | 0.44 |

  It agrees with each large model better than they agree with each other. Without reasoning it accepts nearly
  everything (kappa 0.12 to 0.23), so it is not used that way.
- What the numbers also say: no model is a sure judge of what a person would type. So the rule that makes the
  questions carries the weight, the check removes the worst, and some odd questions stay in the set. They
  make a comparison noisier, and favor no variant.
- Refused: a rule that lets hosted models read public text. It is not needed now.

### D17 — How the questions of a desk are made (2026-12-26)

- By: llm:claude-opus-5-6
- One maker serves `desk-check` and `sdc-desk-v1`, so both ask the same kinds of questions. It has rules of
  its own for what a word is, and does not call the engine: a build with other rules for words has to get
  the same questions, or its answers could not be compared.
- A `content` question has three to five words. SPEC-0004 said three or four, and then at most 6 % of all
  questions could have five words or more, where real use has 20 %.
- A name that more than ten families share (`index`, `README`) gives no question.
- Measured with an invented desk of 40,000 files and 627,000 passages (571 MB of text): 44 seconds on one
  thread, and 0.9 GB of memory besides the text (`the_questions_of_a_whole_desk_are_made_within_the_limits`,
  run by hand).

### D18 — What `sdc-desk` does not copy from the real desk (2026-12-26)

- By: llm:claude-opus-5-6
- The corpus has the proportions of §4.4 of SPEC-0004, each within 1.2 points. Three things
  of the real desk are not in it, and a measurement that depends on them needs `desk-check`:
  - **Short source files.** On the real desk 34 % of the source files have one passage, here 14 %: this
    repository and the committed files have only 75 different ones that are that short.
  - **The very longest files.** The spec allows 100,000 passages, so the longest file here has 6,700.
  - **Size.** 6,000 files in place of 40,000. A search has fewer wrong files to choose from, so every number
    is better here than on a real desk. Only differences between two builds count (ADR-0105).
- One of the 6,000 files is in no index: a `.css` file of this repository, a format that the application does not
  read. No question asks for it.
- Its public texts are encyclopedia articles, in Portuguese and in English. No report, contract, or e-mail of a real person is in it: those of the
  corpus are written for it.

### D19 — The desk check asks some kinds in an easier way than the evidence did (2026-12-26)

- By: llm:claude-opus-5-6
- The check of a copy of the real index (2,928 questions, whole index), without the reranker, as the
  evidence was measured, gives the numbers of [`evidence.md`](evidence.md) section 2 for words of the content
  (57.5 % in the first ten, there 59 %), words of the file name (82 %, there 82 %), and files without
  text (0.5 %, there 0 %). Three kinds find more: singular and plural swapped (52.5 %, there 29 %), title
  and detail (40.5 %, there 14 %), and file name and detail (46 %, there 32 %).
- The reason is in the two makers. The evidence swapped every word, took its words at random, and did not
  check that only one document has them. `desk-check` swaps one or two words, takes the longest ones, and
  asks only what one family of files answers (D17). That is nearer to a person who remembers a document.
- Consequence: later waves are compared with the desk check of today (S1.9), and not with the
  percentages of the evidence, which came from other questions.

### D20 — A measurement of the order gives the reranker no time limit (2026-12-26)

- By: llm:claude-opus-5-6
- The application gives the reranker what is left of 500 ms, and skips it or cuts what it reads when a rolling
  estimate of its cost says that this does not fit. The estimate depends on how busy the computer is.
  187 questions asked twice, with the reranker that the settings of the index have on, did not get the same
  places. Without the limit, 127 questions got the same places in 8 rounds of 8, with one to four
  searches at the same time.
- Options: count in the record how often the reranker ran; no limit; keep it as it is
- Chosen: no limit, because a comparison before and after a change would else measure the load of
  the computer. `desk-check` and `blind` set it when the saved settings rerank; a `ranking` section
  that reranks has to name the limit itself, and is refused when it does not (SPEC-0003-R42, R48). `perf`
  measures the time with the limit of the application.
- What it says about the application (E11): with the reranker on, the same search can come in
  another order from one time to the next. Wave 7 decides what to do about it.

### D21 — The desk check does not read the search history (2026-12-26)

- By: llm:claude-opus-5-6
- R46 also asked for the number of words of the searches in the history of the index, and the first version
  counted them. SPEC-0002-R58 forbids the harness to call the history API, and its test
  (`bench_does_not_reference_the_history_api`) stopped the change.
- Options: amend SPEC-0002-R58 to allow a count; leave the count out
- Chosen: leave it out. ADR-0105 does not ask for it, and a tool that never reads what a person searched
  cannot leak it. The questions keep the lengths that were counted once, by hand, in 69 searches
  (SPEC-0004 §5.4). When use changes, that count is made again in the same way.

### D22 — What the independent review of the wave changes (2026-12-26)

- By: llm:claude-opus-5-6, after five agents that wrote none of it read the engine, the harness, the desk
  check with `blind`, the tools for the corpus and the judgments, and the documents (state of `ee74db8d`).
  Each point was checked in the code before it was accepted.
- No fault in the search of the application. Two faults had to be repaired before the wave can end: the desk
  check could not have been repeated after Waves 2 and 8 (C36), and two tools could send files that are not
  synthetic to a hosted model without asking (C42; nothing was sent that way).
- C36: the files of an index are numbered by folder and path, the family of a file comes from its text, and
  the questions of a comparison can be made from the older copy and asked in the newer one.
- C34: an index of `sdc-desk` reads its pictures, as the index of the maintainer does. Without the option,
  `index` says how many pictures it leaves out. The application leaves them out by default, too.
- Five findings had a step whose words did not ask for all of them: S3.6, S4.6, S5.3, S5.6, and S6.10 do now.
- SPEC-0008-R8 is open again until S2.3, because its test fails today.
- One of the agents counted the lines and categories of three `test` files of questions with a script. It saw and
  printed no question and no judgment, and no search ran on them.

### D23 — Where the public texts of `sdc-desk` come from (2026-12-26)

- By: llm:claude-opus-5-6
- The English texts came from the copies that BEIR made of SciFact, NFCorpus, and FiQA. The cards of the copies say
  CC BY-SA 4.0. The authors say something narrower for two of them:
  [FiQA](https://sites.google.com/view/fiqa/home) is for non-commercial use, and
  [NFCorpus](https://www.cl.uni-heidelberg.de/statnlpgroup/nfcorpus/) for academic use. SPEC-0004 §4.2 allows no such
  source. S1.15 had taken the license of the copy.
- Options: (a) loosen the rule for a corpus that is never committed, since ADR-0022 lets an evaluation use such texts
  when nothing is redistributed; (b) the free English text that is at hand, SciFact and the documents of this
  repository; (c) the English part of MLDR, long articles of Wikipedia, like the Portuguese texts
- Chosen: (c). (a) would publish questions with words of texts that may not be used freely. (b) has 14.7 million
  characters where the corpus needs 29.6, so at most 28 % of the text of the documents would be English. In the copy of the
  real index, 47 % of the passages of documents are English and 49 % Portuguese. With (c) both languages have
  texts of one kind, one license, and the hashes were pinned already (`bench/datasets/mldr-en`).
- SPEC-0004 §4.2 now says that the license of the authors counts, and the notice names their page.
- Cost: 1.09 GB to download. The corpus with the old texts stays on the computer that built it, and no number of it
  enters a report.
- The English articles have no line with their title. The generator took their whole first paragraph for it and out
  of the text. It now names such a text by the subject of its first sentence, and the text stays whole.
- The new corpus (`2a4d7b91…`): 6,000 files, 86,529 passages. The old one had 97,366, with 5 % less text, because each
  short post brought a heading, and the generator counts headings. 46 % of the text of documents is Portuguese
  and 54 % English. The 4,011 synthetic files are the same, byte for byte.

### D24 — Who judges the pooled files that are not synthetic (2026-12-26)

- By: llm:claude-opus-5-6
- The questions of the kinds *conceptual*, *two languages*, and *code* are about invented files. Their pool, the first
  20 files of three systems (the application, the text alone, the meaning alone), also has public files. A hosted model
  may not read those. The local one (D16) had to judge them, with evidence for each grade, in the form that the hosted
  ones use.
- It did not work: 92 % of its answers broke a rule of that form, most often a grade 0 with passages. So its judgment
  was measured without the form, on 583 pairs of `sdc-v2` (`dev`) whose grades are published. It read them without
  reasoning, and only its grade was taken:

  | Published grade | Model: 0 | 1 | 2 | 3 |
  |---|---:|---:|---:|---:|
  | 0 | 194 | 7 | 0 | 12 |
  | 1 | 66 | 35 | 5 | 10 |
  | 2 | 28 | 1 | 0 | 44 |
  | 3 | 9 | 10 | 13 | 137 |

  "Does this file satisfy the question?", grade 2 or more, is right for 194 of 242 files that do and for 302 of 329 that
  do not. Often it does not tell 0 from 1, or 2 from 3. Reasoning did not help (102 pairs). An answer that stops
  after the grade agrees with the whole one in 550 of 571 pairs, and takes less than a quarter of the time.
- Decision: a rule judges these pairs, and the model only checks it. A file of another source does not answer a question
  about an invented file: grade 0. The model grades each pair without knowing that. At 2 or 3 the rule is wrong for
  the question, and the question leaves the set.
- What this does to the set: in a trial with 36 questions, 5 of 12 *conceptual* ones left, and one of 12 of each other
  kind. They were vague, such as a wish that many articles of an encyclopedia satisfy. The model is wrong at times
  too: it gave 2 or 3 to 27 of the 329 files that do not satisfy. Such a mistake takes a good question out. That
  makes the set smaller, and favors no way of ranking.
- The check comes before the reviews of the questions are applied, because only a draft question can be rejected.
- Refused: to send public text to a hosted model; to publish the grades 1 to 3 of the local model as judgments.

### D25 — Wave 2 begins beside the end of Wave 1, and some of its steps at the same time (2026-12-26)

- By: llm:claude-opus-5-6
- The last steps of Wave 1 wait for a model on this computer, which checks questions for hours. Meanwhile the records
  and the first steps of Wave 2 are written on a branch that starts at the branch of Wave 1. No number of Wave 2 is
  measured before the reference report of Wave 1 (S1.9) exists.
- "One agent at a time" protects files that several steps change. Steps that share no file run at the same time, each in
  its own worktree. The owner of the plan reads every change and puts them into one history, one step per commit.
- Three steps are new, because S2.6 found more than the PDF files that it was about: S2.15 (RTF), S2.16 (TIFF), and
  S2.17 (read again only what was refused). S2.18 is the part of S2.3 that changes no behavior.

### D26 — What the review of the records of Wave 2 changed (2026-12-26)

- By: llm:claude-opus-5-6, after the reading of llm:claude-sonnet-5-6 (fourteen findings, five of them blocking)
- Four rules would have led to wrong code. The later pages of a TIFF whose first page is recognized would never be read. A
  second version number, chosen freely, could take the number that a later change needs, and that change would be lost.
  A page that becomes the first one kept a vector without the context of its document. And a file without text would fall
  behind everything that the reranker read.
- The fifth: with the weights of today, a name counts 0.1 in a question, where the meaning counts 3.0, and 0.1 beside a
  code. A file that only its name can find would stand behind all 200 candidates of the meaning. Decision: when its name
  and folders hold every word of the query, its rank counts a second time, with the highest weight of the other
  lists. It is a rule for one wave: the score of Wave 4 reads the evidence of each word and takes its place.
- Refused: the same rule for files with text. It would change the order of all results before the set that measures
  orders exists, and it is what Wave 4 does with a fit and with guards (B23).
- The second reading found one more blocking fault and four smaller ones. A file cannot get a score between two equal
  ones: it carries the score of its neighbour, and the place decides. That also ends an older fault: results whose scores
  differ by less than 0.001 were ordered by a hash (B27). The name itself has to hold a word of the query, not only its
  folders. The words that do not count come from the fixed list of ADR-0104, because a small index has no common words.
  A TIFF whose other pages wait is marked as unfinished: with recognition off at the update they were lost for good.

### D27 — A page that is too large is made smaller, not refused (2026-12-26)

- By: llm:claude-opus-5-6
- S2.6 looked for the reason of every PDF without text. The last five are scans whose recognition failed, all for one
  reason: a page is drawn at 300 dots per inch, and may have 16,777,216 pixels. A page of A3 has 17.4 million, so
  Seeky refuses every scanned A3 page, and every scan that was stored at 72 dots per inch. Pictures have the same limit:
  14 of 11,388 are refused, all below 40 million pixels. A page of A4 at 600 dots per inch has 35 million.
- Drawing a page smaller costs nothing. A larger picture must be decoded whole first, so its limit becomes 40 million
  pixels, if the peak of memory stays within O2; what was decoded is then reduced to the old limit.
- A repair alone would reach nobody's files: a page whose recognition failed once is never tried again. So a file that is
  read again for a newer reader also tries its failed pages again, once.
- It is a step of its own (S2.20), with a small ADR, because ADR-0078 set the limit for pictures.

### D30 — The forms of a word count as one word, so S4.2 comes into Wave 3 (2026-12-26)

- By: llm:claude-opus-5-6
- Options: S3.8 as planned, with each form as its own word of the FTS5 expression, and the function of S4.2 in
  Wave 4; S4.2 before S3.8; no forms before Wave 4
- Chosen: S4.2 before S3.8. As separate words each form brings its own credit, and the same rule falls from 61.8 to 57.1 on
  the questions of the desk; counted as one word it rises to 62.1, and by 0.6 to 2.7 in the old sets (section 8 of
  `evidence.md`). The order between two waves would have been worse than today's, and Q2 would have stopped it. Without
  forms, Wave 3 would leave names, snippet, and previews with a reading that the text does not share.
- The rule of S3.8 stays as planned. The start of a word for everything was equal, and it finds and marks what
  nobody asked for (A15, G9); the start of a word only for unknown words loses the plurals of other languages.
- Small additions that the records of the wave name: a function word in capitals is a word (`OS 1234`), and the Spanish
  plural in `-les`.
- Revert: an empty table of endings gives words without forms, and they are searched by their start

### D33 — Wave 5 goes before Wave 4, and S5.5 goes with Wave 4 (2026-12-26)

- By: llm:claude-opus-5-6
- Options: Wave 4, then Wave 5, as numbered; both beside each other, on two branches that start at Wave 3; Wave 5 first, and
  Wave 4 on a branch that starts at Wave 5
- Chosen: Wave 5 first. Wave 4 waits for the finished `sdc-desk-v1` (S4.8), and at its end for the blind pairs that the maintainer
  judges (S4.13); nothing of the screen waits for either. Two branches beside each other would change the same specs and
  the same update of a search twice. The code of Wave 4 that stands alone (S4.3 to S4.5) is made at the same time.
- S5.5 (each row says why it is there) needs the counts of Wave 4 and lands with it.
- Revert: none needed; the order of the pull requests is the order of the branches

### D28 — "A little related" also takes the question out (2026-12-26)

- By: llm:claude-opus-5-6
- The delegated reader did not accept D24 as it was written. A pair to which the local model gives grade 1 got the
  grade 0 of the rule, with that model as its checker, although it had given another grade. Recall and MRR count
  grade 1 as relevant. In the table of D24, the published grade is 1 or more for 46 of the 53 pairs to which the
  model gives 1.
- Decision: the question leaves the set at any grade above 0. So each published 0 of a public file is one that the
  rule and the model both gave.
- Cost, counted on the first 328 questions of the check: 40 instead of 25 of 111 *conceptual* questions leave, and 25
  instead of 18 of 217 *code* ones. Enough stay for 50 of each kind in each split.
- What stays true, and belongs in every report on the set: the model misses 48 of 242 files that do satisfy (D24),
  and it sees only parts of a long file.
- (D25 to D27 are decisions of Wave 2.)

### D29 — A hosted model checks the rest of the public files (2026-12-26)

- By: the maintainer, for the endpoint; llm:claude-opus-5-6, for the limits
- The model of D16 had worked for more than three hours on the graphics card of the maintainer, who was using the
  computer, and nobody had asked them. It had done 9,203 of 18,332 pairs. They want the remote endpoint for this work.
- Decision: the public texts of `sdc-desk` may go to a hosted model (ADR-0114). This takes back what D16 and D24 refused.
  The files of a person stay on their computer. No model runs for hours on a computer in use without a question first.
- What is done stays: the kinds *code* and *conceptual* are checked. Only *two languages* is left, and only as many of its
  questions as the set needs.
- How good the hosted model is, on the same 571 published pairs as in D24 (rows: published grade; columns: its grade):

  | | 0 | 1 | 2 | 3 |
  |---|---:|---:|---:|---:|
  | 0 | 192 | 7 | 6 | 8 |
  | 1 | 66 | 29 | 20 | 1 |
  | 2 | 12 | 3 | 10 | 48 |
  | 3 | 6 | 15 | 34 | 114 |

  By the rule of D28 it misses 18 of 242 files that satisfy, where the local model misses 48. The same model took part in
  the published grades, so part of this is agreement with itself.
- Result: 3,503 pairs of 142 questions; 31 questions leave. With the reviews of the questions, 96 (dev) and 99 (test)
  *code* questions are left, 60 and 52 *conceptual* ones, and 52 and 56 in *two languages*. Each kind was checked in the
  order of its numbers until it had enough; the questions after that leave with `trim`, unchecked.

### D31 — The answer key of `sdc-desk-v1` lives in a private repository (2026-12-26)

- By: the maintainer
- The questions, the grades, and the answers of the models are 33 MB, and the finished set adds to that. The maintainer
  does not want them in the public repository. They were on the branch of Wave 1 for about ten minutes.
- Decision: the private repository `seeky-bench-data` of the maintainer keeps them under the same paths, and the finished
  set too. The public repository has the tools, the recipe of the corpus, the reports, and the hashes of the set, and
  its `.gitignore` keeps the files out.
- What it costs: who cannot read the private repository cannot repeat a measurement on `sdc-desk`. The older sets stay
  public, and the smoke gate of CI uses one of them. SPEC-0004 gets the rule with the publication (S1.6).

### D32 — The checker of the pool judges the grades, not the question (2026-12-26)

- By: llm:claude-opus-5-6
- `qwen4-35b-a3b` checks one question with the files of its pool. The file that answers the question is already judged
  and is not in the list, so in most lists every grade is 0. The model did not know this. Of its first 33 answers, 13
  rejected the question because no file in the list answers it, and some replies took more than eight minutes.
- Decision: a note goes with every question (`--rubric-note`). It says that the question and its file were judged before,
  that a list with only the grade 0 is normal, and that the model checks each grade and names only those that it
  changes. The 33 answers from before are not used; they are kept beside the new ones.
- What it costs: the note tells the model to answer the checks of the question itself with "yes", so these fields say nothing here.
  The questions had their own check by a second model (S1.16).

### D34 — Four public sets take the place of `miracl-es` (2026-12-26)

- By: llm:claude-opus-5-6
- The plan names `miracl-es` for the languages of text without stemming. It has 10.4 million documents and no files. An
  index of it takes days on this computer, and it says nothing about files.
- Decision: the 149 questions in Spanish, French, and German of four sets of this repository take its place in the
  comparison of the waves. They are few, so a loss is only seen when it is large.

### D35 — The fit runs again after a rule was corrected (2026-12-26)

- By: llm:claude-opus-5-6
- The first run of S4.8 found no setting that keeps every guard. By ADR-0110 decision 13 the new default would then wait for
  Wave 9.
- Chosen: correct the rule that caused it (A38, ADR-0115) and run the same grid with the same guards again. The limit of the
  guard and the grid did not move. Wave 9 is about questions in another language, which passed, so it could not have helped.
- Not chosen: a wider grid, or a fixed share for meaning (both in ADR-0115, with their numbers).
- What this costs: the rule was found by looking at `dev` questions. The half `test` stays closed until S4.12.

### D36 — The new default waits for the blind pairs, not the code (2026-12-26)

- By: llm:claude-opus-5-6
- ADR-0110 decision 14 wants 30 blind pairs, judged by the maintainer, before the default changes. The maintainer asked for
  work without questions.
- Chosen: S4.11 is built on the branch of Wave 4, the pairs are prepared, and its pull request says that it must not be merged
  before they are judged. The queue has the item.

### D37 — The three candidates of S9.2, written down before any was tried (2026-12-26)

- By: llm:claude-opus-5-6
- S9.1, on half A (86 questions, `sdc-s`, the program of Wave 4): meaning alone gets 38.1 (nDCG@10), 50.0 % right file first,
  and recall@100 of 55.8; the whole search 21.6, 23.3 %, and 41.1. Meaning alone is better in 63 questions, equal in 23, and
  worse in none. The cause is the share of meaning (ADR-0110 decision 5): one file in the language of the question that
  has all its words is enough for the smallest share, 10 %, also when the best files by meaning are in another language and
  cannot have these words.
- Each candidate changes only the share `a`. The language of a file is the one that the index stores already.
  - (a) When at least 6 of the first 10 files by meaning have one known language, `cover` is the largest among the
    candidates of this language and those of no known language. Else as today.
  - (b) `cover` is the largest among the first 10 files by meaning, whatever their language.
  - (c) When (a) finds a language, and at least 6 of the first 10 files by text have one other known language, `a` is the
    largest share, 0.8. Else as today.
- The choice, on half A: the best mean nDCG@10 among those that hold Q2 on `sdc-desk-v1` `dev` (each kind, each language) and
  on `sdc-v1` to `sdc-v3` `dev`. Within 1 point: (a), then (c), then (b). Only the chosen one is read on half B, once.

### D38 — The cause in D37 was wrong; the candidates are written again, once (2026-12-26)

- By: llm:claude-opus-5-6
- A replay of the score, which gives the order of the engine for all 1,790 questions of the five sets, shows that (a), (b), and
  (c) change nothing on half A: 19.8 stays 19.8 (the replay counts copies in another way than `eval`, which says 21.6). In all 86 questions
  the share of meaning is already at its limit, because no file has all the words (`cover` 0.18 to 0.87, median 0.49). D37 took the
  weights of before the fit. On `sdc-desk-v1` (a) loses 1.6 points, (b) 12.3, and (c) 1.3. All three are dropped.
- The cause: the limit of the share itself, `share_max`, 0.6. The other 40 % are words, and among many files alike in the
  language of the question a few words more outweigh small differences of meaning. With `share_max` 1.0 half A gets 33.0,
  but `scan` questions lose 3.6 points, beyond Q2. So the limit may only rise when languages differ.
- This is the only second round. If none of these holds, Wave 9 is closed with this reason. Each changes only the limit, so
  a question whose words are all in one file stays as it is:
  - (d) `share_max` is 0.8 for every question.
  - (e) `share_max` is 1.0 when at least 6 of the first 10 files by meaning have one known language and at least 6 of the
    first 10 by text have one other known language; else 0.6.
  - (f) `share_max` is `0.6 + 0.4 · x`, where `x` is the part of the first 10 files by meaning whose known language is another
    than the one that most of the first 10 files by text have; 0.6 when no language has at least 6 of these.
- The choice is made as D37 says, and within 1 point: (e), then (f), then (d).

### D39 — Wave 9 is closed without a change (2026-12-26)

- By: llm:claude-opus-5-6
- The replay of D38 with the three last candidates, nDCG@10, change and 95 % interval:

  | | (d) limit 0.8 | (e) two languages, limit 1.0 | (f) limit by the part |
  |---|---:|---:|---:|
  | Half A of `sdc-xlang-dev-v1` (86; 19.8 today) | +8.4 [6.0, 11.1] | +6.6 [3.5, 10.0] | +7.7 [5.0, 11.0] |
  | `sdc-desk-v1` `dev` (988) | −0.3 [−0.5, 0.0] | −0.1 [−0.2, 0.1] | −0.2 [−0.4, 0.0] |
  | its kind `scan` (52) | −2.3 | −0.7 | −2.4 |
  | its kind `two_languages` (52) | +0.9 [−1.0, 3.2] | +0.3 [−1.2, 2.1] | +1.1 [−0.7, 3.3] |
  | `sdc-v1` (322) | −0.2 | −0.6 | −0.3 |

- (d) and (f) break Q2 on `scan`. (e) holds Q2 as D37 counts it, but it is **not** adopted:
  - on the set that looks like a desk its gain is inside the interval;
  - in `sdc-v1`, `conceptual` and `exploratory` have 37 and 35 questions, too few each for the gate. Together (72) they lose 4.6
    points [1.7, 8.3]. Most of that are files in the other language that nobody judged, but in `sdc-v2`, where more are
    judged, the loss stays. A person who asks in English and has good English files would get Portuguese ones first.
- So this is stricter than the rule of D37, never looser. Half B was not read and stays good for a later try. What is left
  as a limit of the product: a question in one language, with the answer only in the other, among many alike files.

### D40 — What Wave 8 decides (2026-12-26)

- By: llm:claude-opus-5-6
- All on `sdc-desk-v1` `dev` (988 questions), against Wave 6, nDCG@10 (87.4) with the 95 % interval. The report of this wave has the tables.
- **S8.1, the window of today stays.** `structure-384-48` −5.4 [−6.5, −4.3], `structure-256-32` −5.3 [−6.4, −4.2]. The index grows from 524 to 716 and
  755 MB, and indexing on this computer from 46 to 77 and 134 minutes. The score was fitted with the window of today and was not fitted again
  for the others, so these numbers say what a change would do now, not which window is best by nature. The size and the time decide the same.
- **S8.2 waits for the maintainer.** The files of the two other finalists are not on this computer, and a download needs their word (queue).
- **S8.3, closed.** Minified code has 840 of the 597,600 vectors of the copy of a real index, 0.14 %. A rule and its errors cost more than they give.
- **S8.4, adopted for the cost** ([ADR-0116](../../adr/0116-data-files-are-found-by-their-words.md)): data files get no vectors. +0.7 [+0.3, +1.2], and a tie
  on the copy of a real index. The recipe for source code stays: one index was made with whole code instead of comments and declarations and
  without the hidden context. Over all questions it changes nothing (0.0 [−0.5, +0.4]), and code questions gain +3.9 [−3.5, +11.4], a tie.
- **S8.5** ([ADR-0118](../../adr/0118-two-options-that-gain-nothing-leave.md)): diversity by MMR and the length corrections leave. The factor for repeated text
  and the hidden context (the same index as in S8.4) stay, because a tie keeps what exists.
- **S8.6:** the hyphen of docx (B25) is not worth reading every DOCX of everybody again: none of the 1,121 files of the copy has it. It goes in with the next
  change of that reader.
- The tests of this wave change with its decisions. `minified_code_gets_no_vectors` and `a_new_recipe_keeps_the_old_one_serving` have nothing
  left to prove; `a_data_file_gets_no_vectors`, `an_old_index_loses_the_vectors_of_data_files_and_embeds_nothing`, and
  `a_search_answers_while_these_vectors_leave` take their place.

### D41 — The optional full-text engine stays, although its commits can fail on Windows (2026-12-26)

Finding C55 asked for a repair, or for the engine behind the feature `lexical-challenger` to leave. The cause is in the
library (tantivy 0.27): it replaces a small file while another program can still hold it, and Windows refuses. In a trial
this happened in 10 to 21 of 2,000 replacements. The program that holds the file was not identified. A repair is not ours
to make, and the feature is off, not in any build that ships, and not in the CI. It stays because a very large index is the
case where the full text may need another engine (finding D15), and then this comparison is needed.
Who runs its tests on Windows has to expect that error.

### D42 — Data files stay without vectors, and the loss has a number now (2026-12-27)

The finished program lost 4.8 points [-11.0, +0.1] on the 48 questions of `sdc-context-dev-v1`: three small
tables, asked for in other words ("credit card statement may 2026"), leave the first ten. ADR-0116 had said that no
question of the sets asks for this. Three other rules were measured: a vector for the first passage only, and all vectors
for files of up to 2 or 4 passages. Each brings the tables back and loses 4.0 points on the words of a name, which
breaks Q2; no vectors at all loses 1.3 there and gains 0.7 over all 988 questions. So the rule stays. The ADR and the
report of Wave 8 say what is lost.

### D43 — An index of millions of passages gets its own plan, for the vectors and for the full text (2026-12-27)

- By: llm:claude-opus-5-6
- S6.10 says: if the search by meaning alone breaks S2 on the synthetic index of 4.6 million passages, approximate search gets
  its own plan; if another stage breaks it, that stage gets a step in Wave 6. Both break it: the vectors need 173 ms, and the full
  text 216 to 280 ms (p95) for words of the content. The limit is 120 ms.
- Options: a step for the full text in this wave; both parts in one new plan.
- Chosen: one new plan, `2026-12-27-very-large-indexes` (draft). This departs from the words of S6.10. Both parts need the same large
  index to be measured, one without the other does not reach the limit, and the copy of the real index, 7 times smaller, is within it.
- Revert: give the full text a step in this wave.

### D44 — The waves go into `main` with one pull request (2026-12-27)

- By: llm:claude-opus-5-6. The maintainer allowed the merges and the resolution of conflicts on 2026-12-27
- The plan said that each wave lands by its own pull request. The nine are stacked, and `main` meanwhile has the
  plans `2026-12-25-spec-promised-tests`, `2026-12-26-one-release-tool`, and `2026-12-26-changed-scans`, which
  changed 47 of the same files. So `main` was merged once, on `plan/2026-12-25-search-ranking-land`, and that
  branch has the pull request into `main`. The nine stay open for reading, and close when it is merged
- It needs one label (`smoke-rebaseline: ADR-0110`) in place of four. The records that the gate wrote for Wave 10
  were compared here with that allowance: it passes, nDCG@10 of `sdc-smoke-v1`, full text only, is 34.5 points higher
- Where both sides had repaired the same defect (files below a folder that cannot be read, files made during a
  scan, one transaction per file), the version of `main` stays, with the tests of both
- The recipe versions of pictures and spreadsheets are above those of both sides, so those files are read once more
  whichever build made the index. The decisions 0110 and 0116 of the other plans are now ADR-0120 and ADR-0121
- The stronger check of promised tests found one that Wave 4 had deleted by mistake
  (`rounding_a_score_moves_no_result`). It is written again
- Revert: the merge commit of that pull request

### D45 — The blind pairs allow the new default, and prove little (2026-12-27)

- By: llm:claude-opus-5-6, on the 30 answers of the maintainer
- The new list was better in 16 pairs, the old one in 12, and 2 were equal. The rule was written before: the new list is
  not preferred less often than the old one. It holds, so the default changes
- It is weak evidence. Chance alone gives such a difference often (two-sided sign test, p = 0.57). And the sides were not
  even: the page draws each side alone, and the new list was on the left in 22 of 30. The left list was chosen in 19 of the
  28 decided pairs. With the new list on the left it won 14 of 21; on the right, 2 of 7. The mean of the two shares is 48 %,
  a tie. So the pairs neither confirm nor refute the numbers of the desk check
- The lists are those of Wave 4. The waves after it changed the numbers of the copy of the real index by less than one point
- The rule was not changed after the answers were known. `seeky-bench blind` has to give each side half of the pairs before
  it is used again (finding C71)

### D46 — The two other embedding models are not compared (2026-12-27)

- By: the maintainer
- `bekko-a25m` and `granite-97m-r2` are not downloaded, and `bekko-a8m` stays. In the older runs, as delivered, both were
  behind it on `beir-scifact` (66.42 and 65.54 against 71.99, ADR-0048), and `granite` was about seven times slower on
  the CPU. Another winner would make every index new
- What stays unknown: whether one of them is better with the new order

## Log

- 2026-12-25 — llm:claude-opus-5-6 — plan written after the audit of the engine and of the
  screen, and changed after an independent review (D3); waits for approval.
- 2026-12-25 — llm:claude-opus-5-6 — approved by the maintainer, with the recommendations of the
  three open questions. Pull request 233 is merged. Next: S1.1.
- 2026-12-25 — llm:claude-opus-5-6 — S1.1 and S1.4: ADR-0105, the amendments of five specs, and
  the table of decisions, accepted after two readings by an independent reviewer (D5). Nearly
  every decision about the order of results rests on an expired number. Next: S1.2.
- 2026-12-25 — llm:claude-opus-5-6 — S1.2: one search. `search`, `search_with`, `search_ranked`, and a
  session give one list; the frozen pipeline and its configuration are gone; `PIPELINE_VERSION` is 3,
  and both golden files were captured again (D6). Three new tests failed before the change. An
  independent review found that a blocking search did not keep the reranker loaded, and let a panic
  of a stage reach its caller; both entries now share this code. Next: S1.12.
- 2026-12-25 — llm:claude-opus-5-6 — S1.12: the set of common words stores the SHA-256 of its rules, so
  a set of another build is made again in the background and no change of the rules can be forgotten
  in an old index. A measurement can wait until the set is made at the present size of the index:
  the application allows 20%, and two indexes of one corpus could have different sets. Next: S1.13.
- 2026-12-25 — llm:claude-opus-5-6 — S1.13, first part: the configuration of the engine names the
  reranker (D7). The test fails without the correction. Next: the part of `seeky-bench`.
- 2026-12-25 — llm:claude-opus-5-6 — S1.13, second part: one place of `seeky-bench` starts every
  search, with the session of the application; a `ranking` section names only what it changes; the
  record names the pipeline, and `compare` refuses two different ones (D8). The tests were written
  first. Five errors put back on purpose were found by the tests that name them. Next: S1.14.
- 2026-12-26 — llm:claude-opus-5-6 — S1.14: a question counts once, with the newest judgments of its
  line, and an exact copy counts as the file that it copies when the question says so; gate Q2 reads
  each group of questions, and a small group is read with its parent (D9). Records of two or more
  sets are compared together with `--pair`. The 95 % intervals now share one set of random draws: the
  comparison of 950 questions went from 40.7 s to 3.7 s with equal numbers and gates. The tests were
  written first. Twelve errors put back on purpose were found by the tests that name them. Next: S1.3.
- 2026-12-26 — llm:claude-opus-5-6 — S1.17: the 22 promised tests of SPEC-0004 exist: 16 were written with
  the promised name, 3 with a corrected one, 2 were there under another name, and 1 belongs to an open
  requirement. For each one the error that it names was put back, and the test failed. The CI runs
  them now (D10). Next: S1.3, S1.10, and S1.11, at the same time.
- 2026-12-26 — llm:claude-opus-5-6 — S1.11: the seven promised tests of SPEC-0003 exist: two were written, and
  five were there under other names. One of them found that a list cut before a filter passed for a
  complete one (D11). Errors put back on purpose were found by the tests that name them. Next: S1.3 and
  S1.10.
- 2026-12-26 — llm:claude-opus-5-6 — S1.10: of the eight promised tests, four exist now in the tree, one was
  a fuzz target that the check did not know, one had nothing to test (SPEC-0009-R2 amended), and two
  fail today and wait for S2.3 and S2.8 (D12). They show a third defect, in the blocking search (S7.2).
  Errors put back on purpose were found by the tests that name them. Next: S1.3.
- 2026-12-26 — llm:claude-opus-5-6 — S1.3: the configurations measure the search of the application, also in
  the gate of the CI, and a run without a model reads PDF files (D13). Twenty errors put back on
  purpose were found by the tests that name them. Next: S1.5.
- 2026-12-26 — llm:claude-opus-5-6 — S1.5: the generator makes names, folders, data files in six formats,
  pictures, and PDF files without text, all from synthetic words, and the tools that read a corpus accept a
  file without text, judged by its name (D14). `sdc-smoke` is byte for byte the same. Errors put back on
  purpose, one at a time, were found by the tests that name them. Next: S1.15 and S1.7.
- 2026-12-26 — llm:claude-opus-5-6 — S1.7, first part: `seeky-bench` can search a private copy of an index
  and deletes it, also after an error or a panic; it refuses the data folder of the application and any
  path in a repository (D15). The engine for it leaves the folders of the person alone. Errors put back on
  purpose were found by the tests that name them. Next: the maker of questions and `desk-check`.
- 2026-12-26 — llm:claude-opus-5-6 — S1.7, second part: the maker of questions, 16 kinds, each with the file
  that answers it. A second, slow implementation in the tests confirms on 600 small desks that no other file
  has the words (D17). Errors put back on purpose were found by the tests that name them. D16 is corrected:
  the local model needs the server of the maintainer. Next: `desk-check`.
- 2026-12-26 — llm:claude-opus-5-6 — S1.15: `sdc-desk` is built from committed texts, four public datasets,
  and files of this repository, all pinned: 6,000 files, 97,366 passages, the same hash in two builds
  (`a6b65a76…`), each proportion within 1.2 points of the real desk (D18). Eight errors put back on
  purpose: seven were found, and the eighth (the number of passages) has a test now. Next: S1.6 and S1.7.
- 2026-12-26 — llm:claude-opus-5-6 — S1.6, first part: the tools for the set. The split goes by family of
  files, every kind has the same number of questions, and questions without an answer are counted
  outside every average. Next: the questions.
- 2026-12-26 — llm:claude-opus-5-6 — S1.8: `seeky-bench blind` makes the page with two lists for each search. Nothing
  in it says which side is new. What an index of the application has read is taken from its files, since nobody
  recorded it; `desk-check` does the same. Nine errors put back on purpose were found by the tests.
- 2026-12-26 — llm:claude-opus-5-6 — S1.7: `seeky-bench desk-check` asks a copy of the user's index the questions
  that are made from its own files, and writes numbers only. First check of the whole real index, in two
  minutes and without the reranker: the target is first in 40 % of 2,928 questions, and in the first ten in
  63 % (D19 compares it with the evidence). It showed that the reranker's time limit makes the order depend on
  how busy the computer is (D20). Fifteen errors put back on purpose were found by the tests. An older test
  stopped it from reading the search history (D21). Next: the questions of `sdc-desk-v1`.
- 2026-12-26 — llm:claude-opus-5-6 — S1.6, second part: a model can check the questions of a draft, with a
  prompt of its own, and sees only synthetic files unless the caller allows the others. The log goes to
  `apply-review`, which now also takes questions without an answer. Four errors put back were found.
- 2026-12-26 — llm:claude-opus-5-6 — S1.6, third part: `seeky-bench desk-questions` makes the questions of a
  corpus with the maker of `desk-check`, and those that no file answers: a value that no file has, or a
  subject that a model names and the command looks for in every file. `judgments draft` makes the set.
  Trial on `sdc-desk`: 3,114 questions, at least 59 of each of the 16 kinds in each split, 80 without an answer.
- 2026-12-26 — llm:claude-opus-5-6 — S1.16, first part: `pool_drafter draft-questions` lets a model write the
  questions that no rule can make, about synthetic files only; the lists of `seeky-bench blind` are the runs of
  a pool, a long file is sent in part, one copy is judged for its family, and `judgments add-pool` puts the
  reviewed pool into the set. One test goes from the lists to the published set with replies made up for it.
  When the reviewer of a pool rejects a verified question, the log no longer fails: a third one decides.
- 2026-12-26 — llm:claude-opus-5-6 — S1.9, the first full run found a fault of the harness: with source code,
  each question that declares a folder had an empty list, because the folder was looked up in the first root
  of the index. It counted as a miss of the search. In `sdc-smoke-v1` the category
  `mixed_semantic_metadata` had 0.000 with source code, and 1.000 without.
- 2026-12-26 — llm:claude-opus-5-6 — five independent readers went through the wave (D22). The documents are
  corrected in this commit; the harness, the desk check, and the tools follow. The gate of the wave holds so far:
  1,679 searches of a copy of the real index give the same lists in every field with the code of before the wave and
  with that of `521fa0ba`, and so do 560 of them with the reranker.
- 2026-12-26 — llm:claude-opus-5-6 — corrections of the review, first group (C32, C37, C39, C40, C41): the summary starts
  with the number of questions and the plain mean; `bakeoff` counts lists that were cut before a filter; a file
  without text has its identifier, so it can count as found; an engine that measures queues no job when its model
  loads; `blind` asks for as many results as the application, wants the vectors of its model, and takes a double
  click as one answer. Each new test failed before its correction.
- 2026-12-26 — llm:claude-opus-5-6 — S1.6, fourth part: the words of a question that a rule makes stand in one
  place of the text, are words that a person types, and are not in most files of their language; the language
  of the question comes from them. A second model accepts 103 of 117 such questions about synthetic files; of the
  rule before it accepted 72. Its instruction is version 2: an insult or a swear word rejects a question.
- 2026-12-26 — llm:claude-opus-5-6 — corrections of the review, second group (C34, C35): `index` says how many
  pictures it leaves out, `--with-images` indexes them, and a record names the model that recognized its text.
  Recognition runs in the lane of the text model: without that model the flag stops the run, and no record
  says that scans were read.
- 2026-12-26 — llm:claude-opus-5-6 — corrections of the review, third group (C42, C43): `draft`, `review`, and
  `adjudicate` could have sent files that are not synthetic without a word; now they stop before the first
  request, unless `--all-sources` is given. Nothing was sent this way. `emit` no longer writes over judgments when replies are
  missing. Two reviewers who disagree leave a mark in the draft, and a third one decides.
- 2026-12-26 — llm:claude-opus-5-6 — S1.18, first part: FiQA and NFCorpus leave `sdc-desk`, because their authors do not
  allow every use (C44, D23), and the English part of MLDR takes their place in the pinned sources. Nine tenths of the English
  text came from them. Next: the build, when the download is allowed.
- 2026-12-26 — llm:claude-opus-5-6 — the CI step of S1.17 is repaired: it asked for a package that the CI machine does
  not have (D10). The results of the CI are read after each push from now on.
- 2026-12-26 — llm:claude-opus-5-6 — corrections of the review, last group (C36, C38): the questions of the desk
  check depend on the files and not on how an index was made, so a later wave can ask the same ones. They can be
  made from an older copy and asked in a newer one, and the files of a folder can be left out. Another version of a
  document no longer counts as a wrong answer. Errors put back on purpose were found by the tests that name them.
- 2026-12-26 — llm:claude-opus-5-6 — two tests of the engine failed now and then, also on `main`. They wait now for what
  they need (a build that ended, a folder that Windows lets go). One of them had found a small fault of the application: a
  queue that had just looked for a pause could still start one file after it. Corrected, with a test that forces that moment.
- 2026-12-26 — llm:claude-opus-5-6 — the second reading of the wave: two readers, no finding that blocks. Three findings
  about the tools for judgments are corrected: a run with missing replies could write over the judgments of an earlier
  one, a draft could be written again over a reviewed set, and a second reviewer who wanted another wording left no mark.
- 2026-12-26 — llm:claude-opus-5-6 — the second reading, the measuring tools: six faults corrected. The ones that change a
  number: `perf` timed the indexing without the source code and the pictures of the searched index, and remembered words
  could come from two lines of a file without sentences. An engine that measures no longer queues scans when a
  recognizer loads. The amended specs up to this day are accepted, except the last two versions of SPEC-0003 and SPEC-0004.
- 2026-12-26 — llm:claude-opus-5-6 — S1.18: the English part of MLDR is on the computer, and `sdc-desk` is built from it
  (`2a4d7b91…`, D23). The model that may read its public texts was on the computer too, and is measured (D16). Both
  questions leave the maintainer queue. Next: the questions of the set.
- 2026-12-26 — llm:claude-opus-5-6 — S1.6: two kinds of questions that a rule makes had too few for a set (`title_and_detail` 62
  of 200, `other_languages` 113). A long file counted as another answer because it has almost every word somewhere (C45). Now
  200 and 175. The questions of the desk check change with them, so its numbers of the days before cannot be compared.
- 2026-12-26 — llm:claude-opus-5-6 — S1.16, second part: `pool_drafter check-others`. A rule judges the pooled files that are not
  synthetic, a model on this computer checks each pair, and a question that such a file satisfies leaves the set (D24). The
  command sends nothing to another computer, neither the files nor the key. Errors put back on purpose were found by the tests.
- 2026-12-26 — llm:claude-opus-5-6 — S2.1, first part: ADR-0106 and the amendments of seven specs are
  proposed; seven new findings on hidden files (B16 to B22) and four new steps (D25). Next: their review.
- 2026-12-26 — llm:claude-opus-5-6 — S2.1, second part: an independent reader found fourteen faults in the proposed
  records, five of them blocking; all are corrected (D26). Next: the second reading.
- 2026-12-26 — llm:claude-opus-5-6 — S2.1, third part: the second reading found one more blocking fault, four smaller ones, and
  three details; all are corrected (D26). Three new findings (B26 to B28) and one new step (S2.19). Next: the last reading.
- 2026-12-26 — llm:claude-opus-5-6 — S2.9 and the dates of S2.10: the application sends its distance from UTC with each search,
  and a day begins at that midnight. A date filters only with a word; dates that exclude each other stay text. The order
  has version 4, and both golden files keep their lists. The tests were written first. Next: S2.17.
- 2026-12-26 — llm:claude-opus-5-6 — S2.1: ADR-0106 and the amendments of seven specs are accepted after the third reading, with
  four corrections of words (which score a file without text carries, and what is not done yet).
- 2026-12-26 — llm:claude-opus-5-6 — S2.17: each format has one list of its changes, and both versions follow from it. No list has
  changed yet, so an update reads nothing again. Next: S2.15.
- 2026-12-26 — llm:claude-opus-5-6 — S2.15: the reader of RTF. On the real copy, the 12 files without text get 457 to 10,470
  letters, one of the 642 others had lost more than half of its text, and no file gets less. Next: S2.6.
- 2026-12-26 — llm:claude-opus-5-6 — S2.6: every PDF without text has its reason (evidence, section 5). Eleven were refused by
  mistake and are read now; five more fail for the size of their page, and get a step of their own (D27, S2.20). Next: S2.18.
- 2026-12-26 — llm:claude-opus-5-6 — S2.18: the pipeline ranks units (`UnitRef`), and nothing moves: 1,679 searches of the real
  copy without the reranker and 560 with it give the same list in every stage and field. Next: S2.2.
- 2026-12-26 — llm:claude-opus-5-6 — S2.2: a scan is identified by its recognized text, and an older index gets these
  identities in the background, from the stored passages. Pages that are recognized again keep their place, and the first
  passage carries the current context of its document. The order has version 5. Next: the group of steps named above.
- 2026-12-26 — llm:claude-opus-5-6 — the reader of ADR-0107 did not accept it yet: nothing brought the refused pictures back, a
  file that was touched at the update kept its failure, a recognition that failed as a whole was never tried again, and the
  preview kept the old limit. The text is corrected (SPEC-0008 0.27, SPEC-0009 0.11), and the reader accepts it. The failed
  PDFs come back with the version that S2.6 gave to their reader, so S2.6 and S2.20 have to be in the same release.
- 2026-12-26 — llm:claude-opus-5-6 — S2.8: the pipeline asks for the files of a typed filter before it searches, once
  for each search, and each index gets that set, as for a filter of the screen. With 40,000 of 50,000 files in the set,
  it takes 2.9 ms to make, and a word that is in every file takes 26 ms instead of 16; names take 26 ms instead of 35.
  The promised test exists and failed before. A list that was cut before its filter can only come now from an index that
  takes no set, and none that ships is one.
- 2026-12-26 — llm:claude-opus-5-6 — S2.20: a page or a picture above the limit of the recognizer is made smaller, not
  refused, and the preview shows it. A new reading forgets the pages that had failed, and a recognition that failed as a
  whole, so both are tried once more. In the review, a file whose recognizer was only missing would have been marked as
  unfinished; corrected, with a test.
- 2026-12-26 — llm:claude-opus-5-6 — S2.7: a search ranks with the indexes that answer and says which one did not. It
  fails only when none can answer. An exact query without the full text is empty, because nothing could be checked.
  `seeky-bench` refuses a run in which an index did not answer. An upgrade by the reranker could have replaced a list
  that lacks an index with an older one; corrected, with a test. 23 errors put back on purpose were found by the tests.
  Next to the filters of S2.8: when no file passes, no index is asked and none is missing.
- 2026-12-26 — llm:claude-opus-5-6 — S2.19: a rename or a move takes the ended jobs of a file along, and arms only those
  that still waited or that ended because the file had left. Corrected while it was built: a file that was left out was
  read again at its new place and got its record back at that price; the record was lost for good only where the text
  was complete (a scan that waits for recognition). Found beside it and fixed: B31. Two tests that count jobs no longer
  depend on when the system tells the same change, and the unit tests of the engine no longer depend on the free memory
  of the computer.
- 2026-12-26 — llm:claude-opus-5-6 — S2.3 and S2.4: the names come from one table in memory that reads `files` only, and
  a hit is a passage or a file. A file without text goes through the whole pipeline: it has no snippet, is never sent to
  the reranker, and keeps its place while the reranked files are ordered. A name that holds every word of the query,
  folders included, counts like a text (D26). The scores as computed decide the order; the response rounds them
  afterwards (B27). `seeky-bench` stopped at such a hit as at a broken contract; it counts the document now. Order
  version 7; in the golden files one query changes: a PDF without text whose name is the query stands first.
- 2026-12-26 — llm:claude-opus-5-6 — S2.16: a TIFF has the pages of its chain of directories; each is recognized,
  stored, and shown like a page of a scanned PDF. Fax pages in Group 3, pictures with a palette, and gray ones with 2 or
  4 bits are decoded (the last kind was found with the real files, B32). Checked with the 154 real TIFF files, reading
  only: the number of pages is right for all; all 442 pages that were tried are decoded (every page that is not Group 4,
  and each tenth of those); of 376 pages compared with an independent decoder (Pillow with libtiff), 375 have the same
  size and the same sum of all samples, and one CMYK page is close. The mark `unfinished` is written by the recognition
  step, so without a model for the meaning it comes with that model's first pass. SPEC-0014-R117 opened every image on
  page 1; it follows the hit now.
- 2026-12-26 — llm:claude-opus-5-6 — S2.5, with the screens of S2.7 and S2.13: the reasons, the copies, and the notice
  for an index that did not answer, in en and pt. The list of copies stays empty until S2.12 fills it. The manual check
  is in the queue of the maintainer.
- 2026-12-26 — llm:claude-opus-5-6 — S2.10, `in:`: the table of names knows the last component of each registered folder
  and answers whether a chain of folder names exists, and which files lie below it. The analyzer asks through
  `FolderNames`, so it still reads no index. What is typed is its own type, `InlineFilter`. Behind a backend that cannot
  take a set of files the paths of the set decide after the cut. Order 8.
- 2026-12-26 — llm:claude-opus-5-6 — S2.11: the exact set of a search with quotes, `+`, `-`, `AND`, or `OR` takes each
  word and each phrase from the full text and from the table of names, where a phrase has to stand in one name. A file
  without text counts by its names. The property test compares the results with a model of texts and names. A search of
  exclusions only still shows nothing, because no word is left to order by. Order 9.
- 2026-12-26 — llm:claude-opus-5-6 — S2.12 to S2.14: the table of names also knows which files have one identity. After
  the lists are read, the store says for each unit which unit of the shown file stands for it, and the lists are joined
  before they are fused; every later stage sees one document. The answer names the other files, at most 20. Passages are
  compared inside one document only, and the rule for repeated text counts identities. One question for 440 units on
  50,000 files with 10,000 copies takes 12 ms (median) when every group has to be ordered, 7 ms when no name matches.
  `Instant` does not join. Order 10.
- 2026-12-26 — llm:claude-opus-5-6 — The full test run of the branch on Linux found one more unsteady test:
  `perf_queries_file_runs_sdc_without_frozen_qrels` could not open an index that the step before had closed. The lock of
  an index ended only when the last copy of its handle closed, and on Linux a child process that is being started holds
  a copy for a moment (the test program starts `git` beside it). The owner now releases the lock itself; a test holds
  such a copy.
- 2026-12-26 — llm:claude-opus-5-6 — A measurement on an index that the new program was still bringing up to date
  stopped each time (6 of 6): the vector index did not answer a search. The search had read the list of the vector files
  just before a commit deleted the files that it replaced. It reads the list again now; when the list has not changed,
  the file is really gone. The same measurement then ended 3 of 3 times. Before S2.7 such a
  search failed as a whole.
- 2026-12-26 — llm:claude-opus-5-6 — The next full test run passed on Linux and failed on Windows with the same message
  in another test of `seeky-bench`. The machine needed 6.5 s to index 8 documents, and the exit of the application gives
  up after 2 s and keeps the lock on purpose (ADR-0099). The measuring tool opens or deletes the folder next, so it
  waits for the end of the store now (`shutdown_and_wait`, at most five minutes, then an error). The exit of the
  application is as before.
- 2026-12-26 — llm:claude-opus-5-6 — S3.1: ADR-0109 and the amendments of SPEC-0001, 0002, 0006, 0010, 0011, and 0014
  are accepted by the delegated reader after two readings. The first found seven rules that could not be built as
  written (glued names read as codes, the order of the forms of a code, a joined spelling that made two words one,
  single capital letters, function words before joining, paths in names, and how the index says which words it has). The
  second asked for six sentences: punctuation around a word is taken off before a code is looked for, `1°` keeps its
  sign, a path needs a separator, the function words inside quotes count, the first 64 words count, and a path in a name
  scores like a title.
- 2026-12-26 — llm:claude-opus-5-6 — S4.2: a function inside FTS5 counts, for each matching passage, how often it has
  each word of the query. The forms of a word count as one word, and one place counts once. The store computes the score
  from the counts with the formula of `bm25()`. The reference test compares it with SQLite's own `bm25()` and with a
  plain count; ten faults put in by hand are each caught. One release run on a busy computer: 18.5 ms (median) and 51.9
  ms (p95), against 20.3 and 60.0 ms for `bm25()` on the same data. Nothing calls it before S3.8, so SPEC-0006-R73 stays
  open until then. A query has at most 64 words; function words take the numbers that the others leave.
- 2026-12-26 — llm:claude-opus-5-6 — S3.2, S3.3, S3.4, S3.6: a query is read once, into words with their forms: singular
  and plural in Portuguese and English, the pieces and the joined spelling of a glued name, numbers, ordinals, dates,
  single characters. The list of function words is in `seeky-core` now. No search uses the words yet: the class, the
  terms, and the rules of 32 queries were written down in a test before the change and are the same after it. The
  plurals equal the prototype of `evidence.md` section 8 on 19,023 words. While reviewing: a date joined to a word
  (`ata_2024-03-15`) counted as a code, so a file would have needed it exactly; its digits do not count now
  (SPEC-0010-R83). `vil` and `veis`,
  or `sol` and `sois`, do not count as one word, as in the prototype.
- 2026-12-26 — llm:claude-opus-5-6 — S3.11, and the parts of S3.5 and S3.7 about the type of a query: a code has at
  least three digits that are no year and no date, so `aula10`, `covid-19`, and `e/ou` are ordinary words. Only the name
  of a file with its extension, a path to one, and snake case ask for names; `java`, `pdf`, `ext:pdf`, and `GitHub` do
  not. Four different words make a question; function words and repeated words do not count. This is order 11. How the
  forms of a code are searched comes with S3.8.
- 2026-12-26 — llm:claude-opus-5-6 — S3.10, and the part of S3.8 that says who is typing: an update carries the words to
  mark, and the PDF, HTML, Markdown, and Office previews mark them as whole words, in singular and plural, with one
  matcher in Rust and one in TypeScript that pass the same file of examples. Words in a row are not marked across the
  border of a tag; that stays so. The start of a word is marked for the word being typed; when the full text searches by
  concept (S3.8), it says for which words the start counted.
- 2026-12-26 — llm:claude-opus-5-6 — S3.8, first half: the full text searches the words of a query with their forms, as
  whole words, and says for which ones it searched the start. The scorer inside FTS5 is the only one left; the second
  BM25 in Rust and the builders of FTS5 expressions are gone. Order 12. Reading, scoring, and choosing the best 200 of
  50,000 synthetic passages took 20 ms at the median and 54 ms at the 95th percentile, against 24 ms and 59 ms for
  `bm25()` in the same run on a busy computer; the gate S1 is measured at the end of the wave.
- 2026-12-26 — llm:claude-opus-5-6 — S3.9, and the part of S3.5 about snippet and highlight: one matcher finds the words
  of a query for the marks, the snippet, the coverage of a document, and the choice of further passages, as the full
  text searched them. The lists and splitters of each of them are gone, with the field for the folded terms. A test over
  sixteen files and twelve searches checks that the full text, the snippet, and the preview find the same forms. A code
  now counts in the coverage. Order 13. Fifty snippets of 1,800 characters took 2.8 ms at the median, 4.8 ms before, on
  a busy computer (release build, seven paired runs).
- 2026-12-26 — llm:claude-opus-5-6 — S3.5, S3.7, and S3.8 are done: the names are searched with the words that the
  analyzer read, with their forms, and no longer with a second reading of the text. The table of names lists the places
  of its words by their first two bytes. With 100,000 names the median of a search is 4.3 ms for `relatorio anual` (8.1
  before the step), 7.6 for ten words (8.2), 2.8 for a word being typed (5.9), 11.1 for a path (9.1), 2.8 for `nota
  fiscal` (2.1), and 1.5 for words that no name has (1.1): the shortest searches and paths cost up to 2 ms more. The
  table takes 116 ms to build (80) and 15.4 MB (13.7). The step also repairs a fault of the step before it, which was
  never released: the analyzer writes `ß`, `ø`, `đ`, and `ł` out and the full text keeps them, so a text with such a
  word was not found; now the word as typed is searched too, and a test asks every letter of Unicode. The searches with
  quotation marks, AND, OR, and NOT have the same fault since before this plan (finding B37); their repair is a commit
  of its own.
- 2026-12-26 — llm:claude-opus-5-6 — The unsteady `readers` tests are steady: an idle release could take a text
  recognition engine that was just installed. The idle time now starts before the engine is visible, and the release
  asks and drops under one lock. B37 is not severe (0.7.9 has it too) and moves to the list of S10.1, with B39 and C56.
- 2026-12-26 — llm:claude-opus-5-6 — Gate Q2 of the wave failed at first: the exact questions of the old sets lost 5.1
  points nDCG@10, all of it from queries such as `<title> em pdf` (C57). The rule that makes them *navigational* had
  been removed (ADR-0109, 9); it stays until the weights by type go away in Wave 4. Order 15.
- 2026-12-26 — llm:claude-opus-5-6 — The records of Wave 5 are written and accepted (S5.1, ADR-0111). A reader who did
  not write them found three contradictions between the texts of Waves 4 and 5 and 15 smaller points; all but the two
  that belong to later commits are corrected. Wave 5 goes before Wave 4 (D33).
- 2026-12-26 — llm:claude-opus-5-6 — S5.2 is done: a row of the list is a document, not a passage.
- 2026-12-26 — llm:claude-opus-5-6 — S5.7 to S5.13 are done. One reading of the filter form serves the chips, the
  search, and the question whether a list is old. Enter keeps a finished list only once: a list that every Enter kept
  would never show a file that was indexed in the meantime (R145).
- 2026-12-26 — llm:claude-opus-5-6 — S5.3 and S5.4 are done. Reasons to scroll or to ask again are values, not new
  objects. The engine and the screen find the passage by the same rules and pass one file of examples, in
  `tests/fixtures/`. The sanitizer of web pages now ends the head at `<body>`, and no `<` of a style sheet can start a
  tag.
- 2026-12-26 — llm:claude-opus-5-6 — S5.14 is done: one table of 253 names for the index and the preview. The recipes of
  HTML, EPUB, and mail have version 2.
- 2026-12-26 — llm:claude-opus-5-6 — S5.6 is done: the first two lists make their snippets with the scorer that needs no
  model, and a later list takes them over. In a microbenchmark on the busy computer the snippets of 20 rows take 1.5 ms
  (median). S5.5 comes with Wave 4 (D33).
- 2026-12-26 — llm:claude-opus-5-6 — third reading of Wave 1, by the same two readers: the last amendments of SPEC-0003 and
  SPEC-0004, and the code of the last five commits. One rule was too soft (D28), the order of the work around the pool was
  not whole, `trim` could leave too small a set, and a stored judgment did not say which text its question had (C49 to C52).
  The new test for the last one failed before. The readers accept SPEC-0003 0.18 to 0.20 and SPEC-0004 0.22 to 0.26.
  Next: the reviews of the questions.
- 2026-12-26 — llm:claude-opus-5-6 — the remote endpoint checks the rest of the public files (ADR-0114, D29, SPEC-0004
  v0.27, `check-others   --all-sources`): 3,503 pairs in the time in which the maintainer could use the computer again.
  Every kind has 52 or more   usable questions in each split. Next: apply the checks and the reviews, `trim`,
  `freeze-split`, the pool.
- 2026-12-26 — llm:claude-opus-5-6 — ADR-0114 and SPEC-0004 v0.27 accepted by the delegated reader after corrections:
  what the tools do without the flag was   said wrongly, and five texts of `pool_drafter` still had the old rule. S1.6:
  the checks and the reviews are applied, the   set has 52 questions of each kind in each split (1,976, and 104 without
  an answer), its splits are frozen, and the pool   is being graded.
- 2026-12-26 — llm:claude-opus-5-6 — S1.6, S1.16: the questions of `sdc-desk-v1`, the first grades of their pool, and
  every answer of the models are in the private repository `seeky-bench-data` (D31), so that this work is never paid for
  twice. A fresh copy of it has the same 24 files. The maintainer chose `qwen4-35b-a3b` in place of Gemini for the
  second check of the pool.
- 2026-12-26 — llm:claude-opus-5-6 — S1.9, second part: the reference report. The application finds the right file in
  the first ten for 72.5 % of the questions on `sdc-desk` and 63.3 % on a copy of a real index, and first for 46.7 and
  40.8 %. A full title is found as often as in `evidence.md`; questions with a detail are found two to four times more
  often than there, so later waves are compared with this report. The lists of the application before and after the wave
  are equal (1,679 searches without the reranker, 560 with it). The checker of the pool gets a note about its task
  (D32).
- 2026-12-26 — llm:claude-opus-5-6 — S1.6, S1.9, S1.16: `sdc-desk-v1` is published in the private repository: 1,976
  questions and 104 without an answer, 13,509 graded pairs of a question and a file. `qwen4-35b-a3b` checked 306
  questions of the pool and changed 235 grades, 218 of them from 1 to 0; `mistral-5-0-flash` read the 93 questions with
  a changed grade and accepted 88; the last 9 files were read by the owner of this plan, who agrees with the third
  model. The application of before the plan has a mean nDCG@10 of 55.8 on `dev`. The reference report has the numbers by
  kind.
- 2026-12-26 — llm:claude-opus-5-6 — Waves 2 and 3 are measured for quality
  ([report](../../benchmarks/results/2026-12-26-search-waves-2-3/report.md)). On `sdc-desk-v1` the mean nDCG@10 is 55.8,
  63.4, and 65.7 (Wave 1, 2, 3); on the copy of a real index the right file is first for 40.8, 47.0, and 48.7 % of the
  questions. Wave 2 misses Q2 for typed filters (A35) and for questions in another language (A36). The first version of
  Wave 3 missed it for exact questions; the final one holds it. The times are not measured yet.
- 2026-12-26 — llm:claude-opus-5-6 — The records of Wave 4 are written and accepted (S4.1, ADR-0110), with the grid of
  S4.8 (27,648 settings) written down before it runs. The same reader as for Wave 5; the corrections: the number of
  codes stands before the score, one rule for what a word is, and what a word weighs that a limit left out.
- 2026-12-26 — llm:claude-opus-5-6 — S4.4: the one pass of the full text also gives, for every word, how often the whole
  file and each candidate have it. The score reads no text again.
- 2026-12-26 — llm:claude-opus-5-6 — S4.5: the score is one pure function (`score.rs`) with its properties as tests; the
  model manifest may name the usual range of the cosine. Nothing uses it yet.
- 2026-12-26 — llm:claude-opus-5-6 — S4.3: the table of names says for every candidate which words of the query its name
  and its folders have, and how many words the name has.
- 2026-12-26 — llm:claude-opus-5-6 — The gate O2 with large pictures: the tool counts the decoding now (C60). Before:
  802 MB for an A4 page, 904 to 956 MB for RGB pictures of 16.7 and 40 million pixels, and above the limit for
  transparency (1,067) and progressive JPEG (1,021 and 1,140). After: at most 986 MB; progressive JPEG and 16-bit
  pictures that need more than 200 MB are refused (ADR-0113).
- 2026-12-26 — llm:claude-opus-5-6 — S4.6, S4.7, S4.9: with `score.enabled` one score orders every list, also the quick
  one; the files with   more codes of the query come first; equal scores follow date, path, and place, never a number of
  the database. The   switch is off, and without it the golden files are the same. On 50,000 synthetic passages (busy
  computer, from the   lists to the ordered documents, p50/p95): two words 12.7/15.4 ms without and 11.1/16.8 ms with
  the switch, twelve   words 12.1/13.4 and 20.6/35.9 ms.
- 2026-12-26 — llm:claude-opus-5-6 — S4.10: with `score.enabled` the reranker adds `rerank.weight` times its probability
  to the score of the   documents that it read, and nothing else moves. The usual difference of the cosines goes from
  the manifest of the   model to the score. The test `every_ranking_knob_is_threaded_from_config` compared stage times
  and so could not   fail; it compares results now, and every knob that it probes acts.
- 2026-12-26 — llm:claude-opus-5-6 — S5.5: each result says which words of the search its file has in its name, folder,
  or text, or that   meaning found it. It is a projection of the counts of the score, so it appears with
  `score.enabled`. A result that   only its name found shows a passage with a word of the search. The percentage of
  relevance left the screen.
- 2026-12-26 — llm:claude-opus-5-6 — The times of Waves 1 to 3 are measured. S1, S2, S3, R1, R3, R5, and O2 hold. S5
  misses: a search while Seeky indexes   takes 3.1 to 3.5 times as long as an idle one (limit 1.5). Wave 6 works on it.
  D34 and finding A37 are new.
- 2026-12-26 — llm:claude-opus-5-6 — A search with the new score held a read of the store open while it waited for its
  reader or for the model (SPEC-0002-R31). What it keeps is memory only now. The switch is still off, so no installed
  version had this.
- 2026-12-26 — llm:claude-opus-5-6 — Two tests of the engine that failed once under load. One showed a defect of the
  program: a scan removed files that were indexed while it ran (B40), corrected with a test. The waits of the tests have
  one helper with a limit of 120 s.
- 2026-12-26 — llm:claude-opus-5-6 — S4.8, the fit. No setting of the written grid kept every guard: *conceptual*
  questions lost 2.8 points at best. The cause was a rule and not a value: a word that no file has counted as found
  (A38). With ADR-0115 and the same grid, 3,088 settings pass and 2,291 lie within 1 point of the best. The chosen one
  takes the mean of the kinds from 65.7 to 87.4 points on `dev`.
- 2026-12-26 — llm:claude-opus-5-6 — S4.8 and S4.11. The new score is the only order, with the values of the fit and a
  weight of 0.35 for the reranker. The path of before is gone from the application: 10,000 lines, five ways to join
  lists, three weights by class, three document signals. `PIPELINE_VERSION` is 16.
- 2026-12-26 — llm:claude-opus-5-6 — The records of Wave 6 are written and accepted (S6.1, ADR-0112). Their reader found
  thirteen points; the largest: a passage that only one list cut keeps its cosine, and a word of a search for common
  words only never counts as missing from a file.
- 2026-12-26 — llm:claude-opus-5-6 — S6.3 and S6.6. With 100,000 names, the first search after a commit takes 6.9 ms
  instead of 143 (p50, one changed file; 16.5 ms with 1,000). With 31 segments, opening the vectors again takes 1.0 ms
  instead of 15.6. Equal vectors read once are refused (D7): with 9.5, 12.7, and 18.8 % of them skipped, the scan takes
  28.2, 23.5, and 19.3 ms instead of 28.2, 24.5, and 23.0, and the map costs 83 to 265 ms when the index opens.
- 2026-12-26 — llm:claude-opus-5-6 — S6.2 and S6.4. The embedding of the query starts together with the search of names
  and text, on a thread of its own, and the quick list does not wait for it. A replaced search stops inside SQLite (p50
  27 µs, p95 50 µs after the cancel) and inside the scan of the vectors, and does not count as busy. The gates S1, S2,
  and S4 are measured in S6.10.
- 2026-12-26 — llm:claude-opus-5-6 — S6.5 and S6.7 and S6.8. Version 17 of the order, `RankingConfig` version 4. The cut
  of a list of 400 passages takes 0.26 ms. On 100,000 made-up passages a search for one common word takes 7.2 ms instead
  of 25.9, and with a filter 13.8 instead of 26.0. No result of the golden lists moved. Q2 and Q3 are measured in S6.10.
- 2026-12-26 — llm:claude-opus-5-6 — S7.2 and the code of S7.1. The blocking search gives its read back before the model
  reads. The time limit counts from the submission (finding E12). `perf` says how many searches had no reranker. The
  knob `rerank.with_name` is off. The measurements of S7.1 come next.
- 2026-12-26 — llm:claude-opus-5-6 — S6.9 (finding D10). A search keeps each passage once and its lists share it. The
  time by stage, on `sdc-s` with a busy computer, p50: list by meaning 7.2 ms, files of the quick list 4.9, reading
  passages 3.8, meaning of the query 2.3, snippets 1.6 (before: 2.0), the rest below 1.6 each. The whole search did not
  get faster by more than the noise. Only the scan of the vectors takes more than a fifth of the time outside the full
  text, and it has no small remedy, so no step is added.
- 2026-12-26 — llm:claude-opus-5-6 — S9.1 (D37): the share of meaning is what makes the whole search worse than meaning
  alone. The three candidates of S9.2 are written down; none was tried yet.
- 2026-12-26 — llm:claude-opus-5-6 — The three candidates of D37 change nothing on half A, because its cause was wrong.
  D38 has the true one and the second and last three.
- 2026-12-26 — llm:claude-opus-5-6 — Wave 9 is closed (D39): no candidate helps on the desk set, and the only one that
  holds Q2 costs conceptual questions. Half B was not read.
- 2026-12-26 — llm:claude-opus-5-6 — S8.1, S8.3, S8.5 (D40): today's window stays, minified code needs no rule, and
  diversity by MMR and the length corrections leave the code (about 4,400 lines less). The limit of shown passages and
  two stages leave with them, because they never ran in the application. No result changes. Next: S8.4.
- 2026-12-26 — llm:claude-opus-5-6 — S8.4 and S8.6 (ADR-0116). Data files get no vectors, and an older index loses them
  in the background. On a copy of a real index 308,243 of 597,600 vectors left in 45 seconds, in 155 steps of 0.3 s
  (median) and 1.1 s at most, and the vector file went from 272 to 139 MB. The database keeps its size until the rule of
  ADR-0065 drops the stored copies. No result of the golden lists moved. A renamed data file that is now text gets its
  vectors. Next: the report.
- 2026-12-26 — llm:claude-opus-5-6 — S10.1, first part: strict queries and quotes find a word with a letter that the
  full text keeps, in either spelling (B37; version 19 of the order); the list knows a row by its document alone (C61);
  a passage with the grade 0 leaves the evidence of its file (C58); SPEC-0010 §4.2 shows the values of the reranker that
  ship (C62).
- 2026-12-26 — llm:claude-opus-5-6 — The closed half: the old order (`wave-3-order`) was read once; the new one was
  refused before its first query, because the tool could never finish a confirmation of two systems (C63). Corrected
  with tests that failed first. The ledger of the first reading is now committed, as SPEC-0003 §4.11 asks; before, my
  script had hidden it from Git. The declaration was corrected once before the first reading (it had the hashes of
  `dev`). The results of the first reading were not looked at.
- 2026-12-26 — llm:claude-opus-5-6 — S4.12. [Report](../../benchmarks/results/2026-12-26-search-wave-4/report.md). The
  closed half of `sdc-desk-v1`: nDCG@10 59.0 to 81.6 (+22.6 [+20.3, +24.8]), the right file first 46.0 to 79.3 %; no
  kind of question loses beyond Q2. S5 is missed by more than before (Wave 6). The judging of the blind pairs is now a
  step of its own, S4.13, because only the maintainer can do it. The time of a search on the desk copy comes with S6.10,
  for this wave too.
- 2026-12-26 — llm:claude-opus-5-6 — An independent reader read Wave 4 and found three things. A search without a letter
  or digit failed (C66). The closed half could still be read by a second confirmation while the first was not complete
  (C64). Three sentences of the report did not follow from its tables. All are corrected; the defects with tests that
  failed first.
- 2026-12-26 — llm:claude-opus-5-6 — S10.1, second part: a rebuild keeps a file made meanwhile (B41), `index
  --with-images` says when it read no pictures (B39), TIFF pages have the limits of other pictures (C59), and three
  unsteady tests are steady (C56): the causes were shown with delays of 0 to 150 ms, and 30 rounds passed. C55 stays as
  it is (D41).
- 2026-12-26 — llm:claude-opus-5-6 — S10.1, third part: the reader of the second part found that a rebuild took a folder
  that cannot be read for an empty one (B42). It now has the rule of the scan, and so has a change that is reported
  below a root that is gone. Four errors were put back, and each fails a test.
- 2026-12-26 — llm:claude-opus-5-6 — The final runs of all sets found the price of Wave 8: tables asked for in other
  words (D42).
- 2026-12-27 — llm:claude-opus-5-6 — S10.1: an independent reader found that a reported removal or rename below a root
  that is gone still removed its file. The extended test `a_change_below_a_root_that_is_not_there_removes_nothing` fails
  without the correction and passes with it. A scan also took a file for missing when only its entry could not be read;
  that is corrected too, by reading the code, without a test of its own.
- 2026-12-27 — llm:claude-opus-5-6 — The [report of Wave 8](../../benchmarks/results/2026-12-26-search-wave-8/report.md)
  with every comparison and its interval. Smaller passages lose more than 5 points. Data files without vectors: +0.7
  points on `sdc-desk-v1` and half of the vectors on the copy of the real index; three of four questions that ask for a
  table in other words lose it. Next: Wave 10.
- 2026-12-27 — llm:claude-opus-5-6 — S6.10: the [report of Wave
  6](../../benchmarks/results/2026-12-26-search-wave-6/report.md). No set changes beyond its interval. While Seeky
  indexes, p95 of the hybrid stage is 92 ms and was 169, and S5 is still missed (5.6, limit 1.5). On the copy of the
  real index p95 is 98 ms, below both earlier values, and the maximum is 405 ms, above that of the history. An index of
  4.6 million passages does not hold S2 (D43).
- 2026-12-27 — llm:claude-opus-5-6 — S7.1 and S7.3: the [report of Wave
  7](../../benchmarks/results/2026-12-26-search-wave-7/report.md) and ADR-0119, accepted after an independent reading.
  The reranker adds 0.7 points [0.2, 1.3]; gate Q6 asks for 3. The reader found that the times came from a busy computer
  and with an option that the application does not use, so they were read again: median 454 to 777 ms and p95 624 to
  1,141 ms in four rounds, limit 500 ms. It stays off by default.
- 2026-12-27 — llm:claude-opus-5-6 — S10.1 is done: the table of decisions names what each expired one became, the queue
  loses three items and one is shorter, three finished plans point here, SPEC-0010 v0.24 has the default of ADR-0119,
  and the changelog of 0.7.1 to 0.7.4 is in the archive.
- 2026-12-27 — llm:claude-opus-5-6 — S10.2: the [final
  report](../../benchmarks/results/2026-12-27-search-plan-end/report.md). On `sdc-desk-v1` nDCG@10 goes from 55.8 to
  88.1, on the copy of the real index the right file is first in 92.1 % of the questions and was in 40.8 %. S5 is
  missed. Each of the 210 findings is done or refused, but C10 (S4.13) and F2 (S8.2). The whole suite of AGENTS §5
  without hardware: 3,403 tests pass, none fails.
- 2026-12-27 — llm:claude-opus-5-6 — `main` is joined with all waves on `plan/2026-12-25-search-ranking-land` (D44).
- 2026-12-27 — llm:claude-opus-5-6 — The whole suite of AGENTS §5 without hardware on the joined tree: 3,549 tests pass,
  none fails.
- 2026-12-27 — llm:claude-opus-5-6 — An independent reader of the join (llm:claude-sonnet-5-6) accepted it: no test and
  no requirement of either side is lost. It found that a repair of an older index could ask in a circle during a page
  check; repaired, with a test that fails without it.
- 2026-12-27 — llm:claude-opus-5-6 — The CI on Linux failed once
  (`a_failed_page_is_tried_again_although_the_file_was_touched`): a good result of a page was refused when the index
  reached the read version of the file during the pass, and the page was recognized twice. Repaired in the store,
  SPEC-0009 v0.16; 630 runs without a failure.
- 2026-12-27 — llm:claude-opus-5-6 — S4.13: the maintainer judged the 30 pairs: 16 for the new list, 12 for the old one,
  2 equal. The rule holds; the evidence is weak (D45). S8.2: refused by the maintainer (D46). The maintainer allowed the
  label `smoke-rebaseline`. Every step is done or closed, so the plan is done.
