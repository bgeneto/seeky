# ADR-0079 — Default indexing exclusions, hidden files, and `.vhd` removal

- **Status:** Accepted (maintainer directive, 2026-12-07)
- **Date:** 2026-12-07
- **Related:** [ADR-0024](0024-source-code-indexing-opt-in.md), [ADR-0052](0052-network-roots-are-refused.md), [ADR-0058](0058-large-document-work-budgets.md), [ADR-0075](0075-code-semantic-distillation.md); [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) (R40, R52, R61), [SPEC-0008](../specs/SPEC-0008-document-extraction.md) (Appendix A v0.18); plan [`2026-12-07-indexing-exclusions-and-hidden-files`](../plans/2026-12-07-indexing-exclusions-and-hidden-files/plan.md)

## Context

Seeky's initial `is_ignored` helper (`crates/seeky-engine/src/indexer.rs`) only excluded 15 hardcoded names plus `.cache*`, and `reconcile.rs` only applied `is_ignored` to directories, not files. That left five gaps:

1. **Dot-prefixed files and folders** such as `.github/`, `.pytest_cache/`, `.codex/`, `.clinerules/`, `.claude/`, `.agents/`, `.cursor/`, `.eslintrc.json`, `.mcp.json`, and macOS AppleDouble forks (`._*`) were walked and indexed whenever they contained supported extensions.
2. **OS-hidden and system files/folders** (`FILE_ATTRIBUTE_HIDDEN` / `FILE_ATTRIBUTE_SYSTEM` on Windows, `UF_HIDDEN` on macOS) were never checked.
3. **Secret, `.env`, encrypted, vault, and key files** (`.env.example`, `.env.age`, `dev.env`, `prod.env`, `*.age`, `*.gpg`, `*.kdbx`, `*.pem`, `*.key`) had no explicit exclusion — relying only on extension absence — and compound filenames ending in supported extensions (`dev.env.json`, `prod.env.yaml`, `secrets.sops.yaml`, `db.vault.yml`, `backup.age.txt`, `payload.enc.json`) were indexed into the local store and search snippets, conflicting with local privacy hygiene (`vision.md` P3).
4. **`.vhd` collided with Windows Virtual Hard Disk images.** `vhd` was included in Appendix A (`FileClass::Code`, for VHDL alongside `vhdl`), causing multi-GB disk images to be enqueued as code jobs and recorded as `TooLarge` skips (`> 32 MiB`) or binary extraction failures (`<= 32 MiB`) when `index.code_indexing` is on.
5. **Noisy machine-generated files and build/output folders** — Office lock files (`~$Report.docx`), editor temp/backup files, huge lockfiles (`package-lock.json`, `pnpm-lock.yaml`, `npm-shrinkwrap.json`, `packages.lock.json`), minified bundles (`*.min.js`, `*.min.css`), and build/dependency/OS directories (`dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`, `bower_components`, `Pods`, `DerivedData`, `cmake-build-*`, `bazel-*`, `zig-out`, `site-packages`, `*.egg-info`, `htmlcov`, `storybook-static`, `lost+found`, `@eaDir`, `#recycle`, `MSOCache`, `PerfLogs`, `Recovery`) — wasted CPU/RAM (`vision.md` P1, P4) and polluted search results.

## Decision

1. **Single authoritative, defense-in-depth default exclusion policy (`SPEC-0007-R61`).** All name checks are ASCII case-insensitive and apply strictly to path segments **below** a registered root (never to the root itself or ancestors above it):
   - **Dot-prefixed entries:** any file or directory whose name starts with `.`.
   - **OS hidden and system attributes:** on Windows, `FILE_ATTRIBUTE_HIDDEN` (`0x2`) or `FILE_ATTRIBUTE_SYSTEM` (`0x4`); on macOS, `UF_HIDDEN` (`0x8000`); on Linux/other Unix, covered by the dot-prefix rule. Implemented with Rust `std` metadata extensions and zero new dependencies.
   - **`.env`, secret, encrypted, vault, and key files:**
     - `.env`, `.env.*`, `*.env`, `*.env.*`
     - Compound encrypted/secret patterns: `*.sops.*`, `*.vault.*`, `*.enc.*`, `*.encrypted.*`, `*.age.*`, `*.gpg.*`, `*.pgp.*`
     - Single-extension encrypted/vault/key/cert files: `.age`, `.gpg`, `.pgp`, `.asc`, `.enc`, `.encrypted`, `.crypt`, `.crypted`, `.aes`, `.sealed`, `.sops`, `.vault`, `.kdbx`, `.kdb`, `.1pif`, `.opvault`, `.hc`, `.tc`, `.pem`, `.key`, `.p12`, `.pfx`, `.jks`, `.keystore`, `.ppk`, `.der`
     - Exact private-key / credential filenames: `id_rsa`, `id_ed25519`, `id_ecdsa`, `id_dsa`, `credentials.json`, `secrets.yaml`, `secrets.yml`, `secrets.json`, `secrets.toml`, and `service-account*.json`.
   - **Disk images:** `.vhd`, `.vhdx`, `.vmdk`, `.vdi`, `.qcow2`, `.iso`, `.img`, `.dmg`.
   - **Office/editor temp, lock, backup, and OS metadata files:** `~$*`, `*.swp`, `*.swo`, `*.tmp`, `*.bak`, `*.orig`, `*.part`, `*.crdownload`, `*.download`, `*~`, `#*#` (length > 1), `thumbs.db`, `ehthumbs.db`, `desktop.ini`.
   - **Lockfiles and minified/bundled assets:** `package-lock.json`, `pnpm-lock.yaml`, `npm-shrinkwrap.json`, `packages.lock.json`, `composer.lock`, `yarn.lock`, `cargo.lock`, `poetry.lock`, `uv.lock`, `gemfile.lock`, `pipfile.lock`, `flake.lock`, `bun.lock`, plus `*.min.js`, `*.min.css`, `*.min.html`, `*.bundle.js`, `*.chunk.js`.
   - **Non-dot dependency, build, output, cache, and OS/NAS folders:** `node_modules`, `target`, `__pycache__`, `venv`, `$recycle.bin`, `system volume information`, `bower_components`, `jspm_packages`, `site-packages`, `*.egg-info`, `htmlcov`, `pods`, `deriveddata`, `cmake-build-*`, `bazel-*`, `zig-out`, `storybook-static`, `lost+found`, `@eadir`, `#recycle`, `msocache`, `perflogs`, `recovery`, and the trade-off build/output/vendor folders `dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`.
2. **Remove `vhd` from SPEC-0008 Appendix A (`SUPPORTED_EXTENSIONS`).** `vhd` is removed from `FileClass::Code` (`crates/seeky-core/src/extraction.rs`) and `CodeFamily::DashSqlPascal` (`crates/seeky-extract/src/formats/code.rs`). `vhdl` remains supported for VHDL source files.
3. **Uniform enforcement across all five layers:**
   - `scan_root` (`crates/seeky-engine/src/indexer.rs`): prunes ignored and OS-hidden directories and skips ignored/hidden files for `depth > 0`.
   - `reconcile` (`crates/seeky-engine/src/indexing/reconcile.rs`): enforces the exact same name and OS-hidden checks on **both** directories and files, so previously indexed files under newly excluded paths are pruned cleanly on the next open.
   - Watcher ingress and `rename_event` (`crates/seeky-engine/src/engine.rs`): checks both name rules (`is_ignored_under`) and OS hidden/system attributes (`is_hidden_under`) on every root-relative component without following symlinks; renames into excluded/hidden paths remove the indexed row (`SPEC-0007-R52`).
   - Ingress classifier (`crates/seeky-engine/src/indexing/ingress.rs`): `class_of_rel_path` rejects any `rel_path` containing an ignored segment (defense-in-depth, also preventing dot-only filenames such as `.json` from being classified as extensions).
   - File preparation (`prepare_file` in `crates/seeky-engine/src/indexer.rs`): rejects `is_ignored(path)` with `PrepareError::Unsupported` as a final guard.

## Consequences

- Dotfiles, dotfolders, OS-hidden/system files, `.env` variants, encrypted/vault/key files, disk images, Office lock files, lockfiles, minified bundles, and build/output folders are never indexed, reducing CPU/RAM waste and preventing secret leakage into search results.
- Existing databases automatically prune any previously indexed files under newly excluded paths on the next startup reconcile, with no schema migration.
- A user who names a personal folder `dist`, `build`, `out`, `coverage`, `vendor`, `bin`, or `obj` will not have its contents indexed under the default policy; future per-root allow/ignore configuration can address overrides if needed.
- **Forbidden:** weakening or bypassing `is_ignored` / `is_hidden_*` in any ingestion path; rejecting a registered root itself because an ancestor above `root` is hidden or dot-prefixed; re-adding `vhd` to `SUPPORTED_EXTENSIONS` without resolving the Virtual Hard Disk collision.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Rely solely on `SUPPORTED_EXTENSIONS` to exclude `.env`, `.age`, `.gitignore` | Fails on compound filenames (`dev.env.json`, `secrets.sops.yaml`, `backup.age.txt`) and dotfiles with supported extensions (`.github/*.yml`, `.eslintrc.json`), and is brittle if Appendix A grows. |
| Keep `.vhd` in Appendix A and rely on the 32 MiB cap | Still creates job rows and `TooLarge` skips for every Windows VHD, and opens small dynamic VHDs before rejecting them as binary; `vhdl` already covers VHDL unambiguously. |
| Omit trade-off folder names (`dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`) | Maintainer explicitly selected defense-in-depth including these folders to eliminate build/output noise. |
| Add a third-party `ignore`/`globset` crate | Unnecessary dependency and binary-size cost for deterministic ASCII name/attribute predicates. |

## Evidence

- Verified by the unit, property, and integration test suites named in `SPEC-0007-R61` and `SPEC-0008` Appendix A v0.18 (landed in Waves 2–3 of plan `2026-12-07-indexing-exclusions-and-hidden-files`).
