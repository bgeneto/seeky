# ADR-0062 — D1 installer budget becomes 200 MB

- **Status:** Accepted (maintainer, 2026-12-04); decision 5 amended by [ADR-0110](0110-a-release-is-checked-by-its-workflow.md)
- **Date:** 2026-12-04
- **Related:** [ADR-0040](0040-locked-budgets-v1.md) (supersedes its D1 value
  only), [ADR-0037](0037-d2-default-download-350-mb.md) (D2 unchanged),
  [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md),
  [ADR-0022](0022-permissive-license-gate.md); SPEC-0015-R5, §4.1, §6.2;
  SPEC-0013-R6, §6.2; [methodology §5.3](../benchmarks/methodology.md);
  [2026-11-30 distribution report](../benchmarks/results/2026-11-30-distribution/summary.md)

## Context

D1 ("installer size") was locked at 25 MB by
[ADR-0040](0040-locked-budgets-v1.md) decision 1, under decision 5's rule that a
locked value changes only through a superseding ADR. The 2026-11-30 distribution
run measured every artifact of SPEC-0015 §4.1: Windows MSI 11,599,872 B and NSIS
8,408,055 B, macOS arm64 DMG 10,094,006 B and x86_64 10,818,142 B, and the Linux
`.deb` 12,021,262 B all pass. The Linux AppImage measures **89,856,504 B** and
misses.

The miss is structural, not a payload defect: `linuxdeploy` bundles the
WebKitGTK/GTK closure into the AppImage, so the same binary and resources that
produce a 12.0 MB `.deb` produce an 89.9 MB AppImage. The three remedies
considered so far each needed another ADR (exclude system libraries and declare
runtime dependencies; drop the format; a per-format budget), and the choice has
sat in the maintainer queue as a release blocker.

The maintainer decided on 2026-12-04 to keep the AppImage and raise D1 to
200 MB. The budget exists to keep the installer a small download and to catch
accidental payload growth; at 200 MB it still does the second job for every
format, but no longer constrains the AppImage's bundled browser closure.

## Decision

1. **D1 is 200,000,000 bytes per artifact** (decimal MB, the convention
   SPEC-0015 Q6 fixed). This supersedes ADR-0040 decision 1 **for D1 only**;
   every other budget in that ADR stands unchanged.
2. Every artifact of SPEC-0015 §4.1 is still measured as its exact file size on
   disk against D1, and a miss is still reported as a miss (SPEC-0015-R5, R23).
3. The **AppImage stays** in the 1.0 matrix with its bundled WebKitGTK/GTK
   closure. No library exclusion, declared-runtime-dependency list, or per-format
   budget is introduced.
4. **D2 (350 MB, ADR-0037), O3, and V3 are untouched.** D2 still bounds what a
   user downloads on first run, which is the number that matters to them.
5. The release tool's gate reads `release.installer_budget_bytes`, whose default
   becomes `200000000`; no gate may hardcode the number.

## Consequences

- The AppImage passes D1 with about 110 MB of headroom, removing the Linux
  release blocker without dropping a user-expected format.
- Windows and macOS artifacts keep their current sizes (8–14 MB), so the change
  is invisible to them.
- D1 no longer detects a ~100 MB accidental payload addition on Linux. The
  per-artifact byte counts, the report, and the checklist remain, and D2 still
  bounds the first-run download; the trade is accepted deliberately.
- The "installer ≤ 25 MB" promise in `docs/user/getting-started.md` (en and pt)
  becomes 200 MB, and no document may repeat the old figure or a "slim
  installer" claim that the AppImage no longer supports.
- Forbidden: shipping an artifact larger than 200,000,000 bytes, or adding a
  format-specific exemption, without a further ADR.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep D1 at 25 MB and accept the AppImage miss | Blocks the Linux release and the 1.0 GA gate for a bundler packaging choice. |
| Exclude system libraries and declare runtime dependencies | Fragile across distro variants of WebKitGTK/GTK, needs an ADR of its own, and moves the failure from download size to "app does not start". |
| Drop the AppImage and ship only `.deb` | Loses the format most Linux desktop users expect and the only portable one for non-Debian systems. |
| Keep 25 MB and add a per-format budget just for AppImage | Two budgets and an exception list to maintain, with the same outcome as one 200 MB ceiling. |
| Raise D1 to 200 MB (chosen) | One number, no exceptions, keeps every format, and keeps the accidental-growth check for the small formats. |

## Evidence

- [2026-11-30 distribution summary](../benchmarks/results/2026-11-30-distribution/summary.md)
  §3–§4: per-artifact bytes and the structural explanation of the AppImage miss.
- [Archived implementation plan, WP-9.4](../archive/plans/seeky-implementation-plan.md):
  the same measurements recorded when the decision was deferred to the queue.
- SPEC-0015 §6.2 and `tools/seeky-release/release.config.json`: the gate and the
  key this ADR changes.
