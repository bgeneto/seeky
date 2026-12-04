# ADR-0063 — The Linux minimum is Ubuntu 24.04 (glibc 2.39)

- **Status:** Accepted (maintainer, 2026-12-04)
- **Date:** 2026-12-04
- **Related:** SPEC-0015-R6, §4.1, §4.2, §6.4; SPEC-0013 §6.2;
  [2026-11-30 distribution report](../benchmarks/results/2026-11-30-distribution/summary.md);
  plan [`2026-12-04-release-scope-and-budget`](../plans/2026-12-04-release-scope-and-budget/plan.md)

## Context

SPEC-0015 §4.1 declares Linux x86_64 support from **Ubuntu 22.04, glibc 2.35**,
marked provisional until a clean-machine check confirms it. The release
workflow builds Linux on `ubuntu-24.04`, matching CI's pinned Linux legs,
because the `ubuntu-latest` label moved past the Tauri/WebKit packages
([`release-bundles.yml`](../../.github/workflows/release-bundles.yml) lines
89–98). A binary built on 24.04 records glibc 2.39 symbols and refuses to start
on 22.04 with a missing-version error.

Two ways reconcile the declaration with the builder: pin the release leg to
`ubuntu-22.04` (the distribution report records that an earlier run built both
Linux formats successfully there), or declare 24.04 as the minimum. On
2026-12-04 the maintainer chose to raise the declared minimum. The same day the
maintainer also removed the clean-machine check from 1.0, so the provisional
declaration is not going to be verified by a VM either way; and Windows ARM64 is
dropped from the 1.0 matrix by the same SPEC-0015 amendment.

## Decision

1. **Linux support starts at Ubuntu 24.04 LTS, glibc 2.39.** SPEC-0015 §4.1,
   the release record's `minimum_os` (`ubuntu-24.04`), and the release tool's
   build catalog state it.
2. The release Linux leg **stays on `ubuntu-24.04`**. No `ubuntu-22.04` pin and
   no `ubuntu:22.04` container build is introduced for 1.0.
3. **Ubuntu 22.04 LTS is not supported in 1.0.** No artifact, note, or user
   document may claim otherwise.
4. This changes a declared support floor, not a benchmark budget; every other
   minimum (Windows 10 1809, Windows 11, macOS 12) stands unchanged.
5. Dropping Windows ARM64 NSIS is a separate maintainer decision, recorded in
   the same plan; this ADR says nothing about it.

## Consequences

- Users on Ubuntu 22.04 (an LTS supported upstream until 2027) cannot run 1.0.
  That is a real loss of support surface and is recorded rather than hidden.
- The release artifact and CI build on the same distro, so "green in CI" and
  "runs from the release" stop diverging at the libc boundary.
- No dependency on a runner GitHub will retire; the 22.04 pin would have become
  a scheduled breakage.
- WebKitGTK 4.1 and GTK 3 are the same major versions on 24.04, so the runtime
  dependency declaration is unchanged.
- Forbidden: claiming 22.04 support, shipping a compatibility shim, or silently
  building on an older image that contradicts the declared minimum.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Pin the release leg to `ubuntu-22.04` | Keeps 22.04 support but depends on a runner GitHub will retire, and separates the release distro from CI. |
| Build in an `ubuntu:22.04` container | Same outcome as pinning with more moving parts (container runtime, WebKit packages, bundler mounts). |
| Static linking (musl) | Not viable with WebKitGTK/GTK, and the resulting artifact would be far larger. |
| Keep claiming 22.04 while building on 24.04 (chosen against) | Ships an artifact that fails on the platform it claims; dishonest and unfixable by documentation. |
| Raise the minimum to 24.04 (chosen) | One declaration that matches the builder, no runner dependency, and an honest support statement. |

## Evidence

- [2026-11-30 distribution summary](../benchmarks/results/2026-11-30-distribution/summary.md)
  §3 "Threats to validity": the 24.04 build raises the glibc floor above the
  provisional minimum, and the earlier 22.04 run built both formats.
- `.github/workflows/release-bundles.yml`: the Linux matrix entry and its
  comment; CI's Linux legs are pinned to 24.04 for the same WebKit reason.
- `tools/seeky-release/seeky_release.py`: the build catalog's `linux-x86_64`
  entry carries `minimum_os`.
