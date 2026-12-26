# One release tool, and every installer is built twice

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** delegated reviewer, a separate agent that wrote none of it (llm:claude-opus-5-6, ADR-0029), 2026-12-26, after two rounds
- **Updated:** 2026-12-26
- **Branch:** `plan/2026-12-26-one-release-tool`, on top of `plan/2026-12-25-spec-promised-tests-release`
- **Records:** ADR-0110 (amends ADR-0062 decision 5 and one consequence of ADR-0042); SPEC-0015 v0.10 ([table](#what-happens-to-each-requirement))

## Current state

- **Next:** nothing; the pull requests 235, 237, 238, 239, and 242 wait for the maintainer, in this order
- **Work in progress:** none
- **Verify before continuing:** `python -m unittest discover -s tools/seeky-release/tests`
- **Notes for the next agent:** stress runs fill the temporary folder; delete it between them

## Context and goal

The plan [`2026-12-25-spec-promised-tests`](../2026-12-25-spec-promised-tests/plan.md) left two of
its first sixteen findings to a plan of their own:

- **F11.** `tools/seeky-release/seeky_release.py` has 3,293 lines and some 80 tests, and no release uses
  it. It asks for macOS, for the old signing keys, and for a new measurement of every budget and
  every quality gate at each release, so it would refuse a release of today. Many requirements of
  SPEC-0015 are `Implemented` only there: the spec says that a release checks something, and no
  release does. No `releases/` folder was ever written.
- **F5.** SPEC-0015 says that each release is built twice and compared (R35). It is built once.

The maintainer asked on 2026-12-26 that none of the sixteen findings remains.

Done means: one tool, the one that the release workflow runs; each requirement of SPEC-0015 that is
`Implemented` is true of a real release; and a trial run on GitHub is green in which every installer
was built twice and compared.

## Scope and non-scope

- In scope: the tool, its tests, `release.yml`, SPEC-0015, the helper in `seeky-provision` that only
  the old tool would call, and the findings F82 and F88 of the other plan, which waited for this one.
- Not in scope: the signature code of `seeky-provision` that the client still has (SPEC-0013);
  signing the installers; the requirements of SPEC-0015 that are `Open` and need a person or an
  inspection (R3, R4, R13, R15, R19); the GPL library in the AppImage (since accepted: ADR-0116).

## Approach and rejected alternatives

**Remove the old tool, and move what is worth keeping into the workflow** ([ADR-0110](../../adr/0110-a-release-is-checked-by-its-workflow.md)).

- `record.py` measures the installers (today a script inside the workflow file) and writes
  `release.json` next to `SHA256SUMS.txt`: version, commit, builds with their tools and images, files
  with size and digest, what each one needs, that it is not signed, and which models it downloads.
- A tag is refused when a file that the program will download is not public, with its digest and
  size (R18). Today nothing looks at that, and the first start of every user would fail.
- `payload.py` finds the list of these files in the program, byte by byte (R17).
- What a release needed and nobody ever did, a fresh report for each budget and each quality gate,
  leaves the spec. A change that can move them is measured when it is made (AGENTS.md §4.3 and §8),
  and the smoke gate runs for the commit of each release.

**Build everything twice, at the same time.** The matrix of the bundle job gets a second build of
each system, which uploads only its measurements. `payload.py`, which already unpacks every
installer, writes a list with each file, its digest, whether it may be run, and where a link leads.
For the `.deb` and the `.rpm` the list also has what they tell the system: needs and scripts. A
script stops the release at once, because Seeky has none. The job `assemble` compares the lists:

- everything in the list must be equal; what is not, or is in one build only, stops the release;
- only ADR-0110 can declare a difference, of the installer as a whole or of a file that the packer
  itself makes (the database that `msiexec` leaves in the folder is the installer again). The record
  then says so and names the cause; it never says `reproduced`;
- when the two machines had different versions of the image, the message says so.

Rejected:

| Alternative | Why not |
|---|---|
| Connect the old tool | It needs new measurements of every budget and gate for each release, on the reference machine. Releases come every few days, so nobody would do it, and somebody would switch it off |
| Leave it, and mark its requirements `Open` | 6,000 lines that check nothing stay, and look as if they did |
| Compare only the installers, byte by byte | Four of the five packers write the time, so the comparison would say nothing |
| The second build after the first, in the same job | It doubles the time of a release, and what the first build leaves behind can hide a difference |
| Make the packers write a fixed time | Three of them take no such setting from Tauri. It would mean own copies of the packers |

## What happens to each requirement

| Requirement | What happens | What keeps it, or what is lost |
|---|---|---|
| R1, R6 | kept | the tests now run the workflow |
| R5 | kept | one constant in place of a setting |
| R7, R31 | simpler | `release.json` is published with the installers, not committed under `releases/`; no digests of the notes (they are the text of the release) |
| R8, R9 | kept | a clean tree is not asked for: GitHub checks the commit out |
| R10 | kept | without `config_hash`, which tied the record to the reports of R23 |
| R12, R14 | kept | the only state is `unsigned` |
| R16 | leaves | there is no certificate |
| R17 | kept | the program contains the bytes of the list; no helper program |
| R18 | `Open` to `Implemented` | each file is looked for |
| R21 | `Open` to `Implemented` | the look into the installers refuses the packs |
| R22, R28, R29 | leave | R1, R9, R10, R14, R17, and R35 ask the same of the workflow |
| R23, R24 | leave | AGENTS.md §4.3 and §8, methodology §10, and R34; **no version 0.x waits for a report any more** |
| R25, R26 | kept | the review of PDFium and of the ONNX Runtime becomes R36, `Open` |
| R27, R30 | kept | the record and the notes are searched for secrets and folders where they are written |
| R32 | simpler | a message that says what is wrong, without a list of codes |
| R33 | kept | `release.json` is one more file, with a line in `SHA256SUMS.txt` |
| R35 | `Open` to `Implemented` | wave 2 |

## Waves

### Wave 1 — The workflow writes and checks what the spec promises (F11)

- [x] S1.1 ADR-0110
- [x] S1.2 `record.py measure` replaces the two inline scripts of the bundle job; the budget is
  one constant (R5). Same result as today, plus the tools and the digests of the lock files (R10)
- [x] S1.3 `assemble` writes `release.json`; it is uploaded and verified with the other files (R1,
  R6, R7, R9, R10, R14, R17, R30). The files that the program downloads must be public (R18)
- [x] S1.4 The old tool, its settings, examples, and tests leave, and the helper of `seeky-provision`
  that only it would call. SPEC-0015 v0.10 says what is left. No test of a requirement that stays is
  lost: each one is written against the real tool first. The tests of `tools/seeky-pdfium`, which
  CI does not run today, run there from now on

**Acceptance:** `seeky_release.py` is gone; each `Implemented` requirement of SPEC-0015 names tests
that run the code of the workflow; `spec_tests.py --check` passes with no new line in
`known-missing.txt`.
**Tests:** those of the requirements above in SPEC-0015 §6.1, among them
`release_record_describes_every_file`, `release_record_omits_host_paths_and_identifiers`,
`provenance_fields_are_complete`, `installer_size_gate_reports_exact_bytes`,
`a_release_waits_for_its_models`, `the_program_has_the_list_of_the_record`.

### Wave 2 — Every installer is built twice (F5)

- [x] S2.1 `payload.py` writes the list of what is in each installer, and refuses a script
- [x] S2.2 The matrix builds each system twice, and `assemble` compares them (R35). The second build
  is not published
- [x] S2.3 The program that packs the AppImage has a fixed digest (F88), or the reason why not
- [x] S2.4 A trial on GitHub. Each difference is removed, or declared with its cause in ADR-0110
- [x] S2.6 What the whole suite showed under load: F106, F107, and F108 of the other plan
- [x] S2.5 The trial is green on the last commit

**Acceptance:** a green trial whose `release.json` says for each installer `reproduced` or
`declared_differences` with a cause, and none of Seeky's own files differs.
**Tests:** `rebuild_comparison_classifies_identical_and_differs`, `undeclared_rebuild_difference_fails`,
`reproducibility_is_recorded_per_build`, `release_workflow_builds_twice_for_comparison`,
`the_list_has_links_rights_and_what_the_system_is_told`, `a_script_of_a_package_is_refused`.

## Affected files and modules

`tools/seeky-release/`, `.github/workflows/release.yml`, `docs/specs/SPEC-0015-*.md` and its row in
the index, `docs/adr/0110-*.md` and its row, the status lines of ADR-0042 and ADR-0062, `crates/seeky-provision/{src/lib.rs,src/trust_report.rs,
examples/release_trust.rs,tests/release_trust.rs}`, `tools/seeky-pdfium/{README.md,fetch_pdfium.py,
tests/}` (they name the old settings), `.github/workflows/ci.yml` (one step), `README.md`,
`docs/architecture/distribution-and-provisioning.md` (one line), `CHANGELOG.md`, and the table of findings of the
other plan.

Public contracts: a release gets one more file, `release.json`. The page of the site takes the files
by name and passes over others. No release ever had a record of the old form. The program itself does
not change. (S2.6 corrects the program: `crates/seeky-store/src/{lib,writer,lexical_merge}.rs`,
`crates/seeky-engine/src/{generations.rs,indexing/}`, SPEC-0006 v0.27, and SPEC-0007 v0.31. No
command, format, or setting changes.)

## Risks and rollback

- **A difference that comes and goes** would stop a release for no fault of the change. The trial
  shows the first ones; a run can be started again, and a cause that is known is declared for one
  kind of installer or a file that its packer makes, never for one of Seeky's own files.
- **The second build costs time of the builders**, not of the person who waits: both run at the
  same time. The repository is public, so it costs no money.
- **The rule is weaker on paper**: no release asks for a report of each budget any more. No release
  ever did. ADR-0110 says where they are checked.
- Rollback: revert the commits of a wave. No stored data and no program is touched.

## Open questions

None that stops the work.

## Decisions

### D1 — What the review of the plan changed (2026-12-26)

- By: llm:claude-opus-5-6, after a reviewer who did not write the plan
- Nine changes were asked for, and all are made. The ones that weigh most: the two decisions that
  ADR-0110 amends are named; 1.0 still needs every budget and gate; the comparison also sees links,
  rights, and what a package tells the system; and each file of the models is looked for, not only
  the page that should have them.
- One is made in another way: two versions of the image do not stop a release by themselves. Equal
  files from two versions prove more, not less. The message names the versions when something differs.

**The packers of the AppImage (S2.3, F88)**

- Tauri 2.13.0 downloads two files with a fixed version and one from a release named `continuous`,
  and compares none. That one downloads a fourth, also from `continuous`: the first bytes of the
  AppImage, which every user runs. `packers.py` puts the four files into the cache of Tauri before
  the build, each from an address with a version and with its digest, and looks at the cache after it.
- GitHub shows the digest of three of them. The fourth, `linuxdeploy-plugin-appimage`
  1-alpha-20250213-1, is older than that: its digest was computed on two machines of the trial. It
  proves that the file stays the same from now on, not who made it.

**A full disk and a change of model (S2.6)**

- The whole suite failed once, in a test of the full disk. It was not started again until it passed:
  many runs at the same time showed the cause. The pause of the store is one number that grows with
  each end of a pause, so a late refusal can tell that it is late.
- A reviewer who did not write it (llm:claude-opus-5-6, ADR-0029) accepted the change and the two
  amendments after five corrections. The largest: the lane read the pause after the reason for it,
  which left the gap open.
- S2.6 belongs to the code of the plan `2026-12-25-spec-promised-tests`, which was done. It lands
  here because the other three pull requests of that plan were finished.

## Log

- 2026-12-26 — llm:claude-opus-5-6 — plan written.
- 2026-12-26 — llm:claude-opus-5-6 — approved after two rounds of review: nine changes, then six
  in the text. S1.1 done: ADR-0110 is accepted by the same reviewer. Next: S1.2, S1.3, and S2.1.
- 2026-12-26 — llm:claude-opus-5-6 — S1.2, S1.3, S2.1, and S2.2 done, by two other agents, and
  reviewed here. `record.py` measures each installer, compares the two builds, and writes
  `release.json`; `payload.py` lists what is in each installer. The rules were broken one by
  one, 80 in all, and a test noticed each. The files of the models were looked for in the real
  asset release: all are there and public. No run on GitHub yet.
- 2026-12-26 — llm:claude-opus-5-6 — S2.3 done: the four programs that pack the AppImage are
  exact files. The rules were broken one by one, 14 in all, and a test noticed each. The links
  of the notes to files of the repository lead to the commit of the release now; the page of a
  trial showed that they led nowhere.
- 2026-12-26 — llm:claude-opus-5-6 — S1.4 done: the old release tool is gone, with its tests,
  its configuration, and the helper in `seeky-provision` that only it called. SPEC-0015 v0.10
  says what the workflow does. CI runs the tests of `tools/seeky-pdfium` now; two of them had
  failed since the last PDFium, unnoticed. The first trial (51971156967) built Windows twice and
  stopped on Linux: Tauri fetches a fifth file, a GStreamer plugin, which `packers.py` knows now
- 2026-12-26 — llm:claude-opus-5-6 — S2.6 done: F106, F107, and F108 are corrected. 1,040 runs
  of the tests of the full disk under load failed 22 times before and never after. The whole
  suite passes: 2,942 tests. The first trial that built everything twice (51978302736) found one
  difference, in the tables of the MSI. It is declared in ADR-0110 with its cause; the AppImage
  was the same as a whole
- 2026-12-26 — llm:claude-opus-5-6 — S2.4 done: the second trial (51981704546) is green. The
  AppImage is the same as a whole. The other four differ only as a whole, in the times that
  their packers write, and ADR-0110 names each. CI on Windows failed once in an older test that
  took a lane without its turn for one without work (F108); it waits for the end of the work now
- 2026-12-26 — llm:claude-opus-5-6 — S2.5 is not done: the third trial (51983877191) found two
  differences. The AppImage was the same in the second trial only because both machines came
  from one provider: it has the times of three folders of GTK (F109). They get the time of the
  commit now. The `.deb` lists its files in the order of the disk, so the lines are sorted
  before they are compared. CI of the same commit (51983880434) is green
- 2026-12-26 — llm:claude-opus-5-6 — the correction of F109 is proven: between the machines of
  the two providers only the times of three folders differed, and all 154 folders of the
  AppImage have the time of the commit now. The trial of that commit (51991852469) is green, and
  the AppImage is the same as a whole. Its CI failed in one test on Windows (F110): the engines
  of tests wait 60 s for the writer now, the program still 5 s. The whole suite showed a test
  that did not close its store (F111): 279 failures of 300 runs under load before, none after
- 2026-12-26 — llm:claude-opus-5-6 — S2.5 done, and the plan with it. On 62ca0632 the trial
  (51996270259) and the whole CI (51996284127) are green. The AppImage is the same as a whole;
  the other four differ only as ADR-0110 says
