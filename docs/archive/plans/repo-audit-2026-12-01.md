> **Closed 2026-12-04 — history only.** Archived by [ADR-0059](../../adr/0059-plan-driven-change-process.md) (plan [`2026-12-04-plan-driven-process`](../../plans/2026-12-04-plan-driven-process/plan.md)). Current work lives in [`docs/plans/`](../../plans/README.md).

# Repository audit and orchestrator brief (2026-12-01)

- **Status:** operational, not binding (like `agent-briefs.md`). AGENTS.md,
  the vision, Accepted ADRs and specs, and plan §15 win over this file.
- **Audited state:** `main` at `6cd788d` (PR #145, WebGPU replaces CUDA),
  fast-forwarded from `origin/main`. No open PRs (146 merged, 1 closed).
- **Checks run on that state (this workstation, 2026-12-01):** `cargo fmt
  --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test
  --workspace` (1,677 passed, 0 failed, 8 ignored measurement harnesses),
  `cargo deny check` (ok; 55 duplicate-crate warnings), `npm run build`,
  `format:check`, `i18n:check`, `test:unit` (259/259). CI on `main`: green.
  `hw-tests` was not run.

## Progress (updated 2026-12-01, by the orchestrator)

Every item of this audit carries one status here. **Done** (closed, with its
commit or PR), **In progress** (a lane is on it or §16 queues it), **Already
fixed** (it was closed before this run acted), **Invalid** (the audit was
wrong), **Maintainer** (an ADR-0029 hard stop, in plan §16), **Out of scope**
(this goal delivers a Windows release candidate; see D-0168).

| ID | Status | Where it stands |
|---|---|---|
| H0 | Done | the H0 guardrail is honoured; the pool_drafter run and the publish/wp17m/llm/datasets inputs are untouched |
| H1 | Done | removed 2026-12-01 with the maintainer's approval, before this run |
| H2 | Done | the salvage landed as PR #147, the abandoned worktree and branch are gone, and the `<repo>/target` cache (111 GB on C:) is deleted, which takes the drive from 32 GB to 142 GB free; the `%LOCALAPPDATA%\seeky-dev` export directories (~20 GB of other lanes' experiment data, including the protected `publish-*`, `wp17m`, `llm` and `datasets`) are inputs this run must not delete and are listed for the maintainer to prune after it |
| H3 | Done | 73 local and 13 remote merged branches deleted, `git worktree prune` run, and the F1 branch `codex/wp-7.3-f1` removed again after its PR #148 merged (worktree, local branch, remote branch); zero merged remote branches remain and the only other worktree outside this session's is a lane with uncommitted work. Enabling auto-delete of merged head branches is a repository setting (§16, Maintainer) |
| H4 | Done | the housekeeping block is in `agent-briefs.md` §1 and §3 and in the orchestrator prompt; `npm run theme:check` is in AGENTS §5 and CONTRIBUTING |
| C-P1 | Done | §15.2 is one row per phase, in order, built from §15.3 |
| C-P2 | Done | the Phase 2 note states ADR-0030/0031 Accepted and WP-2.7/2.8 Done |
| C-P3 | Done | the Phase 7 note and the Maintainer queue no longer point at PRs #102/#104 as drafts |
| C-P4 | Done | the self-contradicting §15.3 Notes are rewritten (2.9, 2.10, 2.6, 1.2, 2.12, 4.6, 5.7) |
| C-P5 | Done | §15.1 defines Cancelled and Deferred (post-1.0); rule 2 counts them and rule 5 says what is work to start |
| C-P6 | Done | 2.6, 2.11, 2.12, 3.9, 4.1 and 4.9 are Done with the leftover moved to the row that owns it (D-0162) |
| C-P7 | Done | 4.2 is back to In progress (B2); 6.4's R22 and 3.6's R37 point at the owning work package |
| C-P8 | Done | WP-5.10 is back to In progress and WP-6.8's note says R39-R45 wait on their named tests |
| C-P9 | Done | §16 holds only next actions, the PERF QUEUE, and the live Maintainer queue |
| C-P10 | Done | the plan header is v2.3, 2026-12-01, with the real milestone |
| C-P11 | Done | WP-2.3 is Not triggered (reranker: pending WP-4.8 S6) |
| C-P12 | Done | WP-1.7's timed `sdc-m` run moved to WP-8.1; only the D-0151 pool refresh remains |
| C-S1 | Done | SPEC-0006 reads Implemented in its header and in the specs index |
| C-S2 | Done | the SPEC-0014 index row lists WP-7.10 and the v0.6 addendum |
| C-S3 | Done | SPEC-0014 R80-R82 and R84-R86 read Open, not the undefined In progress |
| C-S4 | In progress | the CI inspection runs (`tools/spec-tests`, `Spec-named tests exist` job, a debt ledger with a reason per name): the sweep pointed five stale §6.1 names at the tests that exist, and lane A5's work removed five more entries, so the ledger is 174 names at 880 enforced with the reasons kept |
| C-A1 | In progress | ADR-0041 was reviewed by a separate session and kept Proposed with twelve required edits (D-0164); the rework needs a `seeky-core` field and a SPEC-0010 R8 amendment, so it runs after the release candidate while R8 stays the order in force (D-0172) |
| C-A2 | Done | the same status-line repair as C-W1 |
| C-W1 | Done | ADR-0016, 0022, 0025, 0038 and 0042 name ADR-0050 as superseded and ADR-0053 as the amendment in force |
| C-W2 | Done | `apps/desktop/README.md` is rewritten for the current shell |
| C-W3 | Done | the four retired CUDA-freeze tests are marked retired in SPEC-0012 §6.1 |
| C-W4 | Done | SPEC-0014's legacy key tables are marked retired v1 copy pointing at §4.16 |
| C-W5 | Done | plan §7 WP-5.7 says the frozen code was removed by WP-5.10 |
| C-W6 | Done | the `hw-tests` comment, the provider test comment, and the `example-cuda` fixture id are renamed |
| C-W7 | Done | `agent-briefs.md` §0 and §11 no longer describe Gety-model or CUDA-wave lanes |
| C-W8 | Done | the distribution note and SPEC-0001's PoC exemption say the OpenVINO and CUDA paths were removed |
| C-D1 | Done | the root README states the real position and the real layout |
| C-D2 | Done | AGENTS §3 names the eight crates, the twelve tools (grouped by what they do, with `seeky-release` as Python tooling rather than a binary inside `seeky-publish`), and the ADR range 0001-0053 |
| C-D3 | Done | `npm run theme:check` is listed in AGENTS §5 and CONTRIBUTING |
| C-D4 | Done | 72 mojibake lines repaired; the second D-0140 is D-0166 and D-0165 records the renumber |
| C-D5 | Done | conformance findings A6, A10 and A11 are closed with the work package and the test |
| C-D6 | Maintainer | the Unreleased block is still long because no phase has been versioned; the version scheme is §16's |
| C-D7 | Done | `settings.backendNotes.body` is rewritten in en and pt |
| B1 | Done | [PR #149](https://github.com/bgeneto/seeky/pull/149): the committed manifest pins one ONNX Runtime 1.32.0 `runtime` asset per platform with committed byte-identical recipes, `InstalledAssets` resolves runtime, model, reranker, PDFium, and WebGPU plugin by asset ID, `plan_first_run`/`apply_first_run` with the Folders first-run panel, and the proof `release_engine_reaches_semantic_search_with_no_environment_variable`; the manifest is staged, and the first publish waits in the Maintainer queue |
| B2 | Done | [PR #157](https://github.com/bgeneto/seeky/pull/157) (WP-4.2): the engine builds one `QueryEnvironment` per search from the clock seam (`set_clock_for_test`), commit-cached `ReadSnapshot::file_extensions()`, and `Engine::list_roots` at both `Engine::search_ranked` and `run_session_pass`, so `ext:`, `in:`, and pt/en relative dates resolve instead of staying literal text (SPEC-0010 R13–R22; 8 hardware-free integration tests in `crates/seeky-engine/tests/query_environment.rs`) |
| B3 | Maintainer | the version scheme decides the release version (the workspace is 0.1.0, the shell's `PROVISION_APP_VERSION` falls back to a hard-coded 0.6.0, and the committed manifest requires `minimum_app_version` 0.6.0), so deriving the version from `CARGO_PKG_VERSION` cannot ship until the maintainer picks the scheme; plan §6 maps phases to 0.2-0.9 and §16 keeps the question |
| B4 | Done | `tools/plan-status` reports the four settled statuses apart, with a test |
| B5 | Done | the eight WP-5.10 names and the WP-6.8/WP-7.12 pack, size, notice and Settings rows exist hardware-free with fakes in [PR #150](https://github.com/bgeneto/seeky/pull/150); SPEC-0012 R40/R41/R43/R44/R45, SPEC-0013 R39-R42/R44 and SPEC-0014 R82/R85/R86 are Implemented with them, and R39/R42 wait for their `hw-tests` rows in WP-5.11 (D-0174) |
| B6 | Done | the NPU option and the OpenVINO IR diagnostics row are hidden in a 1.0 build while `PolicyId`/`selectedPolicy` and `Status::npu_model` keep their wire values, and an explicit `npu` still returns a typed refusal (D-0175, ADR-0038); `settings-npu.test.ts` proves both |
| B7 | Done | [PR #159](https://github.com/bgeneto/seeky/pull/159) (WP-7.10): six one-call shell commands in `lib.rs` and `src/api/desktop.ts`, the History disclosure, the Settings switch + turn-off dialog, and all SPEC-0014 R72–R79 named tests |
| B8 | In progress | the duplicate-crate warnings are a §16 next action |
| U0 | Done | the `sdc-v3` dev set is published with `pool_unjudged: 0` and the same-index Q1/Q2 evaluation is recorded (D-0169), and the U0b fusion experiment it opened became [ADR-0054](../../adr/0054-query-class-weighted-fusion-default.md), accepted and adopted as the 1.0 default (60.85 on `sdc-v3` dev) |
| U1 | Done | slices 3–5: the OCR pack ships in the manifest and loads in production (D-0181); the Stage B report ([`2026-12-01-u1-ocr-stage-b`](../../benchmarks/results/2026-12-01-u1-ocr-stage-b/report.md), D-0183) confirms ADR-0049 with O1/O3/O4b passing and O2 and S2/S5 under unthrottled OCR reported as misses; O4a needs a ground-truth page set |
| U2 | Done | [PR #159](https://github.com/bgeneto/seeky/pull/159) (WP-7.10, `46bfa91`): six one-call commands, History disclosure, Settings switch + turn-off dialog, 18 en/pt keys, and all SPEC-0014 R72–R79 named tests (344 UI unit tests + 39 desktop Rust tests green); manual two-theme/two-locale matrix queued |
| U3 | Done | [PR #161](https://github.com/bgeneto/seeky/pull/161) (WP-7.12, `57ba7db`): `OptionalPack.installed_bytes` (R80), `TauriProvisionSink` live byte-level `provisioning-progress` (R81), background-indexing GPU switch (R83), offer banner tests (R84); SPEC-0014 R80–R86 all Implemented (SPEC-0013-R45 unit test passes, hardware gate tracked under U4) |
| U4 | Done | the [U4 gate report](../../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md) measured 1.65× (95 % CI 1.54–1.71) against 2.0×, parity/S5/R6 passing; the maintainer shipped the pack under [ADR-0057](../../adr/0057-webgpu-pack-ships-at-measured-ratio.md) (≥ 1.5× floor, D-0185); SPEC-0012-R42 (new `hw-tests` parity row), R46 and SPEC-0013-R45 Implemented; R39's `hw-tests` row and Linux/macOS lanes remain under WP-5.11 |
| U5 | Done | the reranker bake-off report is committed ([`2026-12-01-u5-reranker`](../../benchmarks/results/2026-12-01-u5-reranker/report.md), D-0177): `hs-rerank-1` scores 61.06 (5x2) and 61.73 (10x1) against 60.85 on `sdc-v3` dev, both inside the confidence interval and at 350-380 ms per query, so Q6 is not met for default-on, WP-2.3 is not triggered, and reranking ships default-off as an opt-in pack |
| U6 | Deferred | after 1.0 by maintainer decision (`D-0180`); no `sdc-m` claim in 1.0 |
| U7 | In progress | the B3 leave-one-out ablations are committed on `sdc-v3` dev ([`2026-12-01-u7-b3-ablations`](../../benchmarks/results/2026-12-01-u7-b3-ablations/report.md), D-0178): the ADR-0054 fusion adds +8.93, dedupe cuts `CollapsibleDuplicateRate@10` from 5.52 % to 0.60 % while raising `FamilyRecall@10` from 57.76 % to 58.49 %, and MMR off saves +1.62. The audit asked for `sdc-m` (Phase 4 exit), so that run stays queued |
| U8 | In progress | the deployed-model reruns follow B1, in wave B |
| U9 | Done | the measurements are committed ([`2026-12-01-u9-analyzer-bm25`](../../benchmarks/results/2026-12-01-u9-analyzer-bm25/report.md), D-0178): by-document-language routing is byte-identical (0.00) on mixed-language `sdc-s`, and BM25 k1/b tuning does not apply because FTS5 exposes no such knob (ADR-0046); the vector Stage B/C work it also listed has no default change pending |
| U10 | In progress | the fuzz budget accrues on the schedule; the security record closes when it does |
| U11 | In progress | the 72 h soak is queued with a committed runbook |
| U12 | Denied | by the maintainer (`D-0179`); `provisioning.max_concurrency` stays the unmeasured default `3` |
| U13 | Out of scope | the WebDriver E2E runner is not on the Windows 1.0 path and needs a display runner |
| U14 | Done | salvaged as PR #147 and the branch deleted, local and remote |
| R1 | Deferred | after 1.0 by maintainer decision (`D-0180`); R1/R4/Q3 at `sdc-m` are not claimed |
| R2 | Out of scope | WP-8.3 macOS/Linux ports: this goal delivers a Windows release candidate; the ports stay a 1.0 target and their CI stays green |
| R3 | In progress | WP-8.5's energy policy is a wave D action |
| R4 | In progress | the unsigned Windows dry run and R11 rebuild equality are wave D; signing and publishing are Maintainer |
| R5 | Maintainer | WP-6.6 clean-machine validation needs VMs |
| N1 | Done | the user guide, English and Portuguese, no longer names a local Gety installation or an OpenVINO IR; it names `tools/seeky-pdfium`, the engine's `resources/pdfium/` lookup, and the explicit model and runtime paths |
| N2 | Done | the `OpenVINO IR` diagnostics row is gone from a 1.0 build (`openvino_ir_path_row_is_hidden_in_a_1_0_build`), and its key is unused rather than deleted, ready for the post-1.0 NPU bake-off (D-0175) |

Rows prefixed **N** are findings this run added after the audit; the original
sections keep their original IDs.

How to use it: the orchestrator works the sections in order **H → C → B → U
→ R**. Every item has an ID; cite it in commit bodies (`Refs: audit
2026-12-01 C-P3`). Items marked **[maintainer]** are ADR-0029 hard stops: put
them in plan §16, do not act.

---

## 0. Where Seeky really stands

The engine is far beyond what plan §15.2 says. Code for almost every 1.0
mechanism is merged; what is missing is (a) the release asset path that lets
a **release build** run semantic search at all (B1), (b) OCR wiring, the
history UI, and the WebGPU Settings finish, (c) the measurement reports that
close Phases 2–4 and 8, and (d) the maintainer's publish/sign/manual steps.

| Phase | Plan §15.2 says | Actual (from §15.3 and the code) | What closes it |
|---|---|---|---|
| 0 Foundations | In progress | WP-0.1–0.6 Done. Only the manual app checks remain | [maintainer] Phase 0 manual checks |
| 1 Measurement | In progress | 1.1–1.6 Done. Exit evidence met: B0 committed, budgets locked (ADR-0040), smoke gate active. 1.7 keeps only the `sdc-m` timed run (= WP-8.1 scope) and the D-0151 dev-pool refresh (running now, see H0); 1.8 keeps only "make it a required check" | Move 1.7's `sdc-m` remainder to WP-8.1 or close it; [maintainer] required check |
| 2 Engine core v2 | In progress | 2.1, 2.2, 2.4, 2.5, 2.7, 2.8, 2.13 Done; 2.6 and 2.12 effectively done (ADR-0043 + ADR-0048, B1 +5.15, Stage C on `dev`); 2.9/2.10 ADRs accepted, defaults unchanged; 2.11 CPU tier done, GPU tier moot (ADR-0049) | S1/S2 at `sdc-s` on T1 with the deployed embedder; then mark the phase Done |
| 3 Indexing v2 | **Not started** | 3.3, 3.6 Done; 3.1, 3.2, 3.4, 3.5, 3.7, 3.8, 3.9 In progress | OCR slices 3–5 (U1); I1–I5/S5 at `sdc-s` with the deployed model; B2 report |
| 4 Ranking v2 | **Not started** | 4.2, 4.4, 4.5, 4.7, 4.10 Done; 4.1, 4.3, 4.6, 4.8, 4.9 In progress; 4.11 gated; **4.12 (B3) Not started** | Q6/S6 reranker run, S1–S6 on `sdc-m`, B3 report |
| 5 Execution providers | **Not started** | 5.1, 5.7, 5.10 Done; 5.8/5.9 Cancelled; 5.2–5.6 Deferred; 5.11 In progress (Windows gate done, ADR-0057) | R39 `hw-tests` row; Linux/macOS lanes |
| 6 Provisioning | **Not started** | 6.3, 6.4, 6.5 Done; 6.1, 6.2, 6.8 In progress; 6.7 Cancelled; 6.6 Not started | B1; [maintainer] first publish; [maintainer] VMs |
| 7 Desktop | In progress | 7.1, 7.2 Done; 7.3–7.9 code merged, waiting on manual matrices; 7.10 UI missing; 7.12 partial; 7.11 Cancelled | U2, U3; [maintainer] manual matrices |
| 8 Hardening | **Not started** | 8.2, 8.4 In progress; 8.1, 8.3, 8.5 Not started | `sdc-m` budgets, macOS/Linux port, 72 h soak |
| 9 Release | **Not started** | 9.3 Done; 9.1, 9.2, 9.4 In progress | Everything above + signing + GA report |
| 10 Visual pack | Not started | Not started (optional, off the 1.0 path) | — |

---

## H. Housekeeping (do first: drive C: has 7.4 GB free)

### H0. Do not touch (work in flight or needed)

- `bench/qrels/sdc/pool-drafts/sdc-v3/` and
  `bench/qrels/sdc/reviews/sdc-v3-dev.deepseek-v4.1-flash.prompt-v1.jsonl`
  (untracked): a `pool_drafter review` process is **running** (D-0151 dev
  pool refresh on the 8,110-document index). Let it finish; its owner
  commits it.
- `%LOCALAPPDATA%\seeky-dev\publish-stable-2026.12.01\` (0.15 GB): the
  staged files for the maintainer's first asset publish.
- `%LOCALAPPDATA%\seeky-dev\wp17m\` (1.5 GB, `sdc-m`) and `llm\` (3.1 GB,
  the qrels-drafter GGUF): inputs of the PERF QUEUE and the judgment tools.

### H1. Safe to delete now (no unique work; ~89 GB, 36 GB of it on C:)

**Done 2026-12-01** (maintainer approval): all paths below removed, the
worktree pruned, `codex/bekko-webgpu` deleted locally and on `origin`. Free
space after: C: 50.6 GB, G: 132.7 GB, T: 99.1 GB. Skip H1; continue with H2.

| Path | Size | Why it is safe |
|---|---|---|
| `<repo>\..\seeky-webgpu` (git worktree, branch `codex/bekko-webgpu`) | 14.9 GB | Clean tree; 0 commits not on `origin/main` (merged as PR #145) |
| `%USERPROFILE%\seeky-wp24-target` | 19.2 GB | Cargo target of WP-2.4 (merged 2026-11-28) |
| `%USERPROFILE%\seeky-wp24-base-target` | 2.2 GB | Same |
| `G:\cargo-target\seeky-n2a` | 20.4 GB | Cargo target of lane N2a (WP-7.6, merged #141) |
| `G:\seeky-n3b-target` | 18.7 GB | Cargo target of lane N3b (WP-7.10, merged #146) |
| `T:\seeky-work\target` | 13.4 GB | Cargo target from 2026-11-27 |
| `G:\seeky-tmp`, `%TEMP%\seeky-tmp` | < 0.1 GB | Leftover `tempfile` dirs of crashed/killed test runs |

Commands (worktree first, so git forgets it cleanly):

```powershell
git worktree remove <repo>\..\seeky-webgpu
git worktree prune
git branch -D codex/bekko-webgpu
git push origin --delete codex/bekko-webgpu
Remove-Item -Recurse -Force %USERPROFILE%\seeky-wp24-target, %USERPROFILE%\seeky-wp24-base-target, G:\cargo-target, G:\seeky-n3b-target, T:\seeky-work\target, G:\seeky-tmp, "$env:TEMP\seeky-tmp"
```

### H2. Decide, then delete

| Path | Size | Decision needed |
|---|---|---|
| `.claude\worktrees\exciting-napier-263c25` (branch `wp/7.6-code-indexing-toggle`) | 22.2 GB | **4 commits not on `main`, never PR'd**: a SPEC-0002 v2.2 / SPEC-0014 v0.6 "code-indexing transport" amendment (D-0151), an engine accessor/setter, and a Settings switch. `main` got the same feature by PRs #141/#144 under different spec versions, and **D-0151 and SPEC-0014 v0.6 now mean something else on `main`**. Diff `origin/main...wp/7.6-code-indexing-toggle`; salvage only what `main` lacks (the "one shared atomic gate", the lane-side gate test, the SPEC-0007 Q11 exception) as a new PR with fresh D-/version numbers; then `git worktree remove` and delete the branch (local + remote). |
| `<repo>\target\debug` | 88.8 GB | Main checkout's build cache. `cargo clean` (full rebuild ~3–5 min) or move it: set `CARGO_TARGET_DIR` to a G:/T: path for this checkout. |
| `T:\seeky-work\datasets-cache` | 13.0 GB | Public dataset downloads (mMARCO, MIRACL, MLDR, Quati, TREC-COVID). Re-fetchable with `tools/dataset-fetch` (pinned hashes). Keep while Stage A reruns are planned, else delete. |
| `%LOCALAPPDATA%\seeky-dev\wp26` (9.2 GB), `wp17` (12.6 GB), `wp212` (2.4 GB), `wp29`, `wp17m-probe`, `b0-perf` | ~25 GB | Bake-off exports and indexes whose reports are committed. Delete after confirming each report's raw results are in `docs/benchmarks/results/`; keep `wp17` only if B0 perf will be re-run on the same index. |
| `%APPDATA%\ai.seeky.app`, `%LOCALAPPDATA%\ai.seeky.app` | small | PoC-era app identifier; obsolete. `ai.seeky.desktop` is the live dev profile, keep. |

### H3. Git branches

- **74 local branches** are squash-merged (their PRs are MERGED) and only one
  carries unique work (`wp/7.6-code-indexing-toggle`, H2). Delete all others,
  including `backup/wp27-*`, `claude/exciting-napier-263c25`,
  `claude/jolly-varahamihira-6506d5`:
  `git branch --format='%(refname:short)' | ? { $_ -notin 'main','wp/7.6-code-indexing-toggle' } | % { git branch -D $_ }`
- **15 remote branches** besides `main`: `codex/bekko-webgpu`,
  `fix/f1-refuse-network-roots`, `spec/7.10-search-history`,
  `spec/0005-manifest`, `wp/3.8-ocr-raster`, `wp/7.6-settings-complete`,
  `tooling/plan-status`, six `wp/1.4-*`, `claude/interesting-goldwasser-9fd36b`,
  `wp/7.6-code-indexing-toggle`. Verify each is merged
  (`gh pr list --state all --head <b>`), then `git push origin --delete <b>`.
- [maintainer] Enable "Automatically delete head branches" in the GitHub
  repository settings.

### H4. Permanent rule (add to agent-briefs §3 worker preamble and every orchestrator prompt)

```text
HOUSEKEEPING (mandatory, part of the definition of done):
- Build into one target directory per lane, on a drive with space
  (G:\seeky-targets\<branch>), never C:. Put temporary files under
  G:\seeky-scratch\<branch>. Stop and report if the drive has < 30 GB free.
- When your PR is merged (or abandoned), in this order:
  1. git -C <worktree> status --short   -> must be empty; otherwise stop.
  2. git rev-list --count origin/main..<branch> -> 0, or the PR is MERGED.
  3. git worktree remove <worktree>; git worktree prune
  4. git branch -D <branch>; git push origin --delete <branch>
  5. Remove G:\seeky-targets\<branch> and G:\seeky-scratch\<branch>.
- Never delete: another lane's worktree or untracked data, bench inputs under
  %LOCALAPPDATA%\seeky-dev (publish-*, wp17m, llm, datasets), or anything a
  running process writes to.
- Your final report ends with "Housekeeping: done (<GB> freed)" or the reason
  it was not done.
The orchestrator checks `git worktree list` and the target/scratch roots
after every merge and finishes any housekeeping a worker skipped.
```

Also add `npm run theme:check` to AGENTS.md §5 and CONTRIBUTING (CI runs it;
see C-D3).

---

## C. Contradictions to fix (documents and records)

Rule (AGENTS §2): fix the lower document; log non-mechanical choices in the
decision log. All C items are docs-only commits unless noted.

### C-W. CUDA → WebGPU residue (ADR-0053)

The code is clean: no `ProviderKind::Cuda`, `Backend::Cuda`, `cuda-poc`, or
CUDA strings in the catalogs; `no_cuda_surface.rs` enforces it. The residue is
in documents, comments, and PoC-era UI copy.

| ID | Where | Fix |
|---|---|---|
| C-W1 | Status lines of ADR-0016, ADR-0022, ADR-0025, ADR-0038, ADR-0042 still say "amended by ADR-0050" (superseded). The ADR index already says 0053 | Status metadata only: "amended by ADR-0050 (superseded) and ADR-0053". Do not touch the decisions |
| C-W2 | `apps/desktop/README.md` is the 0.1.0 PoC README: CUDA inference on RTX 3090, Gety FP16 export, OpenVINO NPU, `inference.rs`, Settings "Auto / CPU / CUDA / NPU", NVIDIA/cuDNN prerequisites | Rewrite for the current shell (thin adapter over `Engine`, WebGPU pack, dev overrides `SEEKY_MODEL_DIR`/`SEEKY_ORT_LIB`/`SEEKY_WEBGPU_LIB`) |
| C-W3 | SPEC-0012 §6.1 still lists the deleted CUDA-freeze tests (`auto_never_selects_cuda`, `cuda_only_variant_is_reported_unusable`, `cuda_is_not_provisionable`, `cuda_code_is_feature_gated_and_not_default`) as R23/R24 tests | Mark them "retired with ADR-0053" in the table |
| C-W4 | SPEC-0014 §4 legacy key tables still show `settings.backend.cuda.*`, "Choose CPU / CUDA / NPU", and the "FP16 Gety export" note | Mark as retired v1 keys and point to the v0.7 key table |
| C-W5 | Plan §7 WP-5.7 text ("keep code only behind a dev feature until removal") | Add "(removed by WP-5.10, ADR-0053)" |
| C-W6 | `apps/desktop/src-tauri/Cargo.toml` `hw-tests` comment names CUDA; `crates/seeky-engine/src/provider/tests.rs:174` comment "CUDA offer"; `crates/seeky-provision/src/selection.rs` fixture `embed/example-cuda/2026.12` | Rename to WebGPU / `example-gpu` (comment and test-data only) |
| C-W7 | `agent-briefs.md` §11 "runs alongside the CUDA wave"; §0 still describes Gety-model lanes | Update the wording |
| C-W8 | `docs/architecture/distribution-and-provisioning.md:210`, SPEC-0001 §5 PoC exemption (`prepare_cuda_paths`) | Historical; add "(removed)" so nobody re-adds it |

### C-P. Plan (`seeky-implementation-plan.md`)

| ID | Contradiction | Fix |
|---|---|---|
| C-P1 | §15.2 says Phases 3, 4, 5, 6, 8, 9 are "Not started"; §15.3 has Done/In progress WPs in all of them. Rows are ordered 0, 1, 7, 2 | Rewrite §15.2 from §15.3 (one row per phase, in order) using the table in §0 above |
| C-P2 | §15.2 Phase 2 note: "WP-2.7/2.8 In progress, ADR-0030/0031 Proposed"; §15.3 and the ADRs: Done/Accepted | Fix the note |
| C-P3 | §15.2 Phase 7 and §16 item 6: "WP-7.3 and WP-7.4 in review"; Maintainer queue: "#104 stays draft". PRs #102 and #104 are **merged** | Fix both; keep only the manual-check queue rows |
| C-P4 | Self-contradicting §15.3 rows: **2.9** "ADR-0034 is Proposed" and later "accepted"; **2.10** "ADR-0033 is Proposed, not accepted" and later "accepted"; **2.6** "no default is selected" vs ADR-0043/ADR-0048 final; **1.2** "perf remains WP-1.6" (Done); **2.12** lists as open "findings" two bugs fixed in WP-1.2/WP-2.1; **4.6** broken sentence "R34 (BM25 k1/b) is *the query-time carrier…"; **5.7** notes | Rewrite each row's Notes to the current truth (keep evidence links) |
| C-P5 | Status values: "Cancelled" and "Deferred (post-1.0)" are used but §15.1 defines neither | Add both to §15.1 (Cancelled = superseded by ADR, never implemented; Deferred = moved past 1.0 by ADR) or map them to Dropped |
| C-P6 | WPs that meet their §7 deliverables but stay "In progress" because of measurement leftovers that belong elsewhere: **2.6, 2.12** (ADR + B1 + Stage C done), **2.11** (GPU tier moot by ADR-0049), **4.9** (ADR-0051 ships MMR off; Phase 4 exit allows "failing mechanisms ship disabled"), **4.1** (only rerank-pair cancellation, which is WP-4.8), **3.9** (only a measurement left) | Decide per row under ADR-0029: Done with the leftover moved to the WP that owns it (4.8, 4.12, 8.1), and log it |
| C-P7 | WPs marked **Done** that still list open requirements: **4.2** (engine never supplies `now`/extensions/roots, see B2), **6.4** (R22 Open), **3.6** (R37 Open, owned by 3.2) | 4.2 back to In progress until B2 lands; the others: point the open IDs to the owning WP |
| C-P8 | WP-5.10 **Done** claims SPEC-0012 R39–R45, but every R39–R46 status in SPEC-0012 §3 is **Open** and 8 named tests do not exist (B5). WP-6.8 claims R39–R42/R44, but SPEC-0013 R39–R45 are all **Open** | Write the missing tests (B5), then set the spec statuses; until then WP-5.10 is In progress |
| C-P9 | §16 numbered items 1–12 are a dated narrative ("WP-1.2 is in progress", "WP-3.8 waits on SPEC-0009 amendments", "WP-2.7 In progress") that contradicts the rule printed under it ("never points at done work"). The Maintainer queue has an empty duplicate header (lines 728–729) and done items (bekko-a8m licence confirmed, D-0146; "WP-7.6 missing surfaces" delivered by #141/#144) | Replace §16 with: current next actions (from §U/§R here), PERF QUEUE, and the Maintainer queue (live items only) |
| C-P10 | Plan header: version 2.2, date 2026-11-27, "Current release 0.1.0 PoC" | Bump version/date; state the real milestone |
| C-P11 | WP-2.3 is "Not started" though its condition was evaluated (not triggered for embedders/OCR; reranker pending WP-4.8) | "Not triggered (reranker: pending WP-4.8 S6)" |
| C-P12 | WP-1.7's remaining `sdc-m` timed run duplicates WP-8.1 | Move it to WP-8.1 and close 1.7 after the D-0151 pool refresh lands |

### C-S. Specs

| ID | Contradiction | Fix |
|---|---|---|
| C-S1 | SPEC-0006: index says "40/40 implemented", header says Accepted | Header and index → Implemented (AGENTS §4 step 8) |
| C-S2 | SPEC-0014 index omits WP-7.10 (R72–R79) and lists 7.10 nowhere | Add it |
| C-S3 | SPEC-0014 R80–R86 use the status "In progress", which is not a requirement status | Open / Implemented only |
| C-S4 | Spec-named tests that do not exist although the requirement says Implemented — SPEC-0013 R23 `adr_0007_is_marked_deprecated`, R24 `lexical_search_on_a_clean_profile_with_no_assets`, R27 `no_account_or_key_prompt_in_provisioning`, R29 `no_self_update_of_app_binary`; SPEC-0002 five (`cancel_at_any_boundary_terminates_within_s4`, `config_resolves_poc_locations`, `no_session_panics_on_malformed_index_data`, `post_filter_preserves_survivor_order`, `telemetry_emits_single_delivery_stage_only`); SPEC-0003 ~16 (test-split guards: `test_eval_requires_confirmation_and_clean_tree`, `test_exposure_is_written_before_first_query`, …) | Traceability sweep: for each, find the renamed test and fix the spec table, or write the test. Add a CI inspection that every `§6.1` test name of an Implemented requirement exists |

### C-A. ADRs

| ID | Item | Fix |
|---|---|---|
| C-A1 | ADR-0041 (checkout-independent order and identity) is still **Proposed**; D-0099 tie instability depends on it | Send it to an acceptance reviewer (ADR-0029) or reject it |
| C-A2 | C-W1 status lines | see C-W1 |

### C-D. Other documents

| ID | Contradiction | Fix |
|---|---|---|
| C-D1 | `README.md` Status: "0.1.0 — runnable proof of concept… gety-embed-v0… Intel NPU (OpenVINO)"; layout: "apps/desktop holds the PoC engine until it moves to crates/ (Phase 0)"; no `crates/`, `tools/`, `bench/` | Rewrite Status and layout for the engine-first workspace |
| C-D2 | AGENTS.md §3: "seeky-{provision,eval} remain Phase 1/6 stubs" (both ~12k/8k lines); "adr/ 0001–0023"; tool list names `seeky-notices` (a binary inside `tools/seeky-publish`) and misses `dataset-fetch`, `plan-status`, `pool-drafter`, `qrels-drafter`, `seeky-release`; "Target layout after Phase 0 (do not create ahead)" is obsolete | Update §3 (allowed; only §7 is a hard stop) |
| C-D3 | AGENTS §5 / CONTRIBUTING omit `npm run theme:check`, which CI runs | Add it |
| C-D4 | Decision log: **D-0140 is used twice** (lines 333 and 349); mojibake (`ΓÇö`, `┬º`, `ΓÇª`) in the header and ~65 lines of older entries (2710–3155) | Renumber the second D-0140 by a new entry that names it (entries are never edited, so add "D-0161 — renumbers the second D-0140"); fix the encoding (byte repair is not a content edit) |
| C-D5 | Conformance audit rows still Open after their WPs closed them: **A6** (lexical-first indexing: WP-3.2/6.3 Done), **A10** (prompts are manifest-driven; the default is no longer E5), **A11** (the NPU path is gone; truncation now follows the manifest) | Close A6 with the WP-3.2 test; re-scope A10/A11 to WP-5.2 (post-1.0) or close |
| C-D6 | `CHANGELOG.md` has ~1,240 lines under Unreleased; no phase was ever versioned, the workspace is still 0.1.0 | See B3; the maintainer versions phases as they exit |
| C-D7 | `settings.backendNotes.body` (en/pt): "NPU uses the OpenVINO IR on Intel AI Boost. CPU uses the uint8 ONNX export" — both false for 1.0 (no OpenVINO IR, default graph is `published_mixed`) | Rewrite the copy (en + pt) |

---

## B. Bugs and functional gaps (code)

Each fix needs a failing test first (AGENTS §6 Tests).

| ID | Severity | Finding | Evidence | Fix |
|---|---|---|---|---|
| **B1** | **Release blocker** | **A release build cannot run semantic search.** `EngineConfig::resolve` takes `model_dir` and `ort_lib` only from debug-only env overrides; `provider_registry` then fails with "ONNX Runtime not configured; set SEEKY_ORT_LIB". Nothing maps the installed asset set to these paths (SPEC-0013-R22 Open). The committed manifest `stable.json` has the embedder and three WebGPU plugins but **no ONNX Runtime runtime asset** (SPEC-0013-R43 Open). No shell command applies the first-run default set (only `install_webgpu_pack`/`remove_webgpu_pack`). So the WebGPU pack is installable but unusable, and the embedder is never downloaded | `crates/seeky-engine/src/engine.rs:300-312, 742-744, 865-866`; `crates/seeky-provision/manifests/stable.json`; Tauri handler list in `apps/desktop/src-tauri/src/lib.rs` | WP-6.8 R43 (ORT 1.32 runtime asset per platform, recipe, manifest) + SPEC-0013 R22 (engine resolves runtime/model/PDFium by asset ID from the installed set) + first-run default-set plan/apply command and UI (ADR-0018 lexical-first; ADR-0042). Test: release-config engine reaches semantic search from an installed fixture set with no env vars |
| **B2** | High | Inline query filters never work in the app: the engine passes `QueryEnvironment::default()` (`now_ns: None`, no extensions, no roots), so `ext:`, `in:`, and pt/en relative dates stay literal text. WP-4.2 is marked Done | `crates/seeky-engine/src/engine.rs:2507, 3054`; `crates/seeky-search/src/query/mod.rs:33` | Supply clock, indexed extension set, and roots from the engine (SPEC-0010 R13–R22); engine-level test |
| B3 | Medium | Version skew: workspace and `package.json` are 0.1.0; the shell's `PROVISION_APP_VERSION` defaults to "0.6.0"; the manifest requires `minimum_app_version` 0.6.0. It works only because of the hard-coded fallback; SPEC-0015-R18 wants one version | `apps/desktop/src-tauri/src/lib.rs:292`, `Cargo.toml:9` | Decide the version scheme (plan §6 maps phases to 0.2–0.9); derive the provisioning version from `CARGO_PKG_VERSION`; log the choice |
| B4 | Medium | `tools/plan-status` treats "Cancelled" and "Deferred (post-1.0)" as unmet and prints cancelled WPs (5.8, 5.9, 6.7, 7.11) and deferred ones under "Ready now" | `python tools/plan-status/plan_status.py` | Teach the tool both values (with tests), after C-P5 |
| B5 | Medium | WP-5.10 named tests missing: `webgpu_pack_absent_leaves_cpu_sessions_unchanged`, `webgpu_registration_failure_falls_back_to_cpu`, `webgpu_no_device_falls_back_to_cpu`, `webgpu_parity_reuses_spec0005_tuple_and_tolerance`, `auto_keeps_cpu_for_query_when_webgpu_is_slower_on_batch1`, `explicit_webgpu_and_backend_webgpu_resolve_to_webgpu_with_cpu_fallback`, `webgpu_ep_options_do_not_change_precision_or_parity`, `webgpu_gate_verdict_checks_all_decision10_criteria`; WP-6.8: `webgpu_pack_notice_names_dawn_dxc`, `onnxruntime_asset_is_1_32_for_cpu_and_webgpu`, `no_second_ort_runtime_asset`, `webgpu_pack_sizes_are_reported_per_platform`; WP-7.12: `poc_cuda_and_fp16_gety_strings_are_retired`, `webgpu_refusals_and_pack_errors_have_localized_en_pt_keys`, the pack-row tests | grep of the spec §6.1 tables vs the code | Write them (hardware-free with fakes), then set the spec statuses (C-P8) |
| B6 | Medium | The NPU option is still a PoC surface in 1.0: Settings offers "NPU — Intel AI Boost · OpenVINO" (enabled only if `get_status` lists it), `Backend::Npu` maps to `Explicit(OpenVino)` although no OpenVINO EP is registered or provisioned in 1.0 (ADR-0038; native OpenVINO deleted, D-0004), and the diagnostics show an "OpenVINO IR" path row from `status.npu_model` | `apps/desktop/src/settings/providers.ts:39`, `settings/status.ts:52`, `crates/seeky-engine/src/provider.rs:178` | Decide under ADR-0038: hide NPU and the IR row in 1.0 builds (recommended), or keep it as "not available in 1.0"; log it |
| B7 | Medium | Search history is recorded nowhere in the app: the engine API exists (WP-7.10, PR #146) but no Tauri command and no UI call it | handler list in `lib.rs` | U2 |
| B8 | Low | `cargo deny` prints 55 duplicate-crate warnings (bitflags, darling, cssparser, …), mostly Tauri's tree | `cargo deny check` | Track; dedupe where a `cargo update` does it; no ban change without the maintainer |

---

## U. Unfinished work to resume (by WP)

Ordered by what unblocks the most. "Agent" items need no maintainer.

| ID | WP | What is left | Who |
|---|---|---|---|
| U0 | 1.7 / D-0151 | The `sdc-v3` dev pool review is running; when it finishes: assemble, publish, re-evaluate same-index Q1/Q2 (cross-lingual) before any routing change | Agent (owner of the run) |
| U1 | 3.8 | Slice 3 (N1c: OCR scheduling, typed outcomes, provenance, `source='ocr'` passages, R11–R15, R19–R22, R25–R28); slice 4 (N1d: `OcrPack` manifest entry + Settings switch, R6); slice 5 (N1e: Stage B/C on `dev`, O1–O4, S2/S5, confirms ADR-0049). Today scanned pages stay `ImageOnly` | Agent; slice 5 on this workstation |
| U2 | 7.10 | N3c: shell commands + History list in the Search view + Settings switch (SPEC-0014 R72–R79); the 28 named UI tests | Agent |
| U3 | 7.12 / 6.8 / 5.10 | B1, B5; the background-indexing switch (R83); byte-level progress events; R45 sizes | Agent |
| U4 | 5.11 | WebGPU gate report (parity per component, ≥ 2× indexing on `sdc-s`, S5, R6, RSS/VRAM, pack bytes) after U3 | Agent on this workstation's GPU |
| U5 | 4.8 | Q6/S6 run with the hs-rerank-1 pack; adoption ADR (or default-off confirmed); WP-2.3 only if 10-pair p95 > 1.5 s | Agent (PERF QUEUE) |
| U6 | 4.3 | S1–S6 on `sdc-m`; proptest invariants with fixed seeds; R31 (one WAL snapshot across inference) | Agent |
| U7 | 4.12 | **B3 report** with leave-one-out ablations at `sdc-m` (Phase 4 exit) — not started | Agent |
| U8 | 3.1 / 3.2 / 3.7 / 3.4 | R6/S5 throughput evidence and R13 kill-half harness (3.1); `sdc-s` reruns with the deployed embedder and full-speed S5 (3.2); deployed-model S5/R3/R4 (3.7); T1 fidelity report, PDFium in the measured path, `hybrid-cpu` re-capture, `sdc-smoke` re-baseline under ADR-0044, R16 (3.4) | Agent (after B1 for "deployed model") |
| U9 | 2.9 / 3.9 / 4.6 | Stage B/C for vector quantization (no default change pending); analyzer-routing dev rerun; BM25 k1/b tuning report — all measurements, none blocks 1.0 unless a budget fails | Agent, low priority |
| U10 | 3.5 / 8.4 | R12 fuzz budget accrues by schedule (0.84 % of 12 h so far); finish the security review record when it does | Scheduled CI |
| U11 | 8.2 | Wall-clock 72 h soak | Agent (PERF QUEUE) |
| U12 | 6.2 | Concurrency measurement | Agent |
| U13 | 7.8 | E2E WebDriver runner (`tauri-driver`, display runner) | Agent (CI) |
| U14 | H2 | Salvage `wp/7.6-code-indexing-toggle` | Agent |

## R. Not started, still on the 1.0 path

| ID | WP | Notes |
|---|---|---|
| R1 | 8.1 | `sdc-m` (1M passages) full budget run on T0/T1; ANN only if flat scans miss. Known misses to re-measure: R1 (750 MB), R4 (7.77 GB/1M index-only), Q3 (Recall@100 60.7–72.5 %) |
| R2 | 8.3 | macOS and Linux ports (watcher, OCR, packaging validation). Vision: "macOS and Linux as cross-platform targets before 1.0 GA" |
| R3 | 8.5 | Energy/battery policy (now CPU vs WebGPU; NPU deferred) |
| R4 | 9.1/9.2/9.4 | Real release run: pinned runners, Windows ARM64, R11 rebuild equality, AppImage D1 and glibc floor (maintainer decisions), size/latency report for ADR-0032 |
| R5 | 6.6 | Clean-machine validation [maintainer: VMs] |

## M. Maintainer queue (hard stops; do not act)

1. First asset publish `stable-2026.12.01` (ADR-0042, D-0146) — after B1
   adds the ORT runtime asset, the manifest changes, so publish **after** B1
   (or publish now and re-publish the new manifest).
2. Make "Smoke gate (WP-1.8)" a required check; apply `smoke-rebaseline`
   when a PR carries an ADR-authorized config-hash change.
3. Manual UI matrices: Phase 0 checks; WP-7.3, 7.4, 7.5, 7.6, 7.7, 7.9,
   7.12 (both themes × en/pt).
4. WP-9.4: AppImage D1 option; Linux glibc floor (pin 22.04 recommended).
5. WP-6.6 VMs; signing certificates and notarization (WP-9.1).
6. Allow `gh pr merge` without a prompt (Claude Code permission settings).
7. Repository setting: auto-delete merged head branches (H3).
8. The version scheme (B3) if the orchestrator's choice needs a release.

## Suggested waves for the orchestrator

- **Wave 0 (now, sequential, one session):** H1, H3, H4 text, then C-W*, C-P*,
  C-S1–S3, C-A1, C-D1–D5, C-D7 as small docs commits on `main`; B4 with
  tests. No product code.
- **Wave A (parallel worktrees, disjoint paths):**
  A1 = B1 (`crates/seeky-provision`, `crates/seeky-engine` config/capability,
  `tools/model-export/recipes/ort-*`, manifest; then shell command + Folders
  first-run UI) ·
  A2 = U1 slice 3 (`crates/seeky-engine/src/indexing/**`, OCR lane) ·
  A3 = U2 (`apps/desktop/src/search/history*`, shell history commands) ·
  A4 = B2 (`crates/seeky-engine` query environment only — coordinate with A1
  on `engine.rs`, or run after A1) ·
  A5 = B5 tests + B6 (`crates/seeky-infer/tests`, `apps/desktop/src/settings`).
- **Wave B (after A1):** U3 remainder, U1 slice 4 (OCR pack entry), U8 deployed-model
  reruns, then U4 (WebGPU gate) and U1 slice 5 on this workstation.
- **Wave C (quiet window, this workstation):** U5, U6, U7 (B3), R1 (`sdc-m`),
  U11 (72 h soak).
- **Wave D:** R2 (macOS/Linux), R3, R4 with the maintainer's M items.
