# Soak runbook (WP-8.2)

Evidence for WP-8.2: the two-speed indexer and the store stay consistent and
bounded over a long run. Nothing here is a locked budget; a miss is reported as
a miss.

Requirements in play: SPEC-0007-R42 (a removal leaves every index), SPEC-0006-R16
(a consistent store after the run), SPEC-0007 R27–R30 (reconcile and idle
behaviour).

There are two runs, and they answer different questions.

## 1. The accelerated harness (committed, deterministic)

```powershell
$env:SEEKY_SOAK_MINUTES = "4320"          # 72 simulated hours; the maximum
cargo test -p seeky-engine --test soak_watcher_churn `
  watcher_churn_soak_keeps_the_store_consistent -- --test-threads=1
```

One simulated minute is one cycle of five deterministic watcher changes (create,
modify, rename, remove, and a duplicate the watcher must coalesce). Each cycle
waits for the scheduler to drain by observing idle lanes, never by sleeping. At
every minute it asserts that the lexical index's distinct file names equal the
live set, that the removed marker has no hit, that no lane failed, and that
search still serves; after shutdown it reopens the store, reconciles, and
re-checks the live set. A given seed and duration reproduce a failure at the same
cycle number.

The last committed run is
[`results/2026-11-30-h1-soak/report.md`](results/2026-11-30-h1-soak/report.md)
(4,320 cycles, 21,600 events, pass after the removal fix).

**What it does not prove:** wall-clock behaviour — real idle maintenance, WAL and
`seeky.db` growth over days, memory drift, OS scheduling and antivirus
interference, and the app and shell staying responsive for 72 hours. That is the
second run.

## 2. The wall-clock 72-hour run (needs a quiet window)

Takes 72 real hours of one machine. Start it only when no lane is benchmarking:
another process on the same disks invalidates both runs.

**Prepare**

1. Free disk: at least 30 GB on the drive holding the data directory and the
   corpus copy.
2. A disposable corpus: copy a real tree (for example `sdc-s`, 10,000 files) to a
   scratch path. Never point the soak at a folder you need, and never at the
   bench inputs under `%LOCALAPPDATA%\seeky-dev` (publish-*, wp17m, llm, datasets).
3. A data directory of its own (`<scratch>\soak-data`), so the run never touches
   your normal profile.
4. A churn driver: a script that, every 60 s, creates one file, modifies one,
   renames one, removes one, and re-submits one duplicate change. Keep its log.

**Run**

1. Start the app (or the engine binary) against `<scratch>\soak-data` with the
   corpus copy as its only root, and start the churn driver.
2. Every 5 minutes, append one line to `soak-samples.csv`:
   `timestamp,minutes,rss_mb,wal_bytes,db_bytes,threads,search_p95_ms,lane_pending,lane_in_flight,errors`.
   Take the RSS and lane figures from the process and the engine's status, the
   search figure from the app (or a scripted query), and the file sizes from the
   data directory.
3. Keep the app's tracing output. A line containing `error` or `panic` is a
   finding, not noise.

**At 72 hours**

1. Stop the churn driver, then the app, and let the shutdown checkpoint the WAL.
2. Reopen the same data directory, run a reconcile, and check that the live set
   equals the corpus on disk, that a path removed in the first hour has no row
   and no search hit, and that search still serves.
3. Record the final `seeky.db`, `-wal`, and `-shm` sizes and the peak RSS.

**Pass criteria**

- No panic, no lost file row, no resurrected removed path, and a consistent store
  after the reopen.
- `seeky.db-wal` stays bounded (it must checkpoint, not grow for 72 hours).
- RSS is flat within the noise the samples show; state the slope, do not round it
  to zero.
- Search keeps serving throughout; report its p95 with its sample count, and do
  not turn it into a budget claim.

**Write it up**

`docs/benchmarks/results/<date>-soak-wallclock/report.md` from
[`_report-template.md`](_report-template.md): what ran, host, corpus, duration,
the sample table or its committed CSV, the pass/fail per criterion above, and any
miss stated as a miss with the number that missed. Link it from the WP-8.2 row in
plan §15.3 and from the PERF QUEUE entry when it finishes.

## Where this sits

WP-8.2 is In progress until the wall-clock run is committed. The accelerated run
is green and committed; the 72-hour run is queued in plan §16 (PERF QUEUE) and is
the only thing left.
