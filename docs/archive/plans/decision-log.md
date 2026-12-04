> **Closed 2026-12-04 — history only.** Archived by [ADR-0059](../../adr/0059-plan-driven-change-process.md) (plan [`2026-12-04-plan-driven-process`](../../plans/2026-12-04-plan-driven-process/plan.md)). New decisions are recorded in each plan's Decisions section. Current work lives in [`docs/plans/`](../../plans/README.md).

# Decision log

- **Status:** operational record (ADR-0029). The maintainer reads this to
  review agent decisions after the fact.

Agents add one entry per decision they make in place of the maintainer
(ADR-0029 decision 2): ambiguities, document conflicts, missed budgets,
scope beyond named crates, bake-off outcomes, plan §13 open decisions, and
delegated acceptances of specs and ADRs. Newest entries go first. Entries are
never edited; to reverse one, add a new entry that names it.

Entry format:

```text
### D-NNNN — <short question> (YYYY-MM-DD)
- By: <agent identity>, WP-x.y
- Options: <A>; <B>; …
- Chosen: <option>, because <reason citing the binding documents>
- Revert: <what to change to undo it>
- Links: <PR, ADR, spec, report>
```

## Entries

### D-0220 - Index-health reasons belong in advanced diagnostics (2026-12-04)

- By: deepseek-v4.1-flash, bug fix (WP-7.4/WP-7.6 surfaces, maintainer direction)
- Question: the Folders "Index health" card printed the partial-indexing and
  not-indexed per-reason breakdown in warning yellow even while the index was
  idle and healthy, so ordinary formats (encrypted files, image-only PDFs) made
  the app look broken.
- Options: (A) keep the reasons on the card and restyle them; (B) remove the
  reasons entirely; (C) move the reasons into the existing Settings › Advanced
  diagnostics disclosure and keep only neutral counts on the card.
- Chosen: C, at the maintainer's direction. The counts answer "is my content
  indexed?" without alarm; the reasons are diagnostic detail for someone who
  opens the disclosure. The same shared `HealthView` feeds both surfaces, so no
  count or reason is derived twice (SPEC-0014-R48). R36 is amended accordingly.
- Revert: restore the two reason paragraphs in `FoldersView` and remove the
  `settings.diagnostics.indexHealth*` section and keys.
- Links: [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) R36 v0.17,
  `apps/desktop/tests/unit/folders-health.test.ts`,
  `apps/desktop/tests/unit/settings-view.test.ts`

### D-0219 - Check the embedded-manifest distribution path in the release audit (2026-12-03)

- By: Codex, local release audit, SPEC-0013 R15/R32 and SPEC-0015 R5.
- Question: NOTICE and the plan described a remote bucket or an unpublished
  asset set, while ADR-0042 requires a public, pinned GitHub release.
- Chosen: follow ADR-0042 and correct the two records. Anonymous requests for
  the Windows x64 assets in `assets-stable-2026.12.01` returned the pinned
  bytes. The Linux x64 deb payload provisioned its default set and answered a
  CPU semantic query after restart in a loopback-only network namespace.
- The Linux AppImage built on the audit's Debian WSL runner measured
  118,639,096 bytes against 25,000,000 bytes (D1). The existing AppImage
  maintainer decision remains open. Clean-machine evidence is still WP-6.6.
- Links: [Public asset release](https://github.com/bgeneto/seeky/releases/tag/assets-stable-2026.12.01),
  [ADR-0042](../../adr/0042-pinned-asset-manifest-on-github-releases.md).

### D-0218 - Cancel indexing belongs with the indexing controls (2026-12-03)
- By: deepseek-v4.1-flash, WP-7.4 (maintainer direction)
- Question: the Folders "Index health" header showed a one-shot "Cancel"
  button while indexing, beside the INDEXING badge and far from the
  Pause/Resume/Full speed controls; it read as "cancel the health panel" and
  looked redundant with Pause.
- Options: (A) remove it and rely on Pause; (B) move it into the indexing
  status controls and label it "Cancel indexing"; (C) keep the placement and
  only rename it.
- Chosen: B, at the maintainer's direction. Pause is a persistent governor
  mode while `cancel_index` is a one-shot cooperative abort of the running
  reindex (the current file finishes; unfinished work stays pending), so the
  action stays, but it is grouped with the controls it belongs to and is shown
  only while `IndexHealth.indexing` is true. The health surface keeps counts
  and the state badge only (SPEC-0014-R36).
- Revert: restore the `folders.health.action.cancel` button in the health
  header and remove the governor action.
- Links: [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) R35 v0.16,
  `apps/desktop/tests/unit/folders-governor.test.ts`

### D-0217 - Health reports not-indexed files and OCR-complete coverage (2026-12-03)
- By: deepseek-v4.1-flash, bug fix (no WP; WP-3.10/WP-7.4 surfaces)
- Question: the Folders health panel showed "Partially indexed: 61" with
  "the content could not be indexed", while those 61 were image-only PDFs that
  OCR had fully transcribed and 132 files with no content (114 encrypted) were
  absent from the count; a complete semantic-coverage row also hid its percent.
- Options: (A) relabel the generic `hard_skip` reason in the UI only; (B) make
  OCR completion write and read as complete coverage, group fast-lane skips by
  their typed `JobErrorKind` in `ChannelCoverage`, render a localized
  "not indexed" line, show the percentage on every measurable row, and refresh
  last-indexed/activity from the store and lanes; (C) include file paths in the
  status payload so the panel can list the files.
- Chosen: B. The engine already stores the specific reason in
  `jobs.last_error_kind`; exposing it as additive `files_skipped` and
  `skipped_reasons` fields makes the health surface truthful without changing
  the v1 `IndexHealth` shape or putting paths in a status payload. OCR is the
  extraction path for an image-only file, so an `ocred` outcome is authoritative
  even for the stale `hard_skip` rows the earlier build left behind; a
  `partial_ocred` outcome carries `ocr_page_budget`. The UI keeps the
  device-local paths out of the status surface, so C stays a later dedicated
  command. The percentage stays visible at `1.0` because the maintainer asked
  for it and SPEC-0014-R32 already says to display the ratio.
- Revert: remove `files_skipped`/`skipped_reasons`, restore the percentage
  condition, restore `IndexHealth`'s stale last-indexed path, and remove the
  OCR coverage write/read override.
- Links: [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md) v0.12,
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) R29 v0.12,
  [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) R32/R36 v0.15,
  [ADR-0058](../../adr/0058-large-document-work-budgets.md) decisions 7 and 9

### D-0216 - Partial coverage is visible through additive optional fields (2026-12-03)
- By: deepseek-v4.1-flash, WP-3.10
- Question: ADR-0058 decision 9 requires health and result-level visibility of
  "partially indexed" and its reason, while SPEC-0002 freezes the v1 payload
  shapes; decision 10 also requires a no-downgrade path.
- Options: (A) add required fields to `SearchHit`/`DocumentView`, changing every
  v1 payload; (B) add optional fields that serialize only for a partial file,
  and show them in a localized badge/preview; (C) expose coverage only through a
  separate command and leave the result row without a reason.
- Chosen: B. `SearchHit.partial_reason` and `DocumentView.coverage` are omitted
  when absent, so a complete hit and a legacy document keep their exact v1 JSON.
  A partial hit/preview shows the localized English/Portuguese label with the
  typed reason, and the channel coverage carries the per-reason
  `files_truncated` breakdown for the Folders health panel. The unchanged-file
  guard keeps the stored version and logs only the typed reason. C remains a
  possible richer surface but does not satisfy result-level visibility.
- Revert: remove the two optional fields, the coverage projection, the badge,
  and the keys; restore the previous lower-coverage replacement path.
- Links: [ADR-0058](../../adr/0058-large-document-work-budgets.md) decisions 9-10,
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) R29/R30 v0.10,
  [plan](seeky-implementation-plan.md) WP-3.10

### D-0215 - The R25 memory budget is soft at the document boundary (2026-12-03)
- By: deepseek-v4.1-flash, WP-3.10
- Question: D-0214 kept the R25 memory half as a hard `MemoryLimit`; ADR-0058
  decision 2 asks for a per-pass soft budget.
- Options: (A) keep D-0214's hard cap; (B) keep the largest prefix that fits
  after a successful extraction, mark `Coverage::MemoryBudget`, and reserve
  `MemoryLimit` for the case where no block fits; (C) a same-binary worker
  process for native-peak isolation.
- Chosen: B. It removes the permanent skip for a document whose content fits
  the retained budget, keeps the next text/page range, and records a typed
  partial reason; a resident spike whose document is small is kept and marked
  partial rather than discarded. C remains the post-1.0 way to preempt a native
  peak before it happens; the hard fallback still protects the no-block case.
  D-0214's "hard cap in 1.0" outcome is thereby superseded for the soft path.
- Revert: restore D-0214's hard `MemoryLimit` and remove the two memory tests;
  or implement C.
- Links: [ADR-0058](../../adr/0058-large-document-work-budgets.md) decision 2,
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) R10/R25 v0.9,
  [plan](seeky-implementation-plan.md) WP-3.10

### D-0214 - The memory half of R25 stays a hard cap in 1.0 (2026-12-03)
- By: deepseek-v4.1-flash, WP-3.10
- Options: (A) truncate the returned document after a memory-cap
  overrun and mark `PartialReason::MemoryBudget`; (B) keep the existing
  `MemoryLimit` hard failure and stop that file; (C) move extraction to a
  same-binary worker process whose memory can be killed and retried.
- Chosen: B for 1.0. The cooperative deadline half is implemented and the
  character/page ranges are implemented, but a PDFium memory spike happens
  before a document exists, so truncating text after the fact does not reclaim
  the native peak and could accept a document that already exhausted the
  budget. A same-binary worker (C) is the correct post-1.0 way to make memory a
  soft, resumable budget; it adds IPC, a second process, and supervision, and
  belongs to its own WP/ADR. R25 stays Open for the memory half only and the
  limitation is recorded in the plan.
- Revert: implement C, or implement A only for the retained-document part while
  keeping the native peak hard.
- Links: [ADR-0058](../../adr/0058-large-document-work-budgets.md) decision 2,
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) R10/R25,
  [plan](seeky-implementation-plan.md) WP-3.10

### D-0213 - Accept ADR-0058 with a phased large-document implementation (2026-12-03)
- By: maintainer, in chat ("mark ADR-0058 as accepted, then amend
  SPEC-0008/0007/0009, and then implement Phase 1"), recorded by
  deepseek-v4.1-flash
- Options: (A) leave ADR-0058 Proposed until every part is implemented;
  (B) accept it now with the per-format caps, lazy PDF probe, and filename
  entries in the first slice, while the 5M/4,000/500 per-pass budgets stay
  Open in the specs until partial coverage and backfill land; (C) accept it
  and implement every decision in one change.
- Chosen: B. The accepted policy is per-format work budgets and explicit
  partial coverage ([ADR-0058](../../adr/0058-large-document-work-budgets.md));
  the first slice removes the global 25 MiB guard, raises the PDF cap to
  512 MiB and the PDF memory budget to 1 GiB, probes PDFs lazily, and keeps
  filename entries for permanent skips. C was rejected because lowering 8M
  to 5M before partial extraction exists would make more files permanent
  skips, and because the OCR backfill needs its own spec and tests. The
  provisional PDF values are owned by the large-document report and are not
  locked budgets.
- Revert: supersede ADR-0058 and restore the 25 MiB engine guard, the 256 MiB
  PDF cap, the full-file PDF read, and the no-row permanent-skip behavior;
  remove the new requirements from SPEC-0008/0007/0009.
- Links: [ADR-0058](../../adr/0058-large-document-work-budgets.md),
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) v0.8,
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md) v0.10,
  [SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md) v0.6; local probe
  2026-12-03 documented in the ADR (private fixture, not committed)

### D-0212 - Where the public landing page lives (2026-12-03)
- By: deepseek-v4.1-flash, site work at the maintainer's request (no WP)
- Options: (A) publish from a separate site repository; (B) keep a static
  `site/` in this repository and deploy it with GitHub Pages; (C) add the page
  to the existing `bgeneto.github.io` user site.
- Chosen: B. The page documents the product and must stay next to the release
  assets, screenshots, brand, and privacy note it describes. It is plain HTML,
  CSS, and one small script, with no build step and no workspace membership, so
  it does not enter the engine, the installer, or the runtime budget. A
  dedicated `site/README.md` records the preview and asset provenance. No ADR:
  the page changes no product boundary, dependency, or runtime behavior, and
  the top-level directory is a delivery surface, not a crate or tool.
- Revert: delete `site/` and `.github/workflows/pages.yml`, then disable Pages
  in the repository settings.
- Links: [`site/README.md`](../../../site/README.md),
  [`.github/workflows/pages.yml`](../../../.github/workflows/pages.yml),
  <https://bgeneto.github.io/seeky/>

### D-0211 — Full speed has no way back to the default speed (2026-12-03)
- By: maintainer, in chat ("make full speed a toggle-like button"), recorded
  and implemented by claude-opus-5-5, WP-7.4
- Options: (A) add a separate "Back to default speed" action beside Full
  speed; (B) make the existing Full speed control a toggle that is pressed
  while the engine runs it; (C) leave it to the engine's own exits (backlog
  drained, AC loss).
- Chosen: B, at the maintainer's direction. The engine half already existed:
  SPEC-0007-R4 requires `full_speed` to return to `default` when "the user
  turns full speed off", `Governor::set_mode` accepts it, and the shell parses
  `"default"`; only the desktop had no control for it, because R35 offered
  "the temporary Full speed action" and the button was `disabled` while
  active. B reuses the control the user already pressed, adds no string key
  or command, and keeps the mode in the engine as ADR-0025 item 4 requires (a
  persistent always-full-speed setting stays forbidden). C was rejected: a
  busy CPU can hold a large backlog for hours, which is exactly when a user
  wants out. A was rejected as extra surface for one boolean.
- Revert: restore `disabled={governor.fullSpeedActive}`, drop
  `toggleFullSpeed` for `fullSpeed`, and restore the v0.13 R35 text and the
  previous `folders.governor.note.fullSpeedTemporary` copy in both locales.
- Links: [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) v0.14 R35,
  §5.9 item 5; [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md) R4;
  [ADR-0025](../../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md)
  item 4; `apps/desktop/src/indexing/controller.ts`,
  `apps/desktop/src/indexing/FoldersView.tsx`

### D-0210 — Spec test names that point at tests written under other names (2026-12-03)
- By: claude-opus-5-5, tooling fix (no WP; renumbered from D-0203 on merge with `main`)
- Options: (A) correct the §6.1 rows and requirement test cells to name the
  tests as written; (B) list the old names in
  `tools/spec-tests/known-missing.txt`; (C) rename the tests to the spec names.
- Chosen: A. Once `spec_tests.py` read §6.1 subheadings and annotated rows,
  five enforced names turned out to exist under other names:
  SPEC-0006 `v3_binary_refuses_a_v4_store` → `v4_binary_refuses_a_v5_store`,
  SPEC-0007-R23 `rename_reuses_vectors_and_embeds_nothing` →
  `rename_keeps_vectors`, SPEC-0014-R52
  `reveal_document_never_opens_a_source_file` →
  `reveal_document_reveals_an_allowlisted_file_without_opening_it`, and
  SPEC-0014-R56 `e2e_smoke_searches_previews_and_switches_theme_and_locale` →
  the script `apps/desktop/tests/e2e/smoke.mjs`, and SPEC-0007-R25's
  `hw-tests` row `space_change_embeds_every_passage_again` →
  `generation_change_misses`, the hardware-free test the WP-3.3
  embedding-cache report already names as its proof. The allow file is only for
  tests that do not exist (B would hide written tests), and renaming code (C)
  is outside a tooling fix. The known-missing ledger already names A as the
  fix for a renamed test. These are doc corrections; no requirement text or
  status changes.
- Revert: restore the five old names in the specs and list them in
  `known-missing.txt`.
- Links: [PR #167](https://github.com/bgeneto/seeky/pull/167),
  [`tools/spec-tests`](../../../tools/spec-tests/README.md)

### D-0209 — PR #168/#169/#170 review fixes and S5 interference confound (2026-12-03)
- By: Antigravity, post-merge review follow-up (WP-3.2, WP-5.13, WP-1.6)
- Options and choices:
  1. **Power permission parity (`crates/seeky-engine/src/engine.rs`):**
     `indexing_embedder_power` previously diverged from `session_decision_for_workload`
     by rejecting `PowerSource::Unknown` instead of falling back to `profile.power`,
     and by checking only `gpu.device_index == 0 && gpu.is_discrete` (missing
     discrete GPUs on hybrid-GPU laptops). Chosen: share `effective_power()` and
     check `profile.gpus.iter().any(|gpu| gpu.is_discrete)` so runtime power
     gating matches initial selection and enforces SPEC-0012-R9 on hybrid laptops.
  2. **Transient CPU fallback memory (`crates/seeky-infer/src/provider/router.rs`):**
     When battery power temporarily disallowed an accelerator, `ResilientRunner`
     kept the lazily-created CPU fallback session resident even after AC returned.
     Chosen: drop `self.fallback` in `set_accelerator_allowed(true)` when
     `!self.failed`, protecting R3 memory budgets while keeping permanent runtime
     failures on CPU.
  3. **Speed-test UI headline (`apps/desktop/src/settings/SettingsView.tsx`):**
     Because `run_provider_benchmark` always populates `embedder_winners`, gating
     `benchmarkHeadline` on `embedderWinners === null` hid `cpuOnly` failures and
     speedup percentages on every real run. Chosen: always render `benchmarkHeadline`
     and render `embedderWinners` alongside it only when `weighted_speedup > 0`.
  4. **Settings serialization & `walk_root` race:**
     Shared `run_settings_change` from `apps/desktop/src-tauri/src/lib.rs` across
     `set_backend`, `set_search_history_enabled`, `projections.rs`, and
     `TrayAction::TogglePause` (offloaded via `tauri::async_runtime::spawn`).
     In `crates/seeky-engine/src/indexing/scheduler.rs`, compute missing paths
     against `keep_set` right before `PruneMissing` so concurrent fast-lane inserts
     cannot skew `tracker.removed(...)`.
  5. **S5 interference with `--interference-corpus` (`SPEC-0003`, `report.md`):**
     Attempting to scope `interference_suite` queries to the primary root via
     `FolderFilter { relative_prefix: "" }` is rejected by `MetadataFilter::validate()`,
     which requires a non-empty subfolder prefix. Chosen: keep `MetadataFilter`
     validation unchanged and explicitly document in `SPEC-0003` and the
     2026-12-03 performance report that `--interference-corpus` on an exact
     linear-scan backend confounds S5 with index-size growth (penalizing faster
     indexers) until root-level scoping or WP-2.9 lands.
- Revert: revert the single review-fix commit.
- Links: PR #168, PR #169, PR #170, [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md), [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md), [2026-12-03 performance report](../../benchmarks/results/2026-12-03-performance-plan/report.md).

### D-0208 — Startup record OS/runtime fields and Windows RSS gauge (2026-12-03)
- By: claude-opus-5-5 + antigravity, WP-8.6
- Options and choices for the remaining SPEC-0017-R7 fields and Windows RSS:
  1. `os_version`, `ram_total_mb`, `ram_available_mb`, `data_dir_free_mb`,
     `ort_version`, `store_schema_version`, `git_commit`: filled using crates
     already in `Cargo.lock` (`fs4`, `windows-version`), `build.rs`
     (`SEEKY_GIT_COMMIT` from `git rev-parse --short=12 HEAD`), engine
     re-exports (`ORT_LABEL`, `STORE_SCHEMA_VERSION`), and one audited Win32
     `GlobalMemoryStatusEx` call in `apps/desktop/src-tauri/src/system_info.rs`
     (following the WP-8.5 `GetSystemPowerStatus` pattern in SPEC-0001 §5.3).
     Unreadable values show as `unknown`.
  2. `quality_tier` (ADR-0025) and `ui_locale`: neither has a runtime source
     yet in the engine or shell startup path. Chosen: keep both omitted rather
     than faking them, leaving R7 Open (partial) until those sources exist
     (continuing D-0204).
  3. Engine `ProcessMemory` (`crates/seeky-engine/src/extraction.rs`) previously
     read `/proc/self/status` on Linux only and returned `0` on Windows, so
     `index.summary` logged `rss_mb=0` on Windows. Chosen: add one audited
     Win32 `K32GetProcessMemoryInfo` call (same `kernel32` pattern, SPEC-0001
     §5.3) so Windows `index.summary` and the governor memory ceiling receive
     real working-set bytes.
- Revert: remove `system_info.rs`, revert `build.rs`/`diagnostics.rs`/`extraction.rs`
  and the two SPEC-0001 §5.3 rows.
- Links: [SPEC-0017](../../specs/SPEC-0017-local-diagnostics-and-logging.md) R7,
  R10; [SPEC-0001](../../specs/SPEC-0001-workspace-and-crate-boundaries.md) §5.3;
  D-0204

### D-0207 — Detailed logging, the logs block, and UI notices in the log (2026-12-03)
- By: claude-opus-5-5, WP-8.6
- Options and choices, one per open point of SPEC-0017 R6/R14/R15:
  1. R6 "Detailed logging" while `SEEKY_LOG` is set: (A) merge the two;
     (B) the switch replaces the filter with `warn,seeky=debug` while on
     and restores the start filter when off. Chosen: B, the simplest
     reload; the switch is per run and never persisted.
  2. Where the R15 actions live: in the Advanced diagnostics disclosure,
     first, under a "Logs" heading (ADR-0012: diagnostics stay behind the
     disclosure, no new surface).
  3. R14 "writes it": the UI logs the keys it actually shows: the App
     error state and toasts (`errors.*` at `error`, `folders.notice.*` at
     `info`); the shell checks each key against the en catalog compiled
     into the binary and logs the key only, never a value.
  4. R4's sentinel session shows a thin log for indexing: failed
     extractions and per-file outcomes emit nothing at `info`. That is
     within R4 (nothing sensitive) and a gap for diagnosis; it is recorded
     as a follow-up, not added under this spec.
- Revert: remove `apps/desktop/src-tauri/src/log_commands.rs`, the reload
  layer in `logging.rs`, and the Settings logs block.
- Links: [SPEC-0017](../../specs/SPEC-0017-local-diagnostics-and-logging.md)
  R4, R6, R14, R15, R16

### D-0206 — Engine diagnostics events: identities, cadence, and scope (2026-12-03)
- By: claude-opus-5-5, WP-8.6
- Options and choices, one per open point of SPEC-0017 R8/R10/R11/R13:
  1. R13 names "the root's token (R5)", but the R5 key lives in the shell.
     Chosen: the engine logs the root's opaque engine id (never a path,
     SPEC-0013 `RootCoverage`), which the shell's diagnostics can map; no
     key crosses into the engine.
  2. R13 "never completed a walk": every open reconciles every root
     (SPEC-0007-R27), so the engine tracks completed walks in memory, from
     both the reconcile and `reindex`; no store column. A walk that is
     running suppresses the warning (a long first walk is progress); the
     5 minutes count from the first check that saw the root (at most one
     minute after it was added or the engine opened).
  3. R10 and R13 run on the fast lane's loop, so neither runs while the
     governor pauses indexing; a summary needs a previous check for its
     interval, so the first one comes about two minutes into a busy run.
  4. R11 "p50/p95 per emitted stage" uses each emission's time since its
     session started (`SearchUpdate.elapsed_ns`), the latency the user
     sees; counts include cancelled and superseded sessions, and failures
     count `Failed` outcomes. At most 10 000 samples per stage and window.
  5. R8 logs a failed model load by error kind only (an error's text may
     name a path, R4); disk-full and low-disk are logged when the pause
     begins, not on each retry.
- Revert: remove the calls into `crates/seeky-engine/src/diagnostics.rs`.
- Links: [SPEC-0017](../../specs/SPEC-0017-local-diagnostics-and-logging.md)
  R8, R10, R11, R13

### D-0208 — Fit WP-5.12 to independent text sessions, and its open details (2026-12-03)
- By: claude-opus-5-5, WP-5.12
- Options: (1) the §5.16 selection key's variant: the component's first
  variant as written, or the variant `select_variant` picks for CPU (what the
  engine already looked up and the speed test already recorded under);
  (2) `WorkloadSplit` after SPEC-0012 v0.10 R52 gave the text embedder one
  session per workload: report it for the embedder as v0.9 said, or only for
  the shared-session components R49 now names; (3) a schema-2 envelope that
  arrives out of order (the push before the command read): append only
  numbers above the last held, or merge the read and the push by number;
  (4) keep the "Not measured faster than the CPU" string, or reword it now
  that unmeasured providers read "Not measured yet".
- Chosen: (1) the CPU-selected variant, else the first, computed once by
  `seeky_infer::selection_key`. It is the deployed graph WebGPU also runs
  (ADR-0053), it is what persisted records already use, and it equals the
  first variant for every shipped single-variant manifest; §5.16 is
  corrected. (2) Shared-session components only, as SPEC-0012 v0.10 R49
  reads: OCR reports it, the reranker selects `Query` only, and the text
  embedder reports none. The SPEC-0014 §6.4 WP-5.12 row is corrected to
  match. (3) Merge by number, keeping held events in number order and
  anchoring `first_seq` on the newest held event: the controller subscribes
  asynchronously, so a push can precede the read, and dropping the read's
  older events would lose them; for in-order envelopes this is exactly
  R98's rule. (4) Reword to "Measured, but not faster than the CPU" (pt
  "Medido, mas não mais rápido que a CPU"), the confusion that started
  D-0191.
- Revert: (1) key the first variant in `selection_key`; (2) add
  `WorkloadSplit` to the text embedder's reported refusals; (3) drop
  incoming numbers at or below the last held; (4) restore the string.
- Links: SPEC-0012 v0.10 §5.16, R49, R52; SPEC-0014 v0.12 R98, §6.4;
  D-0191, D-0197, D-0199

### D-0205 — Coverage of a folder nothing was indexed from (2026-12-03)
- By: maintainer, in chat ("implement F4 then F3", with the plan §16 F3 row
  "amend the empty-root rule"); recorded by claude-opus-5-5
- Options: (A) change SPEC-0013-R19 so the engine reports `0.0` or "not
  scanned" for a never-walked root, which needs a per-root walk marker and a
  store migration; (B) keep the engine value and have the desktop show "no
  documents indexed yet" for a root with no indexed document and no
  passages, amending SPEC-0014-R32 only.
- Chosen: B. R19's number is truthful (nothing to embed is fully embedded)
  and Implemented; what misled was the desktop reading it as "fully
  embedded 100 %" for a folder with no document. The root's document count
  is already in the projection, so no engine, store, or IPC change is
  needed. A walked folder with no supported file also reads "no documents
  indexed yet", which stays true until a file is added. SPEC-0014 goes to
  v0.13; R32 stays Open.
- Revert: drop the `not_indexed` state from `coverageView` and restore the
  v0.12 R32 text.
- Links: [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) R32;
  `apps/desktop/src/indexing/status.ts`; plan §16 F3

### D-0204 — Startup record with the fields the engine exposes (2026-12-03)
- By: claude-opus-5-5, WP-8.6
- Options: (A) hold R7 until every §4.3 field has a source; (B) emit the
  fields the engine already exposes now, under the §4.3 names, and leave R7
  Open for the rest; (C) emit the missing fields as `unknown`.
- Chosen: B. The OS, CPU, GPU, NPU and power fields come from
  `HardwareProfile`; providers, model and counts from `EngineStatus` and
  coverage. `os_version` and RAM need an OS query (`unsafe` FFI in the shell,
  which SPEC-0001 §5.3 does not exempt), and `ort_version`, `quality_tier`,
  `store_schema_version`, `ui_locale`, `data_dir_free_mb` and `git_commit`
  have no public engine or build read yet. Faking them as `unknown` (C)
  would make a parser trust a field that never carries data. The record is
  emitted by the shell, after the engine opens, on its own thread so the
  hardware probe never delays the first window; `models` is one
  `role:id:backend:device:readiness` value.
- Revert: remove `diagnostics::spawn_startup_record` from `lib.rs`.
- Links: [SPEC-0017](../../specs/SPEC-0017-local-diagnostics-and-logging.md)
  R7, §4.3; `apps/desktop/src-tauri/src/diagnostics.rs`

### D-0203 — Log filter syntax and writer without new crates (2026-12-03)
- By: claude-opus-5-5, WP-8.6
- Options: (A) `EnvFilter` for `SEEKY_LOG` and `tracing-appender` for files,
  as SPEC-0017 v0.1 §4.2/§4.4 said; (B) `Targets` for `SEEKY_LOG` and an
  in-tree rotating writer.
- Chosen: B. `EnvFilter` needs the `env-filter` feature, which adds
  `matchers` (not in the lock), and `tracing-appender` rolls by time only, so
  R3's 10 MiB file cap would need a writer of our own anyway. `Targets`
  covers what R6 asks (per-target levels, prefix match, default level) with
  the features already in the workspace. SPEC-0017 v0.2 records the syntax;
  no requirement's intent changes.
- Revert: enable `env-filter`, parse `SEEKY_LOG` with `EnvFilter`, and amend
  §4.2 back.
- Links: [SPEC-0017](../../specs/SPEC-0017-local-diagnostics-and-logging.md)
  §4.2, §4.4; `apps/desktop/src-tauri/src/logging.rs`

### D-0202 — Accept SPEC-0017 local diagnostics (2026-12-03)
- By: maintainer, in chat ("ADR-0029 is accepted (mark it accepted)", read
  as accepting the SPEC-0017 draft under ADR-0029); recorded by
  claude-opus-5-5
- Options: accept v0.1 as written; send it to a delegated reviewer first.
- Chosen: accept v0.1 as written. The maintainer accepted it directly, which
  ADR-0029 allows without a delegated reviewer. WP-8.6 is added to Phase 8.
  The open questions keep their defaults (Q1 paths always tokens, Q2 no
  native minidumps, Q3 7 days / 50 MiB).
- Revert: set SPEC-0017 back to Draft and remove the WP-8.6 rows.
- Links: [SPEC-0017](../../specs/SPEC-0017-local-diagnostics-and-logging.md),
  [plan §15](seeky-implementation-plan.md)

### D-0201 — Timestamp the Instant emission in the startup benchmark (2026-12-03)

- By: Codex, PERF-5 / PERF-8.
- Options: retain the existing v1 full-search marker, or wait for a progressive Instant result before probing semantic readiness.
- Chosen: use an Instant-only progressive session. The existing marker waited for the dense path and conflated R5 with R6. The thresholds are unchanged. The initial T2 sample retains its legacy startup readings with their scope labeled.
- Revert: restore the full-search probe and relabel its first marker as end-to-end search readiness. Do not use it to establish R5.
- Links: [Performance report](../../benchmarks/results/2026-12-03-performance-plan/report.md), [SPEC-0003 R27](../../specs/SPEC-0003-evaluation-harness.md).

### D-0200 — Complete whole companion jobs in one indexing transaction (2026-12-03)

- By: Codex, WP-3.2 / PERF-7. Independent reviewer: `llm:gpt-6@revision-unavailable` (session `/root/provider_acceptance`).
- Options: restore D-0182's cache-only companions, or amend SPEC-0007-R19 to allow the existing atomic co-commit with evidence.
- Chosen: amend R19 to allow whole ready companions to commit with the head, superseding D-0182's cache-only rule. R22 still applies to each file. The reviewer approved v0.9 after the default micro-batch and pipeline-window bounds, memory-pressure pause, rollback, supersession and shared-commit tests were explicit. ADR-0056's 32/8,192 micro-batch and 128/32,768 window defaults remain binding. Provider-specific bounds may reduce the micro-batch.
- Revert: restore the cache-only route and v0.8 of R19 together, then rerun the indexing gates.
- Links: [SPEC-0007 v0.9](../../specs/SPEC-0007-indexing-pipeline.md), [ADR-0056](../../adr/0056-indexing-batch-window-default.md).

### D-0199 — Let measured Auto choose text sessions independently (2026-12-03)

- By: Codex, WP-5.13 / PERF-4. Independent reviewer: `llm:gpt-6@revision-unavailable` (session `/root/provider_acceptance`).
- Options: collapse divergent workloads onto CPU under R49, or implement the per-workload selection in ADR-0025 and ADR-0053 through separate text sessions.
- Chosen: accept SPEC-0012 v0.10 under ADR-0029. The reviewer required the same deployed graph and variant, preserved parity and power eligibility, actual assignments in diagnostics and measured winners in the speed-test panel, and explicit benchmark gates. The revised spec addresses all findings and supersedes R49 for text embedding. Locked budgets and the pack opt-in stay in force.
- Revert: restore the shared text-session policy and v0.9 of the spec together.
- Links: [SPEC-0012 v0.10](../../specs/SPEC-0012-execution-providers-and-npu.md), [ADR-0053](../../adr/0053-webgpu-replaces-cuda.md).

### D-0198 — Index rows that outlive their passages, and passage id reuse (2026-12-02)
- By: claude-opus-5-5, at the maintainer's request in chat (field report:
  a folder card read "12,750 of 11,841 embedded"); bug fix outside any WP
- Options: (A) count only vectors whose passage exists in the single-root
  coverage poll; (B) stop the leaks at their sources, keep passage ids
  monotonic, and repair leaked stores at open; (C) give `passages.id`
  `AUTOINCREMENT` through a schema migration.
- Chosen: B. The installed index had 0 passages and 12,750 vector entries
  plus 140,342 lexical FTS rows after its root was removed: `DELETE FROM
  roots` cascaded past `vector_entries` and the external-content FTS table,
  an OCR re-run deleted replaced passages without their vectors, and a
  semantic batch could land on rows the fast lane had just replaced. Because
  SQLite reuses the highest deleted rowid, a new passage then inherited a
  dead passage's vector or terms (reproduced for the OCR path). A only hides
  the count and would cost the SPEC-0013-R19 coverage poll its 5 ms budget
  (an anti-join per poll). B fixes every source: root removal deletes each
  file the way a vanished file is deleted; OCR replacement deletes the old
  vectors; a batch naming a vanished unit skips it and leaves its jobs
  pending so the lane embeds the current passages; passage ids come from a
  `store_meta` high-water mark that only grows; open prunes in-SQLite
  vectors without a unit and rebuilds a lexical table whose row count
  differs from `passages`. C needs a table rebuild with no benefit over the
  high-water mark. Open-time cost: about 30–40 ms at 100k passages with
  nothing to repair (ad-hoc SQLite timing, not a `seeky-bench` report).
- Revert: drop `prune_dead_index_rows` from `Store::open_with`, insert
  passages without an explicit id, and restore the old `RemoveRoot`, OCR, and
  `commit_embeddings` paths; stores keep the `passage_id_high` meta row,
  which nothing else reads.
- Links: `crates/seeky-store/tests/index_leaks.rs`

### D-0196 — Where adding a folder starts its first scan (field bug F1) (2026-12-02)
- By: claude-opus-5-5, at the maintainer's request in chat (field bug F1,
  plan §16)
- Options: (A) the desktop `add_root` command registers the folder through
  `Engine::add_root`, then runs `reindex(ReindexScope::Root)` on its own
  thread; (B) `Engine::add_root` itself starts a background reconcile of the
  new root; (C) the frontend calls `reindex` after `add_root`.
- Chosen: A. SPEC-0002 defines `Engine::add_root` as registration, and the
  engine tests rely on it: the reconcile tests add a root and then run their
  own reconcile with exact counts (`first.enqueued == 256`), which a scan
  started by `add_root` would race. SPEC-0007 already composes "register,
  watch, `reindex(Root)`" for `index_path`; A is that composition for the
  user's Add folder, using the same scan as the Reindex button, so keyword,
  semantic, and OCR jobs all follow. C works too but puts the rule in the
  webview, and a failed second IPC call would leave the folder unscanned. The
  thread keeps the folder card immediate on a large folder; progress comes
  through the existing index events. A failed spawn leaves the folder
  registered and Reindex available, and never scans on the UI thread.
- Revert: make `projections::add_folder` call `Engine::add_root` only, and
  restore the two `folders.notice.added*` strings.
- Links: [plan §16](seeky-implementation-plan.md#16-immediate-next-actions),
  `apps/desktop/src-tauri/src/projections.rs`
  (`adding_a_folder_indexes_the_files_already_in_it`)

### D-0197 — Accept SPEC-0012 v0.9 and SPEC-0014 v0.12 (scoped provider diagnostics) (2026-12-02)
- By: llm:claude-opus-5-5@2026-12-02, delegated acceptance reviewer under
  ADR-0029, in a context separate from the drafter's; WP-5.12. Same model
  family as the drafter: AGENTS.md §4 prefers a different family, and none
  was available in this session; a second-family pass would strengthen it.
- Options: accept both; return them with required changes.
- Chosen: **Accepted** on the third pass. Pass 1 returned five items: the
  "unscoped" example matched no emitter (now `scope: None` is reserved and
  the reranker's refusals are reported); OCR's scope and record key were
  undefined (now one shared selection key, and no record without a matching
  descriptor); the R51 test had no seam and the failure side effect was
  unstated (now a separate rebuild step, `hw-tests` for the full path, the
  R6 bound, and no new failure state); once-per-process de-duplication broke
  "latest per scope" (now refusals come with every load decision and
  envelopes carry sequence numbers, which also fixes the desktop dropping a
  repeated identical event); R49 did not say when both workloads are
  selected (now not while paused, never for the reranker). Pass 2 found the
  sequence counter had no owner able to number the engine's refusals (now
  the engine's store numbers them and a `SequencedProviderEventSink` carries
  the number to the shell). The checklist passes: no dependency, model,
  data, or locked budget changes; `Auto`'s choices are unchanged; P1, P3,
  P8 hold.
- Revert: set both headers and the v0.9/v0.12 sections back to Draft, drop
  the acceptance changelog rows and the index text.
- Links: SPEC-0012 v0.9, SPEC-0014 v0.12, D-0193, commits `67e0200`,
  `533b739`, `c5de97b`

### D-0195 — The v1 score scale when an emission's best score is not positive (2026-12-02)
- By: claude-opus-5-5, at the maintainer's request in chat (bug fix)
- Options: (A) keep divide-by-max for all-positive lists, and min-max
  normalize a list that holds a zero or negative score (all equal → 1.0);
  (B) min-max every list; (C) hide the score in the UI.
- Chosen: A. SPEC-0002 §10.5.5 defines the v1 scale as `build_hits`'s
  divide-by-max, which assumes a positive maximum: the clamp to `1e-12`
  turned a lone reranked hit with a `-6.27` cross-encoder logit into
  `-6,270,081,996,917.73` in the result row. A keeps every positive list
  byte-identical (the frozen scale, eval runs, R37 comparisons) and changes
  only the case that was broken; both maps are monotone, so no order
  changes. B would move every existing score for no gain; C hides the
  symptom and leaves the payload wrong for every other caller.
- Revert: restore the `max_score` fold in `seeky-search/src/outcome.rs`
  and the SPEC-0002 §10.5.5 sentence.
- Links: SPEC-0002 §10.5.5; `outcome::tests::lone_negative_score_normalizes_to_one`

### D-0194 — Who fills the active generation's backlog (field bug F2) (2026-12-02)
- By: claude-opus-5-5, at the maintainer's request in chat (field bug F2,
  plan §16)
- Options: (A) at every engine open and every model load, queue a semantic
  job for each file that has no vector in the active text generation,
  skipping files already pending and skipping the step while a `building`
  generation exists; (B) the same, from Reindex only; (C) start the first
  model's generation as `building` instead of promoting it at zero vectors.
- Chosen: A. The store promotes the first model after a lexical-only start
  at zero vectors and lets coverage "grow in place" (ADR-0018, store
  `promote`), but no code made it grow: `resume_build` fills only a
  `building` generation, and reconcile and Reindex skip unchanged files.
  An installed app was left at 909 of 128,501 passages with 4,630 files
  never queued. The app loads its model lazily, so the open path queues the
  rows without a model and the rows make the lane load it. B leaves the gap
  until the user finds the button; C changes the generation lifecycle
  (SPEC-0006) for a scheduling gap. While a `building` generation exists the
  active one is about to be replaced, so its gaps are not filled (R21 keeps
  the active backlog first only for rows that exist). A pending row is not
  rewritten, so its backoff holds and a fully queued open writes nothing.
  The `disk_full_pauses_indexing_and_search_continues` fixture seeded a file
  with neither a vector nor a job (the F2 state) and expected it never to be
  embedded; it now queues both files and expects both complete.
- Revert: drop `generations::backfill_active` and its two call sites (open
  without an injected model, `resume_build`), and restore the fixture.
- Links: [plan §16](seeky-implementation-plan.md#16-immediate-next-actions),
  `crates/seeky-engine/tests/generations.rs`
  (`first_model_backfills_files_indexed_before_it_loaded`,
  `open_without_a_loaded_model_queues_the_active_backlog`)

### D-0193 — Scope provider refusals and fix the speed test's diagnostics (2026-12-02)
- By: claude-opus-5-5, at the maintainer's request in chat (SPEC-0012 v0.9
  and SPEC-0014 v0.12 drafts, WP-5.12)
- Options: (A) add a scope to `ProviderRefused`, two refusal reasons, and
  speed-test fixes, with a schema bump and the desktop half in one change;
  (B) keep schema 1 and only fix the speed test; (C) also give each
  component per-workload sessions now.
- Chosen: (A). Schema-1 refusals cannot say which model or workload they are
  about, and `NotFasterThanCpu` covers both "lost" and "never measured", so
  the desktop cannot explain them (SPEC-0014 §7.8 Q2); any such change
  alters the event shape, and R11 requires the bump. (B) leaves the main
  confusion. (C) changes what `Auto` does and its memory use, so it needs
  its own WP and a `seeky-bench` report (SPEC-0012 §7 Q14); v0.9 only
  reports the case (`WorkloadSplit`). On the maintainer's RTX 3090 the speed
  test measured the embedder at 0.87 ms CPU vs 3.24 ms WebGPU per query and
  969 vs 2,496 items/s indexing, so `Auto` keeps the embedder on CPU for
  both workloads today; v0.9 makes the UI say so. The desktop accepts
  schemas 1 and 2 so either half can be reverted alone.
- Revert: drop SPEC-0012 §2.1, §3.8, §4.6, §5.16, Q14–Q15 and the v0.9 rows;
  drop SPEC-0014 §2.6, §3.6, §4.20 and the v0.12 rows; drop the WP-5.12
  plan rows.
- Links: SPEC-0012 v0.9, SPEC-0014 v0.12, D-0191, D-0192

### D-0192 — Accept the SPEC-0014 v0.11 readable provider diagnostics addendum (2026-12-02)
- By: llm:claude-opus-5-5@2026-12-02, delegated acceptance reviewer under
  ADR-0029, in a context separate from the drafter's; WP-7.14. Same model
  family as the drafter (AGENTS.md §4 prefers, not requires, a different
  one).
- Options: accept SPEC-0014 v0.11 (R93–R97); return it with required
  changes.
- Chosen: **Accepted** on the second pass. The first pass returned it: the
  speed test loads each component on CPU and on WebGPU through the normal
  loaders, which emit `ProviderSelected` on every successful load
  (`seeky-infer` `runtime.rs`), and the engine reloads the embedder only
  lazily, so right after a test the latest selection is the test's last
  load. D-0191's statement that the "In use" rule needs no engine change is
  therefore corrected here: on schema 1, "In use" means the latest load
  (R95, §2.5, §5.16, §7.8 Q5), the §6.4 check runs after a search, and the
  later SPEC-0012 revision owns the fix (no selection events from test
  loads, an eager embedder reload, the loaded variant's label, and a
  WebGPU-provider check on the OCR branch). Also addressed: the R93 label
  takes the latest selection's `model_id`; R94 pins the column rule; §4.19
  pins the chosen-line order; §6.1 adds
  `several_providers_can_be_in_use_at_once` and maps
  `unavailable_energy_is_stated_not_estimated` to R96. The checklist passes:
  `seeky-desktop` only, no dependency, model, data, or budget change, no
  conflict with P1–P8, ADR-0012, or ADR-0015.
- Revert: set SPEC-0014 §2.5, §3.5, §4.19 and the header back to Draft, and
  drop the acceptance changelog row and the index text.
- Links: SPEC-0014 v0.11, D-0191, commits `46e984a`, `858976e`

### D-0191 — Provider diagnostics are rearranged in the UI before the engine scopes refusals (2026-12-02)
- By: claude-opus-5-5, at the maintainer's request in chat (SPEC-0014 v0.11
  draft, WP-7.14)
- Options: (A) UI only now, on the schema-1 events, then a SPEC-0012 revision
  that scopes `ProviderRefused` to a model and workload and adds a "not
  measured yet" reason; (B) engine first, then the UI; (C) hide refusals and
  energy lines.
- Chosen: (A), the maintainer's order. The maintainer found the section
  unreadable: an accelerator chosen by `Auto` carried a "Not measured faster
  than the CPU" pill, each workload appeared twice with no model named, and
  every line ended in a bare "Not measured" that is about energy. The events
  already carry `model_revision`, `variant_id`, `model_id`, and `component`,
  so grouping and the "In use" rule need no engine change. (C) would drop
  R43's refusal and energy statements. No "faster" marker is added (§7.8 Q1):
  `Auto` decides with a margin, and a marker on any difference would again
  contradict its choice. Drafted as an addendum so R1–R92 stay Accepted; it
  needs a delegated acceptance review.
- Revert: drop SPEC-0014 §2.5, §3.5, §4.19, §5.16, §7.8, the §6.1 v0.11 rows,
  the §6.4 WP-7.14 row, and the WP-7.14 plan rows.
- Links: SPEC-0014 v0.11

### D-0190 — Accept the SPEC-0014 v0.10 file-type icon addendum (2026-12-02)
- By: llm:claude-opus-5-5@2026-12-02, delegated acceptance reviewer under
  ADR-0029, in a session separate from the drafter's; WP-7.13. Same model
  family as the drafter (AGENTS.md §4 prefers, not requires, a different one).
- Options: accept SPEC-0014 v0.10 (R87–R92) as written; return it with
  required changes.
- Chosen: **Accepted** (`Accepted (delegated:
  llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029)`). The §4 step 2
  checklist passes. Vision: P3 holds (only an extension crosses IPC, nothing
  is logged or stored), P6 holds (decorative type icons, no generated
  content), P4 is stated as a provisional measurement, not a gate, and no
  other principle is touched. ADR-0015 and §4.8 hold: the command takes an
  extension, never a path, and `SHGFI_USEFILEATTRIBUTES` / `UTType` resolve
  the type without opening a file. ADR-0006: `build.rs` declares no app
  command manifest, so a new app command needs no capability, and §4.15's
  shipped `img-src 'self' asset: data:` matches `tauri.conf.json`, so a
  `data:image/png` URL needs no CSP change. ADR-0012 and §4.11: the badge
  reuses token pairs that `check-theme.mjs` already checks; no setting is
  added. ADR-0022: `windows` 0.62 (MIT OR Apache-2.0, already in the lock),
  the objc2 crates (Zlib OR Apache-2.0 OR MIT; `objc2-uniform-type-identifiers`
  is new to the lock) and the workspace `image` crate are all allowed by
  `deny.toml` with no exception. Every R87–R92 row names §6.1 tests; R87's
  four tests exist in `tests/unit/search-format-badge.test.ts`. Scope is
  `seeky-desktop` only, no locked budget moves, and §7.7 Q1–Q6 are each
  resolved conservatively. Technical claims checked: `SHGetFileInfoW` needs
  COM initialised on the calling thread, which R89 requires;
  `SHGFI_SYSICONINDEX` plus `SHGetImageList(SHIL_EXTRALARGE)` gives the
  48 px icon; `iconForContentType:` and `UTType` are macOS 11+, below the
  12.0 minimum in `tauri.macos.conf.json`; Tauri 2.12's IPC delivers a raw
  `tauri::ipc::Response` to `invoke` as an `ArrayBuffer`
  (`scripts/ipc-protocol.js`). Non-blocking findings for WP-7.13, no
  requirement text changed: (1) `invoke` resolves to an `ArrayBuffer`;
  `desktop.ts` wraps it in a `Uint8Array` and the fake transport returns the
  same shape; (2) §5.15 says a 32 × 32 tile but `.result-icon` is 30 × 32 px;
  R90's "existing fixed-size icon tile" governs; (3) `SHIL_EXTRALARGE` is
  nominally 48 px but not guaranteed, so downscale anything above 64 px to
  keep R88; (4) an icon whose colour bitmap has no alpha needs its AND mask
  applied when building RGBA; (5) on macOS draw into an `NSBitmapImageRep`
  with its own graphics context so the lookup stays off the main thread;
  (6) R89's one-lookup-per-extension rule also applies past the 256-entry
  bound, where the outcome is not stored; (7) `windows_icon_lookup_releases_its_handles`
  can count `GetGuiResources(GR_GDIOBJECTS)` across repeated uncached
  lookups (destroy the `HICON`, delete `hbmColor` and `hbmMask`).
- Revert: set the SPEC-0014 header, §2.4, §3.4, §4.8.1, and §4.18 back to
  Draft, drop the acceptance changelog row and the index text.
- Links: SPEC-0014 v0.10, D-0189, commits `8550165` and `cb2c9e6`

### D-0189 — OS file-type icons come from the shell, by extension only (2026-12-02)
- By: claude-opus-5-5, at the maintainer's request in chat (SPEC-0014 v0.10
  draft, WP-7.13)
- Options: per-file icons from the document path; type icons from the
  extension in the shell; icons bundled with the app per format; no icons.
- Chosen: type icons by extension in the shell. The maintainer asked for the
  icons the user's OS shows. Per-file icons need a path over IPC and a read
  of the user's file, which §4.8.1 and ADR-0015 forbid; a bundled set is not
  the OS's. `SHGetFileInfoW` with `SHGFI_USEFILEATTRIBUTES` and macOS
  `NSWorkspace` resolve a type from a name alone, so no user file is touched.
  Linux keeps the generic glyph in v0.10 (§7.7 Q1). The badge tones reuse the
  notice token pairs instead of adding tokens (§7.7 Q5). Drafted as an
  addendum so R1–R86 stay Accepted; it needs a delegated acceptance review.
- Revert: drop SPEC-0014 §2.4, §3.4, §4.18, §5.15 and the §4.8.1 row, and the
  WP-7.13 plan rows.
- Links: SPEC-0014 v0.10, commit `cb2c9e6` (the badge)

### D-0188 — Installing the WebGPU pack needs no restart (2026-12-02)
- By: claude-opus-5-5, at the maintainer's direction in chat (SPEC-0012-R39,
  SPEC-0014-R81)
- Options: keep "takes effect at the next start"; attach the installed
  plugin to the running registry; rebuild the registry on install.
- Chosen: attach. ONNX Runtime registers the plugin lazily on the first
  WebGPU session, so recording its path after start changes nothing that is
  already loaded and still registers one plugin per process. The engine's
  `available_backends` now reports `webgpu` from the provider layer's real
  availability instead of a hardcoded `["cpu"]`, which had made "Restart to
  use" permanent. The WebGPU loader no longer reads the default probe's
  `Unknown` GPU field as "no GPU" (an RTX 3090 was refused); the EP's adapter
  enumeration decides, failing closed to CPU. Removal still applies at the
  next start.
- Revert: restore SPEC-0012-R39 v0.7 and SPEC-0014-R81 v0.8 wording and the
  restart notice.
- Links: SPEC-0012 v0.8, SPEC-0014 v0.9

### D-0187 — Lanes show a time-remaining estimate only when it is earned (2026-12-02)
- By: claude-sonnet-5-5, at the maintainer's direction in chat (SPEC-0007 §4.4, SPEC-0014 R35)
- Options: no estimate; the UI divides `pending` by the rate; the engine
  offers `eta_s` only under stated evidence and the UI words it
- Chosen: the engine computes `eta_s` (R44) and the UI words it (R35 v0.8).
  The maintainer asked for an estimate that is precise rather than
  expectation-setting, so it exists only while it can be defended: at
  least 5 s busy and 5 jobs settled, the two halves of that span agreeing
  within 2x, not paused, reconcile `Idle` (a walk can still add jobs), the
  semantic lane only once the fast lane has nothing ready (its backlog and
  speed both change as the fast lane drains), and at most 24 h. It counts
  jobs ready now (pending minus those in backoff) over the measured rate,
  rounds up, and the UI shows a coarse minutes/hours figure worded "at this
  speed", never seconds. The UI never computes one: ADR-0015 keeps the
  decision in the engine, and a division in the UI would skip the evidence
  rules.
- Revert: drop `eta_s` from `LaneStatus`, `steady_per_second`/`eta_seconds`
  from `indexing/rate.rs`, `eta_offered` from the scheduler, and
  `indexing/eta.ts` with the two `folders.lane.eta*` strings
- Links: SPEC-0007 v0.8 R44, SPEC-0014 v0.8 R35, D-0186

### D-0186 — Lane throughput is wall-clock jobs settled per second (2026-12-02)
- By: claude-sonnet-5-5, bug fix (SPEC-0007 §4.4, R14)
- Options: keep the per-job EWMA of `(files + passages) / job busy time`;
  a wall-clock sliding window of jobs that left the queue, plus an ETA; the
  same window without an ETA
- Chosen: the wall-clock window (10 s, one-second floor, zero when idle or
  paused), no ETA yet. The folders view showed `3,582 pending` next to
  `1,197.6/s` while the lane needed minutes: the EWMA averaged each job's own
  speed, so a thousand 1 ms jobs outweighed one slow file, the time between
  jobs was excluded, passages were added to a figure divided into a file
  count, and the value never decayed when the lane stalled or drained
  (§4.4 already says `0 when idle`). A figure a user divides into `pending`
  must be the same unit and the same clock as the queue (vision: no
  misleading numbers; ADR-0012 minimal UI). An ETA is a separate UI/spec
  change and waits for the maintainer's call.
- Revert: restore the EWMA block in `finalize_settled_jobs` and drop
  `indexing/rate.rs`
- Links: SPEC-0007 v0.7, `crates/seeky-engine/src/indexing/rate.rs`

### D-0185 — The WebGPU pack ships in 1.0 at 1.65× (2026-12-01)
- By: maintainer decision (relayed in session), WP-5.11
- Question: the U4 gate measured WebGPU `sdc-s` indexing at 1.6455× T2 CPU (95 % CI 1.5397–1.7071) against ADR-0053's 2.0×; parity, S5 (1.21) and R6 (2.63 s) pass. ADR-0053 decision 10 says a failed gate means the pack is not offered in 1.0. Follow it, or ship?
- Options: not offer the pack in 1.0 (ADR-0053 as written); ship with the criterion lowered to a floor; drop the criterion.
- Chosen: ship, at the maintainer's instruction ("write an ADR that ships it at 1.65×"). ADR-0057 supersedes only the throughput criterion with a ≥ 1.5× floor, under the measured lower CI bound, so a regression toward CPU speed still fails the gate; no claim above the measured figure.
- Revert: a superseding ADR restoring 2.0×, `MIN_INDEXING_RATIO = 2.0`, and the pack's offer withheld.
- Links: ADR-0057, SPEC-0012 v0.7 R46, `docs/benchmarks/results/2026-12-01-u4-webgpu-gate/report.md`.

### D-0184 — Indexing window default 128 passages / 32,768 tokens, chosen by the sweep (2026-12-01)
- By: Wave C session, maintainer-directed ("won't a bench decide?"), WP-3.2 / WP-5.11
- Question: which default batch window should 1.0 ship, now that cross-file windows can fill it?
- Options: keep 32/8,192; take the fastest measured point (256); take the smallest size on the plateau (128).
- Chosen: 128 passages and 32,768 tokens (ADR-0056). The sweep after the claim fix shows a clear rise up to 128 on both backends and a flat plateau above it, inside single-run noise; the smaller window yields to queries sooner. The sweep also exposed the quadratic `coverage()` call in `claim()`, fixed in `f6e5168`.
- Correction (same day): the sweep's window fed the embedder's unchanged 32-passage / 8,192-token micro-batches, because no production code calls `apply_governor_hint`. A first U4 rerun with the micro-batch also raised to 128 measured slower (CPU 73.7–75.7, WebGPU 137.1–141.7 passages/s over three runs each) and was stopped; the micro-batch stays 32/8,192. The missing `apply_governor_hint` call (which also drops the `indexing_threads` hint) is a post-1.0 fix with its own measurement.
- Revert: set the two constants back; tests use longer fixtures either way.
- Links: `docs/benchmarks/results/2026-12-01-batch-sweep/report.md`, ADR-0056, SPEC-0007-R19 v0.6.

### D-0183 — OCR Stage B: ADR-0049 stands for 1.0 with O2 and S2/S5 misses reported (2026-12-01)
- By: Wave C session (U1 slice 5), WP-3.8
- Question: the OCR Stage B report measured O1 550 ms p95 (pass), O3 6.29 MB (pass), O4b 0/200 (pass), but O2 1.064 GB added RSS against 1.0 GB and, while OCR ran back to back on a normal-priority thread, S2 138.9 ms p95 against 120 ms and S5 1.82 against 1.5. O4a could not be measured (no ground truth). Does PP-OCRv6 tiny stay the default?
- Options: keep ADR-0049's default and report the misses; ship OCR default-off; shrink the detector input to cut memory.
- Chosen: keep the default, the conservative choice under the maintainer's direction that OCR work in 1.0. The S2/S5 load is an upper bound (the product runs OCR one file at a time inside the governed semantic lane); shrinking the detector would trade recall the page set cannot measure. No locked budget changes; the misses stay open in the report.
- Revert: set OCR default-off in the settings default; the pack stays optional.
- Links: `docs/benchmarks/results/2026-12-01-u1-ocr-stage-b/report.md`, ADR-0049, methodology O1–O4, S2, S5.

### D-0182 — Cross-file batch windows (SPEC-0007-R19 v0.6) before 1.0 (2026-12-01)
- By: maintainer decision (relayed in session), WP-3.2 / WP-5.11
- Question: the U4 WebGPU gate measured 0.88× CPU indexing throughput on an RTX 3090 while the GPU was genuinely in use. `sdc-s` averages about 1.03 passages per file, and R19 allowed one file per window, so almost every `embed_passages` call carried one passage and paid the per-call overhead. Keep R19, or let windows cross files?
- Options: keep one file per window (and accept that no accelerator ever sees a full batch); merge files into one commit (breaks per-file commit atomicity, R17/R22); fill the window with other ready files' passages and write their vectors to the cache only.
- Chosen: the cache-only fill, at the maintainer's direction that it land before 1.0. The head file's last window is topped up with cache-missing passages from the next ready semantic jobs of the same generation and no lower priority whose fast job has settled (not source files, not cancelled), within the batch size and token budget. Companion vectors go through the new `WriteCommand::CacheEmbeddings` (cache rows only), so each companion job still commits its own file through the cache-hit path, and the R19 intent (no low-priority ride-along) holds. The acceptance is the maintainer's own (not a delegated review). The batch-size default is not chosen by argument: `SEEKY_INDEX_BATCH_SIZE` lets `seeky-bench` sweep it, and the sweep report sets the shipped constant.
- Revert: drop the companion fill in `semantic_windows`; R19 returns to v0.5.
- Links: SPEC-0007-R19 v0.6 and §5.4, ADR-0053 decision 10, `docs/benchmarks/results/2026-12-01-u4-webgpu-gate/`.

### D-0181 — Ship the CPU OCR pack in the manifest and load it in production (2026-12-01)
- By: Wave C session (maintainer-directed release push), WP-3.8 / WP-6.8
- Question: ADR-0049 makes PP-OCRv6 tiny the default with OCR on, and first-run planning already puts an `ocr-pack` asset in the default set, but (1) the `stable` manifest named no OCR asset, (2) the draft asset release lacked the `runtime/onnxruntime/1.32.0` files the manifest names, and (3) no production code called `ModelRegistry::load_ocr_engine`, so the shipped app could never OCR.
- Options: leave OCR for a post-1.0 slice; ship it now.
- Chosen: ship it now, per the maintainer's direction that every required runtime file be downloadable on first run. (1) The manifest pins `ocr/ppocrv6-tiny/2ba1506c-2612ab37` (Apache-2.0, 6,288,120 bytes, upstream Hugging Face revisions `2ba1506c…` / `2612ab37…` with the recorded SHA-256s) with a `stage_pack` recipe; (2) the `publish-assets` workflow uploaded the missing runtime files to the draft release (it uploads to the draft only, as before); (3) `Engine::load_installed_ocr` loads the installed pack through the process provider registry at startup (off the startup path), after `apply_first_run`, and when OCR is switched on. PDFium is not added to the asset manifest: `release-bundles.yml` already bundles the pinned, verified PDFium in every installer (SPEC-0013-R24), so users never download it separately.
- Revert: remove the `ocr-pack` entry and the loader calls; scanned pages return to `ImageOnly`.
- Links: ADR-0049, SPEC-0009-R14/R27, SPEC-0013-R22/R24, `tools/model-export/recipes/ppocrv6-tiny/`.

### D-0180 — Wave C drops the 1M-passage `sdc-m` runs for 1.0 (2026-12-01)
- By: maintainer decision (relayed in session), WP-4.3 / WP-4.12 / WP-8.1
- Question: Wave C listed U6 (`sdc-m` S1–S6), the U7 `sdc-m` half (B3 scale ablations), and R1 (WP-8.1 `sdc-m` budget run). At the measured CPU indexing rate one 1M-passage pass takes 5+ hours before any perf run. Do these block 1.0?
- Options: run them at 1M passages before release; run them on a reduced corpus; defer them after 1.0.
- Chosen: defer them after 1.0. The 1.0 release cites the `sdc-s` evidence already committed (B0 perf, U7 B3 on `sdc-s`, U4). No locked budget changes: ADR-0040 values stand, and no 1.0 document may claim S1–S6, R1, R4, or Q3 at `sdc-m` scale until a later run measures them. WP-4.3, the `sdc-m` half of WP-4.12, and WP-8.1 stay In progress / Not started with this entry as the reason.
- Revert: schedule the `sdc-m` runs (plan §16 PERF QUEUE) in a later release.
- Links: plan §15.3 (WP-4.3, WP-4.12, WP-8.1), [`repo-audit-2026-12-01.md`](repo-audit-2026-12-01.md) U6/U7/R1.

### D-0179 — U12 (provisioning concurrency measurement) denied by the maintainer (2026-12-01)
- By: maintainer decision (relayed in session), WP-6.2
- Question: WP-6.2's last remainder was measuring `provisioning.max_concurrency` against the real CDN, which means repeatedly downloading the full asset set.
- Options: build a harness and measure; keep the SPEC-0013 default `3` unmeasured.
- Chosen: the maintainer denies the measurement permanently. `provisioning.max_concurrency` stays `3`, recorded as an unmeasured default (SPEC-0013 §7 Q5 closed as "not measured, by maintainer decision"). U12 is removed from the queue and is not to be re-proposed.
- Revert: a new decision-log entry by the maintainer.
- Links: SPEC-0013 §7 Q5, plan §15.3 WP-6.2, [`repo-audit-2026-12-01.md`](repo-audit-2026-12-01.md) U12.

### D-0178 — Record U9 (WP-3.9 analyzer + WP-4.6 BM25) and U7 (B3 leave-one-out ablations on `sdc-v3` dev, Q4 confirmed) (2026-12-01)
- By: maintainer-directed U9/U7 evaluation, WP-3.9/WP-4.6/WP-4.12
- Question: on `0.00%`-unjudged `sdc-v3` dev with the ADR-0054 default (`60.85`), do `AnalyzerRouting`, BM25 `k1`/`b` tuning, or any leave-one-out ablation change the 1.0 progressive stack, and does Q4 hold?
- Evidence: (1) `U9`: `SEEKY_ANALYZER_POLICY=by-document-language` is byte-identical (`60.85`, `+0.00 [+0.00, +0.00]`) to `uniform` on mixed-language `sdc-s`; BM25 `k1`/`b` other than `1.2/0.75` fails closed on SQLite FTS5 per ADR-0046. (2) `U7` (B3 on `sdc-s`): ablating ADR-0054 fusion drops `−8.93 [−12.45, −5.74]` (`60.85 → 51.92`); ablating dedupe causes Q4 `CollapsibleDuplicateRate@10` to jump 9.2× from `0.60%` to `5.52%` (failing ≤ 5%) while `FamilyRecall@10` drops `58.49% → 57.76%`; turning MMR back on drops `−1.62 [−2.86, −0.66]` with no collapsible-duplicate benefit; ablating the document layer is `0.00` on short-doc `sdc-s` (1.03 chunks/doc).
- Chosen: confirm the 1.0 progressive stack (ADR-0054 + ADR-0051 + dedupe + document layer; reranker opt-in `D-0177`) with Q1, Q2, and Q4 (`0.60% ≤ 5.0%`, higher family recall) all met on `sdc-v3` dev (`sdc-s`). `sdc-m` scale ablations remain a quiet-window PERF QUEUE item.
- Revert: N/A (evidence record; no default changed).
- Links: [`2026-12-01-u9-analyzer-bm25/report.md`](../../benchmarks/results/2026-12-01-u9-analyzer-bm25/report.md), [`2026-12-01-u7-b3-ablations/report.md`](../../benchmarks/results/2026-12-01-u7-b3-ablations/report.md), ADR-0036, ADR-0046, ADR-0051, ADR-0054.

### D-0177 — WP-4.8 (`U5`) reranker decision: default-off for 1.0, opt-in `10×1` pack in Settings (2026-12-01)
- By: maintainer-directed U5 evaluation, WP-4.8
- Question: does `hs-rerank-1` on top of the ADR-0054 progressive default (`60.85` on `sdc-v3` dev) clear Q6/S6 for default-on, or stay off / opt-in?
- Evidence: `hs-rerank-1/6bc7caf4` (`cross_encoder-fp32`, CPU parity passed, ORT 1.32.0; fixed negative-logit rejection in `rerank_calibrate` in `aac313a`) measured on `0.00%`-unjudged `sdc-v3` dev (168 queries): `u5-rerank-5x2` scored `61.06` (`+0.22 [-1.44, +2.00]`, 380 ms/q avg); `u5-rerank-10x1` scored `61.73` (`+0.89 [-1.30, +3.19]`, 352 ms/q avg, `MRR@10` 70.32 vs 69.21, `cross_language` +6.37, `exploratory` +15.08). Neither clears Q6 (`≥ +3.0`, CI > 0); both fit well under S6 (1,500 ms), so WP-2.3 is not triggered.
- Chosen: keep `rerank.enabled = false` in the 1.0 default (saving ~195 MB default download) and offer `hs-rerank-1` (`documents = 10, passages_per_document = 1, max_pairs = 10`) as an **opt-in** pack toggleable in Settings (per maintainer direction).
- Revert: enable `rerank.enabled = true` by ADR if a stronger reranker clears Q6 on `sdc-v3` dev.
- Links: [`2026-12-01-u5-reranker/report.md`](../../benchmarks/results/2026-12-01-u5-reranker/report.md), ADR-0027, `aac313a`.

### D-0176 — SPEC-0014's command inventory names the two first-run commands, editorially (2026-12-01)
- By: `vibe:orchestrator`, WP-6.8/WP-7.4 records (audit B1)
- Question: `plan_first_run` and `apply_first_run` are declared by SPEC-0013
  §5.1 and registered in the typed client, but SPEC-0014 §4.8.1's inventory of
  commands did not list them, and §7.4 Q2 says the transport addendum "is
  exactly these eight items, and nothing else". Name them in SPEC-0014, or
  leave the inventory short of the client?
- Options: (A) add them as ordinary inventory rows and extend the addendum;
  (B) add a clarification paragraph that names them, says SPEC-0013 §5.1 owns
  their payload, and keeps the addendum at eight items; (C) leave the spec
  alone and let the boundary test carry a comment.
- Chosen: (B). The commands exist to make the first run possible (ADR-0018,
  ADR-0042) and their payload is specified in SPEC-0013, so SPEC-0014 owns
  nothing new here; naming them keeps the inventory matching the typed client
  without reopening a scope list a reviewer closed. (A) would enlarge the
  addendum, which is an amendment with its own review; (C) leaves a reader of
  SPEC-0014 unable to find a command the app registers.
- Revert: delete the paragraph and the changelog row; no requirement text
  changes either way.
- Links: [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) §4.8.1;
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) §5.1;
  `apps/desktop/tests/unit/api-boundary.test.ts`;
  [PR #149](https://github.com/bgeneto/seeky/pull/149)

### D-0174 — R39 and R42 are not Implemented while their `hw-tests` rows are missing, so WP-5.10 stays In progress (2026-12-01)
- By: `vibe:orchestrator`, WP-5.10 records (audit B5); reviewer of the lane's own proposal
- Question: lane A5 implemented WP-5.10's eight missing hardware-free tests and
  proposed closing WP-5.10 as Done and marking SPEC-0012 R39 and R42
  Implemented "for their hardware-free rows". R39 and R42 also name a
  `hw-tests` row each (`webgpu_cpu_provider_matches_cpu_reference`,
  `webgpu_default_embedder_meets_parity_tolerance`), and neither exists.
- Options: (A) take the proposal as written and let the CI check fail; (B) take
  it and excuse the two names in `tools/spec-tests/known-missing.txt`; (C) keep
  R39 and R42 out of Implemented until their `hw-tests` rows exist, record what
  is done in their own cells, and leave WP-5.10 In progress; (D) write the two
  hardware tests here without hardware.
- Chosen: (C). `tools/spec-tests --check` reads a status cell by its prefix, so
  "Implemented (hardware-free rows…)" enforces every name the requirement
  lists; the honest record is that the requirement is not fully proven. (B)
  grows the debt ledger to make a check pass, which its own README forbids.
  (D) cannot be honest: both names need a real 1.32 runtime and, for R42, the
  WebGPU pack and a supported GPU, which is WP-5.11's lane and this
  workstation's quiet window. The same reasoning removed the five ledger
  entries the lane's new tests made stale, which is the only direction that
  file may move. R40, R41, R43, R44 and R45 are Implemented with their named
  tests, and the eight audit-B5 names exist, so WP-5.10's remainder is exactly
  R39's and R42's hardware rows.
- Revert: set R39/R42 to `Implemented (WP-5.10 hardware-free rows…)` and close
  WP-5.10 in plan §15.3, and put the two names back in the ledger.
- Links: [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md) §3, §6.1;
  `tools/spec-tests/known-missing.txt`; [PR #150](https://github.com/bgeneto/seeky/pull/150);
  audit 2026-12-01 B5

### D-0175 — The 1.0 NPU surface is hidden, not deleted (2026-12-01)
- By: `vibe:orchestrator`, WP-7.12/WP-5.10 (audit B6), under
  [ADR-0038](../../adr/0038-release-1-0-cpu-only-npu-deferred.md)
- Question: Settings still offers "NPU — Intel AI Boost · OpenVINO" and a
  diagnostics row for an OpenVINO IR path, although 1.0 registers no OpenVINO
  execution provider, ships no IR, and reports an empty `npu_model`. Hide the
  surface, or keep it as "not available in 1.0"?
- Options: (A) hide the option and the row, keep the wire values; (B) keep both
  and label them unavailable; (C) delete `npu` from the policy enum, the status
  payload, and the catalogues.
- Chosen: (A). ADR-0038 defers the NPU to post-1.0 without removing the
  provider identity, so `policyOptions` drops the `npu` entry and `pathRows`
  drops the IR row while `PolicyId`/`selectedPolicy` still accept `npu` and
  `Status::npu_model` stays on the wire; the engine is untouched and
  `seeky-infer` still answers an explicit `npu` with a typed refusal, now
  locked by `explicit_npu_request_keeps_a_typed_refusal`. (B) advertises a
  capability that cannot work and contradicts P6's honesty rule for the UI;
  (C) removes a wire contract the post-1.0 bake-off (WP-5.2) will reuse and
  makes an older shell incompatible for nothing.
- Revert: restore the `npu` entry in `policyOptions` and the IR row in
  `pathRows` and delete the two hiding tests.
- Links: `apps/desktop/src/settings/providers.ts`, `status.ts`;
  `apps/desktop/tests/unit/settings-npu.test.ts`;
  [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) R80-R86;
  [PR #150](https://github.com/bgeneto/seeky/pull/150); audit 2026-12-01 B6
### D-0173 — Propose ADR-0054 (`u0b-cand-b` query-class-weighted fusion default) after U0b wins on `sdc-v3` and `sdc-smoke-v1` (2026-12-01)
- By: maintainer-directed U0b experiment, WP-4.7
- Question: does query-class-weighted RRF resolve the `sdc-v3` cross-lingual RRF dilution (`D-0169`) and satisfy ADR-0035 decision 3?
- Evidence: on `sdc-v3` dev (`0.00%` unjudged, 168 queries), `u0b-cand-b` (`conceptual: 3.0/1.0/0.1`, `identifier: 1.0/1.0/0.1`, `mixed/navigational: 1/1/1`, `MMR off`) scores **60.85** weighted nDCG@10: **`+8.93 [+5.74, +12.45]`** over `q1-mmr-off` (51.92), **`+16.23 [+12.21, +20.48]`** over BM25-only (44.62), **`+25.15 [+18.84, +31.43]`** over dense-only (35.70), with every language slice strictly positive (`cross_lingual` `+16.62 [+3.35, +32.42]`, `non_latin` `+13.55 [+1.65, +28.57]`) and zero significant category regressions. Confirmed on the second fixed `dev` set `sdc-smoke-v1` (`pt` +11.56, `en` +5.49, `cross_language` +7.12, `MRR@10` +16.52).
- Chosen: commit the U0b report and propose [ADR-0054](../../adr/0054-query-class-weighted-fusion-default.md) (`Proposed`) for independent acceptance review under ADR-0029 before flipping `FusionConfig::default()`.
- Revert: reject ADR-0054 and keep `FusionKind::Rrf`.
- Links: [`2026-12-01-u0b-fusion-crosslingual/report.md`](../../benchmarks/results/2026-12-01-u0b-fusion-crosslingual/report.md), [ADR-0054](../../adr/0054-query-class-weighted-fusion-default.md), D-0169.

### D-0172 — SPEC-0010-R8 stays in force while ADR-0041 is Proposed, so the tie-order rework waits for the RC (2026-12-01)
- By: `vibe:orchestrator`, no work package: precedence and release scope, ADR-0029 (audit C-A1)
- Question: ADR-0041 (checkout-independent tie order, D-0099) is Proposed and
  cannot be accepted as written (D-0164). Its rule would change the ranked
  order that SPEC-0010-R8 specifies today, and implementing it needs a new
  `rel_path` on a `seeky-core` hydration type plus a SPEC-0010 R8 amendment
  and a P4 statement. Does that work belong in front of the Windows 1.0
  release candidate?
- Options: (A) implement ADR-0041's rule now, amending R8 first; (B) keep R8
  as the order in force, leave ADR-0041 Proposed with its twelve edits, and
  schedule the rework after the RC; (C) drop ADR-0041 altogether.
- Chosen: (B). AGENTS.md §2 puts Accepted specs above a Proposed ADR, so while
  the two disagree R8 is the contract the code must meet, and R8's
  ascending-stable-ID tie-break is what `ties_are_broken_by_stable_ids`
  already proves. The rework touches `seeky-core`, `seeky-store`,
  `seeky-search`, and two Accepted specs' text, which is a lane of its own and
  not a release-candidate fix; nothing in the 1.0 criteria depends on the
  order being checkout-independent (benchmarks run on one checkout, and the
  defect is recorded as D-0099 either way). (A) would put an unaccepted
  decision in front of an Accepted requirement mid-release; (C) throws away
  correct evidence and a correct diagnosis.
- Revert: delete plan §16's C-A1 row and re-enter it in a release wave; no
  document text changed.
- Links: `docs/adr/0041-checkout-independent-order-and-identity.md`;
  SPEC-0010-R8; D-0099, D-0164; audit 2026-12-01 C-A1. The number is D-0172
  because lane A2's path grant took D-0170 and D-0171 in the same hour; the
  next free number is D-0173.

### D-0171 — OCR runs inside the semantic lane, not in a lane of its own (2026-12-01)
- By: orchestrator (maintainer-directed), WP-3.8 slice 3, lane A2
- Question: the lane A2 brief (`agent-briefs.md` §12) says "the OCR lane in
  the scheduler (its own lane and priority)", but SPEC-0009 v0.5 (Accepted)
  R22 and §4.4 schedule OCR as the semantic lane's work under SPEC-0007's lane
  model and state "this spec adds no lane or priority rule"; SPEC-0007 has
  exactly Fast, Semantic and Visual. Which one does the worker implement?
- Options: (A) follow the brief and add an OCR lane; (B) follow the spec: OCR
  rides the semantic job, at most `ocr.concurrency` pages in flight, the
  governor checked between pages (`paused` starts no new page, `full_speed`
  raises concurrency to the maximum and never changes the tier).
- Chosen: (B). An Accepted spec outranks the plan and the briefs (AGENTS.md §2;
  the briefs are operational, not binding), and SPEC-0009's own changelog (B6)
  and §7 Q9 removed lane priority from R22 on purpose: a sub-priority, if OCR
  ever needs one, is an `IndexJob.priority` value SPEC-0007 defines. The brief
  is corrected in the same commit as this entry. The R22 §6.1 tests
  (`paused_governor_starts_no_ocr_page`,
  `full_speed_raises_concurrency_but_not_the_tier`,
  `ocr_never_exceeds_the_configured_concurrency`) prove it.
- Revert: amend SPEC-0007 to add a lane (a spec change with its own
  acceptance review); the brief alone can never add one.
- Links: [SPEC-0009 v0.5](../../specs/SPEC-0009-ocr-asset-pack.md) R22, §4.4,
  §7 Q9; [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md);
  `docs/plans/agent-briefs.md` §12 lane A2

### D-0170 — Lane A2 gains three unowned paths; the OCR tables become schema step 5; engine wiring waits for A1 (2026-12-01)
- By: orchestrator (maintainer-directed), WP-3.8 slice 3, lane A2, AGENTS.md
  §4 "Parallel agents" rule 2
- Question: WP-3.8 slice 3 cannot be delivered inside lane A2's owned paths.
  It needs (1) SPEC-0007 v0.5 amendment A-3 in `seeky-core/src/indexing.rs`
  (`IndexerEvent::JobFinished { .., ocr: Option<OcrJobSummary> }` and
  `JobTrigger::CapabilityReady`), not yet in code; (2) the `ocr_files` and
  `ocr_pages` tables in `seeky-store/src/schema.rs` (SPEC-0006 v0.4,
  SPEC-0009 A-2), which D-0057 placed at step 4, but step 4 is already the
  search history migration (`HISTORY_SCHEMA = 4`, SPEC-0002 §11.4.3);
  (3) the seam that hands an `OcrEngine` and `OcrConfig` to the semantic-lane
  executor, in `seeky-engine/src/session.rs` plus `engine.rs`/`config.rs`,
  which lane A1 owns this wave. The brief's stop condition ("a store schema
  step needs its own decision") fired.
- Options: (A) deliver only the tested OCR component and leave every
  integration test open; (B) add `seeky-core/src/indexing.rs` and `schema.rs`;
  (C) add those, `session.rs`, and A1's `engine.rs`/`config.rs`; (D) add
  `seeky-core/src/indexing.rs` (A-3 types only), `schema.rs` (OCR step only)
  and `session.rs` now, and the few OCR lines in `engine.rs`/`config.rs` plus
  the integration tests after A1 merges, on the same branch.
- Chosen: (D). No other Wave A lane owns `seeky-core/src/indexing.rs`,
  `seeky-store/src/schema.rs` or `seeky-engine/src/session.rs` (A1 and A5
  briefs checked), so granting them keeps paths disjoint; only
  `engine.rs`/`config.rs` collide, and A1 is the critical path. A2's PR stays
  Draft until it rebases on A1 and adds the engine wiring and the
  integration-level tests (R11, R14, R20, R21, R25, R27, R28), so the slice
  still merges whole. The OCR tables take migration step 5 (`user_version`
  5): the same additive, forward-only step SPEC-0006 v0.4 specifies, one
  number later, as D-0057 did when step 3 was taken; the `SchemaTooNew` test
  becomes a v4 binary against a v5 store. The orchestrator renumbers
  SPEC-0006 §4.2 (step 4 → 5 and its §6.1 test names) and SPEC-0009 A-2 in
  the records commit of A2's PR, so no spec names a test the tree does not
  have. (A) leaves finished work unmergeable without need; (C) breaks the
  ownership rule on A1's files mid-wave.
- Revert: move the OCR tables to whatever step is free when the change is
  reverted, and return the three paths to the orchestrator; A1 is unaffected.
- Links: `docs/plans/agent-briefs.md` §12 lanes A1, A2, A5; D-0057, D-0167;
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)
  §4.2; [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md) A-3;
  [SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md) A-2

### D-0169 — Publish `sdc-v3` dev pool (`pool_unjudged = 0` on 8,110-doc index) and isolate cross-lingual RRF dilution (2026-12-01)
- By: maintainer-directed pool refresh, WP-1.4/WP-4.9
- Question: after eliminating `sdc-v2` pooling bias (D-0151) on the 8,110-document structured-extractor index, what do the same-index Q1/Q2 numbers show?
- Evidence: pooled top-20 across 5 same-index runs (`new-lexical-only`, `new-dense-only`, `q1-mmr-off`, `structure-384-48`, `q1-fusion-ident-mmr-off`), drafted 3,178 delta pairs (`Inkling-2-Mini`), reviewed 209/211 (`deepseek-v4.1-flash`), adjudicated 1,515/1,515 (`gemini-4-neon`), and published `bench/qrels/sdc/sdc-v3/` (`state: frozen`, `pool_unjudged: 0`, +2,398 doc / +2,706 passage judgments, `test` untouched). On `sdc-v3` dev (`0.00%` unjudged@10): `q1-mmr-off` scores **51.92** (+7.30 vs BM25-only 44.62, +16.22 vs dense-only 35.70, +1.74 vs MMR-0.25 50.18), and `q1-fusion-ident-mmr-off` scores **58.08** (+6.16 over `q1-mmr-off`). On `cross_language`, `new-dense-only` scores **48.16** vs **12.80** for equal-weight 3-channel RRF (`−35.36`), proving same-language `lexical`+`filename` matches bury single-channel `dense` cross-lingual hits.
- Chosen: publish `sdc-v3` as the clean dev judgment set for the 8,110-document index, and target the real cross-lingual RRF dilution (`dense-only 48.16` vs `RRF 12.80`) plus the identifier-emphasis fusion candidate (`58.08`) in the next measured ranking experiment.
- Revert: keep `sdc-v2` as the active dev set (`sdc-v2` is untouched).
- Links: [`2026-12-01-sdc-v3-q1/report.md`](../../benchmarks/results/2026-12-01-sdc-v3-q1/report.md), `bench/qrels/sdc/sdc-v3/`, D-0151.

### D-0168 — This run delivers a Windows 1.0 release candidate; WP-8.3 stays a 1.0 target (2026-12-01)
- By: `vibe:orchestrator`, no work package: scope, ADR-0029
- Question: the 2026-12-01 audit orders the remaining work without saying which
  platforms this run must deliver. WP-8.3 (the macOS and Linux ports) is the one
  large work package that cannot be done on this workstation, and the vision
  promises "macOS and Linux as cross-platform targets before 1.0 GA". Does this
  run drop it, defer it, or carry it?
- Options: (A) treat 1.0 as Windows-only and rewrite the vision's promise (hard
  stop: vision is P1-P8 material); (B) deliver a Windows 1.0 release candidate in
  this run and keep WP-8.3 a 1.0 target, unstarted and unclaimed; (C) block the
  run on the ports.
- Chosen: (B). Nothing here changes the vision or a locked budget: WP-8.3 keeps
  its row and its status, the macOS and Linux CI jobs stay green, and every
  record says which platform a claim was measured on, so a Windows result is
  never presented as a cross-platform one. Option (A) needs the maintainer;
  (C) stops everything for hardware this workstation does not have (ADR-0029
  hard stop: physical hardware).
- Revert: none; the vision and the plan's Phase 8 rows are untouched.
- Links: `docs/plans/repo-audit-2026-12-01.md` progress table; plan §16, WP-8.3

### D-0163 — The abandoned code-indexing-toggle branch is reduced to a bug fix against SPEC-0008-R6 (2026-12-01)
- By: `vibe:orchestrator` (audit H2, U14), no work package: a bug fix
- Question: the unmerged branch `wp/7.6-code-indexing-toggle` carries SPEC-0002
  v2.2 and SPEC-0014 v0.6 "code-indexing transport" requirements, an engine
  accessor/setter and a Settings switch. `main` delivered the same feature under
  PRs #141/#144, and D-0151 and SPEC-0014 v0.6 now mean other things there
  (SPEC-0002 R50-R60 are search history). What is salvaged?
- Options: (A) renumber the whole amendment as a new spec revision and merge
  it; (B) salvage only what `main` lacks and express it as the bug it is
  against the requirement text `main` already has; (C) drop the branch.
- Chosen: (B). `main` already has `Engine::code_indexing`/`set_code_indexing`,
  the two shell commands and the Settings control (SPEC-0014-R63), and
  SPEC-0008-R6 already requires that a source file is never extracted, chunked,
  embedded, or indexed while the setting is off. The one behaviour `main`
  misses is enforcement on the lane: a `Code` job queued by an enabled session
  and claimed after the setting was turned off was executed, so a source file
  gained a row while the setting was off, and a job that committed while the
  disable path was reading kept its row. Both are fixed inside R6 with the
  regression test `code_job_claimed_after_disabling_creates_no_row`
  (`crates/seeky-engine/tests/settings_surfaces.rs`); no requirement text
  changes, so no acceptance reviewer is needed, and R6's status note records
  where its tests live and the SPEC-0007 §7 Q11 limit of the removal. Option (A)
  would rewrite numbers for behaviour that is already specified, which is the
  lower document claiming more than the higher one (AGENTS section 2).
- Revert: delete the `wp/7.6-code-indexing-gate` branch. The abandoned worktree
  and the `wp/7.6-code-indexing-toggle` branch are removed in every option.
- Links: audit 2026-12-01 H2, U14; SPEC-0008 v0.7 R6; `wp/7.6-code-indexing-gate`
### D-0167 — Wave A runs three lanes and A3 waits for A1 on one shared file (2026-12-01)
- By: `vibe:orchestrator` (audit Wave A), ADR-0029, AGENTS.md §4 "Parallel agents" rule 2
- Question: the audit's Wave A pairs A1 (the release asset path, which must own
  `apps/desktop/src-tauri/src/lib.rs` to register the first-run command) with A3
  (search history, which needs the same file for its six command registrations).
  Two concurrent lanes may not own one path. What runs in Wave A?
- Options: (A) run A1, A2, A3 and A5 as the audit lists them and let one lane
  wait on the other's file; (B) run A1, A2 and A5 in Wave A and start A3 as soon
  as A1 merges; (C) give lib.rs to A3 and make A1's command a stub for A3 to
  register.
- Chosen: (B). The registrations sit in one `tauri::generate_handler!` block, so
  two lanes editing it means a hand-merged list in the one file where a mistake
  is a runtime "command not found" and not a compile error. A1 is the critical
  path (a release build cannot search semantically without it) and A3 loses
  nothing by starting last: its engine and store side is merged, and its spec
  version does not move. A2 and A5 own disjoint paths and run alongside A1 under
  the four-lane ceiling. Option (A) breaks the ownership rule; (C) spreads one
  work package across two lanes and leaves a dead command registered for a wave.
- Revert: start A3 in parallel anyway; nothing else changes.
- Links: `docs/plans/agent-briefs.md` §12; audit 2026-12-01 Wave A, B1, U2

### D-0165 — The second D-0140 is renumbered D-0166 (2026-12-01)
- By: `vibe:orchestrator` (audit C-D4), no work package: a record repair
- Question: `D-0140` named two different decisions (ADR-0048 accepted; Appendix A
  lists every light-markup variant). Entries are never edited, so how is the
  collision repaired?
- Options: (A) leave both; (B) renumber the second one and record the renumber
  in a new entry; (C) renumber both.
- Chosen: (B). A duplicated ID breaks `grep` and every cross-reference, and the
  numbering is an index, not a decision: the second entry keeps its text and
  gains the next free number, D-0166, while this entry states what happened and
  why. Nothing cites the second D-0140 by that number except SPEC-0008's
  Appendix A note, which names the decision, not the ID. Option (A) leaves the
  history unsearchable; (C) would break the references that already name the
  first D-0140 correctly.
- Revert: rename D-0166 back to D-0140 and delete this entry.
- Links: audit 2026-12-01 C-D4; SPEC-0008 Appendix A; ADR-0048

### D-0164 — ADR-0041 is accepted with required changes; it stays Proposed until twelve edits and a re-review land (2026-12-01)
- By: `vibe:orchestrator`; reviewer: a separate Vibe child session, `llm:vibe-subagent@2026-12-01`, read-only, did not write the document (audit C-A1)
- Question: ADR-0041 (checkout-independent order and document identity, D-0099/D-0100) has been Proposed since 2026-11-30 and D-0099's tie instability depends on it. Accept, accept with changes, or reject?
- Options: (A) accept as written; (B) accept with required changes, keep Proposed until they land, re-review; (C) reject.
- Chosen: (B). The reviewer's verdict (full text in the review, 11 blocking and 7 non-blocking findings) is that the direction is sound and conflicts with no vision principle or Accepted ADR, but the document cannot be accepted as written: rule 2 amends SPEC-0010-R8 without naming it; its proposed order puts `passages.id` (an insertion-ordered rowid) before `doc_id`, which reintroduces exactly the rebuild dependence the ADR rejects; two claims about this tree are false (`doc_id` is not the primary key, and no hydration type carries a root-relative path, so rule 2 needs a new `seeky-core` interface field and a P4 impact statement); rule 4 cannot fix D-0100 because `read_sidecar` rejects any `schema_version != 1` and a manifest hash does not separate the two trees the reports cannot tell apart; and it names no test, no owning work package, and no smoke-gate re-baseline position. The twelve edits are the rework lane in plan §16; the ADR keeps its Proposed status with the review recorded, and a fresh reviewer must pass it before it is accepted. Option (A) would lock a rule the code cannot implement as written; (C) would throw away correct evidence and a correct diagnosis of D-0099.
- Revert: nothing to revert; the ADR's decision text is untouched.
- Links: `docs/adr/0041-checkout-independent-order-and-identity.md`; SPEC-0010-R8, SPEC-0002 §5.5, SPEC-0006 §4.2; audit 2026-12-01 C-A1

### D-0162 — Six work packages close as Done with their leftovers moved to the row that owns them, and two go back to In progress (2026-12-01)
- By: `vibe:orchestrator` (audit C-P6, C-P7, C-P8, C-P11), plan §15.1 rule 1
- Question: the plan's §15.3 rows for WP-2.6, 2.11, 2.12, 3.9, 4.1 and 4.9
  are In progress although every deliverable in §7 is merged; what remains in
  each is a measurement that another work package owns or one §16 lists.
  WP-4.2 and WP-5.10 are marked Done although an open requirement sits in
  their own row.
- Options: (A) leave every row as it is and let §15.3 stay wrong; (B) close
  the six with the leftover named and the owning row pointed at, and reopen the
  two whose requirement is not proven; (C) close all six and drop the
  leftovers silently.
- Chosen: (B). Rule 1 says a WP is Done when every §7 deliverable is merged and
  partial delivery is In progress with the remainder in Notes; none of the six
  has an undelivered §7 item, so keeping them open misreports the programme and
  the measurement leftovers are invisible. Each leftover is now named with the row
  that owns it: the deployed-pack challenger rerun (WP-2.6 Stage C leftovers)
  and the `sdc-v2`/`mldr-pt` analyzer rerun (WP-3.9) go to plan §16's PERF
  QUEUE, WP-2.11's GPU-tier screening goes to WP-5.2 to WP-5.6 (Deferred
  post-1.0 by ADR-0038), WP-4.1's rerank-pair cancellation to WP-4.8 and its
  duplicate clustering to WP-4.5, WP-4.9's Q7 candidate to WP-4.12 (ADR-0051
  ships MMR off and the Phase 4 exit allows a failing mechanism to ship
  disabled), and WP-2.12's two findings are closed by WP-1.2 and WP-2.1.
  WP-4.2 goes back to In progress because the engine passes
  `QueryEnvironment::default()`, so `ext:`, `in:`, and pt/en relative dates
  never work in the app (audit B2, SPEC-0010 R13 to R22). WP-5.10 goes back to
  In progress because SPEC-0012 R39 to R45 are Open and eight named tests do
  not exist (audit B5). WP-2.3 becomes Not triggered, its condition (reranker)
  still pending WP-4.8 S6. Option (C) is refused: it would delete the evidence
  of work that is still owed.
- Revert: set the eight rows back in plan §15.3. Nothing outside the plan
  changed with them.
- Links: audit 2026-12-01 C-P6, C-P7, C-P8, C-P11; plan v2.3 §15.2, §15.3

### D-0160 — The WebGPU pack is staged from pinned PyPI wheels and published to the draft asset release (2026-11-30)
- By: `llm:deepseek-v4.1-flash`, ADR-0053, SPEC-0013 v0.8, SPEC-0014 v0.7
- Question: how does WP-6.8 obtain the MIT WebGPU plugin without committing a
  binary or accepting a vendor runtime, and how is it installed?
- Options: (A) commit the plugin/DXC/Agility files under a recipe; (B) add a
  `wheel_member` staging source that downloads the pinned PyPI wheel, verifies
  the wheel SHA-256, and extracts only the named members; (C) require a manual
  upload outside the publisher.
- Evidence: the three platform wheels are on PyPI (Windows 18,122,790 B;
  Linux x86_64 7,244,584 B; macOS universal2 5,069,045 B), and staging the
  committed recipes reproduced all 21 manifest files byte-for-byte. The local
  publisher wrote the same canonical manifest (`a65cf942…`) and the draft
  `assets-stable-2026.12.01` release now holds 17 content-addressed files.
  Each pack carries a Seeky-authored `SEEKY-NOTICE.txt` naming ONNX Runtime,
  Dawn, DXC, and the Agility SDK; the upstream `ThirdPartyNotices.txt` still
  ships as an extra file. The ONNX Runtime and plugin are MIT; no NVIDIA origin
  or terms acceptance is involved.
- Chosen: (B). It keeps the repository free of binaries, makes the CI publish
  workflow reproducible, and keeps the pack a normal `allowed` asset.
  `FileRole::RuntimeData`/`RuntimeAuxiliary` were added for DXC and the Agility
  core so a pack can carry several non-model runtime files without duplicate
  roles.
- Revert: remove the three `ep/webgpu/…` manifest assets and recipes, delete the
  draft release files, and remove the `wheel_member` staging source; the CPU
  product is unchanged.
- Links: ADR-0053, SPEC-0013-R39–R42, `tools/model-export/recipes/webgpu-ep-*`,
  `docs/benchmarks/results/2026-11-30-webgpu-bekko/summary.md`.

### D-0159 — CUDA is removed and WebGPU is the only 1.0 GPU path (2026-11-30)
- By: `llm:deepseek-v4.1-flash`, ADR-0053, SPEC-0012 v0.6, SPEC-0013 v0.8, SPEC-0014 v0.6
- Question: should 1.0 keep the accepted but unimplemented CUDA pack, add
  WebGPU beside it, or replace CUDA with WebGPU?
- Options: (A) keep ADR-0050's CUDA pack; (B) ship CUDA and WebGPU; (C) replace
  CUDA with the native WebGPU EP and remove every CUDA path.
- Evidence: the WP-5.8/5.9/6.7/7.11 branches are at `origin/main` (no CUDA
  implementation). A probe on the RTX 3090 workstation ran the deployed Bekko
  A8M graph on ORT 1.32.0 + WebGPU 0.6.0 with min cosine 0.999770 (threshold
  0.99), 221 WebGPU nodes including all 25 MatMul, and 512-token p95 4.21 ms
  vs 21.83 ms CPU. The plugin archive is 18.1 MB Windows x64 / 7.2 MB Linux
  x64 and MIT; the CUDA stack is 1.5–2.5 GB and proprietary.
- Chosen: (C). It reaches NVIDIA, AMD, Intel, and Apple GPUs through one
  provider, needs no vendor origin or terms acceptance, and removes the
  unimplemented CUDA surface instead of freezing it again. The maintainer
  directed the replacement in session on 2026-11-30.
- Revert: restore ADR-0050 and SPEC-0012 v0.5, re-add `ProviderKind::Cuda`,
  `Backend::Cuda`, and the CUDA pack rows; no data migration is needed because
  no CUDA vectors or indices exist.
- Links: [ADR-0053](../../adr/0053-webgpu-replaces-cuda.md), SPEC-0012 v0.6,
  SPEC-0013 v0.8, SPEC-0014 v0.6, plan WP-5.10/5.11/6.8/7.12.

### D-0158 — ONNX Runtime 1.32 and `ort` 2.0.0-rc.15 are the WebGPU runtime pair (2026-11-30)
- By: `llm:deepseek-v4.1-flash`, ADR-0053, SPEC-0012-R39
- Question: which ONNX Runtime and Rust binding make the native WebGPU plugin
  loadable while keeping the CPU path and Cargo.lock coherent?
- Options: (A) stay on ORT 1.22 / `ort` rc.10 and use the legacy provider-name
  call; (B) upgrade to ORT 1.32 / `ort` rc.15 and register the plugin through
  the EP-plugin API (`Environment::register_ep_library` +
  `SessionBuilder::with_devices`); (C) keep ORT 1.22 and add a raw FFI shim.
- Evidence: `ort` rc.15 exposes the plugin API and binds ORT 1.31 (API-31);
  ORT's C API is backward compatible, and a standalone probe loaded the 1.32
  runtime with those bindings, registered WebGPU 0.6.0, and reproduced the
  deployed graph's vectors at cosine 0.999999999999. The legacy call in (A)
  cannot see a plugin EP.
- Chosen: (B). It is the supported path, removes the raw-FFI shim, and keeps
  one runtime for CPU and WebGPU. SPEC-0012-R39 requires a `hw-tests` build
  check that the 1.32 CPU provider matches the previous CPU reference.
- Revert: pin ORT 1.22 and `ort` rc.10 and drop the WebGPU pack; the CPU-only
  product is unchanged by the revert.
- Links: ADR-0053 decision 5, SPEC-0012-R39, `Cargo.toml`, benchmark report.

### D-0157 — The WebGPU plugin is a normal MIT asset; the CUDA vendor-acceptance class is not used in 1.0 (2026-11-30)
- By: `llm:deepseek-v4.1-flash`, ADR-0053, SPEC-0013 v0.8, SPEC-0014 v0.6
- Question: does the WebGPU pack need ADR-0050's second vendor origin and
  `vendor_user_accepted` terms flow?
- Options: (A) keep the vendor-origin machinery for the plugin; (B) publish
  the MIT plugin (and its DXC/Agility files) as a normal `allowed` Seeky asset
  on the pinned release and remove the unused vendor-acceptance class from the
  1.0 surface.
- Evidence: ONNX Runtime and `onnxruntime-ep-webgpu` 0.6.0 are MIT
  (`License-Expression: MIT` in the package metadata); the plugin archive is
  small; no NVIDIA file is involved. ADR-0022 allows MIT assets without an
  exception. Keeping the acceptance flow would show users terms for a vendor
  that is not involved.
- Chosen: (B). `vendor_user_accepted` remains documented only as a historical
  ADR-0050 concept; no 1.0 asset uses it. The pack row still shows size and
  SPDX licence, as every optional pack does.
- Revert: reintroduce a vendor-fetched pack under a new ADR with the ADR-0022
  exception and acceptance record; no current asset depends on the class.
- Links: ADR-0053 decisions 9–10, SPEC-0013 v0.8, SPEC-0014 v0.6.

### D-0156 - The publish-assets runner rebuilds the files from pack recipes (2026-11-30)
- By: `llm:claude-opus-5-5`, WP-6.1/WP-2.12, SPEC-0013-R32, ADR-0042
- Question: how does the `publish-assets` workflow get the files a manifest
  names, when a hosted runner's checkout holds no weights (D-0146)?
- Options: (A) rebuild every file on the runner from a committed per-asset
  recipe that pins upstream revisions and SHA-256, and refuse any byte the
  manifest does not pin; (B) make the maintainer's local
  `seeky-publish --store gh` run the only supported path and drop the CI job;
  (C) a self-hosted runner that reads the maintainer's disk.
- Evidence: from the pinned upstream revision `c721113d` and the committed
  recipe, `stage_pack` rebuilt all six files of `stable-2026.12.01` byte for
  byte (onnx 1.19.1, protobuf 7.36.2, numpy 2.3.5, CPython 3.11). That
  includes `text_published_mixed.onnx` (`5f9c543b…`), which is the upstream
  `onnx/model.onnx` (`96d8cc61…`) after `wrap_published`. A `--store dir`
  run of `seeky-publish` over the staged tree then wrote a manifest
  identical to the committed `stable.json`.
- Chosen: (A). It keeps ADR-0042 decision 4 as written: a
  maintainer-triggered job uploads to a draft with the job token, so no ADR
  is needed. Each recipe gets a `pack.json` that maps every manifest path to
  a committed recipe file, a pinned HTTPS download, or a pinned vendor graph
  plus `wrap_published`. The workflow drops its `source_dir` input, stages
  into the runner's temp directory, and runs
  `cargo run -p seeky-publish --bin seeky-publish`. Inputs reach the shell
  through the environment. (B) gives up CI publishing. (C) exposes a runner
  on a public repository. An asset whose recipe cannot rebuild it byte for
  byte, or that has no recipe yet, is still published from the maintainer's
  machine with `seeky-publish --store gh`, as in D-0146. The staging step
  refuses such an asset by name, so the job never uploads a partial set.
- Revert: restore the `source_dir` input and delete `pack.json`,
  `stage_pack.py`, and `requirements-stage.txt`.
- Links: `.github/workflows/publish-assets.yml`,
  `tools/model-export/src/seeky_model_export/stage_pack.py`,
  `tools/model-export/recipes/bekko-a8m/pack.json`, D-0146

### D-0155 — History commit, clear, and turn-off timing (2026-11-30)
- By: acceptance reviewer llm:grok@2026-11-30, WP-7.10
- Question: who owns the dwell, and when does turning history off delete entries?
- Options: an engine-owned dwell versus the desktop commit module; clear-all with or without confirmation; record a filter change at admission versus on dwell or open/reveal; group repeated queries versus one row each; Escape cancels search versus closing History first; delete when the turn-off dialog opens versus only on confirm.
- Chosen: the desktop module owns the 2 s dwell (SPEC-0014 §7.6 Q1). Clear asks; one-row delete does not (Q2). Enter, Search, and Retry record on admission; a filter change waits for dwell or open/reveal (Q3). No grouping (Q4). Escape closes History or its dialog before it cancels search (Q5). Opening the turn-off dialog stops recording and does not delete; cancel keeps every entry and resumes recording; only confirm calls `set_search_history_enabled(false)` (Q6, R76).
- Revert: move the dwell into the engine, or delete history when the turn-off dialog opens.
- Links: [PR #138](https://github.com/bgeneto/seeky/pull/138), [ADR-0045](../../adr/0045-local-search-history.md) decisions 3, 4, and 6, [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) §3.3 and §7.6

### D-0154 — History filter encoding, ids, and time (2026-11-30)
- By: acceptance reviewer llm:grok@2026-11-30, WP-7.10
- Question: how does a history row store a folder filter, its id, and the 180-day cutoff?
- Options: omit folder scope; store absolute paths; store canonical filter JSON with `root_id` and `relative_prefix` only. Reused rowids versus `AUTOINCREMENT` and decimal id strings. Calendar months versus 180 × 86,400 seconds.
- Chosen: canonical filter JSON with no absolute path (SPEC-0002 §11.7 Q4); `AUTOINCREMENT` and decimal strings (Q6); UTC Unix milliseconds and a strict 180 × 86,400-second cutoff, with no query-length cap (Q7, Q8).
- Revert: a superseding spec change for any one of those choices.
- Links: [PR #138](https://github.com/bgeneto/seeky/pull/138), [ADR-0045](../../adr/0045-local-search-history.md) decisions 1, 2, and 5, [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §11

### D-0153 — Unknown `search.history.enabled` is not a wipe (2026-11-30)
- By: acceptance reviewer llm:grok@2026-11-30, WP-7.10
- Question: what does a value other than absent, `1`, or `0` mean?
- Options: treat any value other than absent or `1` as off and wipe on open; skip retention for that value; record nothing, leave the key, do not wipe, and still age- and cap-evict on open.
- Chosen: the third. `record_search` returns `Ok(None)` and writes nothing; the key is unchanged; open does not take the R56 wipe and still age- and cap-evicts with the R55 mechanism; `search_history_enabled()` returns false and the Settings switch shows off (SPEC-0002 R54, R56, §11.7 Q5; SPEC-0014 R76).
- Revert: treat that value as `0`, including the open-path wipe.
- Links: [PR #138](https://github.com/bgeneto/seeky/pull/138), [ADR-0045](../../adr/0045-local-search-history.md) decisions 5 and 6, [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §11, [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) R76

### D-0152 — History deletion mechanism (2026-11-30)
- By: acceptance reviewer llm:grok@2026-11-30, WP-7.10
- Question: how does a deleted history row become unrecoverable from the store file?
- Options: process-wide `secure_delete`; plain `DELETE`; scoped `secure_delete` plus overwrite and a WAL checkpoint.
- Chosen: scoped `secure_delete`, overwrite of `query` and `filters_json` before `DELETE`, and a WAL checkpoint, for every history removal including age and cap eviction and the open-path wipe when the key is `0` (SPEC-0002 R55, §11.7 Q3). Index writes keep `secure_delete` off.
- Revert: a superseding spec change that names a different mechanism.
- Links: [PR #138](https://github.com/bgeneto/seeky/pull/138), [ADR-0045](../../adr/0045-local-search-history.md) decision 6, [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §11

### D-0151 — New-index cross-lingual drop is `sdc-v2` pooling bias; refresh the dev pool before any routing change (2026-11-30)
- By: maintainer-directed investigation, WP-1.1/WP-4.9
- Question: is the 45.07 → 24.63 (−20.44) `cross_language` drop on the 8,110-document index a retrieval regression requiring a cross-lingual routing rule?
- Evidence: `sdc-v2` was pooled from the old 5,589-document index (no `.epub`/`.odt`/`.rtf`/`.eml`). On the new 8,110-document index (`structure-384-48`), **87 of 210 top-10 `cross_language` results (41.4%) are unjudged** (vs 0.0% on the old index): 31 `epub`, 28 `odt`, 15 `rtf`, 10 `eml`, 2 `pptx`, 1 `md`. Many are direct grade-3 matches in `corpus.jsonl` (e.g., `q-sdc-v1-000951`, `q-sdc-v1-000969`) scored as `0` because they are unjudged. On linear-gain condensed-list nDCG@10 (judged-only, SPEC-0003-R34), `cross_language` is **45.07 (old) vs 44.96 (new v1) / 44.31 (new progressive)** — a flat tie — and every other category ties or improves (`exploratory` 64.30 → 65.43, `filename_partial` 14.00 → 26.02, `known_item` 50.60 → 71.16).
- Options: (A) tune a cross-lingual route against stale `sdc-v2` qrels; (B) implement SPEC-0003-R34 (`condensed_ndcg_10`, `unjudged_rate_10`) and refresh/extend the `dev` judgment pool on the 8,110-document index under ADR-0026, then re-evaluate Q1/Q2 cleanly before deciding any cross-lingual route.
- Chosen: **(B).** Tuning against stale qrels would suppress genuinely relevant newly-extracted formats. Condensed nDCG@10 and unjudged@10 are secondary diagnostics only (D-0105) and never decide a gate; the refreshed `dev` pool provides the binding Q1/Q2 evidence.
- Revert: keep `sdc-v2` frozen and treat the 8,110-document index as incomparable to `sdc-v2`.
- Links: [Q1 report](../../benchmarks/results/2026-11-30-q1-candidates/report.md) §6.1, [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md) R34, D-0105, D-0150.

### D-0150 - MMR off; the identifier-emphasis fusion candidate deferred (2026-11-30)
- By: orchestrator, WP-4.9/WP-4.7; acceptance `llm:deepseek-flash@2026-11-30` (ADR-0029)
- Options: keep MMR `min_rel_ratio` 0.25; turn MMR off; adopt floor 0; adopt the identifier-emphasis fusion; adopt fusion + MMR off.
- Chosen: **MMR off** ([ADR-0051](../../adr/0051-progressive-ranking-default.md)), because the Q1 re-run on `sdc-v2` dev measured the 0.25 floor 1.74 points below off (paired 95 % CI [0.82, 2.83]) and 12.63 below off in `mixed_semantic_metadata`; floor 0 is byte-identical to off and the duplicate rate does not improve. The identifier-emphasis fusion candidate (56.56 at the old floor, 58.30 with MMR off) is measured but **not adopted**: ADR-0035 decision 3's single-retriever, second-`dev`-set, and S2 conditions are not demonstrated on the new index, and the new-index cross-lingual regression (45.07 → 24.63, −20.44 [−31.37, −11.09]) is an open Q2 blocker. `rrf` stays the fusion default. The schema-2 config hash moves to `0365e03e…`; the next PR needs `smoke-rebaseline: ADR-0051` and the maintainer label.
- Revert: supersede ADR-0051 and set `DiversityConfig::default().enabled = true`; no stored state changes.
- Links: [ADR-0051](../../adr/0051-progressive-ranking-default.md), [Q1 report](../../benchmarks/results/2026-11-30-q1-candidates/report.md), [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md) v0.3, plan §15.3 WP-4.9.


### D-0149 — OCR lines are recognized independently (2026-11-30)
- By: WP-3.8 slice 1 author, recorded by the wave N orchestrator
- Question: may a line's text depend on the other lines in the same recognition batch?
- Options: batch lines the way the reference runtime does (a line's padding, and therefore its text, depends on its neighbours); recognize each line on its own.
- Chosen: recognize each line on its own. SPEC-0009-R9 requires identical text and line order for the same pixels, and a neighbour-dependent batch breaks that. Parity holds against the reference runtime at batch size 1. A later batch size is allowed only as a measured Stage B change that keeps that parity.
- Revert: a superseding measurement plus an ADR if a batched decoder is adopted.
- Links: [PR #133](https://github.com/bgeneto/seeky/pull/133), [SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md) R9, [ADR-0049](../../adr/0049-cpu-ocr-default-ppocrv6-tiny.md)

### D-0148 — R63 is not a maintainer hard stop (2026-11-30)
- By: maintainer, WP-7.6, SPEC-0014-R63
- Question: does SPEC-0014-R63 (the "Index source code" control) still wait
  in the maintainer queue?
- Evidence: the blocker R63 names, SPEC-0008-R6, is now `Implemented`
  (WP-3.4). The engine reads `index.code_indexing` only when it opens; no
  public get/set and no shell command exist. None of that is an ADR-0029
  hard stop.
- Chosen: remove R63 from the maintainer queue and run it as agent work. A
  SPEC-0002/SPEC-0014 transport amendment adds the engine accessor/setter and
  the shell command. An acceptance reviewer accepts it under ADR-0029, and the
  work then goes engine → shell → Settings toggle.
- Revert: put the row back in the plan §16 maintainer queue.
- Links: [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) §4.8.1, §7.4 Q3;
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) R6

### D-0147 — F-1: network (UNC/device) roots are refused (2026-11-30)
- By: maintainer, WP-8.4, ADR-0029 (hard stop: privacy policy under P3)
- Question: should Seeky refuse network roots outright, or allow them behind
  an explicit opt-in?
- Options: refuse outright; explicit opt-in with a warning now; decide later.
- Chosen: **refuse outright.** `add_root` and `index_path` reject a path whose
  first component is a UNC or device `Prefix`, before they canonicalize it
  (Windows contacts the server during canonicalization). They return a typed
  error with a localized message. Any later support for network folders needs
  its own ADR, an explicit opt-in, and a UI warning.
  [ADR-0052](../../adr/0052-network-roots-are-refused.md) records the rule.
- Revert: a superseding ADR that defines the opt-in.
- Links: [security review](../../validation/h1-security-review.md) F-1, D-0142,
  [poc audit](../../validation/poc-conformance-audit.md) A15

### D-0146 — First asset publish: licence confirmed, published from the maintainer's machine (2026-11-30)
- By: maintainer, WP-2.12/WP-6.4, SPEC-0013-R32, ADR-0042, ADR-0043
- Question: is the `bekko-a8m` licence text confirmed, and how is
  `stable-2026.12.01` published?
- Evidence: the upstream model card declares MIT and names its author. No
  `LICENSE` file exists at `c721113d`. The pack's `LICENSE.txt` reproduces
  the MIT text with that attribution, and its `NOTICE.txt` explains this. All
  six staged files match `stable.json`, and a `--store dir` dry run reproduces
  the manifest byte for byte. The `publish-assets` workflow cannot run as
  written, for two reasons. The hosted runner has no model files, because
  weights are never committed. Its `cargo run -p seeky-publish` also omits
  `--bin`, so cargo fails on the ambiguous binary (`seeky-notices`,
  `seeky-publish`).
- Chosen: the maintainer confirms the licence text. They run `seeky-publish`
  with `--store gh` from their own machine under their own `gh` login. Then
  they publish the draft `assets-stable-2026.12.01` release and merge the
  manifest PR. The workflow is fixed separately.
- Revert: delete the draft release; no manifest is merged.
- Links: [ADR-0042](../../adr/0042-pinned-asset-manifest-on-github-releases.md),
  [ADR-0043](../../adr/0043-default-text-embedding-model.md),
  `crates/seeky-provision/manifests/stable.json`

### D-0145 — Delegated acceptance of SPEC-0012 v0.5, SPEC-0013 v0.7, and SPEC-0014 v0.5 (CUDA wave) (2026-11-30)
- By: `llm:gemini-4-neon@2026-11-30` (independent read-only acceptance reviewer, ADR-0029), CU1
- Question: do the ADR-0050 spec revisions in PR #134 (`SPEC-0012` v0.5, `SPEC-0013` v0.7, `SPEC-0014` v0.5) satisfy `AGENTS.md` §4 step 2 and ADR-0050 so WP-5.8, WP-6.7, and WP-7.11 may begin?
- Options: accept under ADR-0029; reject and return to CU1 for revision; escalate to maintainer.
- Chosen: **Accepted** (`Accepted (delegated: llm:gemini-4-neon@2026-11-30, ADR-0029)`). All eight acceptance criteria and all six CUDA-wave hard-reject checks pass with zero violations: parity tolerances and single-space rules are untouched, CUDA is never default/required/fixed-priority in `Auto`, no NVIDIA file downloads or loads without recorded `vendor_user_accepted` terms acceptance, no NVIDIA file is published on a Seeky release, `PATH`/`LD_LIBRARY_PATH` are never read or mutated, hardware detection never downloads automatically, every new/amended requirement has EARS syntax and a named §6.1 test, ORT 1.22.0 / CUDA 12.x / cuDNN 9.x are pinned, and PoC CUDA strings are retired.
- Revert: reopen the affected spec section in a new revision or supersede via ADR.
- Links: [PR #134](https://github.com/bgeneto/seeky/pull/134), [ADR-0050](../../adr/0050-opt-in-cuda-acceleration-pack-in-1-0.md), [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md) v0.5, [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) v0.7, [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) v0.5

### D-0144 — Preloading NVIDIA shared libraries from the asset cache without PATH or LD_LIBRARY_PATH (2026-11-30)
- By: worker (Lane CU1) and orchestrator, SPEC-0012 v0.5
- Question: how should `seeky-infer` make ONNX Runtime's CUDA execution provider (`onnxruntime_providers_cuda`) find NVIDIA's CUDA runtime, cuBLAS/cuBLASLt, cuFFT, and cuDNN shared libraries without reading or mutating `PATH` or `LD_LIBRARY_PATH` (SPEC-0012-R2)?
- Options: (A) mutate `PATH`/`LD_LIBRARY_PATH` at startup (violates SPEC-0012-R2); (B) require a system-installed CUDA Toolkit (rejected by ADR-0050); (C) install all extracted NVIDIA shared libraries in the app-controlled asset cache and preload each by exact absolute path in topological dependency order inside one audited `unsafe` module in `seeky-infer` using `libloading` (already in the workspace lockfile via `ort`), retaining the handles for the process lifetime (`RTLD_NOW | RTLD_GLOBAL` on Linux x64 and absolute-path module loading on Windows x64) before registering the CUDA EP.
- Chosen: option (C), because it preserves SPEC-0012-R2's zero-environment-mutation invariant, requires no new dependency, and works deterministically on both Windows x64 and Linux x64. WP-5.8 proves the topological order with a hardware-free unit test and proves real registration without environment mutation in an `hw-tests` test on Windows.
- Revert: replace the preload module in `seeky-infer` with another OS-specific loader strategy (such as `AddDllDirectory` on Windows / `RPATH=$ORIGIN` on Linux) and amend SPEC-0012-R32 and §5.15.
- Links: [PR #134](https://github.com/bgeneto/seeky/pull/134), [ADR-0050](../../adr/0050-opt-in-cuda-acceleration-pack-in-1-0.md), [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md) v0.5 (R32, §5.15)

### D-0143 - GPU acceleration enters 1.0 as an opt-in CUDA pack (2026-11-30)
- By: maintainer (recorded by an agent), ADR-0050
- Question: should the first release offer NVIDIA GPU acceleration, given
  ADR-0038 made 1.0 CPU-only and WP-5.7 froze the PoC CUDA path?
- Options: keep 1.0 CPU-only; opt-in CUDA pack with the same models; also a
  GPU quality tier with larger models. For the NVIDIA libraries: fetch from
  NVIDIA after user acceptance; re-host on the Seeky asset release (ADR-0022
  exception); require a user-installed CUDA.
- Chosen: opt-in CUDA pack, same models, Windows x64 and Linux x64; NVIDIA
  libraries fetched directly from NVIDIA, pinned by SHA-256 in the
  compiled-in manifest, after the user accepts NVIDIA's terms. P1 holds: no GPU
  is required or default, and budgets stay T1 CPU-only. Precedence: vision
  §4's "CPU inference everywhere" line, ADR-0038 decisions 1 and 3, ADR-0016
  decision 3, ADR-0025 items 3 and 8, ADR-0042 decision 3, and ADR-0022's
  scope are amended by the maintainer through ADR-0050; SPEC-0012 R23/R24 no
  longer bind and SPEC-0012/0013/0014 get revisions through lane CU1.
- Revert: a superseding ADR that restores ADR-0038 decision 1, removes the
  WP-5.8/5.9/6.7/7.11 rows, and puts the freeze back (SPEC-0012 R23/R24).
- Links: [ADR-0050](../../adr/0050-opt-in-cuda-acceleration-pack-in-1-0.md),
  plan §7 Phase 5/6/7 and §16 item 11, agent-briefs §10.

### D-0142 - Hardening harnesses land; the fuzz budget is not spent (2026-11-30)
- By: orchestrator, WP-8.2/WP-8.4, SPEC-0008 R12, ADR-0029
- Question: how much of the security review can be claimed from one wave, and
  what happens to the network-root finding?
- Evidence: PR #131 adds crash injection at three commit boundaries with
  recovery/integrity checks, idle maintenance, a deterministic watcher-churn
  soak harness (12 -> 4320 simulated minutes), path-handling tests and a
  security-review record. The fuzz session ran 808,548 executions in 0.25
  CPU-hours (0.23 % of the 12 h/family/month budget), with no finding, so R12
  stays Open. F-1 accepts UNC/device roots and reads them over SMB; F-2 leaves
  `RelPath` unvalidated; F-3 does not run `quick_check` on open.
- Chosen: record 8.2/8.4 as In progress with the exact remainders; keep R12
  Open; queue the 72 h soak in the PERF QUEUE; put F-1's policy (refuse network
  roots outright vs an explicit opt-in ADR) in the maintainer queue; F-2/F-3
  need core/store source changes in a later wave.
- Revert: none; the tests and harness are additive.
- Links: [security review](../../validation/h1-security-review.md),
  [poc audit](../../validation/poc-conformance-audit.md) A15-A17,
  [PR #131](https://github.com/bgeneto/seeky/pull/131)

### D-0141 - ADR-0046 accepted; the BM25 carrier is the query-time one (2026-11-30)
- By: acceptance reviewer `llm:deepseek-flash@2026-11-30`, recorded by the orchestrator
- Question: accept the query-time BM25 carrier over a generation build key.
- Evidence: `as_built_default_is_byte_identical` (stock path unchanged),
  `bm25_parameters_reach_the_lexical_query` (configured pair reaches the
  backend), `non_decomposable_expression_is_typed_not_overridden` (an explicit
  pair the backend cannot honor is `InvalidBm25Parameters`, never a silent
  stock fallback), and `bm25_carrier_default_matches_the_length_config` (the
  duplicated constants cannot desync). SPEC-0006 §4.6 lists the variant (v0.5).
- Chosen: accept the ADR; no default value changes (1.2/0.75 stay) and no
  rebuild or migration is needed to tune a value. The first review rejected a
  silent fallback on the identifier expression, which PR #132 fixed.
- Revert: remove `search_with_bm25`, `Bm25Parameters` and the one call site; no
  stored state changes.
- Links: [ADR-0046](../../adr/0046-bm25-parameters-with-the-query.md),
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md) R34, PR #127, PR #132

### D-0140 - ADR-0048 accepted; the stack is final for 1.0 (2026-11-30)
- By: acceptance reviewer `llm:deepseek-flash@2026-11-30`, recorded by the orchestrator
- Question: confirm the 1.0 default retrieval stack on the `dev` split under
  ADR-0047 decision 4.
- Evidence: Stage C dev 45.66 weighted nDCG@10 (BM25-only 28.98, dense-only
  33.34), the identifier repair +11.48 [+7.82, +15.26], no category below -2.0.
  The reviewer re-verified every number, the corrected Stage A spread
  (67.54/66.89/63.24) and Stage B ordering (a8m 71.99 vs 66.42/65.54).
- Chosen: accept ADR-0048 (delegated). The non-Latin slice (n=11, -4.89)
  remains a disclosed finding with a paired slice bootstrap owed; Q2 is claimed
  only on categories. No locked budget or default value changed.
- Revert: supersede ADR-0048; the stack ADRs return to provisional.
- Links: [ADR-0048](../../adr/0048-1-0-default-stack-confirmed-on-dev.md),
  [Stage C report](../../benchmarks/results/2026-11-30-stage-c-dev/report.md),
  ADR-0047

### D-0166 - Appendix A lists every light-markup variant; no user list (2026-11-30)
- By: maintainer, SPEC-0008 Appendix A v0.6
- Question: `.adoc`, `.typ`, `.tex` and many other plain-text formats were
  never indexed, because Appendix A is an allowlist. Should users add their
  own extensions instead?
- Options: a user-defined extension list (plain text only, behind a block
  list); an extensive fixed list mapped to existing text extractors.
- Chosen: the extensive fixed list (59 extensions: TeX/Typst/AsciiDoc/Org and
  other light markup, Markdown/HTML/XML/JSON variants, subtitles, calendar and
  contact files, TSV). Every entry reuses a line-based extractor, so the binary
  test, the 25 MB cap, and `Malformed` handling are unchanged. No user list.
  Excluded on purpose: binaries, archives, media, databases, `env`,
  `ini`/`cfg`/`conf`/`properties`, `ipynb`, `svg`.
- Revert: remove the v0.6 rows from Appendix A and `SUPPORTED_EXTENSIONS`.
- Links: [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) Appendix A

### D-0139 - The test pool leaves the 1.0 path; Stage C runs on dev (2026-11-30)
- By: maintainer, WP-1.7, ADR-0047
- Question: D-0136 left the `sdc-v2` test pool and every test confirmation
  waiting on a pooling path that the SPEC-0003-R21 guard refuses.
- Options: a `pool` purpose plus a test review cycle (D-0136 a); a run under a
  confirmation that exposes `test` (b); the pool with the first confirmation
  (c); decide 1.0 on `dev` and keep `test` sealed.
- Chosen: decide 1.0 on `dev` and keep `test` sealed (ADR-0047). Stage C runs
  on the full `sdc-v2` `dev` split with predeclared candidates and no tuning;
  ADR-0030/0031/0034/0035/0043 can be finalized on it. The guard is unchanged,
  no `pool` purpose is added, and the test pool and `sdc-v2.1` become an
  optional post-1.0 held-out audit. This resolves D-0136.
- Revert: supersede ADR-0047 and reopen D-0136's options.
- Links: [ADR-0047](../../adr/0047-release-1-0-decides-on-dev.md), D-0136

### D-0138 - Identifier terms are required, and a short list is not a failed run (2026-11-30)
- By: orchestrator, WP-4.2/WP-4.7/WP-4.9, SPEC-0010 R15, ADR-0029
- Question: the analyzer classified identifier queries but the lexical query ORed
  every key, so exact identifiers were outranked; and the two Q1 candidate arms
  could not be measured.
- Evidence: on `sdc-v2` dev, with the same index and config, requiring the
  identifier tokens raises weighted nDCG@10 by +11.48 points [+7.82, +15.26]
  (macro +11.21, MRR +12.38, Success@1 +13.72; Recall@100 -0.48
  [-1.45, 0.00]) and `exact_identifier` by 17.72 points; no category drops more
  than 2.0. The MMR floor-0 and identifier-emphasis arms each aborted with
  `INSUFFICIENT_DEPTH` on q-sdc-v1-000195 (92 distinct documents after dedupe),
  while the default returns 100+ at the same depth.
- Chosen: keep the identifier repair (a correctness fix with named tests, no
  config value changed). Keep both candidate defaults (`min_rel_ratio` 0.25,
  `rrf` k=60), because a candidate without evidence cannot displace a default.
  Treat the short list as a harness gap: a query with fewer than the metric
  cutoff legal documents must score with that metric marked unavailable, not
  abort the whole run; the fix and the re-run are queued for the next wave.
- Revert: restore the optional `OR` in `query::lexical_query_for`; it is one
  function and no stored state changes.
- Links: [SPEC-0010](../../specs/SPEC-0010-ranking-and-fusion.md) R15,
  [`report.md`](../../benchmarks/results/2026-11-30-q1-identifier-fix/report.md),
  [PR #130](https://github.com/bgeneto/seeky/pull/130), D-0131

### D-0137 - The reranker ships constructed but off, and its pack is outside D2 (2026-11-30)
- By: orchestrator, WP-4.8, SPEC-0010 R44-R49, ADR-0037
- Question: the cross-encoder construction and cache are ready, but no model may
  become the default before the Q6/S6 report, and the pack's 195 MB would break
  the 350 MB D2 set if it were part of it.
- Evidence: the licence screen admits `hindsight-ai/hs-rerank-1` (MIT, pinned
  `6bc7caf4…`, 160,582,339 B ONNX) as the primary and
  `Alibaba-NLP/gte-multilingual-reranker-base` (Apache-2.0) as an export-only
  reference; `jinaai` (CC-BY-NC) and mmarco (training data) are excluded. The
  committed WP-0.6 numbers put a 10-pair pass at ≈0.99 s p95, inside S6.
- Chosen: construct the reranker at open, cache it, fail open, and name no pack
  by default; the pack is an optional download outside D2 (ADR-0037 decision 2),
  so ADR-0037/ADR-0040 are unchanged. Adoption waits for Q6 (≥ +3.0 nDCG@10 with
  a CI excluding zero) and S6 ≤ 1,500 ms at 10 pairs.
- Revert: delete the pack recipe and the construction module; the ranking
  config hash and the default path are untouched.
- Links: [SPEC-0010](../../specs/SPEC-0010-ranking-and-fusion.md) R44-R49,
  [ADR-0037](../../adr/0037-d2-default-download-350-mb.md),
  [PR #129](https://github.com/bgeneto/seeky/pull/129)

### D-0136 - The test pool waits on a non-decisional pooling path (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.6, ADR-0029 decision 5
- Question: step 1b needs the depth-20 `test` pool of the predeclared panel
  (BM25, PoC hybrid, dense-only), but `seeky-bench eval --split test` rejects
  every invocation that is not `--purpose confirm` with a confirmation manifest
  (`tools/seeky-bench/src/lib.rs`), and that manifest names a decision, its
  systems and its gates. Pooling is not a decision.
- Evidence: `eval --split test` exits with "test split requires --confirmation";
  `--purpose screen`/`deploy` is rejected; no other command writes `run.trec`.
  Forcing it would either mark the test split exposed under a false
  confirmation or need a guard change that agents may not make silently.
- Chosen: stop the pooling chain and report the exact gate. Options are in the
  maintainer queue: a `pool` purpose restricted to `test_pool_system_ids`
  (recommended), a real confirmation that accepts the exposure, or shipping the
  pool with the first confirmation. Nothing is graded and no test run is made
  until the maintainer picks one. The dev decisions proceed; each states that
  its confirming test run is pending `sdc-v2.1`.
- Revert: delete this entry once the chosen option lands and the chain runs.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.6,
  SPEC-0003 test gate, D-0135

### D-0135 - The B0 panel keeps the RRF hybrid and the test pool is a new version (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.6, maintainer objective
- Question: after the published `sdc-v2` dev B0, which ranking default stands, and
  how is the `test` pool published without editing a frozen set?
- Evidence: dev weighted nDCG@10 (226 evaluated queries) is PoC hybrid 34.19,
  BM25-only 28.98, dense-only 33.34. PoC vs BM25 is +5.20 points [+2.18, +8.39];
  dense-only vs BM25 is +4.36 [+0.05, +8.82] and dense-only vs PoC is -0.84
  [-4.21, +2.70], a tie. Q2 regressions are `exact_identifier` for PoC and
  `known_item`/`needle_in_haystack` for dense-only.
- Chosen: keep the RRF hybrid default (a tie keeps the default; the win confirms
  it) and give the Q2 regressions to the Q1 lane. Publish the depth-20 `test`
  pool of the predeclared panel (BM25, PoC hybrid, dense-only) as a successor
  version `sdc-v2.1` (`supersedes: sdc-v2`), never by editing `sdc-v2`; its new
  judgments follow the same draft/review/adjudicate chain, and an unrepresentable
  test query is excluded per query, never graded 0 (D-0133).
- Revert: a later Stage C/test confirmation with a paired CI excluding zero
  replaces the default and the version; neither is locked by this entry.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.6,
  [`report.md`](../../benchmarks/results/2026-11-30-sdc-v2-b0/report.md), D-0119,
  D-0133

### D-0134 - Reviewer-implicit acceptance completes the 2,313 skipped pairs (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.5, maintainer hard stop
- Question: the published-pool gate named 2,313 pooled pairs the single pass
  never decided; a new adjudication pass was forbidden without approval.
- Evidence: they are exactly two reviewer-implied classes: draft grade-0 pairs
  of a `reject` query (the reject asserts none answers), and documents a
  `fix_grades` row does not list or lists with its draft grade (the row lists
  changes). The reviewer's verdict already covers both; a third model would
  re-decide what the record states.
- Chosen: complete the provenance, not the grades: a reject verifies its
  query's draft zeros; an unlisted or evidence-only `fix_grades` document is
  verified at its draft grade; passages follow their document. The reviewer
  identity is recorded as verifier. Self-verification is refused: an
  evidence-only change the reviewer itself drafted cannot be verified this way,
  so those 38 queries joined the recorded exclusion (D-0133). The generated
  draft set's structural minima and split derivation are waived only when
  `excluded_queries` is recorded, because the exclusion is the disclosed cause.
- Revert: drop the completion step and re-run the classes through a targeted
  third-family pass.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5,
  D-0118, D-0133

### D-0133 - The unresolved queries leave sdc-v2 dev (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.5/§5.6, maintainer hard stop
- Question: after the single evidence pass, which pooled pairs cannot be
  represented, and what happens to their queries?
- Evidence: 5,127 adjudication rows; 11 unjudgeable pairs; 147 adjudicated
  grade 2/3 rows without a valid pooled evidence citation; 67 exploratory
  grade 2/3 rows that an adjudication row cannot label; and a growing set of
  verified documents whose cited evidence passage has no decided positive
  judgment. The exclusion set converged at **57 dev queries** (of 360), listed
  with per-query reasons in
  `bench/qrels/sdc/drafts/sdc-v2-dev.excluded-queries.jsonl`; the assembled
  draft has **303 dev queries**, and its manifest records the exclusions.
- Options: grade the unresolved pairs 0 (forbidden), keep re-asking (forbidden
  by the hard stop), or remove the queries and record them.
- Chosen: remove the queries from sdc-v2 dev, never grade 0, list every id with
  its reason, and keep them eligible for a later set. `assemble` records
  `excluded_queries`; `apply-adjudication` skips their log rows against the
  filtered pool. The exclusion is auditable and reversible.
- Revert: re-run the pair(s) in a later set with a correct evidence contract
  and drop the exclusion rows.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5/§5.6,
  D-0118, D-0122

### D-0132 - The session channel carries a typed terminal failure (2026-11-30)
- By: acceptance reviewer `llm:deepseek-flash@2026-11-30`, WP-4.3 / SPEC-0002;
  records the SPEC-0002 v2.1 acceptance and follows D-0103
- Question: how does a session that fails after admission reach the desktop,
  given D-0103's recorded gap?
- Options: (A) leave the gap and record it; (B) add one narrow terminal control
  message on the existing `start_search` channel.
- Chosen: (B), [SPEC-0002](../../specs/SPEC-0002-engine-api.md) v2.1:
  `SessionMessage { Update(Box<SearchUpdate>) | Failed(SessionFailure {
  session_id, cause }) }`, untagged so an update's wire bytes stay the v1
  `SearchUpdate` (R41); `Failed` is sent exactly once, only for the active
  session, after the updates it kept; `Completed`/`Cancelled`/`Superseded`
  send none; the payload is a category only (store, generation_unavailable,
  shutdown_timeout, ranking, internal; R36). The types are in `seeky-engine`
  (the §10.4.3 `SessionError` is an engine type), re-exported to the shell;
  the forwarder moves them unchanged (ADR-0015). R35 stays Open (its named
  `required_failure_is_typed_and_keeps_earlier_updates` is not the shipped
  `failed_session_ends_the_channel_with_one_terminal_message`); R46 stays
  Implemented and gains `failed_outcome_maps_to_one_terminal_message`;
  SPEC-0014-R27's UI half stays Open (transport unblocked, localized
  error/retry pending).
- Revert: delete the post-`Finished` `SessionMessage::Failed` branch and the
  `Channel<SessionMessage>` type, restore `Channel<SearchUpdate>`, and keep the
  DTO and unknown-id behavior; the D-0103 gap returns.
- Links: SPEC-0002 v2.1 §10.4.1/§10.4.5,
  [PR #118](https://github.com/bgeneto/seeky/pull/118), D-0103,
  [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) R27

### D-0131 - The default analyzer stays uniform; language routing is available but not adopted (2026-11-30)
- By: worker, WP-3.9; recorded at the orchestrator level
- Question: should the lexical index route a per-document-language analyzer
  (for example English stemming) by default?
- Evidence: `AnalyzerPolicy::ByDocumentLanguage` is implemented and puts the
  analyzer in the lexical build key while reusing every vector
  (`analyzer_change_rebuilds_lexical_only`). On the committed `sdc-smoke` dev
  slice, the English `porter` route scores nDCG@10 0.4697 against the uniform
  analyzer's 0.5003 (en −2.49, pt −4.02 points), reproducing the WP-2.7
  finding.
- Chosen: keep `AnalyzerPolicy::Uniform` (byte-identical config and goldens).
  The routing mechanism and `ReadSnapshot::document_languages` stay available
  for a later ADR-0030 decision; mixed pt/en routing needs the §3(b)/Q15
  mechanism. Engine selection of a routed policy is a follow-up.
- Revert: adopt a routed policy only with a bake-off that shows no pt/en loss.
- Links: [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) R16,
  [WP-3.9 report](../../benchmarks/results/2026-11-30-language-routing),
  [PR #120](https://github.com/bgeneto/seeky/pull/120)

### D-0130 - Requests never set a reasoning or effort parameter (2026-11-30)
- By: maintainer directive, recorded by the orchestrator; supersedes D-0124
- Question: may the pool-drafter send `reasoning_effort` to choose a cheaper,
  faster adjudicator path?
- Evidence: the maintainer's directive is that the tool must never send or set
  reasoning/effort; the parameter also produced empty, truncated replies
  (`finish_reason: length`, `content_chars: 0`) that read as parser failures.
- Chosen: remove the option entirely. `OpenAICompatibleClient` has no such
  field, `adjudicate` has no `--reasoning-effort` flag, the launcher passes
  none, and a test asserts the request carries no reasoning/effort key. The
  endpoint's own default governs. `--max-tokens` stays as a response cap.
- Revert: only a superseding ADR-0029 decision can reintroduce the parameter.
- Links: D-0124 (superseded), [D-0129](decision-log.md)

### D-0129 - The adjudicator runs at a 32,768-token budget (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.5
- Question: after switching the adjudication to `--no-json-mode`, the run
  failed 44 % of the first 80 pairs with `reply with one JSON object only`.
  Was the mode wrong, or something else?
- Evidence: the failure rows now carry a content-free reply shape (commit
  `0b5bd30`): every failure is `finish_reason: length`,
  `completion_tokens: 8192`, `content_chars: 0`. The model spent the whole
  8,192-token budget on reasoning and returned no content, exactly the review
  failure D-0120 fixed by raising the budget. A single medium-effort probe
  with `--no-json-mode` answered in 16.5 s with a valid object, so the mode is
  fine.
- Options: lower the effort (tried; no token gain), retry blindly (each retry
  truncates the same way), or raise the budget.
- Chosen: raise the adjudication budget to 32,768 tokens (the review value);
  the cache key does not include request parameters, so the run resumes from
  the 1,567 decisions already cached. Failures are not cached, so the affected
  pairs are retried once the budget changes.
- Revert: drop the budget to 8,192 if a cost ceiling requires it; expect the
  same pairs to fail again.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5,
  [D-0120](decision-log.md), [D-0124](decision-log.md)

### D-0128 - ADR-0044 is accepted as the structured-extraction default (2026-11-30)
- By: acceptance reviewer `llm:deepseek-flash@2026-11-30`, WP-3.4 / WP-1.8
- Question: should the structured in-process extractor be the engine's only
  extraction path, and should the WP-1.8 smoke gate re-baseline for the
  resulting text change?
- Options: (A) keep the as-built extractor until PDFium lands; (B) make
  `InProcessExtraction` the default, remove `AsBuiltExtraction`, and re-baseline
  the smoke gate under this ADR.
- Chosen: (B), [ADR-0044](../../adr/0044-structured-extraction-default.md),
  accepted under ADR-0029. `Engine::open` always uses `InProcessExtraction`
  (PDFium when configured); `SEEKY_CHUNK_PROFILE` selects only the benchmark
  chunk plan; `AsBuiltExtraction` is removed; classification comes from
  `seeky_core::SUPPORTED_EXTENSIONS` (SPEC-0007-R40); an empty or image-only
  file keeps a file row and filename entry with a typed `Skipped` reason
  (SPEC-0008-R8); the per-chunk token estimate is SPEC-0008-R21 and already
  wired, and R16 stays wholly Open as the analyzer-change requirement.
  Evidence: the post-#112 dev run indexes 8,110/9,000 `sdc-s` documents
  (5,589 as built; +2,521: RTF +634, ODT +629, EPUB +631, EML +627), passages
  5,829 → 8,344, weighted nDCG@10 0.2504 → 0.3222 (+7.17 points [4.56, 9.90],
  p = 0.0001), non-Latin 0.2519 → 0.2943; PDF 840 and PNG 50 remain unindexed
  (PDFium/OCR, WP-3.8). The WP-1.8 lexical golden is baseline 2 (D-0015); the
  smoke re-baseline is authorized by the `smoke-rebaseline: ADR-0044` line once
  the maintainer applies the `smoke-rebaseline` label. No locked budget changes
  (S/I/R/D untouched).
- Revert: restore `AsBuiltExtraction`, switch `Engine::open` back to it, restore
  the lexical golden to baseline 1, keep the #112 decoder fix, and authorize the
  inverse smoke-gate change (a superseding ADR plus its
  `smoke-rebaseline: ADR-NNNN` line and the maintainer's label); record the
  evidence in the decision log.
- Links: [ADR-0044](../../adr/0044-structured-extraction-default.md),
  [PR #111](https://github.com/bgeneto/seeky/pull/111),
  [extraction-wiring report](../../benchmarks/results/2026-11-30-extraction-wiring/report.md),
  D-0015

### D-0127 - The default pack declares only the deployed graph (2026-11-30)
- By: worker, WP-2.12; recorded at the delegated acceptance
- Question: how can the fp32 parity reference stay evidence without shipping
  in the pack?
- Options: declare both variants (the 424 MB fp32 graph, and `seeky-infer`
  preflights `variants[0]`, so it would load the wrong graph); declare and
  ship only the deployed graph.
- Chosen: the latter. The pack (`tools/model-export/recipes/bekko-a8m/`)
  declares only `text_published_mixed.onnx` (130,099,924 B, SHA-256
  `5f9c543…`); the fp32 reference stays in the bake-off directory as evidence,
  and the 16-record parity check loads the deployed variant. Revert: declare
  both after the `variants[0]` preflight defect is fixed.
- Links: [ADR-0043](../../adr/0043-default-text-embedding-model.md) decision 2,
  [B1 report](../../benchmarks/results/2026-11-30-b1/report.md) §3 finding 5

### D-0126 - B1 is blocked on engine wiring and the ranking control (2026-11-30)
- By: worker, WP-2.12; recorded at the delegated acceptance
- Question: can the plan's B1 be measured on the current tree?
- Options: hand-wire another lane's paths, or report the measurable part and
  keep B1 open.
- Chosen: report B1-HEAD and keep B1 open. The structured extractor is not
  wired into `Engine::open` (coverage 62.1 %, identical to B0) and there is no
  B0-ranking control (`Engine::search_ranked`, SPEC-0010-R58, is Open), so the
  +5.15 weighted nDCG@10 is pipeline drift, not attributable to the embedder.
  Revert: re-run B1 after WP-3.4's wiring and R58 land.
- Links: [B1 report](../../benchmarks/results/2026-11-30-b1/report.md),
  [ADR-0043](../../adr/0043-default-text-embedding-model.md) decision 5

### D-0125 - ADR-0043 is accepted as the provisional default text embedder (2026-11-30)
- By: acceptance reviewer `llm:deepseek-flash@2026-11-30`, WP-2.12 / WP-2.6
- Question: does a default text embedder exist before WP-2.6 Stage C, and which
  artifact is it?
- Options: (A) no default until Stage C on `sdc-v2`; (B) the Stage B compact
  finalist as a reversible provisional default.
- Chosen: (B), [ADR-0043](../../adr/0043-default-text-embedding-model.md),
  accepted under ADR-0029: `hotchpotch/bekko-embedding-v1-a8m@c721113d`,
  deployed as the official `published_mixed` ONNX graph on CPU
  (`text_published_mixed.onnx`, 130,099,924 B, SHA-256 `5f9c543…`),
  `space_id = bekko-a8m/2026.11.r1`, one declared variant. Provisional until
  WP-2.6 Stage C on `sdc-v2`; a significant loss to another finalist or a Q2
  failure at Stage C, or a significant B1 loss against B0, reverts through a
  superseding ADR to the winning finalist with a new `space_id` and a new index
  generation. No locked budget changes (D2 350 MB, ADR-0037); the B1-HEAD
  +5.15 is pipeline drift, not model-attributable, and the B1 trigger is not
  yet evaluable against the defined B1.
- Revert: supersede ADR-0043 with the Stage C winner (or the maintainer's
  chosen finalist) and rebuild the index generation; the maintainer may also
  reset the ADR to Proposed (ADR-0029 decision 6).
- Links: [ADR-0043](../../adr/0043-default-text-embedding-model.md),
  [PR #113](https://github.com/bgeneto/seeky/pull/113),
  [Stage A/B reports](../../benchmarks/results/2026-11-28-embedding-bakeoff),
  [B0](../../benchmarks/results/2026-11-30-baseline-b0/report.md)/[B1](../../benchmarks/results/2026-11-30-b1/report.md) reports

### D-0124 - The adjudicator runs at medium reasoning effort under the provider's rate limit (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.5
- Question: after the top-up, real adjudication requests took about 150 s and
  3,000-8,500 completion tokens each (almost all reasoning) and the run made
  1-2 pairs/min at 8 workers, while a real request answered HTTP 429 and a
  tiny probe answered 200. Why, and what should change?
- Evidence: the gateway is rate-limited by tokens, not by concurrency. A
  5,114-char pair adjudicated with `reasoning_effort: medium` returned the
  same verdict in 31 s with 1,318 completion tokens (1,194 reasoning);
  `reasoning_effort: low` was indistinguishable (32 s, 1,424 tokens). At the
  default effort the same kind of pair cost ~4,000 tokens and ~150 s.
- Options: keep the default effort and accept days of runtime; raise
  concurrency (forbidden here, and it does not lift a token limit); switch
  the third family (new provenance and cost); or lower the reasoning budget
  and disclose it.
- Chosen: `reasoning_effort: medium` for the remaining pairs through a new
  `--reasoning-effort` option on `pool_drafter adjudicate`. The endpoint
  default remains for review, and the 1,061 decisions already cached were
  made at the default effort; the run resumes from them. The final report
  discloses the mixed effort and the revert rule: if a spot-check shows the
  medium-effort answers disagreeing with the draft and the reviewer where the
  default would not, the remaining pairs go back to the default effort.
- Revert: drop `--reasoning-effort` from the launcher; the cache stays valid
  because the key does not include the request parameter.
- Proof: 130 pool-drafter tests, including the request-body test (the field
  is absent unless configured); the run resumes at 1,061 cached decisions.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5,
  [D-0118](decision-log.md)

### D-0123 - The adjudicator deployment cooldown: keep the model, retry every 15 minutes (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.5
- Question: the adjudication stopped producing rows at 1,036/5,127 (last write
  08:27) although the process was alive and the endpoint answered a tiny
  request. Why?
- Evidence: one real adjudication request returned HTTP 429 with
  `Retry-After: 17110` and "No deployments available for selected model ...
  All deployments for selected model are in cooldown. Passed model=
  google_ai/gemini-4-neon". `google_ai/gemini-4-hydrogen` is also cooling
  down; a tiny request to `google_ai/claude-sonnet` returned 200. The key is
  valid; the adjudicator model has no live deployment for about 4 h 45 min.
- Options: wait and retry the same command, switch to another Gemini variant
  (also down), switch to a costlier family (Claude), or grade the pairs with
  the draft (forbidden).
- Chosen: keep the intended third family and retry. The same
  `run-adjudicate.ps1` command runs every 15 minutes up to 12 h, but only
  after a cheap probe of the model, so a run never grinds through thousands
  of 429s; the reply cache resumes at the 1,036 decisions already made and
  the output log is written only when the pass completes. Switching to
  Claude was rejected for now: it is a different quality/provenance claim
  and materially more expensive on the maintainer's topped-up credits, for a
  temporary outage that the 12 h window covers. If the cooldown outlasts the
  window, a new entry will record the replacement model and start a fresh
  log under its own identity.
- Revert: delete the retry automation and run the command by hand; nothing
  in the cache or the log depends on the schedule.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5,
  [D-0109](decision-log.md)

### D-0122 - An unjudgeable pair is re-asked once with the document's filename (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.5
- Question: the third family returned `unjudgeable` for three pooled pairs
  of `q-sdc-v1-000405` (`filename_partial`, "Supply Agreement — building
  maintenance (cópia idêntica 212).pdf"), saying no filename or duplicate
  metadata was provided. R24 still requires every pooled pair to be judged
  before freezing, and an unjudgeable pair may never become grade 0.
- Evidence: the adjudication evidence deliberately omits paths; the three
  documents are same-titled contracts (`doc-contracts-en-06857`,
  `-07337`, `-06002`) whose relative paths differ from the query's file. The
  corpus holds the requested copy (`doc-contracts-en-00212-copy-byte-212`,
  relative path `.../arquivo/Supply Agreement — building maintenance (cópia
  idêntica 212).pdf`), which the depth-20 union did not pool; it carries a
  verified sdc-v1 grade 3. Without the filename the third family cannot tell
  a sibling from the copy, which is exactly what it said.
- Options: grade 0 (forbidden), leave them unjudged (blocks R24), re-run the
  whole adjudication with filenames (invalidates 5,127 cache keys), or re-ask
  only the unjudgeable pairs with their filename.
- Chosen: re-ask only the unjudgeable pairs. `adjudicate --retry-unjudgeable`
  rebuilds those evidences with `document.filename` (the corpus relative
  path) and nothing else, reuses every other cached decision, and replaces
  the unjudgeable rows in the log. The prompt, the record schema, and every
  other evidence message are unchanged, so the cache stays valid. If the
  second answer is still unjudgeable the row stays unjudgeable and the pair
  stays unjudged and disclosed, never grade 0.
- Revert: drop `--retry-unjudgeable`; the three pairs would remain
  unjudgeable and the set could not be frozen.
- Proof: 129 pool-drafter tests, including the filename-bearing retry
  evidence and the row replacement; the retry then runs on the real log.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5,
  R24, [D-0118](decision-log.md)

### D-0121 - A fix_query reply may carry the rewrite's judgments; its pooled pairs are adjudicated (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004 §5.5, ADR-0026
- Question: five of the review failures were `fix_query carries the rewrite;
  its judgments are a separate draft`, but the committed prompt tells the
  reviewer that a `fix_query` is "a rewrite and its full judgments". Which
  side is wrong?
- Evidence: the prompt text (`docs/benchmarks/judgment-review-prompt.md`,
  Step 7) asks for the rewrite's judgments; the tool's validator rejected
  `document_grades`/`passage_grades` on a `fix_query` row, so the reviewer's
  answer could never be accepted. `apply-review` already ignores a
  `fix_query` (it changes nothing and reports the query), and `adjudicate`
  ignored it too, which would have left every pooled pair of those queries in
  `state: draft` and blocked publication.
- Options: change the prompt (v2 plus a redraft of the affected pairs), drop
  the reviewer's rewrite, apply the rewrite's grades to the old query, or
  align the validator with prompt v1 and route the pooled pairs to the third
  family.
- Chosen: align the validator with prompt v1. A `fix_query` row may carry the
  grades it was asked for; they are recorded in the log but never applied to
  the current query. `plan_adjudication` treats a `fix_query` like
  `needs_adjudication`: every still-draft pooled document becomes a
  `needs_adjudication` dispute, and the proposed rewrite rides along in
  `review.proposed_query` as context. The query is never removed (D-0116,
  D-0118) and every pooled pair gets an explicit grade. No prompt change, so
  no redraft is needed.
- Revert: restore the validator error and decide the affected queries some
  other way; their pooled pairs would again stay draft.
- Proof: 127 pool-drafter tests, including a `fix_query` reply with grades
  that parses and a `fix_query` plan that selects the query's draft document
  and carries the rewrite; the offline chain then applies their decisions.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) §5.5,
  [prompt](../../benchmarks/judgment-review-prompt.md),
  [D-0116](decision-log.md), [D-0118](decision-log.md)

### D-0120 - Review and adjudication get a reasoning-sized token budget (2026-11-30)
- By: orchestrator, WP-1.7, SPEC-0004
- Question: the restarted review failed 25 of its first 30 queries with
  `reply with one JSON object only`. Why?
- Evidence: every failed row stored `finish_reason: length`,
  `completion_tokens: 8192`, `content_chars: 0`: the reasoning endpoint spent
  the whole 8,192-token budget before emitting any JSON. Three successful
  reviews had already reached 8,158 tokens, and the 109 pre-402 reviews had
  run at the same ceiling, so the budget was the failure, not the prompt or
  the evidence. The prompt digest, evidence, and cache key are unchanged.
- Options: shrink the evidence (changes what is reviewed), ask the endpoint
  to cap reasoning (not exposed), retry blindly at the same budget (each
  retry deterministically hits the same ceiling), or raise the budget.
- Chosen: raise the budget. `run-sdc-v2-dev-review.ps1` takes `-MaxTokens`
  (default 32,768) and `-Timeout` (default 600 s) and passes them to
  `pool_drafter review`; the adjudication launcher uses 8,192 tokens and
  600 s because its CLI default of 2,048 was never exercised against a
  reasoning model. Failed replies are not cached, so a re-run retries exactly
  those queries; the reviewer prompt stays v1 (no redraft needed).
- Revert: pass `-MaxTokens 8192` to the launcher if a smaller budget is
  required again.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md),
  [D-0108](decision-log.md), [D-0114](decision-log.md)

### D-0119 - An adjudicated grade 2/3 must cite a positive, decided passage (2026-11-30)
- By: orchestrator, SPEC-0004 5.5/SPEC-0006
- Question: the full-chain simulation (every pair adjudicated) failed assembly
  with `PROVENANCE_INCOMPLETE` on 12 documents; why?
- Evidence: 12 of 9,288 decided documents carried the drafter's evidence
  passage ids into the adjudicated row, and those passages were graded 0 (the
  drafter can cite what it graded 0). The assembler rightly refuses a verified
  or adjudicated grade 2/3 whose evidence is not a decided positive passage.
  Example: `q-sdc-v1-000085`/`doc-contracts-en-04232` cited `p:b-0003` graded 0.
- Options: relax the assembler rule (weakens provenance), adjudicate passages
  in a new reply schema (prompt v2), or make the apply step pick valid evidence.
- Chosen: `apply-adjudication`, for an adjudicated grade of 2 or 3, keeps only
  evidence ids whose passage is graded 1 or higher and otherwise falls back to
  the document's positive passages, which the same step marks decided; if none
  exists it raises the typed error. Grades 0 and 1 are unchanged. This is the
  adjudicator's decision applied to the evidence it already cites, not a new
  grade by the tool.
- Proof: with the fix the fully adjudicated simulation assembled 9,288
  documents and 12,969 passages, all eight `sdc_v2 check` gates pass with
  `pool_unjudged: 0`, and `judgments publish` (to a temp path) plus strict
  `judgments validate` both exit 0 (51,340 documents, 69,896 passages). The
  simulated artifacts were deleted; no judgment of record was written.
- Revert: only with a different evidence rule in SPEC-0006/SPEC-0004.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) 5.5,
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md),
  [D-0118](decision-log.md)

### D-0118 - Rejected queries are adjudicated pair by pair, never dropped (2026-11-30)
- By: orchestrator, SPEC-0004 5.5/5.6
- Question: the dry-run assembly on real data passed every gate except
  `frozen_pool_has_no_unjudged_candidate` (9,054 draft pairs; publish refuses),
  so D-0116's "keep the drafts and disclose" cannot publish `sdc-v2`. How do a
  rejected query's pooled pairs reach an explicit grade?
- Evidence: the 81 rejects cover 2,665 draft document pairs; 1,497 have a grade
  above 0. A reviewer that rejects a query implicitly grades every listed
  document 0 (none of them answers it), which is the correct document-level
  grade even when the query's true target exists but was not pooled.
- Chosen: `sdc_v2 filter-review --rejects` writes the dropped rows to a
  separate log that `apply-review` never sees; `pool_drafter adjudicate
  --rejects` maps each reject to one `changed_grade` dispute per positive draft
  pair, with `review_grade: 0` and the reviewer's notes as the reason, and the
  third family decides. The query keeps its carried v1 judgments, no query is
  dropped, and every pooled pair ends `verified` or `adjudicated`; a pair the
  adjudicator calls `unjudgeable` stays unjudged, is disclosed, and publish
  refuses - the honest outcome.
- Check on real data (109 reviewed queries): 1,547 disputes - 1,497 from
  rejects and 50 changed grades - with 1,168 already-zero pairs and 3 accepted
  queries skipped.
- Revert: drop the `--rejects` log and publish nothing until a different
  answerability rule exists.
- Links: [D-0116](decision-log.md), [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md)
  5.5/5.6, [ADR-0026](../../adr/0026-llm-assisted-judgment-drafting.md)

### D-0117 - The checkout-independent order and identity work is proposed, not implemented (2026-11-30)
- By: orchestrator, WP-1.7
- Question: D-0099 (tie order follows the absolute-path `doc_id`) and D-0100
  (an index is not reconstructible from its record) block attributable
  cross-rebuild comparisons; what is the rule, and may it be implemented now?
- Options: implement the cheapest change (root-relative tie-break) immediately,
  do the full identity change now, or write the decision first.
- Chosen: [ADR-0041](../../adr/0041-checkout-independent-order-and-identity.md) is
  Proposed with a three-part rule: same-tree/same-commit comparisons until it
  lands; tie-break by root-relative path before `doc_id`, which needs a
  SPEC-0002 R18/R41 amendment and a re-captured fixture; then
  `doc_id = hash(root_key, rel_path)` with a declared root key and a schema
  bump; in parallel, record manifest hash, generator profile/seed, chunking
  recipe, and mtime policy in `index.metadata.json`. No engine code changes
  until a separate reviewer accepts the ADR (ADR-0029).
- Why not implement now: the order change is a ranking behavior change that
  freezes a new v1 order and invalidates the current golden; the identity change
  is a schema bump. Both must be measured as their own before/after, and the
  sdc-v2 B0 is same-tree, so neither blocks it.
- Revert: amend the Proposed ADR; nothing is implemented.
- Links: [ADR-0041](../../adr/0041-checkout-independent-order-and-identity.md),
  [D-0099](decision-log.md), [D-0100](decision-log.md),
  [SPEC-0002](../../specs/SPEC-0002-engine-api.md), [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)

### D-0116 - A prompt-v1 reject is not applied to sdc-v2 without whole-corpus evidence (2026-11-30)
- By: orchestrator, SPEC-0004 5.6/ADR-0026
- Question: the 109 completed reviews carry 81 `reject` verdicts (74 %), most
  arguing the query is "unanswerable"; should the log be applied?
- Evidence: the reviewer sees only the pooled documents and is told it cannot
  discover missing documents. For the 50 rejected queries that name an
  identifier (e.g. `CT-2025-01247`), that identifier occurs in exactly one
  `sdc-s` document, so the "no occurrence anywhere" claim is false; the
  identifier simply was not pooled, which is a recall failure, not an
  unanswerable query. No rejected identifier was actually absent from the
  corpus. The other 31 rejects are `needle_in_haystack` (19),
  `filename_partial` (6), and six identifier-shaped queries the pattern did not
  match.
- Options: apply the log as written (drops ~81 of 302 dev queries and hides
  recall failures), reject only the new pool rows and keep the query (needs an
  apply-review rule change), or leave the log unapplied until a third family
  decides.
- Chosen: the partial log is not applied and `sdc-v2` stays unpublished. When
  the review resumes, a reject is kept as a low-confidence dispute: the query
  keeps its `sdc-v1` judgments, its new pool rows stay unverified (so they are
  excluded and disclosed), and the per-category reject rate is reported. A
  reviewer cannot remove a query on pooled-only evidence (ADR-0026).
- Revert: apply rejects normally once SPEC-0004 defines a whole-corpus
  answerability check or a v2 reviewer prompt proves absence.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) 5.5/5.6,
  [D-0109](decision-log.md), [ADR-0026](../../adr/0026-llm-assisted-judgment-drafting.md)

### D-0115 - The reviewer endpoint ran out of credits (HTTP 402) at 109/302 queries (2026-11-30)
- By: orchestrator, SPEC-0004 R24
- Question: the prompt-v1 review ended with `complete: false` after the second
  pass; why?
- Evidence: the first pass recorded 105 of 302 queries as "HTTP 402"; the
  resumed pass answered 402 for all 193 remaining requests with 0 attempts.
  402 is payment required, not a transient or per-reply failure. The reviewer
  is `opengateway/deepseek-v4.1-flash-ultrafast` behind
  `SEEKY_DRAFT_BASE_URL`/`SEEKY_DRAFT_API_KEY` (D-0109).
- Tool change: 401/402/403 now raise `FatalClientError` and abort the review or
  adjudication run, cancelling queued requests, instead of writing one failure
  row per query. 429/5xx still retry (D-0108 budget unchanged).
- Decision: stop. Credits are a money hard stop (AGENTS.md 4), so the
  15-minute review automation and the finished draft-retry automation are
  paused; the 109 accepted replies stay in the resumable cache
  (`review-responses.jsonl`, ignored by git); the partial log is kept outside
  the repository. Resume with `resume-review.ps1` after a top-up; nothing in
  the prompt, brief, model identity, or set changes, so the cache is reused.
- Revert: none; re-enable the automation when the endpoint answers again.
- Links: [D-0108](decision-log.md), [D-0109](decision-log.md),
  [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) R24

### D-0114 - Reply parsers read inside a think block, not only outside it (2026-11-30)
- By: orchestrator, SPEC-0004 R24/ADR-0026
- Question: the prompt-v1 review failed about 40 % of queries with "reply with
  one JSON object only" although the reviewer endpoint answered them; why?
- Cause: the parsers stripped `<think>...</think>` *before* searching for the
  JSON, and a reasoning reply can carry the only object inside that block, so
  the strip deleted the answer. A greedy `\{.*\}` also spanned two objects.
- Options: edit prompt v1 (forbidden; a prompt change is v2 plus a redraft of
  the affected pairs), tolerate the loss and re-run until it passes (wastes
  hours and hides a tool defect), or fix the tool's extraction.
- Chosen: a shared `pool_drafter.replies.reply_objects` yields outermost
  balanced objects from the think-stripped reply first and the raw reply
  second. `review` takes the first object that validates as that query's
  review; `adjudicate` and `judge` take the first decodable object and keep
  their own validation. Prompt v1, brief v1, cache keys, row shapes, and the
  already-accepted replies are unchanged; a failed reply was never cached as a
  review, so the resume launcher retries it under the new parser.
- Revert: restore `_THINK.sub` + one greedy match only if a future endpoint
  provably never emits think blocks; the review log keeps its provenance.
- Links: [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) 5.6,
  [D-0104](decision-log.md), [D-0109](decision-log.md),
  [ADR-0026](../../adr/0026-llm-assisted-judgment-drafting.md)

### D-0113 - `cancel()` returns false when the worker won the terminal race (2026-11-30)
- By: orchestrator, WP-4.3/SPEC-0002-R32
- Question: a slow runner can publish `Completed` between `request_cancel()` and
  cancel's own `terminate(Cancelled)`, so `cancel()` returned true while the
  session ended `Completed`; what does "true" mean?
- Options: leave the test tolerant of either outcome, or make the return value
  match the published terminal.
- Chosen: `cancel()` returns `terminate(Cancelled)`'s first-wins result. True
  now means the session actually transitioned to `Cancelled`; false covers an
  already-terminal or already-completed session, including the worker winning
  the race. The call remains non-blocking and idempotent; no update is
  delivered after it returns. The test asserts `Cancelled` only when true and
  accepts any terminal otherwise.
- Revert: only with a different terminal-arbitration design; the R32 contract
  (true = transitioned) stays.
- Links: [SPEC-0002](../../specs/SPEC-0002-engine-api.md) R32,
  [D-0111](decision-log.md)

### D-0112 - sdc-v2 is assembled as a split-frozen successor of sdc-v1 (2026-11-30)
- By: orchestrator, WP-1.7/SPEC-0004 R24
- Question: `sdc-generator freeze-split` refuses a draft that already carries
  pool rows, and the draft layout uses `pools.draft.jsonl` rather than the
  published `pools.dev.jsonl`; how is sdc-v2 built and published?
- Options: hand-edit the frozen set (rejected), change the generator (spec
  change), or assemble the successor directly as `split_frozen`.
- Chosen: `tools/sdc-v2 prepare-review` writes the state-`draft` set that
  `qrels-drafter apply-review` needs; after the third-family adjudication,
  `sdc_v2 assemble --state split_frozen` carries sdc-v1's queries and verified
  judgments, adds only verified/adjudicated pool rows, re-computes the per-split
  digests and refuses unless they equal sdc-v1's, sets `supersedes: sdc-v1`,
  `test_exposure: unexposed`, and the v1 panel plus `b0-dense-only`; `check`
  runs the generator validator; `publish` writes the split-named files
  (`pools.dev.jsonl`, empty `pools.test.jsonl`); strict `judgments validate`
  closes. Pooled pairs left unjudged are disclosed by count, never graded 0.
- Revert: a generator/spec change that supports pooling before freezing can
  replace the split-frozen path; the assembled rows and report stay.
- Links: [PR #106](https://github.com/bgeneto/seeky/pull/106),
  [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) 4.7/5.6,
  [pool-drafts README](../../../bench/qrels/sdc/pool-drafts/README.md)

### D-0111 - The progressive fixtures avoid exact-score ties and accept an already-terminal cancel (2026-11-30)
- By: orchestrator, WP-4.3
- Question: on the pinned Ubuntu 24.04 runner,
  `session_emissions_match_the_committed_fixture` drifts on the beta/gamma
  equal-score tie (D-0099's path-derived `doc_id`) and
  `cancel_at_any_boundary_terminates_within_s4` sometimes reaches a completed
  session before the requested boundary; both are test assumptions, not
  ranking changes.
- Options: change production tie-breaking (violates SPEC-0002-R41's frozen v1
  order), or fix the fixtures/tests and keep D-0099 open for the identity fix.
- Chosen: the fixture corpus gives beta/gamma different body lengths so no
  exact-score tie exists; the committed fixture is re-captured. The cancel test
  treats an already-terminal `Finished(_)` as valid when `cancel()` returned
  false and only applies the 200 ms bound to an actual cancellation. No
  production code, v1 payload, score, or order changed; D-0099 remains the real
  identity fix before cross-rebuild comparisons.
- Revert: restore the old corpus/cancel assertions only with the path-independent
  `doc_id` fix and a re-captured fixture.
- Links: [D-0099](decision-log.md), [SPEC-0002](../../specs/SPEC-0002-engine-api.md)
  R38/R41

### D-0110 - Adjudicated grades use `verified` or `adjudicated` per SPEC-0004 provenance (2026-11-30)
- By: orchestrator, WP-1.7/SPEC-0004 R24
- Question: after `apply-review`, a changed grade is the reviewer's own draft, so
  a third family cannot be a second verifier of the original draft; how should
  the adjudicator's decision be recorded?
- Options: force `state: verified` + `adjudicated_by` everywhere (the generator
  validator rejects it), or follow SPEC-0004's state rules per case.
- Chosen: follow the schema. A `fix_grades` change (now drafted by the reviewer)
  is verified by the third family: `state: verified`, `verified_by` appends the
  adjudicator, `adjudicated_by` stays null, and the log keeps both the draft and
  review grades. A `needs_adjudication` query (still drafted by the inkling)
  takes the reviewer as the second participant and becomes `state: adjudicated`
  with `adjudicated_by: llm:gemini-4-neon@2026-11-30`. Both pass the generator's
  provenance validator; the applied qrels records the adjudicator in
  `verified_by`/`adjudicated_by` and the apply run takes `--adjudicated-by`.
  The fixed seven-key adjudication log row itself has no identity field and the
  prompt hash lives only in the run summary; adding either needs a
  SPEC-0004/qrels-drafter schema change and is deferred. `apply-review`
  overwriting the original `drafted_by` is the cause.
- Revert: if the log schema gains the identity or `apply-review` preserves the
  original drafter, the changed rows can become `adjudicated`; the decisions do
  not change.
- Links: [PR #108](https://github.com/bgeneto/seeky/pull/108),
  [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) 4.6/5.5,
  [D-0109](decision-log.md)

### D-0109 - The sdc-v2 review runs with prompt v1 on DeepSeek v4.1 Flash (2026-11-30)
- By: orchestrator, WP-1.7/SPEC-0004 R24
- Question: how is the pool reviewed, with which exact model/identity, and how
  does the log reach the judgment set?
- Options: an agentic reviewer with file access (not reusable unattended), or a
  per-query self-contained prompt on the OpenAI-compatible endpoint.
- Chosen: `tools/pool-drafter review` builds one self-contained prompt per
  query from prompt v1 plus the query, its draft grades and the graded passage
  evidence; the endpoint model is
  `opengateway/deepseek-v4.1-flash-ultrafast`, recorded as
  `llm:deepseek-v4.1-flash@2026-11-30` (the run date), at most 16 workers, with
  a resumable reply cache. It writes only the prompt-v1 log; it never mutates
  the drafts. The log is applied by `qrels-drafter apply-review`, which needs a
  state-`draft` set (queries + pool qrels); `tools/sdc-v2 prepare-review` will
  provide it. Reviewer changes become the reviewer's own drafts and require the
  third-family adjudication (D-0110); a `fix_query` is reported, not applied.
- Revert: a new reviewer or prompt version is a new review run over the drafts;
  the old log stays.
- Links: [PR #105](https://github.com/bgeneto/seeky/pull/105),
  [judgment review prompt](../../benchmarks/judgment-review-prompt.md),
  [pool-drafter README](../../../tools/pool-drafter/README.md)

### D-0108 - The sdc-v2 launcher allows 600 s per draft request (2026-11-30)
- By: orchestrator, WP-1.7/SPEC-0004 R24
- Question: the drafter's default per-request timeout is 180 s while a
  reasoning reply is ~2,900 tokens and the endpoint can queue 16 of them; a
  timed-out request is retried and only slows the cache.
- Options: keep 180 s, or raise the per-request budget for this long job.
- Chosen: `scripts/run-sdc-v2-dev.ps1` takes `-Timeout` (default 600 s) and
  passes `--timeout` only in draft mode. The current in-flight run keeps 180 s;
  every resume uses 600 s. No model, identity, brief, or output changes; the
  cache is the source of truth.
- Revert: pass `-Timeout 180` on the next run.
- Links: [pool-drafter README](../../../tools/pool-drafter/README.md), D-0107

### D-0107 - The sdc-v2 draft stays on the `FUPiA`/Inkling-2-Mini backend (2026-11-30)
- By: orchestrator, WP-1.7/SPEC-0004 R24
- Question: the `FUPiA` drafter emits about 1,020 reasoning tokens per pair
  and the endpoint's aggregate draft throughput is roughly 0.04-0.06 pairs/s
  (a 40-70 h run); should the draft switch to a faster alias?
- Options: `FUPiA-fast` (faster tiny-request latency), the direct
  `Inkling-2-Mini` alias, or keep `FUPiA` and run resumably.
- Chosen: keep `FUPiA`. It and `Inkling-2-Mini` share the same system
  fingerprint (`vllm-0.34.0rc1.dev1178+g555d0e316-4113305e`), so they are the
  declared drafter; `FUPiA-fast` has a different fingerprint
  (`fp_020ef1d3d8`), i.e. a different backend/model, and switching would change
  the drafter identity and quality. The draft is resumable from
  `responses.jsonl`; run it in 8 h detached windows and re-launch until complete.
  The rate and the disclosure go into the morning report.
- Revert: if the maintainer reconfigures the same model on a faster backend,
  keep the identity and re-run the remaining pairs from the cache.
- Links: [pool-drafts README](../../../bench/qrels/sdc/pool-drafts/README.md),
  D-0104

### D-0106 - The shell projects six index/provider/config surfaces through `seeky-engine` (2026-11-30)
- By: orchestrator, WP-7.4/WP-7.6/WP-7.7
- Question: how does the shell expose index status/mode, reindex, config
  snapshot, provider diagnostics and reveal without a direct dependency on the
  banned `seeky-core` crate, and what do those projections return?
- Options: add a `seeky-desktop` wrapper to `deny.toml` (a maintainer hard
  stop), or re-export the needed pure types from `seeky-engine`.
- Chosen: re-export `GovernorMode`, `GovernorStatus`, `IndexStatus`,
  `ReindexScope`, and `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` from `seeky-engine`
  (additive, no behavior change) and keep the shell's only engine edge.
  `get_index_status` returns the engine status plus per-root coverage;
  `set_index_mode` maps `default|full_speed|paused`; `reindex` returns the
  post-enqueue `IndexStatus` because `JobHandle` has no cross-IPC identity and a
  blocking `wait()`; `config_snapshot` returns the canonical document plus its
  SHA-256; `get_provider_diagnostics` returns the engine envelope and the sink
  forwards one envelope per provider event; `reveal_document` reveals, never
  opens. `index-event` remains Open: `IndexControl::subscribe()` exists but is
  not reachable in a form that lets the shell own a forwarder, and no WP names
  the channel yet.
- Revert: when `index-event` gets a WP and a shell-reachable forwarder, add it;
  the re-exports and the six projections stay.
- Links: [PR #103](https://github.com/bgeneto/seeky/pull/103),
  [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) 4.8.1,
  [SPEC-0002](../../specs/SPEC-0002-engine-api.md) 10.4.5,
  [deny.toml](../../../deny.toml)

### D-0104 - How the `sdc-v2` depth-20 pool is drafted and which systems enter it (2026-11-29)
- By: maintainer decision (2026-11-29), recorded by the orchestrator, WP-1.7 / SPEC-0004 R24
- Question: the B0 reports show 82-89 % of top-20 results unjudged on
  `sdc-v1` dev, so Q1/Q2/Q3 and every ranking decision (WP-2.6 Stage B/C,
  WP-2.10, Phase 4) wait on the SPEC-0004 §5.6 pool. Who drafts it, from which
  systems, and when does the `test` pool follow?
- Options: (a) local Qwen3-0.6B drafts, hosted reviewer; (b) a stronger model
  on the maintainer's self-hosted endpoint drafts, a hosted model of another
  family reviews; pool every B0 run including filename-only and the
  schema-2 re-baselines, or only the diverse candidate systems; pool `test`
  now or after WP-3.4.
- Chosen:
  1. Drafter: `llm:thinkingmachines/Inkling-2-Mini@c9d028302cd0f035fdf8e7e91f089a4ce94d2195`
     (Apache-2.0; the Hugging Face revision current on 2026-11-29, as named by
     the maintainer) served by the maintainer's own vLLM endpoint, through
     `tools/pool-drafter` and the versioned
     [pool judgment brief](../../benchmarks/pool-judgment-brief.md) v1 (ADR-0028;
     `qrels-drafter` stays offline). At most 16 concurrent requests (the
     endpoint's `MAX_SEQS`). The endpoint address and key never enter the
     repository.
  2. Reviewer: a hosted model of a **different family** (not Thinking
     Machines) runs `judgment-review-prompt.md` on every draft before
     promotion (ADR-0026 decision 2; ADR-0028 bias mitigation).
  3. Dev pool: BM25-only (`b0-poc-lexical`) and the PoC hybrid (`b0-poc-cpu`)
     from their post-mtime-fix runs (they cover the 42
     `mixed_semantic_metadata` queries), plus dense-only re-run on the
     post-mtime index, because pooling needs diverse systems and dense-only
     retrieves what the other two miss (+19.69 cross-lingual points).
  4. Excluded: filename-only (0.0147 weighted nDCG@10, 97.8 % unjudged; never
     a candidate) and the schema-2 re-baseline runs, whose extra pairs are
     mostly D-0099 tie-order churn; D-0099 is fixed instead.
  5. `test` pool: after WP-3.4 indexes pdf/rtf/odt/epub/eml, so the panel is
     pooled once at full coverage. `sdc-v2` adds dense-only to
     `test_pool_system_ids` (allowed: `test_exposure` is `unexposed`).
  6. Later candidates (WP-4.7 fusion, WP-4.8 rerank) get a pool top-up in a
     new judgment-set version, as SPEC-0004 §5.6 already requires.
  7. Outputs live at `bench/qrels/sdc/pool-drafts/sdc-v2/dev/` (pool rows,
     draft qrels, the response cache, and `draft-summary.json`); reviews go
     to `bench/qrels/sdc/reviews/`. Assembling the full `sdc-v2` set (queries
     and verified `sdc-v1` judgments carried over, `supersedes: sdc-v1`) is a
     separate step after review.
- Revert: drop the drafts under `pool-drafts/` and redraft with another model
  and a new brief version; drafts are never regenerated in place after review.
- Links: [B0 quality](../../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md),
  [variants](../../benchmarks/results/2026-11-30-baseline-b0/quality-variants.md),
  [`tools/pool-drafter`](../../../tools/pool-drafter/README.md), D-0099, D-0105

### D-0105 — Report a judged-only secondary metric until the pool exists (2026-11-29)
- By: orchestrator, WP-1.7
- Question: with 82-89 % of top-20 results unjudged, should quality reports
  keep showing only nDCG@10 with missing-as-zero?
- Options: wait for `sdc-v2`; add a judged-only secondary metric
  (condensed-list nDCG@10, which drops unjudged documents before scoring, or
  bpref) next to the primary.
- Chosen: add condensed-list nDCG@10 as a **secondary, disclosed** metric in
  `seeky-eval`/`seeky-bench`; it never replaces the weighted primary and never
  decides a gate. It needs a SPEC-0003 amendment (new metric and report field)
  accepted under ADR-0029 before the harness change, so it is queued in plan
  §16, not implemented here.
- Revert: remove the metric from SPEC-0003 and the harness; the primary is
  unaffected.
- Links: [B0 quality §2.6](../../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md), D-0104

### D-0102 — The deployed load check is a 16-record per-kind parity subset (2026-11-30)
- By: orchestrator, WP-1.7
- Question: the B0 manifest shipped the full 1,100-record parity slice, so
  parity-on-load cost 26.4 s of the R6 cold start; what should the deployed
  check contain?
- Options: keep the full evidence slice in the manifest, drop the load check, or
  ship a small fixed subset while keeping the full report as evidence.
- Chosen: `emit-manifest --load-check-records N` (default 16) writes a
  deterministic **per-kind** subset (8 query + 8 passage at the default) into the
  deployed `parity_<variant>.jsonl`, keeps the full `parity.json`/full fixture
  as bake-off evidence, and refuses a count that cannot cover every kind. R6 on
  the B0 index: **2,010 ms median [2,002–2,047] vs 26,440 ms** full (n=5/10,
  −92.4 %), inside the 3 s budget; the negative control still fails closed.
  Caveats: measured on the B0 supported subset (5,589 docs), warm OS cache
  (`os_cache` uncontrolled), and the 16-record check is a smoke check, not the
  full parity report. No engine, default, config, or budget change.
- Revert: a model whose parity fixture cannot cover both workloads at N fails
  closed and needs a larger N; the full report stays the authority.
- Links: [R6 report](../../benchmarks/results/2026-11-30-baseline-b0/r6-parity-fixture.md),
  [B0 report](../../benchmarks/results/2026-11-30-baseline-b0/report.md),
  [PR #101](https://github.com/bgeneto/seeky/pull/101),
  [SPEC-0005](../../specs/SPEC-0005-model-manifest-and-ort-adapter.md)

### D-0103 — R46 shell semantics and the post-admission failure gap (2026-11-30)
- By: orchestrator, WP-4.3/WP-7.3
- Question: the spec fixes the three R46 commands but not `cancel_search`'s
  not-found behaviour, the filter argument shape, or how a session that fails
  after admission reaches the UI.
- Options: silent success for unknown ids, or a typed error; a shell filter DTO
  or a new engine serialization; a terminal channel message now or a recorded
  gap.
- Chosen: `cancel_search` is idempotent while the id is registered and returns a
  typed `UnknownSession` once it was never started or retired after `Finished`.
  The shell takes a snake_case `SearchFilters` DTO because `MetadataFilter` is
  `Serialize`-only. The forwarder cancels on a closed sink and carries only
  `SearchUpdate`; the terminal `SessionOutcome` is deliberately not transported
  (§10.4.5), so a **post-admission failure is not observable** in the UI. The
  UI implements the failed state for a rejected `start_search` and closes the
  session on `is_final`; a narrow terminal control message (or a second typed
  event) is a SPEC-0002 v2.1 follow-up. Also recorded: `seeky-engine` does not
  re-export `Emission`, so consumers cannot name `SearchUpdate.stage` without
  `seeky-core`; a one-line re-export is a follow-up.
- Revert: when a terminal control lands, remove the local cancel inference and
  the failure limitation; the DTO and unknown-id behaviour stay.
- Links: [PR #100](https://github.com/bgeneto/seeky/pull/100),
  [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §10.4.5,
  [PR #102](https://github.com/bgeneto/seeky/pull/102)

### D-0101 — The R4 walk checkpoints the store and excludes the runtime cache (2026-11-30)
- By: orchestrator, WP-1.7
- Question: the dense B0 run reported a 103.3 GB/1M disk footprint, about 13x
  the index's real size; which bytes should R4 count?
- Options: count the whole data directory, or count the index after the store
  checkpoints and exclude regenerable runtime caches.
- Chosen: the latter. `perf` now captures the passage count before
  `adapter.shutdown()`, walks the data directory **after** the shutdown (so the
  WAL is checkpointed), and skips `<data-dir>/cache/` (the ORT compiled graph,
  regenerated on first use) in addition to the harness sidecar; a unit test
  proves the skip. The B0 index-only figure is 7.77 GB/1M (45.3 MB / 5,829
  chunks), not 103.3 GB/1M. No budget value changed; the B0 report keeps the
  measured numbers and the corrected index-only figure.
- Revert: a provider-specific cache that is not regenerable must be counted by
  its own row, not re-included under R4.
- Links: [B0 report](../../benchmarks/results/2026-11-30-baseline-b0/report.md),
  [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md) §4.10

### D-0100 - The B0 index provenance is not reconstructible from the record (2026-11-30)
- By: orchestrator, WP-1.7
- Question: why does the same corpus manifest produce a different BM25 baseline
  (0.2380 vs 0.2264) after the schema-2 index rebuild, although the B0 binary on
  the current tree reproduces the rebuilt numbers exactly?
- Options: treat the difference as ranking drift, or record an index-provenance
  gap.
- Chosen: record the gap. The SDC manifest `corpus_hash` is shared by several
  generated trees, and `index.metadata.json` stores no chunker profile or tree
  identity, so a past index cannot be reconstructed from its record. The
  schema-2 bump also makes the schema-1 B0 indexes unusable (`INDEX_INCOMPATIBLE`),
  so every post-WP-4.3 comparison necessarily rebuilds. The variant report uses
  same-index re-baselines for attributable comparisons and labels the B0 series
  as a cross-collection reference. Follow-up: content-address the corpus hash,
  record the chunker/profile and generation recipe in the sidecar, and pin the
  tree (or a tree digest) before the next B0 comparison. No default or budget
  change; the recorded B0 numbers stand as measured.
- Revert: re-run B0 from a pinned, content-addressed tree after the sidecar
  change; the provenance rule stays.
- Links: [variants report](../../benchmarks/results/2026-11-30-baseline-b0/quality-variants.md),
  [B0 performance](../../benchmarks/results/2026-11-30-baseline-b0/report.md),
  [B0 quality](../../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md),
  D-0099

### D-0099 — Equal-score order depends on the checkout path through `doc_id` (2026-11-30)
- By: orchestrator, WP-1.7
- Question: why did the mtime re-run move tie-heavy categories (exact_identifier,
  known_item) when every document's bytes and judgments were unchanged?
- Options: accept it as noise, or record it as a reproducibility defect.
- Chosen: record it. `files.doc_id` is `hash_key` over the **absolute** path
  (`crates/seeky-store/src/writer.rs`), and equal fused scores are broken by
  `doc_id` ascending (`crates/seeky-search/src/outcome.rs`). Rebuilding the same
  corpus from another checkout changes the tie order; in the mtime run the churn
  accounts for -3.3 (BM25-only) and -0.7 (PoC) weighted points while Recall@100
  is unchanged. The overall before/after is therefore a mixture; the isolated
  date fix is +5.94 / +5.81 on the rebuilt identities, and no quality gate is
  claimed from either number. Follow-up: make document identity independent of
  the absolute checkout path (root-relative identity) or stop using `doc_id` as
  the final tie-break, and add slice-level paired CIs before Q2 is decided on
  point deltas. Owner: WP-2.4/WP-4.4 follow-up; the B0 tie on the original index
  stands as the reference.
- Revert: re-run Q1/Q2 after the identity/tie-break fix; the recorded numbers
  stay as measured.
- Links: [mtime report](../../benchmarks/results/2026-11-30-baseline-b0/quality-mtime.md),
  [B0 quality](../../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md)

### D-0098 — Phase 7 uses the plan/SPEC-0002 work-package numbering (2026-11-30)
- By: orchestrator, SPEC-0014 v2
- Question: the drafting brief assigned filters to WP-7.4, preview to 7.5,
  provisioning to 7.6 and settings to 7.7, while plan §7 and accepted SPEC-0002
  §10.3 assign 7.4 folders, 7.5 filters, 7.6 settings and 7.7 preview. Which
  numbering governs?
- Options: the brief or the binding documents.
- Chosen: the binding documents. SPEC-0014 v2 maps R31-R36 to WP-7.4 (roots,
  coverage, first-run/lane status), R37-R41 to WP-7.5 (filters), R42-R48 to
  WP-7.6 (settings, providers, notices, packs), R49-R52 to WP-7.7 (preview), and
  the plan §15.3 rows follow. Provisioning is split: progress/first-run in 7.4,
  notices/pack actions in 7.6, both consistent with ADR-0018 and SPEC-0013-R26.
  The brief's mapping is rejected; any future worker brief must use the table in
  SPEC-0014 v2 §2.1.
- Revert: only by amending the plan and SPEC-0002 §10.3 together, with a new
  decision log entry.
- Links: [SPEC-0014](../../specs/SPEC-0014-desktop-experience.md) §2.1,
  [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §10.3,
  [plan](seeky-implementation-plan.md) §7

### D-0097 — S/I/R/D budgets are locked v1; O/V stay provisional (2026-11-30)
- By: orchestrator; accepted by the delegated reviewer under ADR-0029
  (llm:deepseek-flash@2026-11-30)
- Question: lock the methodology's S/I/R/D budgets after the B0 baseline, or
  keep them provisional until a full-coverage `sdc-m` run exists?
- Options: lock at the methodology §5 values; adjust them to the B0 subset;
  lock only the budgets the B0 verifies; wait.
- Chosen: lock S1-S6, I1-I5, R1-R6, and D1/D2 at their §5 values under
  [ADR-0040](../../adr/0040-locked-budgets-v1.md); O1-O4/V1-V5 stay provisional
  until their own Stage B; Q1-Q8 are not locked or claimed. B0 is a
  supported-subset baseline (5,589/9,000 documents, 5,829 chunks), not the
  scale verification: R1 (750 MB), R4 (4.29 GB/1M lexical and 7.77 GB/1M dense,
  index-only), R6 (26.58 s) and projected I3 (~31.4 min/100k) are recorded as
  misses; S5 dense is at the ceiling (1.477, CI [1.440, 1.502]). D1 is a
  provisional pass without PDFium (final in WP-9.4); no NPU budget is locked
  (ADR-0038, 1.0 CPU-only).
- Revert: only a superseding ADR may change a locked value; the recorded B0
  numbers stay as measured.
- Links: [ADR-0040](../../adr/0040-locked-budgets-v1.md),
  [methodology](../../benchmarks/methodology.md) §5,
  [B0 performance](../../benchmarks/results/2026-11-30-baseline-b0/report.md),
  [B0 quality](../../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md),
  D-0092, D-0094

### D-0096 - The B0 variants run through the ranking config, not a hand-wired harness (2026-11-30)
- By: orchestrator, WP-1.7
- Question: how should dense-only, filename-only and the Gety 0.2/0.8 reference
  be evaluated when `Engine::search_with` rebuilds `baseline_config` from
  hardcoded depths and `SearchOptions` has no ranking field?
- Options: hand-wire the frozen path, or use the WP-4.3 ranking config through
  the session API.
- Chosen: `tools/seeky-bench` gained an optional `ranking` document, applied by
  `Engine::set_ranking_config` before any query; a ranked `eval` drains the
  WP-4.3 session (the only engine path that reads the config) and aborts unless
  the final update's `config_hash`/`config_version` matches. `perf` and
  `bakeoff` refuse a ranking config rather than silently measuring the frozen
  path, and a lexical control reproduced the frozen v1 path 279/279
  row-for-row and score-for-score. Results on `sdc-v1` dev, same rebuilt index:

  | System | Weighted nDCG@10 | Paired vs PoC | Notes |
  |---|---:|---|---|
  | BM25 re-baseline | 0.2380 | tie (-0.65 [-4.14, +3.01]) | 279/279 identical to the frozen path via the lexical control |
  | PoC re-baseline | 0.2445 | - | schema-2 index |
  | Dense-only | 0.2195 | inconclusive (-2.50 [-4.80, -0.16]) | significant macro/MRR/Recall/Success losses, +19.69 cross-lingual vs PoC |
  | Filename-only | 0.0147 | significant loss (-22.97 [-26.95, -18.98]) | not viable; 97.76 % unjudged, 0.0000 on filename_partial |

  Gety's raw-score `0.2*(-bm25) + 0.8*cosine` is outside the closed
  `FusionKind` set (`Convex` min-max normalises first), so it needs a new
  fusion kind plus an ADR and was not faked. No default or budget changes.
- Revert: the harness change is additive and off by default; the measured
  numbers stand as recorded.
- Links: [variants report](../../benchmarks/results/2026-11-30-baseline-b0/quality-variants.md),
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md),
  [PR #99](https://github.com/bgeneto/seeky/pull/99)

### D-0095 — The SDC generator must materialize the declared `modified_at` (2026-11-30)
- By: orchestrator, WP-1.7 / WP-3.4
- Question: why do all 42 `mixed_semantic_metadata` queries return zero
  documents in both B0 systems although the corpus declares matching dates?
- Options: change the queries, change the filter, or fix the generated corpus.
- Chosen: fix the generator. `tools/sdc-generator` now stamps each rendered
  file with its declared `modified_at` (`os.utime`, integer epoch ns from the
  seed, never a clock); the corpus hash and frozen qrels are unchanged, but the
  index must be rebuilt (`file_key`/`modified_ns` change). Evidence
  ([`quality-mtime.md`](../../benchmarks/results/2026-11-30-baseline-b0/quality-mtime.md)):
  `mixed_semantic_metadata` nDCG@10 0.0000 -> 0.4243 (BM25-only) and 0.4177
  (PoC); 18 of 42 queries still return nothing, exclusively because their
  matching documents are odt/rtf/eml/epub/pdf (WP-3.4 extraction). On the same
  rebuilt identities the isolated date fix is +5.94 / +5.81 weighted points;
  the larger before/after mix also contains checkout-path tie churn (D-0099),
  so no quality gate is claimed from it.
- Revert: a future corpus version that stores a different declared time is a
  normal SPEC-0004 amendment, not a workaround here.
- Links: [mtime report](../../benchmarks/results/2026-11-30-baseline-b0/quality-mtime.md),
  [B0 quality](../../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md),
  [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md),
  [sdc-generator](../../../tools/sdc-generator/README.md),
  [PR #98](https://github.com/bgeneto/seeky/pull/98)

### D-0094 — The B0 quality half is a tie on the primary metric (2026-11-30)
- By: orchestrator, WP-1.7
- Question: does the as-built PoC hybrid beat BM25-only on `sdc-v1` dev, and
  does that lock a quality gate?
- Options: claim Q1, claim nothing, or record a baseline with its limits.
- Chosen: record a baseline, no gate. On 322 default dev queries the PoC scores
  0.2432 weighted nDCG@10 against BM25-only 0.2264: +1.67 points with a 95 % CI
  of [-2.11, +5.31], a tie. It gains conceptual (+21.7) and exploratory (+30.3)
  and loses exact_identifier (-25.0), known_item (-9.7) and needle (-5.2);
  81.9-89.4 % of top-20 results are unjudged, and 38 % of documents are
  unindexed, so Q1/Q2/Q3 stay open. No default or budget value changes; the
  test split is untouched (`test_exposure: unexposed`). Budgets are locked
  independently by ADR-0040.
- Revert: re-run after WP-3.4 coverage, the generator mtime fix, the deeper
  pool, and the WP-4.3 variants; the recorded numbers stay as measured.
- Links: [quality half](../../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md),
  [B0 perf report](../../benchmarks/results/2026-11-30-baseline-b0/report.md),
  [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md),
  [PR #96](https://github.com/bgeneto/seeky/pull/96)

### D-0093 — The schema-2 snapshot re-baselines the WP-1.8 gate once (2026-11-30)
- By: orchestrator; accepted by the delegated reviewer under ADR-0029
- Question: does the declared `EngineConfigSnapshot` schema-2 bump (SPEC-0002 v2
  R41) authorize re-baselining the WP-1.8 smoke gate, whose only failure is the
  config-hash equality?
- Options: one-time override under an Accepted ADR; a new baseline report; widen
  the threshold; keep a schema-1 hash in a schema-2 build.
- Chosen: one-time override under
  [ADR-0039](../../adr/0039-config-snapshot-v2-rebaseline.md), named explicitly for
  PR #95 and SPEC-0002 v2 schema 2. Only baseline-to-candidate config-hash
  equality is waived; the 1.0-point nDCG@10 ceiling, all-clean and
  repeat-equals-candidate hashes, current-`main` baseline, frozen
  `sdc-smoke-v1`, test-exposure, and ranking invariants stay. B0's schema-1
  hashes are never compared with schema-2 runs; the next perf comparison starts
  a schema-2 baseline. The B0 numbers stay as measured. The maintainer-applied
  `smoke-rebaseline` label step is delegated to the orchestrator under ADR-0029
  because it is the documented, reversible override in the same gate.
  SPEC-0003's v0.5 wording ("their config-hash baseline is unchanged") means the
  v1/v1.1 *run-record* schema stays 1; the engine snapshot hash changes once, and
  a v0.6 changelog row records that reading without editing any requirement.
- Revert: revert the smoke-gate re-baseline commit/PR and ADR-0039's
  authorization; there is no threshold to undo.
- Links: [ADR-0039](../../adr/0039-config-snapshot-v2-rebaseline.md),
  [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §10/R41/§10.5.7,
  [PR #95](https://github.com/bgeneto/seeky/pull/95),
  [B0 report](../../benchmarks/results/2026-11-30-baseline-b0/report.md),
  [smoke-gate activation](../../benchmarks/smoke-gate-activation.md)

### D-0092 — B0 performance is recorded on the supported-format `sdc-s` subset (2026-11-30)
- By: orchestrator, WP-1.7
- Question: which deployment and corpus define the B0 performance baseline, and
  what do its numbers mean when the as-built extractor indexes only 5,589 of
  9,000 documents?
- Options: wait for WP-3.4's engine wiring and PDFium in the harness before
  measuring, or record the supported-subset baseline now and re-run at full
  coverage later.
- Chosen: record now at commit `2cd9f68`, on `sdc-s` regenerated with the C3
  `needle_mode: per_document` profile (corpus hash `3dbc2e22...`), with the
  provisional deployable `bekko-a8m` `text-published_mixed` graph (byte-identical
  to the WP-2.6 Stage B locked artifact). 50 dev queries x 30 repetitions, all
  suites, both configs, quiet window verified. The series is explicitly a
  supported-subset baseline: 5,829 chunks, not the 109,689 canonical passages or
  `sdc-m`. It records R1 (750 MB idle RSS), R4 (7.77 GB/1M index-only) and R6
  (26.6 s cold semantic start, dominated by the 1,100-record parity-on-load
  fixture) as misses, I3 projected at ~31.4 min per 100k (a borderline miss),
  and S5 dense at 1.477 [1.440, 1.502]. The harness's R4 walk includes the ORT
  compiled cache and an uncheckpointed WAL, so that reported figure is not an
  index footprint and needs a harness fix. No default, budget value, or engine
  behavior changed; the budgets ADR follows the B0 quality half.
- Revert: re-run B0 at full `sdc-s` and `sdc-m` coverage after WP-3.4 wiring and
  the parity-fixture/R1/R4 follow-ups; the method and the recorded misses stay.
- Links: [B0 report](../../benchmarks/results/2026-11-30-baseline-b0/report.md),
  [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md),
  [runbook](../../benchmarks/wp17-perf-runbook.md)

### D-0091 — SPEC-0002 v2 accepted; progressive sessions are the v2 transport (2026-11-29)
- By: orchestrator; accepted by the delegated reviewer under ADR-0029
- Question: accept the progressive-search API and settle its open questions?
- Options: accept with the recorded resolutions, or keep iterating.
- Chosen: accept. Q1 S4 is measured on the observable terminal outcome (a
  single ONNX run is not preemptible); Q2 the session is a pull handle; Q8
  interactive filters are allowed on sessions while `search_with` keeps the v1.1
  rejection; Q11 adds `EngineError::SearchBusy` plus the telemetry enum
  variants; Q12 publishes `IndexControl` but not a unified `Engine::subscribe`.
  The three versioned v1.1 changes are telemetry schema 2, snapshot schema 2
  (new baseline), and `SearchBusy`; v1 search/commands/goldens stay frozen.
  SPEC-0003 records schema 2 only for v2 runs; the overview's four emissions
  are corrected in D-0089.
- Revert: a v2.x ADR may change the transport or budgets; v1 stays frozen.
- Links: [PR #93](https://github.com/bgeneto/seeky/pull/93),
  [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §10,
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md)

### D-0090 — Provider settings are exposed; application waits on the infer API (2026-11-29)
- By: orchestrator, WP-5.1
- Question: how much of the engine-side provider surface should 1.0 apply when
  no provider is measured and WP-5.2-5.6 are deferred?
- Options: wire every numeric setting into inference now, or expose/persist the
  surface and keep `Auto` conservatively on CPU.
- Chosen: expose `providers.*`, diagnostics/events, detection, availability,
  measurements, and policy persistence; `Auto` stays CPU-only, `Backend::Cpu`
  is explicit, detection runs at registry start (not in `Engine::open`), and
  unparseable persisted settings keep defaults while explicit setters return
  `InvalidInput`. A divergent per-workload choice resolves to CPU because one
  `SessionConfig` per component exists; applying numeric settings and
  per-workload sessions needs a `seeky-infer` API change (WP-5.2+).
- Revert: apply the numeric settings with the infer API change when a provider
  is measured.
- Links: [PR #94](https://github.com/bgeneto/seeky/pull/94),
  [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md),
  [ADR-0038](../../adr/0038-release-1-0-cpu-only-npu-deferred.md)

### D-0089 — The architecture overview now names four emissions (2026-11-29)
- By: orchestrator, SPEC-0002 v2 review
- Question: `architecture/overview.md` §3 listed three progressive updates
  (Instant/Hybrid/Refined) while SPEC-0010 §5.1 defines four emissions, with
  the reranked pass as its own emission replacing the Refined ordering.
- Options: keep the overview's three-row model (and contradict the accepted
  ranking spec), or update it to four emissions.
- Chosen: update the overview to Instant, Hybrid, Refined, and Reranked, with
  Hybrid carrying the document layer and Reranked replacing the Refined
  ordering; no code or spec behavior changed. The SPEC-0002 v2 draft is the
  transport contract for these four points.
- Revert: only with a SPEC-0010 revision, not by editing the overview alone.
- Links: [overview](../../architecture/overview.md),
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md) §5.1,
  [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §10

### D-0088 — MMR stays off; floor 0 is the candidate after Q7 misses (2026-11-29)
- By: orchestrator, WP-4.9
- Question: adopt MMR diversity, and with which relevance floor?
- Options: keep diversity off, use lambda 0.8 with floor 0.25, or lambda 0.8 with floor 0.
- Chosen: keep `diversity.enabled = false`. The initial floor 0.25 costs 1.56
  nDCG points on the exploratory slice (Q7 allows 1.0); floor 0 costs 0.87 and
  improves distinct relevant directionally. On full dev, lambda 0.8 raises nDCG
  +0.0142 and drops the duplicate rate 0.2825 -> 0.1956 (Holm p 0.001), so
  floor 0 is the WP-4.12 candidate; no default or rule changed.
- Revert: none; a `sdc-v1` test and WP-4.12 decision supersede the candidate.
- Links: [PR #89](https://github.com/bgeneto/seeky/pull/89),
  [report](../../benchmarks/results/2026-11-29-mmr/report.md),
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md)

### D-0087 — Generations promote atomically; the deployed S5 run is still owed (2026-11-29)
- By: orchestrator, WP-3.7
- Question: can index generations be promoted safely without search downtime, and
  are the interference budgets proven?
- Options: mark WP-3.7 Done on the hardware-free tests, or keep it In progress
  until the deployed-model S5/R3/R4 run exists.
- Chosen: In progress. Atomic promotion, failed-build isolation, generation-
  scoped caches, crash-safe readers, and unreferenced GC are implemented and
  tested (19 store + 3 engine tests), but the S5/R3/R4 numbers need the installed
  ONNX assets on `sdc-s`/`sdc-m`; the ignored harness is committed and no number
  is claimed. No default or golden changed; the smoke gate is green.
- Revert: none; the remaining run only verifies, it does not change behavior.
- Links: [PR #91](https://github.com/bgeneto/seeky/pull/91),
  [report](../../benchmarks/results/2026-11-29-generations/report.md),
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)

### D-0086 — The release checklist reads a committed evidence declaration (2026-11-29)
- By: orchestrator, WP-9.2
- Question: SPEC-0015 names no input file for the checklist, and the tool needs
  budget and tier facts.
- Options: infer them from arbitrary reports, or require a committed
  `releases/<version>/evidence.json` plus `release.config.json` keys.
- Chosen: the checklist reads the committed `evidence.json` declaration;
  `release.config.json` gains `gate_budgets` (D2/O3/V3) and `evidence_tiers`,
  D1 stays from exact record bytes, and a report declaring a different
  threshold is `E_EVIDENCE_STALE`. No budget value changed; the command accepts
  the spec's `check`/`--report` spellings and never signs or publishes.
- Revert: change the input shape only with a SPEC-0015 revision.
- Links: [PR #90](https://github.com/bgeneto/seeky/pull/90),
  [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md)

### D-0085 — Capability coverage is exact per root; the poll gate runs on T1 (2026-11-29)
- By: orchestrator, WP-6.3
- Question: how should semantic coverage be reported and gate-checked?
- Options: report a single process-wide number, or exact per-root/per-generation
  counts with the one-root fast path; verify the 5 ms poll on the dev machine or
  on T1.
- Chosen: exact per-root counts (empty root 1.0, no generation 0.0) with a
  scalar fast path for the one-root shape; a multi-root per-file split is exact
  but ~40 ms at 100k, so the locked 5 ms budget names the one-root shape. The
  dev-machine p95 of 2.1 ms is not a claim; the T1/`sdc-m` run is in the
  maintainer queue. R19 stays unverified until then.
- Revert: change the budget only via the methodology/ADR, not by widening.
- Links: [PR #88](https://github.com/bgeneto/seeky/pull/88),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md)

### D-0084 — CUDA frozen: R23 overrides R10's GPU offer, engine selector next (2026-11-29)
- By: orchestrator, WP-5.7
- Question: R10 requires a GPU-tier offer but R23 freezes CUDA, and the engine
  still has a `Backend::Cuda` selector.
- Options: keep offering a CUDA tier that cannot be satisfied, or read R10
  through R23 and offer only non-frozen providers.
- Chosen: no GPU-tier offer for an NVIDIA discrete GPU, because the only
  provider it could name is frozen; a persisted pre-freeze offer is stale. R10
  is read as scoped to non-frozen providers. The remaining engine selector and
  snapshot label resolve to a refused explicit CUDA and are a WP-6.3/engine
  deprecation follow-up so 1.0 does not advertise CUDA.
- Revert: if a GPU EP returns post-1.0, a new ADR reopens the offer.
- Links: [PR #86](https://github.com/bgeneto/seeky/pull/86),
  [ADR-0016](../../adr/0016-cpu-first-npu-ready-execution.md),
  [ADR-0038](../../adr/0038-release-1-0-cpu-only-npu-deferred.md)

### D-0083 — BM25 k1/b tuning is blocked by FTS5's compiled-in scorer (2026-11-29)
- By: orchestrator, WP-4.6
- Question: R34 needs tunable BM25 `k1`/`b`, but the default lexical backend is
  SQLite FTS5 and `LexicalQuery` has no parameter carrier.
- Options: add a custom SQL rank function and a generation build key, parameterize
  the Tantivy challenger, or record the requirement as blocked.
- Chosen: record it blocked and keep the defaults. FTS5's `bm25()` has
  k1=1.2/b=0.75 compiled in and accepts only column weights; the Tantivy
  challenger also uses its default similarity. Honoring R34 requires a storage
  change (custom rank + build key) or a parameterized challenger, both outside
  WP-4.6 and neither justified by the current tie. R34 stays Open; the other
  length-bias corrections are implemented and off by default.
- Revert: implement a parameterized scorer with the generation build key when
  the lexical Stage B or Tantivy adoption justifies it.
- Links: [PR #83](https://github.com/bgeneto/seeky/pull/83),
  [report](../../benchmarks/results/2026-11-29-length-bias/report.md),
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md)

### D-0082 - EP library size: measure on T1, then a budget row by ADR (2026-11-29)
- By: maintainer (recorded by `llm:claude-opus-5-5@claude-opus-5-5`)
- Question: hardware-conditional execution-provider libraries have no locked
  size budget (SPEC-0012 §7 Q3, SPEC-0013 §7 Q8).
- Options: set a ceiling now; measure and only report; measure on T1 and add a
  budget row by ADR.
- Chosen: measure on T1 and add the row by ADR. Under ADR-0038 no NPU EP ships
  in 1.0, so the measurement covers the GPU-tier EP libraries per platform
  first; NPU EPs are measured when that work resumes. Agent task (plan §16).
- Revert: drop the plan item; the libraries stay reported without a ceiling.
- Links: [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md) §7 Q3,
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) §7 Q8

### D-0081 — Release 1.0 ships CPU-only (2026-11-29)
- By: maintainer (recorded by `llm:claude-opus-5-5@claude-opus-5-5`)
- Question: K3 (Intel NPU parity) fails on OpenVINO 2025.1 / driver
  32.0.100.3717; re-test before the Phase 5 exit, or ship 1.0 without NPU?
- Options: re-test on newer ORT/OpenVINO/driver; ship 1.0 CPU-only.
- Chosen: ship 1.0 CPU-only; WP-5.2–5.6 are post-1.0, WP-5.1 and WP-5.7 stay;
  P2 remains an architectural rule. ADR-0038; vision §7 moves NPU acceleration
  to the deferred list (maintainer-authorized vision edit).
- Revert: supersede ADR-0038 and restore the vision line and Phase 5 exit.
- Links: [ADR-0038](../../adr/0038-release-1-0-cpu-only-npu-deferred.md)

### D-0080 — D2 raised to 350 MB (2026-11-29)
- By: maintainer (recorded by `llm:claude-opus-5-5@claude-opus-5-5`)
- Question: no parity-passing default set meets D2 ≤ 250 MB (smallest ≈
  305.6 MB, D-0026).
- Options: raise D2 by ADR; pick smaller models; accept the miss.
- Chosen: raise D2 to 350 MB (decimal bytes) by ADR-0037; what D2 counts is
  unchanged.
- Revert: supersede ADR-0037 and restore 250 MB in methodology §5.3, plan §1,
  and SPEC-0013.
- Links: [ADR-0037](../../adr/0037-d2-default-download-350-mb.md), D-0026, D-0076

### D-0079 — Snippet config shape is v2; the smoke-gate hash stays stable (2026-11-29)
- By: orchestrator, WP-4.10
- Question: SPEC-0011 adds snippet fields to `RankingConfig`, which changes
  its canonical hash; does the WP-1.8 gate need a re-baseline?
- Options: re-baseline the gate with an ADR, or verify the gate's own hash is
  independent of `RankingConfig`.
- Chosen: no re-baseline. The gate hashes `EngineConfigSnapshot`, which only
  carries `"snippets":{"enabled":true}` and does not consume `RankingConfig`;
  the real gate passed `WITHIN_THRESHOLD`, drop -0.637, candidate and repeat
  byte-identical. `RANKING_CONFIG_VERSION` is 2 and the ranking hash is
  `7a461a34` (prefix), visible only in ranking diagnostics.
- Revert: if the gate later starts hashing `RankingConfig`, re-baseline through
  the ADR-gated `--allow-config-change` path, never by widening the threshold.
- Links: [PR #84](https://github.com/bgeneto/seeky/pull/84),
  [SPEC-0011](../../specs/SPEC-0011-snippet-engine.md),
  [smoke runbook](../../benchmarks/smoke-gate-activation.md)

### D-0078 — Q4 passes on the collapsible-only metric; both are default report metrics (2026-11-29)
- By: orchestrator, WP-4.5/WP-4.12
- Question: does near-duplicate collapsing meet the redefined Q4, and should the
  new metrics be requested by default?
- Options: report them only when a report opts in, or request them everywhere.
- Chosen: Q4 passes — collapsible duplicate rate 14.17 % to 0.00 % (< 5 %) and
  family Recall rises 0.4774 to 0.5216 — and both `collapsible_duplicate_rate_k`
  and `family_recall_k` are in `DEFAULT_METRICS` because SPEC-0003-R33 says the
  evaluator "shall also compute" them. The all-kinds rate stays 15.42 % and is
  exactly the extension/version/scan pairs R29 protects; no threshold changed.
  The threshold-12 simhash control is deterministic after PR #85's sort fix.
- Revert: drop the metrics from defaults only with a SPEC-0003 change.
- Links: [PR #85](https://github.com/bgeneto/seeky/pull/85),
  [report](../../benchmarks/results/2026-11-29-near-duplicates/report.md),
  [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md)

### D-0077 - Q4 gate definition versus SPEC-0010-R29 (2026-11-29)
- By: maintainer, WP-4.5 escalation (recorded by `llm:claude-opus-5-5@claude-opus-5-5`)
- Question: Q4 (duplicate rate@10 ≤ 5 % over all cluster kinds, literal
  Recall@10 not lower) cannot pass under R29, which forbids collapsing across
  extensions and inside labeled version groups; on `sdc-smoke` dev the residual
  15.4 % is entirely such kinds and literal recall falls only because the
  qrels grade both copies of a pair.
- Options: A. redefine Q4 on collapsible duplicates and family recall;
  B. relax R29; C. keep Q4 and record a miss; D. re-judge the qrels per family.
- Chosen: **A** — keeps the gate's intent (no useless copies, no lost content)
  and R29's product guarantee; recorded in ADR-0036, methodology §5.5,
  SPEC-0010 §6, and the new SPEC-0003-R33 (Open, `seeky-eval`). Threshold,
  split, tier, and baseline are unchanged.
- Revert: supersede ADR-0036 and restore the methodology Q4 row.
- Links: [ADR-0036](../../adr/0036-q4-gate-counts-collapsible-duplicates.md),
  [PR #81](https://github.com/bgeneto/seeky/pull/81),
  [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md) R33

### D-0076 — Stage B recommends `bekko-a8m`; no default yet (2026-11-29)
- By: orchestrator, WP-2.6
- Question: which compact embedder should be the deployment candidate after
  Stage B?
- Options: `bekko-a8m`, `bekko-a25m`, `granite-97m-r2`; exclude the mid tier or
  wait for it.
- Chosen: recommend **`bekko-a8m`** for the compact tier (best deployed
  nDCG@10, lowest RSS and artifact size, only compact candidate at the I3 rate
  on long documents); `bekko-a25m` loses deployed quality despite the Stage A
  rank, and `granite-97m-r2` is slower. `gte-multilingual-base` fp16 fails
  parity-on-load (0.9215) and is refused by the engine; `arctic-m-v2` and
  `granite-311m-r2` are timeboxed out, so the mid tier is an explicit tie. No
  default is selected; Stage B S2 failed on the pre-fix vector path and must be
  re-measured after PR #66; Stage C (`sdc` test, CIs, ADR) remains.
- Revert: re-run Stage B/C with the mid tier and the fixed vector scan before
  the embedder ADR.
- Links: [PR #82](https://github.com/bgeneto/seeky/pull/82),
  [report](../../benchmarks/results/2026-11-28-embedding-bakeoff/summary.md)

### D-0075 — Reranker stays enabled and fails open with no model (2026-11-29)
- By: orchestrator, WP-4.8
- Question: should `rerank.enabled` stay true when no cross-encoder exists?
- Options: turn it off until WP-2.3, or keep the seam active with a typed skip.
- Chosen: keep it true; the deployed path reports `Skipped { NoModel }` with
  `Degraded`, and the fail-open identity is measured (all metrics +0.000000).
  The mechanics (pair floor vs S6, cache, reaggregation) are implemented and
  tested; Q6/S6/K1 wait on a real reranker (WP-2.3 not triggered) and the
  engine wiring (WP-4.3). No config hash change.
- Revert: disable by config if a future model makes the default undesirable.
- Links: [PR #80](https://github.com/bgeneto/seeky/pull/80),
  [report](../../benchmarks/results/2026-11-29-reranker/report.md)

### D-0074 — ADR-0034 accepted: exact-f32 stays, int8-rescore is the candidate (2026-11-29)
- By: orchestrator, WP-2.9; accepted by the delegated reviewer under ADR-0029
- Question: accept the dense-vector Stage A conclusion after the access-path
  fix?
- Options: adopt `int8-rescore` now, or keep exact f32 and treat the quantized
  configurations as candidates.
- Chosen: keep `exact-f32`. The access path is fixed (PR #66: 13.0–15.5×,
  bit-identical scores, bounded mmap), but Stage B/C and a paired test are
  missing. `int8-rescore` is the leading candidate at up to 448 dims (Q5 1.0000,
  2.00 GB/1M, R4 fit); at 768 dims nothing clears Q5 on both slices without the
  3.92 GB rescoring copy. R4-vs-768 is a budget decision, not a code choice.
- Revert: a later winning configuration supersedes the ADR with Stage B/C
  evidence.
- Links: [ADR-0034](../../adr/0034-dense-vector-index-and-quantization.md),
  [report](../../benchmarks/results/2026-11-29-vector-bakeoff/report.md)

### D-0073 — ADR-0033 accepted: structure 256/32 is the target recipe (2026-11-29)
- By: orchestrator, WP-2.10; accepted by the delegated reviewer under ADR-0029
- Question: accept the chunking recipe after the budget fix?
- Options: keep only the as-built window, adopt 256/32 now, or adopt 384/48.
- Chosen: keep the deployed window until a config change, with
  structure-aware 256/32 as the target and 384/48 viable **after** the post-fix
  quality re-measure. The budget fix is done (0.00 % at 256/32, 0.01–0.05 % at
  384/48), the heading path stays on, and the remaining work is owned by
  WP-2.10 (config snapshot/re-measure), WP-2.6 Stage B (dense evidence), and
  WP-3.4/WP-3.7 (encoding detection).
- Revert: a superseding ADR after the post-fix quality re-measure.
- Links: [ADR-0033](../../adr/0033-chunking-recipe-and-context-header.md),
  [report](../../benchmarks/results/2026-11-29-chunking-bakeoff/report.md)

### D-0072 — ADR-0035 accepted: fusion stays RRF k=60 (2026-11-29)
- By: orchestrator, WP-4.7; accepted by the delegated reviewer under ADR-0029
- Question: accept the fusion bake-off conclusion and its conditional
  candidates?
- Options: accept the tie and keep the default, or adopt a conditional
  challenger now.
- Chosen: accept. Equal-weight `rrf` k=60 stays; `weighted_rrf` and `convex`
  with a filename weight of 0.25 are the conditional candidates to re-test
  after ADR-0031 is adopted, WP-4.3 supplies the engine environment, a dense
  channel exists, and `sdc-v1` dev/test are available. The tie and Q1/Q2
  failures are recorded in [ADR-0035](../../adr/0035-fusion-default.md); no default
  or spec change.
- Revert: a later winning challenger supersedes the ADR; ADR-0003 is not
  superseded now.
- Links: [ADR-0035](../../adr/0035-fusion-default.md),
  [report](../../benchmarks/results/2026-11-29-fusion-bakeoff/report.md),
  [PR #78](https://github.com/bgeneto/seeky/pull/78)

### D-0071 — Fusion stays equal-weight RRF after the WP-4.7 screen (2026-11-29)
- By: orchestrator, WP-4.7
- Question: adopt weighted RRF, a different k, or a convex combination after the
  Stage A fusion bake-off?
- Options: adopt the nDCG leader, adopt only if all Q2 slices hold, or keep the
  baseline.
- Chosen: keep `rrf` k=60 equal weights. `convex-fname-low` and `wr-fname-010`
  beat the baseline on nDCG (Holm p 0.027/0.015) but lose Q2 on the
  cross-lingual and filename categories, and no fusion row beats the best
  single retriever (lexical-only); the leaders are tied with lexical-only. The
  default and config hash are unchanged; [ADR-0035](../../adr/0035-fusion-default.md)
  is Proposed and records the tie. Re-measure with a dense channel and after
  WP-4.3.
- Revert: none; a later winning challenger supersedes this entry.
- Links: [report](../../benchmarks/results/2026-11-29-fusion-bakeoff/report.md),
  [ADR-0035](../../adr/0035-fusion-default.md),
  [PR #78](https://github.com/bgeneto/seeky/pull/78)

### D-0070 — The release record stores signature state, never key material (2026-11-29)
- By: orchestrator, WP-9.1
- Question: SPEC-0015-R16 needs certificate identity/expiry and notarization
  facts, but the release record must never carry key material.
- Options: store paths/keys, omit the facts, or extend the record with state
  fields.
- Chosen: `signature.certificate {identity, not_after}`, `notarized`,
  `stapled`, and a per-artifact `signature.state` of `unsigned` (with reason) or
  `signed`; a missing/unknown/invented state fails, an expired certificate
  fails, and a certificate expiring within 60 days warns. The tool accepts no key or certificate path; the
  helper from PR #76 emits the compile-time public keys and verifies manifests.
- Revert: change the record shape only with a SPEC-0015 revision and a new
  decision.
- Links: [PR #75](https://github.com/bgeneto/seeky/pull/75),
  [PR #76](https://github.com/bgeneto/seeky/pull/76),
  [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md)

### D-0069 — The document layer caps passages, not documents (2026-11-29)
- By: orchestrator, WP-4.4
- Question: the brief's "8-document cap" does not match SPEC-0010, which caps
  passages per document; where should the disabled-signal mask live?
- Options: add a document-count cap not in the spec, or use §4.2's
  `document.passages_per_document = 8`; add a diagnostics field, or carry the
  mask on `RankingOutcome` until R58 lands.
- Chosen: the spec's passage cap with drop counters; the mask stays on
  `RankingOutcome` because §4.3's `RankingDiagnostics` field list is fixed until
  `search_ranked` (R58). The ablation is fixture-only until the engine can pass
  a config; that limitation is reported.
- Revert: move the mask into diagnostics when R58 lands.
- Links: [PR #74](https://github.com/bgeneto/seeky/pull/74),
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md)

### D-0068 — The smoke gate pins corpus mtimes instead of widening its threshold (2026-11-29)
- By: orchestrator, WP-3.2
- Question: the WP-1.8 gate failed with a 1.0038-point drop that came from
  checkout mtimes, not ranking: the filename channel orders by whole `modified`
  seconds and matches the absolute checkout path, so `candidate`/`baseline`
  appear in ordinary queries and file order depends on checkout time.
- Options: widen the 1.0 threshold, re-baseline, or normalize the inputs.
- Chosen: pin both checkouts' corpus mtimes to one instant in
  `smoke-gate.yml` before indexing. The drop becomes -0.637 (WITHIN_THRESHOLD),
  matching main's green runs; the residual is the documented D-0006 path
  artifact. No threshold, gate logic, config hash, or engine behavior changed,
  and `--require-clean` is unaffected.
- Revert: only with a gate redesign that removes the absolute-path filename
  match (D-0006), not by widening the threshold.
- Links: [PR #68](https://github.com/bgeneto/seeky/pull/68),
  [smoke runbook](../../benchmarks/smoke-gate-activation.md)

### D-0067 — Provider probing reports unknown capability and keeps Auto on CPU (2026-11-29)
- By: orchestrator, WP-5.1
- Question: should WP-5.1 query the OS for NPU/GPU/power and enable provider
  compilation, or keep the layer pure until measurements exist?
- Options: add platform probes and vendor dependencies now, or report unknown
  capability and leave `Auto` CPU-only.
- Chosen: `PlatformProbe` reports NPU/GPU/power as `Unknown` (no platform
  dependency), `providers.compiled_cache_enabled` stays false until WP-5.2 owns compilation, and `Auto` selects CPU because no measurement/EP exists. CUDA is
  refused before a session. The `#[allow(dead_code)]` seam will be dropped when
  WP-5.2 wires measurement/compile. Spec Q2 is closed: `allow_discrete_gpu`
  exists but nothing can satisfy it in 1.0.
- Revert: wire the probes and compilation in WP-5.2 with the measured parity gate.
- Links: [PR #72](https://github.com/bgeneto/seeky/pull/72),
  [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md)

### D-0066 — Query analysis never reads the filesystem (2026-11-29)
- By: orchestrator, WP-4.2
- Question: how should `in:` roots and the extension registry resolve during
  query analysis?
- Options: let the analyzer read the filesystem/store, or accept a
  caller-supplied environment (`now`, extension registry, root list).
- Chosen: the analyzer is pure over `QueryEnvironment`; `in:` resolves only
  against the caller's root registry, dates against the supplied `now`, and
  extensions from the index registry. The default environment leaves them inert
  until `seeky-engine` supplies them (WP-4.3). Inline filters are post-filters,
  which R17 permits; `RankingConfig` shape and hash are unchanged.
- Revert: none planned; pushing filters into the store would be a config/index
  change under a later spec.
- Links: [PR #73](https://github.com/bgeneto/seeky/pull/73),
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md)

### D-0065 — Asset licence review is opt-in, never silent (2026-11-29)
- By: orchestrator, WP-6.5
- Question: how should `review_required` assets (an ambiguous licence) flow
  through selection and notices?
- Options: treat them as allowed, refuse every build, or require an explicit
  flag.
- Chosen: refuse by default with a typed `LicenseRefused`, require the explicit
  `allow_review_required_license` flag for a reviewed asset, and never treat an
  unknown or forbidden SPDX as allowed; the notices document records `status` so
  the release gate can fail closed. Generation is deterministic and path-free.
- Revert: change only with an ADR-0022 amendment and a release-gate update.
- Links: [PR #70](https://github.com/bgeneto/seeky/pull/70),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md)

### D-0064 — The PoC model asset and Gety paths are removed, not kept behind a flag (2026-11-29)
- By: orchestrator, WP-6.4
- Question: keep the bundled OpenVINO IR and the Gety install discovery as a
  fallback, or remove them now that provisioning exists?
- Options: keep both behind a debug flag, or delete the 119.3 MB IR, the model
  LFS rule, and the Gety discovery, resolving PDFium from the app resources.
- Chosen: remove them; ADR-0007 is Deprecated. A release build ignores the
  path overrides, PDFium absence is a typed `Unsupported` for PDFs only, and a
  repository-hygiene test rejects Gety paths or committed weights. The measured
  bundles are 7.25 MB MSI / 5.07 MB NSIS without PDFium, which WP-9.1 ships.
- Revert: re-introduce a bundled asset only with a new ADR and a licence/
  size decision; the removed IR is not needed by any code path.
- Links: [PR #69](https://github.com/bgeneto/seeky/pull/69),
  [ADR-0007](../../adr/0007-temporary-lfs-model-asset.md),
  [distribution report](../../benchmarks/results/2026-11-29-distribution/summary.md)

### D-0063 — Provisioning ships an OS-trust transport, not a bundled root store (2026-11-29)
- By: orchestrator, WP-6.2
- Question: the real HTTP transport needs TLS roots; `ureq`+rustls and
  `ureq`+`native-tls` both pull `webpki-roots`/`webpki-root-certs`
  (CDLA-Permissive-2.0), which ADR-0022 and `deny.toml` reject.
- Options: add an ADR-0022 exception for CDLA, ship a bundled root store, or
  use the OS trust store.
- Chosen: `ureq` with `native-tls-no-default`, i.e. the OS trust store
  (SChannel/Security Framework/OpenSSL) with the bundled roots left out;
  `cargo deny` is clean and the graph has no `webpki-*`. The transport stays
  behind the off-by-default `http` feature and keeps the fake for tests.
  Also fixed the cache path so the version appears once and live versions
  cannot be swept by a malformed manifest.
- Revert: only with an ADR-0022 exception or a licence-safe root source; the
  hard stop was not waived.
- Links: [PR #67](https://github.com/bgeneto/seeky/pull/67),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md)

### D-0062 — WP-4.1 keeps config in core and the v1 pipeline byte-identical (2026-11-29)
- By: orchestrator, WP-4.1
- Question: where does `RankingConfig` live, and how do the new stage modules
  avoid changing the frozen v1 search behavior?
- Options: put the config in `seeky-search` and re-export from core (core
  cannot depend on search), or keep the data type in core; wire the stages into
  the engine now, or land the refactor with the v1 path byte-identical and wire
  later.
- Chosen: the data-only config and diagnostics in `seeky-core::ranking`, with
  canonical JSON and an in-crate SHA-256 so `seeky-core` stays `serde` +
  `thiserror` (no crypto dependency); the `seeky-search` stage modules preserve
  the v1 hits, scores, order, filters, and goldens, and the engine wiring lands
  with the later WPs. Property tests cover the architecture invariants.
- Revert: move the config back behind an engine projection only if a later spec
  decides core should no longer own ranking data.
- Links: [PR #65](https://github.com/bgeneto/seeky/pull/65),
  [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md)

### D-0061 — WP-6.1 uses `ed25519-dalek` and a dependency-free publisher (2026-11-29)
- By: orchestrator, WP-6.1
- Question: which Ed25519 implementation ships, and should `tools/seeky-publish`
  share the client's crates?
- Options: `ed25519-dalek` (BSD-3, audited, `verify_strict`, pulls a second
  `sha2` line), `ed25519-compact` (Apache-2.0/MIT, dependency-free), or a
  hand-rolled verifier (rejected); publisher reuses client types or stays
  independent.
- Chosen: `ed25519-dalek` 3.0 for `verify_strict` on untrusted bytes and its
  audit standing; `ed25519-compact` stays the documented fallback if D1
  pressure appears. The publisher has no internal crate dependency on purpose,
  so `deny.toml` needs no wrapper entry; it is `publish = false` and never
  ships. No key, bucket, or credential was created.
- Revert: swap the verifier behind the `Verifier` seam if `ed25519-compact`
  clears the same vectors.
- Links: [PR #63](https://github.com/bgeneto/seeky/pull/63),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md)

### D-0060 — The chunker budget fix lands; 384/48 becomes viable (2026-11-29)
- By: orchestrator, WP-3.4/WP-2.10
- Question: the structure chunker overshot its token budget (27.18 % over 512
  real tokens at 384/48); is the recipe family unusable?
- Options: abandon structure-aware chunking, keep it with an unbounded
  overshoot, or fix the fill/anchor rules and re-measure.
- Chosen: fix the fill (split oversized sentences at the last whitespace,
  charge the heading header, bound anchor reach), measured at 0.00 % over 512
  at 256/32 and 0.01-0.05 % at 384/48; chunk counts rise 1.5-1.7×. ADR-0033 now
  treats the fix as done and keeps 256/32 as the target recipe, with 384/48
  viable after re-measure; the default still waits for ADR acceptance.
- Revert: none needed; the fix removes a conformance defect and keeps the
  deployed default untouched.
- Links: [PR #64](https://github.com/bgeneto/seeky/pull/64),
  [ADR-0033](../../adr/0033-chunking-recipe-and-context-header.md)

### D-0059 — Dense vectors stay exact-f32; the access path is the defect (2026-11-29)
- By: orchestrator, WP-2.9
- Question: replace the exact f32 vector backend or a quantization after Stage A?
- Options: keep exact f32, adopt `int8`/`int8-rescore`, binary+rescore, or
  USearch; and at which dimension.
- Chosen: keep `exact-f32` for now. [ADR-0034](../../adr/0034-dense-vector-index-and-quantization.md)
  (Proposed) records that the as-built backend is 454-628 ms p95 at 5-6.6k
  passages versus 0.79-3.82 ms for the same dot products over one buffer, so
  the access path is being fixed first as a defect. `int8-rescore` is the only
  compression exact on every space (Q5 1.0000) and fits R4 at 384 dims
  (2.00 GB/1M); nothing clears both Q5 and R4 at 768 dims, so dimension is a
  budget decision. Stage B (100k/T1-emulated) and Stage C on the `test` split
  remain, and no default changes before the ADR is accepted.
- Revert: re-open the ADR with Stage B/C evidence; a measured winner supersedes
  this entry, it is not edited.
- Links: [report](../../benchmarks/results/2026-11-29-vector-bakeoff/report.md),
  [ADR-0034](../../adr/0034-dense-vector-index-and-quantization.md),
  [PR #62](https://github.com/bgeneto/seeky/pull/62)

### D-0058 — Chunking Stage A is a quality tie; the budget defect gates adoption (2026-11-29)
- By: orchestrator, WP-2.10
- Question: adopt a chunking recipe after the Stage A screen?
- Options: keep the deployed 1,200/200 character window, adopt a token window,
  or adopt structure-aware chunking; and at what target.
- Chosen: keep the deployed window now. Every paired difference is inside its
  95 % CI, so there is no quality reason to move. [ADR-0033](../../adr/0033-chunking-recipe-and-context-header.md)
  (Proposed) names structure-aware anchored chunking at 256/32 after the budget
  fix; 384/48 is rejected while 27.2 % of chunks exceed 512 real tokens. The
  overshoot is a SPEC-0008 §5.7 conformance defect (oversized sentences and
  unbounded anchor reach), owned by a WP-3.4 follow-up, and no recipe is
  promoted until it lands and is re-measured.
- Revert: re-open the ADR with the post-fix numbers; if the dense evidence in
  WP-2.6 Stage B disagrees, this entry is superseded, not edited.
- Links: [report](../../benchmarks/results/2026-11-29-chunking-bakeoff/report.md),
  [ADR-0033](../../adr/0033-chunking-recipe-and-context-header.md),
  [PR #59](https://github.com/bgeneto/seeky/pull/59)

### D-0057 — OCR schema is migration step 4, and `CapabilityReady` uses band 3 (2026-11-29)
- By: orchestrator, WP-3.8 amendments
- Question: SPEC-0009's A-2 says the OCR tables are SPEC-0006 "schema step 3";
  the merged WP-3.1 job-key migration already owns `user_version` 3. A-3 names
  no band for `JobTrigger::CapabilityReady`.
- Options: keep step 3 (collides with the shipped migration), or renumber the
  OCR tables to step 4; pick a new band, or reuse an existing one.
- Chosen: step 4 (`user_version` 4), so the OCR tables are their own additive
  migration and the `SchemaTooNew` test is a v3 binary against a v4 store; the
  `CapabilityReady` re-enqueue uses the existing band 3 (reconcile-class system
  re-derivation), revisable through `IndexJob.priority` only. SPEC-0009 v0.4
  records both; no requirement text changed.
- Revert: if the schema is renumbered before release, move the OCR tables into
  the step the budgets ADR names and update A-2 in one change.
- Links: [SPEC-0009 v0.4](../../specs/SPEC-0009-ocr-asset-pack.md),
  [SPEC-0006 v0.4](../../specs/SPEC-0006-storage-index-backends-and-generations.md),
  [SPEC-0007 v0.5](../../specs/SPEC-0007-indexing-pipeline.md),
  [PR #61](https://github.com/bgeneto/seeky/pull/61)

### D-0056 — Filename matching keeps the SQL default; trigram is the candidate (2026-11-29)
- By: orchestrator, WP-2.8; accepted by the delegated reviewer under ADR-0029
- Question: adopt a scored filename index after the Stage A gap?
- Options: keep `sql-filename`, adopt `trigram-filename`, adopt `fts5-filename`, or wait.
- Chosen: keep the default. The Stage A screen shows the SQL matcher loses
  ~5–6× nDCG@10 and ranks `filename_partial` at 17–29 where challengers rank
  1–2, but the three challengers tie at n=40; [ADR-0031](../../adr/0031-filename-index.md)
  is accepted and names `trigram-filename` the leading candidate with
  `fts5-filename` as the lower-disk fallback. Adoption is gated on Stage B, a
  paired test, `modified` in `FileChange` (SPEC-0006 amendment), the
  smoke-gate re-baseline (WP-1.8/maintainer), and external-component wiring.
  The 5–6× gap stays a known Instant-stage limitation until then.
- Revert: re-open the ADR if Stage B fails the gates, or reverse the acceptance
  if the evidence changes.
- Links: [ADR-0031](../../adr/0031-filename-index.md),
  [report](../../benchmarks/results/2026-11-29-filename-bakeoff/report.md),
  [PR #47](https://github.com/bgeneto/seeky/pull/47)

### D-0055 — Lexical default stays FTS5; Tantivy remains a challenger (2026-11-29)
- By: orchestrator, WP-2.7; accepted by the delegated reviewer under ADR-0029
- Question: switch the lexical engine or analyzer after the Stage A screen?
- Options: adopt Tantivy or a different analyzer, or keep the as-built FTS5
  `unicode61 remove_diacritics 2` default.
- Chosen: keep the default; no challenger beats it on the fixed dev screen, and
  [ADR-0030](../../adr/0030-lexical-engine-and-analyzer.md) is accepted with
  Tantivy behind the off-by-default `lexical-challenger` feature. Stage B, the
  paired path, and document-level depth stay with WP-2.7; per-language routing
  with WP-3.9; external wiring with the adopting WP. `fst`/`utf8-ranges` are
  used under the MIT arm (Unlicense is not on the allowlist).
- Revert: re-open the ADR if Stage B shows a significant win.
- Links: [ADR-0030](../../adr/0030-lexical-engine-and-analyzer.md),
  [report](../../benchmarks/results/2026-11-29-lexical-bakeoff/report.md),
  [PR #41](https://github.com/bgeneto/seeky/pull/41)

### D-0054 — Release builds unwind so extraction panics stay contained (2026-11-29)
- By: orchestrator, WP-3.5; accepted by the delegated reviewer under ADR-0029
- Question: SPEC-0001-R8 pinned `panic = "abort"` while SPEC-0008-R10 needs
  in-process panic isolation; the two Accepted requirements conflicted.
- Options: keep abort and make every parser total, change the release profile to
  unwind, or adopt the same-binary worker transport now.
- Chosen: [ADR-0032](../../adr/0032-release-builds-unwind-for-extraction-isolation.md)
  changes the release profile to `panic = "unwind"` (other values unchanged),
  SPEC-0001-R8 moves to v0.3 and §7 question 1 closes, and a non-test release
  binary proves `PanicContained`; the size/latency report is a WP-9.4 GA-gate
  deliverable, and the worker transport stays the fallback if the cost fails.
- Revert: restore `panic = "abort"` only with a worker transport in a
  superseding ADR.
- Links: [ADR-0032](../../adr/0032-release-builds-unwind-for-extraction-isolation.md),
  [SPEC-0001 v0.3](../../specs/SPEC-0001-workspace-and-crate-boundaries.md),
  [WP-3.5 report](../../benchmarks/results/2026-11-29-extraction-hardening/report.md)

### D-0053 — Extraction's memory gauge is an approximation backed by retired bytes (2026-11-29)
- By: orchestrator, WP-3.5
- Question: SPEC-0008-R10 needs a per-extraction memory cap, but the allocator
  offers no portable per-task accounting.
- Options: a custom global allocator with per-thread counters, or a resident-set
  growth check plus a retained-bytes floor before committing a result.
- Chosen: the gauge approximation (RSS growth sampled at block boundaries, with
  a retained-bytes floor), documented as approximate; a hard OS cap is the
  worker transport's job if it lands. The test uses a fake gauge, so the logic
  is deterministic.
- Revert: move to the worker transport with an OS job cap, or add the
  allocator counters, when a real per-task bound is required.
- Links: [report](../../benchmarks/results/2026-11-29-extraction-hardening/report.md),
  [PR #58](https://github.com/bgeneto/seeky/pull/58)

### D-0052 — Fuzz budget: 12 CPU-hours per format family per month (2026-11-29)
- By: orchestrator, WP-3.5
- Question: SPEC-0008-R12 needs a recorded CPU-hour budget for the fuzz jobs.
- Options: a single nightly soak, only PR smoke, or a split budget.
- Chosen: 12 CPU-hours per family per month, provisionally split as 0.5 h PR
  smoke, 3 h nightly, 3 h weekly, and 5.5 h pre-release soak, based on
  600-1,870 exec/s per family under ASan (1,000 exec/s conservative). The
  report owns the number; a change is a report revision, not a silent edit.
- Revert: re-derive the budget from the first monthly run's actuals.
- Links: [report](../../benchmarks/results/2026-11-29-extraction-hardening/report.md),
  [PR #58](https://github.com/bgeneto/seeky/pull/58)

### D-0051 — WP-3.5 guards extraction at the engine seam (2026-11-29)
- By: orchestrator, WP-3.5
- Question: where should the deadline/memory/panic guard live — in every
  extractor, or once around the extraction call?
- Options: per-extractor guards, or a single `GuardedExtraction` seam in the
  engine that wraps the extractor.
- Chosen: one engine seam, so every format and the future worker transport get
  the same guard and the extractors stay side-effect free. The fast lane
  extracts through it.
- Revert: move the guard into the worker transport when R11's transport is
  adopted.
- Links: [PR #58](https://github.com/bgeneto/seeky/pull/58),
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md)

### D-0050 — WP-3.6 adds `file_key` and `RenameFile` without a migration (2026-11-29)
- By: orchestrator, WP-3.6
- Question: identity renames need a stable file key and a title/ext update path;
  the store's `FileRecord` did not expose either to the engine.
- Options: add a schema migration, or use the existing `file_key` column and
  an additive `RenameFile` command.
- Chosen: the existing column plus `RenameFile`, so no migration and no command
  shape change; existing rows gain the key on their next fast commit. Rename
  pairing requires `(size, mtime, key)` after a Linux inode-reuse bug.
- Revert: fold `RenameFile` back into `CommitFile` if the watcher stops needing
  a title/ext-only update.
- Links: [PR #57](https://github.com/bgeneto/seeky/pull/57),
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)

### D-0049 — The OS change-journal screen rejects both accelerators for 1.0 (2026-11-29)
- By: orchestrator, WP-3.6
- Question: should startup reconcile replay USN (Windows) or FSEvents (macOS)
  instead of the stat walk?
- Options: adopt one behind a feature, or screen both and keep the walk.
- Chosen: keep the walk. USN's `readjournal` needs administrator rights and
  FSEvents is unavailable on this platform, so neither can replace a walk that
  already runs 161× inside I4 on `sdc-s`. `indexing.reconcile.journal` stays
  `off`; no ADR and no new dependency.
- Revert: re-screen on a platform where the journal is readable unprivileged,
  with the same I4 harness and methodology §5.
- Links: [report](../../benchmarks/results/2026-11-29-reconcile/report.md),
  [PR #57](https://github.com/bgeneto/seeky/pull/57)

### D-0048 — Reconcile starts asynchronously after `Engine::open` (2026-11-29)
- By: orchestrator, WP-3.6
- Question: should the first open block until the reconcile walk finishes, or
  return and run the walk on the indexing lanes?
- Options: block the open (predictable status, slow first launch), or start the
  walk asynchronously and report progress through the existing status/events.
- Chosen: asynchronous, so search answers immediately and the walk yields to
  search; the v1 façade still reports progress and cancellation as before.
- Revert: make the first open await the walk if a caller needs a fully
  reconciled snapshot at open.
- Links: [PR #57](https://github.com/bgeneto/seeky/pull/57),
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md)

### D-0047 — The reconcile walk keeps the whole-second skip (2026-11-29)
- By: orchestrator, WP-3.6
- Question: SPEC-0007 §5.6 describes the skip in `modified_ns`, while the PoC
  and the store's file rows use whole-second `modified`; using nanoseconds
  would re-enqueue files whose rows only carry seconds.
- Options: switch the skip to exact nanoseconds everywhere, or keep whole
  seconds for the walk while the watcher uses exact nanoseconds.
- Chosen: keep the whole-second walk skip, matching the as-built rows and the
  filename ordering; the watcher still sees exact nanoseconds. Recorded as a
  bounded deviation from the §5.6 wording; no behavior change for search.
- Revert: store `modified_ns` in the file row and move both paths to it in one
  migration.
- Links: [PR #57](https://github.com/bgeneto/seeky/pull/57),
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md)

### D-0046 — WP-3.4 ships no new crate and vendors the Unicode tables as data (2026-11-29)
- By: orchestrator, WP-3.4
- Question: SPEC-0008 needs NFC, a per-block language identifier, and XML/RTF/
  MIME handling; the permissive-license lane did not authorize new crates or
  edits to `candidates.md`/`deny.toml`.
- Options: add `unicode-normalization` and parser crates (each needing the
  ADR-0022 screen and root `Cargo.toml`), or implement the small subset in
  `seeky-extract` from generated Unicode data.
- Chosen: the in-crate implementation, with `unicode/tables.rs` generated from
  UCD 17.0.0 under the Unicode License v3 (already `Unicode-3.0` in
  `deny.toml`), attributed in `NOTICE.md`; hand-written XML/RTF/MIME subsets
  behind the same typed errors. No new dependency, no root manifest change.
- Revert: swap in `unicode-normalization` and the chosen parser crates after
  an ADR-0022 screen and a `candidates.md` row at a later WP.
- Links: [PR #55](https://github.com/bgeneto/seeky/pull/55),
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md), [NOTICE](../../NOTICE.md)

### D-0045 — The R40 ingress table stands in until SPEC-0008 Appendix A is wired (2026-11-29)
- By: orchestrator, WP-3.1
- Question: SPEC-0007-R40 needs a class/extension gate before the extraction
  crate is wired into the engine; SPEC-0008 Appendix A now owns the list.
- Options: block WP-3.1 on the engine wiring, or use an explicit ingress table
  behind `index.code_indexing` (off by default) and replace it when the
  extractor registry lands in the engine.
- Chosen: the explicit table, with source code not indexed by default; the v1
  summary carries typed reasons rather than paths. The table is the single
  place to swap for Appendix A in the wiring commit.
- Revert: delete the table and read Appendix A from `seeky-extract`'s registry
  when the engine wiring lands.
- Links: [PR #56](https://github.com/bgeneto/seeky/pull/56),
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md)

### D-0044 — WP-3.1 adds three read-snapshot accessors (2026-11-29)
- By: orchestrator, WP-3.1
- Question: the scheduler and status need `coverage`, `job_ids_for_path`, and
  `passages_for_file`; the frozen read surface had no equivalent.
- Options: add them to `ReadSnapshot`, or reach into the store from the engine
  (forbidden by ADR-0015).
- Chosen: three additive `ReadSnapshot` reads, keeping one reader path and the
  engine free of SQL. No command shape changed.
- Revert: fold them back into an existing read if the scheduler stops needing
  the path-scoped and per-file views.
- Links: [PR #56](https://github.com/bgeneto/seeky/pull/56),
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)

### D-0043 — WP-3.1 adds a non-terminal `DeferJob` write for backoff (2026-11-29)
- By: orchestrator, WP-3.1
- Question: R10's persisted backoff needs to reschedule a job without making it
  terminal, but the write set had only terminal outcomes.
- Options: reuse a terminal command and re-enqueue (loses attempts), or add a
  non-terminal write.
- Chosen: `WriteCommand::DeferJob`, which persists the attempt count and
  `not_before`, so a crash keeps the backoff. It is one command, not a second
  writer path.
- Revert: remove `DeferJob` when R10's backoff moves into the job row update.
- Links: [PR #56](https://github.com/bgeneto/seeky/pull/56),
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md)

### D-0042 - The OCR language rule and the amendment gate before WP-3.8 (2026-11-29)
- By: orchestrator, WP-2.11 / WP-3.8; recorded at the delegated acceptance of SPEC-0009
- Options: (A) add a second language-identification pass over OCR text in 1.0;
  (B) keep the language recorded at extraction and defer a re-identification
  pass; and start WP-3.8 either right after SPEC-0009's acceptance or only once
  the five cross-spec amendments land.
- Chosen: (B). SPEC-0008 v0.3 identifies the language at extraction and no
  requirement needs a second pass, so an OCR'd document keeps the recorded
  language (`Unknown` when extraction could not identify it) and there is no
  second identifier in 1.0 (SPEC-0009 R15). SPEC-0008 v0.4 records that decision
  and defers a re-identification pass to a later revision. The five amendments
  (SPEC-0005 v1.1, SPEC-0006 v0.4, SPEC-0007 v0.5, SPEC-0013 v0.4,
  SPEC-0008 v0.4) gate WP-3.8's first commit, not this acceptance.
- Revert: a later SPEC-0008 revision adds the second pass and its requirement,
  and a new entry names this one. No index migration is needed: language is
  metadata and no passage or vector is keyed on it.
- Links: [PR #48](https://github.com/bgeneto/seeky/pull/48),
  [SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md) R15, R-f, §7.1 A-5;
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) v0.4

### D-0041 — OCR provenance, job reporting, and the OS component live in SPEC-0006/0007/0013 (2026-11-29)
- By: orchestrator, WP-3.8; recorded at the delegated acceptance of SPEC-0009
- Options: for provenance, a `files` column, one JSON blob, or two new tables;
  for reporting, a new `OcrEvent` enum or a field on the existing indexing
  event; for the non-redistributed OS component, an asset variant in the
  provisioning manifest or a resolver/config capability identity.
- Chosen: two new tables, `ocr_files` and `ocr_pages`, in SPEC-0006 v0.4 schema
  step 3 (`user_version` 3, forward-only migration adding tables only,
  `SchemaTooNew` on a v2 binary, existing rows untouched, no `files` column, no
  generation/channel/vector); an optional
  `ocr: Option<OcrJobSummary>` on SPEC-0007 v0.5's existing
  `IndexerEvent::JobFinished { lane, outcome, ocr }` (with `JobOutcome`
  unchanged), plus `JobTrigger::CapabilityReady` for the capability re-enqueue
  through the existing `NewJob` path and the existing `IndexJob.priority` as the
  only sub-priority mechanism; and a resolver/config
  `OcrCapabilityIdentity::OsComponent { api, revision }` in SPEC-0013 v0.4, with
  no manifest entry, no `files[]`, no licence/notice record, and R25 applying to
  redistributed assets only. Each owning spec carries its own changelog row.
- Revert: drop the two tables (content only; no reindex), revert the event field
  and trigger, and remove the capability identity. None of it changes an
  Accepted ADR.
- Links: [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)
  v0.4, [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md) v0.5,
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) v0.4,
  [SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md) R1, R19, R21, R28, §7.1
  A-2/A-3/A-4

### D-0040 — The `OcrEngine` v1.1 extension: identity, optional descriptor, required detail (2026-11-29)
- By: orchestrator, WP-2.11 / WP-3.8; recorded at the delegated acceptance of SPEC-0009
- Options: keep SPEC-0005 v1.0's `descriptor() -> &ActiveModelDescriptor` and
  have the OS adapter fabricate a model descriptor; or extend the trait with a
  required `identity()` and narrow `descriptor()` to `Option`.
- Chosen: the additive extension with the narrowing, because the OS OCR API has
  no model id, revision, variant, precision, tokenizer, space/parity group, or
  variant digest, and fabricating them would violate P8's manifest-driven rule
  and misstate the provenance. `identity() -> &OcrCapabilityIdentity` is
  required and supplies the provenance engine id/revision (`Asset` or
  `OsComponent`); `descriptor() -> Option<&ActiveModelDescriptor>` defaults to
  `None`; `tier()` defaults to `CpuDefault`; `supported_languages()` defaults to
  `&[]` ("not declared"); `unload()` defaults to a no-op; and
  `recognize_page_detailed() -> OcrPageText` is required, with no prompt,
  temperature, or sampling parameter. `recognize_page()` becomes a provided
  method delegating to it. New core types: `OcrLine`, `OcrPageText`, `OcrTier`,
  `OcrCapabilityIdentity`. The change is source-breaking for future
  implementers (no `OcrEngine` implementation exists today); SPEC-0005 v1.1
  carries the changelog row.
- Revert: a SPEC-0005 v1.2 that restores a required `descriptor()` only if a
  manifest-backed OS adapter ever exists; no index changes either way.
- Links: [SPEC-0005](../../specs/SPEC-0005-model-manifest-and-ort-adapter.md) v1.1,
  [SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md) R7, R8, R19, §7.1 A-1

### D-0039 — Delegated acceptance of SPEC-0009 v0.3 (2026-11-29)
- By: `llm:deepseek-flash@2026-11-29` (acceptance reviewer, ADR-0029); records written by the Lane P14 author
- Options: accept the approved v0.3 draft, send it back for another revision, or
  leave it Draft.
- Chosen: accept it, because the reviewer approved it at head `1cabd5f` in a
  separate session that did not write or edit the document (ADR-0029 decision 1),
  after three review rounds (B1-B9, B10-B14, B15) that checked 29/29 requirements
  against §6.1, the ADR-0021 transcriber split, the OS capability identity, the
  event/schema ownership moves, and the pending GPU measurement. The status line
  is exactly `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)`; the
  header and the [specs index](../../specs/README.md#index) row are set in this
  commit, the version stays 0.3, and no requirement text changed. No default OCR
  model, default-on state, or GPU pack is selected: WP-3.8's bake-off and ADR own
  them, and the §7.1 amendments gate its first commit.
- Revert: restore `Draft` in the
  [SPEC-0009 header](../../specs/SPEC-0009-ocr-asset-pack.md) and the specs index,
  and add a superseding entry that names this one; no code exists yet, so
  nothing else changes.
- Links: [PR #48](https://github.com/bgeneto/seeky/pull/48), the approval comment
  [issuecomment-7252288693](https://github.com/bgeneto/seeky/pull/48#issuecomment-7252288693),
  [SPEC-0009](../../specs/SPEC-0009-ocr-asset-pack.md),
  [ADR-0029](../../adr/0029-autonomous-agent-operation.md)

### D-0038 — The static `release.json` "update manifest" and the WebView2 Evergreen prerequisite (2026-11-29)
- By: `llm:deepseek-flash` (Lane P16 spec author), WP-9.1; recorded at the delegated acceptance
- Options: publish a Tauri updater manifest; publish a static release record that
  the app never fetches; publish no manifest. For Windows, bundle a fixed
  WebView2 runtime, let the installer fetch a bootstrapper, or declare Evergreen
  as an OS prerequisite.
- Chosen: a static `release.json` plus `SHA256SUMS`, notes, and notices that the
  application never consumes, because architecture §10 allows no self-update
  without a signed-updater ADR and ADR-0008 forbids a service; an in-app updater
  would need a superseding ADR and an extension of the §5.2 trust boundary
  (R20, Q8). WebView2 Evergreen is an OS prerequisite: a fixed runtime (~150 MB)
  cannot fit D1 and a bootstrapper would download during install, which R3
  forbids; the installer fails with one actionable sentence when it is absent,
  and the clean-VM check decides the absent case (Q1). Installation itself is
  network-free and the first launch performs only SPEC-0013 provisioning.
- Revert: add the signed-updater ADR and extend the trust boundary before any
  app fetch, or bundle WebView2 under a D1 budget ADR; R3, R6, R20, Q1, and §5.2
  change together.
- Links: [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md) R3, R6,
  R20, §2, §5.2, §7 Q1/Q8;
  [architecture/distribution-and-provisioning.md](../../architecture/distribution-and-provisioning.md)
  §10; [ADR-0008](../../adr/0008-no-sidecar-no-http-api.md);
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) R15;
  [PR #51](https://github.com/bgeneto/seeky/pull/51)

### D-0037 — D2 belongs to the release checklist, D1 uses decimal bytes, and the record set is digest-linked (2026-11-29)
- By: `llm:deepseek-flash` (Lane P16 spec author), WP-9.1, WP-9.2; recorded at the delegated acceptance
- Options: leave D2 inside the manifest-compatibility item; add `budget.D2` read
  from the provisioning report; define "25 MB" as 25,000,000 bytes (decimal) or
  26,214,400 bytes (binary); commit the release files with or without digests.
- Chosen: `budget.D2` reads SPEC-0013's provisioning report (SPEC-0013-R6/R28),
  which stays the measurement's owner and is never recomputed here, because the
  D2 miss must fail the release through the requirement that reports it and the
  `manifest` item must stay compatibility-only (B4). D1 is
  `release.installer_budget_bytes = 25,000,000` (decimal, the stricter reading),
  and Q6 asks the budgets ADR to state the convention once for that key, D2, O3,
  and V3; no locked budget is changed. The committed release set links
  `checklist.json`, `trusted-keys.json`, `notices.md`, and both `notes` locales
  by SHA-256 from the record, so `release.json` is the audit surface and a
  missing locale, file, or digest fails the checklist (R7, R31, §4.2).
- Revert: move D2 back into the `manifest` item, restore a binary MB reading for
  D1, and drop the digest links (R23, R31, §4.2, §4.4 and their tests change
  together); the D2 miss would then be reported by an item that cannot block.
- Links: [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md) R5, R7,
  R23, R31, §4.2, §4.4, §6.2, §7 Q6/Q7;
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) §6.2, R6, R28;
  [methodology](../../benchmarks/methodology.md) §5.3; [PR #51](https://github.com/bgeneto/seeky/pull/51)

### D-0036 — Per-build provenance in `builds[]` and `config_hash` as the evaluation-snapshot digest (2026-11-29)
- By: `llm:deepseek-flash` (Lane P16 spec author), WP-9.1; recorded at the delegated acceptance
- Options: one `build` block for the whole release; per-artifact provenance; or a
  `builds[]` array of per-(OS, architecture) builds that artifacts reference.
- Chosen: `builds[]`, because one Windows `tauri build` command, one runner
  image, and one `reference_run` cannot describe five targets on three runners
  producing seven artifacts. Each entry names its target triple, toolchain,
  lockfile digests, builder workflow/run/image, command, `config_hash`, and its
  own reproducibility result; every artifact names exactly one build and every
  build produces at least one artifact. `config_hash` is the SHA-256 of the
  canonical evaluation configuration snapshot the harness records (SPEC-0003
  §4.9 and R16; SPEC-0002 §9.4), is identical across every build entry, and is
  never a lockfile or installer digest; the checklist compares each report's
  recorded hash with the entry whose platform the report names (R23).
- Revert: collapse provenance back into one block and drop the per-build
  reproducibility field; R7, R10, R11, §4.2, and the related tests change
  together, and R23 loses its per-build comparison.
- Links: [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md) §4.2,
  R7, R10, R11, R23; [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md) §4.9,
  R16; [PR #51](https://github.com/bgeneto/seeky/pull/51)

### D-0035 — The release-trust helper in `seeky-provision` and the build-emitted `trusted-keys.json` (2026-11-29)
- By: `llm:deepseek-flash` (Lane P16 spec author), WP-9.1; recorded at the delegated acceptance
- Options: have the stdlib-Python release tool implement Ed25519 (a second
  crypto implementation); add a verification subcommand to `seeky-bench` or a
  shipped-crate binary (a second CLI contract); or add a dev-only
  `seeky-provision` example plus two additive `pub` items that emit the
  compile-time keys and run the SPEC-0013 verifier, with the Python tool
  shelling out.
- Chosen: the example plus two additive items, because the Python tool cannot
  read a Rust constant or call a Rust verifier without a named interface, and one
  verifier and one key source are safer than a second Ed25519. The example
  (`crates/seeky-provision/examples/release_trust.rs`, `keys` and `verify` modes)
  is compiled by `cargo test`, installed by no bundler, and is internal tooling in
  the ADR-0008 sense. The build job writes `releases/<version>/trusted-keys.json`
  from the compile-time set (SPEC-0013-R3); the record copies it (SPEC-0015-R17);
  the checklist compares both and runs `verify` (R29); the Python tool contains
  no signature code (`python_release_tool_contains_no_signature_implementation`).
  The items add no dependency and change no existing shape or client behavior;
  Q11 records that the implementation PR needs the orchestrator's path assignment
  for the crate SPEC-0013 owns.
- Revert: withdraw the example and items, and either accept a tested second
  verifier in the Python tool (renaming R29's rule and removing
  `trusted-keys.json` from the record) or move the helper to a different
  non-shipping tool; R17, R29, §4.9, §4.7, and R31 change together.
- Links: [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md) §4.9,
  R17, R29, §7 Q11; [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md)
  §4.1, R2, R3; [PR #51](https://github.com/bgeneto/seeky/pull/51)

### D-0034 — Delegated acceptance of SPEC-0015 v0.4 (2026-11-29)
- By: `llm:deepseek-flash@2026-11-29` (acceptance reviewer, ADR-0029); records written by the Lane P16 author
- Options: accept the approved v0.4 draft, send it back for another revision, or
  leave it Draft.
- Chosen: accept it, because the reviewer approved it at head `2085339` in a
  separate session that did not write or edit the document (ADR-0029 decision 1),
  after three review rounds (B1-B8) that checked 34/34 requirements against §6.1,
  the installer/asset trust separation, the release-trust helper interface, the
  `builds[]` record shape, the checklist's D2 item, and the digest-linked release
  set. The status line is exactly
  `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)`; the header and
  the [specs index](../../specs/README.md#index) row are set in this commit, the
  version stays 0.4, and no requirement text changed. WP-9.1 and WP-9.2 may start
  once their plan dependencies are done; the key, certificate, CI-secret, and
  first-publish actions stay `[human]` (SPEC-0015 §6.4).
- Revert: restore `Draft` in the [SPEC-0015 header](../../specs/SPEC-0015-release-packaging-and-signing.md)
  and the specs index, and add a superseding entry that names this one; no code
  exists yet, so nothing else changes.
- Links: [PR #51](https://github.com/bgeneto/seeky/pull/51),
  [SPEC-0015 approval](https://github.com/bgeneto/seeky/pull/51#issuecomment-7252223530),
  [SPEC-0015](../../specs/SPEC-0015-release-packaging-and-signing.md) §8

### D-0033 — SPEC-0006 read-side fields and the SPEC-0011 `snippets.*` shape bump are follow-up revisions (2026-11-29)
- By: `llm:deepseek-flash` (Lane P15 spec author), WP-4.5, WP-4.10; recorded at the delegated acceptance
- Options: amend SPEC-0006 and SPEC-0011 silently in the acceptance commits, or record
  the additions as named follow-up revisions with their own reviewers.
- Chosen: record them as follow-ups, because each changes a document another
  lane owns: SPEC-0006 (next version) must expose `content_hash`, `simhash`,
  `text_hash`, `start_offset`, `end_offset`, `locator`, and an optional passage
  vector in `FileView`/`PassageView` before WP-4.5 can read them (today's views
  expose none, verified against `crates/seeky-store/src/db.rs`), and SPEC-0011
  v0.2's remaining `snippets.*` fields are a `RankingConfig` shape change that
  bumps `version` to 2 at WP-4.10 (not a value-only change). Until SPEC-0006
  lands, SPEC-0010 R30/R31 make the absence a counted no-op.
- Revert: fold the fields into the owning documents now and withdraw the
  follow-up notes from SPEC-0010 §7 Q2 and SPEC-0011 §4.2/§7 Q3.
- Links: [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md) §4.2, §7 Q2, R30/R31;
  [SPEC-0011](../../specs/SPEC-0011-snippet-engine.md) §4.2, §7 Q3;
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md);
  [PR #49](https://github.com/bgeneto/seeky/pull/49)

### D-0032 — S6 takes precedence over the 10-pair floor; dense calibration runs in the retriever; length correction ships off (2026-11-29)
- By: `llm:deepseek-flash` (Lane P15 spec author), WP-4.6, WP-4.8; recorded at the delegated acceptance
- Options: keep the 10-pair rerank floor by overrunning S6 on a slow query, or skip
  reranking for that query; calibrate dense scores after the ranking (a no-op under
  rank-only RRF) or before it; enable the length corrections by default or off
  until the WP-4.6 ablation.
- Chosen: S6 wins (ADR-0027 is a budget; the floor bounds the configured depth, so
  the pipeline records `RerankOutcome::Skipped { reason: SkipReason::Budget }` and
  keeps the Refined ordering); the dense bucket factor is applied inside the dense
  retriever before ranking and depth truncation, so it can change the dense rank
  order without breaking rank-only fusion (R35); length corrections ship off
  (`document.weights.length = 0`, `dense_min_tokens` unset, bucket factors 1.0)
  until the WP-4.6 report (R38); MMR `min_rel_ratio`, aggregation weights, depth,
  and the `length_prior` curve stay provisional and report-owned.
- Revert: restore the previous §4.2/§5.5 text; the WP-4.8 report must then confirm
  the precedence before any implementation relies on it, and enabling a length
  correction needs its report and a Q2 check.
- Links: [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md) R35, R38, R44, §5.5,
  §7 Q13; [ADR-0027](../../adr/0027-progressive-reranking-budget.md);
  [PR #49](https://github.com/bgeneto/seeky/pull/49)

### D-0031 — Exact-slice snippets use character spans with one char-to-byte conversion; the §6.2 metrics are the adoption gate (2026-11-29)
- By: `llm:deepseek-flash` (Lane P15 spec author), WP-4.10; recorded at the delegated acceptance
- Options: store and pass byte spans (changing SPEC-0008 and the as-built
  `SearchHit.start/end`), or keep the index's character spans and convert once at
  the snippet boundary; adopt an undefined "snippet evidence-hit rate"/"span F1"
  or define both precisely.
- Chosen: keep character spans (`PassageSpan.start_char/end_char`, SPEC-0008
  `TextSpan`) and convert once with `char_indices`, returning byte offsets into
  the canonical text (R33); define evidence-hit rate and byte-level span F1 with
  units, miss handling, micro/macro, 95 % CIs, and a paired test (§6.2), which
  become the WP-4.10 adoption gate (R28) and are proposed to SPEC-0003 §4.4.
- Revert: move the conversion into the extractor/store and change every offset
  consumer; withdrawing the metrics would leave the scorer bake-off unmeasurable.
- Links: [SPEC-0011](../../specs/SPEC-0011-snippet-engine.md) R33, §6.2, §7 Q1;
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md);
  [PR #50](https://github.com/bgeneto/seeky/pull/50)

### D-0030 — RankingConfig lives in seeky-core; the v1 config snapshot stays frozen; search_ranked is the ablation path (2026-11-29)
- By: `llm:deepseek-flash` (Lane P15 spec author), WP-4.1; recorded at the delegated acceptance
- Options: keep `RankingConfig` in `seeky-search` and project it from
  `seeky-engine`, or move the data-only type to `seeky-core`; extend the frozen v1
  `EngineConfigSnapshot` now, or record the ranking hash separately and defer the
  snapshot keys to SPEC-0002 v2; expose ablation signals through an engine-only
  method or leave `seeky-bench` without a data path.
- Chosen: `RankingConfig` and its sub-types live in `seeky-core` as data (no
  `seeky-search` dependency and no reverse re-export); the v1
  `EngineConfigSnapshot` stays byte-identical, and `ranking_config_version` /
  `ranking_config_hash` are a **separate** run-record field alongside the harness
  `config_hash` until SPEC-0002 v2 adds the keys and bumps `schema_version` (so
  no existing baseline is invalidated without the bump); `Engine::search_ranked`
  → `RankedOutcome { SearchOutcome, RankingDiagnostics }` is the evaluation-only
  ablation path under an additive SPEC-0002 v1.2 row, never a shell command; the
  v2 snapshot and finer telemetry keys are deferred.
- Revert: move the types back to `seeky-search`, fold the ranking hash into the v1
  snapshot, and withdraw R58 and the v1.2 request; `seeky-bench` loses the
  ablation data path.
- Links: [SPEC-0010](../../specs/SPEC-0010-ranking-pipeline.md) §4.2, §4.5, R1, R4,
  R58, §7 Q3; [PR #49](https://github.com/bgeneto/seeky/pull/49)

### D-0029 — Delegated acceptance of SPEC-0010 v0.2 and SPEC-0011 v0.2 (2026-11-29)
- By: `llm:deepseek-flash@2026-11-29` (acceptance reviewer, ADR-0029); records written by the Lane P15 author
- Options: accept both approved drafts, send either back for another revision, or
  leave them Draft.
- Chosen: accept both, because the reviewer approved them at the reviewed heads
  after the v0.2 revision, in a separate session that did not write or edit
  either document (ADR-0029): SPEC-0010 v0.2 at `1ea0fb1` (58/58 requirement IDs
  mapped in §6.1) and SPEC-0011 v0.2 at `9bb9ae1` (33/33). The status line is
  exactly `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)`;
  SPEC-0010's header and index row are set in this commit, and SPEC-0011's are
  set on its rebased branch (`spec/0010-0011-phase4`) in the same acceptance
  cycle once #49 merges, so the tree never claims a status it does not contain.
  The version stays 0.2 and no requirement text changed.
- Revert: restore `Draft` in both headers and the specs index, and add a
  superseding entry that names this one.
- Links: [PR #49](https://github.com/bgeneto/seeky/pull/49),
  [SPEC-0010 approval](https://github.com/bgeneto/seeky/pull/49#issuecomment-7252033146),
  [PR #50](https://github.com/bgeneto/seeky/pull/50),
  [SPEC-0011 approval](https://github.com/bgeneto/seeky/pull/50#issuecomment-7252034582)

### D-0028 - SPEC-0012 lane decisions: supplier, latent GPU path, licence gate, follow-ups (2026-11-29)
- By: `llm:deepseek-flash` (spec author, Lane P13), WP-5.1; accepted under the ADR-0029 delegation
- Options: model Windows ML as a new manifest `ProviderKind` value, or as an EP
  supplier over an existing kind; ship a GPU provider for `full_speed`, or leave
  the path latent; admit vendor EP binaries on vendor documentation, or gate
  each on ADR-0022; keep the manifest-tightening rule in SPEC-0012 only, or move
  it into SPEC-0005.
- Chosen: supplier — `EpSupplier::WindowsMl` over an existing `ProviderKind`, so
  `ProviderKind`, `InferEvent`, and `model.json` v1 stay unchanged; latent GPU —
  ADR-0025's full-speed discrete GPU is honoured in R9/§5.3 but has no eligible
  provider in 1.0 (ADR-0016 §3 ships no GPU runtime; WP-5.7 freezes CUDA); gate —
  R30 requires each vendor EP binary and its required runtime pieces to be
  licence-screened and recorded before publish or load, a `review_required` EP
  is refused even with the model licence flag, and unclear terms stop the work
  package for the maintainer queue; follow-ups — the K3 re-test and the
  EP-library budget ceiling are proposed for plan §16, and R16's
  `StaticBuckets ≥ tokenizer.max_tokens` inspection rule is proposed as a
  SPEC-0005 v1.1 row (Q11) before WP-5.2 ships it.
- Revert: supersede with an ADR if WP-5.6 needs a distinct manifest provider
  value, if an opt-in GPU pack lands, or if an EP's terms become clear enough to
  admit; withdraw the SPEC-0005 v1.1 proposal and relax R16 in the same change.
- Links: [PR #45](https://github.com/bgeneto/seeky/pull/45),
  [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md) §3.4, §3.6,
  §5.12, §7 Q1/Q2/Q9/Q11

### D-0027 — One write path for assets; keys and the bucket stay maintainer-only (2026-11-29)
- By: `llm:deepseek-flash` (spec author, Lane P13), WP-6.1; accepted under the ADR-0029 delegation
- Options: let `seeky-provision` upload as well as download; put the publisher in
  a shipped crate; put it in a non-shipping workspace member; leave the location
  unspecified; and either include the notices screen here or leave it to the
  desktop spec.
- Chosen: `tools/seeky-publish` is the only write path — a workspace member with
  `publish = false`, never a dependency of the app, tested against a fake store;
  `seeky-provision` stays read-only with no write-capable storage client;
  generating the signing key pair, holding or rotating it, provisioning the
  bucket, writing CI secrets, signing the installer, and the first real publish
  are maintainer actions (ADR-0029 decision 5, AGENTS §4), and only the
  maintainer-triggered CI publish job — from maintainer-provisioned secrets —
  reaches the real bucket; notices are **data** here (R26) and the view is
  SPEC-0014 / WP-7.6, so the plan's WP-6.5 row should read "notices data".
- Revert: move the publisher or grant upload rights only through a new ADR, and
  never by widening a client credential.
- Links: [PR #46](https://github.com/bgeneto/seeky/pull/46),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) §2, §6.3,
  §7 Q9; R5, R26, R32

### D-0026 — D2 is missed; the budget decision is escalated, not waived (2026-11-29)
- By: `llm:deepseek-flash` (spec author, Lane P13), WP-6.1; accepted under the ADR-0029 delegation
- Options: hide the miss behind the K1 proxy figures; report the worst case
  (470 MB embedder + 1.22 GB reranker, 6.8× D2); report the smallest
  parity-passing pair; change a locked budget inside a spec.
- Chosen: report both and escalate. The WP-0.6 report's smallest
  **parity-passing** pair — `bekko-a8m` published-default (130,099,079 B) +
  `hs-rerank-1` published-default (160,582,339 B) + the ORT CPU runtime
  (14,877,304 B) ≈ **305.6 MB, about 1.22× the 250 MB D2 ceiling** — is stated in
  SPEC-0013 §6.2 with the caveat that those are supplementary, not
  kill-criterion, rows. Phase 6's exit evidence ("D1/D2 met") is therefore
  contingent on a smaller selected model (WP-2.6 / WP-4.8) or a budgets ADR. No
  locked budget is changed by a spec, and the miss is not hidden.
- Revert: none needed; when a selected set fits D2 or the budgets ADR lands,
  record the number and the report that proves it.
- Links: [PR #46](https://github.com/bgeneto/seeky/pull/46),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) §6.2, §7 Q4,
  R6, R28; `docs/benchmarks/results/2026-11-27-ort-gate/summary.md`

### D-0025 — Ed25519 detached signatures with compile-time public keys; custody in SPEC-0015 (2026-11-29)
- By: `llm:deepseek-flash` (spec author, Lane P13), WP-6.1; accepted under the ADR-0029 delegation
- Options: sign the manifest with an embedded symmetric secret; fetch keys at
  runtime; embed a set of public keys and rotate only through app updates; defer
  the signature decision to the unwritten release spec.
- Chosen: Ed25519 (RFC 8032) over the exact bytes of `manifest.json`, with the
  signature in `manifest.json.sig` as 128 lowercase hex characters; the client
  carries a compile-time set of public keys (ID → 32 bytes), names the key with
  `signing_key_id`, and refuses an unknown key as `SignatureRejected`. Rotation
  happens only through an app update that adds a key ID; there is no runtime key
  fetch. Key generation, custody, the rotation ceremony, and the installer
  certificate belong to SPEC-0015 (unwritten); if it chooses another container
  (for example JWS), SPEC-0013 §4.1 and R2 change together before WP-6.1 starts.
- Revert: supersede with the release spec's container, keeping the
  verify-before-use ordering and the rejection of unknown keys.
- Links: [PR #46](https://github.com/bgeneto/seeky/pull/46),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) §4.1, §7 Q2;
  R2, R3

### D-0024 — Hash-pinned `model_json`, and capability data without a v1 API change (2026-11-29)
- By: `llm:deepseek-flash` (spec author, Lane P13), WP-6.1; accepted under the ADR-0029 delegation
- Options: embed the full model manifest in the asset manifest, or ship a
  hash-pinned `model.json` file; expose capabilities through the v1 engine
  status/search payloads, through a provisioner-owned sink, or through an
  undeclared SPEC-0002 amendment.
- Chosen: hash-pinned `model_json` — the asset manifest names the file with the
  `model_json` role and pins its SHA-256, so SPEC-0005's schema stays the only
  model schema and there is no second copy of the truth (architecture §5 allows
  either). Capability state is exposed through
  `ProvisionEvent::CapabilityChanged`, `ProvisionCapabilities`, and a
  provisioner-owned `ProvisionEventSink` implemented by the shell; the v1 and
  v1.1 status and search payloads do not change, result-carried flags are
  deferred to SPEC-0012-R31 / SPEC-0002 v2, and adding
  `provisioning_progress`/`capabilities_changed` to SPEC-0002's `EngineEvents`
  is recorded as a **proposed additive SPEC-0002 v1.x row**, not assumed.
- Revert: embed the model manifest or move the capability surface into SPEC-0002
  only through that spec's own change with a version bump.
- Links: [PR #46](https://github.com/bgeneto/seeky/pull/46),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) §4.1, §4.3,
  §4.5, §7 Q1/Q11; R18, R20, R31

### D-0023 — Delegated acceptance of SPEC-0012 v0.4 and SPEC-0013 v0.3 (2026-11-29)
- By: orchestrator, Phase 5/6 spec lane (ADR-0029 decision 1 delegated acceptance)
- Options: accept both drafts as reviewed; send them back for another
  correction pass; escalate to the maintainer.
- Chosen: accept both. SPEC-0012 v0.4 (head `5c511f9`) and SPEC-0013 v0.3 (head
  `9b389f8`) were reviewed in independent sessions that did not write or edit
  either document; every blocking finding was closed in the document text over
  three (SPEC-0012) and two (SPEC-0013) passes, and the last review of
  SPEC-0012 left one one-line contradiction which is closed in v0.4. Both
  headers now read
  `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)` with their
  versions unchanged; requirement text was not edited in this acceptance commit.
  The specs remain deliverables for Phase 5 and Phase 6; no requirement is
  implemented by this entry.
- Revert: set both headers back to `Draft`, remove the two index rows, and add a
  new entry naming this one; implementation must stop until a reviewer accepts
  again.
- Links: [PR #45](https://github.com/bgeneto/seeky/pull/45) and its
  [third review](https://github.com/bgeneto/seeky/pull/45#issuecomment-7251653393);
  [PR #46](https://github.com/bgeneto/seeky/pull/46) and its
  [second review](https://github.com/bgeneto/seeky/pull/46#issuecomment-7251489509);
  [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md) §8,
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md) §8

### D-0022 — Ceilings are not screened at Stage A on this reference runtime (2026-11-28)
- By: WP-2.6 worker, WP-2.6
- Options: screen `bge-m3` and `qwen3-embedding-0.6b` anyway, screen them on the
  English slice only, or keep them as registry ceilings and skip Stage A.
- Chosen: skip. Methodology §8.2 sizes the screening set to "≤ 1 h per
  candidate"; measured at ~1 s/doc (`bge-m3`, 568M fp32) and ~2 s/doc
  (`qwen3-embedding-0.6b`, 0.6B decoder) on this CPU, the Portuguese slice
  needs ~1.8 h and ~3.6 h respectively, before the English slice. Neither can
  ship under P1 in any case, and the 278M–311M challengers already bound the
  practical range. They stay `ceiling` rows for an offline Stage B bound.
- Revert: run `screen` with a ceiling-only candidate document, or a GPU-free
  T1 with more cores, and add the rows to the matrix.
- Links: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/summary.md` §1.3

### D-0021 — Stage A truncation and the arctic reference-runtime deviation (2026-11-28)
- By: WP-2.6 worker, WP-2.6
- Options: run every candidate at its native context (up to 32k tokens), as
  one truncated 512-token input, or chunk long documents into 512-token
  passages. For `snowflake-arctic-embed-m-v2.0`: its in-repo
  `trust_remote_code` module, or transformers' native `gte` implementation.
- Chosen: one 512-token input for every candidate, and the native `gte` path.
  Stage A asks whether a model is worth porting, not what a deployed variant
  costs: identical input keeps the comparison fair, 512 tokens is the passage
  scale the product indexes, and native context would blow past the
  methodology §8.2 one-hour-per-candidate timebox on a CPU reference runtime.
  The in-repo arctic module asserts on xformers, which is not in the pinned
  environment; the native path is the same architecture and adds no
  dependency. Stage B measures the deployed ONNX variant, where context and
  chunking are decided.
- Revert: re-run `screen` with another `MAX_TOKENS` (the cache key changes) or
  add xformers to the tooling environment and restore `trust_remote_code`.
- Links: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/`

### D-0020 — Stage 0 exclusions for the embedder bake-off (2026-11-28)
- By: WP-2.6 worker, WP-2.6
- Options: screen every candidates §1 row, or exclude the rows that cannot
  ship under ADR-0022 or have no ONNX path, with a recorded reason.
- Chosen: exclude `gety-embed-v0` (no public weights; Gety artifacts are never
  copied), `google/embeddinggemma-300m` (Gemma Terms, manual gate),
  `google/embeddinggemma-2` (an `apache-2.0` tag over a Gemma-family use
  policy, no LICENSE file: ADR-0022 puts it in "review required", so it is not
  screened, not guessed), `nomic-embed-text-v2-moe` (no published ONNX and a
  remote custom MoE module), the Jina rows (CC-BY-NC), `Qwen3-Embedding-4B/8B`
  (GPU-class), and `snowflake-arctic-embed-l-v2.0` (second ceiling; `bge-m3`
  carries that role). Every exclusion is written into candidates §1 with a
  link and a date.
- Revert: add a row back after a maintainer license review or a successful
  export spike, with a new entry.
- Links: `docs/benchmarks/candidates.md` §1

### D-0019 — Stage A dev screening set for the embedder bake-off (2026-11-28)
- By: WP-2.6 worker, WP-2.6
- Options: build a new pinned screening subset (new manifest plus lock), or
  screen the full pinned `dev` split of datasets that already exist in
  `bench/datasets/`.
- Chosen: the full pinned dev split, `mldr-pt` (200 queries, 6,569 Portuguese
  Wikipedia documents) and `beir-scifact` (809 queries, 5,183 English
  abstracts), so the labels, the manifest, and the fingerprint are already
  reviewed and `seeky-bench` resolves them without a new dataset. Spanish,
  French, and German slices are not run: the pinned alternatives
  (`miracl-es` 10.4M passages, `mldr-en` 200k documents, `mmarco-*` 8.8M
  passages) exceed the external workspace and the per-candidate timebox of
  methodology §8.2 on the CPU reference runtime, and no `test` split is
  touched. The gap is recorded in the report, not hidden.
- Revert: pin a dedicated screening subset and re-run; the cache key includes
  the input digest, so nothing is reused across a changed set.
- Links: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/summary.md`

### D-0018 — WP-1.2 real smoke evidence and the lexical PDF gap (2026-11-29)
- By: orchestrator, Phase 1
- Question: WP-1.2's last item was a real `eval --corpus sdc-smoke` report; the
  lexical CI config disables PDFium, so the run indexes 93 of 180 documents
  and cannot score the 17 PDFs or the formats outside the allowlist.
- Options: hold WP-1.2 until a lexical-with-extraction mode exists; commit the
  lexical-only report as the WP-1.2 evidence and track the coverage gap.
- Chosen: commit the report (`docs/benchmarks/results/2026-11-29-smoke-eval/`,
  macro nDCG@10 0.267780, byte-identical repeat) and mark WP-1.2 Done. The
  report states the lower bound, and the coverage gap is a gate-design decision
  for WP-1.8/Phase 3, not a reason to delay the harness evidence. No threshold,
  config, or engine behavior changed.
- Revert: keep WP-1.2 In progress and reopen the report if the gate must
  include PDFs before the harness is accepted.
- Links: [report](../../benchmarks/results/2026-11-29-smoke-eval/report.md),
  [PR #52](https://github.com/bgeneto/seeky/pull/52),
  [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md)

### D-0017 — Delegated acceptance of SPEC-0007 v0.4 and SPEC-0008 v0.3 (2026-11-29)
- By: orchestrator, Phase 3 (acceptance reviewer: `llm:deepseek-flash@2026-11-29`,
  an independent session that did not write or edit either spec)
- Question: do the revised Phase 3 specs meet ADR-0029's acceptance criteria after
  the third review?
- Options: accept with the recorded merge corrections; revise again; send both to
  the maintainer queue.
- Chosen: **accept**, with the status line
  `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)` on both specs.
  The reviewer verified every requirement and each prior finding, and closed the
  remaining blockers as follows: **Q3b** — the SPEC-0006 v0.3 §4.5 amendment
  (`CommitFile`/`CommitEmbeddings` with `jobs_done`) is the only data-commit path
  and its SPEC-0006 changelog row is present (D-0014); **Q12** — truncation is a
  `seeky-infer` fact, so neither SPEC-0007 R19 nor SPEC-0008 `ChunkStats` counts
  it (D-0016); **Q13** — golden snapshots are versioned baselines under the
  SPEC-0002 v1.2 §5.5 amendment, with SPEC-0006-R23 read as "unchanged within a
  baseline" (D-0015). Non-blocking merge corrections are applied in the
  integration commit (SPEC-0007: in-place `done`→`pending` re-arm,
  `FinishJob { Skipped { Vanished } }` for removals, R9 trigger/count wording,
  R19 "cache-missing"; SPEC-0008: Q2/Q3/Q4 marked resolved,
  `extract.max_failed_records`, the missing R4 test row, R21's estimate wording).
  Implementation stays gated by the plan: no WP starts before their dependencies,
  and no requirement is `Implemented` or `Verified` yet.
  **Addendum for SPEC-0008 (same entry, landed with PR #44).** The reviewer also
  confirmed its Q1–Q4: **Q1** model-independent chunking with the `indexing.md`
  §2.4 correction (D-0016); **Q2** in-process extraction first behind
  `ExtractionService`, a same-binary worker only with WP-3.5 fuzz evidence and an
  ADR; **Q3** PDF page-level partials below `max_failed_page_ratio` and MBOX
  record-level partials below `max_failed_records`, archive containers atomic;
  **Q4** block and locator types in `seeky-core`, the taxonomy in SPEC-0008
  Appendix B, no new `Locator` variant in v1, and the SPEC-0006 §4.2 comment
  update as a follow-up. `extract.max_failed_records` is added to SPEC-0008 §4.5
  by that integration commit.
- Revert: set both spec headers back to `Draft` and the [specs index](../../specs/README.md)
  rows accordingly, and re-open the review.
- Links: [PR #43](https://github.com/bgeneto/seeky/pull/43),
  [SPEC-0007 review approval](https://github.com/bgeneto/seeky/pull/43#issuecomment-7251630974),
  [PR #44](https://github.com/bgeneto/seeky/pull/44),
  [SPEC-0008 review approval](https://github.com/bgeneto/seeky/pull/44#issuecomment-7251630993),
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md),
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md)

### D-0016 — Model-independent chunking and where truncation is counted (2026-11-29)
- By: spec author (Lane P10 revision), WP-3.4/WP-3.5 under D-0011
- Question: `indexing.md` §2.4 said chunks are budgeted "using the active
  embedding model's tokenizer", which contradicts ADR-0018 (chunking before a
  model exists) and SPEC-0006 §7 Q7 (a tokenizer-dependent key forces a full
  re-chunk when the first model arrives). Separately, SPEC-0007 R19 and SPEC-0008
  R21 counted truncated passages in the pipeline/chunker, but the truncation
  happens inside `TextEmbedder::embed_passages` (SPEC-0005, Implemented) and is
  only visible as a `seeky-infer` span field.
- Options: (A) make chunking tokenizer-dependent and keep the counts in the
  pipeline/chunker; (B) model-independent estimator, truncation stays a
  `seeky-infer` fact, no SPEC-0005 change.
- Chosen: (B). `indexing.md` §2.4 now specifies a versioned, model-independent
  estimator with build-time tokenizer validation; SPEC-0008 R20/R21 own the
  recipe and the estimate, the manifest rule performs truncation inside
  `seeky-infer`, and the truncated fraction is a report gate (WP-3.4 report). The
  per-window/per-file counters are removed from SPEC-0007 R19 and
  `ChunkStats::truncated_passages` from SPEC-0008, so no requirement counts what
  it cannot observe and no SPEC-0005 amendment is needed.
- Revert: restore the tokenizer sentence in `indexing.md` §2.4 and re-add the
  counters, which requires a SPEC-0005 contract for per-call truncation.
- Links: [indexing.md](../../architecture/indexing.md) §2.4,
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md) R19, Q12,
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) R20, R21, Q1,
  [ADR-0018](../../adr/0018-lexical-first-availability.md)

### D-0015 — Golden snapshots are versioned baselines (2026-11-29)
- By: spec author (Lane P10 revision), SPEC-0008 Q13 under D-0011
- Question: SPEC-0002 §5.5 and SPEC-0006-R23 (Accepted, Implemented) require the
  committed golden snapshot to stay unchanged, but the Phase 3 extraction and
  chunking change necessarily changes every passage boundary. A WP note or the
  `sdc-smoke` `--allow-config-change` flag cannot authorize changing a golden an
  Accepted spec requires.
- Options: (A) leave the snapshot frozen and refuse the extraction change;
  (B) make the snapshot a versioned baseline that an authorizing spec may
  re-capture; (C) re-baseline through the smoke-gate mechanism.
- Chosen: (B). SPEC-0002 §5.5 (v1.2, spec version 0.6) now defines a
  `golden_baseline_version`; an Accepted spec that authorizes an extraction,
  chunking, tokenizer, or input-recipe change may re-capture the snapshot in the
  same commit with both snapshots in the diff, the authorizing spec's requirement
  IDs, and a CHANGELOG entry. `golden_lexical`/`golden_hybrid_cpu` still compare
  exactly within a baseline, and SPEC-0006-R23's "committed snapshot unchanged" is
  read as "unchanged within a baseline" (a clarification, no requirement text
  change). (C) stays a separate smoke-gate mechanism. This resolves SPEC-0008
  B1/Q13.
- Revert: remove the §5.5 clause and restore the strict reading; WP-3.4 then
  cannot land its extraction change without a new ADR.
- Links: [SPEC-0002](../../specs/SPEC-0002-engine-api.md) §5.5, §8,
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md) R23,
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) Q13,
  [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md) R31

### D-0014 — SPEC-0006 §4.5 command list: one atomic commit per data change (2026-11-29)
- By: spec author (Lane P10 revision), SPEC-0007 Q3b under D-0011
- Question: SPEC-0007 needs the file/vector data commit and its job completion in
  one transaction, but SPEC-0006 §4.5 (Accepted, Implemented) lists `UpsertFile`,
  `PutVectors`, and `PutCache` as separate commands and is used by the engine,
  the indexer, and the store tests. A Draft-spec acceptance cannot replace an
  Accepted spec's code block on its own.
- Options: (A) keep the old commands and add the new ones beside them;
  (B) replace them, with the old ones deleted from every caller; (C) keep job
  completion as a separate write.
- Chosen: (B), authorized under D-0011. `CommitFile { file, passages, jobs_done }`
  replaces `UpsertFile`; `CommitEmbeddings { generation, entries, jobs_done }`
  replaces `PutVectors` + `PutCache`; `EmbeddedUnit` folds the old
  `VectorRecord` + `CacheRecord`. The PoC-migration and reindex paths call
  `CommitFile` with empty `jobs_done`. SPEC-0006 is v0.3 with a changelog row; no
  requirement changes (R8/R9/R10/R16/R17 hold), and WP-3.1 must not merge until
  this record exists. (A) would keep two paths to one commit; (C) reintroduces
  the replay window.
- Revert: restore the three commands in SPEC-0006 §4.5 and SPEC-0007 §4.6, and
  keep job completion as a separate `FinishJob`.
- Links: [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md) §4.5, §8,
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md) §4.6, Q3b,
  [PR #43 second review](https://github.com/bgeneto/seeky/pull/43#issuecomment-7251360854)

### D-0013 — WP-1.8 required check deferred to repository policy (2026-11-29)
- By: orchestrator, Phase 1
- Question: make `Smoke gate (WP-1.8)` a required PR check, which needs branch
  protection on `main`. The label exists and the gate has run green on real PRs.
- Options: enable branch protection with the gate required (and a bypass for the
  direct-to-main orchestrator flow); leave the gate optional for now.
- Chosen: leave it optional and keep the item in the maintainer queue. Enabling
  protection changes how every contributor (and this unattended flow) lands
  commits, which is a repository policy decision, not a code change; the gate
  has been green on #43/#44/#47 anyway.
- Revert: enable the required check when the maintainer decides the bypass rule.
- Links: [smoke-gate runbook](../../benchmarks/smoke-gate-activation.md),
  [SPEC-0003](../../specs/SPEC-0003-evaluation-harness.md)

### D-0012 — Third pass for the Phase 5/6 specs (2026-11-29)
- By: orchestrator, Phase 5/6
- Question: the second delegated review withholds SPEC-0012/0013 on two small
  blockers each (the battery energy rule and the R25 input; capability flags
  on results and the CI-publish carve-out). ADR-0029 normally sends a
  twice-rejected item to the maintainer queue.
- Options: park both specs; or, under the user's explicit autonomous mandate
  for this run, authorize the narrow corrections and a third review.
- Chosen: authorize the narrow corrections (R9/§5.3 energy rule, R5
  `peak_rss_bytes`, R20 capability-flag removal, R32 CI-publish carve-out)
  and run a third acceptance review. This is not a blanket acceptance.
- Revert: leave both specs Draft and add them to the maintainer queue.
- Links: [PR #45 re-review](https://github.com/bgeneto/seeky/pull/45#issuecomment-7251488886),
  [PR #46 re-review](https://github.com/bgeneto/seeky/pull/46#issuecomment-7251489509),
  [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md),
  [SPEC-0013](../../specs/SPEC-0013-provisioning-and-distribution.md)

### D-0011 — Third Phase 3 spec pass with delegated cross-spec amendments (2026-11-29)
- By: orchestrator, Phase 3
- Question: the second delegated review still withholds SPEC-0007/0008 on
  cross-spec blockers (SPEC-0006 §4.5 command list, the SPEC-0002 §5.5 golden
  snapshot, the model-independent chunking note, plus two interface details).
  ADR-0029 normally sends a twice-rejected item to the maintainer queue.
- Options: park both specs; or, under the user's explicit autonomous
  mandate for this run, authorize the narrow amendments and a third review.
- Chosen: authorize the narrow amendments (SPEC-0006 §4.5 `CommitFile`/
  `CommitEmbeddings`; SPEC-0002 §5.5 versioned golden snapshots;
  `indexing.md` §2.4 model-independent chunking), have the author resolve
  the remaining interface findings, and run a third acceptance review before
  any Phase 3 implementation starts. This is not a blanket spec acceptance:
  the amendments still require the reviewer's verdict.
- Revert: restore the pre-amendment SPEC-0002/SPEC-0006/indexing text and leave
  WP-3.1/WP-3.4 blocked.
- Links: [PR #43 second review](https://github.com/bgeneto/seeky/pull/43#issuecomment-7251360854),
  [PR #44 second review](https://github.com/bgeneto/seeky/pull/44#issuecomment-7251360853),
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md),
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md)

### D-0010 — First review rejects the Phase 3 spec drafts (2026-11-29)
- By: orchestrator, Phase 3
- Question: accept SPEC-0007 v0.2 and SPEC-0008 v0.1 at the delegated review?
- Options: accept with clarifications; revise and re-review; send to the
  maintainer immediately.
- Chosen: revise and re-review. The acceptance reviewer found blocking
  inconsistencies in both drafts (job-key/lane coverage, duplicated
  SPEC-0005 batching, the v1 `IndexProgress` path carve-out, an undeclared
  SPEC-0002 amendment, cache/crash semantics, per-language analyzer ownership,
  OCR requirements in the wrong spec, a false normalization property, the
  golden re-capture, and R3's tier). The author is correcting the drafts;
  no implementation starts until a reviewer accepts them. This is the first
  rejection, so it stays with the author rather than the maintainer queue.
- Revert: accept the drafts as-is only after a reviewer verifies each finding
  is resolved or explicitly deferred.
- Links: [PR #43 comment](https://github.com/bgeneto/seeky/pull/43#issuecomment-7251163657),
  [PR #44 comment](https://github.com/bgeneto/seeky/pull/44#issuecomment-7251163696),
  [SPEC-0007](../../specs/SPEC-0007-indexing-pipeline.md),
  [SPEC-0008](../../specs/SPEC-0008-document-extraction.md)

### D-0009 — OCR Stage A retrieval proxy and GPU-tier boundary (2026-11-29)
- By: orchestrator, WP-2.11
- Question: the judged scanned-document slice required for a true retrieval
  delta does not exist yet, the GPU-tier VLMs need page/layout pipelines that
  exceed the Stage A timebox, and the four blank pages cannot resolve a 1 %
  no-text gate.
- Chosen: report retrieval impact as a documented anchored-phrase BM25 proxy
  scored by `seeky-eval`'s nDCG, explicitly not a parity claim; keep the
  GPU-tier VLMs as unmeasured finalists and defer their Stage A to a GPU
  host/WP-3.8; record the O4 blank-page granularity limitation rather than
  claiming a pass; make Windows.Media.Ocr reproducible with the committed
  adapter and `winsdk==1.0.0b10`. No default OCR model and no ADR.
- Revert: recompute retrieval impact on a judged scanned slice in WP-3.8 and
  replace the proxy; add a larger blank/no-text slice before any O4 claim.
- Links: [PR #42](https://github.com/bgeneto/seeky/pull/42),
  candidates §5, methodology §2.5/§8.8

### D-0008 — Modality contract, residency, and preprocessing semantics (2026-11-29)
- By: orchestrator, WP-2.13
- Question: SPEC-0005 R20–R23 and SPEC-0006 R25–R30 leave several details
  open: the typed error for a channel/component mismatch, when artifact
  containment is checked, image size caps and resize semantics, and how the
  text-channel invariant is enforced.
- Chosen:
  - `GenerationConflict::ComponentRequired` and `ComponentNotAllowed` for the
    channel/component rules; a text channel requires lexical + filename (and
    a text vector when it embeds), a non-text channel rejects them;
  - structural manifest validation does not stat artifacts; containment is
    checked at load before opening the selected component, satisfying R2 while
    keeping R22 provable (the text load never touches vision files);
  - image input is capped at 16 MP / 64 MiB with `ImageReader::limits`;
    `shortest_edge`/`longest_edge` resize center crop-or-pad, `letterbox`
    zero-pads, and `token_budget` is carried for the eventual visual model but
    not applied now;
  - the test-only counting backend proves text queries open no image instance.
- Revert: change the error shape, caps, or resize rule in the manifest/preprocessing
  implementation; no ADR is required, but a spec amendment is needed if the
  observable contract changes.
- Links: [PR #40](https://github.com/bgeneto/seeky/pull/40),
  [SPEC-0005](../../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R20–R23,
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)
  R25–R30, [ADR-0023](../../adr/0023-multimodal-ready-engine.md)

### D-0007 — Retrieval seam placement and filename scores in WP-2.5 (2026-11-29)
- By: orchestrator, WP-2.5
- Question: R20 requires `seeky-search` to retrieve only through core types and
  to drop its `seeky-store` dependency. `FileSet`, `ChunkContext`, and
  `Hydration` were store types; the filename channel was rank-only.
- Options: (A) keep the types in `seeky-store` and let search depend on it;
  (B) move the shared seam to `seeky-core`; (C) duplicate the types.
- Chosen: (B). `FileSet`, `ChunkContext`, and `Hydration` are retrieval
  vocabulary, not storage implementation; hydration happens after first-stage
  retrieval and does not reintroduce a store dependency. The filename trait
  emits strictly decreasing positional scores because the as-built channel
  only contributes ranks and the trait requires finite higher-is-better
  scores; lexical scores negate `bm25()`. Migration parity compares at f32,
  the trait's score type, which is stricter than the old f64 tolerance.
- Revert: move the seam back to `seeky-store` only with an R20 amendment, or
  give the filename backend a calibrated score.
- Links: [PR #39](https://github.com/bgeneto/seeky/pull/39),
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)
  R20/R21/R23

### D-0006 — Smoke-gate checkout-name artifact in filename matching (2026-11-28)
- By: orchestrator, WP-2.4
- Question: the WP-1.8 smoke gate's filename channel matches the absolute
  path, so the baseline checkout name (`baseline` in CI, `...-base` locally)
  contains substrings such as `as` that many Portuguese queries hit. On
  `f707868` this leaves a ~0.04-point residual (well inside the 1.0 gate) that
  depends on the checkout directory name, not on ranking code.
- Options: (A) make the filename match root-independent now (relative
  path/title only); (B) make the gate's checkout names neutral; (C) accept
  the residual and schedule a follow-up.
- Chosen: (C) for WP-2.4. The gate passes at 0.04 and the pre-fix regression
  was 1.95; changing the filename index belongs to WP-2.8 (the filename index
  bake-off), and changing the gate workflow belongs to WP-1.8. Record the
  follow-up rather than widening the threshold or hiding the check.
- Revert: change `filename_filtered` to match only the root-relative path and
  title, or normalize the gate's baseline/candidate checkout names.
- Links: [PR #37](https://github.com/bgeneto/seeky/pull/37),
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)
  R23, SPEC-0003 R29

### D-0005 — Bake-off Stage B/C semantics (2026-11-28)
- By: orchestrator, WP-2.2
- Options: (A) one declared system per `--stage confirm` invocation, as
  `seeky-bench eval` does; (B) loop all declared systems inside one
  confirmation. Pareto: (A) quality × total bytes with latency and memory in
  the cost table and budget checks; (B) a multi-axis frontier. Latency:
  nearest-rank p95 with the sample-minimum eligibility rule, or report no
  budget claim.
- Chosen: A/A/nearest-rank. SPEC-0003-R21 governs the one-time `test`
  exposure, and one system per run keeps the ledger auditable; deployment
  cost is measured in bytes, with latency and RSS as checked columns; a run
  below the methodology §3.2 sample minimum is explicitly
  `qualifies_for_budget: false` rather than a budget claim. Stage B scores
  document runs and leaves passage mapping to `eval`, matching its output.
- Revert: add an internal multi-system loop, a multi-axis Pareto, or a
  different percentile estimator before the first confirmation run.
- Links: [PR #36](https://github.com/bgeneto/seeky/pull/36),
  [SPEC-0005](../../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R30,
  methodology §8.5

### D-0004 — Native OpenVINO and the test-only Gety fixture in WP-2.1 (2026-11-28)
- By: orchestrator, WP-2.1
- Options for the PoC native OpenVINO path: (A) keep it behind the
  off-by-default `legacy-openvino` feature as SPEC-0005 Q2 chose; (B) delete
  it and let WP-5.2 re-add a clean wrapper if its bake-off needs native IR;
  (C) keep it in the default build.
- Chosen: (B). R6 and §6.3 require zero `unsafe`, zero `set_var`/`remove_var`,
  and no `PATH` mutation in `seeky-infer`; the PoC path cannot load the NPU
  library by explicit path without those, and ADR-0019 decision 5 already
  removes native OpenVINO unless WP-5.2 proves an advantage. CUDA and every
  production Gety discovery function are deleted with it. A test-only
  `#[cfg(any(test, feature = "hw-tests"))]` fixture may locate the local
  `gety-embed-v0` artifact to keep SPEC-0002 `golden_hybrid_cpu` green; the
  P8/production inspection rule applies to production paths, not that gated
  fixture. The fixture is unique per process, marker-validated, and never
  distributed; its SPDX value is an explicit test-only placeholder.
- Revert: restore the PoC path behind `legacy-openvino` with explicit-path
  loading and zero `PATH` mutation, or drop the native comparison in WP-5.2;
  move the fixture discovery to an env-only helper if the inspection must
  cover test code too.
- Links: [PR #35](https://github.com/bgeneto/seeky/pull/35),
  [SPEC-0005](../../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R6/R19,
  audit A9

### D-0003 — Bake-off Stage A dataset interchange and manifest provider metadata (2026-11-28)
- By: orchestrator, WP-2.2
- Options for the Stage A input: (A) keep the BEIR-layout dev set as the
  interchange and add the SDC dev export in the benchmark lane; (B) add an
  SDC reader to `tools/model-export` now; (C) defer Stage A entirely.
- Chosen: (A). SPEC-0005-R29 requires the frozen `dev` screening set and
  metrics computed only through `seeky-bench`/`seeky-eval`; the BEIR layout
  is the existing interchange (SPEC-0003 §4.2), and the SDC-specific export
  belongs to the benchmark lane before the first SDC screen in WP-2.6.
  `emit-manifest` writes `providers: ["cpu"]` and `ep_hints: null` until a
  validated accelerator variant exists; the bake-off lane supplies that
  metadata then (SPEC-0005 §4.1). `default_channel` is `text` when any text
  component exists, matching the unified multimodal channel of SPEC-0006
  §5.4.
- Revert: add a shared SDC reader to `tools/model-export` and change the
  manifest defaults before the first SDC Stage A run.
- Links: [PR #34](https://github.com/bgeneto/seeky/pull/34),
  [SPEC-0005](../../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R28/R29

### D-0002 — Phase 2 wave 1 lanes and ordering (2026-11-28)
- By: orchestrator, Phase 2
- Options: run WP-2.1, WP-2.2, WP-2.4, and WP-2.13 at once; run WP-2.1 and
  WP-2.4 together with a shared-file handoff; sequence WP-2.4 after WP-2.1
  and start only WP-2.2's schema-only stages beside it.
- Chosen: WP-2.1 (lane P1) and the offline `tools/model-export` stages of
  WP-2.2 (lane P3) run now; WP-2.4 (lane P2) starts after WP-2.1 because both
  own `crates/seeky-core/src/lib.rs`, `crates/seeky-engine/src/engine.rs`, and
  `crates/seeky-search/src/search.rs` (AGENTS §4 parallel rule 2); WP-2.13
  (lane P4) starts after WP-2.1 and WP-2.4, as the plan says. WP-2.2's R28
  cross-language test and R30 deploy/confirm stages wait for WP-2.1, and its
  R24–R29 Python toolchain depends only on the Accepted SPEC-0005 §4.1 schema.
- Revert: stop the lanes, restore their branches, and re-plan the wave in
  `agent-briefs.md` §7.
- Links: [`agent-briefs.md`](agent-briefs.md) §7, plan §16 item 7,
  [SPEC-0005](../../specs/SPEC-0005-model-manifest-and-ort-adapter.md),
  [SPEC-0006](../../specs/SPEC-0006-storage-index-backends-and-generations.md)

### D-0001 — Adopt autonomous agent operation (2026-11-28)
- By: maintainer, with `llm:claude-opus-5-5@claude-opus-5-5`
- Options: keep every human gate; delegate gates to reviewer agents and keep
  a short list of hard stops; remove every gate.
- Chosen: delegate (ADR-0029), so agents build the software unattended.
- Revert: supersede ADR-0029 and restore the stop list in `AGENTS.md` §4.
- Links: [ADR-0029](../../adr/0029-autonomous-agent-operation.md)
