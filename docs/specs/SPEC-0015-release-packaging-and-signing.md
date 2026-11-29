# SPEC-0015 — Release, packaging, and signing

| Field | Value |
|---|---|
| Status | Draft |
| Version | 0.1 |
| Owner | Maintainer (draft written by an agent under [ADR-0029](../adr/0029-autonomous-agent-operation.md)) |
| Phase / work packages | Phase 9 — WP-9.1, WP-9.2 (WP-9.3 documentation and WP-9.4 GA gate are out of scope) |
| Crates touched | None. Packaging: `apps/desktop/src-tauri/tauri.conf.json` and its bundle metadata; new non-shipping tooling `tools/seeky-release/` (stdlib Python, never a workspace member, never imported by a crate); CI `.github/workflows/release.yml`; release records under `releases/` |
| Governing docs | vision §2 (P3, P4, P6), §4, §5.1, §5.3; [ADR-0008](../adr/0008-no-sidecar-no-http-api.md), [ADR-0009](../adr/0009-mit-license.md), [ADR-0010](../adr/0010-no-account-no-license-key.md), [ADR-0011](../adr/0011-slim-first-run-provisioning.md), [ADR-0018](../adr/0018-lexical-first-availability.md), [ADR-0022](../adr/0022-permissive-license-gate.md), [ADR-0029](../adr/0029-autonomous-agent-operation.md); [`architecture/distribution-and-provisioning.md`](../architecture/distribution-and-provisioning.md) §1–§13; [`architecture/overview.md`](../architecture/overview.md) §3; [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) (asset manifest, client trust, publish contract); [SPEC-0002](SPEC-0002-engine-api.md) §2, §9.5.9 (frozen API, privacy); [methodology](../benchmarks/methodology.md) §5.3, §5.5, §10 |
| Benchmark gates | D1 per artifact (installer ≤ 25,000,000 bytes), rebuild equality, and the release checklist (all items pass) — §6.2. D2/O3 are measured and owned by [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) and only read here |

> **Draft.** Written to the [template](_template.md); **not Accepted**. No work
> package may start until an independent acceptance reviewer records its verdict
> in the PR ([ADR-0029](../adr/0029-autonomous-agent-operation.md) §4 step 2).
> **This draft creates no key, certificate, account, secret, or release.** Every
> step that needs one is marked `[human]` and is a maintainer action
> (AGENTS §4, ADR-0029 decision 5, [SPEC-0013](SPEC-0013-provisioning-and-distribution.md)
> R32). This spec fixes the artifact contract, the checklist, and what the
> release record must prove — not who holds the keys.

## 1. Problem and goal

Seeky reaches 1.0 as a Tauri desktop application on three platforms, and today
it has no release path at all: the PoC is built with `--no-bundle`, carries a
118.6 MB OpenVINO model through Git LFS and the bundler configuration still
lists it as a resource, nothing is signed, and no record ties a published file
to a commit, a toolchain, or the evidence that the product still meets its
budgets. A user who downloads Seeky therefore cannot tell whether the file they
have is the one this repository produced, and the project cannot tell whether
the build it ships is the build it measured.

The release also sits on a trust boundary that is easy to blur. The client
verifies **asset** manifests with a compile-time Ed25519 public key
([SPEC-0013](SPEC-0013-provisioning-and-distribution.md) R2/R3). The
**installer** is a different artifact with a different signature — an OS-level
code signature (Authenticode, Apple Developer ID and notarization) or none at
all on Linux — and that signature is verified by the operating system, never by
the client for asset trust. One spec must say which mechanism protects which
bytes, and must keep every key, certificate, CI secret, and publication action
in maintainer hands.

Done, for the user, means: one small installer per platform installs offline,
searches immediately, upgrades without losing an index, uninstalls without
destroying user data, and arrives with a published digest, notes in English and
Portuguese, and an honest statement of its signature status. Done, for the
project, means one command proves — from committed evidence — that the tagged
tree meets every budget and quality gate that applies to the configuration it
ships, that the artifacts match the record, and that nothing in them contradicts
the privacy principles.

## 2. Scope

- **In:**
  - the installer matrix per platform, architecture, and package format, and
    what the shipped payload may contain;
  - offline install, data placement, upgrade, repair-by-reinstall, and uninstall
    rules;
  - artifact identity: version single-sourcing, tag/commit binding, byte counts,
    SHA-256, `SHA256SUMS`, and a machine-readable **release record**;
  - build provenance and the reproducibility rules (pinned builder image, pinned
    toolchain, no wall-clock timestamps, no host paths, a measured rebuild
    comparison);
  - the code-signing **contract**: which signature protects which artifact, the
    per-artifact signature state, CI secret separation, and the maintainer-only
    key/certificate actions;
  - the explicit trust boundary with
    [SPEC-0013](SPEC-0013-provisioning-and-distribution.md): the client verifies
    Ed25519 asset-manifest signatures; the installer signature is a separate,
    release-scoped mechanism; no new asset trust root is introduced;
  - release/notice manifest publication that accompanies a release (release
    record, checksums, notes, notices) and the ordering against the asset
    channel manifest;
  - the release checklist (WP-9.2): budgets, quality gates, reports, licenses,
    CVEs, notes, artifacts, provenance, manifest compatibility, secrets and
    privacy, executed as one fail-closed command over committed evidence;
  - typed failures and privacy rules for the release tooling.
- **Out:**
  - generating, holding, rotating, or revoking keys and certificates; creating
    accounts, CI secrets, or signing identities; notarization credentials;
    publishing a release, installer, or update manifest — **maintainer actions**
    (`[human]`, ADR-0029 decision 5);
  - an in-app updater or update check: architecture §10 allows no silent
    self-update unless a **superseding ADR** adds a signed updater, so 1.0 ships
    none (R20);
  - the asset manifest schema, its signing, the publisher, and the client
    verification order — [SPEC-0013](SPEC-0013-provisioning-and-distribution.md)
    §4.1, R2, R5 own them, and this spec must not change them (Q2 there is
    answered in R19);
  - model, runtime, OCR, and visual-pack selection — WP-2.6, WP-4.8, WP-3.8,
    WP-10.4; opt-in pack assets are provisioned through the manifest and are
    never bundled (R21);
  - user documentation (WP-9.3) and the 1.0 GA gate with the T0/T1 budget matrix
    (WP-9.4); this spec supplies the checklist and the record they consume;
  - clean-VM validation on a physical or virtual machine — WP-6.6 and its
    successors are maintainer work; this spec names the checks but does not run
    them;
  - first-run UI copy, the notices screen, and installer strings — SPEC-0014
    owns the UI, the i18n catalogs own the strings;
  - index storage and migrations — SPEC-0006;
  - any release service, update server, or HTTP endpoint: ADR-0008 forbids a
    product service, and the release page is a download location, not an API;
  - a full SBOM/CycloneDX attestation: the provenance record of §4.2 is the 1.0
    minimum, and adding an SBOM is a later ADR.

## 3. Requirements (EARS)

Status: `Open` → `Implemented (WP-9.x)` → `Verified` (gate passed, report
linked). Verification names follow §6: `unit` and `integration` are agent-run
tests of the release tooling or of a built artifact; `inspection` is a review
step; `gate` is a §6.2 budget; `[human]` is maintainer-only and is excluded from
agent tests.

### 3.1 WP-9.1 — installer matrix and shipped payload

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R1 | The release shall produce exactly the artifacts of the matrix in §4.1 — Windows x86_64 MSI and NSIS, Windows ARM64 NSIS, macOS aarch64 and x86_64 DMG, Linux x86_64 AppImage and `.deb` — one artifact per (OS, architecture, format), with no other shipping format, and the bundle configuration shall name its targets explicitly per platform instead of relying on a host-dependent "all". | integration `release_artifacts_match_the_matrix` (reads the release record); inspection `bundle_targets_are_explicit_per_platform`; `[human]` §6.4 item 6 | Open |
| SPEC-0015-R2 | The installed payload shall contain the application, its web assets, the icons, the notices document, and only the Tier-0 extraction dependencies lexical search needs — PDFium per **SPEC-0013-R24** — and shall contain no model weights, no OpenVINO IR, no evaluation corpus, no `tools/` directory, no development override, no test-only or challenger cargo feature, and no publishing credential. | integration `installer_contains_no_model_weights_or_ir`; integration `installer_excludes_development_tooling`; unit `shipped_build_has_no_test_or_challenger_features`; inspection `bundle_resources_list_only_shipping_files` | Open |
| SPEC-0015-R3 | Installing shall require no network access: the installer and the first launch shall perform no download, registration, or license check, and if a platform webview runtime is absent the installation shall fail with one actionable sentence that names the operating-system component, rather than attempting a download. | inspection `installer_has_no_download_step` (bundler configuration and installer template); `[human]` §6.4 item 7 (offline install with the network disabled and a traffic capture) | Open |
| SPEC-0015-R4 | The installer shall write only to the install directory and the platform's uninstall records; every user-data file — index database, asset cache, logs, configuration — shall live under the platform app-data directory the shell resolves, so that install, upgrade, repair (reinstall over the same version), and uninstall never read or delete user data, and only an explicit user action outside the installer removes it. | inspection `installer_writes_only_install_dir_and_uninstall_records`; inspection `user_data_paths_come_from_the_shell_data_dir`; `[human]` §6.4 item 8 (install → upgrade → uninstall with an existing index) | Open |
| SPEC-0015-R5 | Each artifact shall be measured as the exact file size on disk and shall fit D1, 25,000,000 bytes (decimal MB, the stricter reading of "25 MB"); the release record shall carry the exact byte count per artifact and a miss shall be reported as a miss, never rounded in the client's favour. | gate D1 (§6.2); unit `installer_size_gate_reports_exact_bytes` | Open |
| SPEC-0015-R6 | The release record and the release notes shall declare, per artifact, the minimum supported operating-system version and the runtime system dependencies the artifact relies on but does not contain — the Windows WebView2 Evergreen runtime, WebKitGTK 4.1 and GTK 3 on Linux (also declared in the `.deb` `Depends` field), and the macOS system frameworks — so that a supported system is never discovered to be unsupported after download. | integration `deb_declares_webkit_and_gtk_dependencies`; unit `release_record_declares_minimum_os_and_runtime_deps`; inspection `release_notes_state_system_requirements` | Open |

### 3.2 WP-9.1 — artifact identity and provenance

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R7 | The release shall be described by a release record with `"schema": 1` carrying the product, semantic version, channel, tag, commit, notes references, the build block, the asset-trust block, one entry per artifact with OS, architecture, format, file name, bytes, SHA-256, minimum OS, signature state, and bundled runtime components, the reproducibility result, the opt-in packs, and the checklist reference (§4.2); parsing shall be strict (`deny_unknown_fields`), the tool shall emit it in canonical field order, and it shall contain no host path, user name, machine identifier, or wall-clock timestamp — the checklist record carries the only one (§4.4). | unit `release_record_roundtrips`; unit `release_record_rejects_unknown_fields`; unit `release_record_omits_host_paths_and_identifiers` | Open |
| SPEC-0015-R8 | The version shall have exactly one source of truth — the workspace package version — and the bundle configuration and the frontend package manifest shall not disagree with it; a release shall require a clean tree, a tag `v<version>` pointing at the release commit, and a version that increases over every published version, and shall fail on a dirty tree, a mismatched tag, or a duplicated version literal. | unit `version_sources_agree`; unit `release_requires_clean_tree_and_matching_tag`; unit `release_rejects_a_version_that_does_not_increase` | Open |
| SPEC-0015-R9 | The release tool shall recompute the SHA-256 and byte count of every artifact from the built files rather than trusting an upstream report; a mismatch between the built file and the record shall fail the release, and it shall emit a `SHA256SUMS` file with one `<64 lowercase hex>  <file name>` line per artifact, sorted by file name, with no directory component and no binary marker. | unit `digest_mismatch_fails_the_release`; unit `sha256sums_is_sorted_and_path_free` | Open |
| SPEC-0015-R10 | The build block of the record shall name the Rust, Node, npm, and Python toolchain versions, the SHA-256 of each committed lockfile, the builder identity (workflow path, run identifier, and the pinned runner image label), the build command, and the target triple; a missing field shall fail the release, and no value shall identify a person or a local machine. | unit `provenance_fields_are_complete`; unit `provenance_omits_personal_identifiers` | Open |
| SPEC-0015-R11 | When two builds of the same commit run in the same pinned builder image with the same toolchain, the release tool shall compare every artifact and classify the result as `reproduced` (byte-identical), or `declared_differences` naming each artifact and the measured difference with its cause; an undeclared difference shall fail the release, a declared difference shall be recorded in the decision log under ADR-0029 and reported as not reproducible, and the build shall set `SOURCE_DATE_EPOCH` from the commit time, embed no wall-clock timestamp, and contain no absolute build path. | unit `rebuild_comparison_classifies_identical_and_differs`; unit `undeclared_rebuild_difference_fails`; integration `artifacts_contain_no_build_paths_or_wall_clock_timestamps`; inspection `release_workflow_builds_twice_for_comparison` | Open |

### 3.3 WP-9.1 — signing and key custody

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R12 | The installer signature shall be a release-scoped mechanism, separate from the asset-manifest signature: the OS verifies the installer (Authenticode, Apple Developer ID and notarization) or the artifact is declared unsigned, while the client verifies asset manifests with the compile-time Ed25519 key of **SPEC-0013-R2/R3**; the release record shall keep the two in separate blocks, and no installer signature, certificate, or public key shall become an asset trust root. | inspection `installer_and_asset_signatures_are_distinct`; unit `release_record_separates_artifact_signature_from_asset_trust` | Open |
| SPEC-0015-R13 | The repository, the shipped artifacts, the build logs, and any developer machine shall contain no private signing key, code-signing certificate with its private key, bucket write credential, or account token; signing shall run only in CI from secrets, no automated step shall generate a key or certificate, and key generation, custody, rotation, revocation, certificate acquisition, and the first signed publish shall be maintainer actions. | inspection `no_signing_material_in_repository_or_artifacts` (key-pattern and certificate scan in CI); inspection `signing_job_uses_only_ci_secrets`; inspection `no_key_or_certificate_generation_step`; `[human]` §6.4 items 1–4 | Open |
| SPEC-0015-R14 | Every artifact shall carry an explicit signature state — `signed` with kind, public identity, and whether a trusted timestamp is present, or `unsigned` with a reason — and an unknown, absent, or invented state shall fail the release; the default policy shall be `declared`, so an unsigned artifact may ship only when the notes say so, and tightening the policy to `required` needs an ADR. | unit `signature_state_must_be_declared`; unit `unsigned_artifact_requires_a_reason`; unit `unknown_signature_state_fails`; inspection `release_notes_state_signature_status` | Open |
| SPEC-0015-R15 | Build jobs that produce the application binary shall hold neither the asset-bucket write credential nor the asset-manifest signing key, and the asset publish job shall hold no installer certificate; no job and no secret scope shall hold both classes, so a compromised build cannot publish assets and a compromised publish cannot sign installers. | inspection `build_jobs_have_no_publish_or_signing_secrets`; inspection `no_job_holds_both_secret_classes` | Open |
| SPEC-0015-R16 | Windows timestamping and macOS notarization and stapling shall be recorded as performed or explicitly absent — `[human]` steps backed by certificates, credentials, and an Apple account — the signing certificate's identity and expiry shall be recorded and later than the release date, and no artifact shall be described as notarized, timestamped, or signed without the corresponding recorded evidence. | inspection `notarization_and_timestamp_are_recorded_not_assumed`; unit `signature_certificate_expiry_is_recorded_and_current`; `[human]` §6.4 items 2–3, 5 | Open |

### 3.4 WP-9.1/WP-9.2 — boundaries with provisioning, updates, and packs

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R17 | The release record's asset-trust block shall name the channel, the asset manifest ID the release is published with, that manifest's `signing_key_id`, and the asset key IDs compiled into the shipped build; the release shall fail unless `signing_key_id` is one of the build's trusted key IDs, and the trusted set shall be read from the compile-time constant, not from configuration or the network. | unit `asset_key_is_in_the_build_trust_set`; integration `trusted_key_ids_match_the_build`; inspection `trusted_set_is_compile_time` | Open |
| SPEC-0015-R18 | An asset manifest published for a release shall declare a `minimum_app_version` no higher than the release version, and the release ordering shall be: application release first, then the channel manifest that requires it — so that no client is offered a manifest it cannot accept and no release advertises an app version that does not exist. | unit `manifest_minimum_app_version_not_above_release`; inspection `manifest_publication_follows_app_release` | Open |
| SPEC-0015-R19 | This spec shall not change the asset verification contract: the signed artifact remains the exact byte sequence of `manifest.json`, the signature remains detached Ed25519 (RFC 8032) with the client's compile-time key set, and a different container (for example JWS), a per-release key fetched at runtime, or a new trust root shall require a coordinated change to **SPEC-0013 §4.1 and R2/R3** before any implementation. | inspection `manifest_container_and_trust_unchanged` | Open |
| SPEC-0015-R20 | A 1.0 release shall contain no in-app updater and no update check: provisioning (SPEC-0013) remains the only network path, the built artifact shall contain no updater plugin, endpoint, or release-manifest fetch, and adding a signed updater shall require a superseding ADR to architecture §10 before implementation. | inspection `no_updater_plugin_or_endpoint`; integration `built_artifact_has_no_update_or_release_manifest_fetch` | Open |
| SPEC-0015-R21 | Optional packs — the CPU OCR pack and the visual pack of **SPEC-0016**/WP-10.6 — shall never be bundled in an installer; their assets are provisioned through the SPEC-0013 manifest, are outside the D1 and D2 accounting, and a release that offers them shall list them separately in the record together with the gates that apply (O1–O4, V1–V5, Q8). | unit `opt_in_packs_are_listed_separately`; inspection `installer_contains_no_pack_assets` | Open |

### 3.5 WP-9.2 — the release checklist

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R22 | The checklist shall run as one offline command over committed evidence, write a machine-readable checklist record with one item per requirement, and fail closed: a missing or failed item exits non-zero, an item may be `not_applicable` only with a recorded reason, and two runs on the same inputs shall produce identical output. | unit `checklist_fails_closed`; unit `checklist_is_deterministic`; unit `not_applicable_requires_a_reason` | Open |
| SPEC-0015-R23 | The checklist shall require, for every budget in methodology §5 that applies to the shipped configuration (S1–S6, I1–I5, R1–R6, D1, and O*/V* only when the matching pack ships), a committed report on the tag's lineage whose recorded configuration hash equals the release's declared configuration hash and whose hardware tier is labelled; it shall mark an item `provisional` when the budget is not yet locked and shall never omit it, and it shall report a budget miss as `fail` with the measured value and the threshold rather than omitting it. | unit `checklist_blocks_on_missing_or_stale_budget_report`; unit `checklist_reports_a_budget_miss_as_a_miss`; unit `checklist_marks_provisional_budgets_without_omitting_them`; unit `checklist_requires_a_tier_label` | Open |
| SPEC-0015-R24 | The checklist shall require a recorded decision for each quality gate that applies (Q1–Q7, Q8 only with the visual pack) with the methodology's decision rule, a linked committed report, and the Q2 bound of no language slice or category regressing by more than 2.0 nDCG@10 points; a gate without a report or an ADR shall fail, and no claim shall be made that a report inside its confidence interval does not support. | unit `checklist_requires_each_quality_gate_decision`; unit `checklist_blocks_on_missing_quality_report`; inspection `release_notes_claims_match_reports` | Open |
| SPEC-0015-R25 | The checklist shall require that every shipped dependency and every advertised asset passes ADR-0022, that the third-party notices document covers both sets and is deterministic (SPEC-0013-R26), and that `cargo deny check` is green at the tag; the notices document shall be committed as `releases/<version>/notices.md` and carried in the installed payload (R2), and a forbidden license, an unknown license, or a missing notice shall fail the release. | unit `checklist_blocks_on_forbidden_or_missing_notice`; inspection `cargo_deny_licenses_green_at_tag` | Open |
| SPEC-0015-R26 | The checklist shall require that no unignored advisory affects a shipped Rust crate, that every `deny.toml` ignore has a recorded justification and expiry, and that each bundled native runtime — at minimum PDFium, ONNX Runtime, and any execution-provider library — has a recorded review naming its upstream version, review date, and open advisories with a mitigation; an unmitigated critical or high advisory shall fail the release. | unit `checklist_blocks_on_open_advisory`; unit `native_runtime_review_is_required`; inspection `deny_ignores_have_justification_and_expiry` | Open |
| SPEC-0015-R27 | The release notes shall exist in English and Portuguese, state the version, the supported systems, the signature status of each artifact, and that no account, key, telemetry, or document upload is involved, and shall make no performance or quality claim that does not link a committed report; a missing locale or an unbacked claim shall fail the release. | unit `notes_exist_in_both_locales`; unit `notes_reject_unbacked_claims`; unit `notes_state_privacy_and_signature_status` | Open |
| SPEC-0015-R28 | The checklist shall require that every artifact named in the record exists with its recorded bytes and digest, that provenance is complete (R10), and that a rebuild comparison exists (R11); a missing artifact, an incomplete provenance block, an undeclared unsigned artifact, or an undeclared rebuild difference shall fail the release. | unit `checklist_blocks_on_missing_artifact_or_provenance`; unit `checklist_blocks_on_undeclared_signature_or_rebuild_state` | Open |
| SPEC-0015-R29 | The checklist shall verify the asset manifest supplied for the release offline with the shipped build's trusted key set — reusing the SPEC-0013 verifier, not a copy — and shall fail on a non-verifying signature, an unknown `signing_key_id`, a channel mismatch, a `minimum_app_version` above the release (R18), or a default download that misses D2. | integration `checklist_verifies_manifest_against_build_trust`; unit `checklist_blocks_on_manifest_version_or_key_mismatch` | Open |
| SPEC-0015-R30 | The checklist shall scan the artifacts for secret patterns (private-key blocks, `.env` files, tokens, CI credential names), for an enabled development override, for any telemetry, analytics, crash-upload, or update endpoint, and for personal identifiers or host paths in the record and notes, and shall fail on any hit. | unit `secret_and_privacy_scan_blocks_release`; integration `built_artifact_has_no_telemetry_or_update_endpoint`; inspection `dev_overrides_absent_from_release` | Open |
| SPEC-0015-R31 | The release shall commit `release.json`, `checklist.json`, `SHA256SUMS`, `notices.md`, and the two notes files under `releases/<version>/`, with the checklist, notices, and notes linked by digest from the record, and a published artifact shall be immutable: an artifact whose bytes differ from the record shall never be re-uploaded under an existing version, and a correction shall be a new version. | unit `release_record_and_checklist_are_linked_by_digest`; inspection `published_artifacts_are_never_overwritten` | Open |
| SPEC-0015-R32 | The release tool shall express every failure as a typed code with a one-line actionable message, exit non-zero, never panic on malformed JSON, checksum, or archive input, and never print a host path, user name, or document content. | unit `release_errors_are_typed_and_path_free`; unit `release_tool_never_panics_on_malformed_input` | Open |
| SPEC-0015-R33 | No automated pipeline step shall create a public release, upload a release artifact, or publish a release record; the tool shall stop at a verified record and digest list, publication shall be a maintainer action, and the post-publish re-download, re-hash, and signature check shall be recorded as a `[human]` step. | inspection `no_automated_public_release_step`; `[human]` §6.4 items 9–11 | Open |
| SPEC-0015-R34 | A release shall require green CI at the release commit — formatting, clippy with and without `hw-tests`, hardware-free tests, `cargo deny`, the frontend build, locale parity, and the smoke gate (SPEC-0003-R29–R31) — and the pinned builder image label shall be recorded, so a release is never cut from a tree that a PR check rejected. | inspection `release_requires_green_ci_at_tag`; inspection `builder_images_are_pinned_and_recorded` | Open |

## 4. Interfaces

Nothing here changes a `seeky-*` public type, a shell command name, or a
payload shape ([SPEC-0002](SPEC-0002-engine-api.md) R5, §9.5.9). The release
tooling is offline, lives in `tools/seeky-release/` with stdlib Python 3.12 and
no third-party dependency (like [`tools/plan-status`](../../tools/plan-status/README.md)),
is never a workspace member, and is never shipped. It is internal tooling in the
[ADR-0008](../adr/0008-no-sidecar-no-http-api.md) sense, exactly like
`tools/seeky-bench`: never a product CLI and never an HTTP service. A Rust
workspace member was rejected for 1.0 because it would add root `Cargo.toml`,
`deny.toml`, and `SPEC-0001` churn for a tool that only reads files and hashes
bytes.

### 4.1 Installer matrix (normative)

| OS | Arch | Formats | Target triple | Signature (default) | Minimum OS (provisional, R6) | Runtime dependency not bundled |
|---|---|---|---|---|---|---|
| Windows | x86_64 | MSI (WiX), NSIS `.exe` | `x86_64-pc-windows-msvc` | Authenticode, timestamped | Windows 10 1809 (10.0.17763) | WebView2 Evergreen |
| Windows | aarch64 | NSIS `.exe` | `aarch64-pc-windows-msvc` | Authenticode, timestamped | Windows 11 (10.0.22000) | WebView2 Evergreen |
| macOS | aarch64 | DMG | `aarch64-apple-darwin` | Developer ID, notarized and stapled | macOS 12 | none (WKWebView in the OS) |
| macOS | x86_64 | DMG | `x86_64-apple-darwin` | Developer ID, notarized and stapled | macOS 12 | none (WKWebView in the OS) |
| Linux | x86_64 | AppImage, `.deb` | `x86_64-unknown-linux-gnu` | declared unsigned (Q4) | Ubuntu 22.04, glibc 2.35 | WebKitGTK 4.1, GTK 3 |

The minimum-OS column is provisional until the clean-VM check (§6.4 item 6)
confirms it per platform; a confirmed value replaces the provisional one in the
record and in the notes without a spec change, because the record is the
authority per release. Windows ARM64 MSI is deliberately absent: add it only
after the NSIS arm64 artifact passes the clean-VM check, since an unverified
second installer doubles the untested surface.

### 4.2 Release record (`releases/<version>/release.json`)

```json
{
  "schema": 1,
  "product": "seeky",
  "version": "1.0.0",
  "channel": "stable",
  "tag": "v1.0.0",
  "commit": "<40 lowercase hex>",
  "notes": { "en": "notes.en.md", "pt": "notes.pt.md" },
  "notices": { "file": "notices.md", "sha256": "<64 hex>" },
  "build": {
    "toolchain": { "rust": "1.90.0", "node": "22.14.0", "npm": "10.9.2", "python": "3.12.9" },
    "lockfiles": { "cargo": "<64 hex>", "npm": "<64 hex>" },
    "builder": { "workflow": ".github/workflows/release.yml", "run": "<run id>", "image": "<pinned image label>" },
    "command": "npm run tauri build -- --bundles msi,nsis",
    "config_hash": "<64 hex>"
  },
  "asset_trust": {
    "channel": "stable",
    "manifest_id": "stable-2026.12.01",
    "signing_key_id": "k1",
    "trusted_key_ids": ["k1"],
    "minimum_app_version": "0.6.0"
  },
  "artifacts": [
    {
      "os": "windows", "arch": "x86_64", "format": "nsis",
      "file": "Seeky_1.0.0_x64-setup.exe",
      "bytes": 21495808,
      "sha256": "<64 lowercase hex>",
      "minimum_os": "10.0.17763",
      "signature": { "state": "signed", "kind": "authenticode", "identity": "Seeky", "timestamped": true },
      "bundled": [ { "name": "pdfium", "version": "chromium/8179", "sha256": "<64 hex>" } ]
    }
  ],
  "reproducibility": { "status": "reproduced", "reference_run": "<run id>", "differences": [] },
  "opt_in_packs": [],
  "checklist": { "file": "checklist.json", "sha256": "<64 hex>" }
}
```

Rules:

- `commit` is the full 40-character commit the tagged tree resolved to; `tag`
  must be `v<version>` (R8).
- `artifacts` is sorted by `os`, then `arch`, then `format`; the record is
  canonical so two runs produce identical bytes (R7, R22).
- `signature.state` ∈ `signed | unsigned`; `signed` requires `kind`
  (`authenticode | apple-developer-id`), `identity` (the public signer name, not
  a secret), and `timestamped`; `unsigned` requires `reason` (R14).
- `bundled` lists every native component inside the installer with the version
  and digest that the CVE review (R26) refers to.
- `notices` is the third-party notices document (R25), hashed like any other
  recorded file.
- `reproducibility.status` ∈ `reproduced | declared_differences | not_run`;
  `not_run` fails the checklist, and `declared_differences` requires one entry
  per differing artifact plus the decision-log ID (R11).
- `opt_in_packs` lists OCR or visual pack assets a release *advertises* (never
  bundles) with the gates that apply (R21).
- No absolute path, user name, host name, or machine identifier appears in any
  string field (R7, R30); `builder.image` is a public runner label.

### 4.3 `SHA256SUMS`

```text
<64 lowercase hex>  Seeky_1.0.0_aarch64.dmg
<64 lowercase hex>  Seeky_1.0.0_x64-setup.exe
<64 lowercase hex>  seeky_1.0.0_amd64.deb
```

Two spaces between digest and file name, LF line endings, one line per artifact,
sorted by file name, no directory component, no `*` binary marker, no comment
line. The file is a convenience for humans and mirrors. It is **not** a trust
root: on Windows and macOS the OS signature is the authenticity check, and on
Linux the digest is only as trustworthy as the channel that delivered it (R14,
§5.5).

### 4.4 Checklist record (`releases/<version>/checklist.json`)

```json
{
  "schema": 1,
  "version": "1.0.0",
  "commit": "<40 lowercase hex>",
  "generated_at_unix_s": 1798761600,
  "items": [
    { "id": "budget.D1", "status": "pass", "evidence": ["docs/benchmarks/results/2026-12-01-release-d1/summary.md"], "measured": "21340160 bytes / 25000000 bytes" },
    { "id": "quality.Q2", "status": "pass", "evidence": ["docs/benchmarks/results/2026-11-29-ranking-bakeoff/report.md"] },
    { "id": "pack.ocr", "status": "not_applicable", "reason": "OCR pack not shipped in 1.0" }
  ],
  "result": "pass"
}
```

Item IDs are stable (`budget.<gate>`, `quality.<gate>`, `license`, `advisories`,
`notes`, `artifacts`, `manifest`, `secrets`, `privacy`, `ci`, `rebuild`,
`pack.<name>`); `status` ∈ `pass | fail | provisional | not_applicable`;
`provisional` marks a budget the methodology has not locked yet and still
carries its measured value (R23); `result` is `pass` only when no item is
`fail`, and every `not_applicable` carries a `reason` (R22).
`generated_at_unix_s` is the only wall-clock value and it lives in the checklist
record, never in an artifact.

### 4.5 `tools/seeky-release` surface

```text
python tools/seeky-release/seeky_release.py record   --version <v> --out releases/<v> --artifacts <dir>
python tools/seeky-release/seeky_release.py check    --version <v> --manifest <manifest.json> --report <checklist.json>
python tools/seeky-release/seeky_release.py rebuild  --version <v> --first <dir> --second <dir>
```

- `record` reads the built artifacts, the bundle configuration, and the
  workspace version; it writes `release.json` and `SHA256SUMS`.
- `check` evaluates every R22–R30 item over committed evidence and writes the
  checklist record; it never writes to the network and never uploads.
- `rebuild` compares two build outputs and classifies them (R11).
- Exit codes: `0` pass; `1` a checklist item failed; `2` usage error; `3` an
  input could not be read. Nothing else, so CI and an orchestrator can branch on
  them.

Typed failure codes (the `code` field in machine output and the prefix of the
human message):

| Code | Condition | User action |
|---|---|---|
| `E_EVIDENCE_MISSING` | a required report, record, or note is absent | produce and commit the evidence |
| `E_EVIDENCE_STALE` | a report's config hash or tier does not match the release | re-run the measurement |
| `E_GATE_FAILED` | a budget or quality gate is missed | fix the product or change the budget by ADR |
| `E_LICENSE` | a forbidden, unknown, or undocumented license or notice | resolve under ADR-0022 |
| `E_ADVISORY` | an unignored or unmitigated advisory | update, mitigate, or record an ADR-0029 decision |
| `E_ARTIFACT_MISSING` | a record entry has no file | rebuild the artifact |
| `E_DIGEST_MISMATCH` | bytes do not match the record | rebuild; never edit the record |
| `E_PROVENANCE_INCOMPLETE` | a provenance field is absent | fix the build job |
| `E_VERSION_MISMATCH` | version, tag, commit, or minimum app version disagree | fix the single source (R8) |
| `E_KEY_MISMATCH` | the manifest key is not in the build's trusted set | update the app's trusted set in a release |
| `E_SIGNATURE_UNDECLARED` | an artifact's signature state is unknown or absent | declare it, or sign it |
| `E_NOT_REPRODUCIBLE` | an undeclared rebuild difference | declare it with its cause or fix determinism |
| `E_SECRET_PATTERN` | a secret pattern, endpoint, or identifier was found | remove it; rotate the secret if it was real |
| `E_TOOLCHAIN_MISMATCH` | the builder toolchain differs from the record | rebuild in the pinned image |
| `E_DIRTY_TREE` | uncommitted changes at release time | commit or discard them |
| `E_IO` | an input could not be read | check the path and permissions |

No message contains a host path, a user name, or document content (R32).

### 4.6 Bundler configuration contract

`apps/desktop/src-tauri/tauri.conf.json` shall:

- not carry a `version` different from `[workspace.package] version`; the
  workspace version is the single source (R8);
- name bundle targets explicitly per platform in the release workflow rather
  than `"targets": "all"`, which depends on the host (R1);
- list `bundle.resources` with shipping files only — the notices document, the
  PDFium library of SPEC-0013-R24, and icons — and no model, IR, corpus, or
  tooling path (R2);
- set the platform minimum-version fields that the bundler exposes
  (`bundle.macOS.minimumSystemVersion`) to the values of the release record
  (R6);
- set the `.deb` dependency list to the runtime dependencies of §4.1 (R6);
- carry no `plugins.updater` block and no updater endpoint (R20);
- keep `bundle.active: true` and the identifier `ai.seeky.desktop`, so an
  upgrade is recognised as the same application by every platform (R4).

### 4.7 Repository layout

```text
releases/
  <version>/
    release.json          schema 1, canonical
    SHA256SUMS
    checklist.json
    notices.md
    notes.en.md
    notes.pt.md
tools/seeky-release/
  seeky_release.py
  tests/
```

The artifacts themselves are never committed; they live on the release page the
maintainer publishes (§6.4). `releases/<version>/` is the immutable record of
what was published and what proved it.

### 4.8 Configuration keys (defaults; each has an owner)

| Key | Default | Owner |
|---|---|---|
| `release.channel` | `stable` | WP-9.1 |
| `release.signature_policy` | `declared` (each artifact states signed or unsigned with a reason) | WP-9.1 |
| `release.installer_budget_bytes` | `25000000` (D1, decimal) | WP-9.1 |
| `release.evidence_tiers` | `["T1", "T1-emulated"]`, each report labelled | WP-9.2 |
| `release.rebuild_mode` | `same_image` (two builds, one pinned image) | WP-9.1 |
| `release.notarize_macos` | `true`, only when the maintainer has supplied credentials | WP-9.1 |
| `release.required_locales` | `["en", "pt"]` | WP-9.2 |

## 5. Behavior details

### 5.1 Release sequence

1. **Freeze.** The tree is clean, CI is green at the commit, the version is
   bumped in the single source, and the release config and lockfiles are
   committed (R8, R34).
2. **Build.** One pinned builder image per OS, from the recorded target list,
   with `SOURCE_DATE_EPOCH` set from the commit time, then a second build of the
   same commit for the rebuild comparison (R11).
3. **Sign.** The signing job runs in CI with secrets the maintainer provisioned;
   it signs the artifacts, timestamps on Windows, notarizes and staples on
   macOS, and writes the signature state into the future record (R12–R16).
4. **Assemble.** `record` recomputes every digest, writes `release.json` and
   `SHA256SUMS`, and refuses an artifact outside the matrix, an unknown
   signature state, or a dirty tree (R1, R7, R9, R14).
5. **Verify.** `check` evaluates every item over committed evidence and the
   supplied asset manifest, writes `checklist.json`, and exits non-zero on any
   failure (R22–R30).
6. **Commit the record.** `releases/<version>/` is committed and pushed with the
   tag; the record references the checklist, notices, and notes by digest (R31).
7. **Publish ([human]).** The maintainer creates the release, uploads exactly
   the artifacts in the record, and re-downloads, re-hashes, and verifies the
   signature of each one (§6.4). Publication is never automated (R33).

### 5.2 Trust boundary (normative)

```text
ASSET CHAIN (client-enforced, SPEC-0013)
  bucket manifest.json --Ed25519 detached .sig--> client verifies with the
    compile-time public key (key id -> 32 bytes) BEFORE planning or downloading
  each asset file --SHA-256 from the manifest--> verified before install
  installer signature is NOT part of this chain and grants no asset trust

INSTALLER CHAIN (OS-enforced, this spec)
  installer --Authenticode / Developer ID + notarization--> OS verifies at
    install/first-run, or the artifact is declared unsigned
  SHA256SUMS + release.json --human/website mirror--> integrity convenience,
    not an authenticity root
```

Consequences, stated so an implementer cannot invert them:

- The client never reads `release.json`, never fetches an update, and never
  treats an installer signature, certificate, or public key as a
  manifest-signing key (R12, R20).
- The release record may *name* the asset key ID for traceability, but the
  authority for that ID remains the compiled constant (R17).
- A signed installer does not make its bundled PDFium trusted at runtime: the
  runtime library is loaded only from the app directory by absolute path
  (SPEC-0013-R24) and assets keep their own hash and signature rules.
- Key rotation stays an app update (SPEC-0013-R3): a release that adds a new key
  ID must ship **before** any channel manifest uses it, which is the ordering
  rule of R18 applied to keys.

### 5.3 Reproducibility

- Deterministic inputs: pinned toolchain files, committed lockfiles, a pinned
  builder image, a fixed bundle target list, and `SOURCE_DATE_EPOCH`.
- Deterministic archives: no wall-clock timestamps, no build user or host path,
  no random identifier; where a bundler writes its own metadata, the record
  names the field if it is a measured non-determinism (R11).
- Two builds of one commit in one image must match; a difference is either
  fixed or declared with its cause and a decision-log entry, and a declared
  difference is a **reported** reproducibility failure, not a pass.
- Reproducibility is verified per artifact, never inferred from one platform to
  another: the Windows, macOS, and Linux bundlers are different programs.
- A same-commit rebuild is not a substitute for provenance: the record keeps the
  first build's identity, and a later rebuild cannot overwrite a published
  artifact (R31).

### 5.4 Checklist evaluation

Items are evaluated in a fixed order: `ci`, `artifacts`, `provenance`,
`rebuild`, `budget.*`, `quality.*`, `license`, `advisories`, `manifest`,
`secrets`, `privacy`, `notes`, `pack.*`. Each item records the evidence paths it
read and the measured value where a threshold exists. Evaluation is read-only
and offline; a missing file is `E_EVIDENCE_MISSING`, a mismatching hash is
`E_EVIDENCE_STALE`, and neither is ever downgraded to a warning (R22). A budget
that is still provisional is reported as `provisional` with its measured value,
so the absence of a budget lock cannot make an item disappear (R23). A budget
miss prints the measured value, the threshold, and the SPEC-0013/ADR path that
owns the budget, so the honest outcome is visible in the record (R23).

### 5.5 Signature states and what may be claimed

| Artifact | Normal 1.0 state | What the notes may claim |
|---|---|---|
| Windows MSI/NSIS | signed, timestamped | publisher, and that Windows verified it |
| macOS DMG | signed, notarized, stapled | publisher, and that Gatekeeper accepted it |
| Linux AppImage/`.deb` | unsigned, declared | the digest, and that no OS signature exists |
| Any artifact without a signature | unsigned with a reason | the digest only |

An unsigned artifact is not a defect hidden in a log: it is a line in the notes
and a field in the record (R14). The moment a maintainer supplies a certificate,
the state changes and the notes change with it; the spec needs no revision.

### 5.6 Uninstall, upgrade, and repair

- **Install** writes the install directory and the uninstall registration only
  (R4); user data is created later, under the app-data directory.
- **Upgrade** replaces the install directory in place, keeps the data directory,
  keeps the asset cache (SPEC-0013 §4.6), and lets the store run its own
  migrations (SPEC-0006); a version downgrade is allowed by the installer but
  the notes state that a newer index schema may not open.
- **Repair** is a reinstall over the same version; it never deletes user data and
  never re-downloads assets that verify (SPEC-0013-R12).
- **Uninstall** removes the install directory and the uninstall registration and
  leaves the index, assets, and logs in place; the notes name the data directory
  so a user can remove it deliberately.
- A crash or power loss during install or upgrade leaves either the old or the
  new install directory, never a half-written mix: the bundle is replaced by the
  OS installer, and user data is not touched, so no additional journal is
  introduced (this is the reason R4 keeps the two apart).

### 5.7 Failure taxonomy

| Condition | Code | What the user or maintainer does |
|---|---|---|
| a report or note is missing | `E_EVIDENCE_MISSING` | produce and commit it |
| a report measures another configuration or tier | `E_EVIDENCE_STALE` | re-run under the release configuration |
| a budget or quality gate is missed | `E_GATE_FAILED` | fix the product, or a budgets ADR states the regression |
| a license or notice is missing or forbidden | `E_LICENSE` | resolve under ADR-0022 |
| an advisory is open or unmitigated | `E_ADVISORY` | update, mitigate, or record an ADR-0029 decision |
| an artifact's bytes do not match | `E_DIGEST_MISMATCH` | rebuild; never edit the record |
| an artifact's signature state is unknown | `E_SIGNATURE_UNDECLARED` | declare or sign it |
| the manifest key is not trusted by the build | `E_KEY_MISMATCH` | ship a release that trusts it first (R18) |
| a rebuild differs without a declaration | `E_NOT_REPRODUCIBLE` | fix determinism or declare the cause |
| a secret, endpoint, or identifier is present | `E_SECRET_PATTERN` | remove it and rotate the secret if real |
| the tree is dirty or the tag does not match | `E_DIRTY_TREE`, `E_VERSION_MISMATCH` | release from a clean, tagged commit |

The tool never panics, never writes outside the output directory, and never
prints a host path (R32).

### 5.8 Privacy

- The only network use in the product remains asset provisioning (SPEC-0013):
  no update check, no download counter, no release-manifest fetch, no telemetry
  (R20, R30; vision P3, ADR-0010).
- Release publication uploads public artifacts and public records only; it
  carries no user data, no build-machine identity, and no document content
  (R7, R10, R30).
- The record names the public runner image and run identifier, which are public
  CI metadata, never a maintainer's machine.
- Release notes describe behavior, not usage: they add no analytics, no "share
  your setup" step, and no contact requirement.

### 5.9 Key and certificate custody (procedure; maintainer-executed)

This spec owns the *procedure* the maintainer follows; the actions themselves
are `[human]` (§6.4) and no agent performs, automates, or witnesses a secret.

- **Asset-manifest key (Ed25519).** Generated and held by the maintainer outside
  the repository; CI receives it only in the asset publish job, scoped to that
  job; the client trusts only public keys compiled into the app (SPEC-0013-R3).
  Rotation is an app release that adds the new key ID, published before any
  channel manifest uses it (§5.2); revocation is "stop signing with it and ship
  a release whose trusted set no longer contains it", and the revoked key ID
  stays listed in the record's history.
- **Installer certificate (Authenticode / Developer ID).** Acquired by the
  maintainer from a CA, stored in the maintainer's secret store or CI secrets
  scoped to the signing job only, never in the repository, the build job, or an
  artifact (R13, R15). A certificate with less than 60 days of validity is a
  checklist warning and an expired certificate is a failure (R16); replacement
  is a new release, never a re-upload (R31).
- **Timestamp and notarization credentials.** Time-stamping uses the CA's
  timestamp authority; notarization uses the Apple credentials of §6.4 item 3.
  Both are recorded per artifact (R16).
- **Separation.** The two key classes are never combined in one job or one
  secret scope (R15), so losing one never grants the other.

## 6. Acceptance

### 6.1 Tests

Written before implementation and runnable offline. `unit` tests are
`python -m unittest discover -s tools/seeky-release/tests` over temporary
directories and synthetic fixtures (a fake artifact directory, a fake report
set, a fake signature state, a two-build pair); `integration` tests read a real
artifact built on its own platform in the release workflow and never install it.
No test needs the network, a model, a certificate, or a physical machine.

| Test | Kind | Verifies |
|---|---|---|
| `release_artifacts_match_the_matrix` | integration | R1 |
| `bundle_targets_are_explicit_per_platform` | inspection | R1, R20 |
| `installer_contains_no_model_weights_or_ir` | integration | R2 |
| `installer_excludes_development_tooling` | integration | R2 |
| `shipped_build_has_no_test_or_challenger_features` | unit | R2 |
| `bundle_resources_list_only_shipping_files` | inspection | R2 |
| `installer_has_no_download_step` | inspection | R3 |
| `installer_writes_only_install_dir_and_uninstall_records` | inspection | R4 |
| `user_data_paths_come_from_the_shell_data_dir` | inspection | R4 |
| `installer_size_gate_reports_exact_bytes` | unit | R5 |
| `deb_declares_webkit_and_gtk_dependencies` | integration | R6 |
| `release_record_declares_minimum_os_and_runtime_deps` | unit | R6 |
| `release_notes_state_system_requirements` | inspection | R6 |
| `release_record_roundtrips` | unit | R7 |
| `release_record_rejects_unknown_fields` | unit | R7 |
| `release_record_omits_host_paths_and_identifiers` | unit | R7, R30 |
| `version_sources_agree` | unit | R8 |
| `release_requires_clean_tree_and_matching_tag` | unit | R8 |
| `release_rejects_a_version_that_does_not_increase` | unit | R8 |
| `digest_mismatch_fails_the_release` | unit | R9 |
| `sha256sums_is_sorted_and_path_free` | unit | R9 |
| `provenance_fields_are_complete` | unit | R10 |
| `provenance_omits_personal_identifiers` | unit | R10, R30 |
| `rebuild_comparison_classifies_identical_and_differs` | unit | R11 |
| `undeclared_rebuild_difference_fails` | unit | R11 |
| `artifacts_contain_no_build_paths_or_wall_clock_timestamps` | integration | R11 |
| `release_workflow_builds_twice_for_comparison` | inspection | R11 |
| `installer_and_asset_signatures_are_distinct` | inspection | R12, R19 |
| `release_record_separates_artifact_signature_from_asset_trust` | unit | R12 |
| `no_signing_material_in_repository_or_artifacts` | inspection (CI scan) | R13 |
| `signing_job_uses_only_ci_secrets` | inspection | R13, R15 |
| `no_key_or_certificate_generation_step` | inspection | R13 |
| `signature_state_must_be_declared` | unit | R14 |
| `unsigned_artifact_requires_a_reason` | unit | R14 |
| `unknown_signature_state_fails` | unit | R14 |
| `release_notes_state_signature_status` | inspection | R14 |
| `build_jobs_have_no_publish_or_signing_secrets` | inspection | R15 |
| `no_job_holds_both_secret_classes` | inspection | R15 |
| `notarization_and_timestamp_are_recorded_not_assumed` | inspection | R16 |
| `signature_certificate_expiry_is_recorded_and_current` | unit | R16 |
| `asset_key_is_in_the_build_trust_set` | unit | R17 |
| `trusted_key_ids_match_the_build` | integration | R17 |
| `trusted_set_is_compile_time` | inspection | R17 |
| `manifest_minimum_app_version_not_above_release` | unit | R18 |
| `manifest_publication_follows_app_release` | inspection | R18 |
| `manifest_container_and_trust_unchanged` | inspection | R19 |
| `no_updater_plugin_or_endpoint` | inspection | R20 |
| `built_artifact_has_no_update_or_release_manifest_fetch` | integration | R20, R30 |
| `opt_in_packs_are_listed_separately` | unit | R21 |
| `installer_contains_no_pack_assets` | inspection | R21 |
| `checklist_fails_closed` | unit | R22 |
| `checklist_is_deterministic` | unit | R22 |
| `not_applicable_requires_a_reason` | unit | R22 |
| `checklist_blocks_on_missing_or_stale_budget_report` | unit | R23 |
| `checklist_reports_a_budget_miss_as_a_miss` | unit | R23 |
| `checklist_marks_provisional_budgets_without_omitting_them` | unit | R23 |
| `checklist_requires_a_tier_label` | unit | R23 |
| `checklist_requires_each_quality_gate_decision` | unit | R24 |
| `checklist_blocks_on_missing_quality_report` | unit | R24 |
| `release_notes_claims_match_reports` | inspection | R24, R27 |
| `checklist_blocks_on_forbidden_or_missing_notice` | unit | R25 |
| `cargo_deny_licenses_green_at_tag` | inspection | R25 |
| `checklist_blocks_on_open_advisory` | unit | R26 |
| `native_runtime_review_is_required` | unit | R26 |
| `deny_ignores_have_justification_and_expiry` | inspection | R26 |
| `notes_exist_in_both_locales` | unit | R27 |
| `notes_reject_unbacked_claims` | unit | R27 |
| `notes_state_privacy_and_signature_status` | unit | R27 |
| `checklist_blocks_on_missing_artifact_or_provenance` | unit | R28 |
| `checklist_blocks_on_undeclared_signature_or_rebuild_state` | unit | R28 |
| `checklist_verifies_manifest_against_build_trust` | integration | R29 |
| `checklist_blocks_on_manifest_version_or_key_mismatch` | unit | R29 |
| `secret_and_privacy_scan_blocks_release` | unit | R30 |
| `dev_overrides_absent_from_release` | inspection | R30 |
| `release_record_and_checklist_are_linked_by_digest` | unit | R31 |
| `published_artifacts_are_never_overwritten` | inspection | R31 |
| `release_errors_are_typed_and_path_free` | unit | R32 |
| `release_tool_never_panics_on_malformed_input` | unit | R32 |
| `no_automated_public_release_step` | inspection | R33 |
| `release_requires_green_ci_at_tag` | inspection | R34 |
| `builder_images_are_pinned_and_recorded` | inspection | R34 |

Fixture discipline: a synthetic artifact is a small file tree with a known
digest; a fake report set carries a config hash and a tier; a fake manifest is
signed in the test with a throwaway key that is **not** a project key and that
never leaves the fixture. No fixture contains a real certificate, token, or
document.

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| D1 (installer size) | each artifact of §4.1, measured after bundling PDFium and notices | per build platform | ≤ 25,000,000 bytes per artifact | `docs/benchmarks/results/<date>-release-d1/summary.md` (WP-9.1) |
| Rebuild equality | two builds of one commit in one pinned image | per build platform | byte-identical, or declared differences with causes | `releases/<version>/release.json` `reproducibility` |
| Release checklist | the release tree and its evidence | n/a | every item `pass`, `provisional` with a measured value, or `not_applicable` with a reason | `releases/<version>/checklist.json` (WP-9.2) |

**Status at this draft.** No D1 measurement exists for a slim installer: the PoC
is built with `--no-bundle`, its payload includes a 118.6 MB OpenVINO IR, and
`bundle.targets` is host-dependent. D1 is therefore a target, not evidence, until
WP-9.1 measures the matrix. D2 is currently missed per
[SPEC-0013 §6.2 and Q4](SPEC-0013-provisioning-and-distribution.md); the
checklist reports that miss and blocks the release (R23) — this spec does not
re-open or relax the budget.

### 6.3 Inspection

- The installer matrix is exactly §4.1: no extra format ships because a host
  happened to build it (R1).
- `tauri.conf.json` lists shipping resources only; no model, IR, corpus, tool, or
  development path (R2, R6, R20).
- The repository, workflow files, and artifacts contain no private key,
  certificate bundle with its key, bucket credential, or token; the signing job
  reads only CI secrets; no job holds both secret classes (R13, R15).
- The installer signature and the asset-manifest signature are described and
  stored separately, and no code path reads an installer signature for asset
  trust (R12, R19).
- The manifest container and trust set are unchanged from SPEC-0013 §4.1/R2/R3
  (R19); the trusted IDs in the record are the compiled ones (R17).
- No updater plugin, endpoint, or release-manifest fetch exists in the shipped
  build (R20).
- Optional packs are named, never bundled (R21).
- `cargo deny check` is green at the tag, with each ignore justified and dated
  (R25, R26).
- Release notes exist in `en` and `pt`, and no claim lacks a committed report
  (R24, R27).
- CI is green at the release commit and the builder image is pinned and recorded
  (R34).
- No automated step creates a public release or uploads an artifact (R33).

### 6.4 Maintainer-only actions and checks `[human]`

Excluded from agent tests; recorded in the plan §16 Maintainer queue and in the
release checklist as `[human]` evidence (ADR-0029 decision 5).

1. Generate and hold the asset-manifest Ed25519 key pair; rotate or revoke it
   (SPEC-0013-R32). No agent generates, reads, or copies it.
2. Acquire and hold the Windows code-signing certificate and, if used, the
   hardware token or cloud signing identity.
3. Acquire the Apple Developer ID certificate, notarization credentials, and
   account; record the team identity in the release record.
4. Write every CI secret (signing keys, bucket write credential, notarization
   credentials) and confirm job-level scoping (R15).
5. Perform notarization and stapling, and confirm the notarized DMG on a clean
   Mac (R16).
6. Install, first-run, upgrade, and uninstall on the oldest supported OS of each
   platform (Windows 10 1809, Windows 11 ARM64, macOS 12, Ubuntu 22.04), with an
   existing index, and confirm the data survives (R1, R4, R6).
7. Install with the network disabled and capture the traffic: no request during
   install; only provisioning after first launch (R3; crosses SPEC-0013-R15).
8. Confirm an upgrade keeps the index and the asset cache, and that repair by
   reinstall changes neither (R4, §5.6).
9. Create the public release and upload exactly the recorded artifacts (R33).
10. Re-download each published artifact and verify its digest and, where it
    exists, its signature (R31, R33).
11. Record the published release, its date, and the verification result in the
    release record's companion evidence (R31).

## 7. Risks and open questions

| ID | Question / risk | Owner, when | Blocking? |
|---|---|---|---|
| Q1 | **WebView2 and D1.** Windows needs the Evergreen WebView2 runtime. Bundling a fixed-version runtime is ~150 MB and cannot fit D1; the NSIS bootstrapper would need the network during install, which R3 forbids. Recommendation: declare Evergreen as an OS prerequisite (present on supported Windows 10/11 by default), fail with one actionable sentence when absent, and let the clean-VM check decide whether a supported image lacks it. | WP-9.1 + maintainer (clean VM), before WP-9.4 | No (recorded; R3/R6 carry the behavior) |
| Q2 | **Tauri bundler determinism.** The MSI, NSIS, DMG, AppImage, and `.deb` bundlers may embed host- or time-derived bytes. The `same_image` rule and declared-difference list are the honest 1.0 position; bit-identical output across bundler versions is not claimed. A difference that resists a fix becomes a decision-log entry, never a silent pass. | WP-9.1, first release build | No |
| Q3 | **macOS signing is a hard stop.** A Developer ID certificate, an Apple account, and notarization credentials cannot be created by an agent. Until the maintainer provides them, macOS artifacts ship unsigned and unnotarized, declared in the notes, and WP-9.4's "signed artifacts" claim is unmet for macOS. | maintainer | No for this draft; blocks the GA claim (WP-9.4) |
| Q4 | **Linux signing.** Neither the AppImage nor the `.deb` has an OS-level signature in 1.0. A GPG key or a repository would be a new key and a new distribution channel; recommendation: unsigned with a declared digest, revisit if a Linux repository is added. | maintainer | No |
| Q5 | **Where the release record lives.** Committed under `releases/<version>/` (digests, notes, checklist) with artifacts on the release page keeps the record auditable and the repository small. Publishing the record only on a website would make an offline audit impossible; recommendation: commit, publish a copy alongside the artifacts. | WP-9.2 + orchestrator | No |
| Q6 | **Byte convention.** D1 says "25 MB"; this spec reads it as 25,000,000 bytes, the stricter value. The budgets ADR should state the convention once for D1, D2, O3, and V3 so no gate drifts. | budgets ADR + WP-9.1 | No |
| Q7 | **D2 is missed today** (SPEC-0013 §6.2, Q4). The checklist will fail `budget.D2` honestly until a smaller selected model or a budgets ADR exists. This spec neither reopens nor hides it. | WP-2.6/WP-4.8 + budgets ADR | No (reported) |
| Q8 | **"Update manifest" reading.** The brief's "update/notice manifest" is satisfied by `release.json` plus `SHA256SUMS`, `notes.*`, and the notices document published with a release; the app does not consume it in 1.0. If an in-app updater is wanted, architecture §10 requires a signed-updater ADR first, and the trust boundary of §5.2 must be extended. | orchestrator + maintainer | No (resolved by R20) |
| Q9 | **Current bundle configuration disagrees with the release contract.** `apps/desktop/src-tauri/tauri.conf.json` still lists the `gety-embed-v0` OpenVINO IR as a bundle resource and duplicates `version`; SPEC-0013-R23 removes the IR in WP-6.4. The checklist item for R2 fails until that lands, which is intended. Recorded so the failure is not mistaken for a spec defect. | WP-6.4, then WP-9.1 | No |
| Q10 | **First-release unknowns.** No D1 measurement, no signed artifact, and no release workflow exist yet, so R1–R34 are all `Open` and both gates are unmeasured. The first release record is the evidence that closes them; nothing here may be marked `Verified` without it. | WP-9.1/WP-9.2 | No |

### 7.1 Document conflicts resolved (recorded per ADR-0029)

| ID | Conflict | Resolution |
|---|---|---|
| C1 | The brief asks for an "update manifest" published with each release, while [`architecture/distribution-and-provisioning.md`](../architecture/distribution-and-provisioning.md) §10 allows no silent self-update of the application binary without a later ADR. A Tauri updater manifest would breach that. | The release publishes a static `release.json` for humans, mirrors, and a future updater, and the app never fetches it (R20, Q8). No updater is added in 1.0; an in-app updater needs a superseding ADR. |
| C2 | The architecture sketch of the asset manifest (§5) shows per-asset `url`/`size` in one entry, while SPEC-0013 §4.1 refines it to `files[]` with `path`/`bytes` and adds `manifest_id`/`signing_key_id`. | SPEC-0013 §4.1 is the higher, more specific contract and is not restated here; this spec only consumes `manifest_id`, `signing_key_id`, `minimum_app_version`, and the D2 report (R17–R19). SPEC-0013 §4.1 already records the refinement. |
| C3 | The specification index row for SPEC-0013 reads `Not written` on `main` while the draft exists on its branch; WP-6.4/WP-6.1 ordering is stated in the plan. | Not a contract conflict: the index is a shared record the orchestrator updates on merge. Noted so a reader does not infer SPEC-0013 is absent. |
| C4 | D1's "25 MB" is undefined in the methodology; D1 and D2 are provisional until the budgets ADR. | This spec fixes 25,000,000 bytes for D1 (stricter) and asks the budgets ADR to state the convention once (Q6). No locked budget is changed. |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.1 | 2026-11-29 | Initial draft (Lane P16): WP-9.1 installer matrix, artifact identity and provenance, reproducibility, signing contract and secret separation, the explicit SPEC-0013/SPEC-0016 trust boundaries, no in-app updater, and the WP-9.2 fail-closed release checklist; 34 requirements, all Open. |
