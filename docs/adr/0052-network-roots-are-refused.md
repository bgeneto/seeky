# ADR-0052 — Network (UNC and device) roots are refused

- **Status:** Accepted (maintainer decision, 2026-11-30)
- **Date:** 2026-11-30
- **Related:** [vision](../product/vision.md) P3; decision log D-0147;
  [H1 security review](../validation/h1-security-review.md) finding F-1;
  [conformance audit](../validation/poc-conformance-audit.md) A15;
  [SPEC-0002](../specs/SPEC-0002-engine-api.md) §4.3;
  [ADR-0006](0006-narrow-webview-capabilities.md);
  [ADR-0015](0015-engine-first-architecture.md)

## Context

The H1 security review (WP-8.4) found that `Engine::add_root` and
`Engine::index_path` canonicalize whatever path the caller gives and register
it. A UNC path such as `\\server\share\docs` is accepted, the first scan then
reads every supported file over SMB, and on Windows the canonicalization
itself already contacts the server. Seeky sends nothing, but document content
still crosses the network, which P3 (local-first: no document content leaves
the machine) does not allow without the user's informed consent.

The maintainer decided in D-0147 to refuse such roots outright rather than
offer an opt-in now.

## Decision

1. A root is **refused** when its first path component is a
   `std::path::Component::Prefix` of any of these kinds:
   - `UNC` (`\\server\share`);
   - `VerbatimUNC` (`\\?\UNC\server\share`);
   - `DeviceNS` (`\\.\name`, for example `\\.\pipe\…` or `\\.\PhysicalDrive0`);
   - `Verbatim` (`\\?\name` that is not a drive letter, for example
     `\\?\Volume{…}\` or `\\?\GLOBALROOT\…`).

   Only the `Disk` (`C:`) and `VerbatimDisk` (`\\?\C:`) prefixes, and paths
   without a prefix (every non-Windows path), are accepted.
2. `Engine::add_root` and `Engine::index_path` check the prefix of the path
   the caller gave **before** canonicalizing it, so a refused path never
   reaches the file system or the network. They check the canonical path
   again after canonicalizing, so a local path that resolves to a share (a
   symbolic link, or a relative path under a UNC working directory) is
   refused before anything is registered or scanned.
3. The refusal is the typed error `EngineError::NetworkRoot`
   (SPEC-0002 §4.3). Its message carries no path. The desktop shell shows a
   localized message in English and Portuguese, never the raw error text.
4. Supporting network folders later needs its own ADR that supersedes this
   one, an explicit per-folder opt-in, and a UI warning that file content will
   be read over the network.

## Consequences

- No document content is read over SMB through a registered root, and adding
  such a root performs no network I/O at all.
- Users who keep documents on a file server cannot index them in 1.0. The
  error message tells them why.
- **Known limit: mapped drive letters.** A network share mapped to a drive
  letter (`Z:`) has a `Disk` prefix and is not detected by this rule. Telling
  a mapped drive from a local disk needs a Windows API call
  (`GetDriveTypeW`), which is out of scope here. A later ADR may close it.
- The shell's `openable_path` strips only the `\\?\C:` verbatim-disk prefix
  and no longer rewrites `\\?\UNC\…` into a `\\server\share` path, so the
  shell does not treat network paths as an expected shape.
- Roots registered before this change are not removed by it. No release
  shipped with network roots, so no migration is needed.
- Forbidden: registering, scanning, or canonicalizing a path with a refused
  prefix in any engine entry point; showing the raw error text in the UI.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Explicit opt-in with a warning now | Maintainer chose to refuse outright for 1.0 (D-0147); an opt-in needs UI and consent design |
| Check only after canonicalizing | Canonicalizing a UNC path already contacts the server |
| Refuse mapped drives too | Needs a platform API call and a separate decision; recorded as a known limit |
| Decide later | Leaves a P3 gap open in the release |

## Evidence

[H1 security review](../validation/h1-security-review.md) finding F-1; tests
`unc_root_is_refused`, `device_root_is_refused`, `local_root_still_accepted`,
and `index_path_refuses_a_network_root` in
`crates/seeky-engine/tests/path_handling.rs`.
