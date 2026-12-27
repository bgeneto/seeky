# ADR-0120 — A release is checked by its workflow, and built twice

- **Status:** Accepted (delegated: a separate reviewer, llm:claude-opus-5-6, 2026-12-26, ADR-0029)
- **Date:** 2026-12-26
- **Related:** [SPEC-0015](../specs/SPEC-0015-release-packaging-and-signing.md) v0.10,
  [ADR-0072](0072-linux-packages-and-tag-releases.md), [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md),
  [ADR-0022](0022-permissive-license-gate.md), plan `2026-12-26-one-release-tool`
- **Note:** until 2026-12-27 this decision had the number 0110. The plan `2026-12-25-search-ranking` used that number
  at the same time, on another branch. Commits before that day name the old number.

## Context

SPEC-0015 was written before the first release. It describes a tool that a person runs over a
folder of evidence: a record, and a checklist with one report for every budget and every quality
gate, measured again for the commit of the release. That tool was written and tested, and no release
ever used it. Since ADR-0072 a tag builds, checks, and publishes a release without a person, and a
new version comes every few days.

So the spec promised more than a release does, and the tool that seemed to do it could not have
accepted any release since 0.7.0: it asks for macOS and for signing keys that ADR-0042 removed.

SPEC-0015 also asks that two builds of a commit are compared. Nobody did that either.

## Decision

1. **The release workflow is the only thing that checks a release**, with the scripts in
   `tools/seeky-release` that it runs. A requirement of SPEC-0015 is `Implemented` only when the
   workflow does what it says.
2. **Every release has a `release.json`**, written by the workflow and published with the
   installers. It says from which commit, with which tools, and on which image each installer was
   built, its size and digest, what it needs, that it is not signed, which PDFium it has, and which
   list of models it downloads. The program must contain exactly the bytes of that list.
3. **A release of a version 0.x does not measure the budgets and quality gates again.** They are
   measured when a change can move them, before it is merged (AGENTS.md §4.3 and §8), and all of
   them for each milestone (methodology §10). Such a release is not a milestone; **1.0 is one**, so
   its plan runs and reports every budget and gate, as methodology §10 asks. For the commit of each
   release, CI and the smoke gate must be green, and the size of each installer (D1) is checked on
   the file that is published. A sentence of the release notes that claims speed or quality still
   needs a committed report.
4. **A release is refused while a file that it downloads is not public**, with its digest and size.
5. **Every installer is built twice**, on two machines with the same image label, at the same time,
   and compared before anything is published.
   - Every file of Seeky inside must be equal, without exception, and so must every link, every
     right to run a file, and what the `.deb` and the `.rpm` tell the system to do and to install.
   - The installer as a whole, and a file inside that the packer itself makes, may differ only when
     the table below names it with its cause and evidence. The record then says
     `declared_differences` with this cause, never `reproduced`.
   - Any other difference stops the release. When the two machines had different versions of the
     image, the message says so, because all jobs must then start again.
   - A new line in the table needs its evidence in this ADR.

| What | Declared cause | Evidence |
|---|---|---|
| `.msi`, as a whole | the packer writes the times of the files, and a new number for each installer | trial [51978302736](https://github.com/bgeneto/seeky/actions/runs/51978302736): the five files inside are equal but for the next line |
| the `.msi` that `msiexec /a` leaves beside the files | the same: it is the installer without its files | the same trial |
| `-setup.exe`, as a whole | the packer writes the times of the files. They stand before the program in one compressed stream, so the size changes as well | the same trial: all ten files inside are equal |
| `.deb` and `.rpm`, as a whole | the packer writes the times of the files, and the `.rpm` also its own | trial [51981704546](https://github.com/bgeneto/seeky/actions/runs/51981704546): every file inside is equal, and so is what they tell the system. |

This amends two decisions. ADR-0062 decision 5: the number of D1 stands in one constant of the
release scripts, no longer in the settings of the old tool, and the test
`installer_size_gate_reports_exact_bytes` compares it with the one of `seeky-provision`. ADR-0042, Consequences: the helper program that reports the embedded list of
models leaves; the look into the installers finds the list itself in the program.

## Consequences

- Positive: what the spec says and what a release does are the same. A builder that adds something
  shows as a difference between the two builds. Everybody can see from which commit and tools a file
  came. About 6,000 lines leave.
- Negative: nobody is stopped from releasing a version 0.x whose last full measurement is old. The
  smoke gate finds a large loss of quality, not a small one, and it does not measure speed or memory.
- Negative: known defects of PDFium and of the ONNX Runtime are looked for by nobody. `cargo deny`
  does not see them. The old tool asked for a review that was never written. SPEC-0015-R36 keeps
  this open.
- Limit: the steps that a Windows installer runs are not files. When the installer as a whole has a
  declared difference, a change of those steps between the two builds is not seen. A test fixes the
  settings that they are made from.
- Limit: two builds on machines of the same provider do not protect against a fault of that
  provider.
- Forbidden: to declare a difference of one of Seeky's own files.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Connect the old tool to the workflow | Every release would need new measurements of all budgets and gates on the reference machine. With a release every few days nobody does that |
| Keep both, and mark the requirements `Open` | Code that checks nothing stays and looks as if it did |
| Compare the bytes of the installers only | Most packers write the time, so every comparison would end in a declared difference and prove nothing about the program |
| Build once, as today | A builder that adds something would not be noticed |

## Evidence

- Findings F5, F11, F82, and F88 of the plan
  [`2026-12-25-spec-promised-tests`](../plans/2026-12-25-spec-promised-tests/plan.md)
- The trial runs of plan `2026-12-26-one-release-tool`, step S2.4
