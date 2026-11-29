# 2026-11-29 — extraction: hardening (deadline, memory cap, panic isolation) and the fuzz budget

| Field | Value |
|---|---|
| Work package / spec | WP-3.5 / [SPEC-0008](../../../specs/SPEC-0008-document-extraction.md) R10-R12, §5.8, §5.9 |
| Hypothesis | Every extraction runs under a per-file wall-clock deadline, a per-extraction memory cap, and panic isolation, and every parser family has a fuzz target with a committed seed corpus whose measured throughput justifies 12 CPU-hours per family per month |
| Gate(s) | Fuzz-clean (SPEC-0008 §6.2: **0** crashes, aborts, or untyped panics), the WP-3.5 CPU-hour budget (provisional, fixed here) |
| Decision | Ship in-process extraction behind the hardened seam (confirms D-0017); fix the one parser panic the bounded run found **before** this gate can be declared met; adopt 12 CPU-hours per format family per month as the provisional budget; propose a maintainer decision on `panic = "abort"` in the release profile |
| Commit | This report's commit on `wp/3.5-hardening`; the harness, tests, and targets are in the commit before it |
| Config hash | Ranking config unchanged. Extraction limits are the SPEC-0008 §4.5 defaults (`extract.deadline_ms` 20000, `extract.memory_cap_bytes` 536870912, plus the per-format input caps) |
| Hardware tier | Not a declared T1 run: this workstation, Intel Core Ultra 7 265KF (20 logical CPUs, 64 GB RAM), Windows 10.0.26200, MSVC 19.51 toolchain, ASan-instrumented release build of the fuzz targets |

## 1. Setup

**What changed.**

1. A hardened extraction seam in `crates/seeky-engine/src/extraction.rs`:
   `GuardedExtraction` wraps any `ExtractionService` with the per-file deadline,
   the per-extraction memory cap, panic isolation, and cancellation;
   `job_error_kind` maps every `ExtractError` to the `JobErrorKind` the pipeline
   records (§4.2, §5.9); `AsBuiltExtraction` adapts the as-built text facade so
   the limits reach production today, without changing one byte of extracted
   text (the structured extractors and their golden re-capture stay WP-3.4's).
2. The fast lane now extracts through that seam
   (`crates/seeky-engine/src/indexing/lanes.rs`,
   `crates/seeky-engine/src/indexer.rs`), so a timed-out, memory-capped, or
   panicking file becomes an uncommitted `Skipped` job with the typed reason and
   the previous version of the document stays in place.
3. A conformance suite that runs the same cases against the in-process extractor
   and a fake worker transport
   (`crates/seeky-extract/tests/extraction_conformance.rs`), and nine
   `cargo-fuzz` targets with a 36-file seed corpus
   (`crates/seeky-extract/fuzz/`), inspected by
   `crates/seeky-extract/tests/fuzz_targets.rs`.

**Systems compared.** Not a quality comparison: this work package adds limits and
fuzz coverage, so there is no baseline to beat. The measured quantity is the
fuzzer's throughput, which is what the CPU-hour budget is denominated in.

**Commands** (from the workspace root; `CARGO_TARGET_DIR` points at the shared
workspace target, and the fuzz workspace keeps its own):

```powershell
cargo test --workspace
cargo test -p seeky-extract --test fuzz_targets            # corpus inspection + smoke
cargo test -p seeky-extract --test extraction_conformance  # the R11 suite
cargo test -p seeky-engine --lib extraction               # the R10 units

cd crates/seeky-extract/fuzz
cargo +nightly fuzz build                                  # nightly: libFuzzer
cargo +nightly fuzz run text -- -max_total_time=20 -rss_limit_mb=2048
```

## 2. Results

### 2.1 The deadline, the memory cap, and panic isolation (R10)

| Case | Unit test | Outcome |
|---|---|---|
| Deadline spent (fake clock advanced 30 s past a 20 s budget) | `extractor_deadline_yields_timeout_and_keeps_the_previous_version` | `Timeout { stage: Parse }`, the committed version is unchanged, `JobErrorKind::Timeout` is not transient |
| Deadline not spent (fake clock at 19 s of a 20 s budget) | same test | extraction succeeds |
| Memory cap crossed (fake gauge reports 8 MiB of growth against a 1 MiB cap) | `extractor_memory_cap_stops_extraction` | `MemoryLimit { limit_bytes }`; the same input fits under a 16 MiB cap |
| Retained bytes over the cap with no resident gauge | `extractor_retained_bytes_are_capped_without_a_gauge` | `MemoryLimit` |
| Panic in the transport | `extractor_panic_is_contained_and_typed` | `PanicContained`, and the next extraction succeeds |
| Every error variant | `every_extraction_error_maps_to_a_job_kind` | one `JobErrorKind` per variant; `Timeout`/`MemoryLimit`/`Panic` permanent, `Io`/`Cancelled` transient |
| Cancellation | `cancellation_is_typed_and_not_a_failure` | `Cancelled`, mapped to the transient `Busy` |

**How each limit is enforced.**

- **Deadline.** The request is moved to a supervised thread and the caller stops
  waiting at `ExtractLimits::deadline`; the injected `Clock` decides whether the
  budget was spent, so the unit test needs no sleep and a real clock trips at the
  budget even if the parser never returns. A thread cannot be killed — no
  in-process parser can — so a runaway parse keeps burning its own CPU until it
  returns. That residual is the evidence SPEC-0008 §7 Q2 asks for; it is bounded
  by one thread per file and does not block the lane, which moves to the next
  job.
- **Memory.** The gauge reports the process's resident bytes; the guard
  attributes the growth across one extraction to that extraction. Linux reads
  `/proc/self/status`; every other platform reports `0` ("unknown"), exactly as
  `UnknownMemory` documents for the governor, because reading the resident size
  elsewhere needs an OS call that SPEC-0001 §5.3 does not allow here. A
  platform-independent floor covers that gap: the accepted document's own bytes
  may never exceed the cap, so a parser that returns a giant document is stopped
  on every platform.
- **Panic.** `catch_unwind` at the seam maps a panic to `PanicContained`.

### 2.2 Transport-agnostic seam (R11)

| Case | Suite | Outcome |
|---|---|---|
| Valid text, empty file, binary file, broken DOCX container, oversized input, cancelled token, determinism | `extractor_conformance_passes_for_in_process_and_fake_worker` | identical observable result for `InProcessExtraction` and the fake worker transport |
| Dead transport | `worker_death_is_a_typed_error_not_a_panic` | `WorkerExited { code: 1 }`, never a panic |

The suite takes `&dyn ExtractionService` only; no case names a transport, and
`seeky-engine` reaches extraction through the same trait, so a same-binary worker
is a wiring change and not a caller change. Adopting one is still Q2's decision
on the fuzz evidence below, plus its own ADR.

### 2.3 Fuzzing (R12)

Targets and corpus: nine targets, one per parser family, covering all 22
Appendix A formats; 36 committed seeds (malformed, truncated, mislabeled, and
valid where a valid document is text).

Bounded runs, ASan-instrumented release build, `-max_total_time=20` per family,
seed corpus copied to a scratch directory so the committed corpus stays clean:

| Target | Runs | Exec/s | Coverage | Result |
|---|---:|---:|---:|---|
| `text` | 13,303 | 633 | 5,039 | clean, 20 s window |
| `markdown` | 16,388 | 780 | 4,856 | clean, 20 s window |
| `html` | 12,531 | 596 | 4,787 | clean, 20 s window |
| `office` | 1,912 | 956 | 4,117 | **parser panic** (see below) |
| `sheets` | 4,187 | 1,046 | 4,079 | **parser panic** |
| `rtf` | 88 | — | 915 | **parser panic** |
| `epub` | 5,227 | 1,306 | 4,154 | **parser panic** |
| `mail` | 3,426 | 685 | 4,939 | **parser panic** |
| `pdf` | 2,411 | 1,205 | 4,138 | **parser panic** |

A "clean" row is libFuzzer's final `DONE` counter; a panic row is its last
progress counter before the abort, so its run count is a lower bound. The raw
counters are in [`raw/fuzz-runs.jsonl`](raw/fuzz-runs.jsonl).

Every panic is the same defect, at
`crates/seeky-extract/src/formats/rtf.rs:241`, because format detection re-routes
any payload carrying the `{\rtf` signature into the RTF parser, whatever target
produced it.

**Finding F1 — the RTF parser panics on a non-ASCII control symbol.**

- Minimized input (8 bytes): `7B 5C 72 74 66 31 5C C3 A9 7D` — `{\rtf1\` then
  `é` (U+00E9) then `}`.
- Panic: `start byte index 8 is not a char boundary; it is inside 'é' (bytes
  7..9 of string)`, at `formats/rtf.rs:241` (`&rtf[start..index]`).
- Cause: the parser walks bytes but slices the decoded `&str`. A control symbol
  that is the first byte of a multi-byte character advances `index` by one byte,
  so the next scan starts inside a character.
- Reachability: a user RTF file containing `\<non-ASCII>` reaches it from a
  normal index job. `InProcessExtraction` catches the panic and returns
  `PanicContained`, which the pipeline records as `skipped: Panic` and the
  previous version stays — but the document is lost, and in a `panic = "abort"`
  build the process cannot catch it at all (F2).
- Status in this branch: **not fixed**. `crates/seeky-extract/src/formats/rtf.rs`
  is outside this work package's owned paths (WP-3.4 owns the parsers), so the
  fix is reported to the orchestrator instead of made here. The crashing input is
  deliberately **not** in the committed corpus: it would fail
  `committed_seeds_produce_typed_outcomes`, which rejects `PanicContained`. The
  fix is a one-line boundary guard (`while !rtf.is_char_boundary(index) { index
  += 1; }` before the slice, plus treating a multi-byte control symbol as text),
  followed by adding this input to `corpus/rtf/` as `malformed-utf8-control.bin`.
- Consequence for the gate: **the fuzz-clean gate is not met** until F1 is fixed
  and the corpus carries its input. SPEC-0008-R12 blocks the release on it.

**Finding F2 — `panic = "abort"` defeats panic isolation in release builds.**

SPEC-0001-R8 pins `panic = "abort"` in the release profile, so `catch_unwind`
cannot intercept a parser panic in a shipped build: the process aborts instead of
recording `skipped: Panic`. Panic isolation is therefore effective in dev and CI
(unwind) and ineffective in release, which is precisely the case R10 exists for.
Two ways out, both maintainer decisions: relax the release profile to
`panic = "unwind"` for the engine (a SPEC-0001-R8 change, so an ADR), or adopt
the same-binary worker transport whose death is already a typed
`WorkerExited`. This is the second half of the Q2 evidence.

**Bounded-run throughput → the CPU-hour budget.**

- With ASan, this host sustains 600-1,870 executions per second per family on
  small inputs; 1,000 exec/s is the conservative round number used below.
- 1 CPU-hour = 3.6 M executions at that rate; 12 CPU-hours = **43.2 M
  executions per family per month**, which is roughly four orders of magnitude
  more than the 36-seed corpus and enough to reach the deep parser states the
  seed corpus targets.

### 2.4 The budget (provisional, fixed by this report)

**12 CPU-hours per format family per month** (SPEC-0008-R12's provisional
default), allocated as:

| Run | Per family | Families | Per month (per family) |
|---|---:|---:|---:|
| PR smoke (`-max_total_time=60`, affected families only) | 1 min × ~30 PRs | 1 | 0.5 h |
| Nightly (`-max_total_time=360`) | 6 min × 30 nights | 9 | 3.0 h |
| Weekly deep run (`-max_total_time=2700`) | 45 min × 4 weeks | 9 | 3.0 h |
| Pre-release soak (`-max_total_time=19800`) | 5.5 h × 1 | 9 | 5.5 h |
| **Total** | | | **12.0 h** |

In wall-clock terms on an 8-core runner that is 84 CPU-hours/month ≈ 10.5
wall-hours/month, so the budget is a few percent of one CI machine and does not
need a separate fuzzing host. The budget is provisional under methodology §5 and
may change with a report and an ADR; the number is not a locked budget.

**CI shape the orchestrator must add** (this work package does not own
`.github/`): a `fuzz-smoke` job on `ubuntu-latest` for pull requests (60 s per
affected family, `cargo +nightly fuzz build` + `cargo +nightly fuzz run`), and a
scheduled `fuzz-soak` workflow for the night/weekly/release tranches above. The
exact YAML is in the pull request description.

**Windows note.** `cargo +nightly fuzz build` does not link on this host: the
active MSVC toolset (VS 18, 14.51) ships no AddressSanitizer runtime, and
`cargo-fuzz` adds `/include:main` to every link, which the `cdylib` target that
`pdfium-render` declares cannot satisfy. The targets do type-check
(`cargo check --bins` in `fuzz/`), and the runs above used the ASan runtime of
the VS 2022 14.44 toolset with `-Clink-arg=/FORCE:UNRESOLVED` appended to
`RUSTFLAGS`. CI must run the sanitizer build on Linux; a Windows fuzz job would
need either a provisioned ASan runtime plus a pdfium `cdylib` workaround, or
`-s none` with an uninstrumented link, and is not recommended here.

## 3. Analysis

**What this measures.** Not a quality gate: the extraction output is byte-for-byte
what it was before this work package, because the fast lane still uses the
as-built text facade. What changed is that every extraction is now bounded, and
every parser family has a fuzz target with a seed corpus.

**Threats to validity.**

- The worker transport is a **fake**: it proves the seam's contract, not IPC
  fidelity. A real same-binary worker adds serialization, startup, and a process
  to supervise, which is why Q2 stays open.
- The resident-memory gauge is process-wide, so a delta taken while another lane
  allocates can be attributed to this extraction. With a 512 MiB cap and a 1.5 GB
  R3 budget the margin is large, but the number is an upper bound, not a per-file
  measurement. A true per-extraction count needs either an allocator hook inside
  `InProcessExtraction` (WP-3.4's wiring) or an OS call audited in SPEC-0001
  §5.3; both are follow-ups.
- The fuzz runs are 20 s windows, not the budgeted tranches, and the numbers are
  from one Windows host with ASan. They are enough to fix the scale of the
  budget (hundreds to ~2,000 exec/s) and not enough to claim the gate met.
- The corpus is synthetic and deliberately unkind; it is not a corpus of real
  documents. That is the right shape for a parser fuzzer and the wrong shape for
  a fidelity claim.

**What the bounded run bought.** F1 is a real defect on real files, found in
under 20 seconds per family on a fresh corpus, and F2 turns any parser panic into
a process abort in the build users run. Both are exactly what WP-3.5 was for.

## 4. Decision and follow-ups

| Decision | Record |
|---|---|
| Keep in-process extraction behind the hardened seam; no worker transport yet | Confirms SPEC-0008 §7 Q2 / D-0017 on this evidence; a worker stays an option with its own ADR |
| Fix F1 in the RTF parser before the fuzz-clean gate is declared met | Assigned to the WP-3.4 parser owner; the input and the fix are above. SPEC-0008-R12 blocks the release until then |
| Decide `panic = "abort"` vs the worker transport for release builds (F2) | **Maintainer queue**: relaxing SPEC-0001-R8's release profile is a locked-profile change, so it needs an ADR; the worker transport is the alternative |
| Adopt 12 CPU-hours per format family per month as the provisional budget | This report; provisional per methodology §5 |
| Measure the memory cap per extraction rather than per process | Follow-up when WP-3.4's engine wiring lands `InProcessExtraction`; needs an allocator hook or an audited OS call |

Proposed records for the orchestrator (shared files):

- **Plan §15.3 WP-3.5**: requirement IDs R10-R12; evidence: this report, the
  tests above, `crates/seeky-extract/fuzz/`; remaining: F1's parser fix, the
  `panic = "abort"` decision, the PR/soak CI jobs, and the first full budgeted
  run.
- **SPEC-0008 §3**: R10 `Implemented (WP-3.5)`; R11 `Implemented (WP-3.5)`;
  R12 **stays `Open`** — the targets, the corpus, and the budget exist, but the
  gate is not met while F1 is unfixed.
- **Decision log**: the memory-gauge approximation, the 12 CPU-hour budget, and
  the F2 question.
- **`CHANGELOG.md`**: extraction now runs under a deadline, a memory cap, and
  panic isolation; fuzz targets and a provisional budget exist.
- **Audit**: none of the conformance findings this closes; F1 is a new finding to
  add when it is fixed.

## 5. Reproduction

1. `cargo test --workspace` — the R10 units, the R11 conformance suite, and the
   corpus inspection/smoke run hardware-free and take under a second.
2. `cd crates/seeky-extract/fuzz && cargo +nightly fuzz build` — Linux CI. On
   Windows, see the note in §2.4; the targets type-check with `cargo check
   --bins`.
3. `cargo +nightly fuzz run rtf -- -max_total_time=20` — reaches F1 within a
   second. To reproduce F1 deterministically without a fuzzer, write
   `{\rtf1\` + U+00E9 + `}` to a file and extract it as `Rtf`: the service
   returns `PanicContained` in a unwind build.
4. The budget arithmetic in §2.4 is a table of multiplication, not a measurement:
   `0.5 + 3 + 3 + 5.5 = 12.0` CPU-hours per family per month, and
   `12 h × 3,600 s × 1,000 exec/s ≈ 43.2 M` executions at the conservative rate
   the runs above justify.

Artifacts not committed: the libFuzzer corpus expansions and the crash inputs of
the 20 s windows (a scratch directory under the session's temp space). The
committed seed corpus is the reviewed starting point, and F1's eight bytes are
quoted above rather than committed, because a committed panic seed would fail the
suite until the parser is fixed.
