# Release scope and D1 budget for 1.0

- **Status:** draft
- **Owner:** unassigned
- **Approved:**
- **Updated:** 2026-12-04
- **Branch:** `plan/2026-12-04-release-scope-and-budget`
- **Records:** ADR-0062 (new, supersedes ADR-0040's D1 value only); SPEC-0015
  v0.6 (R5, R6, R13's §6.4 reference, R16, §4.1, §4.2, §4.8, §5.5, §5.9, §6.2,
  §6.3, §6.4, Q1, Q3, Q6); SPEC-0013 (R6, §6.2, header, changelog);
  [methodology](../benchmarks/methodology.md) §5.3; no public contract changes

## Current state

- **Next:** S1.1 — ADR-0062 is already drafted at
  [`docs/adr/0062-installer-budget-200-mb.md`](../../adr/0062-installer-budget-200-mb.md);
  review it, then amend SPEC-0015 to v0.6 (S1.2).
- **Work in progress:** none. This plan is `draft`: nothing may be implemented
  until a maintainer or a delegated reviewer sets `Status: approved` and fills
  the `Approved:` line (AGENTS.md §4.3).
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
  - Archived benchmark reports and `docs/archive/` keep their 25 MB figures. They
    are history and are not edited.

## Context and goal

The 1.0 release path exists: SPEC-0015 (Accepted v0.5) fixes the artifact
matrix, the release record, the checklist, and the gate; `tools/seeky-release`
implements it, `.github/workflows/release-bundles.yml` builds the matrix, and the
2026-11-30 distribution run measured every artifact
([summary](../benchmarks/results/2026-11-30-distribution/summary.md)). Three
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

A fourth item, the **Linux glibc floor**, is unrelated to the three decisions but
belongs to the same release work: `.github/workflows/release-bundles.yml:98`
builds Linux on `ubuntu-24.04`, while SPEC-0015 §4.1 declares Ubuntu 22.04 /
glibc 2.35 as the minimum. A binary built on 24.04 records glibc 2.39 symbols
and refuses to start on 22.04. The distribution report records that an earlier
run on `ubuntu-22.04` built both Linux formats successfully
([summary](../benchmarks/results/2026-11-30-distribution/summary.md) §3, threats
to validity).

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

**Done when:** the records above agree on 200 MB and on unsigned-by-default with
no clean-VM gate; the release tool's gate passes the measured AppImage; the Linux
artifact is built on the declared minimum; the three maintainer-queue rows are
closed; and every hardware-free check is green.

## Scope and non-scope

- **In scope:** ADR-0062; the SPEC-0015 v0.6 amendment (signing obligation,
  clean-VM dependency, D1); SPEC-0013 and methodology alignment; the release
  tool's config and tests; the two user-doc locales; the glibc runner pin; the
  maintainer-queue rows.
- **Not in scope:**
  - Publishing, tagging, uploading artifacts, or creating a release. Still a
    maintainer-only action (SPEC-0015-R33, AGENTS.md §4.5).
  - D2, O3, V3, or any runtime/quality budget. D1 is the only budget changed.
  - The AppImage's contents (no library exclusion, no per-format budget). The
    AppImage ships as it is, which is the point of ADR-0062.
  - macOS/Windows signing as a future feature. It can return by amending
    SPEC-0015 again; nothing here forbids it.
  - Windows ARM64 and macOS x86_64 verification. Without a clean-VM gate they
    ship declared but unverified; that is open question 3.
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

**glibc.** Pin the Linux release leg to `ubuntu-22.04`, which restores the
minimum SPEC-0015 already declares. This is a direct fix, not an ADR: it changes
no rule, only the builder, and the distribution report records that the older
image builds both formats. If GitHub retires the 22.04 runner, the durable
variant is an `ubuntu:22.04` container build; that decision is open question 4.

Rejected alternatives:

| Alternative | Why not |
|---|---|
| Delete the signing requirements (R12–R16) entirely | They encode a real property (declared state, no key material, separation from asset trust) that is already implemented and costs nothing to keep. |
| Keep signing as "required before GA" and ship unsigned only temporarily | That is the status quo the maintainer just rejected; it leaves the queue item open and the GA claim unmet. |
| Keep clean-VM as a 1.0 gate | It needs a person and a VM and blocks the release; the maintainer accepts an unverified minimum instead. |
| Drop the AppImage instead of raising D1 | Loses the portable Linux format for a bundler packaging choice (ADR-0062 alternatives). |
| Per-format budget or a library-exclusion ADR | More rules and a fragile runtime-dependency list for the same outcome as one 200 MB ceiling. |
| Raise the Linux minimum to Ubuntu 24.04 | Contradicts SPEC-0015 §4.1 and excludes 22.04 LTS users, while the 22.04 build is known to work. |
| Edit ADR-0040 in place | Accepted ADRs are immutable; only a superseding ADR is allowed (AGENTS.md §3, ADR index rules). |

## Waves

### Wave 1 — Records: ADR-0062 and the spec amendments

- [ ] S1.1 Write ADR-0062 "D1 installer budget becomes 200 MB" (supersedes
  ADR-0040 decision 1 for D1 only, states 200,000,000 decimal bytes per
  artifact, keeps D2, keeps the AppImage). Draft already exists; review and
  finalize it.
- [ ] S1.2 Amend SPEC-0015 to v0.6: R5 default `200,000,000`; R6 records the
  minimum OS as declared and explicitly unverified in 1.0; R16 keeps
  performed-or-absent recording and certificate expiry rules without implying
  notarization is expected; R13's `[human] §6.4 items 1–4` reference follows the
  renumbering; §4.1 signature column and minimum-OS note; §4.2 example becomes
  an unsigned artifact with a reason; §4.8 `installer_budget_bytes` and
  `notarize_macos`; §5.5 normal-1.0-state table; §5.9 custody procedure marked
  optional; §6.2 D1 row and status paragraph; §6.3 conditional signing
  inspection; §6.4 removes the certificate, notarization and clean-VM steps and
  renumbers the rest; Q1, Q3, Q6; §8 changelog row and the header status/version
  lines.
- [ ] S1.3 Align the documents that cite D1: SPEC-0013 header, R6 and §6.2 table
  (200 MB); methodology §5.3 (200,000,000 bytes, citing ADR-0062).
- [ ] S1.4 Delegated acceptance review of ADR-0062 and both amendments by a
  session that did not write them (ADR-0029); set `Status: approved` and the
  `Approved:` line only after that review.
- [ ] S1.5 When ADR-0062 is Accepted: set ADR-0040's status line to
  `Accepted (D1 superseded by ADR-0062)` and add the ADR and spec index rows.
  Those are shared files, so the rows are proposed in the PR description
  (AGENTS.md §4.6).

**Acceptance:** a reader of SPEC-0015 finds no obligation to obtain a
certificate, notarize, or run a clean VM for 1.0; every live mention of D1 reads
200,000,000 bytes; ADR-0040 is marked superseded for D1 only; the spec index and
changelogs carry the new versions.
**Tests:** `python tools/spec-tests/spec_tests.py --check` (every Implemented
requirement's named test still exists after the §6.1 table edits);
`python tools/plan-status/plan_status.py --check`. No code test changes in this
wave.

### Wave 2 — Config, builder, docs, queue

- [ ] S2.1 `tools/seeky-release/release.config.json`:
  `installer_budget_bytes` → `200000000`. Update the expectations in
  `tests/test_record.py:207` and `tests/support.py:459`, and add
  `appimage_at_measured_size_passes_d1`, which feeds the recorded 89,856,504 B
  AppImage through `d1_verdicts` and expects `pass` (regression test for
  ADR-0062).
- [ ] S2.2 Pin the Linux release leg to `ubuntu-22.04` in
  `.github/workflows/release-bundles.yml` (matrix entry and its comment), so the
  artifact matches SPEC-0015 §4.1's declared glibc 2.35 minimum.
- [ ] S2.3 User docs, both locales: `docs/user/getting-started.md` (en, line 86)
  and `docs/user/pt/getting-started.md` (pt, line 96) state installer ≤ 200 MB;
  correct the stale first-run download figure to the locked 350 MB (ADR-0037);
  state that 1.0 artifacts are unsigned and what the OS will ask the user.
- [ ] S2.4 Remove the **Signing certificates and notarization** and
  **Clean-machine validation** rows from `docs/plans/maintainer-queue.md`,
  rewrite the **AppImage size** row as resolved by ADR-0062, and record the
  outcome in this plan's Log. Only after Wave 1 is Accepted.
- [ ] S2.5 Full green: `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`,
  `python -m unittest discover -s tools/seeky-release/tests`,
  `python tools/spec-tests/spec_tests.py --check`,
  `python tools/plan-status/plan_status.py --check`, and a guard grep proving that
  `25 MB`, `25_000_000`, and `25000000` survive only in `docs/archive/`,
  `docs/benchmarks/results/`, and this plan's history.
- [ ] S2.6 Re-run the `release-bundles` workflow on the pinned Linux leg (no
  secrets, no publishing) and record the D1 verdicts and the glibc floor in this
  plan's Log. This needs a CI run, not a person.

**Acceptance:** the release tool's D1 gate passes the measured AppImage and still
reports exact bytes; the Linux artifact is built on Ubuntu 22.04; both user-doc
locales agree with the locked budgets; the queue holds no release blocker for
signing, clean-VM, or AppImage size; the full hardware-free suite is green.
**Tests:** `appimage_at_measured_size_passes_d1` (new);
`installer_budget_uses_the_release_key` and
`installer_size_gate_reports_exact_bytes` (updated constants);
`release_record_separates_artifact_signature_from_asset_trust` and
`notarization_and_timestamp_are_recorded_not_assumed` (unchanged, must stay
green); the whole `tools/seeky-release/tests` suite.

## Affected files and modules

```text
docs/adr/0062-installer-budget-200-mb.md      new
docs/adr/README.md                            index row (shared, PR description)
docs/adr/0040-locked-budgets-v1.md            status line only, after acceptance
docs/specs/SPEC-0015-release-packaging-and-signing.md   v0.6 amendment
docs/specs/SPEC-0013-provisioning-and-distribution.md   D1 alignment
docs/specs/README.md                          index row (shared, PR description)
docs/benchmarks/methodology.md                §5.3 D1 row
docs/plans/maintainer-queue.md                three rows (shared, PR description)
docs/user/getting-started.md                  en
docs/user/pt/getting-started.md               pt
tools/seeky-release/release.config.json       D1 default
tools/seeky-release/tests/test_record.py      expectation + new test
tools/seeky-release/tests/support.py          fixture threshold
.github/workflows/release-bundles.yml         Linux runner pin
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
| GitHub retires the `ubuntu-22.04` runner | the release workflow fails to schedule | fall back to an `ubuntu:22.04` container build (open question 4) |
| A live document keeps 25 MB | contradictory promise | S2.5's guard grep; the archive is the only allowed home for the old number |
| Rollback | | revert the config and docs to 25 MB and re-require signing by a further SPEC-0015 amendment; ADR-0062 is superseded by a new ADR, never edited |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Exact D1 byte value | 200,000,000 decimal; 209,715,200 binary | 200,000,000, matching the convention SPEC-0015 Q6 fixed and ADR-0037's decimal D2 | S2.1 |
| 2 | What happens to `release.notarize_macos` | remove the key; keep it at `false` | keep it at `false`, documented as unused in 1.0, so a future signed release needs no new key | S1.2 |
| 3 | Does Windows ARM64 NSIS stay in the 1.0 matrix without a clean-VM check? | keep, built only on request; drop from 1.0 | keep it built only on request and declare it unverified; dropping it is a scope change the maintainer did not ask for | S1.2 |
| 4 | glibc when `ubuntu-22.04` retires | container build; raise the minimum by ADR | pin 22.04 now, container later; raising the minimum is a separate decision | S2.2 |
| 5 | The user docs' D2 figure (250 MB) is stale | correct to 350 MB; leave it | correct it in S2.3; it contradicts the locked budget | S2.3 |

## Decisions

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
