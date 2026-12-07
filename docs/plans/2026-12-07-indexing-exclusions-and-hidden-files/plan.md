# Default Indexing Exclusions, Hidden Files, and Defense-in-Depth Ingress

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-07
- **Updated:** 2026-12-07
- **Branch:** `plan/2026-12-07-indexing-exclusions-and-hidden-files`
- **Records:** ADR-0079, SPEC-0007 (R61, R40/R52 alignment), SPEC-0008 (Appendix A v0.18: remove `vhd`)

## Current state

- **Next:** none — all waves (`S1.1`–`S3.3`) are complete and verified on `plan/2026-12-07-indexing-exclusions-and-hidden-files`. Ready for PR merge (add the proposed `CHANGELOG.md` entry under `Unreleased` on merge per AGENTS.md §4.6).
- **Work in progress:** none.
- **Verify before continuing:** `cargo test --workspace && python tools/spec-tests/spec_tests.py --check && python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - Zero new dependencies: Windows hidden/system checks use `std::os::windows::fs::MetadataExt::file_attributes()` (`0x2 | 0x4`); macOS uses `std::os::darwin::fs::MetadataExt::st_flags()` (`UF_HIDDEN = 0x8000`); Linux/Unix uses dot-prefix (`name.starts_with('.')`).
  - Root paths themselves (`depth == 0`, or ancestors above `root`) MUST NOT be rejected by hidden/dot/name checks — only segments **below** the registered root are evaluated (for example, `TempDir` under `AppData\Local\Temp\.tmp...` must keep working).
  - `reconcile.rs` currently only calls `is_ignored(&path)` on directories (`file_type.is_dir()`), not files (`file_type.is_file()`). Both must be checked so file-level exclusions and OS hidden attributes are enforced identically across scan, reconcile, and watcher.
  - Because `reconcile` treats stored files absent from the filesystem walk as removed, tightening `is_ignored` automatically prunes previously indexed files under newly excluded paths (e.g. `.github/`, `.pytest_cache/`, `dev.env.json`, `package-lock.json`, `dist/`) on the next open.

## Context and goal

Seeky's current exclusion logic (`is_ignored` in `crates/seeky-engine/src/indexer.rs:378-402`) only checks a narrow hardcoded list of 15 names (`.git`, `.hg`, `.svn`, `.idea`, `.vscode`, `node_modules`, `target`, `__pycache__`, `.venv`, `venv`, `.tox`, `.next`, `.nuxt`, `$recycle.bin`, `system volume information`) plus `.cache*`. Everything else is filtered only by `SUPPORTED_EXTENSIONS` (`crates/seeky-core/src/extraction.rs:237-1131`).

This leaves five concrete gaps:

1. **Dot-prefixed files and folders are not generally excluded.** Directories like `.github/`, `.pytest_cache/`, `.codex/`, `.clinerules/`, `.claude/`, `.agents/`, `.cursor/`, `.mypy_cache/`, `.ruff_cache/`, `.terraform/`, `.gradle/`, and dotfiles with supported extensions (`.env.json`, `.env.yaml`, `.eslintrc.json`, `.prettierrc.yaml`, `.mcp.json`, macOS `._report.pdf` AppleDouble forks) are currently indexed.
2. **OS-hidden and system files/folders are not excluded.** Neither `scan_root`, `reconcile`, nor the watcher checks Windows `FILE_ATTRIBUTE_HIDDEN` / `FILE_ATTRIBUTE_SYSTEM` or macOS `UF_HIDDEN`.
3. **Secret, `.env`, encrypted, vault, and key files have no explicit exclusion.** Files like `.env.example`, `.env.age`, `dev.env`, `prod.env`, `.gitignore`, `.dockerignore`, `*.age`, `*.gpg`, `*.kdbx`, `*.pem`, `*.key` are only excluded accidentally because their extensions are not in Appendix A — and compound-extension files whose final extension *is* in Appendix A (`dev.env.json`, `prod.env.yaml`, `secrets.sops.yaml`, `db.vault.yml`, `notes.enc.txt`, `backup.age.txt`) **are indexed today**, risking secret leakage into the unencrypted SQLite/FTS/vector store and search snippets.
4. **`.vhd` collides with Windows Virtual Hard Disk images.** `vhd` is currently in `SUPPORTED_EXTENSIONS` (`crates/seeky-core/src/extraction.rs:1062`) as `CodeText` (for VHDL, alongside the unambiguous `vhdl`). When `index.code_indexing` is enabled, multi-GB `.vhd` disk images are discovered, enqueued, and recorded as `TooLarge` skips (`> 32 MiB`) or opened and rejected as binary (`<= 32 MiB`).
5. **Noisy machine-generated files and build/output folders waste CPU/RAM and pollute search.** Open Office lock files (`~$Report.docx`, `~$Budget.xlsx`) pass extension checks and fail extraction on every open document; huge lockfiles (`package-lock.json`, `pnpm-lock.yaml`, `npm-shrinkwrap.json`, `packages.lock.json`) and minified bundles (`*.min.js`, `*.min.css`) are indexed as documents/code; common build/output directories (`dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`, `bower_components`, `Pods`, `DerivedData`, `cmake-build-*`, `bazel-*`, `zig-out`, `site-packages`, `*.egg-info`, `htmlcov`, `storybook-static`) and OS/NAS system folders (`lost+found`, `@eaDir`, `#recycle`, `MSOCache`, `PerfLogs`, `Recovery`) are walked and indexed.
6. **File-level exclusions are not enforced uniformly.** `reconcile.rs:947-960` only calls `is_ignored` on directories, not files, while `scan_root` (`indexer.rs:94`) and watcher ingress (`engine.rs:6844`) check both.

**Goal:** establish a single, deterministic, defense-in-depth default exclusion policy — covering dot-prefixed entries, OS hidden/system attributes, `.env` / secret / encrypted / vault / key files, disk images (including removing `.vhd` from Appendix A), Office/editor temp files, lockfiles, minified bundles, and dependency/build/output/OS folders — enforced uniformly across initial scan, startup reconcile, watcher ingress/renames, ingress classification, and file preparation, with zero new runtime dependencies and automatic reconcile cleanup of previously indexed paths.

## Scope and non-scope

- **In scope:**
  - ADR-0079 documenting the default exclusion policy, defense-in-depth layers, and the `.vhd` Appendix A removal.
  - SPEC-0007 amendment (new requirement `SPEC-0007-R61` for default path/file/hidden exclusions, plus alignment notes on `R40` and `R52`).
  - SPEC-0008 Appendix A amendment (v0.17: remove `vhd` from `Code`, keep `vhdl`).
  - Single authoritative exclusion module/helpers in `crates/seeky-engine/src/indexer.rs` (name-based rules + OS hidden/system metadata checks) shared by `scan_root`, `reconcile.rs`, `engine.rs` (watcher + rename), `ingress.rs`, and `prepare_file`.
  - Removing `vhd` from `SUPPORTED_EXTENSIONS` (`crates/seeky-core/src/extraction.rs`) and `CodeFamily::DashSqlPascal` (`crates/seeky-extract/src/formats/code.rs`).
  - Comprehensive unit, property, and integration tests covering every rule category, OS hidden attributes, watcher creates/renames, and reconcile pruning of previously indexed files.
  - `CHANGELOG.md` entry under `Unreleased`.
- **Not in scope:**
  - User-configurable per-root ignore lists or `.gitignore` file parsing (deferred to a future plan if needed; see `docs/architecture/indexing.md`).
  - Changing per-format `ExtractLimits::max_input_bytes` caps (512 MiB PDF, 256 MiB EML/MBOX, 128 MiB Office/EPUB, 32 MiB other — ADR-0058).
  - UI settings toggles for exclusions (keeps UI minimal per ADR-0012).
  - Changing how hidden sheets/slides *inside* an Office document are extracted (SPEC-0008 Q11 stays unchanged).

## Approach and rejected alternatives

### Exclusion rule taxonomy (all name checks ASCII case-insensitive, applied to root-relative segments only)

1. **Dot-prefixed files and directories:** any segment where `name.starts_with('.')` (covers `.git`, `.hg`, `.svn`, `.github`, `.vscode`, `.idea`, `.codex`, `.claude`, `.agents`, `.cursor`, `.clinerules`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.venv`, `.tox`, `.next`, `.nuxt`, `.svelte-kit`, `.turbo`, `.parcel-cache`, `.terraform`, `.gradle`, `.mvn`, `.cache*`, `.DS_Store`, `._*`, `.gitignore`, `.dockerignore`, `.eslintrc.json`, `.mcp.json`, `.env`, `.env.*`).
2. **OS hidden and system attributes:**
   - Windows (`#[cfg(windows)]`): `FILE_ATTRIBUTE_HIDDEN` (`0x2`) or `FILE_ATTRIBUTE_SYSTEM` (`0x4`).
   - macOS (`#[cfg(target_os = "macos")]`): `UF_HIDDEN` (`0x8000`) via `st_flags()`.
   - Other Unix: covered by dot-prefix rule (1).
   - Checked on directory entries during `scan_root` and `reconcile` (pruning hidden directories without descending, skipping hidden files), and on every root-relative path component via `local_metadata` during watcher ingress/rename (`is_ignored_under_fs`).
3. **`.env`, secret, encrypted, vault, and key files (defense-in-depth):**
   - `.env` patterns: `name == ".env"`, `name.starts_with(".env.")`, `name.ends_with(".env")`, `name.contains(".env.")` (covers `.env.example`, `.env.age`, `dev.env`, `prod.env`, `staging.env.local`, `prod.env.json`, `dev.env.yaml`, `app.env.txt`).
   - Compound encrypted/secret patterns (match before final extension): `name.contains(".sops.")`, `name.contains(".vault.")`, `name.contains(".enc.")`, `name.contains(".encrypted.")`, `name.contains(".age.")`, `name.contains(".gpg.")`, `name.contains(".pgp.")`.
   - Single-extension encrypted/vault/key/cert files: `.age`, `.gpg`, `.pgp`, `.asc`, `.enc`, `.encrypted`, `.crypt`, `.crypted`, `.aes`, `.sealed`, `.sops`, `.vault`, `.kdbx`, `.kdb`, `.1pif`, `.opvault`, `.hc`, `.tc`, `.pem`, `.key`, `.p12`, `.pfx`, `.jks`, `.keystore`, `.ppk`, `.der`.
   - Exact private key / credential filenames: `id_rsa`, `id_ed25519`, `id_ecdsa`, `id_dsa`, `credentials.json`, `secrets.yaml`, `secrets.yml`, `secrets.json`, `secrets.toml`, or `name.starts_with("service-account") && name.ends_with(".json")`.
4. **Disk images & `.vhd` removal:**
   - Remove `"vhd"` from `SUPPORTED_EXTENSIONS` (`seeky-core`) and `CodeFamily::DashSqlPascal` (`seeky-extract`), keeping `"vhdl"`.
   - Defense-in-depth in `is_ignored`: extensions `.vhd`, `.vhdx`, `.vmdk`, `.vdi`, `.qcow2`, `.iso`, `.img`, `.dmg`.
5. **Office/editor temp, lock, backup, and OS metadata files:**
   - Prefixes: `~$` (Office lock files such as `~$Report.docx`, `~$Budget.xlsx`).
   - Suffixes: `.swp`, `.swo`, `.tmp`, `.bak`, `.orig`, `.part`, `.crdownload`, `.download`, `~`.
   - Emacs autosave: `name.starts_with('#') && name.ends_with('#') && name.len() > 1`.
   - Exact OS metadata names: `thumbs.db`, `ehthumbs.db`, `desktop.ini`.
6. **Lockfiles & minified/bundled assets:**
   - Exact lockfile names: `package-lock.json`, `pnpm-lock.yaml`, `npm-shrinkwrap.json`, `packages.lock.json`, `composer.lock`, `yarn.lock`, `cargo.lock`, `poetry.lock`, `uv.lock`, `gemfile.lock`, `pipfile.lock`, `flake.lock`, `bun.lock`.
   - Compound minified/bundled suffixes: `.min.js`, `.min.css`, `.min.html`, `.bundle.js`, `.chunk.js`.
7. **Non-dot dependency, build, cache, output, and OS/NAS directories (applied to directory segments and `is_ignored`):**
   - Existing: `node_modules`, `target`, `__pycache__`, `venv`, `$recycle.bin`, `system volume information`.
   - Unambiguous tool/dependency/OS/NAS folders: `bower_components`, `jspm_packages`, `site-packages`, `htmlcov`, `pods`, `deriveddata`, `zig-out`, `storybook-static`, `lost+found`, `@eadir`, `#recycle`, `msocache`, `perflogs`, `recovery`, plus glob-equivalent prefixes/suffixes: `name.ends_with(".egg-info")`, `name.starts_with("cmake-build-")`, `name.starts_with("bazel-")`.
   - Build/output/vendor folders (explicitly requested): `dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`.

### Defense-in-depth enforcement points

| Layer | File | Check performed |
|---|---|---|
| 1. Initial scan | `crates/seeky-engine/src/indexer.rs` (`scan_root`) | For `depth > 0`: `!is_ignored(path) && !is_hidden_entry(entry)` on both directories (pruned) and files |
| 2. Startup reconcile | `crates/seeky-engine/src/indexing/reconcile.rs` | For directories AND files: `!is_ignored(&path) && !is_hidden_metadata(&metadata)` (directories pruned before queueing; files skipped before `class_of_rel_path`) |
| 3. Watcher & renames | `crates/seeky-engine/src/engine.rs` (`rename_event`, watcher batch loop) | `is_ignored_under(root, path)` (name rules on every root-relative segment) AND `is_hidden_under(root, path)` (OS attribute check on existing root-relative components without following symlinks) |
| 4. Ingress classifier | `crates/seeky-engine/src/indexing/ingress.rs` (`class_of_rel_path`) | Rejects any `rel_path` containing a segment matching `is_ignored_name(segment)` before extension lookup (also fixes `".json".rsplit_once('.')` classifying dot-only names as extensions) |
| 5. Extension table & prepare | `crates/seeky-core/src/extraction.rs`, `crates/seeky-engine/src/indexer.rs` (`prepare_file`) | `vhd` removed from `SUPPORTED_EXTENSIONS`; `prepare_file` rejects `is_ignored(path)` with `PrepareError::Unsupported` as a final belt-and-suspenders guard |

### Rejected alternatives

- **Rely solely on `SUPPORTED_EXTENSIONS` to block `.env`, `.age`, `.gitignore`, etc.:** Rejected. Compound filenames (`dev.env.json`, `secrets.sops.yaml`, `backup.age.txt`) and dotfiles with supported extensions (`.eslintrc.json`, `.github/workflows/ci.yml`) bypass extension-only filtering, and future Appendix A additions could silently expose sensitive files. Defense-in-depth requires explicit exclusion independent of Appendix A.
- **Keep `.vhd` in `SUPPORTED_EXTENSIONS` and rely on the 32 MiB size cap:** Rejected. Huge `.vhd` disk images still generate job rows and `TooLarge` skips, and small dynamic `.vhd` files are opened and fail as binary. `.vhdl` remains supported for VHDL source files.
- **Exclude only directories in `is_ignored` (leaving `reconcile.rs` directory-only):** Rejected. File-level exclusions (`dev.env.json`, `~$Report.docx`, `package-lock.json`, hidden files) would be skipped on `scan_root` and watcher events but picked up on startup `reconcile`.
- **Add a third-party `ignore` / `globset` crate:** Rejected. All rules are simple, deterministic, allocation-free ASCII string/attribute predicates; adding a dependency is unnecessary and increases compile/binary footprint.
- **Exclude `root` itself when `root` is hidden or dot-prefixed:** Rejected. If a user explicitly chooses a hidden folder (or a test uses a `TempDir` under a dot-prefixed or hidden parent), excluding `depth == 0` or ancestors above `root` would break root indexing.

## Waves

### Wave 1 — ADR and Spec Amendments

- [x] S1.1 Write `docs/adr/0079-default-indexing-exclusions-and-hidden-files.md` and update `docs/adr/README.md`.
- [x] S1.2 Amend `docs/specs/SPEC-0007-indexing-pipeline.md` (add `SPEC-0007-R61`, align `R40`/`R52` notes, update §6.1 test table and changelog) and `docs/specs/SPEC-0008-document-extraction.md` (Appendix A v0.18: remove `vhd`, keep `vhdl`).

**Acceptance:** ADR-0079 is Accepted (maintainer or delegated review per ADR-0029), `SPEC-0007` and `SPEC-0008` are updated cleanly, and `python tools/plan-status/plan_status.py --check` passes.
**Tests:** spec-test names declared in `SPEC-0007` §6.1 for `R61` (marked `Open` until Wave 2–3 land, then flipped to `Implemented` and checked by `python tools/spec-tests/spec_tests.py --check`).

### Wave 2 — Core Exclusion Policy and `.vhd` Removal

- [x] S2.1 Remove `vhd` from `SUPPORTED_EXTENSIONS` in `crates/seeky-core/src/extraction.rs` (keeping `vhdl`), update `crates/seeky-extract/src/formats/code.rs` and the Appendix A unit test.
- [x] S2.2 Implement the complete name-based exclusion predicate (`is_ignored_name` / `is_ignored`) and platform OS hidden/system attribute helpers (`is_hidden_metadata`, `is_hidden_under`) in `crates/seeky-engine/src/indexer.rs`, with exhaustive unit tests and a proptest for case-insensitivity and root-ancestor immunity.
- [x] S2.3 Add defense-in-depth segment checking to `crates/seeky-engine/src/indexing/ingress.rs` (`class_of_rel_path`) and `prepare_file` (`crates/seeky-engine/src/indexer.rs`), with unit tests for dotfiles, `.env` variants, compound encrypted files, lockfiles, and Office temp files.

**Acceptance:** Every rule in categories 1–7 is implemented in one place (`indexer.rs`), zero new dependencies, `vhd` is no longer in `SUPPORTED_EXTENSIONS`, and all unit tests pass on Windows and Unix.
**Tests:**
- `seeky-core`: updated Appendix A test (`appendix_a_excludes_vhd_and_keeps_vhdl`).
- `seeky-engine` unit tests (SPEC-0007-R61):
  - `dotfiles_and_dotfolders_are_ignored`
  - `env_secret_encrypted_vault_and_key_files_are_ignored`
  - `disk_images_temp_files_lockfiles_and_minified_assets_are_ignored`
  - `build_dependency_and_os_folders_are_ignored`
  - `normal_documents_and_source_files_are_not_ignored`
  - `root_ancestors_do_not_trigger_is_ignored_under`
  - `os_hidden_attribute_is_detected_on_supported_platforms` (Windows `FILE_ATTRIBUTE_HIDDEN`/`FILE_ATTRIBUTE_SYSTEM` via `attrib` or Win32 `SetFileAttributesW` / `std::process::Command`, macOS `chflags hidden`, Linux dotfile parity)
  - `ingress_rejects_ignored_segments_and_dot_only_names`

### Wave 3 — Uniform Enforcement Across Scan, Reconcile, and Watcher + Closeout

- [x] S3.1 Enforce both name-based and OS hidden/system exclusions in `scan_root` (`crates/seeky-engine/src/indexer.rs`), `reconcile.rs` (both directories AND files), and `engine.rs` (watcher ingress and `rename_event` via `is_ignored_under` + `is_hidden_under`), fixing any existing test fixtures whose paths accidentally used newly excluded folder names (without weakening assertions).
- [x] S3.2 Write end-to-end integration tests verifying: (a) initial scan and reconcile skip all newly excluded files/folders (including OS-hidden files on Windows), (b) watcher creates/modifies under ignored or OS-hidden paths are ignored and renames into ignored/hidden paths remove the indexed entry (SPEC-0007-R52), and (c) previously indexed files under newly excluded paths are pruned on next startup reconcile.
- [x] S3.3 Flip `SPEC-0007-R61` to `Implemented`, run the full §5 green suite (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`), add the `CHANGELOG.md` entry under `Unreleased`, and mark the plan `done`.

**Acceptance:** All three ingestion paths (`scan_root`, `reconcile`, watcher) enforce identical exclusions; previously indexed files matching the new rules are pruned cleanly on reconcile; full §5 suite is green.
**Tests:**
- `seeky-engine` integration tests (SPEC-0007-R61, SPEC-0007-R52):
  - `scan_and_reconcile_exclude_dotfiles_env_encrypted_lockfiles_and_build_dirs`
  - `reconcile_prunes_previously_indexed_files_under_newly_excluded_paths`
  - `watcher_ignores_excluded_and_hidden_paths_and_removes_on_rename_into_excluded`
  - `scan_and_reconcile_skip_os_hidden_files_and_folders` (platform-aware: sets `FILE_ATTRIBUTE_HIDDEN` on Windows, `UF_HIDDEN` on macOS, dot-prefix on Linux)

## Affected files and modules

- `docs/adr/0079-default-indexing-exclusions-and-hidden-files.md` (new)
- `docs/adr/README.md` (index update — shared file, land on merge if parallel)
- `docs/specs/SPEC-0007-indexing-pipeline.md` (amendment: R61, §6.1, changelog)
- `docs/specs/SPEC-0008-document-extraction.md` (amendment: Appendix A v0.17)
- `crates/seeky-core/src/extraction.rs` (remove `vhd` from `SUPPORTED_EXTENSIONS` + test)
- `crates/seeky-extract/src/formats/code.rs` (remove `vhd` from `CodeFamily::DashSqlPascal`)
- `crates/seeky-engine/src/indexer.rs` (exclusion rules, OS hidden helpers, `scan_root`, `prepare_file`, unit tests)
- `crates/seeky-engine/src/indexing/ingress.rs` (defense-in-depth segment check in `class_of_rel_path` + tests)
- `crates/seeky-engine/src/indexing/reconcile.rs` (enforce file-level + OS hidden exclusions alongside directory checks)
- `crates/seeky-engine/src/engine.rs` (watcher ingress + `rename_event` OS hidden check)
- `crates/seeky-engine/tests/indexing_pipeline.rs` and/or `crates/seeky-engine/tests/reconcile.rs` (integration tests)
- `CHANGELOG.md` (Unreleased entry — shared file)

**Public contracts (AGENTS.md §4.2):**
- `SUPPORTED_EXTENSIONS` (`seeky-core`): removes `vhd` (backward-compatible narrowing; previously indexed `.vhd` rows, if any, are removed on next reconcile; `vhdl` stays supported).
- Default indexing behavior (`seeky-engine`): previously indexed files matching the new exclusion rules are pruned on next startup reconcile without a schema migration or user action.

## Risks and rollback

- **Risk 1 — False positives on user-named folders (`dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`) or files (`credentials.json`, `secrets.yaml`):** A user who keeps personal documents in a folder literally named `vendor/` or `build/` will not see those files indexed.
  - *Mitigation:* Explicitly requested by maintainer and documented in ADR-0079; future per-root allow/ignore configuration can override defaults if needed.
  - *Rollback:* Remove the specific name from the static match table in `indexer.rs` and revert/amend ADR-0079; next reconcile automatically re-indexes the folder.
- **Risk 2 — Existing workspace tests using a newly excluded name inside a test root:** E.g., a test creating `root/build/doc.txt` or `root/.tmp/a.txt`.
  - *Mitigation:* Run full `cargo test --workspace` in S3.1 and rename any accidental fixture path in tests without weakening assertions.
- **Risk 3 — `TempDir` or user-chosen root has a hidden/dot ancestor:** E.g., `C:\Users\...\AppData\Local\Temp\.tmp123` (`AppData` has `FILE_ATTRIBUTE_HIDDEN` on Windows, `.tmp123` starts with `.`).
  - *Mitigation:* Only inspect path components strictly **below** `root` (`depth > 0` in `scan_root`; entries inside `root` in `reconcile`; `relative_segments(root, path)` in `is_ignored_under` / `is_hidden_under`). Covered by dedicated unit test `root_ancestors_do_not_trigger_is_ignored_under`.
- **Risk 4 — Performance of per-component `symlink_metadata` on watcher events:** Watcher events are infrequent and already call `local_metadata(root, path)` (`engine.rs:6863`), which already walks each component from `root` to `path` calling `symlink_metadata`. Folding the hidden-attribute check into that walk (or a helper mirroring it) adds zero extra syscalls on the hot path; `scan_root` and `reconcile` already receive `DirEntry` metadata (`entry.metadata()` / `walkdir::DirEntry::metadata()`), adding zero extra stat calls on Windows (`FindFirstFileW`/`FindNextFileW` populates attributes directly in `DirEntry`).
- **Rollback:** Revert the branch/PR commits; next startup reconcile re-indexes any previously excluded files with no schema change.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | None — all rule categories (including `dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`, `.vhd`, `.age`/encrypted, `.env`, OS hidden) were confirmed by the maintainer on 2026-12-07. | — | — | — |

## Decisions

### D1 — Scope of default exclusions and `.vhd` removal (2026-12-07)

- By: maintainer
- Options: (A) Conservative exclusion list omitting `dist`/`build`/`out`/`coverage`/`vendor`/`bin`/`obj`; (B) Comprehensive defense-in-depth exclusion list including all dot-prefixed entries, OS hidden/system attributes, `.env`/secret/encrypted/vault/key patterns, `.vhd` removal + disk images, Office/editor temp files, lockfiles, minified bundles, and the trade-off build/output/vendor folders.
- Chosen: (B), defense-in-depth always, including `dist`, `build`, `out`, `coverage`, `vendor`, `bin`, `obj`.
- Revert: Narrow the match list in `indexer.rs` and amend ADR-0079.

## Log

- 2026-12-07 — agent — draft plan written (`docs/plans/2026-12-07-indexing-exclusions-and-hidden-files/plan.md`).
- 2026-12-07 — antigravity — plan approved by maintainer; S1.1 done: wrote `docs/adr/0079-default-indexing-exclusions-and-hidden-files.md` and updated `docs/adr/README.md`. Next: S1.2 (SPEC-0007 and SPEC-0008 amendments).
- 2026-12-07 — antigravity — S1.2 done: amended `SPEC-0007` (v0.21, added `SPEC-0007-R61` Open) and `SPEC-0008` (v0.18, removed `vhd` from Appendix A). Wave 1 complete. Next: S2.1.
- 2026-12-07 — antigravity — S2.1 done: removed `vhd` from `SUPPORTED_EXTENSIONS` (`seeky-core`) and `CodeFamily::DashSqlPascal` (`seeky-extract`), added `appendix_a_excludes_vhd_and_keeps_vhdl`. Next: S2.2.
- 2026-12-07 — antigravity — S2.2 done: implemented `is_ignored_name`, `is_ignored`, `is_hidden_metadata`, and `is_hidden_under` in `seeky-engine/src/indexer.rs` with unit and property tests. Next: S2.3.
- 2026-12-07 — antigravity — S2.3 done: added defense-in-depth segment checks to `ingress::class_of_rel_path` and `indexer::prepare_file` with `ingress_rejects_ignored_segments_and_dot_only_names`. Wave 2 complete. Next: S3.1.
- 2026-12-07 — antigravity — S3.1 done: wired uniform name + OS hidden/system exclusions across `scan_root`, `reconcile.rs` (both directories and files), and `engine.rs` (watcher + `rename_event`), and removed temporary dead_code attributes. Next: S3.2.
- 2026-12-07 — antigravity — S3.2 done: added `crates/seeky-engine/tests/exclusions_r61.rs` with all four `SPEC-0007-R61` end-to-end integration tests. Next: S3.3.
- 2026-12-07 — antigravity — S3.3 done: flipped `SPEC-0007-R61` to `Implemented`, verified `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` (with and without `--features hw-tests`), `cargo test --workspace`, `spec_tests.py --check` (`1453` enforced / `1368` present, all 12 R61 tests present), `plan_status.py --check` (`25` plans, `0` problems), and both Python test suites (`22` + `16` passed). `cargo deny check` reported `bans ok, licenses ok, sources ok` and a pre-existing upstream advisory on `serde_json v1.0.154` (untouched by this zero-dependency plan; needs `cargo update -p serde_json` on `main`). Plan marked `done` (proposed `CHANGELOG.md` entry deferred to PR merge per AGENTS.md §4.6 due to concurrent desktop edits on `CHANGELOG.md`).
