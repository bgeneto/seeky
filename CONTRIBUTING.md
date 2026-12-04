# Contributing

Thanks for helping build Seeky. Humans and AI agents follow the same rules,
described in full in [`AGENTS.md`](AGENTS.md). This page is the short version.

## Workflow

Seeky is **plan-driven** and **benchmark-driven**
([ADR-0059](docs/adr/0059-plan-driven-change-process.md),
[ADR-0017](docs/adr/0017-spec-and-benchmark-driven-development.md)):

1. **See what is going on.** Open plans live in
   [`docs/plans/`](docs/plans/README.md), each with a status and a
   **Current state** that says what is next.
2. **Obvious local fix?** Fix it directly on `main` with a regression test.
   Anything larger — a refactor, an architectural change, more than three
   files, a dependency, a public contract, a default, or work that is hard to
   undo — needs a plan first ([`AGENTS.md`](AGENTS.md) §4.1–§4.2).
3. **Write the plan** in `docs/plans/<YYYY-MM-DD>-<slug>/plan.md` from
   [`_template.md`](docs/plans/_template.md), and get it approved
   (maintainer or delegated reviewer). When it hits a limit set by an
   Accepted ADR or spec, it supersedes the ADR or amends the spec.
4. **Work it one step per commit**: tests first, then the smallest change,
   then the checks below. Each commit ticks its step, rewrites the plan's
   **Current state**, and adds a log line, so anyone can resume it.
5. **Prove it**: a benchmark report when quality or performance can change
   ([methodology](docs/benchmarks/methodology.md)).
6. **Record it** in the same commit: a one-to-three-line `CHANGELOG.md`
   entry when someone would notice, the spec's requirement status when specified behavior changed, and
   an ADR when a default or rule changed (full Definition of Done:
   [`AGENTS.md`](AGENTS.md) §8).

## Setup (PoC)

Install Node.js 20+, Rust stable with the MSVC toolchain, Visual Studio Build
Tools, WebView2, and Git LFS. A local Gety installation is no longer needed:
model/runtime assets come from provisioning, and PDFium is resolved from the
application resources (a debug-only `SEEKY_PDFIUM_DLL` override exists for
local runs).

```powershell
git lfs install
cargo install cargo-deny --locked   # crate-boundary checks
cd apps\desktop
npm install
npm run tauri dev
```

The full Windows build and install procedure, including the PDFium staging step
and the MSI/NSIS output, is in
[`docs/user/build-and-install-windows.md`](docs/user/build-and-install-windows.md).

## Checks

```powershell
# workspace root
cargo fmt --all --check   # rustfmt; `cargo fmt --all` fixes
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features hw-tests -- -D warnings
cargo test --workspace
cargo deny check             # bans, licenses, advisories, sources

# the internal record checkers (stdlib Python, offline)
python tools/spec-tests/spec_tests.py --check
python -m unittest discover -s tools/spec-tests/tests
python tools/plan-status/plan_status.py --check
python -m unittest discover -s tools/plan-status/tests

cd apps\desktop
npm run build
npm run format:check      # Prettier; `npm run format` fixes
npm run theme:check       # exactly two themes, no stray colours
npm run i18n:check        # en/pt catalog parity
npm run test:unit         # frontend unit tests (node --test)
```

`npm install` enables a pre-commit hook (`.githooks/pre-commit`) that checks
rustfmt and Prettier formatting without rewriting files; CI runs the same
checks on every pull request. Formatting rules live in `rustfmt.toml` and
`apps/desktop/.prettierrc.json`. Because `core.hooksPath` replaces
`.git/hooks`, `.githooks/` also carries the standard Git LFS hooks
(`pre-push`, `post-checkout`, `post-commit`, `post-merge`); without them
pushes would skip uploading LFS objects.

`cargo test --workspace` is hardware-free. Tests that need local models,
PDFium, WebGPU, or an NPU run with
`cargo test --workspace --features hw-tests -- --test-threads=1` on a machine
that has them. The full command list is in [`AGENTS.md`](AGENTS.md#5-commands).

Every pull request also runs clippy with and without `hw-tests`, hardware-free
tests on Windows and Linux, all `cargo-deny` checks, the TypeScript build, and
`cargo check --workspace --all-targets` on Windows, Linux, and macOS. CI checks
out Git LFS assets when compiling the shell, creates `apps/desktop/dist` for
`tauri::generate_context!`, and installs Tauri's WebKitGTK dependencies on Linux.

## Commit style

Commit each logically complete step as soon as all checks pass, tests
together with the code they cover, and push; never leave finished work
uncommitted or commit a red tree to `main` (unfinished plan work goes to a
pushed `wip` commit on its `plan/<slug>` branch, [`AGENTS.md`](AGENTS.md)
§4.7). Stage explicit paths of your own changes,
never `git add -A`, and keep one logical change per commit (full rules:
[`AGENTS.md`](AGENTS.md) §9).

Conventional, imperative subjects with a scope (at most 72 characters), and
a body that explains what changed and why:

```text
feat(indexer): add durable job queue
perf(search): binary first-pass vector scan
bench(rerank): bake-off report for multilingual cross-encoders
docs(adr): 0023 lock budgets v1
```

Commits that belong to a plan end with trailers naming the plan and the
steps they complete, so `git log --grep "Plan: <slug>"` lists the whole plan
([`AGENTS.md`](AGENTS.md) §9):

```text
Plan: 2026-12-04-<slug>
Step: S2.3
Refs: ADR-0059, SPEC-0007-R11
```

## Licensing

Seeky is MIT-licensed; contributions are accepted under the same license. Any
new dependency, model, runtime, or dataset must pass the license gate
([ADR-0022](docs/adr/0022-permissive-license-gate.md)).

## Screenshots and privacy

Keep Seeky captures under `docs/assets/screenshots/seeky/`. Never commit
document content, personal paths, or private corpora; redact paths in Gety
captures under `docs/assets/screenshots/gety/`.
