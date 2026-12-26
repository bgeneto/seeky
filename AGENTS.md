# AGENTS.md — Operating manual for AI agents (and humans)

Seeky is developed largely by AI coding agents. This file says what Seeky is,
which documents bind you, how to find out what is going on, how to work, and
what you must never do. Read it fully before your first change. It applies to
every agent and every human contributor.

## 1. What Seeky is (30 seconds)

**Seeky is a cross-platform, CPU-first, local neural information retrieval
engine, delivered as a lightweight Tauri desktop application**, providing fast,
accurate, multilingual semantic search across the user's files without a GPU,
cloud services, or generative models.

It is **a search engine with a desktop interface, not a desktop app with a
search engine.** The engine comes first, is UI-independent, and is measured
headlessly.

Non-negotiable principles (full text: [`docs/product/vision.md`](docs/product/vision.md)):

| | Principle | One-line rule for you |
|---|---|---|
| P1 | CPU-first | Never make a GPU required; budgets are verified CPU-only |
| P2 | NPU-ready | Accelerate through ONNX Runtime execution providers, always with CPU parity and fallback |
| P3 | Local-first | No document content leaves the machine; no telemetry |
| P4 | Performance-first | State the latency/throughput/memory impact of every change; measure it |
| P5 | Multilingual-first | Portuguese and English first; never regress another language silently |
| P6 | Search-only | No chatbot, agents, MCP, connectors, or generated content; VLMs only as gated OCR transcribers (ADR-0021) |
| P7 | Benchmark-driven | No component chosen for popularity or leaderboard rank; bake-off + report |
| P8 | Model-agnostic core | No hardcoded model dimensions, paths, prompts, or tensor names |

## 2. Where things stand: read this first

The engine, the desktop app, provisioning, and the release pipeline are built.
The original phased implementation plan is finished and archived
([`docs/archive/plans/`](docs/archive/plans/)); nothing in it is open work.
Work now happens in **plans**, one folder per piece of work:

```text
docs/plans/<YYYY-MM-DD>-<slug>/plan.md
```

Before you start anything:

```powershell
python tools/plan-status/plan_status.py          # every plan: status, owner, steps, next step; the maintainer queue
python tools/plan-status/plan_status.py --open   # only draft / approved / in progress
python tools/plan-status/plan_status.py <slug>   # resume view: steps with their commits, wip, mismatches
git log --oneline -20
```

- A plan that is `in progress` with an owner other than you is someone
  else's work: do not edit its files or its owned paths, unless it is stale
  (§4.7); coordinate through the orchestrator or the maintainer.
- A plan's **Current state** block says exactly what is next; §4.7 says how
  to resume one that was handed off or interrupted.
- [`docs/plans/maintainer-queue.md`](docs/plans/maintainer-queue.md) lists
  what waits for the maintainer (§4.5).

## 3. Source of truth and precedence

When documents disagree, the higher one wins. **Do not silently pick one.**
Decide by precedence, record the conflict and your choice in the plan's
**Decisions** section (or, with no plan, in the commit body), fix the lower
document, and continue.

1. [`docs/product/vision.md`](docs/product/vision.md) — product constitution.
2. Accepted ADRs in [`docs/adr/`](docs/adr/README.md).
3. Accepted specs in [`docs/specs/`](docs/specs/README.md) — the behavioral
   contracts of the built system.
4. Architecture contracts in [`docs/architecture/`](docs/architecture/README.md).
5. Approved plans in [`docs/plans/`](docs/plans/README.md).
6. [`docs/benchmarks/methodology.md`](docs/benchmarks/methodology.md) — budgets and gates.
7. Code and code comments.

Not binding: [`docs/research/`](docs/research/README.md) and
[`docs/archive/`](docs/archive/README.md) (superseded — including the old
implementation plan, agent briefs, and decision log, kept for history).

**ADRs and specs are living.** When a plan hits a limitation set by an
Accepted ADR or spec, that is not a stop: the plan proposes a superseding ADR
or a spec amendment, and it lands (reviewed, §4.4) before or with the code
that needs it. Never edit an Accepted ADR's decision in place; supersede it.

## 4. How to work

### 4.1 Plan or no plan

**Always write a plan before** any of these:

- a refactor, or an architectural change (crate boundaries, threading, data
  flow, a new subsystem or trait);
- a change spanning **more than three files**, not counting tests, fixtures,
  `CHANGELOG.md`, and i18n catalogs;
- a new or upgraded dependency, model, dataset, or asset;
- a change to a **public contract** (§4.2);
- a change to a default, a budget, or a rule (it also needs an ADR, §4.4);
- work that is **hard to undo**: a schema migration, a persisted or on-disk
  format, a release or provisioning change, deleting data or files.

**Write no plan for an obvious local fix** — a bug with a clear cause and a
local remedy, a typo, a doc correction, a test gap. Implement it directly on
`main` (§9), with its regression test, and run the cheapest meaningful check
first (the crate's tests), then the green suite (§5) before committing.

When unsure, write the plan: a short plan is cheap, an unreviewed
architectural change is not.

### 4.2 Public contracts

Changing any of these needs a plan, and the plan states compatibility
(what an existing install, database, or caller sees after the change):

- Tauri command names, arguments, and results; events and channel payloads
  (`IndexStatus`, `LaneStatus`, `RootCoverage`, provider and progress events);
  the TypeScript API wrappers in `apps/desktop/src/api/`;
- the `seeky-engine` `Engine` API and the `seeky-core` traits;
- the SQLite schema and migrations; any persisted format (settings and their
  keys, job triggers and other persisted enums, caches, measurement files);
- existing settings compatibility (an old settings file must still load);
- the model manifest, the provisioning/asset manifests, and pack layouts;
- log record shapes that diagnostics or "Copy diagnostics" read;
- tray and menu items, keyboard shortcuts, and the CLI of internal tools
  other tooling or CI calls (`seeky-bench`, `seeky-publish`).

### 4.3 The plan lifecycle

1. **Write** `docs/plans/<YYYY-MM-DD>-<slug>/plan.md` from
   [`docs/plans/_template.md`](docs/plans/_template.md):
   context and goal; scope and non-scope; approach and rejected
   alternatives; waves (an ordered checklist, each wave with acceptance
   criteria and tests); affected files/modules and public contracts; risks
   and rollback; open questions; status. Supporting material (traces,
   drafts, review notes) goes in the same folder. Status: `draft`.
2. **Get it approved.** The maintainer approves, or an acceptance reviewer
   does (ADR-0029 delegated acceptance: a separate session that did not write
   the plan, preferably another model family). The reviewer checks it against
   the vision, Accepted ADRs and specs, §4.1–§4.2 here, and that every wave
   has acceptance criteria and named tests. Set `Status: approved` and the
   `Approved:` line. Do not implement a `draft` plan.
3. **Work it, one step per commit.** Set `Status: in progress` and
   `Owner:`. For each wave, declare the gate (tests, budgets
   S*/I*/R*/D*/O*/V*/Q* it can affect). For each step: claim it (`[~]`),
   write failing tests first, implement the smallest change, run §5, prove
   performance and quality with `seeky-bench` when they can change. Then,
   **in the same commit as the work**: tick the step (`[x]`), rewrite
   **Current state**, and add a **Log** line. The commit carries
   `Plan:` and `Step:` trailers (§9). So every pushed commit leaves the plan
   saying exactly what is done and what is next (§4.7).
4. **Finish it.** All waves ticked and accepted → `Status: done`, final Log
   line with the evidence. A plan dropped or replaced → `abandoned` or
   `superseded` (name the replacement), with the reason in the Log.
5. **Change of course** mid-plan: edit the plan (approach, waves) in its own
   commit and record why in **Decisions**. A change to scope, public
   contracts, or an ADR goes back through review.

A plan is never left `in progress` without an owner who is working it. If you
stop on purpose, hand off (§4.7) and set `Owner: unassigned`.

### 4.4 ADRs and specs

- **ADR** for every new or changed default, rule, budget, dependency choice,
  or architectural boundary. Write it from
  [`docs/adr/_template.md`](docs/adr/README.md) as part of the plan's first
  wave; it is accepted by the maintainer or a delegated reviewer (ADR-0029)
  before the code that relies on it merges. Keep the ADR index in step.
- **Spec amendment** when behavior covered by an Accepted spec changes: edit
  the requirement, its §6.1 test names, the spec's changelog and version; the
  amendment is reviewed like an ADR. A new spec only for a new subsystem or a
  new public contract that has none.
- `python tools/spec-tests/spec_tests.py --check` keeps every Implemented
  requirement's named test real; CI runs it.

### 4.5 Decide, record, continue — and hard stops

For an ambiguity, conflicting documents, a missed budget, or a bake-off
outcome: choose the option most consistent with the higher-precedence
documents, preferring the reversible and conservative one; record it in the
plan's **Decisions**; write an ADR when it sets a rule or default; continue.
A missed budget is reported as missed, never hidden; a locked budget changes
only through an ADR.

**Hard stops — only these wait for the maintainer.** Add the item to
[`docs/plans/maintainer-queue.md`](docs/plans/maintainer-queue.md)
(question, options, recommendation, what it unlocks, the plan it blocks), do
not act on it, and keep working on everything else:

- a dependency, model, dataset, or asset whose license is not clearly allowed
  by ADR-0022, or a `deny.toml` exception;
- a change to `vision.md`, to P1–P8, to §7 below, or to ADR-0029;
- spending money; creating accounts, keys, or signing certificates;
  publishing a release, installer, or update manifest;
- secrets or credentials;
- anything that needs a physical device or a person (hardware runs, VMs,
  manual app checks).

### 4.6 Parallel agents

- **One plan, one owner.** Concurrent agents work different plans, or
  different waves of one plan whose affected paths do not overlap; the plan's
  **Affected files** section is the ownership list.
- **Isolation.** Planned work on its own branch `plan/<slug>` (in its own
  worktree when another agent shares the checkout) and lands by PR after CI
  is green and a review found nothing blocking. A worker never merges its own
  PR.
- **Shared files** — `CHANGELOG.md`, the ADR and spec indexes,
  `maintainer-queue.md` — conflict under parallel edits. Workers propose
  those edits in the PR description; whoever merges adds them in one commit
  on top. The plan file itself belongs to its owner.
- A worker that needs a change outside its plan's affected paths stops and
  reports it instead of making it.
- **Build folders.** Each worktree builds into its own target folder; never
  share one between worktrees on different commits. Whoever creates a worktree
  or a separate `CARGO_TARGET_DIR` deletes that target folder when its work
  ends (merged, dropped, or handed off), after checking that no build still
  uses it. Never delete a target folder that another agent may be using;
  report it instead.

### 4.7 Handoff, interruption, and resume

Any agent may stop at any moment (a usage limit, a crash, a closed session)
without warning, and another agent, possibly a different tool or model, must
be able to continue from the repository alone. Nothing about a plan's
progress may live only in a session.

**Checkpoint constantly.** Work in small steps and commit each one green
the moment it passes (§4.3 step 3). A step that will take more than about
30 minutes of work is too big; split it in the plan first. The plan file in
the latest pushed commit is the checkpoint, so push after every commit.

**Work in progress on a plan branch.** When you must stop and the current
step is not green — or you are close to a usage limit and cannot finish
it — do not leave it only in the working tree:

- commit it to the plan's `plan/<slug>` branch as
  `wip(<scope>): <step id> <what>` and push it. If you were working on
  `main`, create `plan/<slug>` from your position first; `main` never gets a
  red commit, and a stash is invisible to the next agent. The pre-commit
  hook still runs (never `--no-verify`): format first.
- in the same commit, keep the step at `[~]` and write in **Current state**
  what the WIP contains, what is broken, and what to do next.
- `wip` commits never reach `main` as they are: the agent that finishes the
  step squashes them into the step's green commit before merging.

**Hand off on purpose** with one commit that updates **Current state**
(next step, WIP, verify command, notes), adds a Log line, and sets
`Owner: unassigned` (or the next owner's id).

**Resume** — whether you were handed the plan or found it stalled:

1. Read the plan's header and **Current state**; run
   `python tools/plan-status/plan_status.py <slug>`. It shows the steps,
   the commits found for each `Step:` trailer, `wip` commits on the plan
   branch, and commits newer than the plan file's last edit.
2. **Trust commits over ticks.** A `[~]` step with a matching non-wip
   commit is done: tick it. A `[x]` step without a commit is not: reopen
   it. Record the correction in the Log.
3. Check out the plan branch, run the **Verify before continuing** command
   and the crate's tests. If they fail, fixing that is your first step.
4. Take ownership in a commit: `Owner:` your id, `Updated:` today, a Log
   line "resumed by <id> at <step>".

**Stale owner.** A plan whose `Owner:` is set but whose branch and plan file
have had no commit for **24 hours** may be taken over: add a Log line
"taken over from <id>: stale since <date>" and continue. Never take over
earlier, and never rewrite another owner's pushed commits.

## 5. Commands

From the workspace root (Windows; the toolchain is pinned in `rust-toolchain.toml`):

```powershell
cargo fmt --all --check                        # rustfmt (cargo fmt --all fixes)
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features hw-tests -- -D warnings
cargo test --workspace                         # hardware-free by default
cargo test --workspace --features hw-tests -- --test-threads=1   # needs local models/PDFium/WebGPU/NPU
cargo deny check                               # bans, licenses, advisories, sources
python tools/spec-tests/spec_tests.py --check  # every spec-named test of an Implemented requirement exists
python tools/plan-status/plan_status.py --check   # every plan has a valid header, status, and steps
python -m unittest discover -s tools/plan-status/tests
python -m unittest discover -s tools/spec-tests/tests
python -m unittest discover -s tools/seeky-release/tests   # the release workflow and the release tool

cd apps\desktop
npm install                                    # also enables the Git hooks
npm run build                                  # TypeScript + Vite build
npm run format:check                           # Prettier (npm run format fixes)
npm run theme:check                            # exactly two themes, no stray colours
npm run i18n:check                             # en/pt catalog parity
npm run test:unit                              # hardware-free frontend unit tests
npm run tauri dev                              # run the desktop app
```

Benchmarks: `cargo run -p seeky-bench -- eval --corpus sdc-smoke --split dev --config <config.json> --data-dir <dir> --output <dir>`.

Formatting is enforced: `npm install` enables the versioned pre-commit hook
(`.githooks/pre-commit`, check-only rustfmt + Prettier; the same hooks path
carries the Git LFS hooks) and CI runs the same checks. Never commit with
`--no-verify`.

Hardware-dependent tests (NPU, real models) are opt-in via the `hw-tests`
feature and never required for CI to pass. CI runs clippy `-D warnings` with
and without `hw-tests`, hardware-free tests on Windows and Linux, `cargo deny
check`, the spec-tests and plan checks, the TypeScript build, and compile
checks on Windows, Linux, and macOS.

**Green** means every hardware-free check above passes locally. It is the
precondition for every commit (§9).

## 6. Engineering rules

### Architecture

- Engine crates never depend on `tauri` or UI types; the shell never touches
  SQLite, models, or user files directly (ADR-0015).
- No sidecar service, local HTTP server, MCP server, or public CLI (ADR-0008).
  `tools/seeky-bench` is internal tooling and never ships.
- Search never waits for indexing: separate pools/sessions; no lock held across
  inference or user-file I/O; single store writer.
- Every swappable subsystem (models, lexical, filename, vector index, OCR) goes
  through its trait in `seeky-core`.
- One embedding vector space per index generation, and one generation lineage
  per embedding channel; never mix vectors, and never compare raw scores across
  modalities (ADR-0019, ADR-0023).
- The text query path never loads a vision encoder; image search is an optional
  pack (ADR-0023).
- The filename/path is never part of the embedding input.
- Crate ownership and boundaries: [SPEC-0001](docs/specs/SPEC-0001-workspace-and-crate-boundaries.md)
  §4.2. A new crate, tool, or top-level directory needs a plan and an ADR.

### Rust

- Edition 2024; `clippy -D warnings`; `unsafe` only in audited modules with a
  `// SAFETY:` comment.
- Libraries use `thiserror`; `anyhow` only at binary edges. No `unwrap`/`expect`
  on user data or I/O paths; no panics on malformed files.
- Hot paths: no per-item allocation in inner loops, no needless clones, prefer
  slices and pre-sized buffers; justify with a microbenchmark when in doubt.
- `tracing` spans per pipeline stage; no `println!` in engine code; logs are
  redacted (SPEC-0017).
- New dependency → plan, license check (ADR-0022), maintenance, binary-size
  impact.

### TypeScript / UI

- Strict TypeScript; no business logic in the UI; all data through engine
  commands/channels; view state derived in pure, unit-tested functions.
- All user-facing strings in en + pt catalogs; no hardcoded text.
- Exactly two themes (light/dark). Minimal UI: no dashboards, chat, AI badges,
  or decorative metrics (ADR-0012).

### Tests

| Change | Required tests |
|---|---|
| Spec requirement | The tests named in the spec's §6.1, written first, named or commented with the requirement ID (`// SPEC-0007-R4`) |
| Plan wave | The tests the wave names, written first |
| Bug fix | A regression test that fails before the fix and passes after it, in the same commit |
| Behavior-preserving refactor | Existing tests and the golden tests pass unchanged; uncovered code first gets a characterization test, in its own commit |
| Code that reads user files or external input | Error and malformed-input tests: no panic, a typed error, partial results only where the spec allows |
| Ranking, fusion, dedupe, chunking, scheduling order | Property tests for the invariants, besides examples |
| Hot-path change that claims or risks a speed difference | A microbenchmark next to the code (quality and budget claims need `seeky-bench`) |
| Schema migration or persisted format | An upgrade test from the previous format, and idempotence |
| UI | Component or view-model unit tests with mocked IPC; a manual check in both themes and both locales goes to the maintainer queue |
| Docs only | None |

- **Location**: Rust unit tests in a `#[cfg(test)] mod tests` beside the code;
  cross-crate and lifecycle tests in `crates/<crate>/tests/`; frontend tests
  in `apps/desktop/tests/unit/` or next to the component.
- **Names** state the behavior (`renamed_file_keeps_embeddings`).
- **Hermetic and deterministic**: no network; no files outside a per-test
  temporary directory; no user or home paths; fixed seeds; no sleeps as
  synchronization; safe under parallel `cargo test`.
- **Hardware-free by default**: anything needing local models, PDFium, WebGPU,
  or an NPU goes behind `hw-tests`, and its logic also gets a hardware-free
  test where possible (for example with a fake `Embedder`).
- **Fixtures**: small, synthetic or redistributable (ADR-0022), in
  `tests/fixtures/`; no personal documents, private corpora, or model
  weights. Evaluation corpora and qrels live in `bench/`; unit tests never
  assert ranking quality — `seeky-bench` does.
- **Never** delete, weaken, `#[ignore]`, or rerun-until-green a failing test to
  get a commit through. A flaky test is fixed, or quarantined with
  `#[ignore = "<reason>, <plan or issue>"]` in a commit that says why.

### Models and benchmarks

- An extractor change that alters output for unchanged input bumps the
  format's recipe version (ADR-0091).
- Behavior comes from the model manifest; never hardcode dimensions, prompts,
  pooling, padding, or output names.
- Shortlist from leaderboards, decide by bake-off on Seeky's protocol; check
  the license **before** spending time on a candidate
  ([`docs/benchmarks/candidates.md`](docs/benchmarks/candidates.md)).
- Report confidence intervals; a difference inside the CI is a tie.
- ONNX Runtime is the only inference engine (ADR-0019). Compare models **as
  deployed** (ONNX variant + quantization + provider), following
  [`docs/benchmarks/methodology.md`](docs/benchmarks/methodology.md) §8.
- Development tooling may use LLMs to draft evaluation data; a human or a
  different model verifies it (ADR-0026); no generative feature ever ships
  (ADR-0021).
- Never hand-edit benchmark numbers; never tune on the `test` split; reports
  from [`docs/benchmarks/_report-template.md`](docs/benchmarks/_report-template.md).
- Python is allowed only in `tools/` — never in the product.

## 7. Never do this

- Add a generative LLM, chat, summarization, answer generation, image
  captioning, agents, MCP, connectors, cloud sync, accounts, license keys,
  telemetry, or analytics; or
  a VLM used for anything but gated OCR transcription (ADR-0021).
- Add a second inference engine to the product without the ADR-0019
  runtime-cost rule.
- Make a GPU required, or make a GPU provider the default.
- Send document content, file names, or paths over the network, or write them
  to logs unredacted.
- Add GPL/AGPL/non-commercial code, models, or assets to shipped artifacts.
- Commit model weights, large datasets, private corpora, secrets, `.env`
  files, or personal paths (use `%APPDATA%`, `<repo>`, etc. in docs).
- Copy Gety source, decompiled code, binaries, or private weights. The research
  notes describe interfaces; implement independently (clean room, see
  [`NOTICE.md`](NOTICE.md)).
- Claim "faster", "better", or "SOTA" without a committed benchmark report.
- Tune on the `test` split, or change a locked budget without an ADR.
- Edit an Accepted ADR's decision (write a superseding ADR instead).
- Skip hooks, disable checks, or weaken lints to make CI green.

## 8. Definition of Done

For a plan wave (all apply) — for a direct fix, the first four:

- Tests cover the change as §6 Tests requires and pass; every §5 check passes.
- Committed green in logical commits with semantic messages, and pushed; no
  uncommitted work of yours left in the tree (§9).
- `CHANGELOG.md` entry under `Unreleased` for anything a user, contributor,
  or agent would notice: one to three lines saying what changed for the
  reader; details and evidence stay in the plan, commit, or report. Never
  read the archived changelog to write an entry.
- No document content, personal data, personal paths, or secrets in the diff.
- The plan file updated in the same commit: step ticked, **Current state**
  rewritten, Log line, status; `Plan:`/`Step:` trailers on the commit.
- ADR written and accepted when a default, rule, or boundary changed; spec
  amended (requirement status, changelog, index) when specified behavior
  changed.
- Benchmark report linked when quality or performance can change; budgets
  hold or the miss is reported.
- UI changes: strings in en and pt; both themes; the manual check queued.

## 9. Commits, branches, and pull requests

### Branch policy

- **Direct fixes** (no plan, §4.1) go straight to `main`.
- **Plan work** goes to `plan/<slug>` and lands by PR, unless the plan's
  `Branch:` line says `main` (a small, single-owner plan the approver allowed
  on `main`).
- The main checkout may be shared with other agents that switch branches:
  run `git branch --show-current` right before each commit, and push with an
  explicit refspec (`git push origin HEAD:refs/heads/<branch>`). Verify with
  `git fetch` and `git log -1 origin/<branch>`.

### When to commit

- Commit every logically complete, green step as soon as it is green: one
  behavior with its tests, one fix with its regression test, one refactor, one
  docs change. Tests and the code that makes them pass go in the same commit;
  never commit red.
- **Never end a session, hand off, or switch tasks with uncommitted work of
  your own.** A step that cannot be made green goes into a pushed `wip`
  commit on its plan branch with **Current state** updated (§4.7); for a
  direct fix with no plan, tell the maintainer what is pending.
- **Push right after committing.** The repository is public: before each
  push, scan the diff for personal paths, document content, and secrets (§7).

### What to stage

- Stage explicit paths of your own changes (`git add <path>`); never
  `git add -A`, `git add .`, or `git commit -a`. Several agents may share one
  working tree.
- Read `git status` and `git diff --cached` before every commit; commit only
  what you changed. Others' changes stay unstaged and untouched; mention
  them. When someone else's edits share a file with yours, stage only your
  hunks (`git apply --cached` with a patch); if that is not possible, ask.
- One logical change per commit: never mix a refactor with a behavior change,
  formatting with logic, or two plans.

### Messages

- **Subject**: Conventional Commits, `type(scope): imperative summary`, at
  most 72 characters, no trailing period. Types: `feat`, `fix`, `perf`,
  `refactor`, `test`, `docs`, `build`, `ci`, `bench`, `style`, `chore`. The
  scope is the crate, app, or area (`search`, `store`, `ui`, `adr`, `plan`).
- **Body**, required unless the subject says everything: what changed and
  why, wrapped at 72 columns.
- **Trailer**: a commit that belongs to a plan ends with one (before any
  `Co-Authored-By` line), so `git log --grep "<slug>"` finds the whole
  history of a plan:

  ```text
  Plan: 2026-12-04-<slug>
  Step: S2.3
  Refs: ADR-0059, SPEC-0007-R11
  ```

  `Step:` names every step the commit completes (`Step: S2.3, S2.4`); a
  `wip` commit names the step it is partway through.

### Pull requests

- One plan (or one wave of it) per PR; link the plan file. Fill in
  [`.github/pull_request_template.md`](.github/pull_request_template.md).
- Docs are written in English; UI strings ship in English and Portuguese.

## 10. Repository map

```text
AGENTS.md / CLAUDE.md     this manual (CLAUDE.md imports it)
Cargo.toml                workspace root (members: crates/*, apps/desktop/src-tauri,
                          tools/seeky-bench, tools/seeky-publish)
crates/                   engine crates: seeky-core, seeky-extract, seeky-infer,
                          seeky-store, seeky-search, seeky-engine, seeky-provision,
                          seeky-eval
apps/desktop/             Tauri 2 + React 19 shell; commands and event forwarding only
  src/                    React/TypeScript UI
  src-tauri/src/          thin shell; the engine lives in crates/
  demo/                   five-file smoke corpus
tools/                    internal tooling, never shipped (seeky-bench, seeky-publish,
                          model-export, seeky-release, seeky-pdfium, dataset and
                          judgment tools, plan-status, spec-tests)
bench/                    evaluation corpora, qrels, and benchmark inputs
site/                     static landing page, not shipped
docs/
  product/vision.md       principles, scope, product decisions
  adr/                    one decision per file
  specs/                  behavioral contracts of the built system
  architecture/           overview, indexing, retrieval-engine, inference-and-models, provisioning
  benchmarks/             methodology, candidates, report template, results/
  plans/                  one folder per plan, _template.md, maintainer-queue.md
  validation/             runtime evidence and conformance audit
  research/               non-binding research
  archive/                superseded documents (incl. the finished implementation plan)
  glossary.md             terminology
```

## 11. Glossary

Terminology (passage, generation, two-speed indexing, Instant/Hybrid/Refined
stages, BmDD = Benchmark-Driven Development, SDC, tiers):
[`docs/glossary.md`](docs/glossary.md).
