# Release scope and D1 budget for 1.0

- **Status:** in progress
- **Owner:** deepseek-ultrafast
- **Approved:** maintainer (bgeneto), 2026-12-04
- **Updated:** 2026-12-04
- **Branch:** `plan/2026-12-04-release-scope-and-budget`
- **Records:** ADR-0062 (new, supersedes ADR-0040's D1 value only); ADR-0063
  (new, Linux minimum Ubuntu 24.04 / glibc 2.39); SPEC-0015 v0.6 (R1, R5, R6,
  R10, R13's §6.4 reference, R16, §4.1, §4.2, §4.8, §5.5, §5.9, §6.2, §6.3,
  §6.4, Q1, Q3, Q6; removes the Windows ARM64 artifact); SPEC-0013 (R6, §6.2,
  header, changelog); [methodology](../benchmarks/methodology.md) §5.3; no
  public contract changes beyond the release matrix

## Current state

- **Next:** S2.6 — dispatch `release-bundles.yml` on this branch and record the
  per-artifact D1 verdicts, the built target list, and the Linux glibc
  requirement in the Log.
- **Work in progress:** none. S2.5 is green: fmt, clippy, the workspace tests,
  the 90 release-tool tests, the spec and plan checks. The guard grep found and
  fixed `INSTALLER_LIMIT_BYTES` and the workflow's own D1 budget, both still at
  25 MB.
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
  and `python tools/spec-tests/spec_tests.py --check`.
- **Notes for the next agent:**
  - Line numbers below were read on 2026-12-04 and will move; re-grep before
    editing.
  - Do **not** edit ADR-0040's decision. Only its status line changes, and only
    when ADR-0062 is Accepted: `Accepted (D1 superseded by ADR-0062)`.
  - "Remove signing" is not "delete R12/R13/R14/R16". The signature *recording*
    machinery works and stays; what goes is the obligation to obtain
    certificates and notarize before GA (see Decision D1).
  - `docs/user/getting-started.md` also carries a stale D2 figure (250 MB against
    the locked 350 MB, ADR-0037). Fix both numbers in S2.3 while the file is open.
  - Archived benchmark reports and `docs/archive/` keep their 25 MB figures and
    their Ubuntu 22.04 notes. They are history and are not edited.

## Context and goal

The 1.0 release path exists: SPEC-0015 (Accepted v0.5) fixes the artifact
matrix, the release record, the checklist, and the gate; `tools/seeky-release`
implements it, `.github/workflows/release-bundles.yml` builds the matrix, and the
2026-11-30 distribution run measured every artifact
([summary](../benchmarks/results/2026-11-30-distribution/summary.md)). Four
release decisions have sat in
[`maintainer-queue.md`](../maintainer-queue.md) as blockers, and the maintainer
resolved them on 2026-12-04:

1. **Signing and notarization are not needed.** Seeky 1.0 ships declared
   unsigned; no Windows certificate, Apple Developer ID, notarization, or
   stapling is required, now or for the GA claim.
2. **Clean-machine validation is not needed** for 1.0. The declared minimum OS
   per platform stays a declaration, recorded honestly as unverified.
3. **D1 rises from 25 MB to 200 MB.** The Linux AppImage measures
   89,856,504 B because `linuxdeploy` bundles the WebKitGTK/GTK closure; the
   budget is the only reason it fails.
4. **Windows ARM64 NSIS is dropped from the 1.0 matrix.** It was configured but
   never built or verified; without a clean-machine check it would ship
   untested, so 1.0 targets Windows x64 only.

Two more release-scope items came out of the same review:

- **The Linux minimum rises to Ubuntu 24.04 / glibc 2.39** (ADR-0063).
  `.github/workflows/release-bundles.yml:98` builds Linux on `ubuntu-24.04`,
  while SPEC-0015 §4.1 declares Ubuntu 22.04 / glibc 2.35. A binary built on
  24.04 records glibc 2.39 symbols and refuses to start on 22.04. The
  distribution report records that an earlier run on `ubuntu-22.04` built both
  formats successfully
  ([summary](../benchmarks/results/2026-11-30-distribution/summary.md) §3,
  threats to validity), so pinning was viable; the maintainer chose to declare
  24.04 instead, and 22.04 is no longer supported in 1.0.
- **The maintainer confirmed the theme × locale manual check** on 2026-12-04
  ([record](../validation/2026-12-04-theme-locale-manual-check.md)); that is not
  part of this plan but removes one manual-check item from the release path.

Current binding text that says otherwise:

- D1 25 MB: [methodology](../benchmarks/methodology.md) §5.3 (line 260),
  ADR-0040 decision 1 (line 55), SPEC-0015-R5 (line 128), §4.8 (line 478) and
  §6.2 (line 820), SPEC-0013 header (line 11), R6 (line 97) and §6.2 (line 767),
  `tools/seeky-release/release.config.json:5`, and three test expectations.
- Signing/notarization as the normal state: SPEC-0015 §4.1 (lines 205–209),
  §4.2 example (line 272), §5.5 (lines 606–617), §5.9 (lines 671–690), §6.4
  items 2–5 (lines 869–877), Q3 (line 899), R13's `[human] §6.4 items 1–4`
  reference.
- Clean-VM as the verifier of the minimum OS: SPEC-0015 §4.1 note (lines
  211–216), §6.4 item 6 (lines 878–880), Q1 (line 897).
- The Linux minimum: SPEC-0015 §4.1 Linux row (line 209) and §4.2 example
  (line 281), `tools/seeky-release/seeky_release.py:160` (`minimum_os`
  `ubuntu-22.04`), the user docs' supported-system statements, and the
  `release-bundles.yml` comment that says a 22.04-minimum release must pin
  `ubuntu-22.04`.
- Windows ARM64 in the matrix: SPEC-0015-R1 (line 124), R10 (line 138), the §4.1
  Windows ARM64 row (line 206) and its gating note (lines 214–216), the
  optional include in `release-bundles.yml` (lines 19, 52, 104–118), the
  `windows-aarch64` catalog entry in `seeky_release.py` (lines 181–189), the
  release-tool fixtures in `tests/support.py`, and
  `docs/user/build-and-install-windows.md:13`.

**Done when:** the records above agree on 200 MB, on unsigned-by-default with no
clean-VM gate, on Ubuntu 24.04 as the Linux minimum, and on a four-target matrix
without Windows ARM64; the release tool's gate passes the measured AppImage; the
Windows ARM64 build path and its catalog entry are gone; the maintainer-queue
rows for signing, clean-VM, AppImage size, and the glibc floor are closed; and
every hardware-free check is green.

## Scope and non-scope

- **In scope:** ADR-0062 and ADR-0063; the SPEC-0015 v0.6 amendment (signing
  obligation, clean-VM dependency, D1, Linux minimum, Windows ARM64 removal);
  SPEC-0013 and methodology alignment; the release tool's config, catalog, and
  tests; the two user-doc locales; the release workflow's Linux comment and its
  Windows ARM64 include; the maintainer-queue rows.
- **Not in scope:**
  - Publishing, tagging, uploading artifacts, or creating a release. Still a
    maintainer-only action (SPEC-0015-R33, AGENTS.md §4.5).
  - D2, O3, V3, or any runtime/quality budget. D1 is the only budget changed.
  - The AppImage's contents (no library exclusion, no per-format budget). The
    AppImage ships as it is, which is the point of ADR-0062.
  - macOS/Windows signing as a future feature. It can return by amending
    SPEC-0015 again; nothing here forbids it.
  - Supporting Ubuntu 22.04. ADR-0063 drops it; a compatibility shim is a
    separate decision.
  - macOS x86_64 verification. It is a cross-build and ships declared but
    unverified without the clean-VM gate.
  - Re-adding Windows ARM64. It can return with a verification plan; nothing
    here forbids it.
  - The visual retrieval pack and the legacy golden fixture; they have their own
    plan/queue items.

## Approach and rejected alternatives

The change is small in code and large in records, so it lands in two waves:
records first (so no requirement is left orphaned), then the implementation that
matches them.

**D1.** ADR-0062 is a superseding ADR because ADR-0040 decision 5 says a locked
value changes only that way. It changes D1 only and states the byte convention
(200,000,000 decimal). Every consumer then reads one key,
`release.installer_budget_bytes`, whose default becomes `200000000`.

**Signing.** The minimal amendment: the signature *contract* stays
(R12 separation from asset trust, R13 no key material, R14 explicit state, R16
recorded performed-or-absent), because it is implemented, tested, and keeps the
record honest. What changes is the expected state — §4.1's default column, §4.2's
example, §5.5's "normal 1.0 state", §6.4's certificate and notarization steps,
and Q3 — plus a sentence that an all-unsigned 1.0 is complete, not a gap.

**Clean-VM.** SPEC-0015-R6 keeps requiring a declared minimum OS per artifact;
the amendment removes the *verification* dependency: the declaration is recorded
as `declared, unverified` rather than waiting on a VM run. Q1's
WebView2-on-a-fresh-image question becomes a user report rather than a release
gate.

**Linux minimum.** Raise the declaration to Ubuntu 24.04 / glibc 2.39 through
ADR-0063, so the builder and the promise agree, and remove the 22.04 claim. The
release leg keeps building on `ubuntu-24.04`; the alternative (pin 22.04) works
today but depends on a runner GitHub will retire and separates the release
distro from CI.

**Windows ARM64.** Remove it from the matrix. It was configured but never built
or verified, and with the clean-VM gate gone there is no path to verify it; a
four-target matrix (Windows x64, macOS arm64/x64, Linux x64) is what 1.0
actually ships.

Rejected alternatives:

| Alternative | Why not |
|---|---|
| Delete the signing requirements (R12–R16) entirely | They encode a real property (declared state, no key material, separation from asset trust) that is already implemented and costs nothing to keep. |
| Keep signing as "required before GA" and ship unsigned only temporarily | That is the status quo the maintainer just rejected; it leaves the queue item open and the GA claim unmet. |
| Keep clean-VM as a 1.0 gate | It needs a person and a VM and blocks the release; the maintainer accepts an unverified minimum instead. |
| Drop the AppImage instead of raising D1 | Loses the portable Linux format for a bundler packaging choice (ADR-0062 alternatives). |
| Per-format budget or a library-exclusion ADR | More rules and a fragile runtime-dependency list for the same outcome as one 200 MB ceiling. |
| Pin the Linux build to `ubuntu-22.04` | Works today, but depends on a runner GitHub will retire and builds the release on a different distro than CI (ADR-0063 alternatives). |
| Keep Windows ARM64 configured but unverified, or verify it | Shipping an untested installer doubles the untested surface; verifying it needs a Windows-on-ARM machine and a plan of its own. |
| Edit ADR-0040 in place | Accepted ADRs are immutable; only a superseding ADR is allowed (AGENTS.md §3, ADR index rules). |

## Waves

### Wave 1 — Records: ADR-0062 and the spec amendments

- [x] S1.1 Write ADR-0062 "D1 installer budget becomes 200 MB" (supersedes
  ADR-0040 decision 1 for D1 only, states 200,000,000 decimal bytes per
  artifact, keeps D2, keeps the AppImage) and ADR-0063 "The Linux minimum is
  Ubuntu 24.04 (glibc 2.39)" (keeps the 24.04 builder, drops the 22.04 claim).
  Both drafts exist; review and finalize them.
- [x] S1.2 Amend SPEC-0015 to v0.6: R1 and R10 drop `windows-aarch64`; R5 default
  `200,000,000`; R6 records the minimum OS as declared and explicitly unverified
  in 1.0; R16 keeps performed-or-absent recording and certificate expiry rules
  without implying notarization is expected; the `[human] §6.4 item 6`
  references in R1 and R13 follow the renumbering; §4.1 removes the Windows
  ARM64 row, sets the Linux minimum to Ubuntu 24.04 / glibc 2.39, and rewrites
  the signature column and the minimum-OS note; §4.2 example becomes an unsigned
  artifact with a reason and `minimum_os` `ubuntu-24.04`; §4.8
  `installer_budget_bytes` and `notarize_macos`; §5.5 normal-1.0-state table;
  §5.9 custody procedure marked optional; §6.2 D1 row and status paragraph;
  §6.3 conditional signing inspection; §6.4 removes the certificate,
  notarization and clean-VM steps and renumbers the rest; Q1, Q3, Q6; §8
  changelog row and the header status/version lines.
- [x] S1.3 Align the documents that cite D1: SPEC-0013 header, R6 and §6.2 table
  (200 MB); methodology §5.3 (200,000,000 bytes, citing ADR-0062).
- [x] S1.4 Acceptance of ADR-0062, ADR-0063, and both amendments, satisfied by
  the maintainer's approval of 2026-12-04 (ADR-0029 allows the maintainer to
  accept without a delegated review); both ADRs read Accepted.
- [x] S1.5 When ADR-0062 is Accepted: set ADR-0040's status line to
  `Accepted (D1 superseded by ADR-0062)` and finalize the ADR and spec index
  rows for 0062 and 0063. Those are shared files; the rows are on this branch
  and must be re-applied by the merger in one commit (AGENTS.md §4.6).

**Acceptance:** a reader of SPEC-0015 finds no obligation to obtain a
certificate, notarize, or run a clean VM for 1.0; every live mention of D1 reads
200,000,000 bytes; ADR-0040 is marked superseded for D1 only; the spec index and
changelogs carry the new versions.
**Tests:** `python tools/spec-tests/spec_tests.py --check` (every Implemented
requirement's named test still exists after the §6.1 table edits);
`python tools/plan-status/plan_status.py --check`. No code test changes in this
wave.

### Wave 2 — Config, builder, docs, queue

- [x] S2.1 `tools/seeky-release/release.config.json`:
  `installer_budget_bytes` → `200000000`. Update the expectations in
  `tests/test_record.py:207` and `tests/support.py:459`, and add
  `appimage_at_measured_size_passes_d1`, which feeds the recorded 89,856,504 B
  AppImage through `d1_verdicts` and expects `pass` (regression test for
  ADR-0062).
- [x] S2.2 Remove the Windows ARM64 build path from
  `.github/workflows/release-bundles.yml`: the `include_windows_aarch64` input
  and env, and the conditional matrix block. Rewrite the Linux comment so it
  states Ubuntu 24.04 as the declared minimum and keeps the 24.04 runner
  (ADR-0063).
- [x] S2.3 User docs, both locales: `docs/user/getting-started.md` (en, line 86)
  and `docs/user/pt/getting-started.md` (pt, line 96) state installer ≤ 200 MB;
  correct the stale first-run download figure to the locked 350 MB (ADR-0037);
  state that 1.0 artifacts are unsigned and what the OS will ask the user; state
  the supported systems as Windows 10/11 x64, macOS 12 arm64/x64, and Ubuntu
  24.04 or newer; remove the "Windows ARM64 (configured but unverified)" row in
  `docs/user/build-and-install-windows.md:13` and the "signed installers" claim
  in `docs/user/README.md` and `docs/user/getting-started.md`.
- [x] S2.4 Remove the **Signing certificates and notarization**,
  **Clean-machine validation**, and **Linux glibc floor** rows from
  `docs/plans/maintainer-queue.md`, rewrite the **AppImage size** row as resolved
  by ADR-0062, and record the outcome in this plan's Log. Only after Wave 1 is
  Accepted.
- [x] S2.5 Full green: `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`,
  `python -m unittest discover -s tools/seeky-release/tests`,
  `python tools/spec-tests/spec_tests.py --check`,
  `python tools/plan-status/plan_status.py --check`, and a guard grep proving that
  `25 MB`, `25_000_000`, `25000000`, `ubuntu-22.04`, and `windows-aarch64`
  survive only in `docs/archive/`, `docs/benchmarks/results/`, and this plan's
  history.
- [~] S2.6 Re-run the `release-bundles` workflow on the current Linux leg (no
  secrets, no publishing) and record the D1 verdicts, the artifact's glibc
  requirement, and the built target list in this plan's Log. This needs a CI
  run, not a person. — deepseek-ultrafast, 2026-12-04, [run
  47452214813](https://github.com/bgeneto/seeky/actions/runs/47452214813)
- [x] S2.7 Remove `windows-aarch64` from the release tool: the `Target` entry in
  `tools/seeky-release/seeky_release.py`, the fixture maps in
  `tests/support.py`, and the counts in the matrix/record tests; the
  `linux-x86_64` catalog minimum is `ubuntu-24.04`. The matrix test now asserts
  four builds and six artifacts, and the whole suite is green.

**Acceptance:** the release tool's D1 gate passes the measured AppImage and still
reports exact bytes; the matrix is four targets with no Windows ARM64 build path;
the Linux artifact is built on Ubuntu 24.04 and the records declare it; both
user-doc locales agree with the locked budgets and supported systems; the queue
holds no release blocker for signing, clean-VM, AppImage size, or the glibc
floor; the full hardware-free suite is green.
**Tests:** `appimage_at_measured_size_passes_d1` (new);
`installer_budget_uses_the_release_key` and
`installer_size_gate_reports_exact_bytes` (updated constants);
`builds_cover_every_target_and_every_artifact` (four targets);
`release_record_separates_artifact_signature_from_asset_trust` and
`notarization_and_timestamp_are_recorded_not_assumed` (unchanged, must stay
green); the whole `tools/seeky-release/tests` suite.

## Affected files and modules

```text
docs/adr/0062-installer-budget-200-mb.md      new
docs/adr/0063-linux-minimum-ubuntu-24-04.md   new
docs/adr/README.md                            index rows (shared, PR description)
docs/adr/0040-locked-budgets-v1.md            status line only, after acceptance
docs/specs/SPEC-0015-release-packaging-and-signing.md   v0.6 amendment
docs/specs/SPEC-0013-provisioning-and-distribution.md   D1 alignment
docs/specs/README.md                          index row (shared, PR description)
docs/benchmarks/methodology.md                §5.3 D1 row
docs/plans/maintainer-queue.md                four rows (shared, PR description)
docs/user/getting-started.md                  en: budgets, unsigned, supported systems
docs/user/pt/getting-started.md               pt: same
docs/user/build-and-install-windows.md        ARM64 row
docs/user/README.md                           signed-installer claim
tools/seeky-release/release.config.json       D1 default
tools/seeky-release/seeky_release.py          Target catalog: minimum_os, drop windows-aarch64
tools/seeky-release/tests/test_record.py      expectation + new test
tools/seeky-release/tests/support.py          fixture threshold and build maps
.github/workflows/release-bundles.yml         ARM64 include removed, Linux comment
CHANGELOG.md                                  one entry (shared, PR description)
```

**Public contracts:** none of the AGENTS.md §4.2 list changes. The release record
schema is unchanged, so existing `releases/<version>/release.json` files stay
valid; `release.installer_budget_bytes` is internal tool configuration; D1 is a
published target, so the user documentation must match it.

## Risks and rollback

| Risk | How it shows | Mitigation / rollback |
|---|---|---|
| Unsigned installers trigger SmartScreen and Gatekeeper prompts | users report a blocked or "unidentified developer" install | install notes in both locales say so and give the OS steps; this is the accepted cost of the decision |
| A 200 MB ceiling stops catching accidental payload growth | an artifact jumps by tens of MB and still passes | per-artifact bytes stay in the record and report; D2 still bounds the first-run download; the checklist prints measured values |
| The declared minimum OS is wrong somewhere | a user on the oldest supported system cannot start the app | the record marks it `declared, unverified`; a report becomes a doc/record correction, not a release failure |
| Ubuntu 22.04 users cannot run 1.0 | a user on 22.04 LTS reports a glibc error | support statement says 24.04; building from source remains possible; a compatibility shim is a separate decision |
| Windows-on-ARM users cannot run 1.0 | a Surface/ARM user finds no installer | the matrix says Windows x64 only; re-adding it needs a verification plan, not a flag |
| A live document still claims 22.04, ARM64, 25 MB, or signed installers | contradictory promise | S2.5's guard grep; the archive is the only allowed home for the old claims |
| Rollback | | revert the config and docs to 25 MB and re-require signing by a further SPEC-0015 amendment; ADR-0062 is superseded by a new ADR, never edited |

## Open questions

None open. The five questions asked on 2026-12-04 were answered by the
maintainer:

| # | Answer | Recorded as |
|---|---|---|
| 1 | D1 is 200,000,000 decimal bytes | confirmation of D2 |
| 2 | `release.notarize_macos` stays at `false` | D7 |
| 3 | Windows ARM64 NSIS is dropped from 1.0 | D5 |
| 4 | The Linux minimum rises to Ubuntu 24.04 by ADR-0063 | D6 |
| 5 | The user-docs D2 figure is corrected to 350 MB | D8 |

## Decisions

### D9 — D1 stays 200,000,000 decimal (2026-12-04)

- By: maintainer
- Options: 200,000,000 decimal; 209,715,200 binary
- Chosen: 200,000,000, the convention SPEC-0015 Q6 fixed and D2 already uses;
  this confirms D2 rather than reversing it
- Revert: supersede ADR-0062

### D8 — The user-docs D2 figure is corrected to 350 MB (2026-12-04)

- By: maintainer
- Options: correct it; leave it
- Chosen: correct it in S2.3, because 250 MB contradicts the locked D2
  (ADR-0037)
- Revert: revert the doc line

### D7 — `release.notarize_macos` stays at `false` (2026-12-04)

- By: maintainer
- Options: remove the key; keep it at `false`
- Chosen: keep it at `false`, documented as unused in 1.0, so a future signed
  release needs no new key
- Revert: remove the key in a SPEC-0015 amendment

### D6 — The Linux minimum becomes Ubuntu 24.04 / glibc 2.39 (2026-12-04)

- By: maintainer
- Options: pin the release leg to 22.04; raise the minimum by ADR
- Chosen: raise the minimum through ADR-0063, which reverses D3's runner pin;
  Ubuntu 22.04 is no longer supported in 1.0
- Revert: supersede ADR-0063 and pin the release leg to `ubuntu-22.04`

### D5 — Windows ARM64 NSIS is dropped from 1.0 (2026-12-04)

- By: maintainer
- Options: keep it built only on request; drop it from the matrix
- Chosen: drop it, because it was never built or verified and the removed
  clean-VM gate leaves no path to verify it; 1.0 targets Windows x64
- Revert: amend SPEC-0015 to restore R1/R10 and the workflow include

### D4 — The queue rows go only after the records are Accepted (2026-12-04)

- By: deepseek-ultrafast
- Options: delete the rows with the draft plan; delete them in S2.4 after review
- Chosen: S2.4, because a queue row is the only pointer to an open release
  requirement, and removing it while SPEC-0015 still requires signing would hide
  the requirement rather than close it
- Revert: restore the three rows from this plan's Context section

### D3 — The glibc pin is a direct fix, not part of ADR-0062 (2026-12-04)

- By: deepseek-ultrafast
- Options: fold the minimum-OS change into the ADR; treat the runner pin as
  implementation
- Chosen: implementation, because it restores a minimum SPEC-0015 already
  declares and changes no rule; raising the minimum would need an ADR
- Revert: restore `ubuntu-24.04` in the matrix entry

### D2 — D1 is per artifact at 200,000,000 decimal bytes (2026-12-04)

- By: deepseek-ultrafast
- Options: per-format budget; single 200 MB ceiling
- Chosen: single decimal ceiling, because it needs no exception list and matches
  the convention SPEC-0015 Q6 fixed
- Revert: supersede ADR-0062

### D1 — "Remove signing" means "not required", not "delete the contract" (2026-12-04)

- By: deepseek-ultrafast
- Options: delete R12–R16; keep the recording contract and drop the obligation
- Chosen: keep R12/R13/R14/R16, because they are implemented, tested, and keep a
  release honest about what it is; drop the certificate, notarization, and GA
  obligations instead
- Revert: amend SPEC-0015 to re-require signing

## Log

- 2026-12-04 — deepseek-ultrafast — plan and ADR-0062 written as drafts after the
  maintainer's 2026-12-04 decisions (no signing/notarization, no clean-VM gate,
  D1 200 MB) and the glibc finding; no implementation started, nothing approved.
- 2026-12-04 — deepseek-ultrafast — maintainer answered the five questions:
  D1 200,000,000 decimal; `notarize_macos` at `false`; Windows ARM64 dropped;
  Linux minimum raised to Ubuntu 24.04 by ADR-0063; D2 doc corrected to 350 MB.
  ADR-0063 written; plan waves, scope, risks, and affected files updated; still
  `draft`, nothing approved.
- 2026-12-04 — deepseek-ultrafast — maintainer approved the plan ("lets do
  this") and it is now `in progress` at S1.1: ADR-0062 and ADR-0063 written,
  acceptance deferred to S1.4. Next: SPEC-0015 v0.6 (S1.2).
- 2026-12-04 — deepseek-ultrafast — S1.2: SPEC-0015 is v0.6. D1 reads
  200,000,000; R1/R10 and §4.1 drop Windows ARM64; Linux minimum is Ubuntu
  24.04 / glibc 2.39 (ADR-0063); signing and notarization are no longer required
  and §6.4 loses the certificate, notarization, and clean-VM steps (renumbered
  references in R1/R3/R4/R13/R16); §4.2 example, §5.1 step 3, §5.5, §5.9, §6.2,
  §6.3, Q1, Q3, Q6, C4 updated; §8 has the v0.6 row. `spec_tests.py --check`
  green. Next: S1.3.
- 2026-12-04 — deepseek-ultrafast — S1.3: SPEC-0013 is v0.9 (header, R6, §6.2,
  changelog) and methodology §5.3 reads D1 ≤ 200 MB citing ADR-0062. Next: S1.4.
- 2026-12-04 — deepseek-ultrafast — S1.4: ADR-0062 and ADR-0063 are Accepted by
  the maintainer's approval of 2026-12-04; the ADR index rows follow. Next: S1.5.
- 2026-12-04 — deepseek-ultrafast — S1.5: ADR-0040 reads `Accepted (D1
  superseded by ADR-0062)` and the spec index rows for SPEC-0013 v0.9 and
  SPEC-0015 v0.6 are in. **Wave 1 complete**; `spec_tests.py --check` and
  `plan_status.py --check` green. Next: S2.1.
- 2026-12-04 — deepseek-ultrafast — S2.1: `installer_budget_bytes` is
  200,000,000; the D1-miss test now lowers the budget through `--config` instead
  of writing a 200 MB artifact (T: had 0 bytes free during the first run; the
  suite is green with temp on C:). New `appimage_at_measured_size_passes_d1`.
  Next: S2.2.
- 2026-12-04 — deepseek-ultrafast — S2.2: the Windows ARM64 include, input, and
  env are gone from elease-bundles.yml; the Linux comment states the declared
  Ubuntu 24.04 minimum (ADR-0063). YAML parses. Next: S2.7.
- 2026-12-04 — deepseek-ultrafast — S2.7: `windows-aarch64` is gone from the
  `Target` catalog, the fixture maps, and the matrix/record counts; the
  `linux-x86_64` minimum is `ubuntu-24.04`. 90 release-tool tests green. Next:
  S2.3.
- 2026-12-04 — deepseek-ultrafast — S2.3: en/pt getting-started state D1 200 MB,
  D2 350 MB, unsigned artifacts, and the supported systems (Windows 10 1809 x64,
  macOS 12 arm64/x64, Ubuntu 24.04+); the ARM64 rows, the signed-installer
  claims, and the privacy uninstall sentence are corrected. Next: S2.4.
- 2026-12-04 — deepseek-ultrafast — S2.4: the signing, clean-VM, AppImage, and
  glibc rows are gone from `maintainer-queue.md`; the outcomes are ADR-0062,
  ADR-0063, and the SPEC-0015 v0.6 amendment. Five items remain. Next: S2.5.
- 2026-12-04 — deepseek-ultrafast — S2.5: the guard grep caught two live 25 MB
  values the earlier steps missed — `INSTALLER_LIMIT_BYTES` in
  `seeky-provision/src/selection.rs` and the workflow's own `BUDGET_BYTES` — plus
  the evidence example and the tool README's ARM64 tree; all fixed. fmt, clippy,
  `cargo test --workspace`, the 90 release-tool tests, `spec_tests.py`, and
  `plan_status.py` are green. Guard exceptions: `tools/seeky-pdfium` keeps its
  `windows-aarch64` platform map (asset staging, not the installer matrix) and
  `V3` is the 250 MB visual-pack budget. Note: T: (the environment temp drive)
  was completely full; the suites were run with `TEMP`/`TMP` on C:. Next: S2.6.
- 2026-12-04 — deepseek-ultrafast — S2.6 claimed and dispatched:
  [run 47452214813](https://github.com/bgeneto/seeky/actions/runs/47452214813)
  on `f31d6d1d` builds the four-target matrix; the D1 verdicts and the built
  target list are recorded here when it finishes.
