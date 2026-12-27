# SPEC-0015 — Release, packaging, and signing

| Field | Value |
|---|---|
| Status | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029); v0.5 is a maintainer revision (2026-11-30) for [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md): asset trust is the manifest compiled into the build, not an Ed25519 key set; v0.6 (2026-12-04, maintainer) raises D1 to 200 MB ([ADR-0062](../adr/0062-installer-budget-200-mb.md)), sets the Linux minimum to Ubuntu 24.04 ([ADR-0063](../adr/0063-linux-minimum-ubuntu-24-04.md)), drops the signing, notarization, and clean-machine obligations, and removes the Windows ARM64 artifact; v0.7 (2026-12-05, maintainer) adds the Linux RPM artifact, removes macOS from the public matrix, and makes a `v<version>` tag build and publish the release ([ADR-0072](../adr/0072-linux-packages-and-tag-releases.md)); v0.8 (2026-12-06, maintainer) clarifies the site update trigger and the manual release path ([ADR-0074](../adr/0074-release-site-trigger.md)); v0.9 (2026-12-26, maintainer) says what the release workflow really checks, and splits the second build from R11 into the open R35 (plan `2026-12-25-spec-promised-tests`) |
| Version | 0.9 |
| Owner | Maintainer (draft written by an agent under [ADR-0029](../adr/0029-autonomous-agent-operation.md)) |
| Phase / work packages | Phase 9 — WP-9.1, WP-9.2 (WP-9.3 documentation and WP-9.4 GA gate are out of scope) |
| Crates touched | `seeky-provision` gains two **additive, non-shipping** release-tooling items and a dev-only example (§4.9) — no existing shape, dependency, or client behavior changes. Packaging: `apps/desktop/src-tauri/tauri.conf.json` and its bundle metadata; new non-shipping tooling `tools/seeky-release/` (stdlib Python, never a workspace member, never imported by a crate); CI `.github/workflows/release.yml`; release records under `releases/` |
| Governing docs | vision §2 (P3, P4, P6), §4, §5.1, §5.3; [ADR-0008](../adr/0008-no-sidecar-no-http-api.md), [ADR-0009](../adr/0009-mit-license.md), [ADR-0010](../adr/0010-no-account-no-license-key.md), [ADR-0011](../adr/0011-slim-first-run-provisioning.md), [ADR-0018](../adr/0018-lexical-first-availability.md), [ADR-0022](../adr/0022-permissive-license-gate.md), [ADR-0029](../adr/0029-autonomous-agent-operation.md); [`architecture/distribution-and-provisioning.md`](../architecture/distribution-and-provisioning.md) §1–§13; [`architecture/overview.md`](../architecture/overview.md) §3; [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) (asset manifest, client trust, publish contract); [SPEC-0002](SPEC-0002-engine-api.md) §2, §9.4, §9.5.9 (frozen API, config snapshot, privacy); [SPEC-0003](SPEC-0003-evaluation-harness.md) §4.9, R16 (configuration hash); [methodology](../benchmarks/methodology.md) §5.3, §5.5, §10 |
| Benchmark gates | D1 per artifact (installer ≤ 200,000,000 bytes), rebuild equality (R35, not measured yet), and the release checklist (all items pass) — §6.2. D2/O3 are measured and owned by [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) and only read here |

> **Accepted** (delegated: `llm:deepseek-flash@2026-11-29`, ADR-0029) at v0.4,
> after the acceptance reviewer approved head `2085339` in the PR without
> writing or editing the document. WP-9.1 and WP-9.2 may start now that their
> plan dependencies are done.
> **No key, certificate, account, secret, or release is created by this spec.**
> Every step that needs one is marked `[human]` and is a maintainer action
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
trusts **asset** files through the manifest compiled into the build, which pins
every file by SHA-256 ([SPEC-0013](SPEC-0013-provisioning-and-distribution.md)
R2/R3, [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md)). The
**installer** is a different artifact with a different signature — an OS-level
code signature (Authenticode, Apple Developer ID and notarization) or a declared
unsigned state — 1.0 declares every artifact unsigned — and that signature is
verified by the operating system, never by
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
    comparison (R35, not done yet));
  - the code-signing **contract**: which signature protects which artifact, the
    per-artifact signature state, CI secret separation, and the maintainer-only
    key/certificate actions;
  - the explicit trust boundary with
    [SPEC-0013](SPEC-0013-provisioning-and-distribution.md): the client trusts
    the asset manifest compiled into the build (ADR-0042); the installer
    signature is a separate, release-scoped mechanism; no new asset trust root
    is introduced;
  - release/notice manifest publication that accompanies a release (release
    record, checksums, notes, notices) and the ordering against the asset
    channel manifest;
  - the release checklist (WP-9.2): budgets, quality gates, reports, licenses,
    CVEs, notes, artifacts, provenance, manifest compatibility, secrets and
    privacy, executed as one fail-closed command over committed evidence;
  - the non-shipping release-trust helper (§4.9) that lets the Python tool use
    SPEC-0013's verifier and the build's compile-time key set without a second
    crypto implementation;
  - typed failures and privacy rules for the release tooling.
- **Out:**
  - generating, holding, rotating, or revoking keys and certificates; creating
    accounts, CI secrets, or signing identities; notarization credentials — none
    are required in 1.0, and if a signed release is ever wanted they are
    **maintainer actions** (`[human]`, ADR-0029 decision 5); a manual release,
    installer, or update manifest is also a maintainer action, while a
    `v<version>` tag publishes automatically (R33);
  - an in-app updater or update check: architecture §10 allows no silent
    self-update unless a **superseding ADR** adds a signed updater, so 1.0 ships
    none (R20);
  - the asset manifest schema, its compile-time pinning, the publisher, and
    the client verification order — [SPEC-0013](SPEC-0013-provisioning-and-distribution.md)
    §4.1, R2, R5 own them, and this spec must not change them (Q2 there is
    answered in R19);
  - model, runtime, OCR, and visual-pack selection — WP-2.6, WP-4.8, WP-3.8,
    WP-10.4; opt-in pack assets are provisioned through the manifest and are
    never bundled (R21);
  - user documentation (WP-9.3) and the 1.0 GA gate with the T0/T1 budget matrix
    (WP-9.4); this spec supplies the checklist and the record they consume;
  - clean-VM validation on a physical or virtual machine — not a 1.0 requirement
    (2026-12-04 decision); if it is ever run, WP-6.6 and its successors are
    maintainer work, and this spec does not run it;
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
| SPEC-0015-R1 | The release shall produce exactly the artifacts of the matrix in §4.1 — Windows x86_64 MSI and NSIS, Linux x86_64 AppImage, `.deb`, and `.rpm` — one artifact per (OS, architecture, format), with no other shipping format, and the bundle configuration shall name its targets explicitly per platform instead of relying on a host-dependent "all". | integration `release_artifacts_match_the_matrix` (reads the release record); unit `bundle_targets_are_explicit_per_platform` | Implemented (WP-9.1) |
| SPEC-0015-R2 | The installed payload shall contain the application, its web assets, the icons, the notices document, only the Tier-0 extraction dependencies lexical search needs — PDFium per **SPEC-0013-R24** — and what the packer of the format adds (§5.3), and shall contain no model weights, no OpenVINO IR, no evaluation corpus, no `tools/` directory, no development override, no test-only or challenger cargo feature, and no publishing credential. Before an installer can be downloaded, the release workflow shall compare what is in it with a list of the expected files, and any other file shall fail the release. | integration `installer_contains_no_model_weights_or_ir`; integration `installer_excludes_development_tooling`; unit `shipped_build_has_no_test_or_challenger_features`; unit `bundle_resources_list_only_shipping_files`; integration `no_installer_leaves_the_builder_unseen` | Implemented (WP-9.1) |
| SPEC-0015-R3 | The installer shall require no network access and shall perform no download, registration, or license check; the application's first launch shall perform only SPEC-0013's asset provisioning (the channel-manifest fetch and the verified asset downloads), with no registration or license check, and if a required OS webview runtime is absent the installation shall fail with one actionable sentence that names the component rather than attempting a download. | unit `installer_has_no_download_step` (bundler configuration and installer template); inspection `first_launch_only_requests_the_provisioning_channel`; `[human]` §6.4 item 2 (offline install, then a first launch whose only requests are provisioning) | Open |
| SPEC-0015-R4 | The installer shall write only to the install directory and the platform's uninstall records; every user-data file — index database, asset cache, logs, configuration — shall live under the platform app-data directory the shell resolves, so that install, upgrade, repair (reinstall over the same version), and uninstall never read or delete user data, and only an explicit user action outside the installer removes it. | inspection `installer_writes_only_install_dir_and_uninstall_records`; inspection `user_data_paths_come_from_the_shell_data_dir`; `[human]` §6.4 item 3 (install → upgrade → uninstall with an existing index) | Open |
| SPEC-0015-R5 | Each artifact shall be measured as the exact file size on disk and shall fit D1, `release.installer_budget_bytes` (default 200,000,000 bytes — decimal MB, ADR-0062); the release record shall carry the exact byte count per artifact and a miss shall be reported as a miss, never rounded in the client's favour. | gate D1 (§6.2); unit `installer_size_gate_reports_exact_bytes`; unit `installer_budget_uses_the_release_key` | Implemented (WP-9.1) |
| SPEC-0015-R6 | The release record and the release notes shall declare, per artifact, the minimum supported operating-system version and the runtime system dependencies the artifact relies on but does not contain — the Windows WebView2 Evergreen runtime, and for the `.deb` and the `.rpm` WebKitGTK 4.1 and GTK 3 (also declared in their `Depends` and `Requires` fields); the AppImage contains both (ADR-0062) — and shall record whether the minimum was verified on that system or is declared unverified (1.0 declares every platform unverified; no clean-machine check is a 1.0 requirement), so that a supported system is never discovered to be unsupported after download. | integration `deb_declares_webkit_and_gtk_dependencies`; integration `rpm_declares_webkit_and_gtk_dependencies`; unit `release_record_declares_minimum_os_and_runtime_deps`; unit `release_notes_state_system_requirements` | Implemented (WP-9.1) |

### 3.2 WP-9.1 — artifact identity and provenance

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R7 | The release shall be described by a release record with `"schema": 1` carrying the product, semantic version, channel, tag, commit, the `notes` map with one `{ "file", "sha256" }` entry per required locale (`en`, `pt`), the `builds` array, the asset-trust block, one entry per artifact with OS, architecture, format, producing build, file name, bytes, SHA-256, minimum OS, runtime dependencies, signature state, and bundled runtime components, the opt-in packs, and the digest-bearing notices and checklist references (§4.2); parsing shall be strict (`deny_unknown_fields`), the tool shall emit it in canonical field order, and it shall contain no host path, user name, machine identifier, or wall-clock timestamp — the checklist record carries the only one (§4.4). | unit `release_record_roundtrips`; unit `release_record_rejects_unknown_fields`; unit `release_record_requires_both_note_locales_with_digests`; unit `release_record_omits_host_paths_and_identifiers` | Implemented (WP-9.1) |
| SPEC-0015-R8 | The version shall have exactly one source of truth — the workspace package version — and the bundle configuration and the frontend package manifest shall not disagree with it; a release shall require a clean tree, a tag `v<version>` pointing at the release commit, and a version that increases over every published version, and shall fail on a dirty tree, a mismatched tag, or a duplicated version literal. | unit `version_sources_agree`; unit `release_requires_clean_tree_and_matching_tag`; unit `release_rejects_a_version_that_does_not_increase` | Implemented (WP-9.1) |
| SPEC-0015-R9 | The release tool shall recompute the SHA-256 and byte count of every artifact from the built files rather than trusting an upstream report; a mismatch between the built file and the record shall fail the release, and the tool itself — never the platform `sha256sum` — shall emit a `SHA256SUMS` file with one `<64 lowercase hex>  <file name>` line per artifact, sorted by file name, with no directory component and no binary marker. | unit `digest_mismatch_fails_the_release`; unit `sha256sums_is_sorted_and_path_free`; unit `sha256sums_is_emitted_by_the_release_tool` | Implemented (WP-9.1) |
| SPEC-0015-R10 | The release record shall describe one `builds[]` entry per (OS, architecture) build — at least `windows-x86_64` and `linux-x86_64` — each naming its target triple, the Rust/Node/npm/Python toolchain versions, the SHA-256 of each committed lockfile, the builder (workflow path, run identifier, pinned runner image label), the build command, and `config_hash`; every artifact shall reference exactly one build entry, every build entry shall produce at least one artifact, and `config_hash` shall be the SHA-256 of the canonical evaluation configuration snapshot that `seeky-bench` records for the release configuration at the release commit (SPEC-0003 §4.9 and R16; SPEC-0002 §9.4) — identical across every build entry, and never a lockfile or installer digest; a missing field, an orphan build, an artifact without a build, or differing `config_hash` values shall fail the release, and no value shall identify a person or a local machine. | unit `builds_cover_every_target_and_every_artifact`; unit `provenance_fields_are_complete`; unit `provenance_omits_personal_identifiers`; unit `config_hash_is_the_evaluation_snapshot_digest`; unit `build_config_hashes_agree` | Implemented (WP-9.1) |
| SPEC-0015-R11 | The build shall set `SOURCE_DATE_EPOCH` from the commit time and shall write neither the folders of the builder nor the time of the build into the program; the release workflow shall check both in each installer before it can be downloaded. The times that the packers write into their own formats are described in §5.3. | integration `artifacts_contain_no_build_paths_or_wall_clock_timestamps` | Implemented (WP-9.1) |
| SPEC-0015-R35 | When two builds of the same commit run in the same pinned builder image with the same toolchain, the release tool shall compare every artifact produced by that build entry and classify the result in the entry's `reproducibility` block as `reproduced` (byte-identical) or `declared_differences` naming each differing artifact and the measured difference with its cause; an undeclared difference shall fail the release, a declared difference shall be recorded in the decision log under ADR-0029 and reported as not reproducible. | unit `rebuild_comparison_classifies_identical_and_differs`; unit `undeclared_rebuild_difference_fails`; unit `reproducibility_is_recorded_per_build`; inspection `release_workflow_builds_twice_for_comparison` | Open (v0.9: a release builds once; the comparison needs a plan of its own) |

### 3.3 WP-9.1 — signing and key custody

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R12 | The installer signature shall be a release-scoped mechanism, separate from asset trust: the OS verifies the installer (Authenticode, Apple Developer ID and notarization) or the artifact is declared unsigned, while the client trusts assets only through the manifest compiled into the build (**SPEC-0013-R2/R3**, ADR-0042). The release record shall keep the two in separate blocks, and no installer signature, certificate, or public key shall become an asset trust root. | integration `installer_and_asset_signatures_are_distinct`; unit `release_record_separates_artifact_signature_from_asset_trust` | Implemented (WP-9.1) |
| SPEC-0015-R13 | The repository, the shipped artifacts, the build logs, and any developer machine shall contain no private signing key, code-signing certificate with its private key, release write token, or account token; signing shall run only in CI from secrets, no automated step shall generate a key or certificate, and key generation, custody, rotation, revocation, certificate acquisition, and the first signed publish shall be maintainer actions. | inspection `no_signing_material_in_repository_or_artifacts` (key-pattern and certificate scan in CI); inspection `signing_job_uses_only_ci_secrets`; inspection `no_key_or_certificate_generation_step`; `[human]` §6.4 item 1 | Open |
| SPEC-0015-R14 | Every artifact shall carry an explicit signature state — `signed` with kind, public identity, and whether a trusted timestamp is present, or `unsigned` with a reason — and an unknown, absent, or invented state shall fail the release; the default policy shall be `declared`, so an unsigned artifact may ship only when the notes say so, and tightening the policy to `required` needs an ADR. | unit `signature_state_must_be_declared`; unit `unsigned_artifact_requires_a_reason`; unit `unknown_signature_state_fails`; unit `release_notes_state_signature_status` | Implemented (WP-9.1) |
| SPEC-0015-R15 | Build jobs that produce the application binary shall hold neither a release write token nor an installer certificate outside the signing job. The asset publish job (SPEC-0013-R5) shall hold only its own `contents: write` token and no installer certificate. No job and no secret scope shall hold both classes, so a compromised build cannot publish assets and a compromised publish cannot sign installers. | inspection `build_jobs_have_no_publish_or_signing_secrets`; inspection `no_job_holds_both_secret_classes` | Open |
| SPEC-0015-R16 | Windows timestamping shall be recorded as performed or explicitly absent (1.0 records it absent) — a `[human]` step backed by a certificate — the signing certificate's identity and expiry shall be recorded and later than the release date, a certificate with 60 days or fewer of remaining validity at the release date shall be recorded as a checklist warning and one that expires before the release date shall fail, and no artifact shall be described as timestamped or signed without the corresponding recorded evidence. | unit `notarization_and_timestamp_are_recorded_not_assumed`; unit `signature_certificate_expiry_is_recorded_and_current`; unit `certificate_expiry_within_sixty_days_warns` | Implemented (WP-9.1) |

### 3.4 WP-9.1/WP-9.2 — boundaries with provisioning, updates, and packs

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R17 | The release record's `asset_trust` block shall name the channel, the manifest ID, the `minimum_app_version`, and the SHA-256 of the asset manifest embedded in the shipped build, copied from the build-emitted `asset-trust.json` (§4.9). The checklist shall fail unless that digest equals the digest of the committed `crates/seeky-provision/manifests/<channel>.json` at the tag. The artifact shall be produced by the non-shipping `seeky-provision` release-trust helper from the compile-time constant, never from configuration or the network. | unit `record_asset_trust_matches_the_build_artifact`; unit `embedded_manifest_digest_equals_the_committed_file`; integration `asset_trust_matches_the_build_artifact`; integration (Rust) `release_trust_reports_the_embedded_manifest`; inspection `asset_trust_is_compile_time` | Open |
| SPEC-0015-R18 | The manifest embedded in a release shall declare a `minimum_app_version` no higher than the release version, and the release ordering shall be: the asset release `assets-<manifest_id>` is published first, and then the application release that embeds that manifest. No app version is therefore ever shipped whose pinned files cannot be downloaded. | unit `manifest_minimum_app_version_not_above_release`; inspection `app_release_follows_its_asset_release` | Open |
| SPEC-0015-R19 | This spec shall not change the asset trust contract: the client trusts only the manifest bytes compiled into the build (SPEC-0013 §4.1 and R2/R3, ADR-0042). A runtime-fetched manifest, a signature container, a runtime key, or any other new trust root shall require a superseding ADR and a coordinated change to SPEC-0013 before any implementation. | inspection `manifest_container_and_trust_unchanged` | Open |
| SPEC-0015-R20 | A 1.0 release shall contain no in-app updater and no update check: provisioning (SPEC-0013) remains the only network path, the built artifact shall contain no updater plugin, endpoint, or release-manifest fetch, and adding a signed updater shall require a superseding ADR to architecture §10 before implementation. | unit `no_updater_plugin_or_endpoint`; integration `built_artifact_has_no_update_or_release_manifest_fetch` | Implemented (v0.9) |
| SPEC-0015-R21 | Optional packs — the CPU OCR pack and the visual pack of **SPEC-0016**/WP-10.6 — shall never be bundled in an installer and shall stay outside the D1 and D2 accounting; the OCR pack's own download budget remains O3 (SPEC-0013), which is not waived, so a release that offers it shall list it in `opt_in_packs` together with the gates that apply (O1–O4 for OCR; V1–V5 and Q8 for the visual pack). | unit `opt_in_packs_are_listed_separately`; unit `ocr_pack_is_not_counted_in_d1_or_d2_but_keeps_o3`; inspection `installer_contains_no_pack_assets` | Open |

### 3.5 WP-9.2 — the release checklist

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R22 | The checklist shall run as one offline command over committed evidence, write a machine-readable checklist record with one item per requirement, and fail closed: a missing or failed item exits non-zero, an item may be `not_applicable` only with a recorded reason, and two runs on the same inputs shall produce identical output. | unit `checklist_fails_closed`; unit `checklist_is_deterministic`; unit `not_applicable_requires_a_reason` | Implemented (WP-9.2) |
| SPEC-0015-R23 | The checklist shall require, for every budget in methodology §5 that applies to the shipped configuration (S1–S6, I1–I5, R1–R6, D1, D2 — measured and owned by **SPEC-0013-R6/R28** and only read here — and O*/V* only when the matching pack ships), a committed report on the tag's lineage whose recorded configuration hash equals the `config_hash` of the build entry whose platform the report names and whose hardware tier is labelled; it shall mark an item `provisional` when the budget is not yet locked and shall never omit it, and it shall report a budget miss as `fail` with the measured value and the threshold rather than omitting it. | unit `checklist_blocks_on_missing_or_stale_budget_report`; unit `checklist_reports_a_budget_miss_as_a_miss`; unit `checklist_marks_provisional_budgets_without_omitting_them`; unit `checklist_reads_d2_from_the_provisioning_report`; unit `checklist_requires_a_tier_label` | Implemented (WP-9.2) |
| SPEC-0015-R24 | The checklist shall require a recorded decision for each quality gate that applies (Q1–Q7, Q8 only with the visual pack) with the methodology's decision rule, a linked committed report, and the Q2 bound of no language slice or category regressing by more than 2.0 nDCG@10 points; a gate without a report or an ADR shall fail, and no claim shall be made that a report inside its confidence interval does not support. | unit `checklist_requires_each_quality_gate_decision`; unit `checklist_blocks_on_missing_quality_report`; unit `release_notes_claims_match_reports` | Implemented (WP-9.2) |
| SPEC-0015-R25 | The checklist shall require that every shipped dependency and every advertised asset passes ADR-0022 — or is `review_required` and passes only through SPEC-0013-R25's explicit review flag recorded in the release record, never silently — that the third-party notices document covers both sets and is deterministic (SPEC-0013-R26), and that `cargo deny check` is green at the tag; the notices document shall be committed as `releases/<version>/notices.md` and carried in the installed payload (R2), and a forbidden license, an unknown license, or a missing notice shall fail the release. | unit `checklist_blocks_on_forbidden_or_missing_notice`; unit `review_required_asset_passes_only_with_the_recorded_flag`; integration `cargo_deny_licenses_green_at_tag` | Implemented (WP-9.2) |
| SPEC-0015-R26 | The checklist shall require that no unignored advisory affects a shipped Rust crate, that every `deny.toml` ignore has a recorded justification and expiry, and that each **bundled or advertised** native runtime has a recorded review naming its upstream version, review date, and open advisories with a mitigation — PDFium as bundled in the installer, and ONNX Runtime plus any execution-provider library as provisioned assets named by the SPEC-0013 channel manifest rather than by this record — and an unmitigated critical or high advisory shall fail the release. A release shall refuse an ignore whose last day is over, while the CI of each commit only asks that each one has a reason and a last day. | unit `checklist_blocks_on_open_advisory`; unit `native_runtime_review_is_required`; unit `advertised_provisioned_runtime_is_reviewed`; integration `deny_ignores_have_justification_and_expiry` | Implemented (WP-9.2) |
| SPEC-0015-R27 | The release notes shall exist in English and Portuguese, state the version, the supported systems, the signature status of each artifact, and that no account, key, telemetry, or document upload is involved, and shall make no performance or quality claim that does not link a committed report; a missing locale or an unbacked claim shall fail the release. | unit `notes_exist_in_both_locales`; unit `notes_reject_unbacked_claims`; unit `notes_state_privacy_and_signature_status` | Implemented (WP-9.2) |
| SPEC-0015-R28 | The checklist shall require that every artifact named in the record exists with its recorded bytes and digest, that provenance is complete (R10), and that a rebuild comparison exists (R35); a missing artifact, an incomplete provenance block, an undeclared unsigned artifact, or an undeclared rebuild difference shall fail the release. | unit `checklist_blocks_on_missing_artifact_or_provenance`; unit `checklist_blocks_on_undeclared_signature_or_rebuild_state` | Implemented (WP-9.2) |
| SPEC-0015-R29 | The checklist shall verify the asset manifest of the release offline, by invoking the non-shipping `seeky-provision` release-trust helper (§4.9) with the committed manifest file, before reading any other manifest field. The helper reports whether those bytes equal the manifest compiled into the build. The Python release tool shall not carry its own copy of the embedded manifest or of the comparison. The checklist shall fail on a `rejected` verdict, a channel mismatch, or a `minimum_app_version` above the release (R18). | unit `checklist_fails_on_a_manifest_the_helper_rejects`; unit `checklist_blocks_on_manifest_version_or_channel_mismatch`; integration `checklist_verifies_manifest_through_the_release_trust_helper`; integration (Rust) `committed_manifest_is_compared_with_the_embedded_one`; inspection `python_release_tool_has_no_manifest_copy` | Open (v0.5, ADR-0042) |
| SPEC-0015-R30 | Before an installer can be downloaded, the release workflow shall scan the program and its pages for an enabled development override and for any telemetry, analytics, crash-upload, or update endpoint, and every address in them shall be on a reviewed list. It shall scan Seeky's own files in the installer (not PDFium, and not what the packer adds) for secret patterns (private-key blocks, tokens, CI credential names). A `.env` file is refused like every unexpected file (R2). The checklist shall scan the record and the notes for secrets, personal identifiers, and host paths. Any hit shall fail the release. | unit `secret_and_privacy_scan_blocks_release`; integration `built_artifact_has_no_telemetry_or_update_endpoint`; integration `dev_overrides_absent_from_release`; integration `no_installer_leaves_the_builder_unseen` | Implemented (WP-9.2) |
| SPEC-0015-R31 | The release shall commit `release.json`, `checklist.json`, `SHA256SUMS`, `asset-trust.json`, `notices.md`, and both locale notes files under `releases/<version>/`, with the checklist, asset trust, notices, and both notes files linked by digest from the record, and a published artifact shall be immutable: an artifact whose bytes differ from the record shall never be re-uploaded under an existing version, and a correction shall be a new version. | unit `release_record_links_record_files_by_digest` (covers every recorded file, both note locales included); unit `notes_digest_mismatch_fails_the_release`; inspection `published_artifacts_are_never_overwritten` | Open (v0.5: `asset-trust.json` replaces `trusted-keys.json`) |
| SPEC-0015-R32 | The release tool shall express every failure as a typed code with a one-line actionable message, exit non-zero, never panic on malformed JSON, checksum, or archive input, and never print a host path, user name, or document content. | unit `release_errors_are_typed_and_path_free`; unit `release_tool_never_panics_on_malformed_input` | Implemented (WP-9.2) |
| SPEC-0015-R33 | Pushing a `v<major>.<minor>.<patch>` tag shall build and publish the application release without a manual publication step: the tag workflow shall verify the tag and the version sources, require green CI at that commit, build the §4.1 matrix, create a draft release, upload exactly the built installers and `SHA256SUMS`, re-download and re-hash every asset, and publish only after every check passes. It shall fail closed, shall never overwrite an existing public release, shall publish neither a version older than a public one nor a tag that was moved after the build began, shall give build jobs read-only tokens, and shall leave `contents: write` to the publish job only; a manual `gh release create` remains supported, and its site update is rendered by dispatching the `Update site for release` workflow with the tag (ADR-0074). The completed tag-triggered Release run triggers that workflow through `workflow_run`; the Release workflow does not call it directly. The workflow can also be started by hand without a tag. That is a trial: it shall build and check the same files, needs no green CI, need not be on `main`, and shall publish nothing. Only a tag shall be published. | integration `tag_push_publishes_verified_artifacts`; integration `release_workflow_fails_closed`; integration `build_jobs_have_read_only_tokens`; integration `a_trial_needs_no_tag_and_only_a_tag_can_be_published`; integration `a_trial_gathers_the_files_and_publishes_nothing`; `[human]` §6.4 item 4 | Implemented (v0.7.2) |
| SPEC-0015-R34 | A release shall require green CI at the release commit — formatting, clippy with and without `hw-tests`, hardware-free tests, `cargo deny`, the frontend build, locale parity, and the smoke gate (SPEC-0003-R29–R31) — and the pinned builder image label shall be recorded, so a release is never cut from a tree that a PR check rejected. The tag workflow shall query CI for the tagged commit and fail before building when no successful run exists. Green means a successful run of both `ci.yml` and `smoke-gate.yml` for the release commit itself. A run started by a push or by hand shall count; the run of a pull request shall not count, because it passes over the tests and can come from a copy of the repository. A run of the smoke gate that has nothing to compare with shall fail. The builder images shall be fixed (`windows-2025` and `ubuntu-24.04`), never a `latest` label, and the release notes shall name each image and its version. | integration `release_requires_green_ci_at_tag`; integration `builder_images_are_pinned_and_recorded`; integration `tag_workflow_blocks_on_red_ci`; integration `smoke_gate_fails_when_the_comparison_fails` | Implemented (WP-9.2) |

## 4. Interfaces

Nothing here changes a `seeky-*` shipped public type, a shell command name, or a
payload shape ([SPEC-0002](SPEC-0002-engine-api.md) R5, §9.5.9). The release
tooling is offline, lives in `tools/seeky-release/` with stdlib Python 3.12 and
no third-party dependency (like [`tools/plan-status`](../../tools/plan-status/README.md)),
is never a workspace member, and is never shipped. It is internal tooling in the
[ADR-0008](../adr/0008-no-sidecar-no-http-api.md) sense, exactly like
`tools/seeky-bench`: never a product CLI and never an HTTP service. A Rust
workspace member was rejected for 1.0 because it would add root `Cargo.toml`,
`deny.toml`, and `SPEC-0001` churn for a tool that only reads files and hashes
bytes.

The one Rust interface this spec adds (§4.9) is the reverse arrangement: a
**dev-only `cargo` example** in `seeky-provision` plus two additive library
items it calls, so the Python tool never guesses the compile-time manifest
the build embeds. Examples are built by `cargo test` but are not
installed by any bundler, so the helper ships in nothing and is not a product
CLI (ADR-0008). The addition changes no existing shape; if WP-6.1 does not
already expose the embedded-manifest report, WP-9.1 adds it in the same PR and records the
addition in the decision log (§7 Q11).

### 4.1 Installer matrix (normative)

| OS | Arch | Formats | Target triple | Signature (default) | Minimum OS (declared, R6) | Runtime dependency not bundled |
|---|---|---|---|---|---|---|
| Windows | x86_64 | MSI (WiX), NSIS `.exe` | `x86_64-pc-windows-msvc` | declared unsigned (R14) | Windows 10 1809 (10.0.17763) | WebView2 Evergreen |
| Linux | x86_64 | AppImage, `.deb`, `.rpm` | `x86_64-unknown-linux-gnu` | declared unsigned (R14) | Ubuntu 24.04, glibc 2.39 | WebKitGTK 4.1 and GTK 3 (the AppImage contains them, ADR-0062) |

The minimum-OS column is the declared support floor, not a verified one: 1.0
ships without a clean-machine check, so the record marks every platform
`declared, unverified`, and a later user report becomes a documentation and
record correction rather than a release failure. Linux starts at Ubuntu 24.04
(glibc 2.39) because the release build runs on that image (ADR-0063); Ubuntu
22.04 is not supported in 1.0. macOS is not part of the public release matrix:
local builds remain possible, but no DMG is built or published. Windows ARM64
is absent for the same reason: it was never built or verified for 1.0, and
re-adding either needs its own verification plan and spec amendment.

### 4.2 Release record (`releases/<version>/release.json`)

```json
{
  "schema": 1,
  "product": "seeky",
  "version": "1.0.0",
  "channel": "stable",
  "tag": "v1.0.0",
  "commit": "<40 lowercase hex>",
  "notes": {
    "en": { "file": "notes.en.md", "sha256": "<64 lowercase hex>" },
    "pt": { "file": "notes.pt.md", "sha256": "<64 lowercase hex>" }
  },
  "notices": { "file": "notices.md", "sha256": "<64 hex>" },
  "builds": [
    {
      "id": "windows-x86_64",
      "os": "windows", "arch": "x86_64", "target": "x86_64-pc-windows-msvc",
      "toolchain": { "rust": "1.90.0", "node": "22.14.0", "npm": "10.9.2", "python": "3.12.9" },
      "lockfiles": { "cargo": "<64 hex>", "npm": "<64 hex>" },
      "builder": { "workflow": ".github/workflows/release.yml", "run": "<run id>", "image": "<pinned image label>" },
      "command": "npm run tauri build -- --bundles msi,nsis",
      "config_hash": "<64 hex>",
      "reproducibility": { "status": "reproduced", "reference_run": "<run id>", "differences": [] }
    },
    {
      "id": "linux-x86_64",
      "os": "linux", "arch": "x86_64", "target": "x86_64-unknown-linux-gnu",
      "toolchain": { "rust": "1.90.0", "node": "22.14.0", "npm": "10.9.2", "python": "3.12.9" },
      "lockfiles": { "cargo": "<64 hex>", "npm": "<64 hex>" },
      "builder": { "workflow": ".github/workflows/release.yml", "run": "<run id>", "image": "<pinned image label>" },
      "command": "npm run tauri build -- --bundles appimage,deb,rpm",
      "config_hash": "<64 hex>",
      "reproducibility": { "status": "reproduced", "reference_run": "<run id>", "differences": [] }
    }
  ],
  "asset_trust": {
    "channel": "stable",
    "manifest_id": "stable-2026.12.01",
    "manifest_sha256": "<64 hex, the manifest embedded in the build>",
    "asset_release": "assets-stable-2026.12.01",
    "asset_trust_sha256": "<64 hex, the committed asset-trust.json>",
    "minimum_app_version": "0.6.0"
  },
  "artifacts": [
    {
      "os": "windows", "arch": "x86_64", "format": "nsis",
      "build": "windows-x86_64",
      "file": "Seeky_1.0.0_x64-setup.exe",
      "bytes": 21495808,
      "sha256": "<64 lowercase hex>",
      "minimum_os": "10.0.17763",
      "runtime_deps": ["webview2-evergreen"],
      "signature": { "state": "unsigned", "reason": "1.0 ships declared unsigned; no certificate is required (R14, ADR-0062)" },
      "bundled": [ { "name": "pdfium", "version": "chromium/8179", "sha256": "<64 hex>" } ]
    },
    {
      "os": "linux", "arch": "x86_64", "format": "deb",
      "build": "linux-x86_64",
      "file": "seeky_1.0.0_amd64.deb",
      "bytes": 19822112,
      "sha256": "<64 lowercase hex>",
      "minimum_os": "ubuntu-24.04",
      "runtime_deps": ["libwebkit2gtk-4.1-0", "libgtk-3-0"],
      "signature": { "state": "unsigned", "reason": "no Linux signing key in 1.0 (Q4)" },
      "bundled": [ { "name": "pdfium", "version": "chromium/8179", "sha256": "<64 hex>" } ]
    }
  ],
  "opt_in_packs": [],
  "checklist": { "file": "checklist.json", "sha256": "<64 hex>" }
}
```

Rules:

- `commit` is the full 40-character commit the tagged tree resolved to; `tag`
  must be `v<version>` (R8).
- `builds` is sorted by `id`, one entry per (OS, architecture) build of §4.1;
  `artifacts` is sorted by `os`, then `arch`, then `format`, and every artifact
  names its producing build in `build`. A build with no artifact, or an artifact
  whose `build` does not exist, is a record error (R10). The record is canonical
  so two runs produce identical bytes (R7, R22).
- `config_hash` is the SHA-256 of the canonical evaluation configuration
  snapshot that `seeky-bench` records for the release configuration at the
  release commit (SPEC-0003 §4.9 and R16, SPEC-0002 §9.4). It is not a lockfile hash and
  not an installer digest, and every `builds[]` entry carries the same value
  unless a spec change introduces platform-dependent defaults (R10, R23).
- `runtime_deps` names the OS components the artifact needs but does not
  contain (R6).
- `signature.state` ∈ `signed | unsigned`; `signed` requires `kind`
  (`authenticode | apple-developer-id`), `identity` (the public signer name, not
  a secret), and `timestamped`; `unsigned` requires `reason` (R14).
- `bundled` lists every native component inside the installer with the version
  and digest that the CVE review (R26) refers to; provisioned runtimes
  (ONNX Runtime, execution providers) are reviewed from the SPEC-0013 manifest
  and are never listed here (R26).
- `asset_trust.manifest_sha256` comes from the build-emitted `asset-trust.json`
  (§4.9), and `asset_trust.asset_trust_sha256` is that committed file's digest.
  The checklist fails if the record, the file, or the committed manifest
  disagree (R17, R31).
- `notes` maps each required locale (`en`, `pt`) to `{ "file", "sha256" }`; the
  checklist fails if a locale is missing, a file is absent, or a digest differs
  from the committed file (R7, R27, R31).
- `notices` is the third-party notices document (R25), hashed like any other
  recorded file.
- `reproducibility.status` ∈ `reproduced | declared_differences | not_run` and
  lives inside each `builds[]` entry; `not_run` fails the checklist, and
  `declared_differences` requires one entry per differing artifact plus the
  decision-log ID (R11).
- `opt_in_packs` lists OCR or visual pack assets a release *advertises* (never
  bundles) with the gates that apply (R21).
- No absolute path, user name, host name, or machine identifier appears in any
  string field (R7, R30); `builder.image` is a public runner label.

### 4.3 `SHA256SUMS`

```text
<64 lowercase hex>  Seeky_1.0.0_x64-setup.exe
<64 lowercase hex>  Seeky_1.0.0_x64_en-US.msi
<64 lowercase hex>  Seeky_1.0.0_amd64.AppImage
<64 lowercase hex>  Seeky_1.0.0_amd64.deb
<64 lowercase hex>  Seeky-1.0.0-1.x86_64.rpm
```

Two spaces between digest and file name, LF line endings, one line per artifact,
sorted by file name, no directory component, no `*` binary marker, no comment
line. The release tool emits this file itself (R9); a platform `sha256sum` would
write `*` for binary input, so regenerating it with the OS tool is forbidden. The
file is a convenience for humans and mirrors. It is **not** a trust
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
    { "id": "budget.D2", "status": "fail", "evidence": ["docs/benchmarks/results/2026-11-28-embedding-bakeoff/stage-b.md"], "measured": "<exact bytes from the SPEC-0013 D2 report> / 250000000 bytes" },
    { "id": "quality.Q2", "status": "pass", "evidence": ["docs/benchmarks/results/2026-11-29-ranking-bakeoff/report.md"] },
    { "id": "pack.ocr", "status": "not_applicable", "reason": "OCR pack not shipped in 1.0" }
  ],
  "result": "fail"
}
```

Item IDs are stable (`budget.<gate>`, `quality.<gate>`, `license`, `advisories`,
`notes`, `artifacts`, `manifest`, `secrets`, `privacy`, `ci`, `rebuild`,
`pack.<name>`). `budget.D1` is this spec's; `budget.D2` reads SPEC-0013's
provisioning report and is never recomputed here; `manifest` is **compatibility
only** (embedded digest, channel, minimum app version) and does not carry a
budget. The example above shows the fail path — `budget.D2` is missed today per
SPEC-0013 §6.2 — because `result` is `pass` only when no item is `fail`; a
releasable record has none. `status` ∈ `pass | fail | provisional |
not_applicable`; `provisional` marks a budget the methodology has not locked yet
and still carries its measured value (R23); every `not_applicable` carries a
`reason` (R22). `generated_at_unix_s` is the only wall-clock value and it lives
in the checklist record, never in an artifact.

### 4.5 `tools/seeky-release` surface

```text
python tools/seeky-release/seeky_release.py record   --version <v> --out releases/<v> --artifacts <dir> --trust releases/<v>/asset-trust.json
python tools/seeky-release/seeky_release.py check    --version <v> --manifest crates/seeky-provision/manifests/<channel>.json --report <checklist.json>
python tools/seeky-release/seeky_release.py rebuild  --version <v> --first <dir> --second <dir>
```

- `record` reads the built artifacts, the bundle configuration, the workspace
  version, and the build-emitted `asset-trust.json`; it writes `release.json`
  and `SHA256SUMS`.
- `check` evaluates every R22–R30 item over committed evidence and writes the
  checklist record; it never writes to the network and never uploads. For the
  `manifest` item it shells out to the release-trust helper (§4.9) and never
  compares the manifest itself (R29).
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
| `E_MANIFEST_MISMATCH` | the committed manifest differs from the one embedded in the build | rebuild from the tagged commit |
| `E_SIGNATURE_UNDECLARED` | an artifact's signature state is unknown or absent | declare it, or sign it |
| `E_NOT_REPRODUCIBLE` | an undeclared rebuild difference | declare it with its cause or fix determinism |
| `E_SECRET_PATTERN` | a secret pattern, endpoint, or identifier was found | remove it; rotate the secret if it was real |
| `E_TOOLCHAIN_MISMATCH` | the builder toolchain differs from the record | rebuild in the pinned image |
| `E_DIRTY_TREE` | uncommitted changes at release time | commit or discard them |
| `E_IO` | an input could not be read | check the path and permissions |
| `E_HELPER_UNAVAILABLE` | the release-trust helper (§4.9) is missing or exits non-zero | build `seeky-provision` in the pinned image and retry |
| `E_MANIFEST_REJECTED` | the helper rejects the manifest | fix the manifest and rebuild; never bypass |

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
- set the `.deb` and `.rpm` dependency lists to the runtime dependencies of
  §4.1 (R6);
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
    asset-trust.json      build-emitted, schema 2 (§4.9)
tools/seeky-release/
  seeky_release.py
  tests/
crates/seeky-provision/
  examples/release_trust.rs   dev-only helper, never shipped (§4.9)
  src/trust_report.rs         additive report + verify entry points (§4.9)
  tests/release_trust.rs      Rust tests for both
```

The artifacts themselves are never committed; they live on the release page the
maintainer publishes (§6.4). `releases/<version>/` is the immutable record of
what was published and what proved it.

### 4.8 Configuration keys (defaults; each has an owner)

| Key | Default | Owner |
|---|---|---|
| `release.channel` | `stable` | WP-9.1 |
| `release.signature_policy` | `declared` (each artifact states signed or unsigned with a reason) | WP-9.1 |
| `release.installer_budget_bytes` | `200000000` (D1, decimal; ADR-0062) | WP-9.1 |
| `release.evidence_tiers` | `["T1", "T1-emulated"]`, each report labelled | WP-9.2 |
| `release.rebuild_mode` | `same_image` (two builds, one pinned image; not used until R35) | WP-9.1 |
| `release.notarize_macos` | `false`; unused (macOS is not in the public matrix), kept for a future macOS release | WP-9.1 |
| `release.required_locales` | `["en", "pt"]` | WP-9.2 |
| `release.asset_trust_file` | `releases/<version>/asset-trust.json`, build-emitted, never hand-edited | WP-9.1 |

### 4.9 Release-trust helper (non-shipping)

The Python tool cannot read a compile-time constant, so the build and the
checklist share one small Rust interface instead of a second copy of the
embedded manifest:

```text
cargo run -p seeky-provision --example release_trust --offline -- manifest
cargo run -p seeky-provision --example release_trust --offline -- verify <manifest.json>
```

- `manifest` prints, as canonical JSON with `"schema": 2`, the channel,
  `manifest_id`, `minimum_app_version`, and SHA-256 of the manifest the build
  embeds (SPEC-0013-R2). It reads no file, needs no secret, and makes no
  runtime fetch.
- `verify` compares the given manifest bytes with the embedded bytes and prints
  `{"verdict":"accepted"|"rejected","reason":"<code>"}`.
- The build job runs `manifest` into `releases/<version>/asset-trust.json`. The
  record copies it, and the checklist runs `verify` on the committed manifest
  (R17, R29).
- Both entry points are **additive** `pub` items in a `release_tool` module of
  `seeky-provision`, with a doc comment saying they exist for release checks; the
  client never calls them, they add no dependency, and they change no existing
  shape or behavior. The example is compiled by `cargo test` but is not
  installed by any bundler; the Tauri bundle includes only the app binary, so
  neither is shipped and neither is a product CLI (ADR-0008).
- If WP-6.1 already exposes an equivalent report, WP-9.1 uses it and adds only
  the example; if not, WP-9.1 adds the two items and the decision log records
  it (§7 Q11). The helper is never invoked by the application at runtime.

## 5. Behavior details

### 5.1 Release sequence

1. **Freeze.** The tree is clean, CI is green at the commit, the version is
   bumped in the single source, and the release config and lockfiles are
   committed (R8, R34).
2. **Build.** One pinned builder image per build entry (OS/architecture), from
   the recorded target list, with `SOURCE_DATE_EPOCH` set from the commit time;
   the job also runs the release-trust helper's `manifest` mode into
   `asset-trust.json` (R10, R11, R17). A second build of the same commit for a
   rebuild comparison is not done yet (R35).
3. **Declare the signature state.** 1.0 has no signing job: every artifact is
   recorded as `unsigned` with a reason, and the notes say so (R12–R16). If a
   maintainer later supplies a certificate, the signing job runs in CI with
   those secrets, signs and timestamps on Windows, and writes the state into
   the record; no other step changes.
4. **Assemble.** `record` recomputes every digest, writes `release.json` and
   `SHA256SUMS`, and refuses an artifact outside the matrix, an artifact without
   a build entry, an unknown signature state, or a dirty tree (R1, R7, R9, R10,
   R14).
5. **Verify.** `check` evaluates every item over committed evidence, invokes the
   helper's `verify` mode for the committed manifest, writes
   `checklist.json`, and exits non-zero on any failure (R22–R30).
6. **Commit the record.** `releases/<version>/` is committed and pushed with the
   tag; the record references the checklist, asset trust, notices, and notes by
   digest (R31).
7. **Publish.** The asset release `assets-<manifest_id>` that the build embeds
   is already published (R18). For an application release, a `v<version>` tag
   publishes automatically after the checks (R33). A manual application release
   remains a maintainer action: the maintainer creates the release, uploads
   exactly the artifacts in the record, and re-downloads, re-hashes, and
   verifies the signature of each one (§6.4). A manual application release's
   site update is rendered by dispatching the site workflow with the tag
   (ADR-0074).

### 5.2 Trust boundary (normative)

```text
ASSET CHAIN (client-enforced, SPEC-0013)
  committed manifest.json --compiled into the build--> the only manifest the
    client trusts; nothing is fetched at runtime (ADR-0042)
  each asset file <source>/<sha256> --SHA-256 pinned by that manifest-->
    verified before install
  installer signature is NOT part of this chain and grants no asset trust

INSTALLER CHAIN (OS-enforced, this spec)
  installer --Authenticode / Developer ID + notarization--> OS verifies at
    install/first-run; 1.0 declares every artifact unsigned instead
  SHA256SUMS + release.json --human/website mirror--> integrity convenience,
    not an authenticity root
```

Consequences, stated so an implementer cannot invert them:

- The client never reads `release.json`, never fetches an update, and never
  treats an installer signature, certificate, or public key as asset trust
  (R12, R20).
- The release record *names* the embedded manifest digest for traceability, but
  the authority remains the compiled constant (R17).
- A signed installer does not make its bundled PDFium trusted at runtime: the
  runtime library is loaded only from the app directory by absolute path
  (SPEC-0013-R24), and assets keep their own hash rules.
- Changing or revoking an asset is an app update that embeds a new manifest. Its
  asset release ships **before** the app (R18).

### 5.3 Reproducibility

- Deterministic inputs: pinned toolchain files, committed lockfiles, a pinned
  builder image, a fixed bundle target list, and `SOURCE_DATE_EPOCH`.
- In the program (R11): the folders of the builder are replaced by `/src` and
  `/cargo` (`--remap-path-prefix`), and on Windows the linker writes a number
  made from the content in place of the time (`/Brepro`). The release workflow
  checks in each installer that no folder of the builder and no time of the
  build is in the program.
- What the packers add, as seen in a trial on 2026-12-26 (R2). The Windows setup
  brings its own small libraries, its uninstaller, and a picture. The `.deb` and
  the `.rpm` bring a library of Tauri that plays media, which Seeky does not turn
  on. The AppImage brings WebKitGTK and GTK of the builder with all that they
  need, about 110 packages of Ubuntu (ADR-0062). There the release accepts
  libraries, their data, and their license texts by kind and place, not by name.
  It refuses what Seeky downloads itself, such as the ONNX Runtime, there too.
- The packers write dates: in the MSI, the Windows setup, the `.deb`, and the
  `.rpm` the files have the time of the build. In the AppImage no date is later
  than the commit.
- Not done yet (R35): a release builds each installer once, and nobody compares
  two builds. When R35 is done, two builds of one commit in one image must
  match for every artifact the build entry produced; a difference is either
  fixed or declared with its cause and a decision-log entry, and a declared
  difference is a **reported** reproducibility failure, not a pass.
- Not done yet (R35): reproducibility is to be verified per build entry and per
  artifact, never inferred from one platform to another: the Windows and Linux
  bundlers are different programs.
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
| Windows MSI/NSIS | unsigned, declared (R14) | the digest, and that no OS signature exists |
| Linux AppImage/`.deb`/`.rpm` | unsigned, declared (R14) | the digest, and that no OS signature exists |
| Any artifact that is ever signed | `signed` with kind, identity, timestamp | the publisher, and that the OS verified it |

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
| the committed manifest differs from the embedded one | `E_MANIFEST_MISMATCH` | rebuild from the tagged commit |
| a rebuild differs without a declaration | `E_NOT_REPRODUCIBLE` | fix determinism or declare the cause |
| a secret, endpoint, or identifier is present | `E_SECRET_PATTERN` | remove it and rotate the secret if real |
| the helper is missing or fails | `E_HELPER_UNAVAILABLE` | build `seeky-provision` in the pinned image |
| the helper rejects the manifest | `E_MANIFEST_REJECTED` | fix the manifest and rebuild; never bypass |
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

This spec owns the *procedure* the maintainer follows **if a certificate is
ever supplied**; the actions themselves are `[human]` (§6.4) and no agent
performs, automates, or witnesses a secret. It is not a 1.0 requirement: 1.0
ships unsigned, and §6.4 lists no certificate or notarization step.

- **No asset-manifest key** (ADR-0042). Asset trust is the manifest compiled
  into the build. The asset publish job uses only its own GitHub token, scoped
  to that job (SPEC-0013-R4).
- **Installer certificate (Authenticode / Developer ID).** Acquired by the
  maintainer from a CA, stored in the maintainer's secret store or CI secrets
  scoped to the signing job only, never in the repository, the build job, or an
  artifact (R13, R15). The 60-day warning and the expiry failure are the
  checklist rule of R16, implemented by the release tool, not a separate note
  here; replacement is a new release, never a re-upload (R31).
- **Timestamp and notarization credentials.** If a certificate is supplied,
  time-stamping uses the CA's timestamp authority and notarization uses the
  Apple credentials the maintainer provides. Both are recorded per artifact
  (R16); in 1.0 they are recorded as absent.
- **Separation.** The release write token and the installer secrets are never
  combined in one job or one secret scope (R15), so losing one never grants the
  other.

## 6. Acceptance

### 6.1 Tests

Written before implementation and runnable offline. `unit` tests are
`python -m unittest discover -s tools/seeky-release/tests` over temporary
directories and synthetic fixtures (a fake artifact directory, a fake report
set, a fake signature state, a two-build pair, and a stub release-trust helper
that returns a canned verdict); the Rust rows are
`cargo test -p seeky-provision --test release_trust` (hardware-free, no network);
`integration` tests run the scripts of the release workflow with made-up
installers and a made-up GitHub. In a release the same scripts check the real
installers, on the machine that built them, and never install them. No test needs
the network, a model, a certificate, or a physical machine.

| Test | Kind | Verifies |
|---|---|---|
| `release_artifacts_match_the_matrix` | integration | R1 |
| `bundle_targets_are_explicit_per_platform` | unit | R1, R20 |
| `installer_contains_no_model_weights_or_ir` | integration | R2 |
| `installer_excludes_development_tooling` | integration | R2 |
| `shipped_build_has_no_test_or_challenger_features` | unit | R2 |
| `bundle_resources_list_only_shipping_files` | unit | R2 |
| `no_installer_leaves_the_builder_unseen` | integration | R2, R30 |
| `installer_has_no_download_step` | unit | R3 |
| `first_launch_only_requests_the_provisioning_channel` | inspection | R3 |
| `installer_writes_only_install_dir_and_uninstall_records` | inspection | R4 |
| `user_data_paths_come_from_the_shell_data_dir` | inspection | R4 |
| `installer_size_gate_reports_exact_bytes` | unit | R5 |
| `installer_budget_uses_the_release_key` | unit | R5 |
| `deb_declares_webkit_and_gtk_dependencies` | integration | R6 |
| `rpm_declares_webkit_and_gtk_dependencies` | integration | R6 |
| `release_record_declares_minimum_os_and_runtime_deps` | unit | R6 |
| `release_notes_state_system_requirements` | unit | R6 |
| `release_record_roundtrips` | unit | R7 |
| `release_record_rejects_unknown_fields` | unit | R7 |
| `release_record_requires_both_note_locales_with_digests` | unit | R7 |
| `release_record_omits_host_paths_and_identifiers` | unit | R7, R30 |
| `version_sources_agree` | unit | R8 |
| `release_requires_clean_tree_and_matching_tag` | unit | R8 |
| `release_rejects_a_version_that_does_not_increase` | unit | R8 |
| `digest_mismatch_fails_the_release` | unit | R9 |
| `sha256sums_is_sorted_and_path_free` | unit | R9 |
| `sha256sums_is_emitted_by_the_release_tool` | unit | R9 |
| `builds_cover_every_target_and_every_artifact` | unit | R10 |
| `provenance_fields_are_complete` | unit | R10 |
| `provenance_omits_personal_identifiers` | unit | R10, R30 |
| `config_hash_is_the_evaluation_snapshot_digest` | unit | R10 |
| `build_config_hashes_agree` | unit | R10 |
| `rebuild_comparison_classifies_identical_and_differs` | unit | R35 |
| `undeclared_rebuild_difference_fails` | unit | R35 |
| `reproducibility_is_recorded_per_build` | unit | R35 |
| `artifacts_contain_no_build_paths_or_wall_clock_timestamps` | integration | R11 |
| `release_workflow_builds_twice_for_comparison` | inspection | R35 |
| `installer_and_asset_signatures_are_distinct` | integration | R12, R19 |
| `release_record_separates_artifact_signature_from_asset_trust` | unit | R12 |
| `no_signing_material_in_repository_or_artifacts` | inspection (CI scan) | R13 |
| `signing_job_uses_only_ci_secrets` | inspection | R13, R15 |
| `no_key_or_certificate_generation_step` | inspection | R13 |
| `signature_state_must_be_declared` | unit | R14 |
| `unsigned_artifact_requires_a_reason` | unit | R14 |
| `unknown_signature_state_fails` | unit | R14 |
| `release_notes_state_signature_status` | unit | R14 |
| `build_jobs_have_no_publish_or_signing_secrets` | inspection | R15 |
| `no_job_holds_both_secret_classes` | inspection | R15 |
| `notarization_and_timestamp_are_recorded_not_assumed` | unit | R16 |
| `signature_certificate_expiry_is_recorded_and_current` | unit | R16 |
| `certificate_expiry_within_sixty_days_warns` | unit | R16 |
| `record_asset_trust_matches_the_build_artifact` | unit | R17 |
| `embedded_manifest_digest_equals_the_committed_file` | unit | R17 |
| `asset_trust_matches_the_build_artifact` | integration | R17 |
| `release_trust_reports_the_embedded_manifest` | integration (Rust) | R17 |
| `asset_trust_is_compile_time` | inspection | R17 |
| `manifest_minimum_app_version_not_above_release` | unit | R18 |
| `app_release_follows_its_asset_release` | inspection | R18 |
| `manifest_container_and_trust_unchanged` | inspection | R19 |
| `no_updater_plugin_or_endpoint` | unit | R20 |
| `built_artifact_has_no_update_or_release_manifest_fetch` | integration | R20, R30 |
| `opt_in_packs_are_listed_separately` | unit | R21 |
| `ocr_pack_is_not_counted_in_d1_or_d2_but_keeps_o3` | unit | R21 |
| `installer_contains_no_pack_assets` | inspection | R21 |
| `checklist_fails_closed` | unit | R22 |
| `checklist_is_deterministic` | unit | R22 |
| `not_applicable_requires_a_reason` | unit | R22 |
| `checklist_blocks_on_missing_or_stale_budget_report` | unit | R23 |
| `checklist_reports_a_budget_miss_as_a_miss` | unit | R23 |
| `checklist_marks_provisional_budgets_without_omitting_them` | unit | R23 |
| `checklist_reads_d2_from_the_provisioning_report` | unit | R23 |
| `checklist_requires_a_tier_label` | unit | R23 |
| `checklist_requires_each_quality_gate_decision` | unit | R24 |
| `checklist_blocks_on_missing_quality_report` | unit | R24 |
| `release_notes_claims_match_reports` | unit | R24, R27 |
| `checklist_blocks_on_forbidden_or_missing_notice` | unit | R25 |
| `review_required_asset_passes_only_with_the_recorded_flag` | unit | R25 |
| `cargo_deny_licenses_green_at_tag` | integration | R25 |
| `checklist_blocks_on_open_advisory` | unit | R26 |
| `native_runtime_review_is_required` | unit | R26 |
| `advertised_provisioned_runtime_is_reviewed` | unit | R26 |
| `deny_ignores_have_justification_and_expiry` | integration | R26 |
| `notes_exist_in_both_locales` | unit | R27 |
| `notes_reject_unbacked_claims` | unit | R27 |
| `notes_state_privacy_and_signature_status` | unit | R27 |
| `checklist_blocks_on_missing_artifact_or_provenance` | unit | R28 |
| `checklist_blocks_on_undeclared_signature_or_rebuild_state` | unit | R28 |
| `checklist_fails_on_a_manifest_the_helper_rejects` | unit | R29 |
| `checklist_blocks_on_manifest_version_or_channel_mismatch` | unit | R29 |
| `checklist_verifies_manifest_through_the_release_trust_helper` | integration | R29 |
| `committed_manifest_is_compared_with_the_embedded_one` | integration (Rust) | R29 |
| `python_release_tool_has_no_manifest_copy` | inspection | R29 |
| `secret_and_privacy_scan_blocks_release` | unit | R30 |
| `dev_overrides_absent_from_release` | integration | R30 |
| `release_record_links_record_files_by_digest` | unit | R31 |
| `notes_digest_mismatch_fails_the_release` | unit | R31 |
| `published_artifacts_are_never_overwritten` | inspection | R31 |
| `release_errors_are_typed_and_path_free` | unit | R32 |
| `release_tool_never_panics_on_malformed_input` | unit | R32 |
| `tag_push_publishes_verified_artifacts` | integration | R33 |
| `release_workflow_fails_closed` | integration | R33 |
| `build_jobs_have_read_only_tokens` | integration | R33 |
| `a_trial_needs_no_tag_and_only_a_tag_can_be_published` | integration | R33 |
| `a_trial_gathers_the_files_and_publishes_nothing` | integration | R33 |
| `release_requires_green_ci_at_tag` | integration | R34 |
| `builder_images_are_pinned_and_recorded` | integration | R34 |
| `tag_workflow_blocks_on_red_ci` | integration | R34 |
| `smoke_gate_fails_when_the_comparison_fails` | integration | R34 |

Fixture discipline: a synthetic artifact is a small file tree with a known
digest; a fake report set carries a config hash and a tier; a fake record is
built by the tool from synthetic inputs; the Rust helper's tests compare a
synthetic manifest compiled into a test build with altered copies of it. No fixture contains a real certificate, token, or
document, and no fixture asserts on a project key's bytes.

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| D1 (installer size) | each artifact of §4.1, measured after bundling PDFium and notices | per build platform | ≤ 200,000,000 bytes per artifact (ADR-0062) | `docs/benchmarks/results/<date>-release-d1/summary.md` (WP-9.1) |
| Rebuild equality (R35, not measured yet) | two builds of one commit in one pinned image | per build entry | byte-identical, or declared differences with causes | `releases/<version>/release.json` `builds[].reproducibility` |
| Release checklist | the release tree and its evidence | n/a | every item `pass`, `provisional` with a measured value, or `not_applicable` with a reason | `releases/<version>/checklist.json` (WP-9.2) |

**Status.** D1 was measured on 2026-11-30 for the whole matrix: Windows MSI
11,599,872 B, NSIS 8,408,055 B, macOS DMG 10,094,006 B and 10,818,142 B, and the
Linux `.deb` 12,021,262 B all passed the old 25 MB value; the AppImage measured
89,856,504 B, missed 25 MB, and passes the 200 MB value (ADR-0062). D2 is
currently missed per
[SPEC-0013 §6.2 and Q4](SPEC-0013-provisioning-and-distribution.md); the
checklist reports that miss and blocks the release (R23) — this spec does not
re-open or relax the budget.

### 6.3 Inspection

- The installer matrix is exactly §4.1: no extra format ships because a host
  happened to build it (R1).
- `tauri.conf.json` lists shipping resources only; no model, IR, corpus, tool, or
  development path (R2, R6, R20).
- The repository, workflow files, and artifacts contain no private key,
  certificate bundle with its key, or token; if an installer signature is
  supplied, the signing job reads only CI secrets; no job holds both secret
  classes (R13, R15).
- The asset trust is unchanged from SPEC-0013 §4.1/R2/R3 (R19). The manifest
  digest in the record is the build-emitted `asset-trust.json` value, the helper
  reports it from the compile-time constant, and the Python tool holds no copy
  of the manifest (R17, R29, §4.9).
- Every artifact names an existing `builds[]` entry and every build produces at
  least one artifact; every build carries the same `config_hash` (R10).
- The installer signature and the asset trust are described and stored
  separately, and no code path reads an installer signature for asset trust
  (R12, R19).
- No updater plugin, endpoint, or release-manifest fetch exists in the shipped
  build (R20).
- Optional packs are named, never bundled (R21).
- `cargo deny check` is green at the tag, with each ignore justified and dated
  (R25, R26).
- Release notes exist in `en` and `pt`, and no claim lacks a committed report
  (R24, R27).
- CI is green at the release commit and the builder image is pinned and recorded
  (R34).
- A `v<version>` tag creates a public release only after the version, CI,
  digest, and re-download checks pass; a failed check leaves the draft
  unpublished (R33).

### 6.4 Maintainer-only actions and checks `[human]`

Excluded from agent tests; recorded in the plan §16 Maintainer queue and in the
release checklist as `[human]` evidence (ADR-0029 decision 5).

1. Trigger the asset publish workflow, publish the draft `assets-<manifest_id>`
   release, and merge the manifest pull request (SPEC-0013-R32, ADR-0042). There
   is no asset-signing key to generate or hold.
2. Install with the network disabled and capture the traffic: the installer makes
   no request; the first launch makes only SPEC-0013's provisioning requests (and
   a later launch the same), with no registration or license check and nothing
   else (R3; crosses SPEC-0013-R15).
3. Confirm an upgrade keeps the index and the asset cache, and that repair by
   reinstall changes neither (R4, §5.6).
4. After the first tag-triggered release, inspect the public release page and
   the deployed site once; the workflow itself re-downloads and re-hashes every
   asset before publishing (R31, R33).

## 7. Risks and open questions

| ID | Question / risk | Owner, when | Blocking? |
|---|---|---|---|
| Q1 | **WebView2 and D1.** Windows needs the Evergreen WebView2 runtime. Bundling a fixed-version runtime is ~150 MB and cannot fit D1; the NSIS bootstrapper would need the network during install, which R3 forbids. Recommendation: declare Evergreen as an OS prerequisite (present on supported Windows 10/11 by default), fail with one actionable sentence when absent, and record any gap as a user report, since 1.0 has no clean-machine check. | WP-9.1 + maintainer, before WP-9.4 | No (recorded; R3/R6 carry the behavior) |
| Q2 | **Tauri bundler determinism.** The MSI, NSIS, AppImage, `.deb`, and `.rpm` bundlers may embed host- or time-derived bytes. 1.0 builds once, and the comparison waits for a plan of its own (R35); bit-identical output across bundler versions is not claimed. A difference that resists a fix becomes a decision-log entry, never a silent pass. | WP-9.1, first release build | No |
| Q3 | **macOS is not in the public release matrix** (v0.7, ADR-0072). Local builds remain possible but no DMG is built, signed, notarized, or published. If macOS returns, it needs its own verification plan, signing decision, and spec amendment. | maintainer | No |
| Q4 | **Linux signing.** Neither the AppImage, the `.deb`, nor the `.rpm` has an OS-level signature in 1.0. A GPG key or a repository would be a new key and a new distribution channel; recommendation: unsigned with a declared digest, revisit if a Linux repository is added. | maintainer | No |
| Q5 | **Where the release record lives.** Committed under `releases/<version>/` (digests, notes, checklist) with artifacts on the release page keeps the record auditable and the repository small. Publishing the record only on a website would make an offline audit impossible; recommendation: commit, publish a copy alongside the artifacts. | WP-9.2 + orchestrator | No |
| Q6 | **Byte convention.** D1 says "25 MB"; SPEC-0015 fixed 25,000,000 bytes, and ADR-0062 now sets D1 at 200,000,000 decimal bytes in `release.installer_budget_bytes` (§4.8). D2, O3, and V3 keep their own locked values, and every gate reads its key rather than a repeated number. | budgets ADR + WP-9.1 | No |
| Q7 | **D2 is missed today** (SPEC-0013 §6.2, Q4). The checklist will fail `budget.D2` honestly until a smaller selected model or a budgets ADR exists. This spec neither reopens nor hides it. | WP-2.6/WP-4.8 + budgets ADR | No (reported) |
| Q8 | **"Update manifest" reading.** The brief's "update/notice manifest" is satisfied by `release.json` plus `SHA256SUMS`, `notes.*`, and the notices document published with a release; the app does not consume it in 1.0. If an in-app updater is wanted, architecture §10 requires a signed-updater ADR first, and the trust boundary of §5.2 must be extended. | orchestrator + maintainer | No (resolved by R20) |
| Q9 | **Current bundle configuration disagrees with the release contract.** `apps/desktop/src-tauri/tauri.conf.json` still lists the `gety-embed-v0` OpenVINO IR as a bundle resource and duplicates `version`; SPEC-0013-R23 removes the IR in WP-6.4. The checklist item for R2 fails until that lands, which is intended. Recorded so the failure is not mistaken for a spec defect. | WP-6.4, then WP-9.1 | No |
| Q10 | **No release writes a release record yet.** The workflow of R33 builds, checks, and publishes; the record and the checklist (R7, R22–R29, R31) exist only in the release tool and its tests. The first release record is the evidence that closes them; nothing here may be marked `Verified` without it. | a plan of its own, after `2026-12-25-spec-promised-tests` | No |
| Q11 | **The release-trust helper touches a crate SPEC-0013 owns.** `seeky-provision` gains two additive items plus a dev-only example (§4.9) so the Python tool reuses the verifier and the compile-time key set instead of duplicating crypto. They change no existing shape, dependency, or client behavior, and the example ships in nothing. The implementation PR must have those paths assigned by the orchestrator, and the decision log records the addition; if WP-6.1 already exposes an equivalent report, only the example is added. | WP-9.1 + orchestrator, at implementation | No (coordination recorded) |

### 7.1 Document conflicts resolved (recorded per ADR-0029)

| ID | Conflict | Resolution |
|---|---|---|
| C1 | The brief asks for an "update manifest" published with each release, while [`architecture/distribution-and-provisioning.md`](../architecture/distribution-and-provisioning.md) §10 allows no silent self-update of the application binary without a later ADR. A Tauri updater manifest would breach that. | The release publishes a static `release.json` for humans, mirrors, and a future updater, and the app never fetches it (R20, Q8). No updater is added in 1.0; an in-app updater needs a superseding ADR. |
| C2 | The architecture sketch of the asset manifest (§5) shows per-asset `url`/`size` in one entry, while SPEC-0013 §4.1 refines it to `files[]` with `path`/`bytes` and adds `manifest_id` (and, before v0.5, `signing_key_id`). | SPEC-0013 §4.1 is the higher, more specific contract and is not restated here; this spec only consumes `manifest_id`, the embedded manifest digest (v0.5), `minimum_app_version`, and the D2 report (R17–R19). SPEC-0013 §4.1 already records the refinement. |
| C3 | The specification index row for SPEC-0013 reads `Not written` on `main` while the draft exists on its branch; WP-6.4/WP-6.1 ordering is stated in the plan. | Not a contract conflict: the index is a shared record the orchestrator updates when SPEC-0013 is accepted and merged, not this spec. Noted so a reader does not infer SPEC-0013 is absent. |
| C4 | D1's "25 MB" is undefined in the methodology; D1 and D2 are provisional until the budgets ADR. | This spec fixed 25,000,000 bytes for D1 (stricter) and asked the budgets ADR to state the convention once (Q6). ADR-0062 later raised D1 to 200,000,000 bytes; the decimal convention stands. |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.9 | 2026-12-26 | The spec says what the release workflow really checks (plan `2026-12-25-spec-promised-tests`). R2: an installer with a file that is not on the expected list fails the release, and what the packers add is named. R6 and §4.1: the AppImage contains WebKitGTK and GTK (ADR-0062). R11: only what is done, no folder of the builder and no time of the build in the program. R35 is new and Open: the second build and the comparison, taken from R11. R20 is Implemented. R26: a release refuses an exception of `deny.toml` that is over. R28: the rebuild comparison is now R35. R30: who scans what; an address needs a place on a reviewed list. R33: a trial without a tag publishes nothing; neither an older version nor a moved tag is published. R34: both workflows, which runs count, a smoke gate that compares nothing fails, and fixed builder images. Also §2, §4.8, §5.1 step 2, §5.3, §6.1 (test kinds and three new rows), §6.2, Q2, and Q10. Accepted with the plan (maintainer directive, 2026-12-26) |
| 0.8 | 2026-12-06 | Maintainer correction for [ADR-0074](../adr/0074-release-site-trigger.md) (amending [ADR-0072](../adr/0072-linux-packages-and-tag-releases.md) decision 4): a tag-triggered Release run ends after publishing and its completion starts the site workflow through `workflow_run` on the default branch; a manual application release is rendered by dispatching the site workflow with the tag. The `github-pages` environment only allows `main`, and a manual `gh release create` does not emit a release event that can deploy Pages. R33 and §5.1 step 7 are reworded; no matrix, artifact, version, or budget change. |
| 0.7 | 2026-12-05 | Maintainer revision for [ADR-0072](../adr/0072-linux-packages-and-tag-releases.md): the public matrix becomes Windows x86_64 (MSI, NSIS) and Linux x86_64 (AppImage, `.deb`, `.rpm`); macOS leaves the matrix; a `v<version>` tag builds, verifies, and publishes the release and then updates the site (R33 supersedes the manual-publication rule; R34 requires the tag workflow to check green CI). Requirement changes: R1 and R10 drop macOS and add `.rpm`; R6 adds the `.rpm` `Requires` declaration and drops the macOS webview sentence; R33 and R34 are rewritten. Also §4.1 (matrix and note), §4.2 (Linux command), §4.3 (`SHA256SUMS` example), §4.4 (dependency lists), §4.8, §5.1 step 3, §5.5, §5.9, §6.1, §6.3, §6.4, Q2-Q4. |
| 0.6 | 2026-12-04 | Maintainer revision for [ADR-0062](../adr/0062-installer-budget-200-mb.md) (D1 200,000,000 bytes) and [ADR-0063](../adr/0063-linux-minimum-ubuntu-24-04.md) (Ubuntu 24.04, glibc 2.39), with the 2026-12-04 release-scope decisions: 1.0 ships unsigned with no certificate or notarization step, there is no clean-machine gate, and Windows ARM64 leaves the matrix. Requirement changes: R1 and R10 drop `windows-aarch64`, R5's default becomes 200,000,000, R6 records the minimum as declared and unverified, and R13/R16 lose their removed §6.4 references. Also §4.1 (matrix and note), §4.2 (unsigned example, `ubuntu-24.04`), §4.8, §5.1 step 3, §5.5, §5.9, §6.2, §6.3, §6.4 (certificate, notarization, and clean-VM steps removed; the rest renumbered), Q1, Q3, Q6, and C4. No requirement is deleted: the signature recording contract R12–R16 stands. |
| 0.5 | 2026-11-30 | Maintainer revision for [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md): asset trust is the manifest compiled into the build, so there is no asset-manifest key. Requirement changes: R12 and R19 (trust wording), R15 (the release write token replaces the bucket credential and the key), R17 (the embedded manifest digest replaces the key set), R18 (the asset release ships before the app), R29 (the helper compares the committed manifest with the embedded one), and R31 (`asset-trust.json` replaces `trusted-keys.json`). Also §1, §2, §4.2, §4.4, §4.5, §4.7, §4.8, §4.9, §5.1, §5.2, §5.7, §5.9, §6.1, §6.3, §6.4 items 1 and 4, and §7.1 C2. R29 and R31 move to Open until WP-9.1/9.2 rework the helper and the record. |
| 0.4 (Accepted) | 2026-11-29 | Delegated acceptance ([ADR-0029](../adr/0029-autonomous-agent-operation.md)) at head `2085339` in [PR #51](https://github.com/bgeneto/seeky/pull/51): the status line is `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)`; the version, requirements, interfaces, and tests are unchanged from 0.4. |
| 0.4 | 2026-11-29 | Third-review correction: the `notes` map now carries `{ "file", "sha256" }` for both locales, so every file R31 commits is digest-linked; R7 requires both note locales with digests, R31 says "both notes files" and names `notes_digest_mismatch_fails_the_release`, §4.2 adds the notes rule, and `release_record_links_record_files_by_digest` covers both locales. |
| 0.3 | 2026-11-29 | Second-review corrections: §6.4 item 7 now matches R3 — the installer makes no request; the first launch (and a later one) makes only SPEC-0013's provisioning requests, with no registration or license check; R31 adds `trusted-keys.json` to the committed release set and links it by digest, and the record gains `asset_trust.trusted_keys_sha256` (§4.2), with the digest test renamed to `release_record_links_record_files_by_digest`. |
| 0.2 | 2026-11-29 | Review 1 corrections (B1–B5 and the non-blocking set): R3 separates the network-free installer from SPEC-0013's first-launch provisioning; R17/R29 and §4.9 name the build-emitted `trusted-keys.json` and the non-shipping `seeky-provision` release-trust helper, so the Python tool reuses the verifier and key set instead of duplicating Ed25519; R7/R10/R11/§4.2 replace the single `build` block with per-build `builds[]` provenance and define `config_hash` as the evaluation-snapshot digest; R23 adds D2 (owned by SPEC-0013) and `budget.D2`, and `manifest` is compatibility only; R26 says "bundled or advertised" native runtime; R5 cites `release.installer_budget_bytes`, R6 states the macOS/WKWebView case, R9 fixes the `SHA256SUMS` emitter, R16 owns the 60-day rule, R21 keeps O3, R25 admits `review_required` only through SPEC-0013's flag; §6.4 item 4 cross-references bucket provisioning and item 7 restates the first-launch rule; §7 adds Q11 and C3 is clarified. 96 named checks, all requirements covered. |
| 0.1 | 2026-11-29 | Initial draft (Lane P16): WP-9.1 installer matrix, artifact identity and provenance, reproducibility, signing contract and secret separation, the explicit SPEC-0013/SPEC-0016 trust boundaries, no in-app updater, and the WP-9.2 fail-closed release checklist; 34 requirements, all Open. |
