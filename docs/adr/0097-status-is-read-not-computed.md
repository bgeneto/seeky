# ADR-0097 — Index status is read from rows the writer keeps, not computed on demand

- **Status:** Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23,
  ADR-0029; plan `2026-12-22-large-index-responsiveness`)
- **Date:** 2026-12-23
- **Related:** [ADR-0096](0096-background-store-verification.md) (decision 3 superseded in part here), [ADR-0066](0066-compact-sqlite-v11-storage.md), [ADR-0058](0058-large-document-work-budgets.md) (reasons of a partial file), [ADR-0075](0075-code-semantic-distillation.md) (complete code files), SPEC-0006 R60, R61 and R63 to R65, SPEC-0007 R14, SPEC-0013 R19, SPEC-0014 R32, R36 and R101, SPEC-0017 R10, budget R7

## Context

The status a user looks at (how much is embedded, which files are partial or
were skipped, how many documents there are) is computed from the passages and
the vector entries each time it is asked for. On a synthetic store of 133,170
files and 4,588,446 passages, on a fast machine with a warm cache
([baseline](../benchmarks/results/2026-12-23-large-index-baseline/report.md)):

| Read | Time | Grows with |
|---|---:|---|
| `coverage` (per generation) | 4.6 s | passages |
| `root_coverage` (per folder) | 2.1 s | passages |
| `counts` | 155 ms | passages |
| `job_counts` | 20 to 30 ms | jobs |

The engine caches the first two by commit sequence. While it indexes, each
commit makes the cached value stale, so the interface, which asks every two
seconds, keeps a processor core and the file cache busy with the same scan, and
the callers queue behind one another. ADR-0096 moved this work off the path to
the first window, not out of the product.

The writer also counts everything itself: each committed OCR result runs three
full `COUNT(*)` scans inside the writer, about 155 ms at this size.

## Decision

1. **The store keeps one row per file and live generation, and their sum per
   folder; status reads only those.** Schema v15 adds:

   ```sql
   CREATE TABLE file_semantic (
     generation_id INTEGER NOT NULL, root_id TEXT NOT NULL, file_id INTEGER NOT NULL,
     passages INTEGER NOT NULL, embedded INTEGER NOT NULL, complete INTEGER NOT NULL,
     partial_reason TEXT, skip_reason TEXT,
     PRIMARY KEY (generation_id, root_id, file_id)
   ) WITHOUT ROWID;
   CREATE TABLE root_semantic (
     generation_id INTEGER NOT NULL, root_id TEXT NOT NULL,
     files INTEGER NOT NULL, passages INTEGER NOT NULL,
     embedded INTEGER NOT NULL, complete INTEGER NOT NULL,
     PRIMARY KEY (generation_id, root_id)
   ) WITHOUT ROWID;
   ```

   `complete` and the two reasons have the meaning they have today: a source
   file whose semantic job is done is complete without a vector for each passage
   (ADR-0075), and a file counts once under its strongest reason (ADR-0058). A
   file with neither a passage nor a reason has no row. One function writes the
   rows; it reads the row that it replaces and adds the difference to the sum, so
   the sum is that of the rows even where a row is wrong.
2. **The writer changes a row in the transaction that changes what it says.**
   A command that touches a file's passages, vectors, jobs, extraction coverage,
   OCR result, or place in the tree recomputes the file's row from the stored
   data. There are two shortcuts. A batch of embeddings adds, for each live
   generation that holds the vector index, the passages of its chunking that had
   no vector there before: counting a file again for each of its batches would
   cost the square of its length. A change of a job, a name, or the extraction
   coverage keeps the two counts. Both evaluate `complete` and the reasons
   again. A read therefore sees counts that belong to
   the commit it reads, exact as before.
3. **The rows are only for status.** What to embed next, and whether a generation
   may be promoted, is still decided from the passages and vectors themselves.
   An error in a row can show a wrong percentage; it cannot leave a file out of
   the index. The table is derived data and may be dropped and counted again.
4. **The totals of files, passages, and vectors are kept in `store_meta`**, in
   the same transactions. An OCR commit reports exact differences instead of
   counting everything. An upgraded store counts them once, as the first commit
   of each session did until now; until then, `counts` counts at each call, as
   before. Whatever removes rows without going through a command (the collection
   and the pruning that an open runs) drops the totals, so that they are counted
   again.
5. **A generation without complete rows is counted in the background, and says
   so.** `generations.counted_through` holds the last file counted, and NULL once
   all are. The writer counts in short steps of its own, while no command waits
   and, under a constant load, a few times per second. A step ends after about
   20 ms, commits, and gives the writer at least as long a pause. A kill loses
   one step at most. Until the end, coverage carries `counting` and no numbers:
   not an estimate, not the part counted so far. A new generation is counted the
   same way. The first step runs in the transaction that needs it, so a small
   index is never seen counting. A step is not a commit for readers: it does not
   advance the commit sequence.
6. **The upgrade to v15 does not hold back the window.** After a clean stop of
   the previous version, whose stamp is accepted, the open creates the empty
   tables; if that fails, because the disk is full for example, the store opens at
   v14 instead of failing. After an unclean stop, where ADR-0096 defers the
   page check, the store opens at v14 and reports `counting`; the writer
   upgrades it in the background once the page check has passed. A failed upgrade
   or counting step is tried again after 30 seconds. The rule that a
   migration never runs on unchecked pages stands. What this supersedes is the
   second sentence of ADR-0096 decision 3, and only for a store at v14: an older
   store is still checked and migrated before the open returns.
7. **The engine keeps no copy of these reads.** The caches by commit sequence
   and their locks go: a read that costs milliseconds needs none.
8. **The rows carry a version.** `store_meta` records the version of the rules
   that made the rows. A build with other rules, for example another list of
   source-code extensions, treats the rows and the totals as missing and counts
   again. This is
   also how a wrong row is repaired for every user at once.
9. **Budget R7:** one status read, coverage included, takes p95 ≤ 50 ms at
   4.6 million passages and 133,000 files while the store is being written, on T1
   as every budget. R5 is also measured on that store.

## Consequences

- The cost of a status read follows the number of files and jobs, never the
  number of passages.
- Each file commit writes one more small row, each embedding batch updates one
  row per file, and both update the sum of the folder. The report gives the cost
  in the writer.
- An older build cannot open the index after the upgrade (`SchemaTooNew`), as
  with each schema step. Going back means indexing again.
- For seconds after the first start of the new version, the interface shows
  "counting" where the percentage was. Search and indexing are not affected.
- Whoever adds a command that writes to `passages`, `vector_entries`, `jobs`,
  `file_coverage`, or `ocr_files` must also name the files it touched. A
  property test compares the rows with a full count after random sequences of
  commands, and is the guard for this rule.
- `counting` is an added field of the per-generation and per-folder coverage.
  A reader that ignores it sees zero counts and a coverage of `0.0`. The interface
  takes a total of zero for a folder with nothing to embed, so it must learn the
  field before the engine sends it.
- While counting, the number of files with extraction issues is not known either,
  and the diagnostics say "counting" and report no rate for that interval.
- Forbidden from here on: a status read that scans `passages` or
  `vector_entries`. A test counts the steps of the database engine at two sizes
  and fails if they grow.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Only the counters per folder | One wrong difference stays wrong for ever. A row per file is corrected by the next change to that file, and the sum with it |
| Only the rows per file, summed at each read | 48 ms for one status read at the size of R7, with nothing else running: see Evidence |
| SQLite triggers on the five tables | Run once per passage and per vector on the hottest writes, and hide the rule from the code that must respect it |
| Show the last known value and recompute in the background | The numbers lag, and the scan still competes with the lanes |
| Compute the reasons at read time from the jobs and the extraction coverage | One lookup in three tables per skipped or partial file: see Evidence |
| Show the part counted so far | A percentage that jumps while nothing is indexed reads as an error |
| Count everything inside the migration | Holds the window for the time of a full scan, which ADR-0096 removed |

## Evidence

- Baseline before this decision:
  [report](../benchmarks/results/2026-12-23-large-index-baseline/report.md).
- Version 0.7.7 on a second synthetic store of the same shape, in which one file
  in twelve is partial and 26,631 more were skipped, read while the writer
  indexes and embeds files one after the other: one status read takes 9.2 s at
  the median and 10.2 s at p95 (7 reads). The writer alone commits 47.0 ± 2.5
  files per second.
- On that store the breakdown of the partial files alone takes 88 ms, and that of
  the skipped files 80 ms (warm cache, nothing else running). Each is over the
  budget by itself, so the row holds both reasons.
- A prototype of the tables on that store: summing the 159,801 rows takes 17 ms
  for the coverage of the generation and 15 ms for that of the folders, and
  counting the 292,971 jobs from an index 12 ms. The breakdowns take 2 ms.
- After this decision:
  [report](../benchmarks/results/2026-12-23-large-index-wave-3/report.md). One
  status read while the writer commits takes 29 to 49 ms at p95 in three runs. The
  rate of the writer is a tie with 0.7.7, measured in turn on the same day.
