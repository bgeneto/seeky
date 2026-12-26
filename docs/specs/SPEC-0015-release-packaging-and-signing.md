# SPEC-0015 — Release, packaging, and signing

| Field | Value |
|---|---|
| Status | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029); v0.5 is a maintainer revision (2026-11-30) for [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md): asset trust is the manifest compiled into the build, not an Ed25519 key set; v0.6 (2026-12-04, maintainer) raises D1 to 200 MB ([ADR-0062](../adr/0062-installer-budget-200-mb.md)), sets the Linux minimum to Ubuntu 24.04 ([ADR-0063](../adr/0063-linux-minimum-ubuntu-24-04.md)), drops the signing, notarization, and clean-machine obligations, and removes the Windows ARM64 artifact; v0.7 (2026-12-05, maintainer) adds the Linux RPM artifact, removes macOS from the public matrix, and makes a `v<version>` tag build and publish the release ([ADR-0072](../adr/0072-linux-packages-and-tag-releases.md)); v0.8 (2026-12-06, maintainer) clarifies the site update trigger and the manual release path ([ADR-0074](../adr/0074-release-site-trigger.md)); v0.9 (2026-12-26, maintainer) says what the release workflow really checks, and splits the second build from R11 into the open R35 (plan `2026-12-25-spec-promised-tests`); v0.10 (2026-12-26) leaves only what the release workflow does ([ADR-0110](../adr/0110-a-release-is-checked-by-its-workflow.md)): a `release.json` for each release, two builds that are compared, and no checklist over a folder of evidence |
| Version | 0.10 |
| Owner | Maintainer (draft written by an agent under [ADR-0029](../adr/0029-autonomous-agent-operation.md)) |
| Phase / work packages | Phase 9 — WP-9.1, WP-9.2 (WP-9.3 documentation and WP-9.4 GA gate are out of scope) |
| Crates touched | none. Packaging: `apps/desktop/src-tauri/tauri.conf.json` and its bundle metadata; new non-shipping tooling `tools/seeky-release/` (stdlib Python, never a workspace member, never imported by a crate); CI `.github/workflows/release.yml` |
| Governing docs | vision §2 (P3, P4, P6), §4, §5.1, §5.3; [ADR-0008](../adr/0008-no-sidecar-no-http-api.md), [ADR-0009](../adr/0009-mit-license.md), [ADR-0010](../adr/0010-no-account-no-license-key.md), [ADR-0011](../adr/0011-slim-first-run-provisioning.md), [ADR-0018](../adr/0018-lexical-first-availability.md), [ADR-0022](../adr/0022-permissive-license-gate.md), [ADR-0029](../adr/0029-autonomous-agent-operation.md); [`architecture/distribution-and-provisioning.md`](../architecture/distribution-and-provisioning.md) §1–§13; [`architecture/overview.md`](../architecture/overview.md) §3; [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) (asset manifest, client trust, publish contract); [SPEC-0002](SPEC-0002-engine-api.md) §2, §9.4, §9.5.9 (frozen API, config snapshot, privacy); [SPEC-0003](SPEC-0003-evaluation-harness.md) §4.9, R16 (configuration hash); [methodology](../benchmarks/methodology.md) §5.3, §5.5, §10 |
| Benchmark gates | D1 per artifact (installer ≤ 200,000,000 bytes), and rebuild equality (R35) — §6.2. D2/O3 are measured and owned by [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) |

> **Accepted** (delegated: `llm:deepseek-flash@2026-11-29`, ADR-0029) at v0.4,
> after the acceptance reviewer approved head `2085339` in the PR without
> writing or editing the document. WP-9.1 and WP-9.2 may start now that their
> plan dependencies are done.
> **No key, certificate, account, secret, or release is created by this spec.**
> Every step that needs one is marked `[human]` and is a maintainer action
> (AGENTS §4, ADR-0029 decision 5, [SPEC-0013](SPEC-0013-provisioning-and-distribution.md)
> R32). This spec fixes the artifact contract, what the release workflow checks,
> and what the release record says — not who holds the keys.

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
project, means that a tag is enough: the workflow builds each installer twice,
looks inside, refuses whatever this spec forbids, and publishes the files with a
record of where they came from. Budgets and quality gates are measured when a
change can move them and for a milestone such as 1.0, not again for each release
(ADR-0110).

## 2. Scope

- **In:**
  - the installer matrix per platform, architecture, and package format, and
    what the shipped payload may contain;
  - offline install, data placement, upgrade, repair-by-reinstall, and uninstall
    rules;
  - artifact identity: version single-sourcing, tag/commit binding, byte counts,
    SHA-256, `SHA256SUMS`, and a machine-readable **release record**;
  - build provenance and the reproducibility rules (pinned builder image, pinned
    toolchain, no wall-clock timestamps, no host paths, two builds that are
    compared);
  - the code-signing **contract**: which signature protects which artifact, the
    per-artifact signature state, CI secret separation, and the maintainer-only
    key/certificate actions;
  - the explicit trust boundary with
    [SPEC-0013](SPEC-0013-provisioning-and-distribution.md): the client trusts
    the asset manifest compiled into the build (ADR-0042); the installer
    signature is a separate, release-scoped mechanism; no new asset trust root
    is introduced;
  - what is published with a release (the installers, the release record, the
    checksums, and the notes), and the order against the release of the assets;
  - failures and privacy rules of the release tooling.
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
    (WP-9.4);
  - when budgets and quality gates are measured: AGENTS.md §4.3 and §8, and the
    methodology §10 for a milestone such as 1.0 (ADR-0110);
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

Status: `Open` → `Implemented` → `Verified` (gate passed, report linked), or
`Retired`. A requirement is `Implemented` only when the release workflow does
what it says (ADR-0110). The number of a retired one is not used again. Verification names follow §6: `unit` and `integration` are agent-run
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
| SPEC-0015-R5 | Each artifact shall be measured as the exact file size on disk and shall fit D1 (200,000,000 bytes — decimal MB, ADR-0062); the release record shall carry the exact byte count per artifact, and a miss shall fail the build and name the measured size and the budget, never rounded in the client's favour. | gate D1 (§6.2); unit `installer_size_gate_reports_exact_bytes`; integration `a_bundle_over_the_budget_fails_its_build` | Implemented (v0.10) |
| SPEC-0015-R6 | The release record and the release notes shall declare, per artifact, the minimum supported operating-system version and the runtime system dependencies the artifact relies on but does not contain — the Windows WebView2 Evergreen runtime, and for the `.deb` and the `.rpm` WebKitGTK 4.1 and GTK 3 (also declared in their `Depends` and `Requires` fields); the AppImage contains both (ADR-0062) — and shall record whether the minimum was verified on that system or is declared unverified (1.0 declares every platform unverified; no clean-machine check is a 1.0 requirement), so that a supported system is never discovered to be unsupported after download. | integration `deb_declares_webkit_and_gtk_dependencies`; integration `rpm_declares_webkit_and_gtk_dependencies`; unit `release_record_declares_minimum_os_and_runtime_deps`; unit `release_notes_state_system_requirements` | Implemented (WP-9.1) |

### 3.2 WP-9.1 — artifact identity and provenance

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R7 | The release shall be described by a record `release.json` with `"schema": 1`, published with the installers: product, version, channel, tag, commit, the `builds` array, the asset-trust block, and one entry per artifact with system, architecture, format, producing build, file name, bytes, SHA-256, minimum system, what it needs, signature state, the comparison of the two builds (R35), the version of PDFium, and the digest of each of Seeky's own files in it (§4.2). The workflow shall write it in a fixed order, so that the same builds give the same bytes, and it shall contain no folder of the builder, user name, machine name, or time of day. | unit `release_record_describes_every_file`; unit `release_record_is_deterministic`; unit `release_record_omits_host_paths_and_identifiers` | Implemented (v0.10) |
| SPEC-0015-R8 | The version shall have exactly one source of truth — the workspace package version — and the bundle configuration and the frontend package manifest shall not disagree with it. A release shall require a tag `v<version>` that points at the commit that is built, on `main`, and a version that increases over every published version; anything else shall fail before the build, and a tag that was moved meanwhile before the publication. | unit `version_sources_agree`; integration `a_tag_that_does_not_fit_is_refused`; integration `release_workflow_fails_closed` | Implemented (v0.10) |
| SPEC-0015-R9 | The release workflow shall compute the SHA-256 and byte count of every artifact from the file, and compute it again after each step that moves the file between machines; any mismatch shall fail the release. The tool itself — never the platform `sha256sum` — shall write `SHA256SUMS.txt` with one `<64 lowercase hex>  <file name>` line per artifact and one for `release.json`, sorted by file name, with no directory component and no binary marker. | integration `release_workflow_fails_closed`; integration `sha256sums_is_sorted_and_path_free` | Implemented (v0.10) |
| SPEC-0015-R10 | The release record shall describe one `builds[]` entry per (OS, architecture) build — `windows-x86_64` and `linux-x86_64` — each naming its target triple, the Rust/Node/npm/Python versions, the SHA-256 of each committed lockfile, the builder (workflow path, run identifier, image label, and image version), and the package formats; every artifact shall reference exactly one build entry and every build entry shall produce at least one artifact. A missing field, a build twice, or an artifact without a build shall fail the release, and no value shall identify a person or a local machine. | unit `builds_cover_every_target_and_every_artifact`; unit `provenance_fields_are_complete`; unit `release_record_omits_host_paths_and_identifiers` | Implemented (v0.10) |
| SPEC-0015-R11 | The build shall set `SOURCE_DATE_EPOCH` from the commit time and shall write neither the folders of the builder nor the time of the build into the program; the release workflow shall check both in each installer before it can be downloaded. The times that the packers write into their own formats are described in §5.3. | integration `artifacts_contain_no_build_paths_or_wall_clock_timestamps` | Implemented (WP-9.1) |
| SPEC-0015-R35 | The release workflow shall build each installer twice from the same commit, on two machines with the same image label and the same tools, and compare the two before anything is published. Every file, link, and right to run a file inside an installer shall be equal in both, and so shall what the `.deb` and the `.rpm` tell the system. Only the installer as a whole, or a file that the packer itself makes, may differ, and only when ADR-0110 declares it with its cause. The record shall say for each artifact `reproduced` (byte-identical) or `declared_differences` with the cause. Any other difference, a file that only one build has, or a missing second build shall fail the release. The programs that pack the AppImage, and the first bytes that they put into it, shall come from addresses with a version and shall have the digests that the repository names. No `.deb` or `.rpm` shall run a script. Only the first build shall be published. | unit `the_list_has_links_rights_and_what_the_system_is_told`; unit `a_script_of_a_package_is_refused`; unit `rebuild_comparison_classifies_identical_and_differs`; unit `undeclared_rebuild_difference_fails`; unit `a_changed_packer_is_refused`; unit `the_check_notices_what_tauri_added`; unit `the_order_of_the_md5sums_is_no_difference`; unit `the_folders_of_gtk_have_the_time_of_the_commit`; integration `reproducibility_is_recorded_per_build`; integration `release_workflow_builds_twice_for_comparison` | Implemented (v0.10) |

### 3.3 WP-9.1 — signing and key custody

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R12 | The installer signature shall be a release-scoped mechanism, separate from asset trust: the OS verifies the installer (Authenticode, Apple Developer ID and notarization) or the artifact is declared unsigned, while the client trusts assets only through the manifest compiled into the build (**SPEC-0013-R2/R3**, ADR-0042). The release record shall keep the two in separate blocks, and no installer signature, certificate, or public key shall become an asset trust root. | integration `installer_and_asset_signatures_are_distinct`; unit `release_record_describes_every_file` | Implemented (v0.10) |
| SPEC-0015-R13 | The repository, the shipped artifacts, the build logs, and any developer machine shall contain no private signing key, code-signing certificate with its private key, release write token, or account token; signing shall run only in CI from secrets, no automated step shall generate a key or certificate, and key generation, custody, rotation, revocation, certificate acquisition, and the first signed publish shall be maintainer actions. | inspection `no_signing_material_in_repository_or_artifacts` (key-pattern and certificate scan in CI); inspection `signing_job_uses_only_ci_secrets`; inspection `no_key_or_certificate_generation_step`; `[human]` §6.4 item 1 | Open |
| SPEC-0015-R14 | Every artifact shall carry an explicit signature state. Today the only one is `unsigned` with a reason; an unknown, absent, or invented state shall fail the release, and the notes shall say that the file is not signed. A signed artifact needs a change of this spec first (§5.9). | integration `signature_state_must_be_declared`; unit `release_notes_state_signature_status` | Implemented (v0.10) |
| SPEC-0015-R15 | Build jobs that produce the application binary shall hold neither a release write token nor an installer certificate outside the signing job. The asset publish job (SPEC-0013-R5) shall hold only its own `contents: write` token and no installer certificate. No job and no secret scope shall hold both classes, so a compromised build cannot publish assets and a compromised publish cannot sign installers. | inspection `build_jobs_have_no_publish_or_signing_secrets`; inspection `no_job_holds_both_secret_classes` | Open |
| SPEC-0015-R16 | Timestamps and the expiry of a signing certificate. No artifact is signed, and there is no certificate (R14). The plan that brings one writes new requirements (§5.9). | none | Retired (v0.10, ADR-0110) |

### 3.4 WP-9.1/WP-9.2 — boundaries with provisioning, updates, and packs

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R17 | The `asset_trust` block of the release record shall name the channel, the manifest ID, the `minimum_app_version`, and the SHA-256 of the asset manifest `crates/seeky-provision/manifests/stable.json` of the commit that was built. The look into the installers shall find exactly these bytes in the program, so the client trusts the manifest that the record names. | integration `the_program_has_the_list_of_the_record`; integration `release_record_names_the_committed_manifest`; integration `installer_and_asset_signatures_are_distinct` | Implemented (v0.10) |
| SPEC-0015-R18 | The manifest embedded in a release shall declare a `minimum_app_version` no higher than the release version, and every file of the manifest shall be in the public asset release `assets-<manifest_id>`, under its digest and with its size, before the application release: the workflow shall refuse a tag otherwise, before it builds. No version is therefore ever shipped whose pinned files cannot be downloaded. | integration `manifest_minimum_app_version_not_above_release`; integration `a_release_waits_for_its_models` | Implemented (v0.10) |
| SPEC-0015-R19 | This spec shall not change the asset trust contract: the client trusts only the manifest bytes compiled into the build (SPEC-0013 §4.1 and R2/R3, ADR-0042). A runtime-fetched manifest, a signature container, a runtime key, or any other new trust root shall require a superseding ADR and a coordinated change to SPEC-0013 before any implementation. | inspection `manifest_container_and_trust_unchanged` | Open |
| SPEC-0015-R20 | A 1.0 release shall contain no in-app updater and no update check: provisioning (SPEC-0013) remains the only network path, the built artifact shall contain no updater plugin, endpoint, or release-manifest fetch, and adding a signed updater shall require a superseding ADR to architecture §10 before implementation. | unit `no_updater_plugin_or_endpoint`; integration `built_artifact_has_no_update_or_release_manifest_fetch` | Implemented (v0.9) |
| SPEC-0015-R21 | Optional packs — the CPU OCR pack and the visual pack of **SPEC-0016**/WP-10.6 — shall never be bundled in an installer and shall stay outside the D1 and D2 accounting; the OCR pack's own download budget remains O3 (SPEC-0013), which is not waived. | integration `installer_contains_no_model_weights_or_ir`; integration `no_installer_leaves_the_builder_unseen` | Implemented (v0.10) |

### 3.5 What a release waits for

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0015-R22 | One offline command over committed evidence, with one item per requirement. The workflow checks a release (R33). | none | Retired (v0.10, ADR-0110) |
| SPEC-0015-R23 | A report of every budget for the commit of a release. Budgets are measured when a change can move them and for each milestone, such as 1.0 (AGENTS.md §8, methodology §10); D1 is measured for each release (R5). | none | Retired (v0.10, ADR-0110) |
| SPEC-0015-R24 | A recorded decision of every quality gate for the commit of a release. Quality gates are decided when a change can move them and for each milestone, such as 1.0 (methodology §10); the smoke gate is green for the commit of each release (R34), and a claim in the notes needs a report (R27). | none | Retired (v0.10, ADR-0110) |
| SPEC-0015-R25 | Every shipped dependency and every advertised asset shall pass ADR-0022 (for an asset, SPEC-0013-R25), and `cargo deny check` shall be green for the commit of the release. The build shall write the third-party notices of both sets (SPEC-0013-R26) for the installers, and an installer without them shall fail the release. | integration `cargo_deny_licenses_green_at_tag`; integration `no_installer_leaves_the_builder_unseen` | Implemented (v0.10) |
| SPEC-0015-R26 | No unignored advisory shall affect a shipped Rust crate, and every ignore of `deny.toml` shall say why it is there and until when. A release shall refuse an ignore whose last day is over, while the CI of each commit only asks that each one has a reason and a last day. | integration `deny_ignores_have_justification_and_expiry`; integration `cargo_deny_licenses_green_at_tag` | Implemented (v0.10) |
| SPEC-0015-R36 | Before a release, somebody shall have looked for known defects of the native libraries that `cargo deny` does not see — PDFium, which the installer contains, and the ONNX Runtime with its execution providers, which the manifest names — and the review shall name the version, the date, and the open advisories. An unmitigated critical or high one shall fail the release. | inspection `native_runtime_review_is_required` | Open (v0.10, taken from R26: nobody does it) |
| SPEC-0015-R27 | The release notes shall exist in English and Portuguese, state the version, the supported systems, the signature status of each artifact, and that no account, key, telemetry, or document upload is involved, and shall make no performance or quality claim that does not link a committed report; an unbacked claim shall fail the release. | unit `both_languages_name_the_version_and_promise_privacy`; unit `release_notes_claims_match_reports`; unit `release_notes_state_signature_status` | Implemented (v0.10) |
| SPEC-0015-R28 | What the checklist asked of artifacts, provenance, and the rebuild. R1, R9, R10, R14, and R35 ask it of the workflow. | none | Retired (v0.10, ADR-0110) |
| SPEC-0015-R29 | The check of the asset manifest through a helper program. The manifest of the commit is the one that is compiled in (R17). | none | Retired (v0.10, ADR-0110) |
| SPEC-0015-R30 | Before an installer can be downloaded, the release workflow shall scan the program and its pages for an enabled development override and for any telemetry, analytics, crash-upload, or update endpoint, and every address in them shall be on a reviewed list. It shall scan Seeky's own files in the installer (not PDFium, and not what the packer adds) for secret patterns (private-key blocks, tokens, CI credential names). A `.env` file is refused like every unexpected file (R2). The record and the notes shall be searched for the same patterns and for folders of the builder. Any hit shall fail the release. | unit `release_record_omits_host_paths_and_identifiers`; integration `built_artifact_has_no_telemetry_or_update_endpoint`; integration `dev_overrides_absent_from_release`; integration `no_installer_leaves_the_builder_unseen` | Implemented (WP-9.2) |
| SPEC-0015-R31 | The release shall publish the installers with `SHA256SUMS.txt` and `release.json`, and the notes as the text of the release. A published release shall be immutable: nothing of it is uploaded again or changed under the same version, and a correction shall be a new version. | integration `tag_push_publishes_verified_artifacts`; integration `release_workflow_fails_closed` | Implemented (v0.10) |
| SPEC-0015-R32 | Whatever stops a release shall end the job with a message that says what is wrong and in which file or build, and nothing shall be published. The message shall print no secret and no content of a document. | integration `release_workflow_fails_closed`; integration `installer_excludes_development_tooling` | Implemented (v0.10) |
| SPEC-0015-R33 | Pushing a `v<major>.<minor>.<patch>` tag shall build and publish the application release without a manual publication step: the tag workflow shall verify the tag and the version sources, require green CI at that commit, build the §4.1 matrix, create a draft release, upload exactly the built installers, `SHA256SUMS.txt`, and `release.json`, re-download and re-hash every asset, and publish only after every check passes. It shall fail closed, shall never overwrite an existing public release, shall publish neither a version older than a public one nor a tag that was moved after the build began, shall give build jobs read-only tokens, and shall leave `contents: write` to the publish job only; a manual `gh release create` remains supported, and its site update is rendered by dispatching the `Update site for release` workflow with the tag (ADR-0074). The completed tag-triggered Release run triggers that workflow through `workflow_run`; the Release workflow does not call it directly. The workflow can also be started by hand without a tag. That is a trial: it shall build and check the same files, needs no green CI, need not be on `main`, and shall publish nothing. Only a tag shall be published. | integration `tag_push_publishes_verified_artifacts`; integration `release_workflow_fails_closed`; integration `build_jobs_have_read_only_tokens`; integration `a_trial_needs_no_tag_and_only_a_tag_can_be_published`; integration `a_trial_gathers_the_files_and_publishes_nothing`; `[human]` §6.4 item 4 | Implemented (v0.7.2) |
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

### 4.2 Release record (`release.json`)

```json
{
  "schema": 1,
  "product": "seeky",
  "version": "1.0.0",
  "channel": "stable",
  "tag": "v1.0.0",
  "commit": "<40 lowercase hex>",
  "pdfium": "chromium/8193",
  "builds": [
    {
      "id": "windows-x86_64",
      "os": "windows",
      "arch": "x86_64",
      "target": "x86_64-pc-windows-msvc",
      "formats": [
        "msi",
        "nsis"
      ],
      "toolchain": {
        "rust": "rustc 1.99.1 (58cf8f9c3 2026-10-13)",
        "node": "v24.0.0",
        "npm": "11.0.0",
        "python": "3.12.0"
      },
      "lockfiles": {
        "cargo": "<64 lowercase hex>",
        "npm": "<64 lowercase hex>"
      },
      "builder": {
        "workflow": ".github/workflows/release.yml",
        "run": "4711",
        "attempt": "1",
        "image": "windows-2025",
        "image_version": "20270101.1",
        "second_image_version": "20270101.1"
      },
      "source_date_epoch": 1800000000
    }
  ],
  "asset_trust": {
    "channel": "stable",
    "manifest_id": "stable-2026.12.11.1",
    "minimum_app_version": "0.7.5",
    "manifest_sha256": "<64 lowercase hex>",
    "asset_release": "assets-stable-2026.12.11.1"
  },
  "artifacts": [
    {
      "build": "windows-x86_64",
      "os": "windows",
      "arch": "x86_64",
      "format": "nsis",
      "file": "Seeky_1.0.0_x64-setup.exe",
      "bytes": 11180759,
      "sha256": "<64 lowercase hex>",
      "minimum_os": "10.0.17763",
      "minimum_os_verified": false,
      "needs": [
        "webview2-evergreen"
      ],
      "signature": {
        "state": "unsigned",
        "reason": "Seeky has no signing certificate yet (SPEC-0015-R14)"
      },
      "files": {
        "resources/notices.md": "<64 lowercase hex>",
        "resources/pdfium/NOTICE.txt": "<64 lowercase hex>",
        "resources/pdfium/pdfium.dll": "<64 lowercase hex>",
        "seeky.exe": "<64 lowercase hex>"
      },
      "reproducibility": {
        "status": "declared_differences",
        "cause": "the packer writes the time of the build"
      }
    }
  ]
}
```

The example has one build and one artifact of each kind. Rules:

- A trial (R33) has an empty `tag`; everything else is the same.
- `builds` has the first build of each system; `artifacts` has the order of §4.1,
  and every artifact names its build in `build` (R10).
- `minimum_os` and `needs` come from §4.1: what must be on the system already,
  and what the artifact does not contain (R6).
- `files` has the digest of each of Seeky's own files in the installer, the
  program, PDFium, and the notices among them; what the packer adds is compared
  between the builds (R35) and not listed.
- `reproducibility.status` is `reproduced` or `declared_differences`; the second
  has the `cause` (ADR-0110).
- No folder of the builder, user name, or machine name appears in any field;
  `builder.image` is a public label (R7).

### 4.3 `SHA256SUMS.txt`

```text
<64 lowercase hex>  Seeky-1.0.0-1.x86_64.rpm
<64 lowercase hex>  Seeky_1.0.0_amd64.AppImage
<64 lowercase hex>  Seeky_1.0.0_amd64.deb
<64 lowercase hex>  Seeky_1.0.0_x64-setup.exe
<64 lowercase hex>  Seeky_1.0.0_x64_en-US.msi
<64 lowercase hex>  release.json
```

Two spaces between digest and file name, LF line endings, one line per artifact
and one for `release.json`, sorted by file name, no directory component, no `*` binary marker, no comment
line. The release tool emits this file itself (R9); a platform `sha256sum` would
write `*` for binary input, so regenerating it with the OS tool is forbidden. The
file is a convenience for humans and mirrors. It is **not** a trust
root: on Windows and macOS the OS signature is the authenticity check, and on
Linux the digest is only as trustworthy as the channel that delivered it (R14,
§5.5).

### 4.4 Retired

The checklist record (v0.10, ADR-0110).

### 4.5 `tools/seeky-release` surface

| Script | Who runs it | What it does |
|---|---|---|
| `payload.py` | the build jobs | unpacks each installer, refuses what R2, R11, R20, and R30 forbid, and writes the digest of each file in it |
| `packers.py` | the Linux build jobs | the exact programs that pack the AppImage |
| `tag_release.py` | every other job | the state of releases and tags, the exceptions of `deny.toml`, the models, the checksums, the notes, and the look at what GitHub gives back |
| `record.py` | the build jobs, and `tag_release.py` | the measurement of the installers, the comparison of the two builds, and the record |

All need only Python, end with a code other than 0 when something is wrong, and
say what it is (R32). The help text of each file has its commands.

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

### 4.7 Retired

The folder `releases/` (v0.10, ADR-0110). The record is published with the
release and is made from the commit that it names.

### 4.8 Fixed values

| Value | Where | Today |
|---|---|---|
| D1 | `record.py`; a test compares it with `seeky-provision` | 200,000,000 bytes (ADR-0062) |
| kinds of installer, for whom, and what each one needs | `tag_release.py`, `record.py` | §4.1 |
| files that an installer may contain, addresses that the program may contain | `payload.py` | R2, R30 |
| kinds of installer, and files that the packer makes, that may differ between two builds, with the cause | `record.py` | the table of ADR-0110 |

### 4.9 Retired

The release-trust helper of `seeky-provision` (v0.10, ADR-0110).

## 5. Behavior details

### 5.1 Release sequence

1. **Models first.** The asset release `assets-<manifest_id>` that the program
   embeds is public (R18).
2. **Tag.** The version is set in its sources, CI and the smoke gate are green for
   the commit on `main`, and somebody pushes `v<version>` (R8, R34).
3. **Build.** One pinned image per system, with `SOURCE_DATE_EPOCH` from the time
   of the commit, twice at the same time (R10, R11, R35). Each build looks inside
   its installers and measures them (R2, R5, R30).
4. **Gather.** One job compares the two builds, computes every digest again, and
   writes `SHA256SUMS.txt`, `release.json`, and the notes. It refuses a missing or
   unexpected artifact, an unknown signature state, and an undeclared difference
   (R1, R7, R9, R10, R14, R27, R35).
5. **Publish.** The files go into a draft, come back, are compared, and only then
   does the release become public (R33). Its completion updates the site (ADR-0074).

No artifact is signed (R12, R14). A manual application release remains a
maintainer action: the maintainer creates the release, uploads the files, and
dispatches the site workflow with the tag (ADR-0074).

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
  SHA256SUMS.txt + release.json --human/website mirror--> integrity convenience,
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
  than the commit. The folders of GTK are copied into it with their time, so they
  get the time of the commit before the build: two machines with one image label
  can have different ones. The `.deb` lists its files in `DEBIAN/md5sums` in the
  order of the disk; the lines are sorted before they are compared.
- Two builds of one commit are compared for every installer (R35). The file lists
  that the look into the installers writes are compared, so every file inside
  counts, also what the packer added. The steps that a Windows installer runs are
  not files: a difference there is not seen when the installer as a whole has a
  declared one. A declared difference is a reported
  failure of reproducibility, not a pass.
- Two builds say nothing about another system, another version of the image, or a
  fault that both machines share.

### 5.4 Retired

The evaluation of the checklist (v0.10, ADR-0110).

### 5.5 Signature states and what may be claimed

| Artifact | Normal 1.0 state | What the notes may claim |
|---|---|---|
| Windows MSI/NSIS | unsigned, declared (R14) | the digest, and that no OS signature exists |
| Linux AppImage/`.deb`/`.rpm` | unsigned, declared (R14) | the digest, and that no OS signature exists |
| Any artifact that is ever signed | `signed` with kind, identity, timestamp | the publisher, and that the OS verified it |

An unsigned artifact is not a defect hidden in a log: it is a line in the notes
and a field in the record (R14). The moment a maintainer supplies a certificate,
a new version of this spec says what is signed and how it is checked (R14).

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

### 5.7 When a release stops

Nothing is public, and the message in the log of the job says what is wrong
(R32). A fault of the machine is tried again with the same tag. A fault of the
commit needs a new commit and a new version when the tag is already pushed, or
the tag is moved before anything is public.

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
  artifact (R13, R15). The plan that brings one also brings the rules for its
  expiry (R16 is retired); replacement is a new release, never a re-upload (R31).
- **Timestamp and notarization credentials.** If a certificate is supplied,
  time-stamping uses the CA's timestamp authority and notarization uses the
  Apple credentials the maintainer provides.
- **Separation.** The release write token and the installer secrets are never
  combined in one job or one secret scope (R15), so losing one never grants the
  other.

## 6. Acceptance

### 6.1 Tests

Written before implementation and runnable offline, with
`python -m unittest discover -s tools/seeky-release/tests`. `unit` tests call the
scripts with made-up builds in a temporary folder; `integration` tests run the
steps of the release workflow with made-up installers and a made-up GitHub, or
read the real configuration. In a release the same scripts check the real
installers, on the machine that built them, and never install them. No test needs
the network, a model, a certificate, or a physical machine.

| Test | Kind | Verifies |
|---|---|---|
| `release_artifacts_match_the_matrix` | integration | R1 |
| `bundle_targets_are_explicit_per_platform` | unit | R1 |
| `installer_contains_no_model_weights_or_ir` | integration | R2, R21 |
| `installer_excludes_development_tooling` | integration | R2, R32 |
| `shipped_build_has_no_test_or_challenger_features` | unit | R2 |
| `bundle_resources_list_only_shipping_files` | unit | R2 |
| `no_installer_leaves_the_builder_unseen` | integration | R2, R21, R25, R30 |
| `installer_has_no_download_step` | unit | R3 |
| `first_launch_only_requests_the_provisioning_channel` | inspection | R3 |
| `installer_writes_only_install_dir_and_uninstall_records` | inspection | R4 |
| `user_data_paths_come_from_the_shell_data_dir` | inspection | R4 |
| `installer_size_gate_reports_exact_bytes` | unit | R5 |
| `a_bundle_over_the_budget_fails_its_build` | integration | R5 |
| `deb_declares_webkit_and_gtk_dependencies` | integration | R6 |
| `rpm_declares_webkit_and_gtk_dependencies` | integration | R6 |
| `release_record_declares_minimum_os_and_runtime_deps` | unit | R6 |
| `release_notes_state_system_requirements` | unit | R6 |
| `release_record_describes_every_file` | unit | R7, R12 |
| `release_record_is_deterministic` | unit | R7 |
| `release_record_omits_host_paths_and_identifiers` | unit | R7, R10, R30 |
| `version_sources_agree` | unit | R8 |
| `a_tag_that_does_not_fit_is_refused` | integration | R8 |
| `release_workflow_fails_closed` | integration | R8, R9, R31, R32, R33 |
| `sha256sums_is_sorted_and_path_free` | integration | R9 |
| `builds_cover_every_target_and_every_artifact` | unit | R10 |
| `provenance_fields_are_complete` | unit | R10 |
| `artifacts_contain_no_build_paths_or_wall_clock_timestamps` | integration | R11 |
| `the_list_has_links_rights_and_what_the_system_is_told` | unit | R35 |
| `a_script_of_a_package_is_refused` | unit | R35 |
| `rebuild_comparison_classifies_identical_and_differs` | unit | R35 |
| `undeclared_rebuild_difference_fails` | unit | R35 |
| `a_changed_packer_is_refused` | unit | R35 |
| `the_check_notices_what_tauri_added` | unit | R35 |
| `the_order_of_the_md5sums_is_no_difference` | unit | R35 |
| `the_folders_of_gtk_have_the_time_of_the_commit` | unit | R35 |
| `reproducibility_is_recorded_per_build` | integration | R35 |
| `release_workflow_builds_twice_for_comparison` | integration | R35 |
| `installer_and_asset_signatures_are_distinct` | integration | R12, R17 |
| `no_signing_material_in_repository_or_artifacts` | inspection | R13 |
| `signing_job_uses_only_ci_secrets` | inspection | R13 |
| `no_key_or_certificate_generation_step` | inspection | R13 |
| `signature_state_must_be_declared` | integration | R14 |
| `release_notes_state_signature_status` | unit | R14, R27 |
| `build_jobs_have_no_publish_or_signing_secrets` | inspection | R15 |
| `no_job_holds_both_secret_classes` | inspection | R15 |
| `the_program_has_the_list_of_the_record` | integration | R17 |
| `release_record_names_the_committed_manifest` | integration | R17 |
| `manifest_minimum_app_version_not_above_release` | integration | R18 |
| `a_release_waits_for_its_models` | integration | R18 |
| `manifest_container_and_trust_unchanged` | inspection | R19 |
| `no_updater_plugin_or_endpoint` | unit | R20 |
| `built_artifact_has_no_update_or_release_manifest_fetch` | integration | R20 |
| `cargo_deny_licenses_green_at_tag` | integration | R25, R26 |
| `deny_ignores_have_justification_and_expiry` | integration | R26 |
| `native_runtime_review_is_required` | inspection | R36 |
| `both_languages_name_the_version_and_promise_privacy` | unit | R27 |
| `release_notes_claims_match_reports` | unit | R27 |
| `built_artifact_has_no_telemetry_or_update_endpoint` | integration | R30 |
| `dev_overrides_absent_from_release` | integration | R30 |
| `tag_push_publishes_verified_artifacts` | integration | R31, R33 |
| `build_jobs_have_read_only_tokens` | integration | R33 |
| `a_trial_needs_no_tag_and_only_a_tag_can_be_published` | integration | R33 |
| `a_trial_gathers_the_files_and_publishes_nothing` | integration | R33 |
| `release_requires_green_ci_at_tag` | integration | R34 |
| `builder_images_are_pinned_and_recorded` | integration | R34 |
| `tag_workflow_blocks_on_red_ci` | integration | R34 |
| `smoke_gate_fails_when_the_comparison_fails` | integration | R34 |

No fixture contains a real certificate, token, or document.

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| D1 (installer size) | each artifact of §4.1, measured after bundling PDFium and notices | per build platform | ≤ 200,000,000 bytes per artifact (ADR-0062) | `docs/benchmarks/results/<date>-release-d1/summary.md` (WP-9.1) |
| Rebuild equality (R35) | two builds of one commit with one image label | per artifact | each of Seeky's own files equal; everything else byte-identical, or a cause declared in ADR-0110 | `release.json`, `artifacts[].reproducibility` |

**Status.** D1 was measured on 2026-11-30 for the whole matrix: Windows MSI
11,599,872 B, NSIS 8,408,055 B, macOS DMG 10,094,006 B and 10,818,142 B, and the
Linux `.deb` 12,021,262 B all passed the old 25 MB value; the AppImage measured
89,856,504 B, missed 25 MB, and passes the 200 MB value (ADR-0062). D2 is
owned by [SPEC-0013 §6.2](SPEC-0013-provisioning-and-distribution.md).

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
  digest in the record is the one of the file that the program embeds (R17).
- Every artifact names an existing `builds[]` entry and every build produces at
  least one artifact (R10).
- The installer signature and the asset trust are described and stored
  separately, and no code path reads an installer signature for asset trust
  (R12, R19).
- No updater plugin, endpoint, or release-manifest fetch exists in the shipped
  build (R20).
- Optional packs are never bundled (R21).
- `cargo deny check` is green at the tag, with each ignore justified and dated
  (R25, R26).
- Release notes exist in `en` and `pt`, and no claim lacks a committed report
  (R27).
- CI is green at the release commit and the builder image is pinned and recorded
  (R34).
- A `v<version>` tag creates a public release only after the version, CI,
  digest, and re-download checks pass; a failed check leaves the draft
  unpublished (R33).

### 6.4 Maintainer-only actions and checks `[human]`

Excluded from agent tests (ADR-0029 decision 5); what waits is in
`docs/plans/maintainer-queue.md`.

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
| Q2 | **Bundler determinism.** Resolved by R35: every installer is built twice, each of Seeky's own files must be equal, and ADR-0110 names what a packer may make differently. That another version of a packer gives the same bytes is not claimed. | v0.10 | No (resolved) |
| Q3 | **macOS is not in the public release matrix** (v0.7, ADR-0072). Local builds remain possible but no DMG is built, signed, notarized, or published. If macOS returns, it needs its own verification plan, signing decision, and spec amendment. | maintainer | No |
| Q4 | **Linux signing.** Neither the AppImage, the `.deb`, nor the `.rpm` has an OS-level signature in 1.0. A GPG key or a repository would be a new key and a new distribution channel; recommendation: unsigned with a declared digest, revisit if a Linux repository is added. | maintainer | No |
| Q5 | **Where the release record lives.** On the page of the release, next to the installers (R31). It is made from the commit that it names, and GitHub keeps it with the files. | v0.10 | No (resolved) |
| Q6 | **Byte convention.** D1 says "25 MB"; SPEC-0015 fixed 25,000,000 bytes, and ADR-0062 now sets D1 at 200,000,000 decimal bytes in one constant of the release scripts (§4.8). D2, O3, and V3 keep their own locked values. | budgets ADR + WP-9.1 | No |
| Q7 | **D2** is measured and decided by SPEC-0013; no release measures it again (ADR-0110). | v0.10 | No (resolved) |
| Q8 | **"Update manifest" reading.** The brief's "update/notice manifest" is satisfied by `release.json` plus `SHA256SUMS.txt` and the notes published with a release, and the notices in each installer; the app does not consume it in 1.0. If an in-app updater is wanted, architecture §10 requires a signed-updater ADR first, and the trust boundary of §5.2 must be extended. | orchestrator + maintainer | No (resolved by R20) |
| Q9 | **The bundle configuration and the release contract** agree since WP-6.4; a test reads the configuration (R2, R8). | v0.10 | No (resolved) |
| Q10 | **A record for each release.** The workflow writes and publishes it (R7, R31). The first real release is the evidence for `Verified`. | the next release | No |
| Q11 | **The release-trust helper** is gone (§4.9): the manifest of the commit is the one that is compiled in (R17). | v0.10 | No (resolved) |

### 7.1 Document conflicts resolved (recorded per ADR-0029)

| ID | Conflict | Resolution |
|---|---|---|
| C1 | The brief asks for an "update manifest" published with each release, while [`architecture/distribution-and-provisioning.md`](../architecture/distribution-and-provisioning.md) §10 allows no silent self-update of the application binary without a later ADR. A Tauri updater manifest would breach that. | The release publishes a static `release.json` for humans, mirrors, and a future updater, and the app never fetches it (R20, Q8). No updater is added in 1.0; an in-app updater needs a superseding ADR. |
| C2 | The architecture sketch of the asset manifest (§5) shows per-asset `url`/`size` in one entry, while SPEC-0013 §4.1 refines it to `files[]` with `path`/`bytes` and adds `manifest_id` (and, before v0.5, `signing_key_id`). | SPEC-0013 §4.1 is the higher, more specific contract and is not restated here; this spec only consumes `manifest_id`, the embedded manifest digest (v0.5), and `minimum_app_version` (R17–R19). SPEC-0013 §4.1 already records the refinement. |
| C3 | The specification index row for SPEC-0013 reads `Not written` on `main` while the draft exists on its branch; WP-6.4/WP-6.1 ordering is stated in the plan. | Not a contract conflict: the index is a shared record the orchestrator updates when SPEC-0013 is accepted and merged, not this spec. Noted so a reader does not infer SPEC-0013 is absent. |
| C4 | D1's "25 MB" is undefined in the methodology; D1 and D2 are provisional until the budgets ADR. | This spec fixed 25,000,000 bytes for D1 (stricter) and asked the budgets ADR to state the convention once (Q6). ADR-0062 later raised D1 to 200,000,000 bytes; the decimal convention stands. |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.10 | 2026-12-26 | The release workflow is the only thing that checks a release ([ADR-0110](../adr/0110-a-release-is-checked-by-its-workflow.md), plan `2026-12-26-one-release-tool`). R7, R10, R31, §4.2: each release publishes a `release.json` of a simpler form; no earlier release had one. R35: each installer is built twice and compared. R17, R18: the record names the asset manifest, and a tag waits until its assets are public. R5, R8, R9, R12, R14, R21, R25, R26, R27, R30, R32 say what the workflow does and name tests of it. Retired: R16, R22, R23, R24, R28, R29, and §4.4, §4.7, §4.9, §5.4, with the tool `seeky_release.py` that no release used. R36 is new and Open: the look for known defects of PDFium and of the ONNX Runtime, taken from R26. Also §1, §2, §4.5, §4.8, §5.1, §5.3, §5.7, §5.9, §6, and Q2, Q5, Q7, Q9 to Q11 |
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
