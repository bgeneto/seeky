# Say on the indexing cards whether the CPU or the GPU does the work

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-27 (with the answers to Q1 and Q2)
- **Updated:** 2026-12-27
- **Branch:** plan/2026-12-27-cpu-or-gpu-badge
- **Records:** ADR-0122 (amends one consequence of ADR-0012), SPEC-0007 (R76; R2, R3 and §4.3 in Wave 4), SPEC-0014 (R149, §4.8.1)

## Current state

- **Next:** nothing. Every step is done. The check in the application, with a real GPU, is in the maintainer queue.
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-engine --lib indexing::activity_tests`
- **Notes for the next agent:** none.

## Context and goal

The maintainer reported it with a picture of **Indexing status**: a person who chose Auto or WebGPU cannot see where the work runs. The cards show
counts, a rate, and "Running OCR — page 2 of 3", and no word about the processor.

What exists today:

| Place | What it says | Why it is not enough |
|---|---|---|
| Settings > Diagnostics > Providers and devices | The provider and device of each role (SPEC-0012-R62) | Deep in Settings, in technical words |
| The notice after a choice of WebGPU (`app/viewModel.ts:26`) | Where indexing and searches run | Shown once. For Auto it says only "the fastest validated runtime" |
| The status bar (SPEC-0014-R130) | The CPU replaces the GPU | Only after a failure, a slow GPU, or a full one |
| `governor.indexing_provider` in `get_index_status` | `cpu`, always | The engine is built with `CpuOnlyProvider` (`crates/seeky-engine/src/engine.rs:3661`), the only selector outside tests. No screen reads the field. The log record `governor.changed` repeats it |

**The goal:** while a card has work, it says **CPU** or **GPU** for that work, as the engine reports it, also after a fallback.

## Scope and non-scope

- In scope: the three cards of **Indexing status**; the field of the engine that feeds them; the field that always says `cpu` (Wave 4, Q2).
- Not in scope:
  - The status bar and the searches. The bar keeps the notice of R130.
  - Why Auto chose a processor. Diagnostics has the reasons (SPEC-0014-R100).
  - Any change of where work runs.

## Approach and rejected alternatives

**What a person sees.** The badge belongs to the work and not to the card, because the card "Semantic" does two kinds of work, and each can run on
another processor:

```text
File names and keywords      Semantic                             Visual
6,470 pending · 1 in flight  7,489 pending · 3 in flight          0 pending · 0 in flight
79.1/s                       0.9/s                                0/s
[CPU]                        Running OCR — page 2 of 3  [CPU]
about 2 minutes left
                             later, on the same card:
                             Embedding passages — 40 of 120 [GPU]
```

- The words are "CPU" and "GPU" in both languages. "WebGPU" is the name of a technology and stays in Settings.
- A card without work has no badge, so nothing old stays on the screen.
- The tooltip says it in a sentence and points to Diagnostics for the model and the device. Screen readers get the same sentence.
- The first card runs no model, so it says CPU while it works. It has no line of activity today, so the badge stands alone there.

**How the engine knows.** `LaneStatus` gets an optional `processor`, `"cpu"` or `"gpu"`:

1. `seeky-core` gets `enum Processor { Cpu, Gpu }` and `ProviderKind::processor() -> Option<Processor>`. `Cpu` and `WebGpu` have a value. The
   providers that do not ship (OpenVINO, QNN, VitisAI, CoreML) give `None` until a plan ships one: no value is better than a guess.
2. The worker of the lane writes the processor with its activity, in the same slot: before each embedding window from
   `TextEmbedder::indexing_provider()`, and before each OCR page from `OcrEngine::active_provider()`. Both already follow a fallback
   (SPEC-0012-R64). Both values leave the slot together.
3. The scheduler gives the fast lane `cpu` while a job is in flight.

Reading the status only copies the slot. **It never asks a model**: `indexing_provider()` takes the lock of the indexing session, which a running
batch holds, so a status that asked would wait for the batch. The worker asks between two windows, when it holds no lock. Each lane has one worker, and
`recommended_indexing_batch()` already takes the same lock once per window, so the cost is one free lock per window or page (P4: no effect on a
budget is expected, and none is claimed).

**Rules that change.**

- ADR-0012 says that backend internals live behind an advanced diagnostics surface. ADR-0122 makes one exception: the class of the processor, CPU or
  GPU, for work that runs now. Provider, model, variant, and device stay in Diagnostics.
- SPEC-0014 §4.8.1 says that no payload but the provider diagnostics repeats a provider field. The text gets the same exception for `processor`: a class,
  and no provider.

**Compatibility.** The field is optional and absent when unknown. An older payload loads, and an unknown value shows no badge. Nothing is stored, and
no setting changes.

**Rejected:**

| Option | Why not |
|---|---|
| Show `governor.indexing_provider` | It is always `cpu`, and one value for the whole engine cannot tell OCR from embeddings |
| Call `component_routing()` on each status read | It takes the lock of the session and can read the manifest from disk. The status is read every two seconds (ADR-0097) |
| Let the screen join `get_provider_diagnostics` with the stage | Logic in the UI (AGENTS.md §6), and the answer would be as old as the last read |
| A badge in the title of the card | It would change its meaning when the stage changes, with nothing beside it that says why |
| Send the `ProviderKind` | It brings provider names into a second payload, against §4.8.1, and the screen would have to translate them |

## Waves

### Wave 1 — The rule and the contract

- [x] S1.1 Write ADR-0122, SPEC-0007-R76 (with §4.4 and §6.1) and SPEC-0014-R149 (with R102, §4.8.1 and §6.1), both `Open`; update the two indexes; get
  them accepted by a delegated review (ADR-0029)

**Acceptance:** ADR and amendments Accepted. R76 says that a status read asks no model. R149 names the strings in en and pt.
**Tests:** `python tools/spec-tests/spec_tests.py --check`.

### Wave 2 — The engine says it

- [x] S2.1 `Processor`, `ProviderKind::processor()`, and `LaneStatus.processor` in `seeky-core`; the activity slot of `Control` holds both values; the
  embedding window reports its processor
- [x] S2.2 The OCR page reports its processor: `OcrPassHooks::report_activity` takes it with the activity (D3). A page of a pass
  without an engine (`Reader::Nothing`) reports none
- [x] S2.3 The fast lane reports `cpu` while a job is in flight. R76 becomes Implemented

**Acceptance:** `get_index_status` has the right value for each kind of work with fake models, also after a fallback, and answers while a window runs.
**Tests** (written first, `// SPEC-0007-R76`):

| Test | It proves |
|---|---|
| `a_provider_that_does_not_ship_has_no_processor` | The table of point 1, and the names `cpu` and `gpu` in the JSON |
| `lane_status_without_a_processor_omits_the_field` | An old payload loads |
| `an_embedding_window_says_where_it_runs` | CPU and GPU, with a fake embedder |
| `a_fallback_shows_at_the_next_window` | GPU, then CPU in the same job |
| `an_ocr_page_says_where_it_runs` | The same for OCR |
| `a_page_without_an_engine_names_no_processor` | No claim without a model |
| `the_processor_leaves_with_the_activity` | Nothing old after the end, a cancel, or a failure |
| `reading_the_status_asks_no_model` | A window that is held open does not hold the status |
| `the_fast_lane_runs_on_the_cpu_while_it_works` | Present with a job in flight, absent without one |

The tests of R49 stay as they are. No benchmark: no budget can change.

### Wave 3 — The screen shows it

- [x] S3.1 `processor` in `api/types.ts` and in `laneView` (`indexing/status.ts`); an unknown or absent value gives `null`
- [x] S3.2 The badge in `FoldersView.tsx`, with the existing `.pill` style and the theme tokens; the strings in en and pt; `CHANGELOG.md`; the manual
  check in the maintainer queue. R149 becomes Implemented

| Key | en | pt |
|---|---|---|
| `folders.lane.processor.cpu` | CPU | CPU |
| `folders.lane.processor.gpu` | GPU | GPU |
| `folders.lane.processor.cpuHint` | This work runs on the processor (CPU). Settings > Diagnostics shows the model and the device. | Esta etapa roda no processador (CPU). O modelo e o dispositivo estão em Configurações > Diagnósticos. |
| `folders.lane.processor.gpuHint` | This work runs on the graphics processor (GPU). Settings > Diagnostics shows the model and the device. | Esta etapa roda no processador gráfico (GPU). O modelo e o dispositivo estão em Configurações > Diagnósticos. |

**Acceptance:** each card with work has one badge with the value of the engine; a card without work has none; the line of activity keeps its text; it fits
at the minimum window size.
**Tests** (`apps/desktop/tests/unit/folders-governor.test.ts`, `// SPEC-0014-R149`): `lane_badge_names_the_processor`,
`no_badge_without_a_processor`, `an_unknown_processor_has_no_badge`, `the_badge_stands_alone_without_an_activity`,
`the_badge_says_its_sentence_to_a_screen_reader`; `lane_activity_line_keeps_the_engine_rate` stays unchanged; `npm run i18n:check`, `npm run theme:check`.

### Wave 4 — One truth in the payload

- [x] S4.1 Remove `GovernorStatus.indexing_provider`, `ProviderIdentity`, `ProviderSelector`, and `CpuOnlyProvider`; the field of the log record
  `governor.changed`; the mirror in `api/types.ts`. Amend SPEC-0007 R2, R3, and §4.3 in the same commit

`allow_discrete_gpu` stays: the provider selection reads it (SPEC-0012-R9). The tests that hold R2 and R3 today use a fake selector that no build has. The
rows get the tests of the real selection in `crates/seeky-core/src/provider/tests.rs`: `default_mode_never_selects_discrete_gpu_for_indexing`,
`battery_prefers_lower_energy_provider_for_indexing`, `full_speed_may_select_discrete_gpu_for_indexing_on_battery`.

**Acceptance:** no field of the status and no log record names a provider that nobody chose; where work runs does not change.
**Tests:** the three above, unchanged; `the_governor_allows_a_discrete_gpu_only_at_full_speed` for the flag that stays.

## Affected files and modules

- `crates/seeky-core/src/`: `indexing.rs`, `infer.rs`, `lib.rs`
- `crates/seeky-engine/src/`: `engine.rs` (the OCR hook), `indexing/mod.rs`, `indexing/lanes.rs`, `indexing/ocr.rs`, `indexing/scheduler.rs`;
  Wave 4 also `indexing/governor.rs`, `diagnostics.rs`, `lib.rs`, and the tests that build a governor
- `crates/seeky-engine/tests/`: Wave 4 also `indexing_pipeline.rs`
- `apps/desktop/src/`: `api/types.ts`, `indexing/status.ts`, `indexing/FoldersView.tsx`, `App.css`, `i18n/locales/{en,pt}.json`; `apps/desktop/tests/unit/`: `folders-governor.test.ts`, `folders-fixtures.ts`
- `docs/`: ADR-0122, SPEC-0007, SPEC-0014, the two indexes, `maintainer-queue.md`; `CHANGELOG.md`

**Public contracts (AGENTS.md §4.2):** `LaneStatus` gains an optional field. In Wave 4 `GovernorStatus` and the log record `governor.changed` lose one:
the desktop does not read it, and "Copy diagnostics" does not name it.

## Risks and rollback

| Risk | How it shows | What the plan does |
|---|---|---|
| The badge says GPU for one window that runs on the CPU | After an idle release, the session is built inside the first window, and a full card sends it to the CPU (SPEC-0012-R68). The windows that measure the CPU (R67) run there too | Accepted, and written in R76: the value is that of the start of the window, and the next one corrects it |
| The badge blinks between two files | It comes and goes with the line of activity, as that line does today | Accepted. If it disturbs in the manual check, both stay until the next job, in a change of its own |
| People read "CPU" as a fault | Questions about it | The tooltip is neutral, and the notice of R130 stays the only one that asks for an action |

Rollback: each wave is a revert. No format, setting, or stored value changes.

## Open questions

None. Q1 and Q2 were answered with the approval (D1, D2).

## Decisions

### D4 — SPEC-0007-R2 against SPEC-0012-R9 (2026-12-27)

- By: llm:claude-opus-5-6, found by the reviewer of S1.1
- Options: keep R2, which says that the default mode never picks a discrete GPU; follow SPEC-0012-R9 (ADR-0053), which allows it on mains power with the
  pack installed
- Chosen: R9. It has an ADR behind it and is what the code does. R2 now says what the governor itself sets (in the patch of S4.1)
- Revert: revert S4.1

### D3 — How do the activity and the processor stay together? (2026-12-27)

- By: llm:claude-opus-5-6
- Options: a second argument for each function that sets the activity; one value that holds both (`LaneWork`)
- Chosen: one value. R76 says that the two leave together, and with one value they cannot be set apart
- Revert: a change inside `seeky-engine`

### D2 — Does the field that always says `cpu` leave? (2026-12-27)

- By: maintainer
- Options: remove `governor.indexing_provider` (Wave 4); keep it and write in the spec that it is not used
- Chosen: remove it. Beside the new field it would contradict it in the same payload, and the log is wrong today when the GPU indexes
- Revert: revert S4.1

### D1 — Does the tooltip name the graphics card? (2026-12-27)

- By: maintainer
- Options: no, it points to Diagnostics; yes, "GPU · <name>"
- Chosen: no. The name needs a second source in the status payload, which SPEC-0014 §4.8.1 forbids, or a read of the diagnostics from this page. It
  helps only with two cards
- Revert: a new plan with a source for the name

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written, from a report of the maintainer and a read of the code. Nothing was run in the application.
- 2026-12-27 — maintainer — approved; Q1: no, Q2: yes. llm:claude-opus-5-6 starts S1.1.
- 2026-12-27 — llm:claude-opus-5-6 — S1.1 done: ADR-0122, R76, and R149 accepted by a delegated review after six changes. S2 and S3 are being written.
- 2026-12-27 — llm:claude-opus-5-6 — S3.1 and S3.2 done: the badge, its strings, five tests (748 frontend tests pass). Seen with the real styles in both themes and languages at a narrow width, not in the application; that check is in the maintainer queue.
- 2026-12-27 — llm:claude-opus-5-6 — S2.1 to S2.3 done: the lanes report the processor; nine tests, 1286 tests of `seeky-core` and `seeky-engine` pass, clippy is clean. The badge now has its value.
- 2026-12-27 — llm:claude-opus-5-6 — S4.1 done, and the plan with it: the field, its selector, and its place in the log record are gone. Three tests of the removed selector became one of the flag that stays. All hardware-free checks of AGENTS.md §5 pass: 3557 Rust tests, 748 frontend tests, clippy with and without `hw-tests`, `cargo deny`, the spec and plan checks. The tests that need hardware (`hw-tests`) were compiled and not run.
