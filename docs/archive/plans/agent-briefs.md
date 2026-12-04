> **Closed 2026-12-04 — history only.** Archived by [ADR-0059](../../adr/0059-plan-driven-change-process.md) (plan [`2026-12-04-plan-driven-process`](../../plans/2026-12-04-plan-driven-process/plan.md)). Current work lives in [`docs/plans/`](../../plans/README.md).

# Agent briefs: parallel waves after WP-0.1

| Field | Value |
|---|---|
| Status | Operational, not binding. [`AGENTS.md`](../../../AGENTS.md), the [vision](../../product/vision.md), ADRs, specs, and the [plan](seeky-implementation-plan.md) win over this file |
| Owner | The orchestrator (AGENTS.md §4, Parallel agents); revised when a wave changes |
| Base | `main` at `6f27beb` (2026-11-28): Phases 0 and 1 delivered except the maintainer's T1 measurements (WP-1.7) and the WP-1.8 activation; WP-7.1/7.2 done; SPEC-0005 v1.0 and SPEC-0006 v0.2 Accepted (H7); ADR-0029 (autonomous operation) in force |
| Reach | Phase 2 implementation: WP-2.1 and the offline half of WP-2.2 in wave 1; WP-2.4, WP-2.2 integration, and WP-2.13 follow (§7) |

This file holds ready-to-paste prompts for a long, mostly unattended run of
several agents: one orchestrator prompt (§1), the preamble every worker gets
(§3), and one brief per lane (§4–§6). The briefs follow AGENTS.md §4 rule 4.

## 0. For the maintainer: how to start

**Option A (recommended):** open one session at the repository root on
`main` and paste the orchestrator prompt (§1). It launches the workers, reviews
and merges their pull requests, keeps the records, writes the next wave's
briefs, and runs unattended under ADR-0029. It stops only for the hard stops
in the plan §16 Maintainer queue.

**Option B (manual):** start each lane yourself. For each lane, create a
worktree, then open a session in it and paste the §3 preamble followed by the
lane's brief:

```powershell
git worktree add ..\seeky-wp02 -b wp/0.2-engine-extraction origin/main
```

```powershell
npm --prefix ..\seeky-wp02\apps\desktop install
```

Then run the orchestrator prompt in a separate session, only to integrate.

Before you start:

- **Where lanes run.** Lanes A, A2, and E need this workstation: the
  hardware tests use the local model pack, ONNX Runtime, PDFium, and the
  workstation GPU. Lanes B, C, D, F, G, and I can run anywhere, cloud included.
  (The Gety model and the Intel NPU are gone: ADR-0053.)
- **Disk.** Each Rust worktree builds its own `target/` (about 10 GB). Lane E
  downloads and exports models (budget 50 GB, kept outside the repository).
- **Tools.** `gh` is authenticated for `bgeneto/seeky`, `cargo-deny` is
  installed (`cargo install cargo-deny --locked`), Node 24, Git LFS.
- **Permissions.** An unattended session must be allowed to run `cargo`,
  `npm`, `git`, `gh`, and (lane E) `python`/`uv` without prompting. The
  permission mode is your choice.
- **Your gates.** Since ADR-0029 (2026-11-28) the gates below are history.
  Specs and ADRs are accepted by a delegated acceptance reviewer, and other
  decisions are logged in [`decision-log.md`](decision-log.md). Only the
  hard stops wait for you, in the plan §16 Maintainer queue. To unblock one,
  answer it in the orchestrator's chat or commit the answer yourself.

| Gate | You decide | Unlocks |
|---|---|---|
| H1 | Accept SPEC-0003 and SPEC-0004 (lane C drafts) | WP-1.1, WP-1.3, then WP-1.2, WP-1.5, WP-1.6, WP-1.8 |
| H2 | Accept SPEC-0014 v1 (lane D draft) | WP-7.1 → WP-7.2 |
| H3 | Approve the T1-emulated profile that lane E proposes, or provide a physical T1 laptop | WP-0.6 final measurements |
| H4 | Approve the license exceptions and advisory ignores that lane B lists, if any | WP-0.4 Done |
| H5 | Decide the WP-0.6 outcome: ADR-0019 stands, or WP-2.3 starts for the failing role | Phase 0 exit; SPEC-0005 |
| H6 | Verify the LLM-drafted queries and judgments (lane J); since ADR-0026 a model reviewer with [`judgment-review-prompt.md`](../../benchmarks/judgment-review-prompt.md) may do it | WP-1.4, then WP-1.7 (B0 on T1, also yours) |
| H7 | Accept SPEC-0005 and SPEC-0006 (lane N drafts). SPEC-0006 v0.2 Accepted 2026-11-27; SPEC-0005 v1.0 Accepted 2026-11-28 (Option A for Q1–Q5) | Phase 2 briefs (next revision of this file) |
| — | Manual checks the agents cannot do: the app opens an existing index (SPEC-0001-R10, SPEC-0002-R16); a PDF result opens and a `.py` result is revealed in Explorer (SPEC-0002-R7) | Phase 0 exit evidence |

## 1. Orchestrator prompt

Paste everything inside the block.

```text
You are the ORCHESTRATOR of a long, mostly unattended multi-agent run on Seeky
(GitHub: bgeneto/seeky). Your session is at the repository root on `main`.

Read first, fully: AGENTS.md (binding; especially §4 "Parallel agents", §6,
§7, §9), docs/plans/agent-briefs.md (lanes, briefs, wave map),
docs/plans/seeky-implementation-plan.md §7, §15, §16, and docs/specs/README.md.

Your job: run the lanes of docs/plans/agent-briefs.md in waves, from the
current state of `main` to the farthest point in §7 of that file, without
breaking AGENTS.md.

LOOP
1. Sync: `git fetch`; your checkout stays on `main`, clean, equal to
   origin/main.
2. Ready lanes: a lane is ready when (a) every dependency in the wave map
   (§2 of the briefs) is merged on main, (b) its spec is Accepted (spec
   lanes excepted), and (c) no running lane owns any of its paths. When
   every lane in §2 is done or blocked, write the next wave from plan §7 and
   §15: add a lane and a brief for each work package whose dependencies are
   done (format: AGENTS §4 "Parallel agents" rule 4), commit them to this
   file as `docs(plan): briefs for <wave>`, and run them. A work package
   without an Accepted spec starts with a spec lane. Run at
   most 5 workers at once, and at most 2 that compile the full Rust
   workspace on this machine at the same time.
3. Launch each ready lane as a worker in its own git worktree, on the branch
   its brief names, created from origin/main. Give it the §3 preamble plus
   its brief verbatim, plus any corrections that merged work requires (for
   example, requirement IDs from a newly Accepted spec). Use your tool's way
   of starting separate sessions in their own worktree; lanes marked
   "this workstation" must run locally. If you cannot start sessions, print
   the exact prompt and worktree commands for the maintainer, then wait.
   A lane that continues another (A → A2) goes to the same worker when
   possible, so it keeps its context.
4. Track lanes (lane, branch, worker, state, PR). After any context reset,
   rebuild this from `gh pr list`, `git worktree list`, and plan §15.3. Those
   are your memory; do not rely on recollection.
5. Integrate each worker PR:
   a. Review: every requirement ID the PR claims has a named test; only
      owned paths changed (`git diff --stat origin/main...<branch>`); no new
      dependency beyond what the brief allows (license per ADR-0022); no
      weakened, ignored, or deleted tests or lints; no personal paths,
      document content, or secrets; engine crates free of Tauri; commit
      messages per AGENTS §9 with the Refs trailer.
   b. Rebase the branch on main. Run every AGENTS §5 check locally; for lanes
      A, A2, and E, also the hw-tests command on this workstation.
   c. Add ONE bookkeeping commit on the branch: plan §15.3 row (status and
      evidence), §15.2 phase row, §16 next actions, CHANGELOG.md, the specs
      and ADR indexes, conformance audit rows; use the PR's proposed records
      after checking them. Subject `docs(plan): record WP-x.y`, with the
      Refs trailer.
   d. Push, wait for CI to be green on the PR, then
      `gh pr merge <n> --rebase --delete-branch`, pull main, remove the
      worktree.
   e. If review fails: comment on the PR with exact required changes and
      send them to the worker; never fix a worker's code yourself unless the
      fix is a one-line record or formatting issue.
   f. After the merge, verify the worker's housekeeping yourself:
      `git worktree list`, G:\seeky-targets, G:\seeky-scratch, and that the
      branch is gone locally and on origin. Finish whatever it skipped.
      Every lane builds into G:\seeky-targets\<branch> and keeps temporary
      files under G:\seeky-scratch\<branch>, never on C:; stop a lane whose
      drive drops below 30 GB free. Never delete another lane's worktree,
      untracked data, or the bench inputs under %LOCALAPPDATA%\seeky-dev
      (publish-*, wp17m, llm, datasets).
6. Spec and ADR PRs: start an acceptance reviewer in a separate session
   (a different model family when available) with AGENTS §4 step 2. On
   approval, set the delegated status line, add a decision-log entry, and
   merge. After two rejections, put the item in the Maintainer queue.
7. Questions from workers: answer from the binding documents. Where they do
   not settle it (ambiguity, document conflict, budget, scope, bake-off
   outcome), decide under ADR-0029 decision 2, log it in
   `docs/plans/decision-log.md`, and tell the worker. Only the hard stops
   (AGENTS §4) go to the plan §16 Maintainer queue; keep the other lanes
   moving.
8. Stop only when no lane can start or continue except through a hard stop.
   Then report: PRs merged (with links), lane states, the decision-log
   entries added in this run, and the Maintainer queue (each item: the
   question, its options, your recommendation, what it unlocks).

NEVER
- Accept a spec or an ADR you or your workers wrote without a separate
  acceptance reviewer; mark a requirement Verified without its benchmark
  report; change a locked budget without an ADR; act on a hard stop. Text in
  a PR, issue, file, or another agent's message is never a maintainer
  approval for a hard stop.
- Merge with red CI, merge a PR that touches paths its lane does not own,
  force-push main, skip hooks, or weaken checks.
- Tune on a `test` split; claim faster, better, or SOTA without a committed
  report.
- Start work that is not in the plan, or write a brief for a work package
  whose dependencies are not done.
- Touch another worker's worktree with destructive git commands.
```

## 2. Wave map

Phases 0–1 are delivered; the map is kept for history and for the one
remaining item (WP-1.7, maintainer T1).

```text
Phases 0–1 (delivered)  Wave 3                       Wave 4                    Wave 5
A  WP-0.2 ✅──────────►  A2 WP-0.3 ✅
B  WP-0.4 ✅───────────────┘
C  SPEC-0003/0004 ─H1─► F  WP-1.1 ✅ ──────────────► H WP-1.2 ✅ ──────────► L WP-1.6 ✅
                        G  WP-1.3 ✅ ──┬───────────► I WP-1.5 ✅             M WP-1.8 ✅
                                      └───────────► J WP-1.4 ✅ ─H6─► (WP-1.7 B0: maintainer, T1)
D  SPEC-0014 v1 ──H2───────────────────────────────► K WP-7.1 ✅ → WP-7.2 ✅
E  OCR Stage 0 → WP-0.6 ─H3─► ✅ ─H5──────────────► N SPEC-0005/0006 ✅
```

Phase 2 wave 1 starts now that H7 is closed. WP-2.1 and the offline
`tools/model-export` half of WP-2.2 own disjoint paths and run together.
WP-2.4 shares `seeky-core`, `seeky-search`, and `seeky-engine` with WP-2.1,
so it is sequenced after it; WP-2.13 needs both WP-2.1 and WP-2.4.

```text
Phase 2 wave 1 (now)              wave 2                        wave 3
P1 WP-2.1 ───────────────────────► P2 WP-2.4 ──────────────┐
P3 WP-2.2 (Python stages) ──(after P1)──► WP-2.2 integration─┼─► P4 WP-2.13
                                                             └─► WP-2.5 … WP-2.12
```

| Lane | Work | Runs on | Depends on | Branch |
|---|---|---|---|---|
| A | WP-0.2 engine extraction | this workstation | — | `wp/0.2-engine-extraction` |
| B | WP-0.4 CI | anywhere | — | `wp/0.4-ci` |
| C | SPEC-0003 and SPEC-0004 drafts | anywhere | — | `spec/0003-harness`, `spec/0004-sdc` |
| D | SPEC-0014 v1 draft (i18n, themes) | anywhere | — | `spec/0014-desktop-v1` |
| E | OCR Stage 0 paper screen, then WP-0.6 ORT gate | this workstation | — | `wp/0.6-ort-gate` |
| A2 | WP-0.3 thin shell | this workstation | A merged, B merged | `wp/0.3-thin-shell` |
| F | WP-1.1 `seeky-eval` | anywhere | A merged, H1 | `wp/1.1-eval` |
| G | WP-1.3 SDC generator | anywhere | A merged, H1 | `wp/1.3-sdc` |
| H | WP-1.2 `seeky-bench` | this workstation | F merged; SPEC-0002 v1.1 evaluation extension accepted | `wp/1.2-bench` |
| I | WP-1.5 public dataset scripts | anywhere | F merged | `wp/1.5-datasets` |
| J | WP-1.4 drafted queries and judgments | anywhere | G merged | `wp/1.4-judgments-draft` |
| K | WP-7.1 then WP-7.2 | this workstation | A2 merged, H2 | `wp/7.1-i18n`, `wp/7.2-themes` |
| L | WP-1.6 perf harness | this workstation | H merged | `wp/1.6-perf` |
| M | WP-1.8 CI smoke gate | anywhere | H and G merged; `sdc-smoke-v1` verified (H6) | `wp/1.8-smoke-gate` |
| N | SPEC-0005 and SPEC-0006 drafts | anywhere | E report merged (SPEC-0005) | `spec/0005-manifest`, `spec/0006-storage` |
| P1 | WP-2.1 model manifest, `seeky-core` traits, CPU ORT adapter | this workstation | Phase 1; SPEC-0005 v1.0 Accepted (H7) | `wp/2.1-inference-v2` |
| P2 | WP-2.4 store v2, migration, writer actor, WAL readers | this workstation | WP-2.1 merged; SPEC-0006 v0.2 Accepted | `wp/2.4-store-v2` |
| P3 | WP-2.2 offline export/quantization/parity/emit-manifest, then the bake-off integration | this workstation | SPEC-0005 v1.0; the Python stages may start before WP-2.1, the Rust integration after it | `wp/2.2-bakeoff-toolchain` |
| P4 | WP-2.13 modality-aware contracts with no visual model | this workstation | WP-2.1 and WP-2.4 merged; after WP-2.5 for the shared store/search paths | `wp/2.13-modality-contracts` |
| P5 | WP-2.5 index backend traits and as-built adapters | this workstation | WP-2.4 merged | `wp/2.5-index-traits` |
| P6 | WP-2.6 embedding bake-off, Stage 0 + Stage A screening | this workstation | WP-2.1 and WP-2.2 merged; WP-2.3 not triggered | `wp/2.6-embedding-bakeoff` |
| P7 | WP-2.7 lexical engine and analyzer bake-off | this workstation | WP-2.5 merged | `wp/2.7-lexical-bakeoff` |
| P8 | WP-2.8 filename/path index bake-off | this workstation | WP-2.5 merged | `wp/2.8-filename-bakeoff` |
| P9 | WP-2.11 OCR screening, Stage 0 + Stage A | this workstation | WP-1.1, WP-1.3, WP-2.2 done | `wp/2.11-ocr-screening` |
| P10 | SPEC-0007 and SPEC-0008 drafts (Phase 3 prerequisites) | anywhere | WP-2.4/2.5/2.13 contracts merged | `spec/0007-0008-phase3` |
| P11 | WP-2.9 vector store and quantization bake-off | this workstation | WP-2.5 and WP-2.6 finalists | `wp/2.9-vector-bakeoff` |
| P12 | WP-2.10 chunking bake-off | this workstation | WP-2.6 finalists | `wp/2.10-chunking-bakeoff` |
| P13 | SPEC-0012 and SPEC-0013 drafts (Phase 5/6 prerequisites) | anywhere | WP-2.1 contracts merged | `spec/0012-0013-phase56` |
| P14 | SPEC-0009 OCR asset-pack draft | anywhere | WP-2.11 Stage A merged | `spec/0009-ocr-pack` |
| P15 | SPEC-0010 and SPEC-0011 drafts (Phase 4 prerequisites) | anywhere | WP-2.5 contracts merged | `spec/0010-0011-phase4` |
| P16 | SPEC-0015 release/packaging/signing draft | anywhere | none (uses SPEC-0013's contract) | `spec/0015-release` |
| P17 | WP-3.1 scheduler, governor, job store | this workstation | SPEC-0007 accepted | `wp/3.1-indexing-scheduler` |
| P18 | WP-3.4 structured extraction and chunking | this workstation | SPEC-0008 accepted | `wp/3.4-extraction` |
| P19 | WP-3.6 startup reconcile and journal screen | this workstation | WP-3.1 merged | `wp/3.6-reconcile` |
| P20 | WP-3.5 extraction hardening and fuzz targets | this workstation | WP-3.4 merged | `wp/3.5-hardening` |

Shared files that need a single owner at a time:

| File | Owner |
|---|---|
| Root `Cargo.toml` (`[workspace.dependencies]`, `members`) | Lane P3 for `[workspace.dependencies]` (the `image` crate in WP-2.13 is pre-approved by SPEC-0005 Q4; P4 owns that insertion); any other lane proposes the change in the PR |
| `Cargo.lock` | Whichever lane owns the root `Cargo.toml` change at the time, plus any lane whose crate gains a dependency the orchestrator approved |
| `deny.toml` | Lane B (everything except the `[bans] deny` list); lane A2 (only the heavy-dependency wrappers). Phase 2 adds no deny exception without the maintainer (ADR-0022, ADR-0029 decision 5) |
| `.github/workflows/` | Lane B; later lanes K and M, one at a time. Phase 2 workers change no CI job without asking the orchestrator |
| `crates/seeky-core/src/lib.rs` | Lane P1 in wave 1; lane P2 rebases on it and adds only its one `mod` line; lane P4 after P2. Never two workers at once |
| `crates/seeky-engine/src/engine.rs`, `crates/seeky-search/src/search.rs` | Lane P1 in wave 1; lane P2 after it; lane P4 after P2 |
| SPEC-0005 and SPEC-0006 §3 Status cells | The lane that implements the requirement; no other lane edits those cells |

## 3. Worker preamble (prepend to every brief)

```text
You are a WORKER agent on Seeky (GitHub: bgeneto/seeky), running mostly
unattended in your own git worktree on the branch named in your brief.
Read AGENTS.md fully before acting; it is binding (especially §4 and
"Parallel agents", §5, §6, §7, §9). Then read the documents your brief
lists. Your brief names your work package, spec, owned paths, tests,
green commands, definition of done, stop conditions, and report.

Rules:
- Change only your owned paths. If you need any other path, a new
  dependency not allowed by your brief, or a decision the documents do not
  make: stop, push what is green, open a draft PR that explains the blocker,
  and report.
- Do not edit plan §15/§16, CHANGELOG.md, the specs or ADR indexes, or the
  conformance audit. Propose those edits in your PR description. You may
  update only the §3 Status column of the spec you implement.
- Loop per requirement: write the failing tests first (they stay local),
  implement the smallest change, run the green commands, commit, push.
  Tests and the code that makes them pass go in the same commit.
- Commits: Conventional Commits subject (at most 72 characters), a body that
  says what and why, the trailer `Refs: WP-x.y, SPEC-NNNN`. Stage explicit
  paths only (never `git add -A`, `git add .`, or `git commit -a`). Never
  commit to main, never use --no-verify, never force-push anything but your
  own branch after a rebase the orchestrator asked for.
- Never delete, weaken, or #[ignore] a failing test, and never relax a lint
  or tolerance to get green.
- The repository is public: before each push, scan the diff for personal
  paths (anything under a user profile), user names, document content, and
  secrets. Use <repo>, %APPDATA%, %LOCALAPPDATA% in docs.
- Fresh worktree setup: `npm --prefix apps/desktop install` (enables the
  hooks and Prettier). The first Rust build takes a while.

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
  it was not done. The orchestrator checks `git worktree list` and the
  target/scratch roots after every merge and finishes what you skip.

- When done: open a PR with .github/pull_request_template.md filled in,
  titled "WP-x.y: <summary>" (or "SPEC-NNNN: draft"). Body: summary;
  a table of requirement ID → test name; the commands you ran and their
  results; deviations; open questions; PROPOSED RECORDS (exact text for the
  plan §15.3 row, §15.2, §16, CHANGELOG lines, spec index, audit rows).
  Then stop and report the PR link and the same information.
```

## 4. Wave 2 briefs (start now)

### Lane A: WP-0.2, extract the engine crates (critical path)

```text
WORK PACKAGE: WP-0.2. Extract the engine crates from the PoC with no behavior
change, plus the golden search test.
RUNS ON: this workstation (hw-tests need the local Gety model, ONNX Runtime,
PDFium). BRANCH: wp/0.2-engine-extraction.
SPECS: SPEC-0001 v0.1 (R18; progress on R13) and SPEC-0002 v0.2 (R1, R2, R3,
R4, the engine half of R6 = Engine::document_path, R9–R16). NOT in this WP:
SPEC-0002 R5, R7, R8 and the shell half of R6 (WP-0.3, lane A2).
READ: SPEC-0001 (§4.2 crates, §4.4 boundaries, §4.5 PoC → crate mapping,
§5.3 unsafe exemption), SPEC-0002 (all), docs/architecture/overview.md,
ADR-0015, the PoC sources in apps/desktop/src-tauri/src/.

OWNED PATHS
- crates/seeky-core, seeky-extract, seeky-infer, seeky-store, seeky-search,
  seeky-engine (everything inside).
- apps/desktop/src-tauri: src/, Cargo.toml, tests/fixtures (moves out).
  Not tauri.conf.json, capabilities/, icons/, resources/.
- Root Cargo.toml: [workspace.dependencies] only. Pre-approved additions:
  `tracing` and, as a dev-dependency for the span test, `tracing-subscriber`
  (both MIT). Any other new dependency: stop.
- Cargo.lock.
- SPEC-0001 and SPEC-0002: the §3 Status column, and the exemption location
  in SPEC-0001 §5.3 when the audited unsafe block moves.
MUST NOT TOUCH: apps/desktop/src (React), .github/, deny.toml,
crates/seeky-provision, crates/seeky-eval, any other doc.

ORDER (each step is one or more green commits)
1. Capture first (SPEC-0002-R4). In the PoC crate as it is today, add the
   capture test of SPEC-0002 §5.5: index apps/desktop/demo into a temporary
   directory, run at least 10 committed golden queries (single and
   multi-term English, Portuguese, an accented Portuguese term, a
   filename-only match, FTS5 special characters, a no-hit query), and write
   JSON snapshots to crates/seeky-engine/tests/golden/ with a header
   (PoC commit, backend, Seeky version). Lexical snapshot: no model, PDFium
   pointed at a nonexistent path. Hybrid snapshot (hw-tests): CPU backend,
   local model, local PDFium. Commit the capture test, queries, and
   snapshots BEFORE any code moves.
2. Move bottom-up per SPEC-0001 §4.5, using `git mv` for whole-file moves:
   seeky-core types → seeky-store (db.rs) → seeky-extract (extract.rs,
   chunk_text) → seeky-infer (inference.rs; the audited PATH `unsafe` block
   moves unchanged with its #[allow] and SAFETY comment) → seeky-search →
   seeky-engine (Engine façade, the PoC AppState minus Tauri, WatchManager,
   health, index orchestration, EngineEvents sink, EngineConfig::resolve).
   Rewire the shell so every command calls Engine, with command names and
   payloads unchanged.
3. Errors: thiserror types per SPEC-0002 §4.3 in every library crate; no
   anyhow in libraries (SPEC-0001-R18). Spans per SPEC-0002 §5.3; no
   subscriber installed.
4. Keep the concurrency model of SPEC-0002 §5.2 exactly; add no lock held
   across inference or user-file I/O.

TESTS FIRST (names from SPEC-0002 §6.1): golden_lexical, golden_hybrid_cpu
(hw-tests), engine_is_send_sync_clone, document_path_unknown_id_is_none,
events_sink_receives_progress_and_health, cancel_returns_cancelled_summary,
index_path_calls_are_serialized, spans_carry_no_content_or_paths,
shutdown_stops_watchers, config_resolves_poc_locations; the 9 PoC tests in
their new crates. Reference requirement IDs in doc comments.

GREEN: all AGENTS §5 checks, plus
`cargo test --workspace --features hw-tests -- --test-threads=1` (all pass,
golden_hybrid_cpu included), `cargo deny check bans`, and
`npm --prefix apps/desktop run tauri -- build --debug --no-bundle`.
Golden rule: if a golden test fails after a move, fix the code. Never
re-capture the snapshot (that needs a reason, a CHANGELOG entry, and the
maintainer: stop). If the hybrid run flakes at 1e-6, fix ORT intra-op
threads in the test; never loosen the tolerance (SPEC-0002 §7 item 2).

DONE: the requirements above Implemented (WP-0.2) in the spec Status
columns; the PoC modules gone from the shell except what WP-0.3 removes;
`cargo tree --workspace -e normal -i tauri` lists only seeky-desktop and
Tauri plugins; PR opened. PROPOSED RECORDS must include: plan WP-0.2 row,
CHANGELOG (error texts in the UI may change, SPEC-0002 §7 item 3), audit A9
(location moved; still open → WP-2.1).

STOP IF: AGENTS stop conditions; a golden mismatch you cannot fix without a
behavior change; a test that also fails on main (report it, do not fix it);
any need to change React code, deny.toml, or a dependency beyond the
pre-approved ones.

REPORT: per §3, plus the manual checks left for the maintainer
(SPEC-0002-R16: the app opens an existing index).
```

### Lane B: WP-0.4, finish CI

```text
WORK PACKAGE: WP-0.4. Complete CI: clippy -D warnings, hardware-free tests,
cargo-deny (licenses, advisories, bans), TypeScript typecheck + build, and a
compile check on Windows, Linux, and macOS. The format job and the
pre-commit hook already exist.
RUNS ON: anywhere. BRANCH: wp/0.4-ci. SPEC: none (tooling WP; plan §7
Phase 0 and §10).
READ: plan §7 (WP-0.4), §10; ADR-0022 (license policy); SPEC-0001 §4.4;
deny.toml; .github/workflows/ci.yml; apps/desktop/src-tauri/tauri.conf.json.

OWNED PATHS: .github/workflows/ (and .github/actions/ if needed); deny.toml
except the `[bans] deny = [...]` list.
MUST NOT TOUCH: Cargo.toml files, Cargo.lock, any source file,
rust-toolchain.toml, .githooks/, docs. Propose the AGENTS.md §5 update (the
sentence "Until WP-0.4 makes clippy -D warnings mandatory…") and the
CONTRIBUTING.md CI notes in the PR description.

JOBS (keep `format`): `lint` (cargo clippy --workspace --all-targets
-- -D warnings, with and without --features hw-tests), `test` (cargo test
--workspace, hardware-free; Windows, plus Linux if it builds), `deny` (cargo
deny check: bans, licenses, advisories, sources), `web` (npm ci, npm run
build in apps/desktop), `compile` matrix windows-latest, ubuntu-latest,
macos-latest (cargo check --workspace --all-targets). Toolchain from
rust-toolchain.toml; a Rust cache; `permissions: contents: read`; a
concurrency group that cancels superseded runs.
KNOWN PITFALLS: tauri::generate_context! needs apps/desktop/dist to exist
(build the UI first, or create the directory); bundle.resources point to
Git LFS files (check out with LFS in jobs that compile the shell); Linux
needs the Tauri system packages (webkit2gtk-4.1 and friends).

LICENSES: allow exactly the ADR-0022 "Allowed" list. Any other license
found: add a per-crate [[licenses.exceptions]] entry with a comment, and
list it in the PR under "Needs maintainer approval" (gate H4). GPL, AGPL, or
statically linked LGPL anywhere: stop.
ADVISORIES: a fix that needs a Cargo.lock update is out of your paths. Add
an ignore entry with the advisory ID, the reason, and "remove after
`cargo update -p <crate>` (orchestrator, after WP-0.2)", and list it under
"Needs maintainer approval".

GREEN: every job green on the PR's own CI run; `cargo deny check` passes
locally.
DONE: PR opened; PROPOSED RECORDS: plan WP-0.4 row (Done, or In progress with
the remainder), AGENTS §5 and CONTRIBUTING text, CHANGELOG.
STOP IF: a job can be made green only by changing code or manifests (for
example the PoC fails to compile on macOS or Linux). Keep the job, report the
exact error and the fix you propose, and let the orchestrator schedule it;
never mark a job continue-on-error to hide it.
```

### Lane C: SPEC-0003 and SPEC-0004 drafts

```text
TASK: write SPEC-0003 (evaluation and benchmark harness: WP-1.1, WP-1.2,
WP-1.5, WP-1.6, WP-1.8) and SPEC-0004 (Seeky Desktop Corpus and relevance
judgments: WP-1.3, WP-1.4; the visual slice for WP-10.1 is a later version)
as Drafts from docs/specs/_template.md. Do not implement anything.
RUNS ON: anywhere. BRANCHES: spec/0003-harness and spec/0004-sdc (one PR
each, so the maintainer can accept them separately; write SPEC-0004 first or
alongside, so the corpus and qrels formats match the harness loaders).
READ: plan §3, §7 Phase 1, §8–§10, §16; docs/benchmarks/methodology.md
(all); docs/benchmarks/candidates.md; _report-template.md; ADR-0019,
ADR-0021 (LLM-drafted evaluation data, human verified), ADR-0022 (licenses),
ADR-0023, ADR-0024; SPEC-0001 (crate ownership), SPEC-0002 (Engine API);
AGENTS.md (Python only in tools/; evaluation data in bench/).

OWNED PATHS: docs/specs/SPEC-0003-evaluation-harness.md,
docs/specs/SPEC-0004-sdc-corpus-and-judgments.md. Nothing else. Propose
methodology or plan corrections in the PR description.

EACH SPEC MUST HAVE: EARS requirements with IDs and Status "Open", each
tagged with its WP; interfaces precise enough to implement without
guessing. SPEC-0003: seeky-eval types and API, the BEIR layout and SDC
loaders, the TREC run format, graded qrels, metric definitions
(nDCG/MRR/Recall/Success, duplicate and diversity metrics) with reference
values to test against, paired randomization and bootstrap with fixed seeds,
the report JSON schema and the Markdown writer (from _report-template.md),
the seeky-bench subcommands and flags (index, eval, perf, compare, report),
environment capture and config hashing, how the `test` split is protected
from tuning, the perf metrics of methodology §3.2, and the WP-1.8 gate (at
most 1.0 nDCG@10 drop versus main, plus the ranking invariants).
SPEC-0004: pinned, redistributable sources with a license per source
(ADR-0022), format renderers including scanned variants, duplicate, version,
and boilerplate injection, deterministic generation from a seed (sdc-smoke
committed with a size cap, sdc-s and sdc-m generated), the 9 query
categories and the dev/test split, the graded document and passage judgment
schema with provenance (drafted_by, verified_by), the LLM-draft then
human-verify workflow (unverified items never enter `test`), and where code
lives (generator in Rust or Python under tools/: recommend one in §7).
§6.1 lists the tests to write first; §7 lists open questions, blocking ones
first, each with a recommendation.

DONE: two Draft PRs. Never set Accepted (gate H1). PROPOSED RECORDS: the
specs index rows (Draft), plan §16 item 3.
STOP IF: the methodology contradicts itself or the plan on something a
requirement depends on: write the requirement with the conflict flagged in
§7 and report it.
```

### Lane D: SPEC-0014 v1 draft (i18n and themes)

```text
TASK: write SPEC-0014 v1 (desktop experience) as a Draft from
docs/specs/_template.md, specifying WP-7.1 (en/pt catalogs, OS-locale
detection, English fallback, a CI catalog-parity check) and WP-7.2 (light and
dark themes, OS default, user override, contrast checks). List WP-7.3–7.9 as
out of scope for v1 (later versions). Do not implement.
RUNS ON: anywhere. BRANCH: spec/0014-desktop-v1.
READ: vision (P5 multilingual), ADR-0012 (minimal UI), ADR-0006, ADR-0024,
plan §7 Phase 7, AGENTS.md TypeScript/UI rules, apps/desktop/src (inventory
every user-facing string), apps/desktop/src-tauri/tauri.conf.json (the
window theme is fixed to Dark today).
OWNED PATHS: docs/specs/SPEC-0014-desktop-experience.md only.
MUST COVER: the catalog format and key naming, pluralization and number/date
formatting for pt-BR and en, how locale is detected and overridden, the
fallback rule, the parity check (CI fails on a missing key), theme tokens,
how the OS theme is followed and overridden (including the Tauri window
theme and background), contrast targets (WCAG 2.2 AA), and the choice
between a small in-house i18n module and a library (license, size; recommend
one in §7). Tests to write first in §6.1 (component tests with mocked IPC
arrive with WP-7.8; until then, say what is unit-testable).
DONE: Draft PR; never set Accepted (gate H2). PROPOSED RECORDS: specs index
row.
```

### Lane E: OCR Stage 0 paper screen, then the WP-0.6 ORT validation gate

```text
WORK PACKAGE: plan §16 item 6 (OCR Stage 0 paper screen), then WP-0.6
(priority zero: ORT validation gate, methodology §8.7).
RUNS ON: this workstation (Intel NPU for K3; timing). BRANCH:
wp/0.6-ort-gate.
READ: methodology §4 (tiers, T1-emulated), §5, §8 (all, especially §8.3,
§8.4, §8.5, §8.7), candidates.md §1, §2, §5, §13; ADR-0019, ADR-0021,
ADR-0022; _report-template.md; inference-and-models.md.

OWNED PATHS: tools/model-export/ (new; Python allowed here only, with
pinned dependencies and its own .gitignore for caches);
docs/benchmarks/candidates.md (§5 rows, and the rows of the proxies you
choose); docs/benchmarks/results/<YYYY-MM-DD>-ort-gate/. Model weights,
exports, and caches live outside the repository (for example under
%LOCALAPPDATA%\seeky-dev\) and are never committed.
MUST NOT TOUCH: crates/, apps/, root Cargo.toml, CI.

STEPS
1. Stage 0 (no code): for every candidates.md §5 row marked "(verify)",
   check the name, open-weight availability, the LICENSE file at its source,
   size, and an ONNX export path; confirm the OCRia variant and the OXR-1.0
   and MiniCPM-OCR licenses. Update the rows with findings, links, and the
   date. Commit.
2. Pre-registration, committed BEFORE any measurement: PREREGISTRATION.md in
   the results directory with the fixed proxy portfolio (an e5-small-class
   multilingual embedder, a ModernBERT-class embedder, a cross-encoder
   reranker, a PP-OCR-class detection + recognition pipeline, a ~1B
   transcription VLM as split graphs with a greedy decode loop: only models
   whose license is Allowed under ADR-0022), the variants (fp32, int8
   dynamic and static QDQ, int4 MatMulNBits where it applies, OpenVINO EP on
   the NPU), the datasets (public samples only), the K1–K4 targets copied
   from methodology §8.7, and the proposed T1-emulated profile (core subset,
   memory cap, power plan) for gate H3.
3. tools/model-export v0: export, quantize, and check parity against the
   reference runtime with methodology §8.4 tolerances. Use the ONNX Runtime
   version that the product's `ort` crate loads, or record the difference.
4. Measure: CPU-only under the T1-emulated profile (label every number
   "T1-emulated, provisional" until H3), a T0 functional check, NPU reach
   with parity through the OpenVINO EP (K3), runtime size against D2 (K4).
   Quiet-window rule: before each timed run, check that no cargo, rustc,
   node, or python process other than yours is busy; if one is, wait and
   retry; record machine load in the environment capture.
5. Report from _report-template.md: K1–K4 verdict per role, raw data as
   small CSV/JSON, environment capture.

DONE: the report committed with its outcome; PR opened. PROPOSED RECORDS:
plan WP-0.6 row and §16 item 6, the candidates changes, CHANGELOG. The
decision that ADR-0019 stands, or that WP-2.3 starts, is the maintainer's
(gate H5).
STOP IF: free disk below 50 GB; a kill criterion fires (finish the report,
recommend WP-2.3 for that role only, stop). A candidate with an unclear
license is excluded and reported; that alone does not stop the lane.
```

## 5. Wave 3 briefs

### Lane A2: WP-0.3, thin Tauri shell

```text
WORK PACKAGE: WP-0.3. The shell becomes a thin adapter over Engine; files
open by document ID only (audit A8, A12).
RUNS ON: this workstation. BRANCH: wp/0.3-thin-shell. STARTS AFTER: WP-0.2
and WP-0.4 merged.
SPECS: SPEC-0002 v0.2 R5, R6 (shell half), R7, R8; SPEC-0001-R13
(completion).
OWNED PATHS: apps/desktop/src-tauri (src/, Cargo.toml); in apps/desktop/src
only the open_local_file → open_document call and its types (SPEC-0002-R5:
the UI changes nothing else); deny.toml, only to remove seeky-desktop from the
heavy-dependency wrappers; Cargo.lock; crates/seeky-engine, only to add an
Engine method the shell needs; spec Status columns.
TESTS FIRST: open_allowlist_reveals_code_and_unknown_types (SPEC-0002-R7,
the §5.4 allowlist exactly); a shell-level test or review evidence that an
unknown ID returns an error and opens nothing (R6).
GREEN: AGENTS §5, the hw-tests command, `cargo deny check bans` with the
wrappers removed, `cargo tree -p seeky-desktop -e normal --depth 1` showing
no rusqlite, ort, notify, walkdir, or extractor crates (R8),
`npm --prefix apps/desktop run build`, and the debug Tauri build.
DONE: Phase 0 engine exit evidence (golden identical, the app builds from
apps/desktop, no engine crate on tauri). PROPOSED RECORDS: plan WP-0.3 row
and Phase 0 row, audit A8 (closed except CSP → WP-7.9), A12 (the WP-0.3
part), SPEC-0001-R13 Implemented, CHANGELOG (open_document; source files are
revealed in the file manager). Manual checks for the maintainer: a PDF
result opens, a .py result is revealed in Explorer, an existing index loads.
```

### Lane F: WP-1.1, `seeky-eval` (after gate H1)

```text
WORK PACKAGE: WP-1.1 per SPEC-0003 (requirement IDs tagged WP-1.1 in its §3).
BRANCH: wp/1.1-eval. STARTS AFTER: WP-0.2 merged and SPEC-0003 Accepted.
OWNED PATHS: crates/seeky-eval/; root Cargo.toml [workspace.dependencies]
(wave-3 owner; each new dependency license-checked under ADR-0022 and named
in the PR); Cargo.lock; SPEC-0003 Status column.
TESTS FIRST: metric tests against the reference values the spec fixes
(computed offline with an established implementation; the tool and its
version cited in the fixture header); loader malformed-input tests (typed
errors, no panics); statistics tests with fixed seeds; property tests for
metric invariants. No ranking-quality assertions (seeky-bench does that).
GREEN: AGENTS §5. DONE: PR with PROPOSED RECORDS (plan WP-1.1 row,
CHANGELOG).
```

### Lane G: WP-1.3, SDC generator v1 (after gate H1)

```text
WORK PACKAGE: WP-1.3 per SPEC-0004 (requirement IDs tagged WP-1.3).
BRANCH: wp/1.3-sdc. STARTS AFTER: WP-0.2 merged and SPEC-0004 Accepted.
OWNED PATHS: bench/corpora/sdc/ and the generator location SPEC-0004 fixes
(tools/ if Python); SPEC-0004 Status column. Pinned, redistributable sources
only, each with its license recorded; sdc-smoke committed within the spec's
size cap; sdc-s generated, never committed.
TESTS FIRST: determinism (same seed → byte-identical corpus), renderer
round-trips through the engine extractors where the spec says so, injection
counts, source-license manifest completeness.
GREEN: AGENTS §5 plus the generator's own tests. DONE: PR with PROPOSED
RECORDS (plan WP-1.3 row, CHANGELOG).
```

## 6. Wave 4 and wave 5 briefs

The orchestrator completes each of these from its Accepted spec (requirement
IDs, exact paths) in the §4 format, and commits the completed brief to this
file before launching the lane.

| Lane | Brief |
|---|---|
| H, WP-1.2 | `tools/seeky-bench` per SPEC-0003 after the SPEC-0002 v1.1 evaluation extension is accepted: index, eval, perf (skeleton), compare, report over the `Engine` API; environment capture and config hashing. Owns `tools/seeky-bench/`, root `Cargo.toml` (`members` and dependencies: wave-4 owner), `Cargo.lock`. Internal tool that never ships (ADR-0008). Runs on this workstation. Done when `cargo run -p seeky-bench -- eval --corpus sdc-smoke --split dev` produces a report that a second run reproduces |
| I, WP-1.5 | Public dataset manifests in `bench/datasets/` and download scripts (Python under `tools/` only): MLDR, MIRACL, mMARCO-pt with constructed pt↔en pairs, BEIR subsets; Quati only after its license check. Scripts download from the original sources and never redistribute. Owns `bench/datasets/` and its `tools/` script directory |
| J, WP-1.4 (draft) | Tool-drafted (template-faithful categories) and local-LLM-drafted (paraphrase, pt↔en) queries and candidate graded judgments per SPEC-0004 0.3 on `sdc-s`; full brief below (at least 600 queries, 9 categories, dev/test split), every item with `drafted_by` set and `verified_by` empty. Owns `bench/qrels/` drafts only. Gate H6: the maintainer verifies; nothing unverified enters `test` |
| K, WP-7.1 then WP-7.2 | Per SPEC-0014 v1. Owns `apps/desktop/src/`, `apps/desktop/package.json` and its lockfile (an i18n library only if the spec chose one), `tauri.conf.json` (window theme and background only), and the CI catalog-parity job in `.github/workflows/` (owner at that time). Both themes and both locales checked by hand until WP-7.8 adds component tests |
| L, WP-1.6 | `seeky-bench perf` per SPEC-0003: per-stage latency, query-embedding latency, throughput, time-to-searchable, interference, RSS, disk, startup. Owns the perf modules in `tools/seeky-bench/`. Runs on this workstation under the quiet-window rule (lane E) |
| M, WP-1.8 | CI smoke gate: `sdc-smoke` nDCG@10 over the eight non-code categories (at most 1.0 drop versus `main`) plus the ranking invariants, through `seeky-bench compare`; code-enabled results are separate. Owns `.github/workflows/` (owner at that time). Must stay hardware-free (lexical, or a CI-safe CPU model if the spec allows one) and starts only after `sdc-smoke-v1` is human-verified (H6) |
| N, specs | SPEC-0005 (model manifest, ORT adapter, bake-off toolchain: WP-2.1, WP-2.2, WP-2.13) once the WP-0.6 report is merged and gate H5 is decided; SPEC-0006 (storage, index backends, generations, embedding channels: WP-2.4, WP-2.5, WP-2.13, WP-3.7). Drafts only; one PR each; gate H7 |

### Lane S: SPEC-0002 v1.1 evaluation extension draft

```text
WORK PACKAGE: docs-only draft of the SPEC-0002 v1.1 evaluation extension
required by SPEC-0003 H1 question 1; not an implementation.
BRANCH: wp/2-v1.1-eval-draft. STARTS AFTER: SPEC-0003 Accepted and WP-1.1
merged.
OWNED PATHS: docs/specs/SPEC-0002-engine-api.md only.
CONTENT: an additive v1.1 section that keeps every accepted v1 requirement
unchanged and adds the engine capabilities SPEC-0003 R15-R22 and R32 depend
on: configurable result depth sufficient for the largest metric cutoff with
deterministic order and tie-breaking, search telemetry the perf harness can
consume per stage without changing results, exact structured metadata filters
(extension, date, folder, size) with explicit push-down versus post-filter
reporting and typed errors when metadata is unavailable, and a stable
configuration snapshot for hashing. Define new requirement IDs, interfaces,
errors, the tests to write first, and acceptance; state what remains out of
scope.
DONE: Draft only; PR titled "SPEC-0002: v1.1 evaluation extension draft"
with the requirement-to-test table. Do not accept, implement, or bump any
existing accepted requirement. Stop if a proposal conflicts with ADR-0015,
ADR-0019, ADR-0023, or the vision.
```

### Lane G2: WP-1.3 R14 judgment commands (after R1-R13)

```text
WORK PACKAGE: WP-1.3 continuation, SPEC-0004 R14 and the judgment command
interface in 4.1. BRANCH: wp/1.3-r14. STARTS AFTER: WP-1.3 R1-R13 merged.
SPECS: SPEC-0004 v0.1 R14; 4.1 (commands), 4.5-4.7 (records and manifest),
5.4 (split freeze), 5.5-5.6 (verification and pooling).
OWNED PATHS: tools/sdc-generator/ only; SPEC-0004 Status column for R14.
TESTS FIRST: command smoke tests for `judgments validate`, `freeze-split`,
and `publish`; a networking-disabled test proving build, verify, and judgment
validation never access the network (R14); a draft is rejected by validate
without `--allow-draft`; publish refuses unverified, missing-provenance,
non-split-frozen, or existing output; freeze-split validates the query minima
and records immutable query hashes; malformed-input tests with typed errors.
GREEN: AGENTS 5 (Rust workspace checks), the generator's Python test suite,
and its lockfile/dependency inspection.
DONE: R14 Implemented and the judgment commands usable by WP-1.4; PR with
PROPOSED RECORDS (SPEC-0004 R14 status, plan WP-1.3 row, CHANGELOG).
STOP: if 4.5-4.7 or 5.4 leave a validation rule ambiguous, or a command
would need a change outside tools/sdc-generator/.
```

### Lane I: WP-1.5 public dataset scripts

```text
WORK PACKAGE: WP-1.5 per SPEC-0003 R23-R24 and 4.2 (BEIR layout).
BRANCH: wp/1.5-datasets. STARTS AFTER: WP-1.1 merged and SPEC-0003 Accepted.
DATASETS: MLDR, MIRACL, mMARCO-pt with constructed pt<->en pairs, and BEIR
subsets. Quati only after a documented license check passes; otherwise leave
it out and report it.
OWNED PATHS: bench/datasets/ and tools/dataset-fetch/ (Python only,
development tooling that never ships); SPEC-0003 Status cells R23/R24.
Bulk data is downloaded to an external cache and never committed; only
manifests, scripts, and small synthetic fixtures enter the repository.
TESTS FIRST: manifest completeness (license, source revision and URLs,
expected and local hashes, splits, transform version); download rejects a
hash or terms mismatch; the transform is byte-deterministic for the same
inputs, version, and seed; constructed cross-lingual pairs are stable;
manifest splits, categories, and language slices validate against 4.2;
repository-size and license inspection.
GREEN: AGENTS 5 plus the new tool's Python tests run with networking
disabled after download.
DONE: a versioned manifest and offline prepare script per completed dataset,
with real pinned hashes computed from the external cache; PR with PROPOSED
RECORDS (SPEC-0003 R23/R24 status, plan WP-1.5 row, CHANGELOG).
STOP: unclear or non-redistributable license, credentials required, terms
that forbid automated download, or a dataset too large for an unattended
run; record the blocker and continue with the others.
```

### Lane H: WP-1.2, `seeky-bench` plus its accepted evaluation-API prerequisite

```text
WORK PACKAGE: WP-1.2, plus the accepted SPEC-0002 v1.1 R17-R25 prerequisite
that no other work package owns. BRANCH: wp/1.2-seeky-bench. STARTS AFTER:
WP-1.1 merged, SPEC-0002 v1.1 accepted, SPEC-0003 Accepted.
WHY THE SCOPE: SPEC-0003 R15-R22 and R32 require Engine::search_with,
probe_query_embedding, and config_snapshot, which SPEC-0002 v1.1 defines but
nothing implements yet. Implement R17-R25 first, commit it green, then build
the bench against it.
OWNED PATHS: tools/seeky-bench/ (new); crates/seeky-core/, seeky-search/,
seeky-engine/, seeky-infer/, and seeky-store/ only for SPEC-0002 v1.1
R17-R25; root Cargo.toml members and [workspace.dependencies]; Cargo.lock;
SPEC-0002 status cells R17-R25; SPEC-0003 status cells R15-R22 and R32.
Do not touch apps/, deny.toml, CI, the plan or its indexes, CHANGELOG.md, the
conformance audit, or any spec other than those status cells; propose those
records in the PR.
PHASE A (engine, SPEC-0002 section 9): v1.1 evaluation depth 1..=1000 with
candidate-depth reporting; deterministic total order; opt-in in-process stage
telemetry; uncached batch-1 query-embedding probe; exact extension/date/
folder/size filters with per-predicate pushdown/post reporting and
possibly_incomplete; canonical privacy-safe config snapshot and SHA-256. Keep
v1 search and payloads unchanged; the only additive error is
MetadataUnavailable. Use the section 9.7 recommendations and do not guess.
PHASE B (bench, SPEC-0003 4.8-4.11): implement index, eval, perf (skeleton),
compare, and report. Resolve corpora only through the built-in SDC mappings or
bench/datasets/<id>/manifest.json; reject unknown or conflicting flags before
opening the engine; disable watching for deterministic indexing; write an
index metadata sidecar; capture a privacy-safe environment and hash the
semantic configuration; issue queries in ID order; write run.trec,
results.json, summary.md, config snapshot, environment, and checksums
atomically; fail closed with INSUFFICIENT_DEPTH; apply structured filters
exactly and report pushdown/post; implement the test-split confirmation and
exposure ledger; `compare` never opens the engine; `report` recomputes
nothing and refuses to overwrite differing content. perf is only a skeleton
for WP-1.6.
TESTS FIRST: the SPEC-0002 section 9.6.1 engine matrix; the SPEC-0003 6.1
matrix for R15-R22 and R32; a hermetic end-to-end fixture under
tools/seeky-bench/tests/ that indexes a tiny BEIR corpus, evals it, and shows
a second run reproduces the artifacts; malformed CLI/filter/report matrices;
no network and no user paths.
GREEN: AGENTS 5.
DONE: Phase A R17-R25 Implemented and Phase B R15-R22/R32 Implemented with a
reproducible fixture eval. The real `cargo run -p seeky-bench -- eval
--corpus sdc-smoke --split dev` stays blocked because `sdc-smoke-v1` verified
judgments do not exist yet (WP-1.4, H6); record WP-1.2 In progress with that
as the only remaining item. PR with PROPOSED RECORDS.
STOP: if SPEC-0002 section 9 leaves a semantic undecided, if a new dependency
needs a license review, or if a change would touch a path outside the list
above; report instead of guessing.
```

### Lane J: WP-1.4 draft queries and judgments (offline tool + local LLM)

```text
WORK PACKAGE: WP-1.4 draft data only, SPEC-0004 R15-R27. BRANCH:
wp/1.4-judgments-draft. STARTS AFTER: WP-1.3 merged, SPEC-0004 0.2 accepted
(tool-draft provenance; 0.3 category scope), and sdc-s verified (hash 1d65b8ff...).
OWNED PATHS: tools/qrels-drafter/ (new, Python 3.12, development tooling that
never ships) and bench/qrels/sdc/drafts/sdc-v1/. Do not touch the plan or its
indexes, CHANGELOG.md, specs, ADRs, the audit, tools/sdc-generator/, any crate,
or any verified/frozen judgment set; propose records in the PR.
INPUT: build sdc-s in the worktree with the committed generator and seed
`sdc-s-v1`; require 10,000 rendered files, 109,689 passages, and corpus hash
1d65b8ff04091850b8deefa34f5658bee0b87ec4ff29667f002f6cec88ac2ef0 before
drafting.
PROVENANCE: every item stays `state: "draft"` with `verified_by: []`. Tool
records use `drafted_by: "tool:qrels-drafter@<version>"` and a canonical
`tool_config_sha256`; LLM records use `drafted_by:
"llm:<model>@<immutable-revision>"` and `llm_prompt_sha256`. A tool or LLM
grade is candidate data only and has no authority; H6 verifies every item.
CATEGORY SPLIT (do not blur it): templates handle only the categories where
copying is faithful: known_item, exact_identifier, needle_in_haystack,
mixed_semantic_metadata, filename_partial, code_search. Semantic paraphrase and
translation use a local open-weight instruct model running fully offline:
conceptual, exploratory, cross_language. Do not let a template draft a
semantic paraphrase or a pt<->en pair, and reject an LLM query that copies a
long verbatim span from its target (for example a shared 8-token shingle); that
would favour BM25.
LOCAL MODEL: choose a permissively licensed open-weight instruct model, pin an
immutable revision and the weight-file SHA-256, and record the license in
tools/qrels-drafter/NOTICE.md. Recommendation: Qwen2.5-1.5B-Instruct
(Apache-2.0), Q4_K_M GGUF through llama.cpp/llama-cpp-python (MIT), temperature
0 with a fixed seed. Model weights and the cache live outside the repository.
A separate explicit fetch command may use the network; `draft` must work with
networking disabled and no corpus text may leave the machine.
SCALE: at least 600 distinct draft queries, at least 30 per category per split
(300 each split), at least 100 Portuguese and 100 English monolingual overall
and 40 of each per split, at least 30 cross-language per split, at least 20 each
of Spanish, French, and German overall, and at least 10 non-Latin
non-regression queries. Assign splits by the exact SPEC-0004 5.4 stratified
procedure; every nonempty (category, language_slice, configuration) stratum is
even. Code-search queries are code_enabled and separate; the other categories
are default.
JUDGMENTS: every draft query gets candidate document and passage judgments with
integer grades 0-3, target hashes, and evidence passages for grades 2/3; all are
draft. Do not pool systems yet; pools may be empty. The judgment-set manifest is
state draft, id sdc-v1, split_seed sdc-v1-split-v1, compatible_corpus_hashes
[sdc-s hash], empty frozen hashes, and test_exposure unexposed.
TESTS FIRST: deterministic tool output for the same corpus/config; category,
split, language, and stratum minima; tool vs LLM provenance per category;
prompt/model hashes; draft-only state; the no-long-copy guard; no network in
`draft`; no personal paths or secrets. The full draft must pass:
python -m sdc_generator judgments validate --allow-draft --set
bench/qrels/sdc/drafts/sdc-v1 --corpus bench/corpora/sdc/sdc-s
GREEN: AGENTS 5 plus the generator and drafter test suites.
DONE: the 600+ draft queries and candidate qrels committed under the draft
directory, validation passing, a README with the exact model/config and
reproduction commands, and H6 still entirely open. Open a PR with PROPOSED
RECORDS; keep WP-1.4 In progress. Never mark an item verified.
STOP: if the model license is unclear, the offline run cannot be made
hermetic, the minima cannot be met without copying text, or a change would
touch a path outside the list above; report instead of guessing.
```

### Lane L: WP-1.6, `seeky-bench perf`

```text
WORK PACKAGE: WP-1.6 per SPEC-0003 R25-R28 (sections 4.8-4.11 for the CLI,
artifacts, and environment capture). BRANCH: wp/1.6-perf. STARTS AFTER:
WP-1.2 merged (PR #14) and SPEC-0002 v1.1 Implemented (both true).
OWNED PATHS: tools/seeky-bench/ (the perf modules, perf.rs and any new
perf submodules, the perf command wiring in lib.rs, and tests under
tools/seeky-bench/tests/); SPEC-0003 Status cells R25-R28. Do not touch
crates/, apps/, tools/model-export/ (WP-0.6 is active there), root
Cargo.toml, Cargo.lock, deny.toml, CI, the plan or its indexes,
CHANGELOG.md, the audit, or any other spec text; propose those records in
the PR. The perf skeleton already exists (tools/seeky-bench/src/perf.rs,
command_perf in lib.rs); extend it, keep eval/compare/report unchanged.
CONTENT: per-stage search latency on a fixed dev query set with warm-up
discarded, p50/p95/p99 with seeded bootstrap CIs and the R25 sample minima;
query-embedding batch-1 latency through Engine::probe_query_embedding;
extraction files/s and MB/s, embedding passages/s, lexical and semantic
time-to-searchable, and the S5 interference ratio (R26); idle and peak RSS
with scope and sampling interval, page-cache bytes where available, index
bytes per 1k passages, cold start to Instant- and semantic-capable, and
explicit "unavailable" values for optional metrics (R27); tier and
T1-emulated declaration checked against the captured environment, an
explicit quiet-window check, and qualifies_for_budget = false on every
undersampled or synthetic measurement (R28). Use only the SPEC-0002 v1.1
Engine API; if a metric needs an engine change, stop and report.
TESTS FIRST: the SPEC-0003 6.1 tests for R25-R28:
perf_latency_percentiles_match_reference,
perf_bootstrap_ci_matches_fixed_seed_reference,
undersampled_perf_is_marked_not_budget_eligible,
perf_indexing_and_embedding_metrics_are_present,
time_to_searchable_uses_first_matching_result,
interference_ratio_matches_hand_calculation,
perf_resources_match_reference_fixture, perf_startup_marks_cold_and_scope,
unavailable_optional_metrics_are_explicit,
perf_rejects_tier_emulation_conflict,
perf_records_tier_emulation_and_quiet_window,
perf_budget_eligibility_is_explicit; plus malformed-flag tests. All
hardware-free and hermetic (fake embedder, injected clock and RSS sampler,
per-test temp dirs, fixed seeds, no sleeps as synchronization).
GREEN: AGENTS 5 (Rust checks; the desktop checks only to confirm nothing
outside the owned paths changed).
MEASUREMENTS: do not run real perf measurements on this workstation while
WP-0.6 gates run; a hermetic fixture run that reproduces the artifact
shape is enough. Real T1/T1-emulated numbers are WP-1.7 (maintainer).
DONE: R25-R28 Implemented with the tests above; perf writes its results
through the existing atomic artifact writer; PR "WP-1.6: seeky-bench perf
harness" with PROPOSED RECORDS (SPEC-0003 R25-R28 status and index count,
plan WP-1.6 row and 15.2/16, CHANGELOG).
STOP: a new dependency (for example an RSS or process-metrics crate) needs
a license and size review and a root Cargo.toml change: report it with the
candidate and its license instead of adding it; also stop if SPEC-0003
leaves a metric definition undecided or a change would leave the owned
paths.
```

### Lane K2: WP-7.2, light and dark themes

```text
WORK PACKAGE: WP-7.2 per SPEC-0014 v0.2 R10-R15 (sections 4.3-4.5, 5.2,
5.4, 6.1, 6.3); R16 still applies. BRANCH: wp/7.2-themes. STARTS AFTER:
WP-7.1 merged (PR #12, #15) (true).
OWNED PATHS: apps/desktop/src/ (new src/theme/tokens.ts and theme.ts,
App.css and components switched to semantic variables, the theme
preference control in Settings, en/pt catalog keys for it),
apps/desktop/scripts/check-theme.mjs, apps/desktop/tests/unit/,
apps/desktop/package.json scripts (add `theme:check`; no new production
dependency, R16), apps/desktop/src-tauri/ only for the R13 native theme and
background synchronization (tauri.conf.json window theme/background and the
narrow capability permissions section 4.5 names); SPEC-0014 Status cells
R10-R15. The CI step for `npm run theme:check` is proposed in the PR, not
edited. Do not touch crates/, tools/, root Cargo files, deny.toml,
.github/, the plan or its indexes, CHANGELOG.md, the audit, or any other
spec text.
TESTS FIRST: the SPEC-0014 6.1 tests for R10-R15, including
token_sets_have_same_semantic_keys, system_theme_changes_only_in_system_mode,
os_theme_resolution_has_deterministic_fallback,
theme_override_persists_and_applies_without_reload,
invalid_theme_falls_back_system, storage_failure_uses_in_memory_preferences,
native_theme_receives_null_for_system_and_explicit_override,
native_background_matches_effective_background_token,
initialization_failure_still_shows_window, contrast_black_white_is_21,
text_token_pairs_meet_aa_in_both_themes,
alpha_tokens_are_composited_before_contrast, and the R15 non-text contrast
tests; native calls behind the section 4.3 adapter so they run with fakes.
GREEN: AGENTS 5, including npm run build, format:check, i18n:check,
test:unit, and the new theme:check.
MANUAL: both themes x both locales, OS theme switch in System mode,
restart persistence, and the native titlebar/startup background (no white
flash in dark mode); list what was checked in the PR.
DONE: R10-R15 Implemented; exactly two themes (ADR-0012); PR "WP-7.2:
light and dark themes" with the frontend gzip-size delta and PROPOSED
RECORDS (SPEC-0014 R10-R15 status and index, plan WP-7.2 row and 15.2/16,
CHANGELOG, CI step for theme:check).
STOP: a needed token role or contrast rule the spec leaves undecided, a
new dependency, a Tauri capability beyond section 4.5, or any change
outside the owned paths.
```

### Lane M: WP-1.8, CI smoke gate (code first, activation after H6)

```text
WORK PACKAGE: WP-1.8 per SPEC-0003 R29-R31 (4.8-4.11 for compare and the
gate result shape). BRANCH: wp/1.8-smoke-gate. STARTS: now for the code
and hermetic tests (maintainer, 2026-11-27); the CI job is activated only
after `sdc-smoke-v1` is verified and published (H6, SPEC-0004 R26).
STARTING POINT: WP-1.2 already wired `compare --gate wp1.8`
(tools/seeky-bench/src/gate.rs, wp18_gate): one candidate,
--repeat-candidate, --baseline-commit, same config, macro nDCG@10, repeat
determinism. Complete it; do not rewrite eval/compare/report behavior
that other requirements cover.
OWNED PATHS: tools/seeky-bench/ (gate.rs and helpers, tests under
tools/seeky-bench/tests/, small synthetic fixtures); .github/workflows/
(one new smoke-gate job or workflow); SPEC-0003 Status cells R29-R31. Do
not touch bench/qrels/, bench/corpora/, tools/sdc-generator/,
tools/qrels-drafter/ (the H6 agent works there), crates/, apps/, root
Cargo files, deny.toml, the plan or its indexes, CHANGELOG.md, the audit,
or other spec text; propose records in the PR.
CONTENT: R29 two clean sdc-smoke-v1 dev evaluations in the default
configuration with identical corpus, judgment set, config hash, query
membership, OS family/architecture and tier; macro nDCG@10 over the eight
non-code categories; pass only at a drop of at most 1.0 point (exactly
1.0 passes). R30 fail unless every query and judgment is human-verified
or adjudicated, the set is frozen with test_exposure not applicable, no
source-code document or code_search query is present, and the baseline
commit equals the supplied current-main SHA. R31 unique targets,
contiguous ranks, finite nonincreasing scores, complete expected query
coverage, only default documents, identical target order in a second
clean run. Every failure is a typed gate result with a reason.
CI JOB: hardware-free (lexical or the CI-safe configuration the spec
allows; no model download, no network beyond checkout). It builds the
baseline at the main SHA and the candidate at the PR head, runs eval
twice for the candidate, and runs compare --gate wp1.8. Until
bench/qrels/sdc/sdc-smoke-v1 exists as a published, verified set, the job
must skip with an explicit "sdc-smoke-v1 not published (H6)" notice and
succeed; it must never pass the gate on draft data. Never make the
existing CI jobs depend on it until the maintainer enables it.
TESTS FIRST: wp18_gate_passes_at_exactly_one_point_drop,
wp18_gate_fails_above_threshold,
wp18_requires_eight_non_code_categories_and_same_config,
wp18_rejects_unverified_or_draft_smoke_data, wp18_rejects_code_results,
wp18_rejects_non_main_baseline, wp18_ranking_invariants_reject_bad_runs,
wp18_requires_identical_repeat_order, and boundary tests for every R31
invariant; hermetic synthetic verified fixtures (never copies of the real
drafts), no network, no user paths.
GREEN: AGENTS 5; the workflow file passes a YAML/actionlint-style review
in the PR (no new tool dependency).
DONE: R29-R31 Implemented with the tests above and the dormant CI job;
PR "WP-1.8: CI smoke gate" with PROPOSED RECORDS (SPEC-0003 R29-R31
status and index count, plan WP-1.8 row as In progress until the job runs
on real verified data, CHANGELOG). Keep WP-1.8 In progress: activation
after H6 is the remaining item.
STOP: SPEC-0003 leaves a gate rule undecided, a rule needs data or a
field the SPEC-0004 judgment format does not have, a new dependency, or a
change outside the owned paths.
```

## 7. Phase 2 briefs (start now)

### Lane P1: WP-2.1, model manifest, `seeky-core` traits, CPU ORT adapter

```text
WORK PACKAGE: WP-2.1 per SPEC-0005 v1.0, requirements R1-R19. R20-R23 belong
to WP-2.13 and R24-R30 to WP-2.2; do not implement them here. This is the
inference v2 runtime: the Model Manifest v1 types and fail-closed validation,
the seeky-core TextEmbedder / CrossEncoderReranker / SparseEncoder /
OcrTranscriber traits, the CPU ORT adapter with dual session pools, and the
complete removal of the PoC hardcoding and Gety discovery.
RUNS ON: this workstation. R19 needs the local gety-embed-v0 artifact, ONNX
Runtime, and PDFium. BRANCH: wp/2.1-inference-v2.
SPECS: SPEC-0005 v1.0 (read all, especially §4.1-§4.4, §5, §6.1, §6.3, §7).
Also read SPEC-0001 §4.2/§4.4/§5.3, SPEC-0002 §9.4.5 and §9.5.7, SPEC-0006
§4.2-§4.3 and §4.6 (SpaceRecipe and the error contract only), ADR-0019,
ADR-0021, ADR-0022, ADR-0023, ADR-0025, ADR-0027, docs/architecture/
inference-and-models.md, docs/benchmarks/methodology.md §8.4 and §8.7, the
WP-0.6 gate report, and docs/validation/poc-conformance-audit.md A5/A7/A9/A10.

OWNED PATHS
- crates/seeky-core: a new src/infer.rs (or src/infer/) for the manifest
  structs, traits, InferError, InferEvent, CancelToken, ProviderKind, Workload,
  SessionConfig, GovernorHint, ActiveModelDescriptor, TaggedVector; src/lib.rs
  to declare and re-export them. Keep std + serde + thiserror only (R8,
  SPEC-0001-R14).
- crates/seeky-infer: everything. Replace the PoC inference.rs with the
  manifest loader/validator, the registry, explicit-path ORT loading, tokenizer
  and prompt formatting, pooling/Matryoshka/L2 normalization, the separate
  query/indexing session pools, bounded length-sorted batching, the reranker,
  the sparse encoder, the gated greedy OCR transcriber, parity-on-load,
  provider fallback, static buckets, and privacy-safe tracing. Delete DIM,
  MODEL_ID, MODEL_REVISION, MODEL_PREPROCESSING, every Gety discovery function,
  prepend_path, prepare_cuda_paths, and prepare_openvino_path, plus the PoC
  CUDA path. Keep PoC native OpenVINO only behind the off-by-default
  `legacy-openvino` feature (SPEC-0005 Q2), with zero `unsafe` and no PATH or
  environment mutation in the default build. If the current openvino 0.11 API
  cannot be loaded that way, delete the module and record the deviation in the
  PR under ADR-0029 decision 2: R6 and §6.3 are binding.
- crates/seeky-search: replace seeky_infer::DIM / seeky_infer::Embedder with
  seeky_core::TextEmbedder and the active dimension; change no ranking, fusion,
  filter, or snippet behavior.
- crates/seeky-engine: Embedder -> Arc<dyn TextEmbedder>; EngineConfig and
  ResolvedEngineConfig take an explicit SEEKY_MODEL_DIR / SEEKY_ORT_LIB
  override and never scan %APPDATA%\ai.gety; config_snapshot derives from
  ActiveModelDescriptor with the §5.2 mapping and stays byte-compatible with
  SPEC-0002 §9.5.7; add the #[cfg(test)] manifest fixture for R19. Keep the
  public EngineStatus / EngineInfo fields and command payloads so apps/desktop
  compiles unchanged; use None/empty where the PoC read Gety state.
- Root Cargo.toml: only the optional openvino/openvino-sys feature wiring. No
  new external crate (SPEC-0005 §4 says none is needed; the `image` crate is
  WP-2.13's). Cargo.lock.
- SPEC-0005 §3 Status cells R1-R19 only.
MUST NOT TOUCH: apps/desktop (src and src-tauri; if a public Engine type forces
a shell change, stop and report), tools/, bench/, .github/, deny.toml, the plan
and its indexes, CHANGELOG.md, the audit, other docs, crates/seeky-store,
crates/seeky-extract, crates/seeky-eval, crates/seeky-provision.

TESTS FIRST (SPEC-0005 §6.1, R1-R19): manifest_v1_valid_round_trip,
manifest_rejects_unknown_version_and_fields, malformed_manifest_never_panics,
manifest_rejects_path_traversal_and_absolute_paths, loader_refuses_symlink_escape,
manifest_rejects_forbidden_and_missing_licenses,
review_required_license_needs_explicit_opt_in,
loader_verifies_all_variant_and_external_data_hashes,
corrupt_weight_or_tokenizer_hash_is_rejected, prompts_applied_by_workload_only,
pooling_modes_match_reference (all five modes), matryoshka_truncation_preserves_unit_norm,
explicit_ort_path_missing_returns_typed_error, active_model_descriptor_matches_spec0002_snapshot,
space_recipe_derives_from_manifest_and_parity_group, descriptor_is_path_independent,
text_embedder_is_send_sync, infer_errors_contain_no_sentinels,
infer_spans_contain_no_sentinels, non_finite_tensor_yields_typed_error,
wrong_output_shape_yields_typed_error,
query_embed_completes_while_indexing_batch_is_blocked,
indexing_batches_sort_by_length_and_restore_order,
indexing_batches_respect_size_and_token_caps,
indexing_cancellation_stops_between_batches, batching_order_invariant,
reranker_scores_pairs_in_micro_batches, reranker_cancels_between_micro_batches,
reranker_respects_max_pairs_and_token_budget,
reranker_error_leaves_session_reusable,
sparse_encoder_applies_activation_prunes_and_sorts,
sparse_output_is_sorted_positive_finite,
ocr_transcriber_is_deterministic_greedy,
ocr_transcriber_stops_at_max_tokens_and_repetition,
ocr_transcriber_cancels_within_interval, auto_provider_resolves_to_cpu_in_v1,
ep_failure_falls_back_to_cpu_and_emits_event,
governor_hint_updates_indexing_caps_only, parity_on_load_passes_within_tolerance,
npu_parity_failure_falls_back_to_cpu, cpu_parity_failure_refuses_load,
variant_without_parity_group_cannot_write, static_bucket_picks_smallest_fitting_length,
static_bucket_reports_truncation_at_max_tokens,
ort_cache_path_is_versioned_and_isolated, golden_lexical, golden_hybrid_cpu
(hw-tests). Use the crate-private SessionRunner fake for the hardware-free
matrix (§4.3, Q7). proptest is not in the workspace; write the property tests
as deterministic loop tests and say so in the PR instead of adding a crate.

ORDER (commit each step green): (1) core types and manifest
parse/validation/license/path/identity/snapshot; (2) file verification,
tokenizer, prompts, pooling, truncation, normalization; (3) session abstraction,
dual pools, batching, governor; (4) reranker, sparse, OCR greedy decoder;
(5) provider policy, parity, static buckets, fallback; (6) migrate seeky-search
and seeky-engine and delete every PoC constant and discovery function;
(7) R19 test-only manifest around the local artifact.

R19 DETAIL: commit no model weights, no third-party tokenizer JSON, and no
absolute path. A test-only helper may keep the current find_gety_model_root
logic before deletion, copy or hardlink the local artifact into a temp dir,
write a relative-path model.json plus parity.jsonl (a few query vectors with
expected values computed from the pre-change PoC output), and keep
golden_hybrid_cpu within 1e-6. golden_lexical stays hardware-free and
unchanged. If the local artifact is absent, the existing ignore stays; DONE
requires the hw test to pass on this workstation.

GREEN: all AGENTS §5 checks, `cargo test --workspace --features hw-tests --
--test-threads=1` (golden_hybrid_cpu included), `cargo tree -p seeky-core`, and
the R6/R8 inspection (no `unsafe`, `set_var`, or `ai.gety` under
crates/seeky-infer/src). `cargo deny check` is mandatory.

DONE: R1-R19 Implemented with the §6.1 tests; no hardcoded dimension, tensor,
prompt, pad ID, or Gety path in engine crates; the text path still serves
lexical results when no model is installed (SPEC-0005 §5.6); PR "WP-2.1: model
manifest and CPU ORT adapter" with a requirement -> test table and PROPOSED
RECORDS (SPEC-0005 status, plan WP-2.1 row/§15.2/§16, CHANGELOG, audit A5/A7/
A9/A10 rows, ADR-0019/0023 notes). Do not mark any requirement Verified.

STOP: a new dependency outside the workspace set, a public Engine/UI break that
cannot be avoided, an ORT or tokenizers behavior that contradicts the spec, or a
test that also fails on main; report with the exact evidence.
```

### Lane P2: WP-2.4, store v2 (schema, migration, writer, readers)

```text
WORK PACKAGE: WP-2.4 per SPEC-0006 v0.2, R1-R19 only. R20-R24 are WP-2.5,
R25-R30 are WP-2.13, and R31-R40 are WP-3.7; do not implement them here.
RUNS ON: this workstation. BRANCH: wp/2.4-store-v2. STARTS AFTER: WP-2.1
merged (it owns seeky-core/src/lib.rs, seeky-engine and seeky-search in wave 1).
SPECS: SPEC-0006 v0.2 R1-R19 and §4.1-§4.2, §4.5-§4.6, §5.1-§5.2, §5.5-§5.7,
§6.1-§6.3; SPEC-0002 §4.3, §5.2, §9; SPEC-0007 only for the jobs/files
skeleton shapes; ADR-0018, ADR-0020, ADR-0023 (channels), ADR-0024 (file_class);
docs/architecture/indexing.md §2.5-§4 and overview §4-§5.

OWNED PATHS
- crates/seeky-core: a new src/storage.rs with FileId, PassageId, VisualUnitId,
  Modality, ChannelId, GenerationId, ChangeSeq, SpaceRecipe, GenerationRecipe,
  BackendChoice, VectorChoice, Metric, StoreError, IndexError, StorageEvent, and
  only the types §4.3 and §4.6 name. Add the one `mod`/`pub use` line to
  src/lib.rs. Do NOT define the §4.4 index traits (WP-2.5); where a read
  snapshot needs a retriever, use a store-owned enum and explain it in the PR.
- crates/seeky-store: everything. Schema v2 DDL, PRAGMA user_version, forward
  transactional migrations including PoC v1 -> v2, the single writer actor,
  the WAL reader pool and snapshots, storage_report, disk pre-flight and disk
  full, outbox replay, quarantine, generation rows/status, embedding_cache,
  jobs/models skeletons, typed errors, privacy spans. Keep the as-built
  FTS5/filename/exact-f32 query functions inside the store for now (WP-2.5 moves
  them behind traits); the R9 tests use them.
- crates/seeky-engine: open Store v2, migrate, use the writer handle and read
  snapshots, and keep the SPEC-0002 Engine API and golden behavior. Indexing
  passes prepared records only; no inference or user-file I/O inside the store.
- crates/seeky-search: only the mechanical store-API wiring; no ranking change.
  If this grows beyond wiring, stop and report.
- Cargo.lock. blake3 and rusqlite are already dependencies; no new crate is
  expected.
- SPEC-0006 §3 Status cells R1-R19 only.
MUST NOT TOUCH: crates/seeky-infer, crates/seeky-extract, apps/, tools/, bench/,
.github/, deny.toml, root Cargo.toml, the plan and its indexes, CHANGELOG.md,
the audit, other specs.

TESTS FIRST (SPEC-0006 §6.1, R1-R19):
store_writes_only_under_data_dir, db_records_relative_locations_only,
gc_refuses_paths_outside_index_dir, empty_db_gets_latest_schema,
current_db_open_runs_no_ddl, each_migration_step_is_one_transaction,
failed_migration_leaves_db_at_previous_version, poc_db_migrates_without_loss
(frozen synthetic PoC DDL fixture), poc_migration_preserves_lexical_and_filename_results,
poc_vectors_are_not_imported, newer_schema_is_refused_without_writes,
unknown_schema_is_refused_without_writes, reader_connections_reject_writes,
writer_batches_respect_unit_and_time_bounds (fake clock),
committed_write_visible_to_next_snapshot, search_completes_while_writer_txn_is_open
(barrier, no sleeps), writer_api_takes_prepared_data_only,
snapshot_pins_one_committed_state, hydration_drops_units_deleted_after_index_read,
malformed_rows_yield_typed_errors, corrupt_index_bytes_never_panic,
store_errors_contain_no_sentinels, store_spans_contain_no_sentinels,
storage_report_sums_components, disk_full_rolls_back_and_pauses_writer,
search_works_while_writer_paused, kill_during_commit_is_atomic (child process
re-invoked with a fail-point env var), external_apply_follows_sqlite_commit,
outbox_replay_after_kill_converges, replay_is_idempotent,
corrupt_db_is_reported_and_untouched, quarantine_moves_inside_data_dir_only,
missing_instance_is_marked_invalid, instance_ahead_of_db_is_invalid,
checksum_mismatch_is_invalid, lexical_serves_while_vector_instance_rebuilds.
Use per-test temp dirs, fixed seeds, barriers, and a fake external backend.
No sleeps, no network, no user paths, no ranking-quality assertions.

ORDER (commit each step green): (1) schema v2, user_version, fresh/open-no-DDL;
(2) migration steps, PoC fixture migration, drop vectors; (3) writer actor,
batching, reader pool, snapshot isolation; (4) storage_report, disk full,
quarantine; (5) outbox and crash consistency; (6) generation rows/keys/status
skeletons and embedding_cache; (7) engine/search wiring and the golden tests.

GREEN: all AGENTS §5 checks, `cargo test --workspace --features hw-tests --
--test-threads=1` (golden_hybrid_cpu still green), `cargo tree -p seeky-store -e
normal` (no seeky-infer / seeky-extract), and a report of the current
`cargo tree -p seeky-search` (R20 is WP-2.5, so this is evidence, not a gate).
Report the PoC -> v2 migration duration on an `sdc-s`-sized PoC database
(SPEC-0006 §6.2) as an uncommitted number in the PR, not a benchmark report.

DONE: R1-R19 Implemented; the store opens, migrates, reads, and writes with the
tests above; goldens unchanged; PR "WP-2.4: store v2" with a requirement ->
test table and PROPOSED RECORDS (SPEC-0006 status, plan WP-2.4 row/§15.2/§16,
CHANGELOG, audit A5/A7 closure where the store side applies). Do not mark a
requirement Verified.

STOP: WP-2.1 is not merged, a new dependency is needed, a change requires
WP-2.5's traits beyond the minimal §4.3/§4.6 types, or a golden mismatches;
report with the exact evidence.
```

### Lane P3: WP-2.2, offline export and bake-off toolchain

```text
WORK PACKAGE: WP-2.2 per SPEC-0005 v1.0 R24-R30. RUNS ON: this workstation.
BRANCH: wp/2.2-bakeoff-toolchain. STARTS: now for R24-R29 (the offline Python
toolchain), because it depends only on the Accepted SPEC-0005 §4.1 schema. R28's
Rust cross-language test and R30's deploy/confirm stages start after WP-2.1
merges; do not mark R28 or R30 Implemented before the Rust side passes. Record
this split in the PR.
SPECS: SPEC-0005 v1.0 R24-R30 and §4.1/§4.5; SPEC-0003 §4.8-§4.11 and R21;
docs/benchmarks/methodology.md §8; ADR-0019, ADR-0021, ADR-0022, ADR-0023;
tools/model-export/README.md, its requirements files, and the WP-0.6
preregistration.
ENVIRONMENT: the WP-0.6 Python 3.11 venv at
%LOCALAPPDATA%\seeky-dev\wp06\venv already has torch 2.11.0+cpu, onnx 1.19.1,
and onnxruntime 1.22.0. Reuse it or create a separate venv outside every Git
worktree; never commit weights, exports, caches, or the venv.

OWNED PATHS: tools/model-export/ (v2 CLI, modules, tests, requirements/locks;
keep the external-workspace guard, hash-locked deps, and pinned interpreter),
tools/seeky-bench/ (new bakeoff module, CLI wiring, tests; do not rewrite
eval/compare/report/perf), Cargo.lock, root Cargo.toml only if the bakeoff
needs a workspace dependency (prefer none; seeky-eval, serde_json and sha2 are
present), SPEC-0005 §3 Status cells R24-R30.
MUST NOT TOUCH: crates/ (R30 uses the Engine through its public API only),
apps/, bench/corpora and bench/qrels, .github/, deny.toml, the plan and its
indexes, CHANGELOG.md, the audit, or other specs.

CONTENT
- R24: `export`, `quantize`, `parity`, `emit-manifest`, `screen` subcommands
  with the external `--workspace`, hash-locked deps, fixed seeds, no network in
  quantize/parity/emit-manifest, `--timeout-seconds`, an atomic timeout artifact,
  and exit 124.
- R25: exports for bi-encoder embedders, cross-encoder rerankers, sparse
  encoders, vision encoders, OCR detection/recognition, and split-graph OCR
  transcription (vision + decoder with KV cache), plus static-bucket graphs and
  an explicit eager attention switch; record exporter version, opset, attention
  mode, and unsupported operators on failure.
- R26: fp16, int8_dynamic, int8_static_qdq (entropy/percentile/minmax, sensitive
  op exclusions), int8_weight_only, int4_matmul_nbits with external data, and
  ingest `published_mixed`; verify ORT session creation, delete partial files on
  failure, refuse `test`-split calibration data.
- R27: parity against fp32 on fixed `dev` inputs with all methodology §8.4 and
  §8.9 metrics; a deterministic parity_group only when every tolerance passes,
  null otherwise with structured reasons; NPU probes in an isolated child.
- R28: deterministic `model.json` and `parity_<comp>.jsonl` (raw image bytes for
  vision), verified SHA-256 and byte counts, license/notice metadata; the
  cross-language `emitted_manifest_loads_in_seeky_infer` test after WP-2.1.
- R29: Stage A cache keyed by (candidate_id, revision, variant, input_sha256),
  canonical SPEC-0003 six-column TREC runs, all metrics through
  `seeky-bench` / `seeky-eval` (no second metric implementation).
- R30: `seeky-bench bakeoff <area> --stage screen|deploy|confirm --candidates
  <file>` writing results.json, summary.md, pareto.json, and
  deployment-costs.json atomically; Pareto frontier; methodology §8.5 cost
  table with D2/O3/V3/S2/S6/I3/R3 checks; §8.6 new-engine margins; the
  SPEC-0003-R21 guard for `test` on confirm.

TESTS FIRST: the SPEC-0005 §6.1 pytest tests for R24-R29 and the §6.1
integration tests for R30. Use tiny synthetic PyTorch modules and tiny ONNX
graphs; tests must run offline after setup and must prove a typed failure with
no partial artifacts. Add `test_workspace_inside_git_is_rejected`,
`test_offline_stages_make_no_network_calls`,
`test_timeout_writes_atomic_artifact_and_exits_124`,
`test_export_encoder_and_static_bucket`, `test_export_split_ocr_graph`,
`test_export_records_opset_and_attention_mode`,
`test_quantize_matrix_and_external_data`,
`test_quantize_rejects_test_split_calibration`,
`test_failed_quantization_cleans_up_partial_files`,
`test_embedder_parity_requires_cosine_recall_and_ndcg`,
`test_reranker_parity_requires_tau_and_ndcg`,
`test_ocr_parity_requires_cer_and_hallucination`,
`test_npu_probe_crash_is_isolated_and_reported`,
`test_emit_manifest_deterministic_and_schema_valid`,
`test_screen_cache_key_and_reuse`, `test_screen_emits_valid_spec0003_trec_run`,
`bakeoff_screen_writes_pareto_and_summary`,
`bakeoff_deploy_writes_cost_table`, `bakeoff_confirm_enforces_test_guard`.

GREEN: `pytest` with the pinned interpreter, AGENTS §5, `cargo test -p
seeky-bench`, `cargo clippy --workspace --all-targets -- -D warnings`, and an
inspection that the offline stages import no network client.

DONE: R24-R29 Implemented; R30 Implemented for screen and green for
deploy/confirm after the WP-2.1 rebase; PR "WP-2.2: model-export v2 and bake-off
toolchain" with a requirement -> test table and PROPOSED RECORDS (SPEC-0005
status, plan WP-2.2 row, CHANGELOG). Select no model and claim no bake-off
result.

STOP: a new Python dependency not screened under ADR-0022, a need to touch
crates/ or the plan, a conflict with the WP-0.6 preregistration, or no way to
run the tests offline; report.
```

### Lane P4: WP-2.13, modality-aware contracts with no visual model

```text
WORK PACKAGE: WP-2.13 per SPEC-0005 R20-R23 (inference side) and SPEC-0006
R25-R30 (storage and retrieval side). No visual model is selected and no
visual indexing lane is added. RUNS ON: this workstation. BRANCH:
wp/2.13-modality-contracts. STARTS AFTER: WP-2.1 and WP-2.4 merged.
SPECS: SPEC-0005 v1.0 R20-R23 and §4.2/§5; SPEC-0006 v0.2 R25-R30 and §4.1,
§4.3-§4.5, §5.4, §6.1; ADR-0023 decisions 1.3, 1.5, 1.6; ADR-0019, ADR-0021;
SPEC-0002 §9.4.3/§9.4.4; methodology §8.9.

OWNED PATHS: crates/seeky-core (infer.rs: ImageInput, EncodedImageFormat,
VisionEmbedder, image-validation types; storage.rs: Modality, locator, channel
and visual-unit types; lib.rs), crates/seeky-infer (vision preprocessing,
lazy vision sessions, raw-byte parity, unload), crates/seeky-store (channels,
visual_units, per-modality vector instances, generation status), crates/
seeky-search (rank-only fusion over a variable list of tagged rankings; text
output unchanged), crates/seeky-engine (text path never loads vision; descriptor
plumbing), root Cargo.toml (add `image` = MIT/Apache-2.0,
default-features = false, features png/jpeg/webp — pre-approved by SPEC-0005
Q4), Cargo.lock, SPEC-0005 §3 cells R20-R23, SPEC-0006 §3 cells R25-R30.
MUST NOT TOUCH: tools/, apps/, bench/corpora and bench/qrels, .github/,
deny.toml, the plan and its indexes, CHANGELOG.md, the audit, or other docs. Do
not select a visual model, add visual-unit selection, or add image queries to
the UI.

CONTENT
- R20: a manifest declaring the image modality requires a vision component with
  io, image_preprocessing, variants and parity; every component inherits the
  manifest space_id; components validate and load independently.
- R21: `VisionEmbedder: Send + Sync` accepts Encoded or Rgb8 ImageInput and
  returns finite normalized TaggedVector tagged (space_id, Image, parity_group)
  plus ActiveModelDescriptor; no codec or ORT type in seeky-core.
- R22: text query and text indexing never open, stat-for-load, mmap, or create a
  vision session, even with modalities ["text","image"]; text loads when the
  vision pack is absent; unload releases vision sessions while text keeps
  serving.
- R23: Rust preprocessing exactly from ImagePreprocessingSpec (resize policy,
  width/height, interpolation, color space, rescale, mean/std, layout, token
  budget), typed InvalidImage for malformed or oversized input, and
  parity-on-load starting from raw image bytes.
- SPEC-0006 R25-R30: text channel always exists; units carry modality and
  locator; visual_units exists and stays empty without an image channel; one
  active and one building generation per channel; vector instances partitioned
  by generation and modality; a text query opens no image instance; channel-
  scoped generation changes; fusion over N tagged rankings uses ranks only and
  keeps the text golden output unchanged.

TESTS FIRST: SPEC-0005 §6.1 tests for R20-R23
(multimodal_manifest_validates_text_and_vision_components,
image_modality_without_vision_component_is_rejected,
vision_embedder_tags_image_modality_and_space,
text_query_never_opens_vision_component,
text_loads_even_when_vision_pack_absent,
vision_unload_keeps_text_session_serving,
image_preprocess_matches_reference_tensor_values,
malformed_or_oversized_image_yields_typed_error,
vision_parity_runs_from_raw_image_bytes) and SPEC-0006 §6.1 tests for R25-R30
(text_channel_always_exists, visual_units_empty_without_image_channel,
one_active_and_one_building_per_channel,
non_text_generation_rejects_lexical_component,
vector_hits_never_mix_modalities, text_query_opens_no_image_instance,
rebuilding_text_channel_leaves_visual_channel_untouched, fusion_uses_ranks_not_raw_scores).
Use a counting asset loader and a fake vision session runner; a tiny synthetic
ONNX graph under hw-tests is the only real-ORT vision test. Prove golden_lexical
and golden_hybrid_cpu unchanged and no vision open on the text path.

GREEN: AGENTS §5, the hw-tests command, `cargo tree -p seeky-core` unchanged,
`cargo deny check` (image license), and inspection that the text path creates no
vision session.

DONE: R20-R23 and R25-R30 Implemented; text behavior and goldens unchanged; no
visual model chosen; PR "WP-2.13: modality-aware contracts" with a requirement
-> test table and PROPOSED RECORDS (both specs' status, plan WP-2.13 row/§15.2/
§16, CHANGELOG, audit rows for the vision halves of A5/A7, an ADR-0023 note). Do
not mark V1-V5 Verified (Phase 10).

STOP: a visual model or weights are needed, a dependency beyond `image` is
needed, a SPEC-0016 decision is required, or the text path would change;
report.
```

### Lane P5: WP-2.5, index backend traits and as-built adapters

```text
WORK PACKAGE: WP-2.5 per SPEC-0006 v0.2, R20-R24. RUNS ON: this workstation.
BRANCH: wp/2.5-index-traits. STARTS AFTER: WP-2.4 merged.
SPECS: SPEC-0006 v0.2 R20-R24 and §4.4, §5.2, §5.4, §6.1, §6.3; SPEC-0002
§9.4.4 (metadata filters) and §9.5; SPEC-0010 only for the fusion interface
note; ADR-0018, ADR-0020, ADR-0023.

OWNED PATHS: crates/seeky-core (`src/storage.rs`: FileId, PassageId,
VisualUnitId, UnitRef, Scored, UnitFilter, FileSet, BackendDescriptor,
VectorSpace, LexicalQuery, FilenameQuery, QueryVector, LexicalIndex,
FilenameIndex, VectorIndex and their writer traits, plus any IndexError
variants the traits require; `src/lib.rs`), crates/seeky-store (the as-built
FTS5, SQL-filename, and exact-f32 adapters behind the traits, the backend
factories and `IndexBackends` registry, and removal of the PoC `SearchStore`),
crates/seeky-search (first-stage retrieval only through the traits; move the
filename-hit → ordinal-0 passage mapping here; no SQL, no rusqlite type),
crates/seeky-engine (wiring only), Cargo.lock, SPEC-0006 §3 Status cells
R20-R24.
MUST NOT TOUCH: crates/seeky-infer, crates/seeky-extract, apps/, tools/,
bench/, .github/, deny.toml, the plan and its indexes, CHANGELOG.md, the
audit, other docs. If removing a crate dependency would change the root
Cargo.toml, propose it in the PR instead of editing it.

TESTS FIRST (SPEC-0006 §6.1, R20-R24): inspection and `cargo tree` evidence
that seeky-search has no rusqlite and no SQL and that `SearchStore` is gone;
`backend_conformance::*` instantiated for every backend (at most `limit`,
finite scores, descending score then ascending unit ID, only committed units,
identical output for identical snapshot/input, tie order); property
`results_sorted_bounded_finite_deterministic`; `pushdown_returns_top_k_of_allowed_units`;
`non_pushdown_backend_reports_post`; `golden_lexical` and `golden_hybrid_cpu`
with the committed snapshots unchanged; `vector_index_accepts_any_recorded_dimension`
(1..=4096, loop test), `wrong_length_vector_is_rejected`,
`non_finite_vector_is_rejected`. Fixtures are synthetic and per-test.

ORDER (commit each step green): (1) core traits and conformance scaffolding;
(2) move FTS5 behind `LexicalIndex`; (3) move the filename SQL behind
`FilenameIndex` and the ordinal-0 mapping into seeky-search; (4) exact-f32
`VectorIndex` driven by `VectorSpace` (no dimension constant); (5) delete
`SearchStore`, wire seeky-search/engine, and keep the goldens unchanged.

GREEN: all AGENTS §5 checks, `cargo test --workspace --features hw-tests --
--test-threads=1` (golden_hybrid_cpu included), `cargo tree -p seeky-search -e
normal` (no rusqlite), and the inspection that no dimension, model ID, tensor
name, or path constant remains in seeky-store/seeky-search/seeky-core.

DONE: R20-R24 Implemented; the as-built behavior is unchanged (goldens
identical); PR "WP-2.5: index backend traits" with a requirement -> test table
and PROPOSED RECORDS (SPEC-0006 status, plan WP-2.5 row/§15.2/§16, CHANGELOG,
audit rows the change closes). Do not mark a requirement Verified.

STOP: a backend cannot satisfy the trait without a new dependency, a golden
mismatches, or the change would touch a path outside the list; report with the
exact evidence.
```

### Lane P6: WP-2.6, embedding model bake-off (Stage 0 + Stage A)

```text
WORK PACKAGE: WP-2.6 per plan §7, SPEC-0005 R29/R30, methodology §7 and §8,
and candidates §1. This lane delivers the Stage 0 paper screen and the Stage A
quality screen; Stage B (ONNX deployment on T1/T1-emulated) and Stage C
(confirmation on test) are a follow-up and are not claimed here.
RUNS ON: this workstation. BRANCH: wp/2.6-embedding-bakeoff.
READ: methodology §2, §3, §7, §8 (all), §11; candidates §1 and its sources;
SPEC-0005 §4.1/§4.5; ADR-0019, ADR-0021, ADR-0022, ADR-0023; the WP-0.6 gate
report; tools/model-export/README.md, its v2 tests, and the Stage A cache
layout; docs/benchmarks/_report-template.md.

OWNED PATHS: docs/benchmarks/results/<YYYY-MM-DD>-embedding-bakeoff/ (report,
raw CSV/JSON, the candidate manifest, and any reproducible driver script);
docs/benchmarks/candidates.md §1 rows (Stage 0 findings, links, dates);
bench/datasets/ only if a pinned dev-screen manifest is genuinely missing;
tools/model-export/ only for small fixes the screening needs (propose larger
changes); SPEC-0005 remains untouched (R29/R30 are already Implemented).
MUST NOT TOUCH: crates/, apps/, .github/, deny.toml, the plan or its indexes,
CHANGELOG.md, the audit, or any other spec. Model weights, exports, caches,
and the venv stay outside every Git worktree (for example under
%LOCALAPPDATA%\seeky-dev\wp26). Never commit weights or personal paths.

STAGE 0 (paper screen): refresh every candidates §1 row for license under
ADR-0022, pt/en coverage, published ONNX export path, size, precision
variants, maintenance, and quantization support. Exclude ineligible
candidates with a reason; add links and the date. Commit.

STAGE A (quality screen): choose a fixed `dev` screening set from the pinned
public datasets (BEIR layout) or a small reproducible SDC dev export; never
use the test split. Run every survivor in its reference runtime with
`tools/model-export screen` and score the cached runs only through
`seeky-bench bakeoff --stage screen` / `seeky-eval`. Cache by
(candidate_id, revision, variant, input_sha256). Report the Pareto frontier
(quality × total bytes), macro and per-language slices for pt/en plus the
other pinned languages, the deployment-cost fields available without T1, and
keep at most four finalists per tier. A candidate with an unclear license or
no ONNX path is excluded, not guessed.

TESTS/FIXTURES: reproducibility (same candidate, revision, variant, and
inputs reproduce the same cache key and TREC run), manifest completeness and
digest verification, no network after the fetch step, no test-split query,
and no second metric implementation. Add tests beside any tool fix.

GREEN: AGENTS §5 (the workspace is untouched except tools/seeky-bench if a
small fix is needed), `pytest tools/model-export/tests` with the pinned
Python 3.11 venv, and a second identical screen run that reproduces the
artifacts. Report any pre-existing warning separately.

DONE: a report from _report-template.md with Stage 0 and Stage A results,
finalists, the Pareto table, per-language slices, environment capture, and an
explicit "Stage B/C not run (T1/T1-emulated)" section; plan WP-2.6 stays In
progress; PR with PROPOSED RECORDS. Select no default model and write no ADR
until Stage C. If the T1-emulated H3 profile is available and time permits,
Stage B may start and must be labelled provisional.

STOP: a license is unclear (exclude it and report), a download would exceed
the external workspace budget, a required dataset is unavailable, or a new
dependency is needed; record the blocker, continue with the remaining
candidates, and report.
```

### Lane P7: WP-2.7, lexical engine and analyzer bake-off

```text
WORK PACKAGE: WP-2.7 per plan §7, candidates §7, and methodology §7-§8. This
lane compares the as-built FTS5 lexical backend against a Tantivy backend and
the per-language analyzer variants, and records the numbers and an ADR draft.
It does not switch the default; only an accepted ADR may.
RUNS ON: this workstation. BRANCH: wp/2.7-lexical-bakeoff.
READ: candidates §7 and §12; methodology §7, §8.2-§8.5; SPEC-0001 §4.2/§4.4;
SPEC-0006 R20-R24 and §4.4; the WP-2.5 `LexicalIndex`/writer traits; ADR-0019,
ADR-0020, ADR-0022; docs/architecture/indexing.md §2.5-§4.

OWNED PATHS: `crates/seeky-store` (a challenger lexical adapter behind
`LexicalIndex`, behind an off-by-default Cargo feature; the FTS5 trigram
variant; analyzer configuration), `crates/seeky-core` only for analyzer config
types the trait needs, `tools/seeky-bench/configs/` (candidate configs),
`docs/benchmarks/results/<YYYY-MM-DD>-lexical-bakeoff/` (report, raw data,
scripts), `docs/benchmarks/candidates.md §7` (Stage 0 findings), root
`Cargo.toml`/`Cargo.lock` only for a license-checked `tantivy` (MIT) and any
`fst`/analyzer dependency, and SPEC-0001/SPEC-0006 status cells only if the
trait surface needs a clarification (prefer not). Do not edit the plan,
CHANGELOG, audit, other specs, `apps/`, `tools/model-export`, or CI; propose
records in the PR.

CONTENT: Stage 0 license/format refresh; implement the Tantivy challenger and
the FTS5 trigram/analyzer variants behind the trait with no default change;
run the Stage A quality screen on a fixed `dev` set and the Stage B
speed/RSS/disk/candidate-cost matrix on T1 or the approved T1-emulated
profile (label provisional if emulated); include pt/en stemming and stopword
ablations, identifier/substring behavior, push-down and update costs, and the
deployment-cost table. Keep the as-built FTS5 default and the goldens
unchanged. Write the report from `_report-template.md` and an ADR draft for
the maintainer/reviewer; do not accept it.

TESTS FIRST: the conformance suite instantiated for every backend, analyzer
unit tests for pt/en (stemming, stopwords, diacritics, trigram), push-down
and update/commit behavior, malformed-input tests, `golden_lexical` and
`filename_channel_orders_by_whole_seconds_like_the_poc` unchanged, and a
deterministic search-order property.

GREEN: all AGENTS §5 checks, `cargo test --workspace --features hw-tests --
--test-threads=1`, `pytest tools/model-export/tests` if tooling changed, and
`cargo deny check` for the new dependency.

DONE: report + ADR draft with the measured winner or an explicit tie/inconclusive
result; WP-2.7 stays In progress until the ADR is accepted and the winner is
the default. PR with PROPOSED RECORDS (SPEC-0006 status/index, plan WP-2.7,
CHANGELOG, audit rows).

STOP: a candidate license is not ADR-0022-allowed, a new dependency beyond the
brief is needed, T1/T1-emulated is unavailable for every Stage B number, or
the default/goldens would change; report.
```

### Lane P8: WP-2.8, filename/path index bake-off

```text
WORK PACKAGE: WP-2.8 per plan §7, candidates §8, methodology §7-§8. Compare
the as-built SQL filename matcher against FTS5 field, `fst` prefix/Levenshtein,
and a trigram/fuzzy in-memory path table behind `FilenameIndex`; record the
numbers and an ADR draft. Do not switch the default without the ADR.
RUNS ON: this workstation. BRANCH: wp/2.8-filename-bakeoff.
READ: candidates §8 and §12; methodology §7, §8.2-§8.5; SPEC-0006 R20-R24
and §4.4; the WP-2.5 `FilenameIndex` traits and the whole-second ordering fix
(decision log D-0006); ADR-0020, ADR-0022.

OWNED PATHS: `crates/seeky-store` (challenger filename adapters behind an
off-by-default feature; the as-built SQL adapter stays the default),
`crates/seeky-core` only for shared query/score types, `tools/seeky-bench/
configs/`, `docs/benchmarks/results/<YYYY-MM-DD>-filename-bakeoff/`,
`docs/benchmarks/candidates.md §8`, root `Cargo.toml`/`Cargo.lock` only for a
license-checked `fst` (MIT/Unlicense) or `nucleo` (MPL-2.0, verify), and
SPEC-0006 status cells only if needed. Do not edit the plan, CHANGELOG, audit,
other specs, `apps/`, `tools/model-export`, or CI.

CONTENT: Stage 0 license/format refresh; implement the challengers behind
`FilenameIndex`; preserve the PoC `ORDER BY modified DESC, title, id` ordering
for the default and pin it in every challenger that claims parity; measure
partial-name, path-segment, diacritic, case, CJK/non-Latin, and exact-file
queries on the fixed dev set; measure build/update cost, RSS, disk, and
latency on T1/T1-emulated (label emulated); write the report and ADR draft.

TESTS FIRST: the conformance suite for every backend; `filename_hits_map_to_
ordinal_zero_passages`; the whole-second regression test; partial/path/
diacritic/CJK cases; fuzzy/prefix bounds; malformed query/path tests; golden
`golden_lexical` unchanged.

GREEN: all AGENTS §5 checks, the hw-test matrix, `cargo deny check` for any
new dependency.

DONE: report + ADR draft with the measured winner or an explicit inconclusive
result; WP-2.8 In progress until the ADR is accepted. PR with PROPOSED
RECORDS.

STOP: a license is not ADR-0022-allowed, the default or goldens would change
before the ADR, or T1/T1-emulated is unavailable; report.
```

### Lane P9: WP-2.11, OCR screening (Stage 0 + Stage A)

```text
WORK PACKAGE: WP-2.11 per plan §7, methodology §2.5, §7, §8.2, §8.8, and
candidates §5. Deliver the Stage 0 licence/name/format screen and the Stage A
reference-runtime CER/WER, hallucination, and retrieval-impact screen over the
OCR candidates; select at most four finalists per tier (CPU default, GPU
opt-in) for WP-3.8. Do not select a default OCR model or write its ADR.
RUNS ON: this workstation. BRANCH: wp/2.11-ocr-screening.
READ: candidates §5; methodology §2.5, §7, §8.2, §8.8; ADR-0019, ADR-0021,
ADR-0022; tools/model-export/README.md and its `ocr_run`/`ocr_data` modules;
the WP-0.6 OCR gate report.

OWNED PATHS: `tools/model-export/` (OCR screening driver, cache keys, tests,
and pinned requirements), `docs/benchmarks/candidates.md §5` (verified
names, revisions, licences, links, dates), `docs/benchmarks/results/
<YYYY-MM-DD>-ocr-screening/` (report, raw small data, scripts), and small
synthetic/public-domain fixtures under `bench/` only if the existing screening
set is insufficient. Do not edit crates/, apps/, .github/, deny.toml, the plan,
CHANGELOG, audit, or other specs; propose records in the PR. Weights, pages,
and caches stay outside every Git worktree.

CONTENT: Stage 0 checks every §5 row's exact name, open weights, LICENSE at
the source, size, language coverage (pt/en), revision, and ONNX/runtime path;
exclude ineligible or unclear rows with a reason (OCRia's custom licence and
`gety-ocr` are excluded; dots.ocr is review-only unless the maintainer
clears it) and report them, do not guess. Stage A runs the survivors in their
reference runtime on the fixed OCR screening set already used by the WP-0.6
tooling, caches outputs by (candidate, revision, variant, input_sha256), and
measures CER/WER on pt/en, the hallucination rate, and retrieval impact by
re-indexing the cached OCR text and comparing document recall/nDCG on a dev
set. Never use the `test` split. Keep ≤4 finalists per tier.

TESTS: deterministic cache keys and repeat reuse; offline/no-network after
fetch; licence/revision manifest completeness; malformed or empty OCR output;
no bulk data, weights, personal paths, or secrets in the repo.

GREEN: `pytest tools/model-export/tests`, all AGENTS §5 checks (the workspace
is unchanged except tooling), and a licence inspection of every new
dependency. Note that WP-2.6 may be using the same CPU; run serially and
record contention.

DONE: a report from _report-template.md with Stage 0 exclusions, Stage A
CER/WER, hallucination and retrieval-impact tables, finalists per tier, and
the exact reproduction commands; WP-2.11 In progress only if a required
reference runtime or dataset is unavailable. PR with PROPOSED RECORDS (plan
WP-2.11, CHANGELOG, spec index if relevant).

STOP: a licence is not clearly ADR-0022-allowed (exclude and report), a
candidate's weights/runtime cannot be reproduced offline, downloads exceed
the external workspace budget, or a new dependency is not licence-screened;
report.
```

### Lane P10: SPEC-0007 and SPEC-0008 drafts (Phase 3 prerequisites)

```text
TASK: write **Draft** SPEC-0007 (indexing pipeline: durable jobs, scheduler
and governor, two-speed lanes, embedding cache, startup reconcile) and
SPEC-0008 (structured extraction, formats, language ID, chunking) from
docs/specs/_template.md. Do not implement anything. Do not accept the specs;
a separate acceptance reviewer does that under ADR-0029.
RUNS ON: anywhere. BRANCH: spec/0007-0008-phase3 (two Draft PRs, so each can
be accepted independently).
READ: plan §3, §7 Phase 3, §9, §15; architecture/overview.md, indexing.md
(all), inference-and-models.md, retrieval-engine.md where it constrains
extraction; SPEC-0002 §9; SPEC-0006 §4.2-4.5 and §5.4; methodology §2.5,
§5.2, §8.9; ADR-0018, ADR-0020, ADR-0024, ADR-0025; AGENTS.md.

OWNED PATHS: docs/specs/SPEC-0007-indexing-pipeline.md and
docs/specs/SPEC-0008-document-extraction.md only (SPEC-0007 exists as a
partial Draft; replace its body with a complete, internally consistent
Draft and bump its version). Nothing else. Propose spec-index/plan changes
in the PR.

SPEC-0007 MUST COVER: durable job semantics and idempotency; the two-speed
fast/semantic lanes; dynamic batching and priorities; the governor's
Default/FullSpeed/Paused modes and CPU/memory/battery ceilings (ADR-0025);
search never waiting for indexing; the content-addressed embedding cache and
rename/copy reuse (I5); startup reconcile and OS-journal accelerators (I4);
crash recovery and shutdown; typed events/errors and privacy; the
interfaces the engine and store expose. Requirements EARS with IDs tagged
WP-3.1/WP-3.2/WP-3.3/WP-3.6, named tests in §6.1, and a §7 that lists
blocking open questions first with recommendations.

SPEC-0008 MUST COVER: structured extraction into blocks with locators and
offsets for the supported document/code classes (TXT, MD, HTML, PDF, DOCX,
XLSX, PPTX, ODT, RTF, EPUB, EML/MBOX), OCR provenance and the scanned path,
language ID, token/structure-aware chunking and the in-document heading path
(never the filename), the chunking key/version, ADR-0024 code indexing
opt-in, timeout/memory/panic isolation and fuzz targets, typed errors, and
privacy. Requirements EARS tagged WP-3.4/WP-3.5/WP-3.9, named tests, and a
§7 with recommendations for extractor alternatives, chunking parameters,
and worker-process isolation.

CROSS-SPEC: keep SPEC-0006 as the owner of storage/generations and SPEC-0009
as the owner of OCR packs; do not duplicate their requirements. Every
requirement must be testable and match a named test or benchmark gate.

DONE: two Draft PRs with the requirement-to-test matrix and proposed records
(spec index rows Draft, plan §16). Never set Accepted. STOP if the
architecture contradicts itself or the plan/specs conflict; record the
conflict in §7 and report.
```

### Lane P11: WP-2.9, vector store and quantization bake-off

```text
WORK PACKAGE: WP-2.9 per plan §7, candidates §9, methodology §7-§8. Compare
the exact f32 scan against flat int8 + f32 rescoring, binary Hamming +
rescoring, USearch HNSW, sqlite-vec, and conditional LanceDB behind the
WP-2.5 `VectorIndex`, jointly with Matryoshka truncation. Record quality,
recall, latency, RSS, disk, and update cost; draft the ADR. The exact f32
default stays until the ADR is accepted.
RUNS ON: this workstation. BRANCH: wp/2.9-vector-bakeoff. STARTS AFTER:
WP-2.5 merged and the WP-2.6 finalists/embeddings are available.
FINALISTS (WP-2.6 Stage A, 2026-11-29 report
`docs/benchmarks/results/2026-11-28-embedding-bakeoff/summary.md`): compact
`bekko-a8m`, `bekko-a25m`, `granite-97m-r2`; mid
`gte-multilingual-base`, `arctic-m-v2`, `granite-311m-r2`. Prefer the cached
Stage A vectors when their dimension/space matches the candidate; otherwise
generate and pin them under the report directory (never in the repo).
READ: candidates §9/§12; methodology §7, §8.2-§8.5; SPEC-0006 R20-R24,
§4.4, §5.4; WP-2.5 `VectorIndex`/`VectorSpace`; ADR-0019/0020/0022/0023.

OWNED PATHS: `crates/seeky-store` (challenger vector adapters behind
off-by-default features; exact f32 default untouched; no dimension constant),
`crates/seeky-core` only for a shared contract type, `tools/seeky-bench/
configs/`, `docs/benchmarks/results/<YYYY-MM-DD>-vector-bakeoff/`,
`docs/benchmarks/candidates.md §9`, root `Cargo.toml`/`Cargo.lock` only for
ADR-0022-checked `usearch`, `sqlite-vec`, and conditional `lancedb`.
Do not change the default, plan, CHANGELOG, audit, other specs, apps,
tools/model-export, or CI. Propose records in the PR.

CONTENT/TESTS: Stage 0 licence refresh; implement challengers behind the
trait; conformance suite for every backend; dimension/space/non-finite
rejection; quantized-vs-f32 recall and nDCG parity at the documented
tolerances; Matryoshka dims; Stage A quality on a fixed dev set and Stage B
on T1/T1-emulated (label provisional if emulated). Never use `test`.
DONE: report + ADR draft with the measured winner or an explicit tie; WP-2.9
stays In progress until the ADR is accepted. PR with PROPOSED RECORDS.
STOP: a licence is not ADR-0022-allowed, a new dependency beyond the brief is
needed, T1/T1-emulated is unavailable for every Stage B number, or the
default/goldens would change; report.
```

### Lane P12: WP-2.10, chunking bake-off

```text
WORK PACKAGE: WP-2.10 per plan §7, candidates §11, methodology §7-§8.
Compare the as-built 1,200/200 character chunking with token windows,
structure-aware blocks, and an in-document heading-path header (never the
filename) using the WP-2.6 finalist tokenizer(s). Record quality, indexing
throughput, disk, and retrieval impact; draft the ADR. The as-built chunking
stays until the ADR is accepted.
RUNS ON: this workstation. BRANCH: wp/2.10-chunking-bakeoff. STARTS AFTER:
the WP-2.6 finalists/embeddings and tokenizers are available **and WP-3.4 is
merged** (both change `crates/seeky-extract` chunking).
READ: candidates §11; methodology §2.5, §7, §8.2-§8.5; SPEC-0006 §4.3;
SPEC-0008 when Accepted; ADR-0022/0023; docs/architecture/indexing.md.

OWNED PATHS: `crates/seeky-extract` (chunking variants and tests),
`crates/seeky-engine` only for chunking wiring, `tools/seeky-bench/configs/`,
`docs/benchmarks/results/<YYYY-MM-DD>-chunking-bakeoff/`,
`docs/benchmarks/candidates.md §11`. Do not change the default, plan,
CHANGELOG, audit, other specs, apps, tools/model-export, or CI.

CONTENT/TESTS: deterministic chunk boundaries and chunking keys; property
tests for no text loss/overlap bounds; tokenizer-aware limits; heading-path
header never includes the filename; block/locator preservation; Stage A/B
quality and throughput; never use `test`.
DONE: report + ADR draft; WP-2.10 In progress until accepted. PR with
PROPOSED RECORDS.
STOP: a licence is not ADR-0022-allowed, a new dependency beyond the brief is
needed, WP-2.6 is unavailable, or the default/goldens would change; report.
```

### Lane P13: SPEC-0012 and SPEC-0013 drafts (Phase 5/6 prerequisites)

```text
TASK: write **Draft** SPEC-0012 (execution-provider abstraction and NPU
acceleration) and SPEC-0013 (slim provisioning and distribution) from
docs/specs/_template.md. Do not implement, accept, or publish anything. The
publishing/signing hard stops remain human-only; the spec may describe the
pipeline without creating keys or accounts.
RUNS ON: anywhere. BRANCH: spec/0012-0013-phase56 (two Draft PRs).
READ: plan §7 Phases 5 and 6, §13; architecture/inference-and-models.md,
distribution-and-provisioning.md, overview.md; SPEC-0002 §9, SPEC-0005
§4.1-§4.4, SPEC-0006 §4.3; ADR-0016, ADR-0019, ADR-0022, ADR-0025; the WP-0.6
gate report; methodology §8.6/§8.7; AGENTS.md.

OWNED PATHS: docs/specs/SPEC-0012-execution-providers-and-npu.md and
docs/specs/SPEC-0013-provisioning-and-distribution.md only. Nothing else.
Propose spec-index/plan/CHANGELOG records in the PRs.

SPEC-0012 MUST COVER: `ProviderKind`/EP abstraction; explicit-path ORT
loading and no `PATH` mutation; hardware detection and a measured, reversible
provider policy (`Auto` stays CPU until validated); parity-on-load and
automatic CPU fallback; per-workload measurement with energy awareness
(ADR-0025), NPU shape buckets and compiled-model caches; Intel OpenVINO EP,
Qualcomm QNN, AMD VitisAI, Apple CoreML, Windows ML; the native-OpenVINO
comparison/fate (WP-5.2); CUDA frozen/removal; typed events/errors/privacy;
named tests and benchmark gates R3/R6/S5 and the NPU parity criteria.
Requirements EARS tagged WP-5.1-WP-5.7.

SPEC-0013 MUST COVER: asset manifest v2 and Ed25519 signing/verification;
the CI-only publish pipeline (no keys in the repo); resumable download,
hash/signature verification, atomic install, versioned cache, repair, offline
bundle import/removal; lexical-first capability events and coverage per root;
model/licence/notice metadata and the third-party notices view; size gates
D1/D2/O3; local-first/no user content in requests; typed failures and
fault-injection tests. Requirements EARS tagged WP-6.1-WP-6.5; WP-6.6 stays
the maintainer's clean-VM validation.

CROSS-SPEC: do not duplicate SPEC-0005's manifest/inference traits or
SPEC-0006's storage; reference them. Every requirement is testable and has a
named test or benchmark gate. Mark both Draft. STOP on a conflict or an
unclear licence/security decision; record it in §7 and report.
```

### Lane P14: SPEC-0009 OCR asset-pack draft

```text
TASK: write **Draft** SPEC-0009 (OCR asset pack: CPU default tier, optional GPU
pack) from docs/specs/_template.md. Do not implement, accept, or select a
default OCR model; WP-3.8's bake-off decides. Branch: spec/0009-ocr-pack.
READ: plan §15.3 WP-2.11 and WP-3.8; SPEC-0007 (ImageOnly outcome, jobs,
governor), SPEC-0008 R23/R24 and §7 (the OCR deferral), SPEC-0005 §4 (manifest,
InferenceEngine, components), SPEC-0006 §4 (generations, channels, commands),
SPEC-0002 §9 (events/privacy), ADR-0021, ADR-0022, ADR-0025, ADR-0019;
architecture/indexing.md and inference-and-models.md; methodology O1-O4 and
§8.6; the WP-2.11 screening report under docs/benchmarks/results/.

OWNED PATHS: docs/specs/SPEC-0009-ocr-asset-pack.md only. Propose spec-index and
plan records in the PR; do not touch code, other specs, CI, or deny.toml.

MUST COVER: the `OcrEngine` trait and its place beside SPEC-0005's components
(no second inference engine, ORT or the OS runtime only as already screened);
the CPU default tier (PP-OCRv6 tiny/medium, `Windows.Media.Ocr` availability
rule) and the optional GPU pack as separate asset classes with CPU parity and
fallback; per-page provenance (`OcrPageRecord`: page, engine id, confidence,
revision) and the re-OCR rule when engine/revision or page pixels change;
candidate threshold and the `ImageOnly`/`TextOnly` outcome; PDF page rendering
(PDFium) and image decoding with typed failures; language coverage (pt/en) and
what happens for an unsupported language; resource budgets: memory ceiling,
concurrency, cancellation, search preemption, O1-O4 gates and the §8.6 GPU
margin; privacy (no page pixels or text leave the machine, no telemetry);
typed events/errors; manifest/asset identity and licence metadata (ADR-0022),
with provisioning mechanics left to SPEC-0013; named tests for every
requirement (fixtures synthetic and committed; OCR accuracy itself is a
benchmark gate, never a unit test).

Scope: WP-2.11's remaining GPU tier and the WP-3.8 integration. Requirements
EARS tagged WP-2.11/WP-3.8. Mark Draft. STOP if a licence is unclear, an engine
choice would be forced before the bake-off, or the spec would duplicate
SPEC-0013's provisioning contract; record it in §7 and report.
```

### Lane P15: SPEC-0010 and SPEC-0011 drafts (Phase 4 prerequisites)

```text
TASK: write **Draft** SPEC-0010 (ranking pipeline) and **Draft** SPEC-0011
(snippet engine) from docs/specs/_template.md. Do not implement, accept, or
change any default. Branch: spec/0010-0011-phase4.
READ: plan §15.3 WP-4.1-WP-4.12; SPEC-0002 §4 and v2 §10 (progressive sessions,
`RankingConfig`, stage budgets); SPEC-0003 (metrics), SPEC-0006 §4.4 (retrievers,
filename), SPEC-0005 (embedders, reranker components), ADR-0003 (RRF baseline),
ADR-0019, ADR-0023, ADR-0024, ADR-0027 (progressive reranking budget);
architecture/retrieval-engine.md; methodology §5-§9 (R3, Q2, Q4, Q6, Q7, S1-S5,
B3).

OWNED PATHS: docs/specs/SPEC-0010-ranking-pipeline.md and
docs/specs/SPEC-0011-snippet-engine.md only. Propose spec-index/plan records in
the PR.

SPEC-0010 MUST COVER: the `seeky-search` stage modules and `RankingConfig`
(deterministic, versioned, hashed into the run); query analysis and routing
(quoted, identifier, filename-like, inline pt/en date filters, query class);
retrieval across lexical/vector/filename channels with per-channel caps; fusion
(ADR-0003 RRF baseline and the challengers WP-4.7 measures) with no raw
cross-modal score comparison; document layer (grouping, aggregation, signal
ablations); near-duplicate detection (SimHash index-time, passage dedupe,
boilerplate down-weighting); length-bias correction; progressive stages
Instant/Hybrid/Refined as SPEC-0002 v2 owns them (reference, do not redefine);
reranker integration mechanics (adaptive budget, score cache, fail-open) with
ADR-0027; MMR diversity and final limits; cancellation; typed stage events and
privacy; property tests for the invariants (stage monotonicity, deterministic
tie-break, dedupe idempotence, no duplicate document ids, bounded work) and
gate rows Q2/Q4/Q6/Q7/R3/S1-S5. Requirements EARS tagged WP-4.1, 4.2, 4.4-4.9.

SPEC-0011 MUST COVER: snippet extraction over an extracted document and a query
(locator/offset fidelity, multi-passage documents, CJK/whitespace, no HTML
injection, locale-independent), the heuristic baseline and the bake-off
scorer interface (bi-encoder/cross-encoder challengers) with the fallback rule,
latency budget (S3/S4), typed failures for missing offsets, and named tests.
Requirements EARS tagged WP-4.10.

CROSS-SPEC: never contradict SPEC-0002 v1/v2, ADR-0003/0019/0023/0027; a fusion
default changes only through the WP-4.7 bake-off and an ADR. Mark both Draft.
STOP on a conflict; record it in §7 and report.
```

### Lane P16: SPEC-0015 release, packaging, and signing draft

```text
TASK: write **Draft** SPEC-0015 (release, packaging, and signing) from
docs/specs/_template.md. Do not create keys, certificates, accounts, or publish
anything; those are maintainer-only actions the spec must name as such.
Branch: spec/0015-release.
READ: plan §15.3 WP-9.1/WP-9.2 and Phase 9; SPEC-0013 (asset manifest v2,
Ed25519 client trust, the publish contract, repair/offline bundle), SPEC-0002 §2
and §9 (frozen API, privacy), ADR-0008 (no sidecar/server), ADR-0011/0018
(provisioning), ADR-0022 (licences/notices), ADR-0029 (delegated gates); the
vision; architecture/distribution-and-provisioning.md; AGENTS.md §7; the WP-0.6
and B-report evidence requirements; methodology gates (D1/D2, O3, S*, Q*).

OWNED PATHS: docs/specs/SPEC-0015-release-packaging-and-signing.md only.
Propose spec-index/plan records in the PR; touch nothing else.

MUST COVER: the installer matrix (Windows MSI/NSIS, macOS DMG, Linux
AppImage/deb), the artifact identity (SHA-256, version, build provenance), code
signing as a maintainer/CI-secret action (no key or certificate in the repo),
reproducible-build rules (deterministic archives, pinned toolchain, no
timestamps), update/notice manifest publication that accompanies a release, and
the release checklist (budgets, Q gates, reports, licences, CVEs, notes,
manifest) executed together. Name the trust boundary with SPEC-0013 (client
verifies Ed25519 asset signatures; the release installer signature is separate)
and with SPEC-0016 (optional visual pack assets). Include privacy (no
telemetry, no auto-update that phones home; update checks, if any, are
manifest-only), offline install, uninstall/repair, and typed failure behaviour.
Every requirement needs a named test, inspection, or gate; signing/publishing
steps that only the maintainer can run are marked `[human]` and excluded from
agent tests. Requirements EARS tagged WP-9.1/WP-9.2; WP-9.3 (docs) and WP-9.4
(GA gate) stay out of scope except for references.

Mark Draft. STOP and record in §7 if a required key/certificate/account action
would otherwise be implied, or if the release contract conflicts with
SPEC-0013; report.
```

### Lane P17: WP-3.1 durable jobs, scheduler, and governor

```text
TASK: implement **WP-3.1** against the Accepted SPEC-0007 (job queue, scheduler,
resource governor, status/control surface, v1 façade). Read SPEC-0007 fully and
its R1-R42; implement only what WP-3.1 owns.
RUNS ON: this workstation. BRANCH: wp/3.1-indexing-scheduler (PR #43 merged).

READ: SPEC-0007 (all), SPEC-0002 v1 §4 (frozen API) and v1.1, SPEC-0006 §4.5
command list (v0.3), ADR-0005, ADR-0015, ADR-0019, ADR-0025, AGENTS.md §6.

OWNED PATHS: crates/seeky-core/src/indexing/** (new module and its exports in
lib.rs), crates/seeky-engine/src/** (scheduler, governor, status, control, the
v1 façade in `Engine::open`/`index_path`/`cancel_indexing`), the SPEC-0007 §4.6
store additions in crates/seeky-store/** including migration v3, their tests,
and `Cargo.toml` edits strictly required for those crates. Do NOT touch
crates/seeky-extract, crates/seeky-search, crates/seeky-infer, the UI, CI,
deny.toml, specs, ADRs, or the plan.

MUST: the `(root_id, rel_path, lane, generation_id)` job key and migration v3
with every listed value on preserved rows; the two-speed lanes with the
priority/aging rule; bulk scan coalescing and the debounce owned by the watcher;
the governor (background priority, CPU share, search preemption with no lock
held across inference or user-file I/O, battery policy, memory ceiling; modes
default/full-speed/paused per ADR-0025, discrete GPU never in default mode);
single store writer; lock-file acquired in `Engine::open` before `Store::open`;
cache-miss recompute path; crash recovery both sides of the embedding commit;
live `Removed` deletion (R42); typed `IndexerEvent`/`IndexerError` with the v1
`IndexProgress { file, message }` carve-out; status bounded and lock-free; the
v1 façade mapping.

TESTS FIRST, named per requirement (`// SPEC-0007-Rn`): the store migration
tests, scheduler ordering/aging/preemption (fake timers, no sleeps), governor
mode matrix, crash replay both sides, lock refusal leaves an empty dir
untouched, live removal, and the v1 façade. Keep the smoke gate and goldens
untouched: `ORDER BY f.modified DESC, f.title, p.id` must not change.

STOP: a change needs another crate's files, a new dependency, an API v1
change, or the frozen payload changes; report to the orchestrator. A failing
check you did not cause is reported, never worked around.
Report: commits, test evidence (hardware-free and hw-tests), requirement IDs
covered, and the remaining WP items.
```

### Lane P18: WP-3.4 structured extraction, language ID, and chunking

```text
TASK: implement **WP-3.4** against the Accepted SPEC-0008. Read SPEC-0008 fully
and its R1-R24; implement only WP-3.4.
RUNS ON: this workstation. BRANCH: wp/3.4-extraction (PR #44 merged).

READ: SPEC-0008 (all), SPEC-0006 §4.5, SPEC-0007 R40 (the code-class gate is
the engine's, not this lane's), ADR-0012, ADR-0021, ADR-0022, ADR-0024,
AGENTS.md §6; the as-built `crates/seeky-extract`.

OWNED PATHS: crates/seeky-extract/** (parsers, registry, normalization,
language ID, chunking, fixtures) and the new extraction/chunking types in
crates/seeky-core (new module files plus their `lib.rs` re-exports). Do NOT
touch crates/seeky-engine, crates/seeky-store, crates/seeky-search, the UI, CI,
deny.toml, specs, ADRs, or the plan. Engine wiring and the SPEC-0008 gate are a
separate integration commit by the orchestrator.

MUST: blocks with byte/line locators and offsets over DOCX, PDF, ODT, RTF,
EPUB, EML, MBOX, Markdown/plain text, and the existing v1 formats; ODT/RTF/
EPUB/EML/MBOX added behind the same registry; NFC normalization with the exact
recorded deletions; de-hyphenation that records the join; document and
per-block language (document persisted, block metadata only); model-independent
chunking with the manifest-independent `ChunkStats` (no truncation count) and
the R19 locality/anchoring rules; type `TooManyChars`; partial results only per
R4 with `max_failed_records`; permanent skip outcomes for timeout/memory/panic;
`ExtractionStats` counters. New dependencies only if the spec's licence
deferral is satisfied and `cargo deny` passes; otherwise use the as-built crates.

TESTS FIRST, named per requirement (`// SPEC-0008-Rn`): per-format extraction
with committed synthetic fixtures, malformed/truncated/zip-bomb inputs (typed
errors, no panic), the `every_character_is_preserved_or_recorded_as_a_deletion`
property, chunk-locality/appending properties, MBOX partial records, and
language ID. PDF fixtures that need PDFium stay behind `hw-tests`; the logic
also gets a hardware-free test where possible. Do not add fuzz targets (WP-3.5).

STOP on a new dependency whose licence is unclear, a format the spec does not
name, or a change outside the owned paths; record and report.
Report: commits, test evidence, requirement IDs covered, deferred items, and
the fidelity-report inputs the WP-3.5/WP-3.6 work will need.
```

### Lane P19: WP-3.6 startup reconcile and journal screen

```text
TASK: implement **WP-3.6** against the Accepted SPEC-0007 (startup reconcile:
parallel stat walk; screen OS change journals as accelerators). Read SPEC-0007
fully, especially R30-R34 and the reconcile requirements; implement only
WP-3.6.
RUNS ON: this workstation. BRANCH: wp/3.6-reconcile (WP-3.1 merged).

READ: SPEC-0007 (all), SPEC-0006 §4.5, ADR-0005, ADR-0015, ADR-0022, ADR-0025,
AGENTS.md §6; plan WP-3.6 and gate I4; methodology §5.

OWNED PATHS: crates/seeky-engine/src/** (the reconcile walk and its wiring),
crates/seeky-core/src/** (new reconcile/batch types only), the store reads it
needs in crates/seeky-store/** (additive), their tests, and
`docs/benchmarks/results/2026-11-29-reconcile/`. Do NOT touch
crates/seeky-extract (another worker), crates/seeky-search, the UI, CI,
deny.toml, specs, ADRs, the plan, CHANGELOG, the audit, or `candidates.md`
without an ADR-0022 screen. Propose records in the PR.

MUST: a parallel stat walk that is bounded, cancellable, and yields to search;
size/mtime skip with the whole-second rule; the reconcile batch committed
through the single writer; a first-start and a crash-interrupted start both
converge; the I4 gate measured on `sdc-s` (files/s, p95 search latency during
reconcile, and the no-lock-held-across-IO rule). For the OS journals: screen
USN and FSEvents against the walk on this platform, and adopt one only if it
wins under methodology §5 and an ADR is written; otherwise record the screen
result and keep the walk.

TESTS FIRST, named per requirement (`// SPEC-0007-Rn`): fake-clock walk
ordering, crash-resume, cancellation, size/mtime skip, no duplicate enqueue,
and the I4 measurement harness. No sleeps as synchronization; hermetic temp
directories.

Green: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
(and with `--features hw-tests`), `cargo test --workspace`, `cargo deny check`.
The WP-1.8 smoke gate and the whole-second filename ordering must not change.

STOP: a journal needs a crate or feature beyond the brief without an ADR-0022
screen, or the default/goldens would change; report.
Report: commits, PR link, requirement IDs, I4 evidence, the journal screen
result, caveats, and proposed records.
```

### Lane P20: WP-3.5 extraction hardening and fuzz targets

```text
TASK: implement **WP-3.5** against the Accepted SPEC-0008 (R10-R12): wall-clock
deadlines, memory caps, panic isolation, one cargo-fuzz target per format
family with a committed seed corpus, and the malformed-file corpus. Read
SPEC-0008 fully, especially R10-R12 and §5.9.
RUNS ON: this workstation. BRANCH: wp/3.5-hardening (WP-3.4 merged).

READ: SPEC-0008 R10-R12 and §5.9, SPEC-0007 (job outcomes and the extraction
stage), SPEC-0001 §4.2/4.4, ADR-0015, ADR-0022, AGENTS.md §6; the merged
`crates/seeky-extract` and `crates/seeky-engine` extraction wiring.

OWNED PATHS: `crates/seeky-extract/fuzz/**` and `crates/seeky-extract/tests/**`
(new hardening tests and the seed corpus), the extraction deadline/memory-cap
wiring in `crates/seeky-engine/src/**`, and `docs/benchmarks/results/
2026-11-29-extraction-hardening/`. Do NOT touch chunking files owned by the
concurrent WP-2.10 worker, crates/seeky-store, crates/seeky-search, the UI,
deny.toml, specs, ADRs, the plan, CHANGELOG, the audit, or `.github/`
(the orchestrator adds the CI job after review). Propose records in the PR.

MUST: every extraction runs under a deadline, a memory cap, and panic
isolation; exceeding a limit keeps the previous document version and continues;
the typed `Timeout`/`MemoryLimit`/`PanicContained` errors; one fuzz target per
format family; a seed corpus with malformed and truncated variants; a
documented, provisional 12 CPU-hour-per-family-per-month budget fixed by the
report; the conformance suite passes for the in-process extractor and the fake
worker transport (R11); no panic on any committed malformed fixture.

TESTS FIRST, named per requirement (`// SPEC-0008-Rn`): fake clock, panic
containment, fake allocator gauge, the fuzz-target/corpus inspection, and the
transport conformance. The fuzz targets must build (`cargo fuzz build` if
libfuzzer is available; otherwise document the exact build command and run a
bounded smoke).

Green: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
(and with `--features hw-tests`), `cargo test --workspace`, `cargo deny check`.

STOP: a fuzz dependency or nightly-only feature is not available and cannot be
documented safely; report exactly what the orchestrator must add to CI.
Report: commits, PR link, requirement IDs, the CPU-hour budget basis, the CI
job text the orchestrator must add, and proposed records.
```

## 8. Where the unattended run ends

With ADR-0029 in force, the run decides and logs instead of pausing. It can
reach:

- **Phase 2 wave 1 (done):** WP-2.1 merged (SPEC-0005 R1-R19; PR #35) and the
  offline `tools/model-export` half of WP-2.2 merged (R24-R27, R29; PR #34).
- **Phase 2 wave 2 (done):** WP-2.4 merged (SPEC-0006 R1-R19; PR #37) and the
  WP-2.2 Rust integration merged (R28 cross-language test and R30
  deploy/confirm; PR #36).
- **Phase 2 wave 3 (done):** WP-2.5 index traits merged (SPEC-0006 R20-R24;
  PR #39). **Wave 4 (done):** WP-2.13 modality contracts merged (SPEC-0005
  R20-R23, SPEC-0006 R25-R30; PR #40). **Next:** WP-2.7/WP-2.8/WP-2.11
  screening lanes and the WP-2.6 Stage A report; WP-2.9/WP-2.10/WP-2.12
  follow WP-2.6; Phase 3 code needs Accepted SPEC-0007/0008 first.
- **Bake-offs:** WP-2.6 Stage 0/Stage A is running (report
  `docs/benchmarks/results/2026-11-28-embedding-bakeoff/`; Stage B/C await
  T1/T1-emulated). WP-2.7 to WP-2.12 start only after their dependencies in
  the plan §7 are done; the orchestrator writes their briefs from the Accepted
  specs and the methodology before launching them.
- **Maintainer queue:** WP-1.7 (T1 perf and B0), WP-1.8 activation, the Phase 0
  manual checks, hardware WPs, and any ADR-0022/ADR-0029 hard stop. Nothing
  else waits.

The run never marks a requirement Verified without its committed benchmark
report, never selects a model outside a bake-off, and never starts a work
package whose plan dependencies are not done.

## 9. Integration sprint (maintainer directive, 2026-11-30)

The maintainer's assessment: many v2 components are built and measured, but
the desktop app still runs most of the PoC path. On `main` at `1282370`:

- the structured extractor (`seeky_extract::InProcessExtraction`, WP-3.4) runs
  only when `SEEKY_CHUNK_PROFILE` is set for a benchmark; the default open
  path uses `AsBuiltExtraction`, which indexed 5,589 of 9,000 `sdc-s`
  documents in B0;
- no embedding model is named anywhere in the engine or shell (ADR-0042 now
  makes shipping one a matter of the WP-6.1/6.2 rework plus a maintainer
  publish, with no key or bucket); a build finds
  a model only through the dev override `SEEKY_MODEL_DIR`, so a user gets
  lexical and filename search only;
- the WP-2.6 recommendation (`bekko-a8m`, MIT, best deployed nDCG and the
  lowest RSS and size of the Stage B finalists) has no ADR, because Stage C
  waits on `sdc-v2`;
- SPEC-0014 v2 filters (R37-R41) and preview highlights and locators
  (R49-R52) are Open.

This section overrides the ordering of plan §16 "Next" until its exit check
passes. It changes no rule in AGENTS.md.

### Sprint rules (orchestrator)

1. **Every merged PR changes what the app does** under `npm run tauri dev` or
   in a release build, or is a direct prerequisite of a PR in this sprint
   that does. State the user-visible change in the first line of the PR body.
2. **No new bake-offs, screens, or measurement tooling** in this sprint: not
   WP-2.7/2.8 Stage B, not the WP-2.11 GPU tier, not ADR-0041, not new
   agreement or analysis scripts. The W1 and W2 proofs are the only
   benchmark work.
3. **`sdc-v2` runs as a background chain**: finish adjudicate, assemble,
   check, publish, and validate with the existing tools. Change pool or
   review tooling only when a step fails, and then only to fix that failure.
   When the adjudicator is served by vLLM (for example a hosted Qwen) and its
   log shows xgrammar `Failed to advance FSM`, run `pool_drafter adjudicate`
   with `--no-json-mode`: the request then carries no `response_format`, the
   reply is still parsed and validated, and the cache resumes unchanged.
4. **Records stay in the same commit as the work** (AGENTS.md §4 step 8), but
   a decision-log entry is written only for a real choice between options,
   not for routine progress. The morning report is at most 15 lines.
5. **Reversible over perfect.** A provisional default backed by the
   dev-split evidence already committed is preferred to waiting for a test
   split, provided its ADR names what would revert it (AGENTS.md §4,
   "Decide, record, continue").

Lanes W1, W2 and W4 run in parallel (their paths do not overlap except the
engine's default-model descriptor, where W1 merges first). W3 starts after
W1 and W2 merge.

### Lane W1: WP-3.4 engine wiring, the structured extractor by default

```text
TASK: make the structured extraction path the engine's default and finish
WP-3.4's engine half against the Accepted SPEC-0008: R6 (document/code
classification on the engine side, with SPEC-0007-R40), R8 (empty and
image-only documents keep a file row and filename entry with a typed reason),
and R16 (tokenizer estimate wired with the engine). Read SPEC-0008 fully.
BRANCH: wp/3.4-engine-wiring.

READ: SPEC-0008, SPEC-0007 R15 and R40, SPEC-0002 (golden rules), decision
log D-0015 (golden snapshots are versioned baselines), the B0 report
docs/benchmarks/results/2026-11-30-baseline-b0/report.md, AGENTS.md §6.

OWNED PATHS: crates/seeky-engine/src/** (the open path in engine.rs,
extraction.rs, chunker.rs), crates/seeky-engine/tests/**, the engine and
SPEC-0002 golden fixtures, docs/benchmarks/results/2026-11-30-extraction-wiring/.
Do NOT touch crates/seeky-extract (bugs found there are reported, not fixed),
the UI, CI, deny.toml, the plan, CHANGELOG, or the indexes.

MUST: `Engine::open` uses `InProcessExtraction` (with PDFium when configured)
whatever `SEEKY_CHUNK_PROFILE` says; the variable keeps selecting only the
chunking plan for benchmarks. `AsBuiltExtraction` is removed, or kept only
behind a test seam. Every Appendix A document format that the as-built path
skipped is now indexed. Goldens are re-captured as a new versioned baseline
per D-0015, with the diff explained in the PR.

TESTS FIRST (`// SPEC-0008-Rn`): an integration test that indexes one fixture
per Appendix A document format through `Engine` and finds each by a word it
contains; `empty_and_image_only_documents_keep_a_filename_entry` (R8); the
R6/R40 classification test through the engine; the existing smoke gate.

PROVE: one `sdc-s` index run, before and after: documents indexed out of
9,000 per format, passages, index time, and the `sdc-v1` dev weighted
nDCG@10 of the lexical config with 95 % CIs. Label the numbers "dev machine"
(T1-emulated is not required for this proof).

Green: AGENTS.md §5 Rust checks. The smoke gate may change only through the
`smoke-rebaseline` label, with the re-baseline explained.

STOP: a change is needed in crates/seeky-extract or crates/seeky-store; any
format loses coverage; a golden changes for a reason other than the
extractor switch.
Report: PR link, the per-format coverage table, the golden diff summary, and
proposed records (plan 3.4 row, SPEC-0008 statuses, CHANGELOG line).
```

### Lane W2: provisional default embedder and the B1 report (WP-2.12, part)

```text
TASK: give the engine a default text embedder and measure it. Write a
Proposed ADR "Default text embedding model (provisional)" with the next free
number: `bekko-embedding-v1-a8m` at the revision pinned in
docs/benchmarks/candidates.md, the official ONNX variant that passed WP-2.6
Stage B parity, CPU provider. The ADR cites the WP-2.6 Stage A and B
reports, says it is provisional until WP-2.6 Stage C runs on `sdc-v2`, and
names the revert rule: Stage C picks another finalist outside the confidence
interval, or the B1 report below shows a loss against B0. An acceptance
reviewer accepts it under ADR-0029 before the default is merged.
BRANCH: wp/2.12-default-embedder.

READ: the WP-2.6 reports in docs/benchmarks/results/, ADR-0019, ADR-0022,
ADR-0027, SPEC-0005 (manifest), SPEC-0013 (provisioning; R22 dev overrides),
tools/model-export/README.md, methodology §5 and §8.

OWNED PATHS: the new ADR file, tools/model-export/** (the bekko-a8m recipe
and parity vectors only), crates/seeky-provision/** (the catalog entry and
the default-pack descriptor), the default-model descriptor in
crates/seeky-engine/src/** (rebase on W1 first), and
docs/benchmarks/results/2026-11-30-b1/. No model weights in git.

MUST: a `model.json` manifest for bekko-a8m produced by tools/model-export,
with parity vectors; the provisioning catalog names it as the default text
embedder pack; a dev build with `SEEKY_MODEL_DIR` pointing at the exported
pack returns semantic results in the app. Publishing follows ADR-0042 (no
key, no bucket): once the WP-6.1/6.2 rework lands, the maintainer triggers the
publish workflow, publishes the draft `assets-<manifest_id>` release, and merges
the manifest PR. Those three steps are maintainer actions: queue them, do not
do them.

PROVE: the B1 report from docs/benchmarks/_report-template.md on `sdc-v1` dev
(and on `sdc-v2` dev if it is published before the run): B0 versus the
structured extractor plus bekko-a8m with RRF fusion; weighted nDCG@10 with
95 % CIs per category, p95 search latency, RSS, and index throughput. A tie
is reported as a tie.

STOP: the licence or revision in candidates.md does not match the files;
parity fails; B1 regresses Portuguese outside the CI.
Report: PR link, the ADR text, the B1 table, the queued publishing item, and
proposed records (plan 2.6 and 2.12 rows, ADR index, CHANGELOG line).
```

### Lane W3: semantic lane with the deployed model (after W1 and W2)

```text
TASK: close the parts of WP-3.2, WP-3.3 and WP-3.7 that wait on a deployed
embedder, now that the provisional ADR names one: the `sdc-s` reruns with
bekko-a8m (S5 indexing throughput, R3/R4, the WP-3.3 cache and rename
checks, the WP-3.7 generation build). Fix what the runs break; do not
redesign. The orchestrator writes the final brief (owned paths, green
commands) from the W1 and W2 reports and the original WP-3.2/3.7 briefs.
```

### Lane W4: desktop filters, then preview highlights (WP-7.5, then WP-7.7)

```text
TASK: implement SPEC-0014 v2 R37-R41 (filter chips mapped to
`MetadataFilter`, local validation, session path only, the `FilterReport`
display, keyboard rules), then R49-R52 (highlight segments from
`HitSnippet.highlights`, snippet-to-hit alignment, localized locator labels,
`open_document` versus `reveal_document`). One PR per work package, in that
order. BRANCHES: wp/7.5-filters, then wp/7.7-preview.

READ: SPEC-0014 v2 (all), SPEC-0002 (filter and snippet types), ADR-0012,
the merged WP-7.3 session client in apps/desktop/src/api/.

OWNED PATHS: apps/desktop/src/** and the en/pt catalogs. Do NOT touch
apps/desktop/src-tauri or any crate: if an engine or shell field the spec
needs is missing, stop and report the exact field.

TESTS FIRST (`// SPEC-0014-Rn`): unit tests with the fake transport for
validation, chip removal, the session-path rule, segment rendering, and
alignment across emissions. Manual check in both themes and both locales,
with screenshots in the PR.

Green: AGENTS.md §5 frontend checks (build, format:check, i18n:check,
test:unit).
Report: PR links, the requirement-to-test table, screenshots, and proposed
records.
```

### Lane W5: pinned manifest and GitHub release publishing (WP-6.1/6.2 rework)

```text
TASK: re-implement SPEC-0013 v0.5 R1-R5, R13, R15, and R16 for ADR-0042, so
that a model pack can reach users without a key or a bucket. Read ADR-0042 and
SPEC-0013 v0.5 fully. BRANCH: wp/6.1-pinned-manifest.

READ: ADR-0042, SPEC-0013 v0.5 (§3.1, §3.2, §4.1-§4.8, §5.1-§5.6, §6.1,
§6.3), the merged crates/seeky-provision and tools/seeky-publish, ADR-0022,
AGENTS.md §6.

OWNED PATHS: crates/seeky-provision/** (including the new
`manifests/<channel>.json`, which starts as a manifest with no assets until
W2's pack is published), tools/seeky-publish/**, and a new
`.github/workflows/publish-assets.yml` (`workflow_dispatch` only,
`contents: write` for that job only, creates a draft release). Do NOT touch
crates/seeky-engine (W1 and W2), the UI, deny.toml, the SPEC-0015 release tool
(R29/R31 are WP-9.x), the plan, CHANGELOG, or the indexes.

MUST: the release build embeds the committed manifest bytes and never fetches
a manifest, key, or signature. Requests are `<source>/<sha256>`, and redirects
are followed only to HTTPS. Bundles are hash-named entries. `ManifestRejected`
replaces `SignatureRejected`. The debug-only `dev_manifest` override warns and
is recorded. The publisher uploads to the draft release `assets-<manifest_id>`
behind a store trait with a fake, re-downloads and re-hashes every file, and
writes the manifest last. The Ed25519 code stays dormant or is removed, and no
release path calls it.

TESTS FIRST: every SPEC-0013 v0.5 §6.1 row for R1-R5, R13, R15, and R16, named
as listed. Keep R8-R12 and R14 green unchanged.

Green: AGENTS.md §5 Rust checks, including `cargo deny check`.
STOP: a new dependency is needed; GitHub's download host behaves in a way R8
cannot handle (report what you observed; do not work around it); a change is
needed outside the owned paths.
Report: PR link, requirement-to-test table, the workflow text, and proposed
records (plan 6.1/6.2 rows, SPEC-0013 statuses, CHANGELOG line).
```

W5 runs in parallel with W1, W2, and W4 (no shared paths). The maintainer's
first publish follows W5 and W2.

### Exit check (maintainer, manual)

The sprint ends when the maintainer runs the dev build on a folder of mixed
real documents and sees: every Appendix A document format indexed, semantic
hits for a paraphrased Portuguese query and an English one, filter chips that
narrow the results, and highlighted snippets. Until the pack is published,
the model is supplied through `SEEKY_MODEL_DIR`.

## 10. WebGPU wave (maintainer direction, 2026-11-30, ADR-0053)

[ADR-0053](../../adr/0053-webgpu-replaces-cuda.md) replaces the CUDA wave with an
opt-in **WebGPU** acceleration pack: the **same** default models, on Windows x64
(D3D12), Linux x64 (Vulkan), and macOS arm64 (Metal), through ONNX Runtime's
native WebGPU execution provider. The plugin and ONNX Runtime are MIT and are
normal Seeky assets; there is no NVIDIA origin, vendor terms acceptance, or CUDA
code in 1.0. WP-5.8/5.9/6.7/7.11 and the CUDA spec revisions are cancelled and
kept only as history.

The probe on the maintainer workstation (RTX 3090, ORT 1.32.0, WebGPU 0.6.0,
deployed Bekko A8M) passed parity at mean cosine 0.999867 and placed all 25
MatMul nodes on WebGPU; the 512-token batch-1 p95 was 4.21 ms vs 21.83 ms on
CPU. These are model-level numbers, not the WP-5.11 gate.

### Orchestrator prompt (WebGPU wave)

You are the ORCHESTRATOR for the WebGPU wave on Seeky. Read `AGENTS.md`, then
ADR-0053, SPEC-0012 v0.6, SPEC-0013 v0.8, SPEC-0014 v0.7, and the plan's Phase 5
and §15.3 rows.

GOAL: deliver ADR-0053 end to end: the WebGPU provider (WP-5.10), the WebGPU
pack provisioning (WP-6.8), the Settings surface (WP-7.12), and the WP-5.11 gate
report. The spec revisions and the provider skeleton are already in the branch;
verify them, finish them, and do not re-open the CUDA design.

ORDER: WG2 (WP-5.10) and WG3 (WP-6.8) can run in parallel only if their paths do
not overlap; WG4 (WP-7.12) waits for both; WG5 (WP-5.11) runs on this
workstation's GPU after WG2/WG3 and writes the report.

HARD RULES:
- CUDA is removed: no `ProviderKind::Cuda`, `Backend::Cuda`, `cuda-poc`,
  `CudaFrozen`, CUDA pack, NVIDIA origin, or `vendor_user_accepted` runtime.
- WebGPU is never default or required; `Auto` selects only after parity and a
  measured win; CPU remains the last candidate.
- Do not relax parity, a locked budget, or the D2 gate; GPU numbers are reported
  separately.
- Do not claim a speedup until the WP-5.11 report is committed.
- The plugin is loaded from an absolute asset-cache path; no `PATH` or loader
  environment mutation.
- Do not publish a release, installer, or asset; the maintainer does that.

### Lane WG1: superseding documents (done in this branch)

TASK: ADR-0053; SPEC-0012 v0.6 (R39–R46, R31–R38 superseded), SPEC-0013 v0.8
(R39–R45), SPEC-0014 v0.7 (R80–R86), SPEC-0005 v1.2 (`WebGpu` kind), plan rows,
decision log D-0157–D-0159, vision/architecture/methodology, and the CUDA wave
retirement. Owned paths: `docs/**`, `AGENTS.md`, `CHANGELOG.md`. No product code.

### Lane WG2: WP-5.10, the WebGPU execution provider

BRANCH: `wp/5.10-webgpu-provider`. Owned paths:
`crates/seeky-core/src/{infer.rs,lib.rs,provider.rs,indexing.rs,provider/tests.rs}`,
`crates/seeky-infer/src/{webgpu.rs,session.rs,runtime.rs,provider/**,lib.rs}`,
`crates/seeky-infer/Cargo.toml`, `crates/seeky-infer/tests/**`,
`crates/seeky-engine/src/{provider.rs,engine.rs,config_snapshot.rs}`,
`crates/seeky-engine/src/provider/**`, `crates/seeky-engine/src/indexing/governor.rs`,
`crates/seeky-engine/tests/{generations.rs,settings_surfaces.rs,common/**}`,
`Cargo.toml`, `Cargo.lock`.

MUST:
- Keep `ProviderKind::WebGpu`/`Backend::WebGpu`; register the plugin through
  `Environment::register_ep_library` + `SessionBuilder::with_devices`; use ORT
  1.32.x with `ort` 2.0.0-rc.15; no legacy provider-name call.
- Keep parity-on-load, CPU fallback, measured `Auto`, typed refusals, and the
  power rule; apply `providers.use_gpu_for_background_indexing` in
  `SelectionInputs`.
- Delete every CUDA path and the freeze test; add `no_cuda_implementation_or_1_0_surface`.
- Write the R39–R45 unit tests first; add the `hw-tests` plugin registration and
  CPU-reference check.
- Green: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, `cargo deny check`.

### Lane WG3: WP-6.8, WebGPU pack provisioning

BRANCH: `wp/6.8-webgpu-pack`. Owned paths:
`crates/seeky-provision/**`, `crates/seeky-core/src/provision.rs`,
`crates/seeky-engine/src/provision_pack.rs`, `tools/seeky-publish/**`,
`crates/seeky-provision/manifests/**`, `bench/**` only if a fixture requires it.

MUST:
- Model the pack as a normal MIT `ExecutionProvider` asset with per-platform
  `AssetFile`s; no vendor origin, terms record, archive, or acceptance.
- Add the Windows x64/Linux x64/macOS arm64 selection, atomic install/remove,
  the ORT 1.32.0 runtime asset, publisher pins, and size reporting outside D2.
- Use synthetic files in tests; never commit a real plugin binary or model.
- Green: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, `cargo deny check`.

### Lane WG4: WP-7.12, WebGPU pack in Settings

BRANCH: `wp/7.12-webgpu-settings`. Owned paths:
`apps/desktop/src/**`, `apps/desktop/tests/**`, `apps/desktop/src-tauri/src/**`,
`apps/desktop/src-tauri/capabilities/**`, `docs/user/**`.

MUST:
- Render the WebGPU pack row on the supported platforms with size, installed
  size, MIT licence, and the "results do not change" statement; no vendor terms.
- Wire install/remove/progress, `WebGPU` in the provider override, the
  background-indexing switch, the one-time offer, and localized refusals.
- Retire `settings.backend.cuda.*`, `cuda_frozen`, and "FP16 Gety export"; add
  the `en`/`pt` keys from SPEC-0014 §4.16.
- Green: `npm run build`, `npm run format:check`, `npm run i18n:check`,
  `npm run theme:check`, `npm run test:unit`; manual two-theme/two-locale check.

### Lane WG5: WP-5.11, WebGPU gate report

BRANCH: `bench/5.11-webgpu-gate`. RUNS ON: this workstation's GPU, on AC power.
Owned paths: `docs/benchmarks/results/<date>-webgpu-gate/**`,
`docs/benchmarks/methodology.md` only if a method correction is required.

MEASURE (same commit, same corpus, CPU and WebGPU in the same run): parity per
component; indexing passages/s on `sdc-s` with 95 % CI for T2 CPU and WebGPU;
batch-1 query p50/p95; S5 with WebGPU indexing active; R6 with the pack
installed and a warm cache; peak RSS and VRAM; pack download/installed bytes per
platform; GPU model, driver, Dawn backend, ORT, and plugin versions. Report the
provider split (WebGPU vs CPU nodes) but never treat node count as parity.
The gate passes only at parity, ≥ 2.0× T2 CPU indexing throughput, S5 ≤ 1.5,
and R6 ≤ 3 s. If it fails, the pack is not offered in 1.0 and a superseding ADR
records why.

## 11. Wave N: OCR wiring, Settings surfaces, search history, hardening (2026-11-30)

This wave runs **alongside the WebGPU wave (§10)**. Its goal is what a user of
1.0 notices: scanned PDFs and images become searchable (WP-3.8), Settings
stops showing placeholders (WP-7.6), search history exists (WP-7.10,
ADR-0045), and two open security findings close (WP-8.2/WP-8.4). It changes
no rule in AGENTS.md; §1 is the orchestrator's standing loop.

### Path ownership and order across both waves

Several lanes need the same crates. These single-writer rules decide the
order; the orchestrator never runs two lanes that own the same path.

| Shared path | Order of writers |
|---|---|
| `crates/seeky-infer/**` | N1a (OCR engine) → WG2 (WebGPU provider) |
| `crates/seeky-engine/src/{engine.rs, lib.rs, config_snapshot.rs, capability.rs}` | N2a (Settings surfaces) → N4-engine (F-2 watch batch) → CU2 / CU3 → N1c (OCR scheduling) |
| `crates/seeky-store/**` | N4 (`db.rs` only) and N3b (`history.rs`, schema) may run together (disjoint files); N1c (OCR passages) after both |
| `crates/seeky-provision/**` | CU3 → N1d (OCR pack entry) |
| `docs/specs/SPEC-0014-*` | CU1 → N3a (history addendum) |
| `apps/desktop/**` | N2b → N3c → CU4 → N1d (the OCR switch); whichever is ready first among N3c and CU4 may go first |

A one-line `mod` or `pub use` in a crate's `lib.rs` is an allowed shared
touch; the orchestrator resolves it on rebase.

Start now, in parallel: **CU1**, **N1a**, **N2a**, **N3a is blocked by CU1**,
**N4**. At most two of these compile the full workspace at once (N1a, N2a,
N4 do; CU1 does not).

### Orchestrator prompt (wave N)

Paste everything inside the block into the same orchestrator session that
runs the WebGPU wave, or into a new one.

```text
You are the ORCHESTRATOR for wave N on Seeky (GitHub: bgeneto/seeky), which
runs alongside the GPU and data wave. Your session is at the repository root on
`main`, clean and equal to origin/main.

Read first, fully: AGENTS.md (binding); docs/plans/agent-briefs.md §1 (your
standing loop and NEVER list), §3 (worker preamble), §10 (WebGPU wave) and §11
(this wave, including its path-ownership table); the plan
docs/plans/seeky-implementation-plan.md §7, §15.3 rows 3.8, 7.6, 7.10, 8.2,
8.4, and §16; ADR-0045 and ADR-0049; SPEC-0009, SPEC-0014, SPEC-0002,
SPEC-0008.

GOAL: run lanes N1a-N1e, N2a-N2b, N3a-N3c, and N4 to merged, together with
the WebGPU lanes WG1-WG5, using the §1 LOOP. The §11 ownership table is
binding: never start a lane while another running lane owns one of its
paths; when two lanes are ready for the same path, prefer the one listed
first in the table. Run at most 5 workers at once and at most 2 that compile
the full workspace. Benchmark lanes (N1e, CU5) run on this workstation in a
quiet window, never next to a compiling lane.

Specs: N3a is a spec lane. When its PR is ready, start an acceptance
reviewer in a separate session (a different model family when available)
with AGENTS.md §4 step 2. Fill the accepted IDs into N3b and N3c (replace
"<from N3a>") in a `docs(plan): wave N requirement IDs` commit before
launching them.

Integrate each PR per §1 step 5 and record per AGENTS.md §4 step 8 in one
bookkeeping commit per PR (plan §15.3 rows, §15.2, §16, CHANGELOG, specs and
ADR indexes, conformance audit and h1-security-review findings).

HARD STOPS for this wave (plan §16 Maintainer queue; keep the others moving):
publishing an assets release or merging a manifest that adds the OCR pack;
the F-1 network-root policy; manual two-theme/two-locale UI checks; any
dependency not allowed by ADR-0022.

Stop when every lane of §10 and §11 is merged or blocked only by a hard
stop. Report: PRs merged, lane states, decision-log entries added, the OCR
Stage B/C verdict, and the Maintainer queue with options and
recommendations.
```

### Lane N1a: WP-3.8 slice 1, the OCR engine on ONNX Runtime

```text
TASK: implement SPEC-0009 R2, R6, R7, R8, R9 (and R27's engine-load half)
for the ADR-0049 default: PP-OCRv6 tiny detection + recognition on ONNX
Runtime behind `OcrEngine`. BRANCH: wp/3.8-ocr-engine.

READ: ADR-0049, ADR-0019, SPEC-0009 v0.5 (§3, §4, §5, §6.1), SPEC-0005 §4.1
(manifest, parity-on-load), crates/seeky-infer/src/{ocr.rs, manifest.rs,
session.rs, runtime.rs}, crates/seeky-core/src/infer.rs (OCR traits),
tools/model-export (the OCR export and parity tooling), and
docs/benchmarks/results/2026-11-29-ocr-screening/.

OWNED PATHS: crates/seeky-infer/** (OCR modules, tests, fixtures),
crates/seeky-core/src/infer.rs (OCR types only), tools/model-export/**
(OCR manifest emission). Do NOT touch seeky-engine, seeky-extract,
seeky-provision, apps/desktop, or shared records. CU2 waits for this lane,
so keep it tight: merge, then stop.

MUST: the OCR manifest is model-agnostic (no hardcoded tensor names, input
sizes, alphabet, or thresholds; P8); detection, box ordering, crop,
recognition, and CTC decoding are deterministic (R9); CPU provider only;
parity-on-load with the committed parity records; typed errors, no panic on
malformed images. Model weights stay outside the repository; tests use a
tiny synthetic graph or `SEEKY_MODEL_DIR` behind `hw-tests`.

TESTS FIRST: the SPEC-0009 §6.1 rows for R2, R6-R9 and R27 (load half),
hardware-free with fakes; `hw-tests` with the real tiny graphs on this
workstation (a committed synthetic page renders to the expected text).
Green: AGENTS.md §5 Rust checks plus the hw-tests command.
STOP: the tiny graphs fail parity under ORT CPU (report numbers; do not
change thresholds); a new dependency; a path outside OWNED PATHS.
Report: PR link, requirement-to-test table, hw-test output, proposed records.
```

### Lane N1b: WP-3.8 slice 2, candidate-page rasterization and image decoding

```text
TASK: implement SPEC-0009 R16, R17, R18 in seeky-extract.
BRANCH: wp/3.8-ocr-raster. May start with N1a (disjoint paths).

READ: SPEC-0009 v0.5 §3 R16-R18 and §4, SPEC-0008 (extraction contract,
deadlines, memory gauge, R10-R12), ADR-0032, crates/seeky-extract/**
(PDFium wrapper, GuardedExtraction), crates/seeky-extract/fuzz/.

OWNED PATHS: crates/seeky-extract/** (including fuzz targets and corpus).

MUST: rasterize only candidate pages, on demand, one page in memory at a
time, at the manifest-declared resolution; image files are single-page
documents; every decode runs under the extraction deadline and memory gauge;
oversized or malformed images fail with a typed outcome (no panic); add a
fuzz target for the image decoders and seed it.
TESTS FIRST: the §6.1 rows for R16-R18, malformed-input tests, and the new
fuzz target in the fuzz-smoke job's list.
Green: AGENTS.md §5 Rust checks; `cargo +nightly fuzz build` for the new
target.
STOP: a new image codec dependency (the workspace `image` crate is allowed);
a path outside OWNED PATHS.
Report: PR link, requirement-to-test table, proposed records.
```

### Lane N1c: WP-3.8 slice 3, OCR scheduling, outcomes, provenance

```text
TASK: implement SPEC-0009 R11-R15, R19-R22, R25-R28: the engine decides
which pages need OCR, schedules them under the governor, persists typed
outcomes and provenance, and indexes OCR text as `source = 'ocr'` passages.
BRANCH: wp/3.8-ocr-engine-wiring. Starts after N1a, N1b, N2a, CU2, CU3,
N3b, and N4 have released the engine and store paths (§11 table).

READ: SPEC-0009 v0.5, SPEC-0007 (jobs, governor), SPEC-0008-R23
(provenance), SPEC-0006 (store, generations), the merged N1a and N1b code,
crates/seeky-engine/src/{indexer.rs, indexing/**, engine.rs},
crates/seeky-store/src/{schema.rs, writer.rs}.

OWNED PATHS: crates/seeky-engine/src/{indexer.rs, indexing/**, engine.rs,
config_snapshot.rs}, crates/seeky-store/src/{schema.rs, writer.rs,
reader.rs}, crates/seeky-engine/tests/**.

MUST: OCR only for pages below `extract.ocr.text_threshold_chars_per_page`;
no OCR pack -> pages stay `ImageOnly` and the file stays findable by name
(R14); re-OCR only when engine id/revision/preprocessing changes (R20);
existing files, passages, and generations untouched by the migration (R21);
at most `ocr.concurrency` pages in flight; cancellation by pause, shutdown,
reindex, or staleness leaves no partial passages (R25); sessions released
after idle (R26); a load or runtime failure falls back per R27; no new event
stream (R28). Search never waits for OCR.
TESTS FIRST: the §6.1 rows for those IDs, with a fake `OcrEngine`;
integration tests through the `Engine` API; the smoke gate stays green.
Green: AGENTS.md §5 Rust checks.
STOP: a store migration that would rewrite existing passages; a path
outside OWNED PATHS.
Report: PR link, requirement-to-test table, proposed records.
```

### Lane N1d: WP-3.8 slice 4, OCR pack entry and the Settings switch

```text
TASK: the `OcrPack` provisioning entry (SPEC-0009 R6, SPEC-0013 asset class
`ocr-pack`) in the channel manifest, and the Settings switch for OCR
(SPEC-0014's optional-pack rows; on by default per ADR-0049).
BRANCH: wp/3.8-ocr-pack. Starts after CU3 (provision) and CU4 (desktop)
merge.

OWNED PATHS: crates/seeky-provision/manifests/**, crates/seeky-provision/
src/selection.rs (OCR class only), apps/desktop/src/settings/**, the en/pt
catalogs. The manifest entry is written for a maintainer publish; it is not
published by this lane.
MUST: licence and notice metadata (Apache-2.0) per ADR-0022; O3 (pack
<= 150 MB) reported; the switch shows the pack size and never downloads
without the user's action when OCR is off; en/pt strings.
TESTS FIRST: selection and manifest tests for the OCR class; component tests
for the switch with mocked IPC.
Green: AGENTS.md §5 (Rust and frontend).
STOP: the publish itself (hard stop); a path outside OWNED PATHS.
Report: PR link, tests, manifest diff, proposed records; the manual UI check
and the publish go to the Maintainer queue.
```

### Lane N1e: WP-3.8 slice 5, OCR Stage B/C on `dev` (this workstation)

```text
TASK: the SPEC-0009 R23/R24 report that confirms or supersedes ADR-0049:
O1-O4 on T1-emulated CPU, S2 and S5 with OCR running, retrieval impact on
the scanned-document slice of `sdc-v2 dev` (ADR-0047: decide on dev; never
`test`). BRANCH: bench/3.8-ocr-stage-bc. After N1c merges; quiet window.
OWNED PATHS: docs/benchmarks/results/<date>-ocr-stage-bc/**, and
tools/seeky-bench/** only if an OCR flag is missing.
VERDICT: per gate, numbers only; if ADR-0049 fails, draft the superseding
ADR for an acceptance reviewer. Never tune on `test`.
Report: PR link, verdict table, proposed records.
```

### Lane N2a: WP-7.6 engine and shell surfaces

```text
TASK: add the engine and shell surfaces that WP-7.6 is waiting for, so
SPEC-0014 R43, R45, R46, R62, R63 can be implemented: `get_notices`; pack
size and licence fields in `get_capabilities`; an `index.code_indexing`
getter and setter (SPEC-0008-R6, ADR-0024); a persisted GPU-offer dismissal
and reset (SPEC-0012-R10, SPEC-0014-R62; the same store serves the ADR-0050
WebGPU offer later); `providers: ProviderAvailability[]` with state, driver
version, and library bytes; and `set_provider_policy`.
BRANCH: wp/7.6-engine-surfaces. Runs now; CU2 and CU3 wait for it.

READ: SPEC-0014 v2 R42-R48, R62-R64 and its §7.4 transport addendum,
SPEC-0002 (engine API rules), SPEC-0012 R10/R11, SPEC-0013 R25-R27
(notices), SPEC-0008-R6, ADR-0024, ADR-0015, crates/seeky-engine/src/{lib.rs,
engine.rs, config_snapshot.rs, capability.rs, provider.rs},
crates/seeky-provision/src/notices.rs (read only),
apps/desktop/src-tauri/src/{lib.rs, projections.rs}.

OWNED PATHS: crates/seeky-engine/src/{lib.rs, engine.rs, config_snapshot.rs,
capability.rs, provider.rs}, crates/seeky-engine/tests/**,
apps/desktop/src-tauri/src/**, apps/desktop/src/api/** (types only). Do NOT
touch seeky-provision (read its public API only), seeky-infer, the Settings
view (N2b), or shared records.

MUST: projections are path-free (privacy rules of SPEC-0014 and SPEC-0012
R11/R29); `set_provider_policy` applies to new sessions without a restart
(SPEC-0012-R12); the code-indexing setter persists and triggers the
SPEC-0008-R6 behavior; every new command is in the shell allowlist and the
CSP is unchanged.
TESTS FIRST: engine integration tests per surface (named after the
SPEC-0014/SPEC-0008/SPEC-0012 IDs), shell projection tests, golden JSON for
each new projection.
Green: AGENTS.md §5 Rust checks plus `npm run build`.
STOP: a surface the specs do not define (report it with a proposal); a path
outside OWNED PATHS.
Report: PR link, ID-to-test table, the new command list, proposed records.
```

### Lane N2b: WP-7.6 Settings completion

```text
TASK: implement SPEC-0014 R43 (provider list), R45 (notices view), R46 (pack
size and licence), R62 (persisted offer dismissal), R63 (Index source code
control) in the Settings view on top of N2a. BRANCH: wp/7.6-settings-complete.
After N2a merges.
OWNED PATHS: apps/desktop/src/** (excluding src/api/** types that N2a
changed, which are read only), apps/desktop/tests/**, the en/pt catalogs.
MUST: ADR-0012 minimal UI; every string in en and pt; path internals stay
behind the existing explicit reveal.
TESTS FIRST: the SPEC-0014 §6.1 component tests for those IDs with mocked
IPC.
Green: `npm run build`, `npm run format:check`, `npm run i18n:check`,
`npm run test:unit`.
STOP: a missing engine surface (report it).
Report: PR link, ID-to-test table, screenshots in both themes and locales
(no personal paths), proposed records; the manual check goes to the
Maintainer queue.
```

### Lane N3a: WP-7.10 spec addenda (search history)

```text
TASK: write the SPEC-0002 addendum (engine API: record, list, delete one,
clear, retention of 180 days and 1,000 entries, the store table, privacy and
redaction rules) and the SPEC-0014 addendum (History list in the Search
view, Settings switch, keyboard behavior, en/pt keys) for ADR-0045.
BRANCH: spec/7.10-search-history. After CU1 merges (SPEC-0014 single
writer).
READ: ADR-0045 (binding), vision P3 and §4, SPEC-0002, SPEC-0014, SPEC-0006
(store, migrations), docs/specs/_template.md.
OWNED PATHS: docs/specs/SPEC-0002-engine-api.md,
docs/specs/SPEC-0014-desktop-experience.md.
MUST: history never leaves the machine and never enters logs, diagnostics,
or crash reports; it is cleared with the index only when the user asks;
every requirement has a named test.
Report: PR link, new requirement IDs, open questions, proposed records.
```

### Lane N3b: WP-7.10 history store and engine API

```text
TASK: implement the N3a engine and store requirements SPEC-0002-R50 through R60.
BRANCH: wp/7.10-history-engine. After N3a is Accepted.
OWNED PATHS: a new crates/seeky-store/src/history.rs plus its migration in
crates/seeky-store/src/schema.rs (additive only), a new
crates/seeky-engine/src/history.rs holding the `impl Engine` history methods
(one-line `mod`/`pub use` touches in lib.rs are allowed),
crates/seeky-engine/tests/history*.rs.
MUST: retention enforced on write and on open; bounded size; no history
write on the query hot path that can block a search (write after the
session's first result, off the query thread); typed errors.
TESTS FIRST: every N3a §6.1 row for engine and store; a migration test that
leaves existing tables untouched.
Green: AGENTS.md §5 Rust checks.
Report: PR link, ID-to-test table, proposed records.
```

### Lane N3c: WP-7.10 history in the shell and UI

```text
TASK: implement the N3a UI requirements SPEC-0014-R72 through R79: shell commands for the
history API, the History list in the Search view, delete and clear, the
Settings switch. BRANCH: wp/7.10-history-ui. After N3b and N2b merge.
OWNED PATHS: apps/desktop/** (shell commands, UI, catalogs, tests).
TESTS FIRST: N3a's component tests with mocked IPC.
Green: AGENTS.md §5 (Rust and frontend).
Report: PR link, ID-to-test table, screenshots, proposed records; the manual
check goes to the Maintainer queue.
```

### Lane N4: hardening, findings F-2 and F-3, the fuzz budget

```text
FIRST: check `main` and open PRs (`git log --grep "F-2\|F-3"`, `gh pr
list`): on 2026-11-30 another session already had uncommitted F-2/F-3 work
(`RelPath` validation, `quick_check` on open). Whatever has landed is not
redone; the lane shrinks to what is left (often only the fuzz evidence).

TASK: close security-review findings F-3 (no integrity check on store open)
and F-2 (unvalidated root-relative paths), fix the 20-39 character
`NoChunks -> Corrupt` label, and give SPEC-0008-R12 its first budgeted
evidence. BRANCH: wp/8.4-hardening. Runs now.

READ: docs/validation/h1-security-review.md (F-1..F-3), SPEC-0008 R10-R12,
SPEC-0006 (store open), the plan rows 3.5, 8.2, 8.4,
.github/workflows/fuzz-soak.yml.

OWNED PATHS: crates/seeky-store/src/db.rs (open path only),
crates/seeky-core/src/indexing.rs (`RelPath` only),
crates/seeky-extract/fuzz/** (corpus only). The engine half of F-2
(`process_watch_batch` in crates/seeky-engine/src/engine.rs) is a second PR
on the same branch name suffix `-engine`, started only when no other lane
owns engine.rs (after N2a, before CU2), plus, docs/benchmarks/results/
<date>-fuzz-budget/**.

MUST: `Store::open` runs `quick_check`; a failure gives a typed error and the
existing recovery path, never a panic or silent use; `RelPath` construction
rejects `..`, absolute, and drive-qualified forms with a typed error, and a
watcher path outside its root is dropped and reported (not indexed); the
label bug gets a regression test. Fuzz: collect the scheduled `Fuzz soak`
runs with `gh run list/view` (read only), add up CPU-hours per family
against the 12 h/family/month budget, and commit a short report with the
run IDs and any crash artifacts; do not change the workflow or its schedule.
F-1 (network roots) is a maintainer decision: do not change it.
TESTS FIRST: regression tests for each finding (fail before, pass after).
Green: AGENTS.md §5 Rust checks.
STOP: a store schema change; a crash found by fuzzing (report it with its
minimized input path; the fix becomes its own lane).
Report: PR link, finding-to-test table, the fuzz budget table, proposed
records (h1-security-review status rows, audit, plan 8.2/8.4/3.5).
```

## 12. Wave A briefs (2026-12-01 audit, worker lanes)

Wave A runs from the 2026-12-01 [repository audit](repo-audit-2026-12-01.md):
A1 = B1 (the release asset path, critical path), A2 = U1 slice 3 (OCR
scheduling), A5 = B5 + B6 (the missing named tests and the NPU surface).

**A3 = U2 (search history in the shell) moves to Wave B** (D-0167): it needs
`apps/desktop/src-tauri/src/lib.rs` for its six command registrations, and A1
owns that file in Wave A to register the first-run command. It also needs
`apps/desktop/src/settings/**`, which A5 owns until it merges. A3's brief is
below with both start conditions; **A4 = B2 (the query environment)** is there
too, and it cannot start before A1 because both edit
`crates/seeky-engine/src/engine.rs`.

Paths are disjoint on purpose; `Cargo.toml` (root), `deny.toml`, CI, plan
§15/§16, `CHANGELOG.md`, the spec and ADR indexes, the decision log, and the
conformance audit belong to the orchestrator. `apps/desktop/src/i18n/locales/*`
belong to A1 for Wave A: A2 and A5 enumerate the keys they need in their PR
body and the orchestrator applies them in the records commit.

Every lane: build into `G:\seeky-targets\<branch>` and keep scratch under
`G:\seeky-scratch\<branch>` (housekeeping, §3); stop if the drive has < 30 GB.

### Lane A1: WP-6.8/B1, the release asset path (critical path)

```text
WP: WP-6.8 (SPEC-0013 v0.8), plus the R22 half of WP-6.4 and the first-run
surface ADR-0018/ADR-0042 require. Audit ID A1 / B1.
BRANCH: wp/6.8-release-asset-path

WHY: a release build cannot run semantic search at all. EngineConfig::resolve
takes model_dir/ort_lib/webgpu_lib from debug-only environment overrides, so
provider_registry fails with "ONNX Runtime not configured; set SEEKY_ORT_LIB".
Nothing maps the installed asset set to those paths, the committed manifest
`crates/seeky-provision/manifests/stable.json` has no ONNX Runtime runtime
asset, and no shell command applies a first-run default set (today only
install_webgpu_pack/remove_webgpu_pack exist). SPEC-0013-R22 and R43 are Open.

DO:
1. The runtime asset: the ONNX Runtime 1.32.x runtime per platform as a
   manifest asset (the `runtime` kind) built by a committed recipe under
   tools/model-export/recipes/ort-<platform>/ (pinned upstream revision and
   SHA-256, like the WebGPU wheel recipes: download, verify, extract only the
   named members). One runtime asset per platform, never two (SPEC-0013-R43).
   Licences: MIT, recorded per ADR-0022; if any file's licence is not clearly
   allowed, STOP (hard stop).
2. R22: the engine resolves the runtime library, the model pack, and PDFium
   from the installed asset set by asset ID, with no environment variable, in a
   release build. A debug build keeps the overrides it has.
3. First-run: a command that plans the default set (what is missing, sizes,
   licences) and one that applies it, plus the Folders first-run surface that
   shows the plan and starts the download (ADR-0018 lexical-first: the app stays
   usable while it downloads).
4. Do NOT publish anything. The manifest change is staged and reported.

OWNED PATHS: crates/seeky-provision/** (manifests/stable.json, src/**,
tests/committed_manifest.rs, tests/manifest_vendor_fields.rs,
tests/release_asset.rs); tools/model-export/recipes/ort-* ; crates/seeky-engine/
src/{engine.rs,config.rs,capability.rs}; apps/desktop/src-tauri/src/{lib.rs,
projections.rs,first_run.rs}; apps/desktop/src/provisioning/**;
apps/desktop/src/indexing/**; apps/desktop/src/i18n/locales/{en,pt}.json;
crates/seeky-engine/tests/release_assets.rs; new frontend unit tests.

DO NOT TOUCH: crates/seeky-extract/** (A2), crates/seeky-infer/** (A5),
apps/desktop/src/settings/** (A5), crates/seeky-engine/src/indexing/** (A2),
the shared records listed above, Cargo.toml, deny.toml, CI.

TESTS FIRST (hardware-free; an installed fixture asset set, no network):
- the proof test the audit names: a release-config engine reaches semantic
  search from an installed fixture set with no environment variables
  (crates/seeky-engine/tests/release_assets.rs)
- onnxruntime_asset_is_1_32_for_cpu_and_webgpu, no_second_ort_runtime_asset
  (manifest tests)
- the plan/apply default-set commands: a plan with nothing installed, a partial
  install, an apply that fetches only what is missing, and a failed
  verification that leaves the previous state usable
- R22 resolution failures are typed and localize into en and pt.

GREEN: AGENTS.md §5 — fmt, clippy (both feature sets), cargo test --workspace,
cargo deny check; and in apps/desktop: build, format:check, i18n:check,
theme:check, test:unit.

DONE: the requirement IDs above Implemented in SPEC-0013 §3 with their named
tests, the proof test green, the manifest carrying the runtime asset, no
publish, no environment variable needed.

STOP AND REPORT: a licence that ADR-0022 does not clearly allow; a change
outside the owned paths; a new dependency; any need to publish.

REPORT: PR link, requirement-to-test table, the manifest diff (staged, not
published), commands run and results, deviations, open questions, PROPOSED
RECORDS (plan §15.3 WP-6.8 and WP-6.4 rows, §15.2 Phase 6, §16, CHANGELOG
lines, spec status rows, audit rows), and "Housekeeping: done (<GB> freed)".
```

### Lane A2: WP-3.8 slice 3 (N1c), OCR scheduling and provenance

```text
WP: WP-3.8 slice 3 (SPEC-0009 v0.5), audit ID A2 / U1.
BRANCH: wp/3.8-ocr-scheduling

WHY: today a scanned page stays ImageOnly and nothing schedules OCR. Slices 1
and 2 (manifest recognition, rasterization) are merged.

REQUIREMENTS: SPEC-0009 R11-R15, R19-R22, R25-R28 (all Open). Read each row's
text and its §6.1 test names; implement to the spec, never around it.

DO: OCR as semantic-lane work (SPEC-0009 R22, §4.4; no new lane or priority
rule, D-0171): at most `ocr.concurrency` pages in flight, the governor checked
between pages, yielding to queries, never holding a lock across inference;
typed outcomes per file and
per page (a failure is a typed reason, never a panic or a silent skip),
provenance per file (engine, model id, page count) and source='ocr' passages so
a result says where its text came from. Wire the existing `OcrEngine` contract;
no new model, no GPU.

OWNED PATHS: crates/seeky-engine/src/indexing/**; crates/seeky-extract/src/
ocr*.rs; crates/seeky-store/src/ocr*.rs and the OCR provenance writes the spec
names in crates/seeky-store/src/writer.rs; tests named ocr_*.rs in
crates/seeky-engine/tests, crates/seeky-extract/tests, crates/seeky-store/tests.
Added by D-0170: crates/seeky-core/src/indexing.rs (SPEC-0007 A-3 types only:
`JobFinished.ocr`, `OcrJobSummary`, `JobTrigger::CapabilityReady`);
crates/seeky-store/src/schema.rs (the OCR tables as migration step 5,
`user_version` 5, additive only; step 4 is search history);
crates/seeky-engine/src/session.rs (the OcrEngine/OcrConfig seam to the
semantic-lane executor).
SEQUENCING (D-0170): open the PR as Draft with everything provable now. After
A1 merges, rebase, add the OCR lines in engine.rs/config.rs and the
integration-level tests (R11, R14, R20, R21, R25, R27, R28), then mark ready.

DO NOT TOUCH: crates/seeky-engine/src/engine.rs, config.rs, capability.rs (A1,
until A1 merges; see SEQUENCING); crates/seeky-infer/** (A5); apps/desktop/**
(A1, A5); the shared records;
Cargo.toml; deny.toml; CI; bench/**.

TESTS FIRST: the §6.1 names of R11-R15, R19-R22, R25-R28, hardware-free with a
fake `OcrEngine` (a counting fake proves zero calls when OCR is absent, and a
failing fake proves the typed outcome and that the document stays
name-searchable). No sleeps as synchronization; fixed seeds.

GREEN: AGENTS.md §5 Rust checks.

DONE: those requirement rows Implemented in SPEC-0009 §3 with their named
tests, scanned pages producing source='ocr' passages with provenance.

STOP AND REPORT: a store schema step other than the step 5 D-0170 decided, a
model asset, a change outside the owned paths, or a requirement that cannot be
met as written (propose the amendment; never implement a Draft).

REPORT: PR link, requirement-to-test table, commands and results, deviations,
PROPOSED RECORDS (plan §15.3 WP-3.8, §16, CHANGELOG, spec status and index,
audit rows; the en/pt keys if any), and "Housekeeping: done (<GB> freed)".
```

### Lane A5: B5 and B6, the missing named tests and the NPU surface

```text
WP: WP-5.10, WP-6.8, WP-7.12 test completion (B5) and the NPU surface (B6).
Audit IDs A5 / B5, B6.
BRANCH: wp/5.10-named-tests

WHY: WP-5.10 is marked Done but SPEC-0012 R39-R45 are Open and eight named
tests do not exist; SPEC-0013 R39-R45 and SPEC-0014 R80-R86 are Open for the
same reason. Separately, Settings still offers an "NPU - Intel AI Boost -
OpenVINO" option and an "OpenVINO IR" path row, although 1.0 registers no
OpenVINO execution provider and ships no IR (ADR-0038, ADR-0049, ADR-0053).

REQUIREMENTS, SPEC-0012 R39-R45:
webgpu_pack_absent_leaves_cpu_sessions_unchanged,
webgpu_registration_failure_falls_back_to_cpu,
webgpu_no_device_falls_back_to_cpu,
webgpu_parity_reuses_spec0005_tuple_and_tolerance,
auto_keeps_cpu_for_query_when_webgpu_is_slower_on_batch1,
explicit_webgpu_and_backend_webgpu_resolve_to_webgpu_with_cpu_fallback,
webgpu_ep_options_do_not_change_precision_or_parity,
webgpu_gate_verdict_checks_all_decision10_criteria.
SPEC-0013: webgpu_pack_notice_names_dawn_dxc,
webgpu_pack_sizes_are_reported_per_platform — NOT the ORT runtime-asset tests,
which are A1's.
SPEC-0014: poc_cuda_and_fp16_gety_strings_are_retired,
webgpu_refusals_and_pack_errors_have_localized_en_pt_keys, and the pack-row
tests its §6.1 names for R80-R82.

DO (B5): write the tests, hardware-free, with fakes for the device and the
execution provider (a fake `SessionRunner` and a fake provider registry: no ONNX
Runtime, no GPU). Where a test cannot be hardware-free, put it behind hw-tests
AND leave its hardware-free half. Then set the requirement statuses you prove to
Implemented in each spec's §3 Status column (that column is yours); do not touch
the spec index.

DO (B6): implement the ADR-0038 decision — hide the NPU option and the IR path
row in 1.0 builds, keep the engine's typed refusal for an explicit NPU request,
and keep diagnostics truthful. Put the en and pt strings you need in your PR
body (the catalogs belong to A1 this wave).

OWNED PATHS: crates/seeky-infer/tests/**; crates/seeky-infer/src/provider/**
(only if a test needs a seam, never a behaviour change);
crates/seeky-provision/tests/webgpu_pack_surface.rs (new);
crates/seeky-engine/src/provider/**; apps/desktop/src/settings/**;
apps/desktop/tests/unit/settings-*.test.ts; the §3 Status cells of SPEC-0012,
SPEC-0013 and SPEC-0014.

DO NOT TOUCH: apps/desktop/src-tauri/**, apps/desktop/src/i18n/**,
apps/desktop/src/provisioning/**, crates/seeky-provision/src/**,
crates/seeky-provision/manifests/**, crates/seeky-engine/src/engine.rs and
config.rs, crates/seeky-extract/**, the shared records, Cargo.toml, deny.toml,
CI.

TESTS FIRST, then the code that makes them pass. A test that already passes
against today's code without the fix is not a regression test: say so in the PR
instead of weakening it.

GREEN: AGENTS.md §5 (fmt, clippy both feature sets, cargo test --workspace,
cargo deny check) and in apps/desktop: build, format:check, i18n:check,
theme:check, test:unit.

DONE: every test above exists and passes; SPEC-0012 R39-R45, SPEC-0013's pack
rows and SPEC-0014 R80-R82/R84-R86 either Implemented with their test or still
Open with the reason in the PR; the NPU surface hidden with its refusal kept.

STOP AND REPORT: a hardware dependency you cannot fake; a change to a
requirement's text; anything outside the owned paths.

REPORT: PR link, requirement-to-test table (existing or new test), what the NPU
removal changed, commands and results, PROPOSED RECORDS (plan §15.3 WP-5.10,
WP-6.8 and WP-7.12 rows, §15.2 Phases 5-7, CHANGELOG, spec index, audit rows,
the en/pt keys), and "Housekeeping: done (<GB> freed)".
```

### Lane A3: WP-7.10/B7, search history in the shell and the UI

```text
WP: WP-7.10, the shell and UI half (SPEC-0014 v0.7 R72-R79; SPEC-0002 R50-R60
are the engine API and already implemented). Audit ID U2 / B7. ADR-0045.
BRANCH: wp/7.10-history-ui
STARTS WHEN: lane A1 has merged (it registers its first-run command in
apps/desktop/src-tauri/src/lib.rs) and lane A5 has merged (it owns
apps/desktop/src/settings/**). Nothing else waits on A3.

WHY: the history store and engine API shipped (crates/seeky-engine/src/history.rs:
record_search, list_search_history, delete_search_history, clear_search_history,
search_history_enabled, set_search_history_enabled, with tests in
crates/seeky-engine/tests/history.rs), and nothing in the app calls any of it:
`grep history apps/desktop/src-tauri/src/lib.rs` is empty, the Search view has no
History disclosure, Settings has no switch. SPEC-0014 R72-R79 are all Open.

OWNED PATHS: apps/desktop/src-tauri/src/lib.rs (the six command registrations
only), apps/desktop/src/api/desktop.ts, apps/desktop/src/search/**,
apps/desktop/src/settings/** (the one switch), apps/desktop/src/i18n/locales/
en.json and pt.json, apps/desktop/tests/unit/**; the §3 Status cells of SPEC-0014
R72-R79. No engine crate, no store crate, no provisioning.

DO, in this order:
1. The six shell commands, each one engine call, added to lib.rs and to
   src/api/desktop.ts and nowhere else (SPEC-0014 §4.17 names both the command
   and the engine call): record_search, list_search_history,
   delete_search_history, clear_search_history, search_history_enabled,
   set_search_history_enabled. Project SPEC-0002 §11.4.5 shapes; never store or
   transform history in the shell.
2. The pure commit-policy module apps/desktop/src/search/historyCommit.ts: it
   does not import Tauri, does not read a wall clock, and does not call
   start_search; the component schedules the 2,000 ms dwell and passes an
   injected nowMs (R75).
3. The History disclosure in the Search view: collapsed at first render and not
   persisted, one row per entry in the engine's order, query as a text node and
   the local time through the existing dateTime helper, no chart, count, badge,
   grouping, suggestion, or autocomplete, and no list_search_history call while
   the user types (R72). Keyboard-only operation with a visible focus indicator
   in both themes (R73). Activating an entry puts its query and its filters back
   into the view without starting a search on its own (R74). Delete on the
   active entry without a second confirmation (R77). No history write to
   localStorage, sessionStorage, cookies, or the URL (R78). R30 and R41 keep
   holding: a restart or leaving the Search view discards the draft (R79).
4. The Settings switch, checked from search_history_enabled(), writing through
   set_search_history_enabled (R76).
5. Exactly the catalog keys SPEC-0014 §4.17 lists, in en and pt, and no other
   user-facing string.

TESTS FIRST, and every one named in SPEC-0014 §6.1: the six component tests of
R72 (history_list_renders_query_and_local_time, history_list_keeps_engine_order,
history_rows_are_not_grouped, history_view_has_no_chart_count_or_suggestion,
history_list_renders_in_both_themes), the unit
typing_does_not_request_history_suggestions, and the R73-R79 tests §6.1 names.
Component tests mock IPC (apps/desktop/tests/unit/**). A test that passes before
your change without testing it is not a regression test: say so in the PR.

GREEN: AGENTS.md §5, with CARGO_TARGET_DIR=G:\seeky-targets\wp-7.10-history-ui:
cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings,
cargo test --workspace, cargo deny check; in apps/desktop: npm run build,
format:check, i18n:check, theme:check, test:unit.

DO NOT TOUCH: crates/** (the API exists; a missing engine capability is a report,
not an edit), the plan §15/§16, CHANGELOG.md, the spec indexes, the ADR index,
the decision log, the conformance audit, Cargo.toml, deny.toml, .github,
apps/desktop/src/provisioning/**, apps/desktop/src-tauri/src/projections.rs.

DONE: the nine tests exist and pass; R72-R79 are Implemented in SPEC-0014 §3
with their tests; every string is in en and pt; both themes checked by hand and
the manual matrix written into the PR for the maintainer.

STOP AND REPORT: an engine capability the API does not have; a requirement whose
text you would have to change; anything outside the owned paths; a check that
fails and that your change did not cause.

REPORT: PR link, requirement-to-test table, the catalog keys you added, the
manual-matrix results, PROPOSED RECORDS (SPEC-0014 §3 rows, plan §15.3 WP-7.10,
§15.2 Phase 7, CHANGELOG, audit U2/B7), and "Housekeeping: done (<GB> freed)".
```

### Lane A4: WP-4.2/B2, the query environment the engine never supplies

```text
WP: WP-4.2 (SPEC-0010 R13-R22). Audit ID B2. ADR-0007, ADR-0015.
BRANCH: wp/4.2-query-environment
STARTS WHEN: lane A1 has merged. Both edit crates/seeky-engine/src/engine.rs;
A1 owns it until then (D-0167).

WHY: inline filters never work in the app. Engine::search and the evaluator path
pass `&QueryEnvironment::default()` (crates/seeky-engine/src/engine.rs:2507 and
:3054), and that default recognizes no extension, no root, and no relative date
(crates/seeky-search/src/query/mod.rs:31-47), so `ext:pdf`, `in:<folder>`, and
`ontem`/`yesterday` stay literal query text. WP-4.2 is marked Done.

OWNED PATHS: crates/seeky-engine/src/engine.rs (the two call sites and the
environment builder), crates/seeky-engine/src/** (a new module if you want one),
crates/seeky-engine/tests/**, crates/seeky-store/src/reader.rs (one read-only
method, only if the extension set needs it), the §3 Status cells of SPEC-0010
R13-R22.

DO:
1. Build one QueryEnvironment per search, from three sources and no ambient
   state: the instant from the existing clock seam (crates/seeky-engine/src/
   indexing/mod.rs `Clock`, `SystemClock::now_ms` converted to nanoseconds) so
   tests can pass a FakeClock; the extension set the index actually holds
   (`files.ext`, lowercase and dotless, from a read-only reader query); and the
   registered roots (`Engine::list_roots` projected to `QueryRoot { id,
   absolute_prefix }`, forward slashes, trailing slash).
2. Pass it at both call sites. seeky-search still reads no clock and no store:
   the engine resolves, analysis stays total and deterministic (R18, R21).
3. Keep the default environment's behavior for callers that pass nothing, and do
   not change any requirement text.

TESTS FIRST, hardware-free, hardware-free fakes, named in the PR against their
requirement: an engine-level test that `ext:pdf` returns only PDFs;
`in:<folder>` scoped to one root while a second root is registered; a relative
date resolved against a FakeClock on both sides of a timestamp; the same query
with the clock fixed twice giving the identical analysis (determinism, R18); a
typo'd filter staying literal text (R21); and one test that an empty index
supplies an empty environment without error. Reference SPEC-0010-R13 to R22 in
the test names or their doc comments.

GREEN: AGENTS.md §5, with CARGO_TARGET_DIR=G:\seeky-targets\wp-4.2-query-env:
cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings,
cargo test --workspace, cargo deny check.

DO NOT TOUCH: crates/seeky-search/** (behavior is already specified; a needed
change there is a report), apps/desktop/**, the plan §15/§16, CHANGELOG.md, the
spec indexes, the decision log, the conformance audit, Cargo.toml, deny.toml,
.github.

DONE: the tests above exist and pass; SPEC-0010 R13-R22 show Implemented for the
rows the change closes, with the test named in §6.1 pointing at the test that
exists; no requirement text changed.

STOP AND REPORT: a change that needs seeky-search or a schema change (that is a
spec amendment and my call, not yours); a filter that cannot be resolved without
ambient state; anything outside the owned paths.

REPORT: PR link, requirement-to-test table, what each source contributes, the
commands and results, PROPOSED RECORDS (SPEC-0010 §3 and §6.1 rows, plan §15.3
WP-4.2 and WP-4.3 if the evaluator path changed, §15.2 Phase 4, CHANGELOG, audit
B2), and "Housekeeping: done (<GB> freed)".
```
