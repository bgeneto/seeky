# ADR-0121 — The AppImage carries the system's own libraries, also under the GPL

- **Status:** Accepted (maintainer directive, 2026-12-26)
- **Date:** 2026-12-26
- **Related:** amends [ADR-0022](0022-permissive-license-gate.md) for one case;
  [ADR-0062](0062-installer-budget-200-mb.md) decision 3; finding F86 of plan
  `2026-12-25-spec-promised-tests`
- **Note:** until 2026-12-27 this decision had the number 0116. The plan `2026-12-25-search-ranking` used that number
  at the same time, on another branch. Commits before that day name the old number.

## Context

An AppImage brings along the libraries that it needs from the system on which it was built. Ours
has about 110 packages of Ubuntu, with WebKitGTK and GTK. One of them, `libjbig0` (JBIG-KIT), is
under the GPL, version 2 or later: GTK's reader for TIFF pictures needs it. ADR-0022 forbids the GPL
in anything that is shipped, and ADR-0062, which decided how the AppImage is made, does not speak of
licenses.

Three ways were offered: leave the library out, stop offering the AppImage, or accept it.

## Decision

1. The AppImage may carry unchanged libraries of the Linux distribution on which it is built, under
   whatever license the distribution has them in its free part (`main` and `universe`), the GPL
   included.
2. This holds only for libraries that the packer takes along because GTK, WebKitGTK, or the loader
   needs them. Seeky does not call a GPL library itself.
3. Their license texts stay in the AppImage.
4. Everything else keeps the rule of ADR-0022: the code of Seeky, its Rust and npm packages, the
   models, the packs, the Windows installers, the `.deb`, and the `.rpm`.

## Consequences

- F86 is closed, and nothing about it holds back a release.
- An agent that wants a GPL library anywhere else still stops and asks (AGENTS.md §4.5 and §7).
