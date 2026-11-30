# 2026-11-30 — SPEC-0008-R12 fuzz CPU-hour budget

| Field | Value |
|---|---|
| Work package / spec | WP-3.5, WP-8.4 / SPEC-0008-R12 |
| Area | scheduled `Fuzz soak` CPU-hours (not a quality or latency gate) |
| Hypothesis | The scheduled soak has consumed 12 CPU-hours per format family for November 2026 |
| Gate | Fuzz-clean at 12 CPU-hours per family per month (provisional, [WP-3.5 report](../2026-11-29-extraction-hardening/report.md) §2.4) |
| Decision | **Not met.** One nightly run, 0.100278 CPU-hours per family (0.84% of 12 h). R12 stays Open |
| Evidence | GitHub Actions run [46430144448](https://github.com/bgeneto/seeky/actions/runs/46430144448) |
| Queried | 2026-11-30, read-only `gh run list` / `gh run view`. No fuzz target was re-run |

## 1. What was counted

`gh run list --workflow fuzz-soak.yml --limit 100` returns one run. There is
no second page of runs: the workflow file reached `main` on 2026-11-29
(`166348f`, after that day's 04:17 UTC Sunday cron), so November has no weekly
soak and no `workflow_dispatch`. The only run is the weekday nightly.

| Field | Value |
|---|---|
| Run ID | `46430144448` |
| Event | `schedule` |
| Job | `141887412425`, name `Fuzz soak (nightly)` |
| Conclusion | `success` |
| Head | `main` @ `dd963c2465e681e0c589b9da6805aaeb8d6f93cc` |
| Created / updated | 2026-11-30T13:36:44Z / 2026-11-30T14:33:42Z |
| Soak step | 2026-11-30T13:39:27Z – 2026-11-30T14:33:39Z (54 min 12 s) |
| Requested budget | `-max_total_time=360` (weekday branch of `fuzz-soak.yml`; the job name is `nightly`, so the Sunday 2700 s branch did not run) |
| Upload crash artifacts | skipped, because the job succeeded |

Each family is one `cargo +nightly fuzz run` process. The command passes no
`-jobs` and no `-workers`. The log has one `INFO: Seed` line per family and
libFuzzer's own `Done <N> runs in 361 second(s)` line. One process, one
thread, so CPU seconds equal those 361 seconds. Build time is not fuzz CPU
time and is not counted. The 361 s is libFuzzer's reported runtime for a
360 s `-max_total_time` (it stops on the next iteration past the cap).

The local 100 s session in
[`h1-security-review.md`](../../../validation/h1-security-review.md) §1 is not
a scheduled run and is not in this sum. PR `fuzz-smoke` is a different
workflow and is not in this sum either.

## 2. CPU-hours

Arithmetic, per family, for run `46430144448`:

```text
CPU-hours = 361 / 3600 = 0.1002777... = 0.100278
share of 12 h = 361 / 43200 = 0.00835648 = 0.8356%
```

Nine families × 361 s = 3,249 s = 0.9025 CPU-hours across the matrix, which
is the same 0.8356% of the 108 CPU-hour nine-family month.

| Family | Seconds | CPU-hours | Executions | exec/s | RSS at DONE (MB) | Result |
|---|---:|---:|---:|---:|---:|---|
| `text` | 361 | 0.100278 | 1,551,712 | 4,298 | 513 | clean |
| `markdown` | 361 | 0.100278 | 1,884,449 | 5,220 | 542 | clean |
| `html` | 361 | 0.100278 | 1,878,061 | 5,202 | 548 | clean |
| `office` | 361 | 0.100278 | 1,702,611 | 4,716 | 554 | clean |
| `sheets` | 361 | 0.100278 | 1,798,014 | 4,980 | 553 | clean |
| `rtf` | 361 | 0.100278 | 1,710,111 | 4,737 | 543 | clean |
| `epub` | 361 | 0.100278 | 1,847,693 | 5,118 | 552 | clean |
| `mail` | 361 | 0.100278 | 2,057,769 | 5,700 | 549 | clean |
| `pdf` | 361 | 0.100278 | 1,838,123 | 5,091 | 560 | clean |
| **Per family** | **361** | **0.100278** | — | — | — | **0.84% of 12 h** |
| **All nine** | **3,249** | **0.9025** | **16,268,543** | — | — | **short of budget** |

RSS is the `rss:` field on libFuzzer's final `DONE` status line. The workflow
does not pass `-print_final_stats`, so this is not a separate peak counter.
`pdf` ran as the committed target does in CI (no separate PDFium override is
set by `fuzz-soak.yml`).

## 3. Crashes

None. The log has no AddressSanitizer report, no `SUMMARY:`, no
`Test unit written to`, no panic, and no out-of-memory stop. The only `ERROR:`
substring is a format string inside the `install-action` installer script, not
a fuzzer failure. Every family printed `Done <N> runs in 361 second(s)` and
the process exited 0.

Crash artifact path: **none**. `actions/upload-artifact` was skipped. libFuzzer
was started with an `-artifact_prefix` under the job's fuzz directory; no
crash file was written there.

## 4. What this does not close

SPEC-0008-R12 stays **Open**. The provisional month is 12 CPU-hours per family
(0.5 h PR smoke + 3 h nightly + 3 h weekly + 5.5 h pre-release). This record
is the first scheduled nightly tranche only. Reaching the budget needs the
remaining nightly, weekly, and pre-release runs. This lane did not change
`.github/workflows/fuzz-soak.yml` and did not start another fuzz process.
