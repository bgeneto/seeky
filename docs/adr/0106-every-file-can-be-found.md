# ADR-0106 — Every file of the index can be found

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation;
  plan `2026-12-25-search-ranking`)
- **Date:** 2026-12-26
- **Amends / Supersedes:** changes [ADR-0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md)
  decision 2 (the table of names holds every file, also one without text),
  [ADR-0081](0081-rerank-reaggregation-s6-budget-and-ocr-context.md) decision 2 (a file without text keeps its place when
  the reranker orders the documents), [ADR-0055](0055-strict-boolean-and-phrase-search.md) (quotes, `+`, `-`, `AND`, and
  `OR` read the name of the file as well as its text), [ADR-0078](0078-opt-in-standalone-image-ocr.md) decision 2 (a TIFF has all its pages, not only the
  first), and [ADR-0091](0091-extractor-recipe-versions.md) decisions 2 and 4 (a second version for files without
  text).
  The other decisions of these ADRs stay in force
- **Related:** [ADR-0058](0058-large-document-work-budgets.md) (files that are skipped keep their name),
  [ADR-0090](0090-short-document-passage-floor.md), [ADR-0105](0105-a-measurement-names-what-it-measured-and-expires.md)
  (version of the pipeline, golden files); SPEC-0002, SPEC-0006 to SPEC-0010, SPEC-0014; plan
  [`2026-12-25-search-ranking`](../plans/2026-12-25-search-ranking/plan.md), Wave 2

## Context

SPEC-0008-R8 promises that a file without text "stays findable by name". It does not. An audit of a copy of a real index
(39,768 files, 2026-12-25) found several ways in which the search hides a file that is in the index:

- **Files without text are never found.** The name search returns a file as its first passage. A picture without text, a
  protected or damaged document, or an empty file has no passage: 10,432 files, 26 % of the index. 200 searches with
  words of their names found none of them.
- **Scans hide each other.** The identity of a file is the hash of its text when the file is read. Recognized text comes
  later, and nobody writes the identity again. So 2,801 files with recognized text have the identity of the empty text, the
  search takes them for copies of one another, and a list shows one of them at most.
- **The copy shown is the first one indexed.** Equal passages are joined before equal documents. The passage with the lower
  number stays, so the rule "the newest copy is shown" (SPEC-0010-R28) never acts. In 51 % of the results with copies,
  the copy shown is not the newest one with the best path. Two *different* documents that share one page lose one of
  them for the same reason, and nothing says that a result has copies.
- **Typed filters act too late.** `ext:`, `in:`, and dates that are typed in the query remove files from the list of at most
  440 candidates. When the files that the person wants are not in it, the answer is empty (SPEC-0010-R17 asks for
  the opposite).
- **A date in the text of a question filters by it.** `ata 2024-03-15` shows only the files that were changed on that day.
  A sentence that ends in a date finds nothing.
- **`in:` works with one folder only**, and there it wants the exact case and accents. With two or more registered
  folders it never works.
- **"Today" is the day in UTC.** In Brazil, `hoje` is wrong after 21:00.
- **`-draft` does not read the name.** It even favors files with "draft" in their name.
- **One missing index stops everything.** When the vectors or the full text are not available, the search fails, although the
  other indexes could answer.
- **Some files with text are taken for files without.** The reader of RTF skips everything after a marked group such as
  `{\*\generator …}`, which Word writes near the start of every document. 26 scans in the fax compression of TIFF
  (Group 3) cannot be opened, and a PDF is refused when a few bytes stand before its signature. Of a TIFF with several
  pages, only the first is recognized: 1,242 pages of 89 files are in no index.
- **A document that a person keeps in eight folders loses half of its score,** because its text counts as a standard text that is
  "in eight documents".

Vision: a search engine that does not show a file which is there fails at its first task (P4, P6). The decisions serve P5
(names and folders in every language) and P8 (no list of types in the search).

## Decision

1. **A file is a result, with or without text.** The table of names reads the table of files, so it holds every file of the
   index. A file with passages is still represented by its first passage. A file without passages is a
   result by itself (`UnitRef::File`). It goes through the whole pipeline: filters, order, limits. It has no vector
   and no snippet. The result says that it is a file without text, and why, with the reason that indexing
   recorded. A type of file that Seeky does not index is not in the index, and is not found.
   - **Its name is the only text that it has.** The weights of today count a name little when the query is a question (0.1,
     against 3.0 for the meaning) or holds a code (0.1, against 2.0 for the words). With that weight the best name stands
     behind all 200 candidates of the meaning, and the file is hidden again. So when the name and the folders of such a file
     hold every word of the query, at least one of them in the name itself, its rank in the list of names counts a second
     time, with the highest weight that another list of this query has. Function words (`de`, `the`) do not count. A name
     with only some of the words counts as a name. The folder alone is not enough, else forty pictures of one folder would
     stand before the documents. For files with text nothing changes here: that is the work of the one score (Wave 4), which
     also takes the place of this rule.
   - **It keeps its place when the reranker orders the others.** The reranker reads text, so the file is not sent to it. The
     documents share the other places in their new order. ADR-0081 put everything that the reranker did not read
     behind the rest; that still holds for documents with text. The file carries the score of the nearest document
     before it, else of the first one after it, and its place decides, not its ID.
   - **The scores as computed decide the order, once.** The answer shows them with three decimals. Until now it also sorted
     by these rounded numbers, so two results that differed by less than 0.001 were ordered by a hash of their IDs.
2. **The identity of a file is the identity of the text that the index holds.**
   - A file without text has none. It is never joined with another file.
   - For a text that was read whole and in one piece, it is the hash of that text, as before.
   - For recognized text, and for a document that is indexed in parts or not to its end, it is made from the hashes of its
     passages and the **size of the file**. Such a text is only an approximation of the file. In the real index, half of
     the groups with the same recognized text below 60 characters were different pictures; of the longer ones, 82 of 90
     had one size.
   - When only the date of a file changes, its text stays, and so does its identity.
   - The passages of a file with recognized text are numbered in the order of its pages, also when one page is recognized
     again. Only the first passage carries the date context of its document (ADR-0077, ADR-0081). So when another passage
     becomes the first, the text in the index and the vector of both are made again, and those of no other passage. The
     same holds for the first passage when the context changes.
   - A file that is renamed or moved keeps the record of its reading: why it has no text, and that its pages wait for
     recognition. Until now both were lost with the old name.
   - An older index gets the identity of its scans, and of its documents in parts, once, in the background, from the
     passages that are stored. Nothing is recognized or embedded again. Until then the scans have no identity and are not
     joined.
3. **An index that is not available takes only its own answers away.** When the full text, the names, or the vectors are
   missing or fail, the others answer, and the result says which one did not. Only when none can answer does the search fail.
   A query with quotes, `+`, `-`, `AND`, or `OR` needs the full text to be exact: without it the result is empty and
   says so. An index that the person switched off, or that has no model on this computer, is not missing, and nothing is said.
4. **A typed filter is a filter.** It becomes the same set of files as a filter of the screen, and every index gets that
   set before it searches. Nothing is removed after the cut.
5. **The day is the day of the person.** The caller sends its distance from UTC with the search, and days, weeks, months, and
   years begin at local midnight. Without it they begin at midnight in UTC, as before. The analyzer stays a pure
   function: it reads no clock and no time zone. Known limit: one distance holds for the whole search, so a date on the other
   side of a change to summer time is wrong by one hour.
6. **A date is a filter when a word says so.**
   - `after:D` is from the start of D on, `before:D` is before the start of D, and `date:D` is within D. D is a day
     (`2024-03-15`), a month (`2024-03`), or a year (`2024`).
   - `date:D1..D2` is from the start of D1 to the **end** of D2. (Before, the last day was left out.) `D1..D2` alone means the
     same when both ends are days or months; two years alone, `1990..2000`, are text.
   - A date alone is text, like any other word. When the dates of a query exclude each other (`de ontem para hoje`), all of
     them are text.
   - `today`, `ontem`, `last week`, and the others of SPEC-0010 §5.2 stay filters.
7. **`in:` takes the name of a folder.** `in:reports` holds for every folder with that name, at any depth and under any
   registered folder, the registered folder included, without regard to case and accents. `in:reports/2024` asks for these
   folders one inside the other. When no folder has the name, the words stay text, like any filter that cannot be
   read.
8. **Quotes, `+`, `-`, `AND`, and `OR` read the name too.** A file has a word when its text, its name, or one of its folders below
   the registered folder has it as a whole word. A phrase stands in one passage, in the name, or in the name of one
   folder. So `-draft` leaves out `draft-3.docx`, and `+invoice` finds a scan that is called `invoice.jpg`.
9. **Copies are joined as documents, and nothing else is.**
   - Files with the same identity are one result, with the best score that one of them has. This happens before
     passages are compared.
   - The file shown is the one whose name fits the query best; then the newest; then the one with the better path
     (SPEC-0010-R28); then the lower ID. It is chosen among **all** files with that identity that the search may return,
     not only among those that a cut list held.
   - The result says how many other files have the same text, and names up to 20 of them.
   - Passages are joined only inside one document. Two different documents with one equal page are two results.
   - A copy that is joined to its result is not lost: a quoted phrase that it holds is found through that result.
   - The rule for repeated text (SPEC-0010-R32) counts documents with different identities. Copies count once.
   - The rule for near copies (SimHash, off by default) stays as it is.
10. **What can be read is read, and only that is read again.**
    - A TIFF has pages, like a scanned PDF: each one is recognized, and a hit names its page.
    - Each format has one list of its changes, in order, and TIFF has its own among the images. A change holds for every
      file of the format, or only for its files without text, when it makes readable what was refused before. A file is stamped
      with the number of the last change. After an update, a file with text is read again when a later change holds for every
      file, and a file without text when there is any later change. So a PDF that has its text is not touched because
      another one became readable, and no change is lost because of an earlier one.
    - RTF and TIFF change for every file: an RTF can have lost a part of its text, and the later pages of a TIFF were never read,
      also when its first page has text. PDF changes for files without text only.
    - They are read again once, in the background. A page that was recognized is not recognized again. A TIFF whose other
      pages are still to be recognized says so in the index, so they are not forgotten when recognition is off at the update.
    - A PDF with text in which single pages hold only signs keeps its text. That such a page is now recognized reaches it
      when the file changes.
11. **The order changes, so the version of the pipeline rises** and the golden files are captured again with each step that
    changes it (ADR-0105, decision 3).

## Consequences

- The table of names grows by the files without text, about a third in the real index. Budgets S1, R1, and R2 are measured
  with the plan's wave.
- `SearchHit` gets optional fields: that a hit is a file, why it has no text, and its copies. They are absent from the
  payload of every other hit, so a caller of today sees the shape that it knows. `SearchRequest` gets the optional distance from UTC.
- No schema step. After the update, every RTF and TIFF, and every PDF without text, is read again once. In the real index these
  are 654, 154, and 847 files, and 1,242 pages have to be recognized. Nothing else is read or embedded again.
- A binary of before opens the index: it finds identities that it does not compute itself, which only join or separate
  copies. What it writes afterwards has the identities that it knows, until the file is read again. The identity of the empty
  text is always taken as none.
- Someone who used `2024-03-15` alone as a filter has to write `date:2024-03-15`. The tour says so.
- More files compete for the first places. Pictures and data files with a word of the query in their name are results
  now. The measurements of the wave say what this costs the documents, and Wave 4 weighs the name anew.
- Forbidden from now on:
  - a retriever, or a step after it, that drops a file because it has no passage;
  - an identity for a file without text, or two files joined without the same identity;
  - a filter that acts after a list was cut;
  - reading the clock or the time zone in the analyzer.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Give every file without text an artificial passage with its name | The name would enter the full text and the vectors, which the architecture forbids (the name is never part of what is embedded), and every count of passages would be wrong |
| Give a file without text the usual weight of its name | It would stand behind all candidates of the meaning in two of the four kinds of query, however well its name fits |
| Always count its name like a text | A name with one of five words would pass the documents that have all five |
| Leave a file without text behind everything that the reranker read | The best name would fall to place 11 or 21 as soon as the reranker is on |
| A second list for files, beside the results | The person would have to know that the file has no text before looking for it |
| The hash of the bytes as identity | Two exports of one text would no longer be joined, every file would have to be read again, and the copies in the real index are found by their text already: the identity from the stored passages and that from the text form the same groups for all 36,762 files with native text |
| A minimum length of the recognized text instead of the size of the file | It would still join different pictures with one longer text, and separate true copies with a short one |
| Leave typed filters after the cut, and cut later | Any fixed depth is too small for a filter that few files pass |
| Read the time zone in the engine | The same query would give different lists on two computers in a test, and SPEC-0010-R18 forbids an ambient clock |
| Rules for summer time from a time-zone database | A dependency for an error of one hour at the edge of a day |
| `in:` with a path from the registered folder only | Nobody remembers under which registered folder a folder is; the screen offers that filter already |
| A date alone filters, but the list says so | The person who typed a date from a file name still sees an empty list first |
| Two version numbers for each format, chosen by hand | A change for files without text could take the number that a later change for all files needs, and that change would never reach the files |
| Raise the version of all PDFs, as ADR-0091 asks | Every PDF of every user would be read again (6,461 in the real index) for the few that were refused |
| Leave the other pages of a TIFF out, as ADR-0078 decided for its first version | The person sees page 1 as proof that the file is indexed, and never learns that the rest is not |
| Show the copy with the best score | Copies have one text and so one score: the choice would fall to the order of indexing, as today |

## Evidence

- [`evidence.md`](../plans/2026-12-25-search-ranking/evidence.md) sections 1, 2, and 5, and
  [`findings.md`](../plans/2026-12-25-search-ranking/findings.md) B1 to B15.
- 200 searches for files without text by words of their names, on the copy: none was found. With a table of all files and the
  score of Wave 4, in the lab of the plan, all 200 were in the first ten. With the weights of today this was not measured;
  the report of this wave does it.
- The groups of recognized text, the two ways to make an identity, the RTF and the TIFF files were counted on the same copy
  on 2026-12-26. Only totals are written here.

## Revert

Each decision is one step of the wave, with its own commit. The identities that were written stay valid for a binary of
before; no stored format changes. A build of before stamps files with its own versions, so they are read once more after
the next update.
