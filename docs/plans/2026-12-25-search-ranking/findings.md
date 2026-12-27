# Every finding and where it goes

This table exists so that nothing found is forgotten. Each line ends in a step of
[`plan.md`](plan.md), or in **No** with the reason. A step may not be dropped without
changing its line here. The numbers behind the lines are in [`evidence.md`](evidence.md).

Where a line comes from: **U** a report of the maintainer, **M** a measurement, **E** the
audit of the engine, **S** the audit of the screen, **P** pull request 233, **R** the
independent review of this plan, **W** the work of Wave 1 and its independent review.

## A. The order of the results

| # | Finding | From | Step |
|---|---|---|---|
| A1 | The right document is among the candidates and ends low: lists are joined by position, with weights by type of query | U M | S4.5, S4.6 |
| A2 | The type of query changes with trifles: function words and repeated words count toward the limit of four words | U M E | S3.5, S4.6 |
| A3 | A word equal to a known extension (`java`, `json`, `c`), a typed `ext:`, or a word with inner capitals (`GitHub`, `LaTeX`) turns the query into a search for names | E S | S3.7, S4.6 |
| A4 | The weights make a name win everything (×4) or vanish (×0.1) | E | S4.3, S4.6 |
| A5 | With 4 or more words, 122 results by meaning alone stay above the best result by text; files without vectors yet almost vanish | E S | S4.5, S4.6 |
| A6 | A result that repeats one word beats one that has more of the words | U M | S4.5 |
| A7 | Source code appears for words that it does not have (`classe` is read as `class`) | U M | S4.5, S8.3 |
| A8 | Singular and plural are different words, in text and in names | U M | S3.3, S3.8, S4.3 |
| A9 | Name and content of the same document rarely add up, because the lists are joined per passage | E | S4.3, S4.5 |
| A10 | Words spread over a long document count only when they are in one passage | M | S4.4 |
| A11 | A folder typed in the query does not help | M | S4.3 |
| A12 | One weak word of a name takes a place with full credit; function words match names and folders | E S | S3.5, S4.3 |
| A13 | Glued names (`NotaFiscal123`) match only the first word. The text index holds `getUserName` as one word, so the whole word has to stay as well | E M R | S3.6 |
| A14 | `covid-19` and `covid19`, `1º`, `1°` and `1o` are different; `vitamina c`, `C#` and `aula 5` lose the last character in the text | E S | S3.6 |
| A15 | Every word is searched as the start of a word, not only the one being typed | E S M | S3.8 |
| A16 | The quick list has another order (names first), shows the copies, and is replaced a moment later | E S | S4.9 |
| A17 | Equal scores are decided by a hash of the path, after rounding | E | S4.7 |
| A18 | A scale tied to one embedding model would break P8 | M R | S4.5: meaning is scaled inside the query; the one value of the model lives in its manifest |
| A19 | Codes lose when they are ordinary words. Today only the full text asks for them; names and meaning do not | M R | S4.6: files with the code come first, the others stay below |
| A20 | Three decisions (ADR-0054, 0083, 0086) adjusted the same table of weights one after another, and a fourth tried (0085), instead of asking whether the table is right | U R | S4.1, S4.11 |
| A21 | Document signals are computed and not used without the reranker | E | S4.11 |
| A22 | Questions in one language for documents in the other are weak | M | S4.8, S9.1, S9.2, S9.3 |
| A23 | Typing errors find nothing | M | **No**: 1 of 205 words of the history |
| A24 | Full lemmatization (verbs, word families) | U M | **No**: a tie, and it needs a large dictionary with a license to verify |
| A25 | Ordinary words with a digit or a slash (`aula10`, `e/ou`, `covid-19`) are treated as codes, and a file must have them exactly | E S M | S3.11 |
| A26 | A query that matches nothing still fills the screen with unrelated files: meaning has no minimum | E R | S4.8 (reported), S5.5 (the list says so first). It is not cut: a question in other words, or in another language, also shares no word with its document |
| A27 | The limits for common words (50 % in ADR-0070, 1 and 10 % in ADR-0104) were measured with the old order | M R | S3.5 (they stay until then), S4.8 (compared) |
| A28 | Only Portuguese and English get word forms; in other languages the plural is found today because every word is searched as the start of a word | M R | S3.8: a word without another form in the index keeps that search, in any language; guard `miracl-es` |
| A29 | The first form of the new score lost 6.7 points on questions that tell an idea in other words: with few matching words it trusted meaning alone | M | S4.5 (meaning never decides alone), S4.8 (guard) |
| A30 | A list cut short by a filter would stretch small differences of meaning into large ones | M | S4.5 |
| A31 | The second form of the new score still let repetition win: one word 13 times was worth more than both words once | R M | S4.5 (faster saturation), with a property test |
| A32 | The score had no rule for a file without a vector, a query without any match, or a missing list; a wrong rule costs up to 9.5 points | R M | S4.5 |
| A33 | A stray word in a long document must not count as "this file has the word" | M | S4.4, S4.5 (divided by the length of the document) |
| A34 | A bonus for coverage, a penalty for code, less weight for names | M | **No**: patches for symptoms; S4.5 replaces them |
| A35 | A typed filter such as `ext:pdf` acts before the lists are cut since step S2.10, so more files compete. In 200 public searches of two words the right file is first in 105 (139 before) and found in 198 (192 before). Of 368 rows above the right file, 367 show at most one of the two words: the positions of the lists win against the words | M | S4.6, checked in S4.8 by the kind `typed_filter` |
| A36 | Questions in another language than the file lost 2.2 points of nDCG@10 with Wave 2 on `sdc-desk-v1` (the limit is 2.0); Wave 3 does not change it. In 7 of 52 questions the right file goes down one or two places behind a file that was already close | M | S4.6, checked in S4.8 by the kind `two_languages` |
| A37 | Data files (`json`, `xml`, `log`, `csv`, and others) hold 308,243 of the 597,600 vectors of the private index, 52 %. Without the test files of this project it is 48 %. 128 files with more than 100 passages hold 41 % of all vectors. Minified code holds 0.14 % | E | S8.4; S8.3 for the minified code |
| A38 | A query with a word that no file has, such as `ratear gastos conforme ganho`, counted as one whose words were all found, so meaning got the smallest share: the right file, first by meaning, came 47th. Without a change of this rule none of the 27,648 settings of the fit kept the guard of *conceptual* questions | M | S4.8 (ADR-0115) |

## B. Files that no search shows

| # | Finding | From | Step |
|---|---|---|---|
| B1 | Files with recognized text hide each other: at most one per list | M | S2.2 |
| B2 | The identity of a scan would be lost again when only its date changes | E | S2.2 |
| B3 | Files without text are never found, not even by their exact name | M E S | S2.3, S2.4, S2.5 |
| B4 | Recognizing page 1 again can remove the name of the file from the search | E | S2.3 |
| B5 | 148 PDFs larger than 1 KB have no text, and nothing says why | M | S2.6 |
| B6 | If the vector or the full-text index is not available, every search fails | E | S2.7 |
| B7 | Filters that are typed (`ext:`, `in:`, dates, "ontem") act after the cut to 440 candidates | E S | S2.8 |
| B8 | The day of a filter is the day in UTC: after 21:00 in Brazil "hoje" is wrong | E S | S2.9 |
| B9 | `in:` never works with two or more folders, and minds case and accents with one | E S | S2.10 |
| B10 | A date typed as part of a name (`2024-03-15 ata`) becomes a filter and hides the file. A sentence that ends in a date finds nothing at all (5 of 1,679 searches made for a copy of the real index). The screen waits for `after:` and `before:`, which do not exist yet, and for `size:`, which does not exist | S R | S2.10 |
| B11 | Quotes, minus, and AND/OR do not read the name; `-word` even favors names with the word | E | S2.11 |
| B12 | The copy shown is the first one indexed, not the newest | E M | S2.12 |
| B13 | Different documents with one equal page: one of them disappears | E S | S2.12 |
| B14 | Nothing says that a result has copies | S | S2.13 |
| B15 | A document kept in eight folders loses half of its score, as if it were a standard text | E S | S2.14 |
| B16 | The reader of RTF loses all text after a marked group, such as the name of the program that wrote the file, or after a picture inside one. 12 of 654 RTF files of the real copy have no text; others may have lost their end | E M | S2.15 |
| B17 | 26 TIFF scans in fax compression (Group 3) and 3 with a palette cannot be opened, and are recorded as damaged | E M | S2.16 |
| B18 | Only the first page of a TIFF is recognized: 1,242 pages of 89 files are in no index, and nothing says so | E M | S2.16 |
| B19 | The identity of a document that is indexed in parts is the one of its last part | E | S2.2 |
| B20 | To repair the reading of a few refused files, Seeky would have to read every file of that format again | E | S2.17 |
| B21 | A picture or PDF that has no text, or whose text was not recognized, gives no reason in the search | S | S2.4, S2.5 |
| B23 | A file whose name has every word of a question stands behind all 200 candidates of the meaning when its text does not say them too: a name counts 0.1 there, the meaning 3.0 | E | S2.4 for files without text; S4.6 for all |
| B24 | More faults of the RTF reader: an optional hyphen loses the letter after it, a hyphen that must not break is lost and joins two words, a line break after a backslash is no paragraph, and headers and styles split the text around them. Binary data (`\bin`) is still read as text. None of the 654 RTF files of the real copy has one of these | E M | S2.15, because RTF is read again anyway; `\bin`: refused, no file has it |
| B25 | The reader of docx loses the hyphen that must not break (`w:noBreakHyphen`) and joins two words. None of the 1,121 DOCX files of the real copy has one | E M | S8.6: by itself it is not worth reading every DOCX of everybody again |
| B26 | A file that is renamed or moved loses the record of its reading: why it has no text, and that a scan still waits for recognition. When recognition is switched on later, such a scan is not recognized | E | S2.19 |
| B27 | Results whose scores differ by less than 0.001 are ordered by a hash of their ID: the response rounds the scores and sorts once more | E | S2.4; S4.7 for scores that are really equal |
| B28 | When a recognized page brings a new date to a scan, the text index gets it, and the vector of the first passage keeps the old context | E | S2.2 |
| B29 | A scanned page of A3, or a scan that was stored at 72 dots per inch, is never recognized: drawn at 300 dots per inch it is above the limit of pixels, and Seeky refuses it instead of drawing it smaller. This is the reason of all five PDFs whose recognition failed. Pictures have the same limit: 14 of 11,388 are refused | S | S2.20 |
| B30 | A page whose recognition failed once is never tried again, also not after an update that can read it | E | S2.20 |
| B31 | When the system tells the rename of a folder twice, the second message deletes the rows that the first one moved, and all files of the folder are read again | E | S2.19 |
| B32 | A gray TIFF with 4 bits for each pixel is refused as unsupported: 26 pages in 6 files of the real base | E | S2.16 |
| B33 | The lock of an index lasts as long as the last copy of its file handle. On Linux and macOS a child process that is being started holds a copy for a moment, so an index that was just closed can be refused as busy | E | S2.7 |
| B34 | While Seeky indexes, a search can fail (since S2.7: lose its part by meaning): it reads the list of the vector files, a commit replaces them and deletes the old ones, and the search misses a file. In a measurement that searched while files were read again, 6 of 6 runs met it | E | S2.7 |
| B35 | `seeky-bench` closes an index as the application does at its exit: after 2 seconds it leaves the store behind and keeps the lock. On a slow disk the next command in the same process is refused, and the private copy of `desk-check` cannot be deleted | E | S1.7 |
| B36 | After every commit the first search opens all vector files again (31 segments of three files, about 60 ms in one log), although the files of a segment never change | E | S6.6 |
| B37 | A search with quotation marks, AND, OR, or NOT does not find a text that writes the asked word with `ß`, `ø`, `đ`, or `ł`: the analyzer writes these letters out, and the full text keeps them. Version 0.7.9 has it too | E | S10.1: repaired |
| B38 | The reader of web pages knows six names of characters. A page that writes `Renova&ccedil;&atilde;o` goes into the index like that, so the word is never found. In the maintainer's index 18 of 1,898 such files have letters by name and about 95 have signs. The preview has another short list and shows `&mdash;` as text | M | S5.14 |
| B39 | When a text recognition engine was released and cannot be loaded again, the pictures of an index run stay unread and `seeky-bench index --with-images` still ends well. From reading the code, not tried | E | S10.1: repaired |
| B22 | A page that is recognized again goes to the end of the file: the preview shows it after the last page, and the file has no first passage (the cause of B4). No file of the real copy has it yet | E | S2.2 |
| B40 | A scan of a folder took out of the index a file that was indexed while the scan ran, for example a picture right after text recognition was switched on: the scan had not seen it and read the list of the index later. The next scan brought it back. Seen as a test that failed once in a full run | M | Wave 2 (`reconcile.rs`: only files from before the scan can be missing) |
| B42 | The rebuild of a folder ignored every place that it could not read, so a disk that is not connected, or a subfolder without permission, lost its files from the index. A reported change below a root that is gone did the same with its file. The scan had the right rule already | P | S10.1: repaired |
| B41 | The rebuild of a folder (`scheduler.rs`, `walk_root`) also compares the index with an older list of files, so a file made while it runs could be taken out. Read in the code, not reproduced | P | S10.1: real, shown by a test, and repaired |

## C. How we measure

| # | Finding | From | Step |
|---|---|---|---|
| C1 | Without a `ranking` section the evaluator measures the frozen pipeline; written down on 2026-12-07 and not fixed | M | S1.13 |
| C2 | The quality gate of the CI and eight more configurations measure the frozen pipeline | M | S1.3 |
| C3 | The frozen pipeline is not frozen: it runs the shared code of the application with old weights, so each change of the application changes it as well | R | S1.2 |
| C4 | An index used for a test can carry a list of common words computed by another version (it happened on 2026-12-25) | M | S1.12, S3.4 |
| C5 | Decisions rest on measurements of a pipeline and a corpus that no longer exist | U M | S1.1, S1.4 |
| C6 | Gate Q2 is decided by groups of 13 to 37 questions | M | S1.1, S1.6, S1.14 |
| C7 | `sdc-v1`, `sdc-v2` and `sdc-v3` ask the same questions; counted three times, their intervals are too narrow | R M | S1.1, S1.14 |
| C8 | The test sets do not look like a real desk | U M | S1.5, S1.6, S1.15, S1.16 |
| C9 | There is no safe way to measure on the maintainer's own index | U | S1.7 |
| C10 | Searches made from the documents favor text; a person must judge | M | S1.8, S4.13: done, 16 to 12 for the new list, weak evidence (D45) |
| C11 | The history does not know which result was opened | M R | **No** for now: ADR-0045 forbids it, to protect the user. S1.7 and S1.8 give the evidence without it (open question 1) |
| C12 | 84 tests that specs promise do not exist; two of the defects above are in that list | M | S1.10 for the eight of search, S1.11 and S1.17 for the 29 of the evaluation. The other 47 are of other areas: **No** here, they need their own plan |
| C13 | No comparison with other products, so "the best" is not shown | M | **No** here: a person must install and run them. Maintainer queue, after Wave 4 |
| C14 | The report of PR 233 measured the frozen pipeline | P | Corrected in PR 233 |
| C15 | `search_ranked`, the entry point for evaluation, gives a typed folder (`in:`) or date (`yesterday`) to the model as part of the question; the application does not | E | S1.2 |
| C16 | `ocr`, `idle`, and the probe of `perf` search with the frozen pipeline, too | E | S1.13 |
| C17 | An old ranking document in a configuration measures old modes without a word: a field that it does not name takes the value of before ADR-0083 | E | S1.13 |
| C18 | `compare` asks for an ADR to compare any two configurations, also two variants of the ranking; so the permission is given each time and protects nothing | E | S1.13 |
| C19 | The application shows one copy of a file, and the evaluator counts the other copies as missing; with three copies a perfect answer gets 47 of 100 points | M | S1.14 |
| C20 | With source code on, `eval` asks only the code questions and counts every other one as zero: 5.12 instead of 46.12 on `sdc-smoke` | M R | S1.13 |
| C21 | A variant of the ranking needs an index of its own, although the ranking changes nothing in an index | E | S1.13 |
| C22 | When the code changes the order and the configuration stays, nothing in a record says so: two builds look like one | R | S1.2, S1.13 |
| C23 | The sets of one line judge the same question differently: 206 of the 264 questions of `sdc-v2` have other judgments than in `sdc-v1` | M R | S1.14 |
| C24 | The index of ADRs had no line for four accepted ones (0082, 0085, 0086, 0092) | R | Corrected with S1.1 |
| C25 | The hybrid golden file was last captured on the prototype (2026-11-27), with a model that Seeky may not distribute; no later change of the order could move it, and no check said so | R | S1.2: it runs the default model, and a test without a model compares the numbers of the two files |
| C26 | "60 % of the files have an identical copy" was wrong: the 13,133 files without text counted as copies of each other. It is about 34 % | M | Corrected on 2026-12-26 in the evidence, ADR-0105, and SPEC-0004; S1.5 builds with the right number |
| C27 | A run without a model read no PDF file and said nothing: the gate of the CI measured `sdc-smoke` without the text of its 17 PDFs | M | S1.3 |
| C28 | A record named only the text model: two runs with different rerankers looked like one search | W | S1.13 |
| C29 | `eval` refused a baseline that does not fit only at the end, after a `test` split had lost its only exposure | W | S1.13 |
| C30 | A run with source code lost its weighted number in every `compare` | W | S1.14 |
| C31 | The tests of the tools that make the data ran on no machine but that of their author; one had failed since `sdc-v2` was published | W | S1.17 |
| C32 | A list whose candidates were cut before a filter counted as a complete one | W | S1.11 |
| C33 | With source code, a question that declares a folder had an empty list: `mixed_semantic_metadata` counted as 0 | W | S1.9 |
| C34 | `seeky-bench index` never read pictures and did not say so: 1,740 of the 6,000 files of `sdc-desk`, and a picture is among the answers of 54 of the 360 questions of `sdc-v1` | W | S1.9 |
| C35 | No record names the model that recognized the text of scans and pictures, so two indexes with different texts look like one | W | S1.9 |
| C36 | The questions of the desk check depend on the insides of an index (IDs, the hash of an empty text, the passages). After a change of Waves 2 or 8 they would be other questions, and the reference of S1.9 could not be used | W | S1.9 |
| C37 | The desk check could not count a file without text as found, also when a search finds it | W | S1.9 |
| C38 | A question with words of the name and of the text was dropped only when one passage of another file had all its words. Another version of the document has them in two places, and counted as wrong | W | S1.9 |
| C39 | `summary.md` does not print the mean over all questions, the first number of `sdc-desk-v1` | W | S1.9 |
| C40 | An engine that is opened to measure resumes work on the index when its text model has loaded | W | S1.9 |
| C41 | `blind` does not check that the index has all its vectors, asks for more results than the application, and takes a double click as two answers | W | S1.9 |
| C42 | Two tools could send the text of files that are not synthetic to a hosted model without asking. Nothing was sent that way | W | S1.16 |
| C43 | When a second reviewer refuses a question that is already accepted, nothing in the set says so | W | S1.16 |
| C44 | The authors of two public datasets of `sdc-desk` do not allow every use; the license had been taken from the card of a copy. 634 of the 6,000 files | W | S1.18 |
| C45 | The repair of C38 went too far: a long file has almost every word somewhere, so it counted as another answer. Of 200 questions with words of the title and of the text, 62 were left | W | S1.6 |
| C46 | Three questions of `sdc-desk` asked for a `.css` file, a format that the application does not read, so no search could find it | W | S1.6 |
| C47 | An index that is paused could still start one file: a queue looked for the pause before it chose the file and not after | W | Corrected in Wave 1 (`7198d256`) |
| C48 | The English articles of `sdc-desk` had their whole first paragraph as title, and the text without it | W | S1.18 |
| C54 | Searched as separate words, the forms of a word lose 4.7 points in the full text, because each form brings its own credit | M | S4.2, now in Wave 3 (D30) |
| C55 | The optional full-text engine behind the feature `lexical-challenger` fails at random when it commits on Windows. No check of the CI builds it | E | S10.1: the cause is in the library: on Windows it cannot replace its file `.managed.json` while another program holds it, and it does not try again. Nothing that ships uses it. It stays (D41) |
| C56 | Two engine tests fail at times when many run at once: `companions_commit_in_single_transaction_and_emit_job_finished` counts one commit too many, and `no_update_after_shutdown_begins`; `code_files_batch_together_as_semantic_companions_while_skipping_bodies` counts too many calls | M | S10.1: repaired. The tests counted work that belongs to the first start, or commits that the writer had joined, or let a session end before the shutdown |
| C57 | Without the rule "a word followed by an extension", a query such as `Contrato de Prestação de Serviços em pdf` was of the type *conceptual*, where a name counts a tenth: files with one word of the name came before the file with all of them. The exact questions lost 5.1 points | M | S3.5 (the rule stays for now), S4.11 (the types go) |
| C49 | A public file that the checking model calls "a little related" got the grade 0 of the rule, with that model as its checker. Recall and MRR count such a file as relevant | W | S1.16 (D28) |
| C50 | The lists of the pool name questions that `trim` removes later, and `draft` refuses such lists: the order of the work was not written down whole | W | S1.16 |
| C51 | `trim` could cut a set below 50 questions of a kind; only the next command refused it, after the questions were gone | W | S1.6 |
| C52 | The stored answers of `pool_drafter draft` had the number of a question and not its text. A new draft of the set gives the number to another question | W | S1.16 |
| C53 | A run without the text model cannot open an index when `SEEKY_OCR_DIR` names a pack, and `blind` does not say why | W | S1.9 |
| C58 | `qrels-drafter apply-review` leaves a passage as the evidence of a file when a checker gives the passage the grade 0 and keeps that of the file; `judgments add-pool` then refuses the pool. It happened once in 11,126 pairs, and the evidence was taken out by hand. (C54 to C57 are findings of the later waves) | M | S10.1: repaired |
| C59 | The reader of TIFF files has a memory limit of its own: a page in RGB above about 26.7 million pixels, or with transparency above 20 million, is refused, although ADR-0107 allows 40 million. None of the 154 TIFF files of the real copy is that large | E | S10.1: repaired; the same two numbers hold for TIFF |
| C60 | `seeky-bench ocr` decoded every page before the baseline of O2 and left out pictures above 16.8 million pixels, so the memory of decoding was never counted. With it, pictures of 40 million pixels with transparency (1,067 MB) and progressive JPEG (1,021 and 1,140 MB) passed the 1,000 MB of O2 | M | Repaired at the gate of Wave 2: transparency is taken out in place (954 MB), and a picture that needs more than 200 MB to be decoded is refused (ADR-0113) |
| C61 | The list of the application still joins two rows of one document (`rowKeys`, SPEC-0014-R136), which the engine never sends any more | P | S10.1: repaired |
| C62 | SPEC-0010 §4.2 shows the first values of the reranker (30 documents, 2 passages, 60 pairs) beside the values of today (10, 1, 10), so a reader takes the wrong ones | P | S10.1: repaired |
| C63 | A confirmation on the closed half could never be finished with two systems: the first exposure changed the hash of the judgment set, and one completed system closed the confirmation for the others. My run also hid the ledger from Git, so the check for a clean tree did not see it; SPEC-0003 §4.11 wants it committed between two runs | E | S4.12 (corrected; the ledger is in the repository) |
| C64 | SPEC-0003 §4.11 and the tool differed in three points: a system whose run failed after the exposure could never be resumed, a new confirmation was accepted while another was not complete, and the hash that a declaration needs for the closed half was printed nowhere | P | corrected with C66, before the pull request of Wave 4 |
| C65 | The option `length.dense_min_tokens` refuses a whole search when one passage has a negative cosine. It is older than this plan and off by default | P | S8.5: the option leaves (ADR-0118) |
| C69 | On the copy of the real index the slowest searches ask for a code with a number: up to 0.4 s, nearly all of it in the full text | M | S6.10 measured it; plan `2026-12-27-very-large-indexes`, S1.1 |
| C71 | `seeky-bench blind` draws the side of each pair alone, so the new list can be on one side far more often (22 of 30), and a habit of the reader looks like a preference | W | **No** in this plan: a direct fix before the tool is used again (D45) |
| C66 | A search without a letter or digit (`???`, one emoji) failed while the search by meaning is on: the new score made no row for a query without a word. Found by the independent reader of Wave 4 | P | corrected with a test, before the pull request of Wave 4 |
| C68 | A TIFF page that holds a JPEG is decoded with the size that the JPEG itself names, which the limits of ADR-0107 and ADR-0113 do not see. A damaged file can take more than 200 MB. Older than this plan | E | left out: no such file is known; for the next change of that reader |
| C67 | After B41 only tests use the command `PruneMissing` of the store | E | left out: a cleanup without effect on a person; for the next change of that file |

## D. Speed and wasted work

| # | Finding | From | Step |
|---|---|---|---|
| D1 | Embedding the query and reading the vectors start only after the quick list is delivered | E | S6.2 |
| D2 | Names wait for the full text and for up to 240 passages to be unpacked | E | S6.2 |
| D3 | The table of names and the list of extensions are read again after every commit | E S M | S6.3 |
| D4 | A search that was replaced goes on inside SQLite and the vector scan | E | S6.4 |
| D5 | Each pause in typing runs the whole search, vectors included | S R | S6.4: a pause is what starts a live search, and it stays so; a replaced one stops at once |
| D6 | Equal passages, copies, and long files use up the places of the candidates | E M | S6.5 |
| D7 | Equal vectors are read once per copy (19 %) | E M | S6.6: refused with numbers. It saves 0 to 3.7 ms of a scan, and the map of equal vectors costs 83 to 265 ms when the index opens |
| D8 | A search for one function word alone takes about 400 ms | P E | S6.7 |
| D9 | Searches with a filter read the text of every match | P E | S6.8 |
| D10 | About 40 ms outside the full text; texts are cloned several times for 24 rows | E | S6.9 |
| D11 | The slowest searches: p95 166 ms, worst 450 ms | M | S6.10 |
| D12 | A synthetic index of 4.6 million passages needs 2.2 to 2.8 s for a search, up to 6.1 s with a cold cache. The report of 2026-12-23 left this to a plan that has no step for it | M | S6.10 |
| D13 | Setting the BM25 parameters reads the whole table of lengths and unpacks passages | E | S4.2: the path is removed |
| D14 | After an update, the first searches run before the list of common words exists | P | **No**: a few seconds, once per version |
| D15 | Approximate vector search (ANN) | U | **No**: the scan takes 24 to 55 ms with 0.6 million vectors. S6.10 measured the large index: with 4.6 million passages the scan takes 173 ms and breaks S2, so ANN is in the plan `2026-12-27-very-large-indexes` (D43) |

## E. Reranker

| # | Finding | From | Step |
|---|---|---|---|
| E1 | It reorders the first ten documents and can bring none into them | U M | S7.1 |
| E2 | It replaces the order, and loses what the score knew about names, folders, and other word forms | M | S4.10 |
| E3 | It reads one passage per document, without name or folder. On the new score it helps with content and titles, and hurts names and folders | M | S7.1 |
| E4 | The decision "off by default" came from a set on which it was a tie | M | S7.3 |
| E5 | Four promised tests of the reranker do not exist | M | S1.10, S7.2 |
| E6 | It gets worse when singular and plural are swapped (first place 47 → 33 %) | M | S4.10, S7.1 (kind of query "number swapped") |
| E7 | On the emulated weak machine its p95 was 593 ms, above S6 (500 ms) | M | S7.1, S7.3 |
| E8 | It helped today's order (words of the content in first place: 21 → 39 %). On the new score it takes away 1.2 points on average when it is added, and 9.7 when it replaces the order | M | S4.10, S7.3 |
| E9 | The blocking search keeps its read snapshot while the reranker works; whoever clears the history waits. The screen uses sessions, which do not | M | S7.2 |
| E10 | On WebGPU a call of the reranker takes at least 10 pairs, whatever the configuration says, and no spec said so | M | S1.10: SPEC-0010-R45 says it |
| E13 | With the time limit, a small computer gives the reranker to about one search in ten: after a slow try it is skipped for 8 searches, then tried again (SPEC-0010-R67) | M | **No**: that is how the rule works. The reranker is off by default and adds 0.7 points (ADR-0119) |
| E11 | With the reranker on, the same search can give another order: when the computer is busy, the time limit (S6) skips the reranker or cuts what it reads. 187 questions asked again got other places; without the limit, 127 questions got the same places in 8 rounds of 8 | M | S1.7: a measurement of the order has no limit. S7.1 counts how often the limit skips it, S7.3 decides with it |
| E12 | The time limit of the reranker (500 ms, S6) counted from the start of its own stage and not from the submission of the query, so a search could take longer than S6 | M | S7.2 |

## F. What goes into the index

| # | Finding | From | Step |
|---|---|---|---|
| F1 | The size of the passages was decided on the frozen pipeline, with full text only | M | S8.1 |
| F2 | ADR-0048 made the embedding model final without running the two other finalists again | M R | S8.2: refused by the maintainer (D46) |
| F3 | Minified code gets vectors | M | S8.3 |
| F4 | 41 to 46 % of the passages are data and configuration files | M | S8.4 |
| F5 | Hidden document context, context of recognized text, diversity, very short passages, and the factor for repeated text were measured on sets that do not look like a desk | M | S8.5 |
| F6 | The recipe that turns code into comments and declarations was never judged with vectors (maintainer queue) | M | S8.4 |
| F7 | Take all source code out of the vectors | U M | **No**: code search falls from 95 to 65 |
| F8 | A separate model for source code | U | **No**: more memory and CPU, and the order was the problem |

## G. The screen

| # | Finding | From | Step |
|---|---|---|---|
| G1 | The preview closes, or the selection jumps to another file, when the best passage changes | S | S5.2 |
| G2 | A preview opened early never fetches its text again around the match | S | S5.2 |
| G3 | The Markdown preview scrolls back to the first mark by itself; the PDF preview repeats its requests | S | S5.3 |
| G4 | Markdown, HTML, and Office previews open at the first mark, not at the passage | S | S5.4 |
| G5 | "Relevance 95 %" is the position in the list, and it is hidden in the details | U E S | S5.5 |
| G6 | A row never says why it is there. One found by its name shows the start of the file, which may have none of the words | E S | S5.5 |
| G7 | A word with letters and digits, or a version number, leaves every row without a snippet | E S | S5.6 |
| G8 | What the search finds is not what is highlighted, in the snippet and in the preview; `sobre` and `como` are highlighted | S | S3.9, S3.10 |
| G9 | Previews mark pieces of words (`ata` in `data`) | S | S3.10 |
| G10 | Typed filters act without a sign; the tour teaches them | S | S5.7 |
| G11 | The filter bar shows what was typed, not what was applied; an invalid filter makes typing do nothing | S | S5.8 |
| G12 | Old results and their count stay under the new query; "No matches" stays over an empty box | S | S5.9 |
| G13 | A partial, missing, or failed search by meaning is announced only when the list is empty | E S | S5.10 |
| G14 | Enter after a live search starts everything again | S | S5.11 |
| G15 | 24 rows, or the 10 to 50 that Settings allows, and no way to see more | S R | S5.12 |
| G16 | The history keeps half-typed queries | S | S5.13 |
| G17 | An old timer can search for text that was held back | S | S5.13 |
| G18 | The text line of a row is empty until the last stage | S | S5.6 |
| G19 | The preview gets at most eight spellings to mark, and each form takes one | S | S3.10 |
| G20 | Without a reranker, eight searches that were replaced can make the engine answer "busy" | E | S6.4 |
| G21 | The history keeps the same query twice when only case or accents differ | S R | **No**: ADR-0080 compares the text as it was typed, on purpose |

## H. Pull request 233

| # | Finding | From | Step |
|---|---|---|---|
| H1 | Its code does what it says: same results, median 171 → 70 ms | M | Lands as it is, before this plan |
| H2 | The list of function words serves the full text only | P E | S3.4, S3.5 |
| H3 | Its evidence came from the frozen pipeline | P | Corrected there (C14) |
| H4 | Its full run in the CI failed once, in a test of the exit that has nothing to do with it: the disk of the runner stood still for 35 s, and seven tests waited 5 s | M | Corrected on `main` (`aa8f6479`) |
