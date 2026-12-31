# Changelog

Notable changes to Seeky. Everything up to 2026-12-04 (0.1.0 through the
0.6.x releases and the 0.7.0 development) is in the
[archived changelog](docs/archive/changelog/2026-12-04-changelog.md), and
0.7.1 to 0.7.4 are in [the next one](docs/archive/changelog/2026-12-26-changelog.md).

**Writing entries** ([`AGENTS.md`](AGENTS.md) §8): add one under
**Unreleased** in the same commit as the change, for anything a user,
contributor, or agent would notice. Keep each entry to **one to three
lines** that say what changed for the reader; the why, the evidence, and
the details belong in the plan, the commit, or the benchmark report, which
the entry may link. Pure internal refactors need no entry.

**Releasing and size:** at a release, the maintainer moves the Unreleased
entries under the version and its date. When this file passes about 300
lines, the oldest released versions move to
[`docs/archive/changelog/`](docs/archive/changelog/).

## Unreleased

## 0.8.1 - 2026-12-31

### Fixed

- Text copied from the preview is the text of the file. Before, a copy also held hidden words after each highlighted match, such as "Exact match", and the notes "Earlier in the document" and "Continues below".
- On Linux, two known defects of the D-Bus library that could use up memory or cut Seeky off from the desktop are fixed (RUSTSEC-2026-0740, RUSTSEC-2026-0741).

## 0.8.0 - 2026-12-28

### Added

- **History** has a search field below the list when more than 10 searches are saved. It finds parts of words, in any order, with or without accents and capitals.
- When an update of Seeky comes with a newer OCR pack and OCR is on, Seeky downloads it by itself, checks that it reads a page, and changes to it. The old pack keeps working until then, no file is read again, and **Settings › Optional packs** shows the state. If you had run the speed test, its OCR part runs once more by itself for the new model, because a measurement counts for one model only.
- For developers: `seeky-bench ocr --text-dir` writes the recognized text of public test pages, and `ocr_compare` in `tools/model-export` scores OCR models on 420 pages in six languages. The [first report](docs/benchmarks/results/2026-12-27-ocr-sumoocr/report.md) recommends SumoOCR tiny in FP32.
- For developers: the energy tool waits until the graphics card is at rest. The energy of the card in the [report on the speed modes](docs/benchmarks/results/2026-12-27-indexing-modes/report.md) was too small and is corrected; the decisions stay.
- For developers: `stage_pack --reuse <folder>` in `tools/model-export` takes files that are already published, so that an asset release can be prepared when some packs have no recipe.
- For developers: `seeky-bench modes` and `tools/seeky-bench/scripts/modes.py` measure one way to use the processor while indexing: speed, processor time, kind of core, and energy.
- For developers: `seeky-bench perf --indexing-mode full` measures searches while Seeky indexes at full speed.
- For developers: `seeky-bench perf --search-gap` leaves a time between searches, and the report on searches while Seeky indexes says how much was indexed.
- For developers: ADR-0125 says which threads, cores, and graphics card each speed mode of indexing uses, and ADR-0126 measures I3 at full speed. ADR-0127 gives a file 40 s instead of 20 s to be read in the default mode.
- The tray menu has **Add folder…**: it opens the folder dialog, and the folder you choose is added and indexed.
- When its search index is damaged, Seeky says so at the start and offers to rebuild it. Folders,
  ignored subfolders, and settings stay; the search history goes, and the files are indexed again.

### Changed

- Text recognition uses a new model, SumoOCR tiny. On the measured computer a page takes two thirds to three quarters of the time and about a quarter less energy, and scans are found more often ([report](docs/benchmarks/results/2026-12-28-ocr-search-effect/report.md)). It reads Latin script only: a scan in Chinese, Japanese, or Greek that is read from now on is found by its name only. What was read before stays.
- Indexing gives way to you while you search: it goes on 0.3 seconds after the last search, or after 3 seconds if the searches do not end.
- Another text recognition model no longer makes Seeky read scanned pages and pictures again. What was read stays, and the new model reads only new and changed pages. A new version of Seeky's own preparation of the pages still reads all of them again.
- At full speed, text recognition draws the next page of a scan while the current one is read, so a scanned PDF is done sooner.
- **Full speed** now differs clearly from the default speed. On the measured computer small text files are indexed three times as fast as before with a graphics card and twice as fast without one; PDF files and scans gain 5 to 27 % ([report](docs/benchmarks/results/2026-12-28-two-speeds/report.md)).
- The default speed of indexing needs about half the power: a few threads, on the efficient cores where the processor has them, and no dedicated graphics card. On the measured computer a file costs a fifth less energy on top of what the idle computer needs, and a first index takes 1.4 times as long for small files and 2.2 times for a folder with many PDF files ([report](docs/benchmarks/results/2026-12-28-two-speeds/report.md)); **Full speed** uses the whole computer ([ADR-0125](docs/adr/0125-the-default-is-economical-and-full-speed-is-fast.md)).
- The switch **Use the GPU for background indexing** is now off unless you turned it on, and it also counts when WebGPU is chosen in Settings.
- On a processor with two kinds of cores, Seeky checks that indexing really runs on the efficient ones, and names them to Windows when it does not. Diagnostics show the share.
- The speed test measures the processor with the threads of full speed when it compares it with the graphics card for indexing. Earlier measurements stay valid.
- Diagnostics show the real number of physical processor cores on Windows. Until now they repeated the number of logical ones.
- Indexing keeps far fewer processor cores busy at the same speed: threads that only wait no longer spin, and with a graphics card one thread waits instead of a whole pool ([measurements](docs/plans/2026-12-27-economical-and-full-speed-modes/measurements.md)).
- Dates in a search follow your own clock: `hoje` and `today` begin at your midnight, not at midnight UTC. A date filters only with a word such as `after:`, `before:`, or `date:`; `ata 2024-03-15` now searches for this text. A range (`2024-01..2024-03`) includes its last day ([ADR-0106](docs/adr/0106-every-file-can-be-found.md)).
- RTF documents are read completely: text after a picture, or after a group that Word marks as its own, was lost. Seeky reads the RTF files again once after the update.
- PDFs with a few bytes before their header are read, and scans with only marks on their pages go to text recognition. Seeky reads the PDFs without text again once.
- Scanned documents no longer hide each other: a list of results showed only one of all scans. An existing index is repaired in the background after the update, without reading or recognizing a file again.
- Searches with common words take less time on large indexes: very common Portuguese and English function words (`de`, `do`, `the`, `of`...) leave a plain query, and two or three letters that very many words start with match whole words only. Quoted phrases still use every word ([ADR-0104](docs/adr/0104-function-words-leave-the-full-text-query.md), [report](docs/benchmarks/results/2026-12-25-common-words-in-search/report.md)).
- A filter that you type (`ext:pdf`, `after:2024-03`) searches all files that match. Until now it only sorted out the first few hundred results, so files that match could be missing.
- Large scans, drawings, and pictures are recognized at a smaller size. Until now they were refused, and an A3 page at 300 dots per inch was already too large. Seeky tries the pages that failed once more after the update. A picture above 16.8 million pixels stays refused when decoding it would take too much memory (progressive JPEG and 16-bit colour).
- When one of the indexes is not available, for example while it is rebuilt after damage, a search answers with the others. Until now it failed.
- A renamed or moved file keeps the record of its reading: why it has no text, and that its scanned pages still wait for recognition. A folder rename that Windows reports twice no longer makes Seeky read the whole folder again.
- A file without text (a scan that is not recognized yet, a picture, a protected or damaged file) is found by its name. Until now the search dropped it in silence.
- Every page of a TIFF is recognized and shown, not only the first, and faxes (Group 3), TIFFs with a palette, and coarse gray ones are readable.
- A result without text says why it has none (a scan, a password, a damaged or empty file, and others), and the preview opens the file itself.
- `in:` takes the name of a folder, wherever it is, without regard to case and accents: `in:reports`, `in:reports/2024`. Until now it worked only with one registered folder, and wanted the exact spelling of the path.
- Exact searches (quotes, `+`, `-`, `AND`, `OR`) also read the name of a file and of its folders: `+invoice` finds `invoice 2024.pdf`, and `-draft` leaves out `draft 3.docx`. Until now they read the text only.
- Files with the same text are one result: the one whose name you searched for, else the newest. The result says how many copies there are, and the preview lists them with their folders. Two different documents that share a page now both stay in the list; until now one of them was hidden.
- A search while Seeky is indexing no longer fails when the vector files are replaced at the same moment.
- Ordinary words no longer turn a search into a search for a code or for a file
  name: `aula10`, `covid-19`, `e/ou`, or `GitHub`. A code such as
  `XT-6578` is now recognized in lower case too.
- Previews (PDF, HTML, Markdown, Office) mark the words of the search as whole words and in singular and plural: `contratos` also marks `contrato`, and `ata` no longer marks a part of `data`.
- The text of files is searched for whole words, in singular and plural, in Portuguese and English: `contratos` also finds `contrato`, and `ata` no longer finds `atacado`. A word that you are still typing, or that no file has, is found by its start as before.
- The text shown for a result marks what the search found: singular and plural, codes in every spelling, and never a part of a longer word. It is also chosen by these words.
- Names of files and folders are searched by the same words as the text: `contratos` finds `contrato.pdf`, `nota fiscal` finds `NotaFiscal123.xml`, `xt 6578` finds `XT-6578.pdf`, and `de` or `the` count for nothing. After Enter, `ata` no longer finds `atacado` when another name has the word itself.
- Another passage of a document no longer moves the selection or closes the preview, and no other row is selected when a document leaves the list.
- Filters apply as soon as you choose them, dates are days of your own clock, and an invalid value is explained. A filter that you type (`ext:pdf`, `hoje`) also shows as a chip that you can remove.
- While new results are on their way, the old rows are dimmed and nothing counts them any more. The results say when the search by meaning did not cover everything.
- "Show more" below a full list asks for up to 50 results. Enter keeps a finished list the first time and searches again the second time.
- The search history keeps only searches that you used: with Enter, or by opening, previewing, or copying a result. Half-typed text no longer enters it.
- Previews open at the passage that matched and stay where you scroll them; they no longer jump while the index works.
- Letters and signs that web pages, e-books, and mail write by name (`&ccedil;`, `&mdash;`) are read, so those words are found. Seeky reads these files again once.
- Every list of results shows its line of text, also the first one and for codes and version numbers; a row without a passage says so.
- Each result says which words of your search it has in its name, folder, or text, or that meaning found it. The relevance percentage is gone.
- The first search after a change to the index no longer reloads all file names or opens all vector files again.
- Results appear without waiting for the model. A search that you replace by typing on stops at once and no longer makes the search busy, and Enter does not start again a search that is running.
- Equal passages share one place among the candidates, and one document takes at most 8, so more different files are compared. A search for common words only reads the newest 20,000 passages that have one of them.
- The time limit of the reranker counts from the start of the search and no longer from the start of its own step.
- Two ranking options that were off and gained nothing are gone, and the telemetry of a search has two stages less ([ADR-0118](docs/adr/0118-two-options-that-gain-nothing-leave.md)).
- Data files (`json`, `xml`, `yaml`, `csv`, `log`, and others) are found by their text and name, and no longer by meaning. Indexing them takes much less time, and the index gets smaller. After the update the old vectors leave in the background; nothing is read again ([ADR-0116](docs/adr/0116-data-files-are-found-by-their-words.md), [report](docs/benchmarks/results/2026-12-26-search-wave-8/report.md)).
- Search has a new order. Each word of the search counts where it stands (text, file name, folders), a file with more of the words comes before a file that repeats one, and meaning decides when words are missing. A file with a code such as `FR-2024-1242` comes first. On questions that no choice was made with, the right file is first in 79 % instead of 46 % ([ADR-0110](docs/adr/0110-one-relevance-score.md), [report](docs/benchmarks/results/2026-12-26-search-wave-4/report.md)).
- The cards of the indexing status say whether the CPU or the GPU does the work that runs now, for text recognition and for the search by meaning apart, also after a change to the CPU. The two badges are small and differ in color ([ADR-0122](docs/adr/0122-the-screen-says-cpu-or-gpu.md)).
- Ignored subfolders in Local Files are small tags, with the button that takes one off the list right beside its name. The tag turns red under the pointer.
- For contributors: the status of the governor and the log record `governor.changed` no longer have `indexing_provider`. It said `cpu` in every build; the new `processor` of a lane says where its work runs.
- `seeky-bench`: a confirmation on the `test` split can now be finished when it declares a baseline and a candidate (SPEC-0003-R21).
- For contributors: `seeky-bench desk-check` says how long the searches took, whole and by stage (SPEC-0003-R46).
- For contributors: `seeky-bench`, a new confirmation on the `test` split waits until the one before is complete, and a system whose run failed can run again (SPEC-0003-R21).
- For contributors: `seeky-bench score-inputs`, `usual-range`, and `score-fit` fit the new score on the `dev` half of a judged set. The fit first shows that it gives the same order as the engine.
- The notes of a release are in English and Portuguese. They say which system each file needs and that no file is signed.
- Release builds no longer use link-time optimization. The installers are 2 to 3 % smaller, and searches stay far inside their limits ([report](docs/benchmarks/results/2026-12-27-release-without-lto/report.md), [ADR-0108](docs/adr/0108-release-builds-without-lto.md)).
- For contributors: the engine has one search, the one of the application, from every entry point. The ranking of the prototype, which `seeky-bench` measured by default, is gone, and the golden files hold the order of the application (`PIPELINE_VERSION` 3). Numbers of older reports about the order of results have expired ([decisions](docs/benchmarks/decisions.md), [ADR-0105](docs/adr/0105-a-measurement-names-what-it-measured-and-expires.md)).
- For contributors: every command of `seeky-bench` runs the search of the application. A `ranking` section names only the knobs that it changes, records name what they measured, and `compare` names the knobs and the commits that differ, or refuses two different searches. An index that `seeky-bench` made before has to be made again ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) R41 to R43).
- For contributors: `compare --pair` joins several judgment sets and counts each question once, with its newest judgments. Gate Q2 is read on groups with at least 50 distinct questions, and a smaller group with a larger one. A set can say how each question was asked, and that an exact copy counts as the file it copies ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) R44, R45, R49).
- For contributors: `seeky-bench` reads PDF files in a run without a model too, as the application does; the smoke gate of the CI measured without the text of 17 PDF files. `index` stops when a corpus has PDF files and there is no reader (`--without-pdf` goes on), and each record says what its index has read. The configurations `b0-poc-*` are now `app-*`.
- For contributors: `seeky-bench index` says how many pictures it leaves out, as the application does by default, and `--with-images` indexes them. Each record names the model that recognized the text of scans and pictures, and `compare` refuses two different ones. `perf` times the indexing of the files that the searched index has, also source code and pictures ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) R17, R43).
- For contributors: a record of `seeky-bench eval` says in how many questions a typed filter (`ext:pdf`) acted after the candidates were cut. A question that declares its filters fails the run in that case; it passed for a complete list.
- For contributors: the check of the tests that specs promise knows fuzz targets, and the promised tests of the reranker exist.
- For contributors: CI runs the tests of the tools that make corpora, datasets, and judgments. The 22 tests that SPEC-0004 promised for them exist now.
- For contributors: the new evaluation corpus `sdc-desk` has the proportions of a real desk: 6,000 files (documents, source code, data, and pictures), a third of them with an exact copy, a quarter without text. It is built on demand from pinned sources ([how](bench/corpora/sdc/README.md#the-desk-corpus), [SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) R28, R29).
- For contributors: a judgment set can be split by family of files, with the same number of questions of each kind, and can have questions that no file answers. Records of `seeky-bench eval` say how many files are shown for those, outside every average ([SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.4, R32).
- For contributors: `seeky-bench desk-check` asks a copy of a person's index questions made from its own files, and says how often the right file is first and in the first ten. It writes numbers only, and compares two builds question by question, also when the newer one cuts the texts in another way (`--questions-from`) ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) §4.8, R46, R48).
- For contributors: the questions of a set that is split by family have their tools: `seeky-bench desk-questions` makes them from the files of a corpus, `judgments draft` makes the set, and `pool_drafter review-questions` lets a second model check them, with synthetic files only unless the caller allows the others. A model writes those that no rule can make (`pool_drafter draft-questions`), and `judgments add-pool` adds their judged pool ([SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) §4.1, §5.4 to §5.6).
- For contributors: the tools that send files to a model (`pool_drafter draft`, `review`, `adjudicate`) refuse files that are not synthetic unless `--all-sources` is given, a set cannot be frozen or published while two reviewers disagree on a question, and a run with missing replies no longer writes over judgments that are there ([SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5).
- For contributors: a rule judges the public files in the pool of a question about an invented file, a model on this computer checks the rule (`pool_drafter check-others`), and a question that such a file satisfies leaves the set. No hosted model reads these files ([SPEC-0004](docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.6).
- For contributors: the summary of `seeky-bench eval` starts with the number of questions and the plain mean of the gain, before the weighted one.
- For contributors: `seeky-bench blind` makes one HTML page with two lists for each search, from two builds or two configurations. A person says which list they prefer without knowing which one is new, and only totals come out ([SPEC-0003](docs/specs/SPEC-0003-evaluation-harness.md) §4.8, R47).
- For contributors: a report says how the application finds and orders before the plan of the ranking changes it, on the judged sets, on `sdc-desk`, and on a copy of a real index ([report](docs/benchmarks/results/2026-12-26-search-reference/report.md)). The new judged set `sdc-desk-v1` (1,976 questions of 19 kinds) lives in a private repository; the report has its hashes.
- For contributors: the environment variables of measurements, such as `SEEKY_CHUNK_PROFILE`, work only in `seeky-bench` now, no longer in the released program. `OCR_REC_MAX_BATCH` is now `SEEKY_OCR_REC_MAX_BATCH`.
- For contributors: each exception of `deny.toml` has a last day, 2027-03-31 for the present ones. After it, no release is built.
- For contributors: the Release workflow, started by hand without a tag, builds and checks the installers of a branch and publishes nothing.
- For contributors: a release looks inside each installer before anybody can download it, and refuses an unexpected file, an unknown address, a secret, or a trace of the builder. The Windows program no longer carries the time of its build.
- Each release has a `release.json` that says what every installer is: its size, digest, build, and files, what it needs, that it is not signed, and which models it downloads. A tag is refused while one of these models is not public.
- For contributors: a release builds every installer twice, on two machines, and stops when a file inside differs. The programs that pack the AppImage are exact files now. `tools/seeky-release/seeky_release.py`, which no release used, is gone ([ADR-0120](docs/adr/0120-a-release-is-checked-by-its-workflow.md)).
- For contributors: the smoke gate also runs for each commit of `main`, compared with the last one that passed there. A release needs a green run of CI and of the smoke gate for its own commit; the run of a pull request does not count. A version older than the public one, or a tag that was moved during the build, is not published.
- For contributors: an entry of this file that claims speed or quality needs a link to a committed report. CI and the release refuse it without one.
- For contributors: the check of the tests that the specs promise (`tools/spec-tests`) also reads the Verification column of each requirement and the test tables of an extension. A test name that stands only there must exist too.

### Fixed

- The text that OCR reads from a line no longer depends on the other lines of the page or on the use of the graphics card: on 420 test pages the processor and the card differ on 9 instead of 278 pages.
- A search during indexing no longer waits until the vectors of the last files are on the disk, and indexing no longer waits for it either.
- Indexing no longer waits some milliseconds after each file for a check that nobody had cancelled it. A cancelled file now stops at once.
- A PDF page that takes very long to draw for text recognition (a large map or plan) no longer blocks the indexing: Seeky gives it up after 20 seconds (40 in the default speed), reads the other pages, and goes on with other PDF files meanwhile. One huge drawing object is still finished first.
- A search no longer waits about a second after you turn full speed on or off, and indexing leaves full speed completely when it ends by itself.
- Turning **Use the GPU for background indexing** off, or another choice of the processor, now counts for the file that is being read, and OCR leaves the dedicated graphics card when the computer is unplugged.
- Full speed no longer ends when the text of a single large file was read but the model had not started on it.
- Seeky opens its window where you left it, with the same size, also after Exit and after a new start with Windows. Until now it opened at the first size each time ([ADR-0124](docs/adr/0124-the-window-is-placed-before-it-is-shown.md)).
- A window that waited in the tray since the start of Windows no longer opens over the whole screen: it gets its size and position before it is shown.
- Seeky no longer starts as if it had no folders when it cannot read them from its index; it says
  that the index could not be opened.
- The tray menu is in the language you chose for Seeky. Until now it was in English on most Windows computers.
- The tray menu offers "Resume indexing" whenever indexing is paused. Until now it kept saying "Pause indexing" after a pause from the window.
- A pause of the indexing also holds a file that a queue was just about to start. In rare cases that one file was still read.
- The technical configuration in Settings names the reranking model when reranking is on, with its version and provider. It showed only the text model.
- A search with quotation marks, `+`, `-`, `AND`, or `OR` also finds words written with `ß`, `ø`, `đ`, or `ł`.
- The text of large TIFF pages is read up to the same size as in other pictures.
- For contributors: `seeky-bench index --with-images` fails with `PICTURES_NOT_READ` when the pictures of the run were not read.
- For contributors: in a run of `seeky-bench` with source code, a question that declares a folder found nothing, because the folder was looked up in the root of the source code.
- A scanned document that changes no longer stays in the search with its old text: its pages are compared, and those that differ are read by OCR again. This also holds for long scans, for lost pages, and for changes while OCR was off; turning OCR on again reads what waited, without a new start. After the update, Seeky looks once at the scans that may have old text ([plan](docs/plans/2026-12-26-changed-scans/plan.md)).
- A search for a date no longer finds a scan by a date that is gone from it, and finds scans whose dates it had lost.
- The index of this version cannot be opened by an older Seeky ([ADR-0117](docs/adr/0117-schema-16-waits-for-the-page-check.md)).
- After a full disk, Seeky goes on as soon as there is room. In rare cases it waited up to half an hour more. A change of model no longer ends with an error when the indexing had already taken the new vectors into use.
- **Reindex** no longer empties the index of a folder that is out of reach, such as an external disk that is not plugged in: its files stay in the search, and Seeky says that the scan did not finish. The files of a subfolder that Seeky may not read stay too. **Reindex all folders** goes on with the other folders.
- A file that arrives, or that a program saves again, while Seeky checks its folder stays in the search. Until now the check could take it out until the next start.
- Opening an index again in the same process no longer loses its search history; two tests failed at times for this reason.
- On Linux, ejecting a disk while Seeky watches it no longer takes its files out of the search.
- **Reindex all folders** goes on when you remove one of them meanwhile; until now it stopped with an error. Removing a folder during its first scan no longer slows down the indexing of the others, and a folder that answers late (a network drive) can no longer take a file of the next folder out of the search. A reindex gives its memory back when it ends.
- A reindex waits for the files that Seeky tries again. Until now it could end with an error for a file that was in the search a moment later.
- When very many files arrive in an indexed folder at once (more than about 10,000), Seeky looks through the folder once in place of noting each file by itself. Its memory no longer grows with the number of files that arrive.
- A file that Seeky cannot read for a moment, because another program holds it or its disk is away, is tried again, also a scanned page that waits for its text recognition. Until now it could stay out of the search until the next start, and a scanned page could stay without text for good. When access to a file is denied, Seeky says so.
- When a disk or a network folder goes away while Seeky reads its files, the next check of the folder goes on with what is missing: scans that wait for their text recognition, the rest of a long document, and files that an update reads once more. Until now some of them stayed without their text for good.
- A full disk no longer makes Seeky miss files. What arrives, changes, or leaves while there is no room is taken in by itself as soon as there is some; until now that needed a restart. A model that was just loaded stays in use.
- A spreadsheet or an image that another program holds while Seeky reads it is no longer called damaged, and a spreadsheet with the wrong extension (an `.xlsx` named `.xls`) is read. After the update, Seeky reads the spreadsheets and images once more, in the background.
- For contributors: a change of the embedding model ends without a restart, also when files arrive or leave meanwhile, and a model no longer writes vectors into the index of another one. No released version has a second model.

## 0.7.9 - 2026-12-24

### Added

- You can leave files out of the index: **Ignored subfolders** for each folder in Local Files, and **Ignore by name** in Settings, with patterns such as `backup/` or `*draft*`. Seeky does not react to changes there, and asks before it stops ignoring a subfolder.
- The status bar says when Seeky uses the CPU in place of the GPU, why, and how to go back.

### Changed

- When another program fills the GPU or keeps it busy, Seeky no longer stays on it: with less than 1.5 GB free it loads its model on the CPU, and when the CPU indexes clearly faster it takes over until the next start or speed test ([ADR-0103](docs/adr/0103-the-cpu-takes-over-from-a-busy-card.md)).
- With the backend set to WebGPU, searches run their text model on the CPU when the speed test measured it to be at least as fast there. Indexing stays on the GPU, and the message after you choose WebGPU says where each of them runs.
- The status bar says **Semantic indexing** in place of **Embedding**: copied files pass through it too, and they reuse the embeddings that exist.
- When a whole drive is added, the `Temp` or `tmp` folder directly on it is no longer indexed. This also holds for existing installs: its files leave the index at the next start. To keep them, add that folder on its own.
- An idle Seeky wakes the processor far less often, which saves battery: the indexing
  queues sleep until there is work or until a timed task is due, instead of looking 20
  times a second (ADR-0102).
- New `seeky-bench idle` measures what an idle engine costs.
- Settings is no longer one long page: **Preferences** is now **General**, **Search**, **Indexing**, **Performance**, and **Optional packs**, next to Diagnostics and About. Every setting keeps its value.

### Fixed

- Everything in Settings now lines up: each list, slider, switch, button, and status label ends on the same right edge, the list of GPUs is as wide as the WebGPU card above it, and the three provider cards start their text on the same line.
- Settings says so when the choice to use the GPU for background indexing could not be saved, and text typed in **Ignore by name** is no longer lost when you open another page.

## 0.7.8 - 2026-12-23

### Fixed

- Seeky gives the memory of the text model back two minutes after indexing ends. Until now an idle Seeky could keep several gigabytes, most of it GPU memory. The first search after that waits a little longer for its semantic results.
- When the graphics card fails while Seeky uses it, the memory held on it is released, and Seeky uses the CPU until the next start or speed test.
- Folders with source code reach 100 %. The parts of code that Seeky leaves out of semantic search on purpose no longer count as missing. Seeky counts the files once more after the update.
- When a group of file changes cannot be applied, Seeky checks the folder again right away, not only at the next start.

## 0.7.7 - 2026-12-23

Published twice on December 23, 2026. This is the second build, with more fixes. If
you installed 0.7.7 earlier that day, download and install it again. A Linux package
manager may skip the same version: use `sudo apt install --reinstall ./<file>.deb` or
`sudo dnf reinstall ./<file>.rpm`.

### Changed

- Opening Seeky, loading the model, and reading the engine status no longer scan the whole index, so their cost stops growing with the number of passages.
- After a crash or a forced stop, Seeky opens and searches at once and checks the index in the background; indexing waits for the check, and the status bar says so. A damaged index is reported in **Local Files**.
- Opening the index no longer reads every cached embedding to look for stale ones.
- For contributors: a caller of the store can defer its integrity checks and run them after the open (`StoreConfig::defer_checks`, ADR-0096); a damaged full-text or vector index found that way is rebuilt by itself.
- **Index source code** and **Index text in images (OCR)** answer as soon as the choice is saved; the files are queued or removed in the background, and the last choice wins.
- **Local Files** lists your folders at once and says when they are still loading, instead of looking empty; a Settings switch shows that its change is being saved.
- Reading the indexing status no longer reads the whole index, also while Seeky indexes, so a large index answers as a small one does.
- The index is upgraded to schema v15 at the first start: nothing is indexed again, and an older version, the first build of 0.7.7 included, cannot open it afterwards. On a large index **Local Files** says "counting" until the files are counted once in the background.
- For contributors: `ChannelCoverage` and `RootCoverage` have a `counting` field, `Store::root_coverage_at_commit` is gone, and a test that writes files or vectors without the writer must have its status rows counted again (ADR-0097).
- For contributors: `Store::shutdown_within` ends the writer within a limit, and every new `WriteCommand` must say whether an exit finishes, records, or abandons it (ADR-0099).
- Turning **Index text in images (OCR)** off now asks for confirmation, as
  **Index source code** does, because it removes those entries (`SPEC-0014-R99`).

### Fixed

- **Pause** and **Resume** answer at once while another setting is loading a model, and reading the hardware details no longer freezes the window.
- A file waiting in the queue is no longer processed after its kind (source code, images) is turned off, also when it would have shared a batch with another file.
- **Exit** in the tray takes the window and the icon away at once, and Seeky
  closes in the background. The tray icon used to freeze until it had closed.
- Removing a large deleted file no longer blocks the index for many seconds:
  the cost per passage grew with the file, and Exit had to wait for it.
- **Exit** no longer waits for a long piece of indexing work: it is stopped and done again at the next start. A setting or a folder change made just before is kept, and a folder removal that was stopped is finished at the next start (ADR-0099).
- Removing large files or a whole folder no longer rewrites the search index in one long step; the index is tidied up in small steps while Seeky has nothing else to do (ADR-0098).
- Semantic indexing no longer reads every vector of the index for each batch, which took over a second on a very large index.
- Closing or losing Seeky in the middle of a very large update no longer leaves a part of it out of the semantic index.

## 0.7.6 - 2026-12-11

### Changed

- Startup paints the app shell immediately and opens the search engine behind it; the high-DF cache loads from a small validated memo instead of scanning every FTS term on each launch.
- After an idle checkpoint, a normal OS shutdown no longer forces a full database `quick_check` on the next launch; a crash or external change still does.

## 0.7.5 - 2026-12-11

### Added

- Windows: choose a named physical GPU in **Settings -> Preferences -> Performance** when the adapter-aware WebGPU pack offers at least two selectable adapters. Quit and reopen Seeky to apply the choice; Automatic remains the default.
- Linux: the WebGPU pack now lists the machine's Vulkan GPUs in the same place, using verified Vulkan device UUIDs; the Settings active-device line confirms the choice after restart.
- Exact document counts in the indexing status and per-generator progress while indexing.

### Fixed

- WebGPU starts correctly on multi-GPU systems: speed tests and diagnostics name a GPU only after Seeky verifies the device, and an explicit choice never silently falls through to another adapter.
- A saved GPU that is no longer present falls back to the CPU and stays visible for reset; a driver update keeps the saved Linux GPU and resets its calibration.
- Folder cards report live-update problems separately from index errors, and a failed watcher setup is retried.

### Removed

- Removed **Cancel indexing** from Folders. **Pause** and **Resume** remain available.
