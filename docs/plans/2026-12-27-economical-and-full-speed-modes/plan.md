# An economical default and a full speed that is fast

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer, in chat, 2026-12-27 (with the recommended answers to Q1 and Q2; see D1 and D2)
- **Updated:** 2026-12-28
- **Branch:** plan/2026-12-27-economical-and-full-speed-modes
- **Records:** ADR-0125 (the modes), ADR-0126 (the measure of I3), ADR-0127 (the time for a file), ADR-0132 (the wait after a search), SPEC-0001 (§5.3), SPEC-0003 (the CLI), SPEC-0005 (the row of I3), SPEC-0006 (R83, §5.1), SPEC-0007 (R2, R3, R4, R6, R32, R56, R77, R78, §4.3, §4.7, §5.8), SPEC-0008 (R10), SPEC-0009 (R22), SPEC-0012 (R8, R9, R56, R71), SPEC-0014 (R83), SPEC-0017 (R18)

## Current state

- **Next:** nothing in this plan. The [final report](../../benchmarks/results/2026-12-28-two-speeds/report.md) has every target: S5 is met for the first time,
  and three targets are missed (the power of the default for text and scans, full speed with the card for mixed files and scans, full speed on the
  processor for scans; D12). Three checks on other computers wait in the [maintainer queue](../maintainer-queue.md) ([script](other-computers.md)).
  Waves 1 to 3 are in `main`; Waves 4 and 5 are on the branch and wait for the merge.
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-store -p seeky-engine -p seeky-bench`
- **Notes for the next agent:**
  - Line numbers in this plan are those of `f6633d09`.
  - `SessionSpec.intra_op_threads` is the CPU budget of the workload. Only `thread_settings` (`crates/seeky-infer/src/session.rs`) turns it into what a real
    session gets. Keep it so: the CPU sessions that stand in for the card, and the comparison of R67, read the budget from the same spec.
  - The image model has one session for searches and for indexing, with the settings of a search. It still spins while it indexes pictures. S3.1 must
    look at it if a visual pack exists by then.
  - S5.1 uses `tools/seeky-bench/scripts/modes.py` with a release build of `seeky-bench` and a list of cases. Its limit of 60 W at rest rejects every run
    while another program builds. `--work engine` measures the modes of the product as they are; `--work text` and `ocr` measure a candidate (D5).
  - On a processor with one class `modes` reports the power but not the clock that the table of the checks promises. The desktop here cannot show whether
    that is needed. Decide it when S5.2 has such a computer.
  - `seeky-bench modes --work engine --stages` says what each thread did with its time (S4.2). `index.extract` on a lane is its wait for the thread of the
    parser, `index.fast.commit` contains the wait for the store, and `store.write_batch` is the time in which the store writes. No span names the wait for a search.
  - Measure with no build running on the machine. The first attempts of this plan were lost to builds of other agents. With a quiet machine, 24 cases with
    3 accepted runs each took 15 minutes, and the 12 runs of S5 took 5.
  - S3.4: the sample of the thread that asks is right for 4 to 8 threads, and says too much for 16 (report, section 3). Use it for the default mode only.
  - To test the application itself: build it with an identifier of its own, choose WebGPU, and give it scans. With the automatic choice and no speed test
    both modes run on the CPU, so nothing changes its processor (the first run of Wave 3 showed only that).
  - The amendments of Wave 3 are reviewed and accepted: SPEC-0007 v0.40, SPEC-0008 v0.30, SPEC-0009 v0.18, SPEC-0012 v0.21, ADR-0127.
  - Full speed does not name the performance cores with CPU Sets: it asks for high quality of service, and Windows fills these cores first. S5.1 reports the
    share. The measurement of SPEC-0012-R5 when a model is first loaded has no caller in the product; only the speed test measures.

## Context and goal

The maintainer sees no difference between the default mode and full speed. The goal they set: the default should use much less energy, CPU, and
GPU, and full speed should make real use of the CPU and the GPU. On a hybrid processor the default should run on the efficient cores and full speed on
the performance cores, and the solution should check where Windows really puts the work.

**Measured on 2026-12-27** on one desktop (24 cores: 8 performance, 16 efficient; RTX 3090; Windows 11). Method, all runs, and limits:
[measurements.md](measurements.md). These numbers justify the plan; they are not a benchmark report. Whole engine, same files in both modes:

| | Default | Full speed |
|---|---|---|
| With the GPU, 2,703 files | 39.1 s | 38.2 s, 37.7 s |
| Card, mean power | 101 W | 98 W |
| Processor time | 215 s | 274 s, 267 s |
| CPU only, 901 files | 13.1 s, 13.8 s | **21.5 s, 32.1 s** |
| Processor time | 148 s, 159 s | 465 s, 586 s |

**Why there is no difference:**

| # | Finding | Where |
|---|---|---|
| F1 | The CPU-share cap has no caller outside tests. R32 is marked Implemented | `CpuShare`, `crates/seeky-engine/src/indexing/governor.rs:920` |
| F2 | No code lowers a thread priority or asks for efficient cores. R2 and R3 are marked Implemented; the test `full_speed_raises_thread_priority_and_batch_bounds` checks no priority | `crates/seeky-engine/tests/two_speed.rs:1827` |
| F3 | With the WebGPU pack the default mode uses the dedicated card (ADR-0053 decision 8), and an explicit WebGPU choice uses it whatever the switch says | `indexing_accelerator_allowed`, `crates/seeky-engine/src/engine.rs:1836` |
| F4 | Full speed asks for 4 times the batch, and `inference_hint` cuts both modes to the same 128 passages (GPU) or 32 (CPU). The [batch sweep](../../benchmarks/results/2026-12-01-batch-sweep/report.md) found no gain above 128 | `crates/seeky-engine/src/indexing/lanes.rs:1416` |
| F5 | Two OCR pages at a time in full speed: `effective_concurrency()` has no caller outside tests | `crates/seeky-engine/src/indexing/ocr.rs:742` |
| F6 | What is left is twice the threads: one per logical processor. On the CPU that is slower, because they all spin (F8) | `GovernorStatus::hint`, `crates/seeky-core/src/indexing.rs:859` |
| F7 | `physical_cores()` returns logical processors, in two places | `crates/seeky-core/src/infer.rs:757`, `crates/seeky-infer/src/provider/probe.rs:73` |
| F8 | ONNX Runtime threads spin while they wait. With the GPU, about 11 cores do nothing but wait: one thread gives the same speed with 0.2 cores | `crates/seeky-infer/src/session.rs:308` |
| F9 | Each lane has one worker, so the card waits for text and pages: it draws about 100 W in the engine and 230 W when it is fed | `start_threads`, `crates/seeky-engine/src/indexing/scheduler.rs:589` |

**What the cores do** (text model only; one to three runs each, no spinning unless it says so):

| Threads and request | Passages/s | Busy cores: performance / efficient | Processor above idle | Energy per 1,000 passages |
|---|---:|---:|---:|---:|
| 12, spinning, no request (default today) | 65 to 70 | 6.4 / 5.1 | 105 to 118 W | 1,540 to 1,770 J |
| 24, spinning, no request (full speed today) | 58 to 67 | 1.1 / 9.4 (noisy) | 97 to 122 W | 1,650 to 1,810 J |
| 12, no request | 71 | not recorded | 88 W | 1,240 J |
| 8, performance cores | 63 | 6.3 / 1.2 | 113 W | 1,790 J |
| 12, EcoQoS | 58 to 60 | not recorded | 74 to 80 W | 1,270 to 1,340 J |
| 8, EcoQoS | 45 | 0 / 6.1 | no valid run | no valid run |
| 4, EcoQoS | 29 to 30 | 0.2 / 3.1 | 29 to 30 W | 970 to 1,040 J |

So Windows mixes the cores today in both modes. EcoQoS alone moves the work to the efficient cores. Four of them do about 45 % of the work per second for
about a quarter of the power, and about 40 % less energy for each passage. Eight performance cores are nearly as fast as 12 mixed ones.

**The card has no economical setting.** It draws 26 W at rest and about 107 W with 27 % use. Pauses between batches make it worse: at half the time at
work, each passage costs twice the energy. So the default leaves the card alone; it does not use it a little.

**Done means:** the targets below hold in a committed report, and Diagnostics shows on which cores the work ran.

| Target | Default | Full speed |
|---|---|---|
| Power above idle, CPU only | at most 40 % of today's default | no limit |
| Energy per 1,000 passages | not above today's default | reported |
| Dedicated card | within 3 W of idle for the whole run | used, if it is the fastest |
| Hybrid processor | at least 80 % of the indexing time on efficient cores | performance cores first |
| Time | reported | never slower than today's default; at least 2 times the new default on the CPU, and at least 1.3 times today's default with the GPU |
| S5 | not above today; the budget is 1.5 and was 5.6 in [Wave 6](../../benchmarks/results/2026-12-26-search-wave-6/report.md) | not above today |

S2.6 may change a target only with the numbers of S2.5 beside it.

## Scope and non-scope

- In scope: threads, cores, and priority of all indexing work; which processor each mode may use; the work that full speed does in parallel; the
  check of the placement; the measuring tool.
- Not in scope:
  - A new mode, a slider, or a setting for the number of threads. Two modes that differ are enough (ADR-0012).
  - Placement on Linux and macOS. Both get the thread counts, the rule on the card, and the end of the spinning. macOS has quality-of-service classes
    and Linux has affinity, but nobody can check them here. A later plan does that; the code has one place for it.
  - The models, the batch size on the CPU, and the format of the index. No vector changes, and nothing is indexed again.
  - Search threads. They keep today's settings in both modes.

## Approach and rejected alternatives

### One thread plan for each mode

A pure function in `seeky-core` decides, and everything else obeys it:

```text
thread_plan(topology, mode, processor) -> { threads, cores: Efficient | Performance | Any, quality: Eco | High, spin: false }
```

`CpuTopology` lists the cores with the **efficiency class that Windows reports** (`GetSystemCpuSetInformation`). The code never looks at the brand or
the model name, and never guesses from the position: on the measured processor the performance cores are 0, 1, 10 to 13, 22, and 23.

| Processor | Default | Full speed |
|---|---|---|
| Two or more classes (Intel hybrid, AMD with compact cores if Windows reports them so) | A few threads on efficient cores (4 is the first candidate) | High quality of service: Windows fills the performance cores first. S2.5 decides whether efficient cores join |
| One class (most AMD, older Intel) | The same few threads, at most half of the physical cores, with EcoQoS: the same cores at a lower clock | One thread per physical core, high quality of service |
| Unknown | As one class, from the logical count | As one class |
| Any, work on the GPU | Does not happen on a dedicated card | One thread, no spinning |

### How a thread gets its place

1. **EcoQoS first** (`SetThreadInformation`, `ThreadPowerThrottling`). On Windows 11 it moves a thread to efficient cores and also lowers the clock, so
   one call covers hybrid processors and AMD. In the measurements it was enough: no measurable time on performance cores.
2. **CPU Sets as a fallback** (`SetThreadSelectedCpuSets`), only when the check below finds the work on performance cores, for example on Windows 10.
3. **Full speed says "high" explicitly.** Without it Windows may treat the threads of a minimized window as background work.
4. **Priority below normal** in the default mode, never idle: an idle thread that holds a lock could stop a search.

ONNX Runtime creates its own threads. `ort` 2.0.0-rc.15 has `with_thread_manager` for a session, so each indexing session creates them through our
code, which sets the place before the first work. The thread of a lane also computes, so it gets the same plan. The change of mode already rebuilds the
indexing sessions (SPEC-0012-R56), so new threads get the new plan by themselves. Search sessions, the store writer, and the interface are never
touched.

### The check: where did Windows put it?

Asking is not enough, because Windows decides. There are three checks:

| Where | How | What it does |
|---|---|---|
| CI, every machine | `thread_plan` with made-up processors: hybrid, three classes, AMD with one class, 2 cores, unknown | Proves the decision |
| `seeky-bench modes`, and a `hw-tests` test | Runs real batches in both modes and reads the busy time of every logical processor before and after | Reports the share of each class. On a processor with one class it reports the clock and the power instead |
| The running application | After each batch the lane reads its processor number (`GetCurrentProcessorNumberEx`, no wait and no timer) and counts it by class | If fewer than 80 % of the first 64 samples of the default mode are on efficient cores, it adds CPU Sets, once per session, and logs it. Diagnostics and the minute record show the share |

The lane stands for the threads of the runtime, because all have the same plan and Windows has no call that says where another thread last ran. S2.5
compares the two readings.

### The default leaves the dedicated card alone

This goes back to ADR-0025 item 3 and supersedes ADR-0053 decision 8. `providers.use_gpu_for_background_indexing` becomes `false` by default. Who turned
it on keeps it. An integrated GPU stays under the measured rule of `Auto`. For OCR the same rule holds, but S2.5 measures it first (see Risks).

### Full speed does more at the same time

More threads help large batches (about a quarter more passages per second with 24 threads than with 12, once they do not spin), but not the whole
engine: after Wave 1 it keeps only about 4 of 24 cores busy with small files, in both modes. What helps there is to prepare the next work while the
current one runs. S4.2 takes the time apart first; then, in this order and only where S4.2 shows a wait:

1. The semantic lane reads and prepares the next window while the model runs.
2. OCR draws the next page while the current one is read (R22 already allows two).
3. The fast lane extracts several files at a time, with one writer, the same order of priority, and the memory rules of R31 and R50.

The larger batch of full speed leaves the rules: it never had an effect, and the sweep shows that it would have none.

### Rejected

| Option | Why not |
|---|---|
| Connect `CpuShare` as it is | Work and pause at full clock is the expensive way to be slow. Fewer threads on efficient cores spend less for the same work. The type goes |
| Use the card in the default mode with pauses | Twice the energy per passage at half the time (measured) |
| Affinity masks | They forbid, also when the allowed cores are busy, and they work badly above 64 processors. CPU Sets express a preference |
| EcoQoS for the whole process | It would slow down searches and the interface |
| Lists of processor models, or "Intel means hybrid" | Wrong with the next model. AMD has processors with compact cores too |
| Full speed on performance cores only | On processors with 2 performance cores it would be slower than the default. "Performance first" does what is wanted everywhere |

### Compatibility

- An old settings file loads. A stored value of the switch stays; without one, the default mode stops using a dedicated card. The changelog says so.
- `GovernorHint` and `GovernorCeilings` change (`cpu_share_percent` goes). An old payload with the field still loads. No Tauri command changes.
- The records of the speed test stay valid, and their key does not change. A new speed test measures the CPU with the plan of full speed (SPEC-0012-R71).

## Waves

### Wave 1 — Stop the waste that no mode needs

No rule changes here. It can ship alone.

- [x] S1.1 A session on an accelerator gets one thread; the CPU sessions that stand in for it or are compared with it (R67) keep the thread count of the CPU
- [x] S1.2 Indexing sessions do not spin (`with_intra_op_spinning(false)`); search sessions stay as they are
- [-] S1.3 Full speed never asks for more threads than the default until S4.1 — dropped: without spinning, more threads are faster (D4)

**Acceptance:** with the GPU, the same passages per second as before (within the spread of 3 runs) and less than 1 core of processor time during
inference, for text and for OCR. On the CPU, full speed is not slower than the default.
**Tests:** `accelerator_session_runs_on_one_thread`, `cpu_stand_in_keeps_the_cpu_threads`, `pace_compares_with_the_cpu_threads`
(`// SPEC-0012-R67`), `indexing_session_does_not_spin`, `query_session_is_unchanged`.

### Wave 2 — Know the processor, place a thread, measure, decide

- [x] S2.1 `CpuTopology` in `seeky-core`; the reader for Windows in `seeky-infer`; the real number of physical cores in the hardware profile (F7)
- [x] S2.2 `thread_plan` with its table of made-up processors, not connected yet
- [x] S2.3 Place a thread (EcoQoS, high, CPU Sets, priority) behind one trait that does nothing on Linux and macOS; the entries in SPEC-0001 §5.3
- [x] S2.4 `seeky-bench modes`: one corpus, one mode, one processor; reports time, processor time per class, and passages, and marks the begin and the end
  for the meters. A script in `tools/seeky-bench/scripts/` reads the energy counters of Windows and `nvidia-smi`, and rejects a run when the power
  before and after differs
- [x] S2.5 Report `docs/benchmarks/results/<date>-indexing-modes/`: today's modes and the candidates (4, 6, and 8 efficient; performance only; all), for
  text and OCR, on the CPU and the GPU, at least 3 accepted runs each; S5 in each mode. It chooses the thread counts
- [x] S2.6 The ADR of the modes and the amendments of the specs, and the ADR for I3 (Q1), accepted. Until their tests exist, R2, R3, and R32 lose the
  word Implemented

**Acceptance:** on the hybrid desktop the report shows for each candidate where the work ran, how fast, and at what cost. Both ADRs are Accepted.
**Tests:** `cpu_sets_are_read_with_their_class` (recorded bytes of the call, also a cut and an empty answer), `physical_cores_are_not_logical_processors`,
`default_plan_prefers_efficient_cores`, `default_plan_on_one_class_uses_few_threads`, `full_plan_prefers_performance_cores`,
`a_processor_with_three_classes_has_a_plan`, `an_unknown_processor_has_a_plan`, `a_plan_never_exceeds_the_processor` (property test);
`hw-tests`: `an_eco_thread_runs_on_efficient_cores` (says "skipped" on one class).

### Wave 3 — The economical default

- [x] S3.1 The sessions of the text model and of OCR for indexing create their threads through the plan of the mode
- [x] S3.2 The threads of the lanes, the walk of the folders, and the ingest follow the plan and change with the mode
- [x] S3.3 The default mode does not use a dedicated card, for text and OCR; the new default of the switch; the answer to Q2
- [x] S3.4 The check in the running application, with the fallback to CPU Sets; the share by class in `index.summary` and in Diagnostics
- [x] S3.5 Remove `CpuShare` and `cpu_share_percent`
- [x] S3.6 The texts of the switch and of the modes in en and pt, the user guide, the changelog

**Acceptance:** the column "Default" of the targets, in a run of `seeky-bench modes`. A search during indexing is not slower than before.
**Tests:** `default_mode_places_indexing_threads`, `query_threads_are_never_placed`, `a_mode_change_moves_the_lane`,
`a_mode_change_keeps_the_search_session`, `full_speed_that_ends_by_itself_moves_the_lane`,
`the_load_that_a_search_can_wait_for_runs_at_normal_speed`, `the_economical_place_gets_twice_the_time_for_a_file`,
`turning_the_switch_off_moves_a_long_file_off_the_card`, `losing_the_power_moves_ocr_off_the_card`,
`work_on_the_wrong_cores_adds_cpu_sets_once`, `one_class_never_adds_cpu_sets`, `default_mode_leaves_the_dedicated_card_alone`,
`a_stored_switch_is_kept`, `old_ceilings_payload_still_loads`, `summary_carries_the_share_on_efficient_cores`; `npm run i18n:check`;
`background_indexing_gpu_switch_defaults_off_when_installed`, `background_indexing_gpu_switch_calls_engine_and_explains_the_rule`; and three tests that
SPEC-0012-R9 names since v0.6 and nobody wrote: `webgpu_pack_allows_gpu_for_indexing_on_ac_when_enabled`,
`webgpu_pack_refuses_gpu_for_indexing_on_battery_in_default_mode`, `webgpu_pack_refuses_gpu_for_indexing_when_setting_off`.

### Wave 4 — A full speed that is fast

- [x] S4.1 The plan of full speed: performance cores first, high quality of service, normal priority, the thread count of S2.5; the speed test
  measures the CPU with it (SPEC-0012-R71)
- [x] S4.2 Take the time apart: reading, extraction, drawing, OCR, embedding, writing, waiting; on the CPU and with the GPU. Write the result here, and split S4.3
  to S4.5 into steps of one commit. **Result** ([table](../../benchmarks/results/2026-12-28-two-speeds/report.md#where-the-time-goes-s42)): after S4.7, S4.8, and S4.4 the
  models work in 89 % to 97 % of the time, or load (a third of the 3 s that 901 small files take on the card). Preparing a window takes 3 % to 6 %, waiting for the store 0 % to
  3 %, and the lane that reads files rests in 49 % to 93 % of the time
- [x] S4.7 A job ends when its work ends: a cancellation reaches the running job at once, without a thread for each job (D9)
- [x] S4.8 No read waits for the vector files: the writer publishes a commit before it applies it to them (D9, SPEC-0006-R83)
- [-] S4.3 The semantic lane prepares the next window while the model runs — dropped: preparing takes 3 % to 6 % of the time, and that is all it could save (D11)
- [x] S4.4 OCR draws the next page while the current one is read (makes R22 true, F5)
- [-] S4.5 The fast lane extracts several files at a time — dropped: the lane is ahead of the model already and rests for half of the time or more (D11)
- [x] S4.6 Remove the larger batch of full speed (F4)
- [x] S4.9 Indexing gives way to somebody who is searching: a lane waits a moment after a search before it starts its next unit (D10, ADR-0132, SPEC-0007-R6).
  `seeky-bench` can leave a gap between the searches of S5 and says what was indexed meanwhile

**Order:** S4.7 and S4.8 come before S4.3 to S4.5, and S4.2 is measured again after them. What still shows a wait then decides whether S4.3 to S4.5 are needed.

**Acceptance:** the column "Full speed" of the targets. The default mode is unchanged by S4.3 to S4.5, which work only in full speed. S4.7 and S4.8 take
away waits in both modes; the energy for 1,000 files does not rise in the default mode.
**Tests:** `full_speed_places_indexing_threads`, `the_speed_test_measures_the_cpu_at_full_speed`, `full_speed_does_not_change_the_batch`,
`the_next_window_is_prepared_while_the_model_runs`, `a_prepared_window_is_dropped_when_its_file_changes`,
`parallel_extraction_keeps_the_order_of_priority` (property test), `parallel_extraction_respects_memory_pressure`,
`full_speed_reads_two_pages_ahead`, `leaving_full_speed_ends_the_extra_workers`; for S4.7 `a_job_does_not_wait_for_the_watch_on_its_cancellation`,
`a_cancellation_reaches_the_running_job_at_once`, `a_cancellation_during_the_start_of_a_job_is_not_lost`, `a_stop_cancels_every_running_job`; for S4.8
`a_read_does_not_wait_for_an_index_outside_sqlite`, `a_submission_resolves_after_the_index_outside_sqlite`,
`a_commit_is_published_after_an_apply_that_may_rebuild_the_index`, `the_word_sets_are_refreshed_before_a_commit_is_published`,
`a_number_used_again_does_not_pass_the_filter_of_another_file`, `a_job_is_in_flight_until_its_commit_resolves`; for S4.9
`a_lane_waits_a_moment_after_a_search`, `searches_without_a_break_do_not_stop_a_lane`, `a_stop_ends_the_pause_after_a_search`,
`a_cancel_ends_the_pause_after_a_search`, `a_speed_test_ends_the_pause_after_a_search`, `a_speed_test_keeps_a_waiting_file_from_starting`, `the_first_page_of_a_pass_waits_for_a_search`; the existing replay and crash tests of the lanes pass unchanged.

### Wave 5 — Close

- [x] S5.1 Final report on both modes against 0.7.9 (against the engine after Wave 1, D12): time, power, energy, cores, S5, R3; I3 at full speed with the time of the default beside it (ADR-0126);
  the energy of the card against 4 efficient cores for text, once the engine keeps the card at work (ADR-0125, consequences)
- [x] S5.2 The checks that need other machines go to the maintainer queue: a processor with one class (AMD), a hybrid notebook on battery, Windows 10
  ([script](other-computers.md))

**Acceptance:** each target is met, or reported as missed.
**Tests:** none new.

## Affected files and modules

- `crates/seeky-core/src/`: `indexing.rs`, `infer.rs`, `provider.rs`, a new module for the topology and the plan
- `crates/seeky-infer/src/`: `session.rs`, `embedder.rs`, `runtime.rs`, `ocr.rs`, `ocr_detrec/`, `provider/probe.rs`, `provider/pace.rs`, a new module that
  places threads
- `crates/seeky-engine/src/`: `engine.rs`, `provider.rs`, `diagnostics.rs`, `indexing/{governor,control,lanes,scheduler,ocr,ocr_lane,reconcile}.rs`, `indexing/mod.rs`
- `crates/seeky-store/src/`: `writer.rs`, `lib.rs` (S4.8)
- `tools/seeky-bench/`: a new command and one script
- `apps/desktop/`: `src-tauri/src/diagnostics.rs`, the page of Diagnostics, `src/i18n/locales/{en,pt}.json`
- `docs/`: two ADRs, the specs named above, `docs/architecture/indexing.md`, `docs/user/`, `CHANGELOG.md`

**Public contracts (AGENTS.md §4.2):** the default of a stored setting, `GovernorCeilings` in the status payload, fields of `index.summary` and of the
diagnostics, a new command of `seeky-bench`. No migration of the database and no new dependency.

**Overlap:** `2026-12-27-cpu-or-gpu-badge`, which is merged. Its badge will show CPU in the default mode and GPU in full speed, so this plan adds no
sign of its own to the cards.

## Risks and rollback

| Risk | How it shows | What the plan does |
|---|---|---|
| The first index of a large folder takes much longer in the default mode, and I3 (100,000 passages in 30 minutes) is missed there | The reports of S2.5 and S5.1 | Q1. The page of the folders already offers full speed |
| OCR on a few efficient cores is too slow, or costs more energy per page than the card | S2.5 measures joules per page | If the card costs less per page, S2.6 writes the exception into the ADR with the number |
| A slow thread holds a lock that a search needs | S5 in the default mode | Priority below normal, never idle; no lock is held across inference (AGENTS.md §6); S5 is part of the acceptance of Wave 3 |
| Windows ignores the request (power plan, version, tools of the vendor) | The share by class in Diagnostics | CPU Sets; then it stays as it is and is reported. The mode works on any core |
| The measuring program sees another program | The power before and after differs | The script rejects the run |
| Parallel extraction breaks the order, the replay, or the memory limit | Property tests, crash tests, R3 | Only in full speed; one step each, so one revert each |
| The numbers come from one desktop | Other machines behave differently | S5.2; the plan chooses by what Windows reports and not by this processor |

Rollback: Waves 1, 3, and 4 are reverts without data. The switch of the card brings back today's use of the GPU for one user without a new version.

## Open questions

None. Q1 and Q2 were answered with the approval (D1, D2).

## Decisions

### D12 — What does the final report compare, and what follows from the missed targets? (2026-12-28)

- By: llm:claude-opus-5-6
- "Before" is `65f9e71e`, the engine after Wave 1, and not 0.7.9: `seeky-bench modes` exists since that commit. 0.7.9 also spins while it waits, so it needs more
  power, and the savings in the report are a lower bound
- The measurement was planned with 3 rounds of 28 cases and was stopped in the third, after 2.5 hours: the speeds of two rounds agree within 6 %, and the maintainer did not
  want to wait for a third that changes nothing. A slow case should have been cut to a smaller folder first
- Missed, and not repaired here: the power of the default is 49 % (text) and 50 % (scans) of before instead of 40 %, and 35 % for mixed files. Fewer threads would
  reach 40 % and make the first index longer still; it already takes 2.2 times as long for mixed files. Full speed misses 1.3 times with the card for mixed files and scans, and
  2 times the default on the processor for scans, because there the models themselves are the limit (D11)
- S5 is met in its own measure, searches without a break. With 500 ms between two searches it would be missed (3.1 and 6.0), at 21 and 41 ms. Making that one faster too would need a
  longer pause, which stops the indexing for as long as somebody searches now and then
- ADR-0125 stays. At full speed the card now needs half the energy of the default for text when the power at rest counts, but it draws 127 W, and the maintainer wants
  a quiet default
- `sdc-s` has 9,397 passages today, not the 100,000 that the methodology names for I3. The report projects I3 from 35,215 passages of the mixed folder instead
- Revert: not needed

### D11 — Are S4.3 and S4.5 still worth their work? (2026-12-28)

- By: llm:claude-opus-5-6
- Options: build both; build neither
- Chosen: neither, by the rule of the plan ("only where S4.2 shows a wait"). S4.2 shows none that they could take away. A window that is prepared ahead needs a rule for a file that
  changes meanwhile, and several files at a time need one for order, replay, and memory. That is much to keep right for at most 6 %
- Their tests (`the_next_window_is_prepared_while_the_model_runs`, `a_prepared_window_is_dropped_when_its_file_changes`, `parallel_extraction_keeps_the_order_of_priority`,
  `parallel_extraction_respects_memory_pressure`) are not written. No spec names them
- Revert: a new plan can take them up again; `seeky-bench modes --stages` shows when that is worth it

### D10 — What to do about the slower search of Wave 4? (2026-12-28)

- By: llm:claude-opus-5-6
- Found while S5.1 was measured: at full speed a search during indexing takes 20 ms at p95 instead of 16 (default: 15.4 instead of 14.1), so the target
  "S5 not above today" is missed. Four builds in turns, 3 runs each, show one cause, S4.7: a job no longer waits 8 ms for nothing, so in the
  same 1,200 searches full speed takes up 1,240 passages instead of 630, and the default 810 instead of 655 (counted when a file is taken up, not when
  its vectors are there; the review found that, and `seeky-bench` counts the finished ones from S4.9 on)
- Why it reaches the search at all: a lane does not start a unit while a query is active, but it did in the microseconds between two searches
- Options: report the miss; take S4.7 back; let a lane wait a moment after each search
- Chosen: the third. The waste of S4.7 helped the search only by accident. With a pause of 300 ms, at most 3 s for one unit, the first try gives 6 to 7 ms at
  p95 and a ratio of 1.0 to 1.2, below the budget of 1.5 that was missed until now. 150 ms gave 1.0 to 1.4, and a limit of 1 s up to 1.6. The price: while somebody
  searches without a break, the indexing nearly stops (37 to 50 passages taken up in 6 s); 0.3 s after the last search it goes on
- The window searches only when somebody types or presses a key, never because of a commit, so an open window does not slow the indexing down
- The review of the rule asked for an ADR (ADR-0132) and found that the first page of an OCR pass did not give way at all, and that a cancel and a speed test would have
  had to wait for the pause
- Revert: one commit; the two times are constants

### D9 — What comes first in Wave 4? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: build S4.3 to S4.5 as planned; first take away the two waits that the first look of S4.2 found
- Chosen: the second. In a run of the whole engine at full speed on the processor (1,013 files, 13 to 19 s, a computer that was not quiet) the lanes did
  not lack work, they waited:
  - Each file waited about 8 ms for nothing. `cancel_token` starts a thread for each job that looks every 10 ms whether the job is cancelled, and the end
    of the job waits until that thread wakes up. That was 7.5 s of the fast lane, and a part of each batch of the semantic lane
  - After a commit the writer first writes the vector files, with several flushes to the disk, and only then publishes the commit. Until then each read
    finds a database that is newer than the published state, sleeps, and tries again. The writer spent 5 to 11 s there, and each lane waited 2.5 to 9 s.
    A search waits there too, so this is a part of the missed S5
  - Both cost time in both modes and are no question of full speed. To build parallel work around them would hide them
- S4.8 needs an amendment of SPEC-0006 (R83, §5.1). A search between the two publications can miss the vectors of the newest commit for some milliseconds;
  after a crash it can already happen that the vector files are behind. The review of R83 found two things: an apply can rebuild the files in place, so
  such a commit is published after it, as today; and a row of the vector files can name the file that had the number of a passage before. The filter
  for a folder trusted that row, which can already go wrong today when a search began before the commit. It goes by SQLite now
- Revert: one commit each

### D8 — May a file miss its time limit because the default mode reads it on a slower core? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: read files outside the plan; double the 20 s of one extraction pass in the economical place; do nothing
- Chosen: the second. A file that misses the limit without a partial result is skipped for good (SPEC-0008-R10), and nobody should lose a file to save
  energy. To read files outside the plan would leave a large part of the first index on the performance cores
  (ADR-0127)
- Revert: one constant

### D7 — How does a change of mode reach sessions and threads that already exist? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: drop the text model at each change, as today; keep it and change only what indexing uses
- Chosen: the second, because the first lets the next search wait for a load of 1 s, and does nothing when full speed ends by itself
  - `GovernorHint` carries the place next to the number of threads, and both come from `thread_plan`. It stays the only way from the governor to inference
  - The governor owns the topology, the placer, and the reaction to a change of mode, so the reaction runs for every change, whoever made it
  - A new hint builds only the indexing session of the text model again, at the next window. The session of the searches stays
  - The engine selects the providers again before the next job or window. Only when the result differs (for example the card at full speed) does it load a
    second model. The old one answers searches until the new one takes its place
  - Each indexing thread asks for its place again when the place in force has changed. A load that a search may wait for runs at normal speed
  - The switch "Use the GPU for background indexing" uses the same way, and no longer drops the model
- Revert: the hook of the change of mode can drop the model again; the hint then only sets the threads

### D6 — How is S5 read in full speed before the engine uses the plan? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: wait for Wave 4; a small option in `seeky-bench perf` that sets the mode before the files are indexed
- Chosen: the second, `--indexing-mode`. It gives the numbers from before Wave 3, which the acceptance of Waves 3 and 4 needs. The index is that of `sdc-smoke`
  and the files are those of `sdc-s`, so one run takes 23 s and not an hour. The ratio cannot be compared with the 5.8 of the earlier report
- Revert: remove the option

### D5 — How can S2.5 measure a candidate before the engine uses the plan? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: connect the engine first (Wave 3) and measure then; give the sessions a place that nobody asks for yet
- Chosen: the second. `SessionConfig.indexing_placement` asks for nothing by default, and then a session is built exactly as before. `seeky-bench modes`
  fills it for text and OCR, so S2.5 measures the real models with the real threads before a default changes
- Revert: the field and `PlacedThreads` are what S3.1 needs anyway

### D4 — Is S1.3 still right? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: S1.3 as written (full speed gets the threads of the default); drop it
- Chosen: drop it. The step was a stopgap for F6, and S1.2 removed the cause. Without spinning, 24 threads embed 75 passages/s and 12 embed 59, and the
  whole engine takes the same time in both modes on the CPU, where full speed took 21.4 s before (section 5 of [measurements.md](measurements.md)).
  S1.3 would make full speed slower, and it contradicts SPEC-0007-R3 and its test. The acceptance of Wave 1 holds without it
- Revert: S1.3 is a change of one line in `GovernorStatus::hint`

### D3 — Does Wave 1 wait for the badge plan? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: start nothing before PR 250 is merged; start with the steps that touch none of its files
- Chosen: the second. S1.1 and S1.2 change only `crates/seeky-infer`, which PR 250 does not touch. S1.3 changes `crates/seeky-core/src/indexing.rs`,
  which it does, so S1.3 waits
- Revert: none needed

### D2 — May the default mode use the card for someone who chose WebGPU in Settings? (2026-12-27)

- By: maintainer
- Options: no, the card serves searches and full speed, and the switch "Use the GPU for background indexing" allows more; yes, as today
- Chosen: no. One rule for everybody, and the switch then works for these people too
- Revert: S3.3 is one commit; without it an explicit choice uses the card again

### D1 — What happens with the first index of a large folder, and with I3? (2026-12-27)

- By: maintainer
- Options: the default is always economical, and I3 is measured in full speed on the CPU; the first index of a new folder starts in full speed; I3 stays
  for the default, which then needs about 12 efficient threads and saves about a third of the power instead of three quarters
- Chosen: the first. Nothing starts the fans by itself. S2.6 writes the ADR for I3
- Revert: the ADR of S2.6 can choose another mode for the first index without a change to the rest

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written after measuring both modes and the placement of threads on one desktop. No product code changed.
- 2026-12-27 — maintainer — approved in chat, with the recommended answers to Q1 and Q2. llm:claude-opus-5-6 starts S1.1 and S1.2 (D3).
- 2026-12-27 — llm:claude-opus-5-6 — S1.1 and S1.2 done. Same speed; busy cores fall from 10.6 to 0.2 (text on the card), 11.9 to 8.8 (text on the CPU), and 22.4 to 4.1 (OCR on the CPU). OCR on the card already used 0.8. Section 4 of measurements.md.
- 2026-12-27 — llm:claude-opus-5-6 — S1.3 measured and dropped (D4). Wave 1 is accepted: processor time of the whole engine on the CPU falls from 165 s to 47 s (default) and from 458 s to 46 to 48 s (full speed), and full speed is no longer slower than the default.
- 2026-12-27 — llm:claude-opus-5-6 — S2.1 and S2.2 done. The desktop reports 8 performance and 16 efficient cores, and the table gives a plan to each made-up processor. Diagnostics show the physical cores instead of the logical ones (F7).
- 2026-12-27 — llm:claude-opus-5-6 — S2.3 done. In the `hw-tests` run, a thread that only asked for EcoQoS was on an efficient core in 2,325 of 2,344 samples (99 %), without CPU Sets.
- 2026-12-27 — llm:claude-opus-5-6 — S2.4 done. Tried once with the real models for text, OCR, and the whole engine, on the CPU and the card. The computer was busy, so those numbers are no measurement.
- 2026-12-27 — llm:claude-opus-5-6 — S2.5 done: 72 accepted runs of 24 cases, and S5 in both modes. 4 efficient threads need 28 % (text) and 39 % (OCR) of the power of today's default; 6 miss the 40 %. All cores at high quality are 1.26 (text) and 1.07 (OCR) times as fast as today's default. S5 is missed in both modes (2.4 to 2.9). OCR at full speed is only 1.7 times the new default, below the target of 2; Wave 4 has to add the rest.
- 2026-12-27 — llm:claude-opus-5-6 — S2.6 done: ADR-0125, ADR-0126, and the amendments are written and accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, ADR-0029, same-model-family limitation; twelve changes for the ADRs and four for SPEC-0003 and SPEC-0005 were made before). OCR gets no exception for the card: 12,900 to 13,900 J for 1,000 pages, against 10,300 J on 4 efficient cores. Wave 2 is accepted.
- 2026-12-27 — llm:claude-opus-5-6 — Wave 2 is in `main` (bgeneto/seeky#255, bgeneto/seeky#256). A test of the application built from it found two things about the change of mode, now in the notes for S3.1 and S3.2.
- 2026-12-27 — llm:claude-opus-5-6 — S3.5 done before S3.1, because it does not depend on it. `CpuShare` had no caller outside its tests, and nothing in the interface read `cpu_share_percent`. A status payload that still has the field loads.
- 2026-12-27 — llm:claude-opus-5-6 — S3.3 done. The two places that apply the power rule could disagree about which card WebGPU uses, and both took a chosen integrated card for a dedicated one. Now one function answers for both. The three tests that SPEC-0012-R9 names since v0.6 exist.
- 2026-12-27 — llm:claude-opus-5-6 — S3.6 done before S3.1: the texts, the guide, and the changelog describe Wave 3 as it lands in `main`, in one PR. The texts of the share in Diagnostics belong to S3.4. The look at both themes and both languages in the application comes with the test of the wave.
- 2026-12-27 — llm:claude-opus-5-6 — S3.1 done. A made-up card in the tests shows both changes of provider, also in the middle of a long file and when full speed ends by itself. Two older faults came up and are repaired: a hint that was taken back before the next batch still counted, and full speed could end when the fast lane was done and the semantic lane had not claimed its first job yet, for example with one large file.
- 2026-12-27 — llm:claude-opus-5-6 — S3.2 done. The lanes, the reconcile, the walkers, the ingest, and the thread of the parser ask for their place before each piece of work, and the system hears only of a new place. A load that a search may wait for runs at normal speed, and a file has 40 s in the economical place (ADR-0127). The review of the specs found that the switch of the card and a change of the power source did not reach running work; both do now. Three tests of S3.1 depended on luck, because full speed ends by itself without work; they hold a file at work now.
- 2026-12-27 — llm:claude-opus-5-6 — S3.4 done. A lane notes its kind of core after each batch, page, or file, only in the default mode and only on a processor with two kinds. When the first 64 samples are not good enough, the cores are named once, and the hook of a mode change builds the sessions again, because an OCR engine that exists is replaced only that way. Diagnostics shows the share in the default mode, and nothing at full speed or during a pause.
- 2026-12-27 — llm:claude-opus-5-6 — Wave 3 measured in the whole engine. Default on the CPU: 38 W instead of 69 W, 649 J instead of 824 J for 1,000 files, 98 % of the work on efficient cores, 57.9 instead of 82.7 files/s. With WebGPU the card stays within 3 W of idle. The power misses its target of 40 % of before, because the old default waited much of the time in the engine. S5 in the default mode went from 2.6 to 2.3 and from 2.5 to 2.0 (budget 1.5). Full speed is as before; Wave 4 has to change that. A code review of the wave found nothing that blocks and some rare races around the OCR engine, which are being repaired.
- 2026-12-27 — llm:claude-opus-5-6 — The findings of the code review are repaired, each with a test that failed before, except one: a change during `load_installed_ocr` now releases the engine again, and no test shows it, because that needs a made-up OCR pack. Left alone: full speed can end with one job waiting when the last commit of the fast lane and the rest of the semantic lane meet within microseconds. The job runs in the default mode then.
- 2026-12-27 — llm:claude-opus-5-6 — Wave 3 is tested. The new test `a_release_that_waited_for_a_load_is_announced` could wait without end (4 of 19 runs): after the release the pass may load a second time, and the made-up load let only the first one go on. It is repaired (300 runs), and the rest was repeated to look for others: the tests of the engine library 10 times, `thread_plan` 20 times. Because a test that hangs can mean an application that hangs, the release application itself, with the real models, OCR, and the card, read 336 pages of scans, pictures, and text while the mode, the switch, and the processor changed 126 times in 100 s: nothing stopped, no file failed, every page is found by its own word, as without the changes, and the log has no warning. With WebGPU chosen, 50 searches around 10 changes of the mode took 30 ms (median) and at most 242 ms; the choice of another processor in Settings still costs the next search about 1 s, as before, and one search among 34 such choices waited 6.2 s. At rest the application uses no processor time. Diagnostics and Performance were looked at in English with the light theme and in Portuguese with the dark one. The tests with hardware pass, except `ppocrv6_tiny_matches_the_reference_runtime`, which failed before this plan.
- 2026-12-27 — llm:claude-opus-5-6 — the maintainer asked for Waves 4 and 5, beside the plan `2026-12-27-sumoocr-default` in its own worktree. S4.1 done: all indexing work already followed the plan of full speed since Wave 3; now the speed test measures the processor with it too, in a thread of its own that ends with the measurement. Next: S4.2; S4.6 is done with it, because it needs no measurement.
- 2026-12-27 — llm:claude-opus-5-6 — S4.6 done: the factors for the batch of full speed are gone, and the test that asked for a larger window asks for the same one. All hardware-free checks pass (3,741 tests). Next: S4.2.
- 2026-12-27 — llm:claude-opus-5-6 — S4.2, the tool: `modes --work engine` gets `--ocr` and `--stages`, and the lanes and the OCR get spans for the parts that had no name (SPEC-0003 v0.27, delegated review: accepted). The measurement follows.
- 2026-12-27 — llm:claude-opus-5-6 — the first look with the tool of S4.2 changes the order of Wave 4 (D9): S4.7 and S4.8 are new and come first. SPEC-0006 v0.38 (R83, open) has the rule for S4.8; the reviewer refused its first text and accepted the corrected one.
- 2026-12-27 — llm:claude-opus-5-6 — S4.7 done: no job starts a thread to watch its cancellation any more. A cancel and a stop reach the registered jobs at once, and a job that two folders wait for runs on when only one of them is cancelled. 1,177 tests of `seeky-engine` pass. The gain is measured with S4.8.
- 2026-12-27 — llm:claude-opus-5-6 — S4.8 done, SPEC-0006-R83 is Implemented: a commit can be read before the vector files are written, when the writer holds them open. A search in a folder goes by the file that SQLite names. The writer never uses the number of a passage again, so for passages this only guards the rule; `visual_units` could, but nothing writes them yet. 974 tests of `seeky-store` and `seeky-search` and 1,178 of `seeky-engine` pass. Not built: a condition variable instead of the sleep of 1 ms in `Store::read`, which would save at most 1 ms for each wait that is left.
- 2026-12-27 — llm:claude-opus-5-6 — `modes.py` can run another build for one case, so that before and now take turns in one session. First look after S4.7 and S4.8, one run each on a computer that was not quiet: the model works in 87 % to 93 % of the time with text and PDF files, on the processor and on the card; with scans the lane draws for 7 % of the time. So S4.4 is worth its work. S4.3 and S4.5 wait for the measurement of S4.2.
- 2026-12-27 — llm:claude-opus-5-6 — S4.4 done; SPEC-0009-R22 is Implemented. A second thread of the pass reads a page while the lane draws the next one, because the opened document belongs to the thread that draws. The default mode, memory pressure, and the limits of a pass keep one page at a time. A property test compares everything that is stored with and without it, over made-up files whose pages fail, panic, or are cancelled. First look, on a computer that was not quiet: 12 scans with 120 pages take 6 % to 11 % less time in most pairs of runs. A new picture is also hashed once instead of twice.
- 2026-12-27 — llm:claude-opus-5-6 — S5.2 done: the three checks are in the maintainer queue, with one [script](other-computers.md) for all of them.
- 2026-12-28 — llm:claude-opus-5-6 — S4.9 done; SPEC-0007-R6 is amended ([ADR-0132](../../adr/0132-indexing-waits-a-moment-after-a-search.md)). After a search a lane waits for 300 ms without one, at most 3 s, before a file, a window, and each OCR page. The first page of an OCR pass did not give way at all before. A stop, a cancel, and a speed test end the wait. `seeky-bench perf --search-gap` spaces the searches, and the report counts the passages whose vector the model has returned. Tests that search every millisecond while they index take up to 6 s longer, because each unit now waits its 3 s. S5.1 measures the effect.
- 2026-12-28 — llm:claude-opus-5-6 — S4.2 and S5.1 done, S4.3 and S4.5 dropped (D11, D12); the plan is done. [Report](../../benchmarks/results/2026-12-28-two-speeds/report.md): S5 is 1.0 to 1.2 in both modes (before 2.5 to 2.8, budget 1.5); full speed does 3.0 (text), 2.7 (mixed), and 1.7 times (scans) the work of the default on the processor, and small files on the card go 3.2 times as fast as before; I3 at full speed is 15.5 minutes by projection, 43 in the default mode. Missed: see D12. Also tried in the real application with an identifier and data of its own, built from everything in this plan and in the plan of the OCR model: the default kept 4.4 cores busy, all but a little on the efficient ones, full speed 10.5, a pause none; 20 searches during the indexing took 13 ms (median), the work went on afterwards; the application was killed in the middle of reading scans and finished them after its restart, each page once; full speed ended by itself.
