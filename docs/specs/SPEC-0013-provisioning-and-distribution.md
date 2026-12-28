# SPEC-0013 — Provisioning and distribution

| Field | Value |
|---|---|
| Status | Accepted (maintainer direction, 2026-11-30, ADR-0029; v0.8 revision for [ADR-0053](../adr/0053-webgpu-replaces-cuda.md), superseding the v0.7 CUDA revision; v0.10 adds R46-R47 per [ADR-0073](../adr/0073-first-run-webgpu-and-onboarding-calibration.md) decisions 1-4 (hardware-conditional WebGPU in the first-run plan, and a WebGPU download or verification failure that fails open to a complete CPU install) with plan `2026-12-06-performance-auto-storage-and-bench-hardening`, both `Implemented`. v0.6 R1–R32 Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029; v0.5/v0.6 maintainer revisions for ADR-0042/ADR-0037; v0.9 maintainer revision for [ADR-0062](../adr/0062-installer-budget-200-mb.md), 2026-12-04)) |
| Version | 0.14 ([ADR-0133](../adr/0133-a-text-pack-with-the-same-model-is-renewed-by-itself.md), plan `2026-12-28-usual-meaning-range`, step S1.2: R48, R51, R52), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation); 0.13 ([ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md), plan `2026-12-27-sumoocr-default`, step S2.1: R48, R49, R50), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.12 (plan `2026-12-23-idle-gpu-memory-and-code-coverage`: R19, a folder with source code can reach 1.0, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.11 (plan `2026-12-22-large-index-responsiveness`, ADR-0097: R19 reads per-file rows and reports `counting`, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.10 (plan `2026-12-06-performance-auto-storage-and-bench-hardening`, ADR-0073: R46-R47, hardware-conditional WebGPU in the first-run plan and a fail-open WebGPU install) |
| Owner | Maintainer (v0.8 revision written by an agent under [ADR-0029](../adr/0029-autonomous-agent-operation.md)) |
| Phase / work packages | Phase 6 - WP-6.1, WP-6.2, WP-6.3, WP-6.4, WP-6.5, WP-6.8 (WP-6.6 is the maintainer's clean-VM validation and is out of scope) |
| Crates touched | `seeky-provision` (manifest, download, verify, archive extraction, install, cache, repair, bundle), `seeky-core` (public types), `seeky-engine` (composition, pack API, and event forwarding only), `tools/seeky-publish` (non-shipping publisher to a GitHub release, `publish = false`); `apps/desktop/src-tauri` supplies the data directory and the UI channel, and owns no provisioning logic |
| Governing docs | vision P3, P4; [ADR-0007](../adr/0007-temporary-lfs-model-asset.md), [ADR-0010](../adr/0010-no-account-no-license-key.md), [ADR-0011](../adr/0011-slim-first-run-provisioning.md) (superseded by [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md)), [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md), [ADR-0018](../adr/0018-lexical-first-availability.md), [ADR-0022](../adr/0022-permissive-license-gate.md), [ADR-0037](../adr/0037-d2-default-download-350-mb.md), [ADR-0053](../adr/0053-webgpu-replaces-cuda.md); [`architecture/distribution-and-provisioning.md`](../architecture/distribution-and-provisioning.md) §1–§13; SPEC-0001 §4.2/§4.4, SPEC-0002 (v1 command surface), SPEC-0005 §4.1, SPEC-0006 §4.1/§4.3, [SPEC-0012](SPEC-0012-execution-providers-and-npu.md) v0.6 |
| Benchmark gates | D1 (installer ≤ 200 MB, ADR-0062), D2 (default first-run download ≤ 350 MB, ADR-0037), O3 (CPU OCR pack ≤ 150 MB) — methodology §5.3/§5.4; WebGPU pack download and installed sizes reported per platform outside D2 (ADR-0053 decision 9) |

> **Accepted (v0.8, maintainer direction, 2026-11-30, ADR-0029).** Written to
> the [template](_template.md). The v0.6 baseline (R1–R32, ADR-0042 compiled-in
> manifest on GitHub Releases) remains Accepted; v0.8 supersedes v0.7's
> R33–R38 (CUDA) and §4.9, and adds §3.7 R39–R45 and §4.9 for the opt-in
> **WebGPU** pack (WP-6.8): a normal MIT `allowed` asset on the standard Seeky
> origin, per-platform plugin files, atomic install/removal that never swaps the
> core runtime, and no vendor origin, terms acceptance, or archive extraction.

## 1. Problem and goal

Seeky must install small, search immediately, and become semantic without an
account, a key prompt, or a blocking wall. Today the PoC reads ONNX Runtime,
models, OpenVINO IR, and PDFium from a local Gety installation and bundles a
118.6 MB OpenVINO model through Git LFS ([ADR-0007](../adr/0007-temporary-lfs-model-asset.md)).
That is neither distributable nor licensable, and it means a clean machine
cannot search at all. Phase 6 replaces it with a manifest compiled into the
app, a hash-verified download into an immutable versioned cache, an offline path for air-gapped
machines, and an honest capability model so that filename and lexical search are
available before any asset exists ([ADR-0018](../adr/0018-lexical-first-availability.md)).

The security shape matters as much as the mechanics. The client trusts **only
the manifest bytes compiled into it** (ADR-0042). It fetches no manifest, key,
or signature at runtime, and it installs no byte whose SHA-256 that manifest
does not pin. The binary is the root of trust, as it was for the compiled-in
public key of v0.4. Publishing runs in CI with the job's own GitHub token and
no other secret. A failed update must never destroy a working installation, and
a failed download must never panic or half-install. The publisher itself is
code (`tools/seeky-publish`) that WP-6.1 writes and tests against a fake store.
Publishing the asset release, merging the manifest, and signing the installer
are **maintainer actions** (R32), not work an agent may perform.

Done, for the user, means: install, search lexically at once, watch a compact
progress indicator, and then get semantic results — offline afterwards, and with
an offline bundle path for machines that never see the network. Done, for the
engine, means a fault-injection suite proves resume, checksum
rejection, refusal of anything the embedded manifest does not pin, atomic
install, crash consistency, repair, bundle import and removal,
capability transitions, and request privacy, all hardware-free.

## 2. Scope

- **In:** the asset manifest schema v2 and its compile-time pinning contract
  (ADR-0042); the CI-only publish contract to a GitHub release and the
  repo-hygiene rules that keep credentials out; `seeky-provision` (resumable
  content-addressed download, hash verification, atomic install, versioned
  cache, repair, offline
  bundle import/removal, free-space checks, typed failures); the non-shipping
  publisher `tools/seeky-publish` with its fake-store tests; the capability
  state machine and per-root semantic coverage; removal of the Gety dependency,
  the bundled OpenVINO IR, and the model LFS rule; PDFium in the installer; the
  licence/notice metadata and the third-party notices data; the provisioning
  record used by the maintainer's clean-VM validation.
- **Out:**
  - model selection, export, quantization, and the `model.json` schema —
    SPEC-0005 §4.1 owns it; this spec downloads and hash-pins the file, it does
    not parse the model's behavior;
  - execution-provider choice and compiled caches — SPEC-0012 owns them; the
    provisioner only installs EP libraries and reports them as assets;
  - index storage, generations, and vector-space keys — SPEC-0006 owns them;
    the provisioner reports the installed asset set; `seeky-engine` compares it
    with the generation recipe;
  - the installer formats, the app-binary signing certificate, the update
    manifest, and key custody/rotation procedure — SPEC-0015 (release,
    packaging, and signing) owns them; this spec fixes what the client trusts;
  - first-run UI copy, the progress indicator, the notices view, and the
    provider/settings screens — SPEC-0014 owns them;
  - clean-VM validation and the traffic-capture review — WP-6.6, maintainer;
  - any provisioning web service, local HTTP server, or public CLI — forbidden
    by ADR-0008; the provisioner is a library driven by the shell.

## 3. Requirements (EARS)

Status: `Open` → `Implemented (WP-6.x)` → `Verified` (gate passed, report
linked).

### 3.1 WP-6.1 — manifest v2, compile-time pinning, CI-only publishing

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0013-R1 | The asset manifest shall be JSON with `"schema": 2`, a channel, a `manifest_id`, a generation timestamp, `minimum_app_version`, an optional `signing_key_id` (absent in a pinned manifest, ADR-0042), and an `assets` array where each asset carries an ID, class, version, provider, platform and hardware requirements, licence and notice references, and one or more `files` entries with a relative POSIX install path, byte size, SHA-256, and role; the publisher shall emit it in canonical form, and the client shall trust only the bytes compiled into the build (R2, §4.1); parsing shall be strict (`deny_unknown_fields`), and shall reject an unknown schema version, an absolute URL or path, any `..` segment, a duplicate asset ID, a duplicate file SHA-256 with different sizes, and a missing `model_json` role for a model asset, with typed errors. | unit `manifest_v2_roundtrips`; unit `manifest_without_signing_key_id_parses`; unit `manifest_rejects_unknown_schema_and_field`; unit `manifest_rejects_absolute_or_traversal_path`; unit `manifest_rejects_duplicate_asset_id`; property `manifest_parser_never_panics` | Implemented (WP-6.1 rework, ADR-0042) |
| SPEC-0013-R2 | A release build shall trust exactly one asset manifest per channel: the exact bytes of the committed `crates/seeky-provision/manifests/<channel>.json`, compiled into the binary. The provisioner shall never fetch a manifest, a signature, or a key at runtime, and shall plan, download, install, or activate only files that this manifest names by SHA-256. In a release build, a manifest from any other source (a bundle, a development override, a file on disk) shall be refused with `ManifestRejected` before any of its fields is used. | unit `release_build_trusts_only_the_embedded_manifest`; unit `file_not_pinned_by_the_embedded_manifest_is_refused`; unit `foreign_manifest_is_rejected_in_release`; inspection `no_runtime_manifest_key_or_signature_fetch`; inspection `embedded_manifest_equals_the_committed_file` | Implemented (WP-6.1 rework, ADR-0042) |
| SPEC-0013-R3 | A development override that names another manifest file or another asset source shall exist in debug builds only, shall require an explicit flag, shall emit a prominent warning, and shall be recorded in diagnostics. The v0.4 Ed25519 verifier may remain in the crate for a future remote catalog, but no release code path shall call it, and re-enabling a runtime-fetched or signed manifest shall require a new ADR. | `dev_override_is_absent_in_release_build` (compilation test); unit `dev_override_warns_and_is_recorded`; inspection `release_path_does_not_call_the_signature_verifier` | Implemented (WP-6.1 rework, ADR-0042) |
| SPEC-0013-R4 | The repository, the client binary, and any developer machine shall contain no publish credential, private key, or account token; the only write credential shall be the GitHub token of the maintainer-triggered asset publish job, scoped to `contents: write` for that job only, and `seeky-provision`'s dependency graph shall contain no write-capable client. | inspection `no_private_key_material_in_repository` (key-pattern scan in CI); inspection `seeky_provision_has_no_publish_credential`; inspection `publish_job_uses_only_the_job_token` | Implemented (WP-6.1 rework, ADR-0042) |
| SPEC-0013-R5 | Publishing shall be implemented by `tools/seeky-publish`, a non-shipping workspace member (`publish = false`, never a dependency of the app), behind a release-store trait with a hermetic fake. When it publishes, it shall hash every file and upload each one as an asset named by its lowercase SHA-256 hex to the *draft* GitHub release `assets-<manifest_id>`. It shall refuse to replace an existing asset name, and it shall re-download and re-hash every uploaded file before it writes the manifest. It shall write the manifest last, as the repository file `crates/seeky-provision/manifests/<channel>.json`, for a pull request. It shall refuse an asset that lacks licence or notice metadata (R25) or whose licence is not ADR-0022-allowed. | tests in `tools/seeky-publish`: `publish_refuses_asset_replacement`; `publish_verifies_by_redownload_before_writing_the_manifest`; `publish_rejects_asset_without_notice`; `publish_writes_the_manifest_after_the_assets`; `publish_names_assets_by_sha256` (all against the fake store, no network) | Implemented (WP-6.1 rework, ADR-0042) |
| SPEC-0013-R6 | The manifest shall let the client select a default set for a hardware profile - ONNX Runtime CPU, the CPU embedder variant, and the CPU reranker variant - and that set shall fit D2 (≤ 350 MB), the installer payload shall fit D1 (≤ 200 MB, ADR-0062), and the CPU OCR pack shall fit O3 (≤ 150 MB); a miss shall be reported in the provisioning report, never hidden. | gates D1, D2, O3 (§6.2); unit `default_set_selection_is_profile_deterministic` | Implemented (WP-6.1) |
| SPEC-0013-R7 | When a manifest's `minimum_app_version` exceeds the running app, or an asset's platform or hardware requirement does not match, the engine shall not download it: an incompatible app version shall refuse the manifest as a whole and keep the current set, while an unmatched asset shall be skipped and reported, without failing the rest of the set. | unit `newer_minimum_app_version_keeps_current_set`; unit `unmatched_platform_asset_is_skipped_not_failed` | Implemented (WP-6.1) |

### 3.2 WP-6.2 — `seeky-provision`: download, verify, install, cache, repair, bundle

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0013-R8 | The provisioner shall download into a per-attempt temporary file, resume from a recorded offset with an HTTP range request, restart cleanly when the server ignores the range, retry a transient transport or server failure with bounded exponential backoff and jitter up to `provisioning.retry_limit` attempts per file (default `3`: the initial attempt plus two retries, the same number R9 uses), never write more than the declared byte size, and never expose a partial file as an installed asset. | unit `interrupted_download_resumes_from_offset`; unit `server_ignoring_range_restarts_cleanly`; unit `download_never_exceeds_declared_size`; unit `retry_backoff_is_bounded_and_jittered`; unit `retry_stops_at_the_configured_attempt_limit` | Implemented (WP-6.2) |
| SPEC-0013-R9 | The provisioner shall verify the SHA-256 of every downloaded file against the manifest (and a model's `model.json` against its pinned hash) before it is installed; a mismatch shall delete the temporary file and retry within the same `provisioning.retry_limit` attempt budget as R8, then fail with a typed `ChecksumMismatch` that names the asset and the file role but never a path. | unit `checksum_mismatch_retries_then_fails_at_the_attempt_limit`; unit `checksum_error_names_role_not_path`; unit `verified_file_is_installed` | Implemented (WP-6.2) |
| SPEC-0013-R10 | The provisioner shall install atomically: flush the verified file, rename it into the immutable versioned cache, then replace `provisioned.json` by a temp-file-and-rename atomic write; a crash at any point shall leave the previous set fully usable and no half-installed asset visible, and a torn or unparsable `provisioned.json` shall be ignored and rebuilt from the cache rather than abort startup. | unit `crash_before_rename_leaves_no_install`; unit `crash_after_rename_before_metadata_write_is_recovered`; unit `torn_provisioned_json_is_rebuilt_from_cache`; integration `previous_set_survives_failed_update` | Implemented (WP-6.2) |
| SPEC-0013-R11 | Installed assets shall live at `<data-dir>/assets/<class>/<asset-id>/<version>/` and be immutable; a superseded version shall be removed only after the new set is verified and activated and no live index generation references it (SPEC-0006 §4.1 ownership), and `provisioned.json.previous` shall be cleared by the same atomic metadata write that permits that removal, so a rollback target is either a complete installed set or `null` and never a path to deleted files. | unit `superseded_version_removed_only_after_verification`; unit `previous_is_cleared_in_the_write_that_permits_removal`; unit `rollback_target_is_never_a_missing_set`; unit `cache_path_is_derived_from_ids_not_manifest_strings`; integration `previous_set_is_reusable_after_failed_update` | Implemented (WP-6.2) |
| SPEC-0013-R12 | When repair runs, the provisioner shall re-hash every installed asset named by the active set, re-download only the missing or corrupt ones, leave other versions untouched, and report a per-asset outcome; repair shall not interrupt lexical search. | unit `repair_redownloads_corrupt_asset`; unit `repair_skips_valid_assets`; unit `repair_never_touches_other_versions`; integration `search_stays_available_during_repair` | Implemented (WP-6.2) |
| SPEC-0013-R13 | When the user imports an offline bundle (a ZIP whose entries are named by lowercase SHA-256 hex, §4.7), the provisioner shall install only the entries whose name and computed SHA-256 both equal a file of the embedded manifest. It shall reject an entry that escapes the bundle root (zip-slip) and report every other entry as ignored, without installing it. It shall install the verified files atomically under the same cache rules, and offer removal of bundle-provided assets that the active set does not require. | unit `offline_bundle_import_installs_verified_assets`; unit `tampered_bundle_is_rejected`; unit `bundle_entry_not_in_the_manifest_is_ignored`; unit `bundle_zip_slip_is_rejected`; unit `bundle_removal_keeps_required_assets` | Implemented (WP-6.2 rework, ADR-0042) |
| SPEC-0013-R14 | Before starting a download, the provisioner shall compute the remaining bytes for the selected set after subtracting already-valid assets and verify free space with a defined margin; insufficient space shall fail with `InsufficientSpace { required_bytes, available_bytes }` before any download begins. | unit `insufficient_space_fails_before_download`; unit `space_check_subtracts_already_valid_assets` | Implemented (WP-6.2) |
| SPEC-0013-R15 | Every request the provisioner makes shall be `<source>/<sha256>` for a file the embedded manifest pins, where `<source>` is a compile-time source (§4.8), plus only the transport headers that a ranged fetch needs (`Range`, a fixed product token without a machine identifier). A redirect shall be followed only to an HTTPS URL. No request, log record, or error shall contain document content, a file name, a user path, a hardware serial, or an installation identifier. | unit `requests_contain_only_static_fields` (fake transport records URL and headers); unit `request_url_is_source_plus_sha256`; unit `redirect_to_non_https_is_refused`; unit `user_paths_never_reach_requests_or_logs`; inspection `no_installation_identifier_is_generated`; traffic capture reviewed in WP-6.6 | Implemented (WP-6.2 rework, ADR-0042) |
| SPEC-0013-R16 | The provisioner shall express every failure as a typed error (`Offline`, `ManifestUnavailable`, `ManifestInvalid`, `ManifestRejected`, `ChecksumMismatch`, `UnsupportedPlatform`, `InsufficientSpace`, `VersionMismatch`, `Busy`, `Io`) that names the asset and the actionable next step, and shall never panic on a malformed manifest, bundle, or response. | unit `provision_errors_are_typed_and_actionable`; unit `error_text_contains_no_path_or_content`; fuzz `provision_parser_never_panics` | Implemented (WP-6.2 rework, ADR-0042) |

### 3.3 WP-6.3 — capability model, coverage, lexical-first

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0013-R17 | The engine shall model a capability state (`Unavailable`, `Provisioning`, `Ready`, `Failed{reason}`) for each of filename, lexical, semantic, rerank, OCR, visual, and NPU; filename and lexical shall be `Ready` at install with no provisioned asset, and semantic shall become `Ready` only when the runtime and embedder are installed, hash-verified, and have passed parity-on-load — **SPEC-0005-R17** (implemented, WP-2.1) is the dependency, with SPEC-0012-R6 refining it when WP-5.1 lands. | unit `lexical_is_ready_before_any_asset`; unit `semantic_requires_verified_assets_and_parity`; unit `capability_state_survives_restart_from_installed_set` | Implemented (WP-6.3) |
| SPEC-0013-R18 | When a capability state changes, the engine shall emit exactly one `ProvisionEvent::CapabilityChanged` per transition carrying the capability, the new state, and a typed reason (never a path, content, or identifier), and shall expose the current value through `Provisioner::capabilities()` (§4.3) and `ProvisionOutcome::capabilities`; the event reaches the shell through a provisioner-owned sink implemented by `apps/desktop/src-tauri`, and adding `provisioning_progress` / `capabilities_changed` to SPEC-0002's `EngineEvents` is an additive SPEC-0002 v1.x row proposed in §7 Q11, not assumed here; the v1/v1.1 status and search payloads shall not change — the engine-level `Capabilities` surface is API v2 (SPEC-0002 §2) and is covered by R31. | unit `capability_change_emits_one_event_per_transition`; unit `capability_event_contains_no_paths_or_content`; inspection `v1_status_payload_is_unchanged`; inspection `capability_events_use_the_provisioner_sink` | Implemented (WP-6.3) |
| SPEC-0013-R19 | The engine shall report semantic coverage per root and per active generation as exact counts — passages embedded and passages pending — with `coverage = embedded / total`, `total == 0` yielding `1.0`, and no active semantic generation yielding `0.0` with state `Unavailable` (not an error); coverage shall come from the rows that the store keeps in the transaction of each change (v0.11, SPEC-0006-R64), never from an estimate, a generation that is still being counted (SPEC-0006-R65) shall yield `counting = true`, zero counts, and `0.0` for every root, empty ones included, and one coverage read shall take p95 ≤ 5 ms on `sdc-m` at about 100 000 passages on T1. (v0.12) A passage that a finished source file leaves without a vector on purpose (ADR-0075, SPEC-0008-R31) is neither pending nor part of `total`; until its semantic job is done, it is. | unit `coverage_uses_exact_counts`; unit `coverage_of_empty_root_is_complete`; unit `coverage_without_generation_is_zero`; unit `coverage_is_per_root_and_generation`; unit `counting_coverage_is_never_complete`; gate Coverage poll (§6.2); integration `coverage_read_p95_is_within_budget`; unit `a_folder_of_finished_code_is_fully_covered` | Implemented (WP-6.3) |
| SPEC-0013-R20 | While the semantic capability is not `Ready`, a search request shall return filename and lexical results and no error, shall never substitute a different model, variant, or embedding space for the one the active generation's recipe names, and shall leave the v1 `SearchResponse`/`SearchHit` shape unchanged; the capability state is observable through `ProvisionEvent::CapabilityChanged` and `ProvisionCapabilities` (§4.4), and flags carried on results arrive only with R31 (SPEC-0002 v2). | integration `search_works_during_provisioning`; integration `search_never_uses_a_model_different_from_the_recipe`; inspection `v1_search_response_shape_is_unchanged_during_provisioning` | Implemented (WP-6.3) |
| SPEC-0013-R21 | If an installed asset fails verification or parity, then the dependent capability shall move to `Failed{reason}`, lexical search shall remain available, and the engine shall offer repair without changing the index generation or the vector space. | integration `failed_asset_demotes_capability_and_keeps_lexical`; unit `repair_offer_carries_the_asset_id_not_a_path` | Implemented (WP-6.3) |

### 3.4 WP-6.4 — Gety removal, PDFium, installer size

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0013-R22 | Every runtime, execution-provider library, model, tokenizer, and PDFium build shall be resolved through the asset resolver by asset ID; the workspace shall contain no Gety path discovery, and no environment variable shall influence an asset path in a release build, while documented development overrides remain available to debug builds only. | inspection `no_gety_path_references_in_workspace`; unit `release_build_ignores_path_env_overrides`; unit `pdfium_and_runtime_load_from_asset_ids_only` | Implemented (WP-6.8) |
| SPEC-0013-R23 | The repository shall contain no model weights, no OpenVINO IR, and no Git LFS rule for one; a model is available in a developer build only through the asset resolver or a documented external directory, and the removal shall retire ADR-0007 in the same change by marking it **Deprecated** (the ADR index's own vocabulary: no longer relevant, nothing replaces it) in both ADR-0007's status line and the index. | inspection `no_model_weights_or_ir_in_git`; inspection `no_model_lfs_rule`; inspection `adr_0007_is_marked_deprecated` (status line and index) | Implemented (WP-6.4) |
| SPEC-0013-R24 | Tier-0 extraction dependencies that lexical search needs — PDFium in particular — shall ship inside the installer and load from the application directory by absolute path, so that filename and lexical search work on a machine with no network and no provisioned asset, and the installer shall fit D1. | gate D1 (§6.2); integration `lexical_search_on_a_clean_profile_with_no_assets`; unit `pdfium_loads_from_app_dir_not_path` | Implemented (WP-6.4) |

### 3.5 WP-6.5 — licences, notices, and the no-account rule

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0013-R25 | Every asset in the manifest shall declare its licence (SPDX, ADR-0022 status, licence file, notice file, upstream URL) and the provisioner shall refuse to install an asset whose metadata is missing or whose status is not `allowed` unless the review flag is explicitly set (the same gate as SPEC-0005 `SessionConfig.allow_review_required_license`). | unit `asset_without_licence_or_notice_is_refused`; unit `review_required_asset_needs_explicit_flag`; unit `forbidden_spdx_is_refused` | Implemented (WP-6.5) |
| SPEC-0013-R26 | The engine shall expose a deterministic third-party notices document that covers every installed asset and every compiled-in dependency, ordered by asset ID then dependency name; a release build shall fail if any dependency's licence is in ADR-0022's forbidden set or an installed asset lacks a notice, and a `review_required` asset shall pass only through the explicit review flag of R25 (never silently). The notices **view** is SPEC-0014 / WP-7.6's screen; this spec supplies the data, and the plan's WP-6.5 row is corrected to "notices data" accordingly. | unit `notices_include_every_installed_asset_and_dependency`; unit `notices_are_deterministic_and_stably_ordered`; unit `release_gate_allows_review_required_only_with_the_flag`; test `release_gate_fails_on_forbidden_spdx_or_missing_notice` | Implemented (WP-6.5) |
| SPEC-0013-R27 | The engine shall never request an account, licence key, email address, or activation code, and no provisioning path shall contain an authentication step. | inspection `no_account_or_key_prompt_in_provisioning`; unit `provisioning_flow_has_no_authentication_call` | Implemented (WP-6.5) |

### 3.6 Cross-cutting — budgets, updates, and the clean-VM handoff

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0013-R28 | Provisioning reports shall state, per platform and hardware profile, the exact default first-run download bytes by asset class, the installer payload bytes, and the OCR pack bytes, and shall compare them with D1, D2, and O3 without rounding in the client's favour; a miss shall be reported as a miss. | gates D1, D2, O3 (§6.2); unit `download_report_sums_exact_bytes_per_class` | Open |
| SPEC-0013-R29 | When an app update embeds a newer manifest than the installed set's, the provisioner shall verify compatibility and hashes before activation, keep the previous set until the new one is verified, roll back to it when activation fails, and never self-update the application binary. | integration `newer_manifest_activates_after_verification`; integration `failed_activation_rolls_back_to_previous_set`; inspection `no_self_update_of_app_binary` | Implemented (WP-6.2) |
| SPEC-0013-R30 | The engine shall write a machine-readable provisioning record (manifest ID and digest, channel, installed asset IDs and hashes, capability states, and per-stage timings) into the app data directory for the clean-VM validation, containing no document content, user path, host name, or account data. | unit `provisioning_record_is_complete_and_path_free`; unit `provisioning_record_omits_user_identifiers` | Implemented (WP-6.2) |
| SPEC-0013-R31 | When SPEC-0002 v2 exposes the engine capability surface (WP-4.3), the engine shall publish the provisioner's `ProvisionCapabilities` values there unchanged, without adding a v1/v1.1 field, so that search stages can carry the capability flags the UI needs; until that surface exists this requirement is not implemented and no v1 or v1.1 payload changes. | deferred to WP-4.3: integration `capability_flags_are_reported_on_every_stage` lands with the v2 surface; inspection `v1_v1_1_payload_shapes_unchanged` now | Open |
| SPEC-0013-R32 | Triggering the asset publish workflow, publishing the draft `assets-<manifest_id>` release, merging the manifest pull request, signing the installer, and shipping the app release that embeds a new manifest shall be maintainer actions (AGENTS §4). WP-6.1 and WP-6.2 shall test the publisher against the fake store only, and **no agent-run or unattended job, test, worker, or pipeline step** shall publish a release, merge the manifest, or generate a key. The publish workflow shall run only on a maintainer trigger (`workflow_dispatch`), and it shall create a draft, never a published release. | inspection `publish_job_has_a_maintainer_trigger_only`; inspection `publish_job_creates_a_draft_release`; inspection `no_key_generation_code_in_the_workspace`; all publish tests use the fake store (R5) | Open |

### 3.7 WP-6.8 — Opt-in WebGPU acceleration pack (ADR-0053)

R33–R38 were the v0.7 CUDA requirements. They are **Superseded by
[ADR-0053](../adr/0053-webgpu-replaces-cuda.md)** and were never implemented;
the IDs stay in the record and are never reused. The WebGPU requirements are
R39–R45.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0013-R33 | (Superseded) `LicenseStatus` adds `VendorUserAccepted`, valid solely for the four NVIDIA CUDA/cuBLAS/cuFFT/cuDNN components; terms metadata is required. | — | Superseded (ADR-0053) |
| SPEC-0013-R34 | (Superseded) A second compile-time `NVIDIA_REDIST_ORIGIN` is usable only by `vendor_user_accepted` assets. | — | Superseded (ADR-0053) |
| SPEC-0013-R35 | (Superseded) Every `vendor_user_accepted` archive pins the archive and its members and extracts only named files with containment checks. | — | Superseded (ADR-0053) |
| SPEC-0013-R36 | (Superseded) A local `vendor-acceptances.json` record is checked before any download of a vendor runtime. | — | Superseded (ADR-0053) |
| SPEC-0013-R37 | (Superseded) The CUDA-enabled ORT build and the NVIDIA pack install and remove atomically. | — | Superseded (ADR-0053) |
| SPEC-0013-R38 | (Superseded) The publisher refuses to upload `vendor_user_accepted` files and reports CUDA pack sizes. | — | Superseded (ADR-0053) |
| SPEC-0013-R39 | The WebGPU pack shall be a normal Seeky `ExecutionProvider` asset (`ep/webgpu/<version>`, version `0.6.x` for the first release) on the `assets-<manifest_id>` release, with one `AssetFile` per platform file carrying its `role`, POSIX-relative `path`, `bytes`, and `sha256`; its licence shall be `allowed` (MIT) and it shall use the standard Seeky content-addressed origin (`<source>/<sha256>`, R15), with no second origin, no vendor terms, and no archive-member extraction. The pack's `NOTICE` shall name ONNX Runtime, Dawn, DXC, and the Agility SDK files it carries. | unit `webgpu_pack_is_a_normal_allowed_asset`; unit `webgpu_pack_files_are_content_addressed`; inspection `webgpu_pack_has_no_vendor_origin_or_terms`; inspection `webgpu_pack_notice_names_dawn_dxc` | Implemented (WP-6.8) |
| SPEC-0013-R40 | The manifest shall select the WebGPU files for the host platform: Windows x64 carries `onnxruntime_providers_webgpu.dll`, `dxcompiler.dll`, and the optional Agility files (`D3D12Core.dll`, `d3d12SDKLayers.dll`); Linux x64 carries `libonnxruntime_providers_webgpu.so` and does **not** bundle the system `libvulkan.so.1`; macOS arm64 carries `libonnxruntime_providers_webgpu.dylib`. A pack with no file for the host platform, or with a file for another platform, shall be refused at planning with a typed error; Windows arm64 and Linux arm64 remain unoffered in 1.0. | unit `webgpu_pack_selects_windows_x64_files`; unit `webgpu_pack_selects_linux_x64_system_vulkan`; unit `webgpu_pack_selects_macos_arm64_dylib`; unit `webgpu_pack_refuses_unsupported_host` | Implemented (WP-6.8) |
| SPEC-0013-R41 | Installing the WebGPU pack shall download, verify, and stage every pack file under `tmp/`, then publish the plugin directory and update `provisioned.json` in a single atomic rename only after every file passes verification; a failure, cancellation, or crash leaves the previous installed set untouched. Removing the pack shall atomically remove its `provisioned.json` entries and plugin directory while keeping the CPU ONNX Runtime 1.32.x asset and every model intact, so the next start returns to CPU with no reindex; removing while an install is in progress shall be serialized by the provisioner lock (`Busy`, §5.7). The core runtime is never swapped by this pack (ADR-0053 decision 5). | unit `webgpu_pack_install_is_atomic`; fault injection `partial_webgpu_pack_install_leaves_previous_set_untouched`; unit `webgpu_pack_removal_preserves_cpu_runtime_and_models`; fault injection `webgpu_removal_during_install_returns_busy` | Implemented (WP-6.8) |
| SPEC-0013-R42 | `tools/seeky-publish` shall upload the WebGPU pack files as normal `allowed` assets, write their pins into the channel manifest, and report the pack's exact download and installed bytes per platform separately outside D2 (ADR-0037); it shall not have a `vendor_user_accepted` upload-refusal path in 1.0. | test in `tools/seeky-publish`: `publish_uploads_webgpu_plugin_as_allowed_asset`; unit `webgpu_pack_sizes_reported_separately_outside_d2`; inspection `no_vendor_user_accepted_publish_path` | Implemented (WP-6.8) |
| SPEC-0013-R43 | The standard ONNX Runtime `runtime/onnxruntime/1.32.0` asset shall be the CPU and WebGPU runtime for every build (the same shared library, no per-provider core-runtime swap), pinned by `sha256` and by the `ort` 2.0.0-rc.15 / API-31 binding; a `hw-tests` build check shall prove the CPU execution provider of this runtime reproduces the previous CPU reference vectors before the upgrade ships. | unit `onnxruntime_asset_is_1_32_for_cpu_and_webgpu`; `hw-tests` `cpu_provider_of_1_32_matches_previous_reference`; inspection `no_second_ort_runtime_asset` | Implemented (WP-6.8; the `hw-tests` CPU-parity check is `cpu_provider_of_1_32_matches_previous_reference` in `crates/seeky-infer/tests/ort_runtime_132.rs`, which the hardware lane runs) |
| SPEC-0013-R44 | The 1.0 workspace and shipped manifest shall contain no `vendor_user_accepted` licence status, `NVIDIA_REDIST_ORIGIN`, `vendor-acceptances.json`, vendor archive/member extraction, CUDA pack asset, or CUDA runtime asset; historical R33–R38 remain as Superseded records only. | inspection `no_cuda_or_vendor_runtime_asset_in_1_0`; unit `license_status_has_no_vendor_user_accepted`; unit `manifest_rejects_nvidia_origin` | Implemented (WP-6.8) |
| SPEC-0013-R45 | Before the WebGPU pack is offered, the WP-5.11 gate report shall record the exact archive and installed bytes for Windows x64, Linux x64, and macOS arm64, and the provisioner's R28 report shall include the WebGPU pack separately from D2. | unit `webgpu_pack_sizes_are_reported_per_platform`; gate WebGPU 1.0 pack (§6.2, WP-5.11) | Implemented (WP-5.11, [U4 report](../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md) pack-bytes table) |
| SPEC-0013-R46 | When the first-run plan is computed for a host whose platform is one ADR-0053 decision 4 offers for 1.0 and whose GPU probe finds a supported GPU, the plan shall include the platform-matching `ep/webgpu/*` asset beside the default CPU set; on every other host the plan shall be exactly the CPU-only plan. The probe shall download nothing, load no runtime, and touch no network, so the plan still works on a machine where nothing has been provisioned; the pack stays a hardware-conditional companion asset outside D2 (ADR-0037), reporting its own size, and adding it to the plan shall select no provider by itself. | integration `first_run_plan_includes_webgpu_only_when_supported_gpu_present`; `default_set_selection_is_profile_deterministic` stays green | Implemented |
| SPEC-0013-R47 | If fetching, verifying, or activating the WebGPU asset fails during a first-run apply, then the apply shall fail open in the CPU-first direction: the CPU runtime, embedder, and OCR assets shall still be downloaded, verified, and activated, the WebGPU failure shall be recorded as a typed refusal and shown in diagnostics, and the apply shall report success for the CPU set. It shall not retry in a loop, shall not fail the default set, and the next start shall run on CPU until the pack is present and valid; a successful first-run apply on a capable host shall record the installed pack in the provisioning record of R30. | integration `first_run_apply_fails_open_to_cpu_when_webgpu_download_fails`; unit `webgpu_failure_is_a_typed_refusal_and_keeps_the_cpu_set` | Implemented |
| SPEC-0013-R48 | (v0.13, [ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md)) The app shall embed a second list, `manifests/replaced.json`, with the full entries of the packs that the manifest does not name any more and that an installation may still have. An installed asset of this list is *replaced* and not unknown: the notices (R26), the list of packs, repair (R12), and the rebuild of the installed set from the files (§5.3) shall treat it like one of the manifest. When a complete replaced pack and a complete pack of the manifest with the same class are both there, a rebuild shall take the replaced one: a change that was proved deletes it, so the new one counts as not proved yet (R49). Nothing shall ever be downloaded from this list, and no id shall be in both lists. When the files of a replaced pack are damaged, repair shall fetch none of them and shall offer the pack that replaces it, except for the files of R52. An installed asset in neither list shall stay an error of the notices. | unit `notices_cover_a_replaced_pack`; unit `repair_checks_a_replaced_pack_by_its_recorded_hashes`; unit `a_damaged_replaced_pack_offers_the_new_one`; unit `a_rebuild_finds_a_replaced_pack`; unit `a_rebuild_takes_the_old_pack_while_the_new_one_is_not_proved`; unit `a_replaced_pack_is_never_downloaded`; unit `an_unknown_asset_without_a_replacement_is_still_refused`; unit `no_pack_is_in_both_lists` | Implemented (plan `2026-12-27-sumoocr-default`, S2.6 and S2.7) |
| SPEC-0013-R49 | (v0.13, [ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md)) When an apply replaces an installed OCR pack with another one, the new pack shall prove itself after its hashes are verified and before the installed set names it: the engine loads its model on the processor and reads the page of the speed test, which counts as read with at least 10 lines, as in SPEC-0012-R59. Until then the old pack shall stay installed and in use. This holds for every apply, also one that installs other assets, and for files that an earlier, interrupted apply has left. When the model does not load or does not read the page while the runtime works, the old pack shall stay in the set, the new files shall be deleted, the other assets shall be installed all the same, and the outcome shall name the refused pack. When the proof cannot be made (no runtime, too little memory), the old pack shall stay and the new files too. A replaced folder of which Windows still holds a file shall not fail the apply; at a later start the app shall remove the folders of replaced and of refused packs that the installed set does not name, and no other folder. | unit `the_old_ocr_pack_stays_until_the_new_one_has_read_a_page`; unit `a_new_ocr_pack_that_does_not_load_is_refused_and_the_rest_is_installed`; unit `a_proof_that_cannot_be_made_keeps_both_packs`; unit `files_of_an_interrupted_apply_are_proved_too`; unit `a_first_ocr_pack_needs_no_proof`; unit `a_locked_folder_of_a_replaced_ocr_pack_does_not_fail_the_update`; unit `a_left_folder_of_a_replaced_pack_goes_at_a_later_start`; integration `ocr_reads_with_the_old_pack_until_the_new_one_has_read_a_page`; integration `the_new_ocr_pack_reads_the_next_pass_without_a_restart` | Implemented (plan `2026-12-27-sumoocr-default`, S2.2 and S2.8) |
| SPEC-0013-R50 | (v0.13, [ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md)) When OCR is on and the installed OCR pack is a replaced one, the engine shall download and install the OCR pack of the manifest by itself, and nothing else: in the background, once after each start of the app and when the user turns OCR on, until it succeeds. It shall not do so when OCR is off, when no OCR pack was installed, or when the ONNX Runtime of the manifest is not installed. It shall change no setting of the user. When it fails, the old pack shall stay in use, and nothing shall try again by itself before the next start; turning OCR on and the button of SPEC-0014-R157 are the other tries. A pack that failed its proof (R49) shall not be downloaded again by the same version of the app, unless the user asks for it. Only one installation, repair, or removal shall run at a time: the update shall wait while one runs, an action of the user shall end a download of the update, and an action during the proof or the change of the pack shall wait for it and then run; neither shall be refused as `Busy`. | integration `a_replaced_ocr_pack_in_use_is_updated_after_the_start`; integration `turning_ocr_on_starts_the_waiting_update`; integration `a_failed_ocr_update_keeps_the_old_pack_and_waits_for_the_next_start`; integration `no_ocr_update_when_ocr_is_off_or_was_never_installed`; integration `an_ocr_update_waits_for_the_runtime_of_the_manifest`; integration `an_ocr_update_downloads_nothing_else`; integration `an_ocr_update_keeps_the_switches_of_the_user`; integration `a_new_ocr_model_that_does_not_load_leaves_the_old_pack_and_is_not_downloaded_again`; unit `another_version_of_the_app_tries_a_refused_pack_again`; integration `an_action_of_the_user_ends_the_download_of_the_ocr_update`; integration `an_action_during_the_change_of_the_pack_waits_and_then_runs`; integration `the_ocr_update_waits_for_another_installation` | Implemented (plan `2026-12-27-sumoocr-default`, S2.3 and S2.9) |
| SPEC-0013-R51 | (v0.14, [ADR-0133](../adr/0133-a-text-pack-with-the-same-model-is-renewed-by-itself.md)) When an apply installs a pack and an installed pack of the same class has a file with the same size and SHA-256, the provisioner shall take that file from the installed pack and not download it: as a hard link, or as a copy where the drive has none, under a scratch name that no download writes to. The file shall pass the check of its hash (R9) before it is installed, and one that cannot be taken or does not pass shall be downloaded. The bytes of a plan, and the free space that it asks for, shall count only the files that no installed pack has with the right size; the hash is checked in the apply. The installed pack shall not change. | unit `an_unchanged_file_is_taken_from_the_installed_pack`; unit `a_damaged_unchanged_file_is_downloaded`; unit `the_plan_counts_only_what_has_to_be_downloaded` | Open (plan `2026-12-28-usual-meaning-range`, S2.1) |
| SPEC-0013-R52 | (v0.14, [ADR-0133](../adr/0133-a-text-pack-with-the-same-model-is-renewed-by-itself.md)) When the installed text pack is a replaced one (R48), and the pack of the manifest that replaces it has the same files by role and hash except for the roles `model_json`, `parity`, `license`, `notice`, and `third_party_notice`, the engine shall install the new pack by itself, and nothing else: in the background, once after each start of the app, until it succeeds, in its turn as in R50. It shall not do so when no text pack is installed or when another file differs, and it shall end before its first request when a file that both packs have is damaged or cannot be taken (R51). It shall queue no job, make no vector again, and change no setting and no measurement. The loaded model and the folder of the old pack shall stay until the app ends, whichever apply replaced the pack; the next start shall use the new pack and remove the old folder (R49). No clean-up shall remove the folder of the text model that this run of the engine has opened. It shall send no event to the interface, and a replaced text pack with the same model shall count as installed in the plan that the interface shows (SPEC-0014-R157), also while the OCR pack is a replaced one, unless one of its files is missing or has another size; when the pack that the engine opened has lost a file, the engine shall use the pack that was installed since at once. When it fails, the old pack shall stay in use, with a line in the log, and nothing shall try again before the next start. Repair (R12) shall fetch each damaged file of a replaced pack from the entry of the pack that replaces it when that entry names a file of the same role with the same hash; when a damaged file is left, it shall offer that pack (R48). | unit `repair_fetches_the_files_that_the_manifest_still_names`; unit `the_shown_plan_counts_a_replaced_text_pack_as_installed`; unit `two_replaced_packs_show_no_card`; unit `a_replaced_text_pack_with_a_missing_file_is_offered_again`; unit `the_folder_of_a_replaced_text_pack_stays_until_the_next_start`; unit `a_late_sweep_keeps_the_text_folder_in_use`; unit `a_renewal_is_due_only_for_the_same_model`; unit `a_damaged_text_pack_is_not_renewed`; integration `a_text_pack_with_the_same_model_is_renewed_after_the_start`; integration `a_renewal_makes_no_vector_again`; integration `a_failed_renewal_keeps_the_text_pack_and_waits_for_the_next_start`; integration `another_text_model_is_never_installed_by_itself`; integration `a_new_text_pack_is_used_at_once_when_the_opened_one_has_lost_a_file` | Open (plan `2026-12-28-usual-meaning-range`, S2.2 and S2.3) |

## 4. Interfaces

Shapes are normative; private helper names are not. Public types live in
`seeky-core` (dependency limit unchanged, SPEC-0001-R14); the manifest, HTTP,
hashing, archive (and the dormant signature-verification, R3) crates are dependencies of
`seeky-provision` only (SPEC-0001 §4.4). `seeky-provision` depends on
`seeky-core` and on no other internal crate; `seeky-engine` composes it with
`seeky-store`.

`HardwareProfile`, `CpuIsaLevel`, and `ProviderId` are owned by SPEC-0012
§4.1–§4.2 (the other Draft in this lane); this spec only consumes them. They are
pure data types with no behavior, so if WP-6.2 lands before WP-5.1 it adds them
exactly as SPEC-0012 defines them and WP-5.1 reuses them — the plan's WP-6.2
dependency (WP-6.1) does not change and no definition is duplicated.

### 4.1 Manifest v2 (normative example)

```json
{
  "schema": 2,
  "channel": "stable",
  "manifest_id": "stable-2026.12.01",
  "generated_at": "2026-12-01T00:00:00Z",
  "minimum_app_version": "0.6.0",
  "assets": [
    {
      "id": "runtime/onnxruntime/1.22.0",
      "class": "runtime",
      "version": "1.22.0",
      "provider": "cpu",
      "platform": { "os": "windows", "arch": "x86_64", "isa_min": "avx2" },
      "hardware": null,
      "license": { "spdx": "MIT", "status": "allowed",
                   "license_file": "licenses/runtime-onnxruntime/LICENSE.txt",
                   "notice_file": "licenses/runtime-onnxruntime/NOTICE.txt",
                   "upstream_url": "https://example.invalid/onnxruntime" },
      "files": [
        { "role": "runtime_lib", "path": "runtimes/onnxruntime/1.22.0/windows-x64/onnxruntime.dll",
          "bytes": 14877304, "sha256": "<64 lowercase hex>" }
      ]
    },
    {
      "id": "embed/example-multilingual/2026.12",
      "class": "embedding-model",
      "version": "2026.12",
      "provider": "cpu",
      "platform": { "os": "any", "arch": "any", "isa_min": null },
      "hardware": null,
      "license": { "spdx": "Apache-2.0", "status": "allowed",
                   "license_file": "licenses/embed-example/LICENSE.txt",
                   "notice_file": "licenses/embed-example/NOTICE.txt",
                   "upstream_url": "https://example.invalid/models/example" },
      "files": [
        { "role": "model_json", "path": "models/embedding/example/2026.12/model.json",
          "bytes": 9124, "sha256": "<64 lowercase hex>" },
        { "role": "tokenizer", "path": "models/embedding/example/2026.12/tokenizer.json",
          "bytes": 4201920, "sha256": "<64 lowercase hex>" },
        { "role": "onnx", "path": "models/embedding/example/2026.12/text_int8.onnx",
          "bytes": 130099079, "sha256": "<64 lowercase hex>" },
        { "role": "parity", "path": "models/embedding/example/2026.12/parity_text.jsonl",
          "bytes": 18432, "sha256": "<64 lowercase hex>" }
      ]
    }
  ]
}
```

Rules:

- The trusted artifact is the exact byte sequence of the committed
  `crates/seeky-provision/manifests/<channel>.json`, compiled into the build
  (R2, ADR-0042). Canonicalisation is the publisher's job. A pinned manifest
  has no `signing_key_id`; the field is optional and reserved for a future
  remote catalog (R3).
- This schema refines [architecture §5](../architecture/distribution-and-provisioning.md):
  the sketch's per-asset `url`/`size`/single file becomes `files[]` with
  `path`/`bytes` (a model has several files: `model_json`, tokenizer, ONNX,
  parity, notices), `manifest_id` is added for identity, and the optional
  `signing_key_id` is reserved (R3). The lower document is corrected in the same change
  (§7 Q1).
- `path` is relative and POSIX-separated, and names the file inside its asset
  directory (R11). It is never part of a URL. A file is fetched as
  `<source>/<sha256>` from the compile-time sources (§4.8), which by default is
  the GitHub release `assets-<manifest_id>` of this repository. Absolute URLs
  are rejected in the manifest.
- A model asset names its `model.json` with the `model_json` role, whose
  `sha256` is the pin; the file is downloaded and verified like any other and
  parsed by SPEC-0005's schema. The manifest does not embed the model manifest.
- `class` ∈ `runtime | execution-provider | embedding-model | reranker-model |
  ocr-pack | visual-pack | notices`.
- `assets[]` lists **redistributed** assets only. The OS-native OCR component of
  [SPEC-0009](SPEC-0009-ocr-asset-pack.md) §7.1 A-4 is a capability identity
  (§4.4), never an asset entry: it has no `files[]`, no `license`/`notice`
  record, no version pin, and no hash in this manifest (v0.4).

### 4.2 Client-side types (in `seeky-core`)

```rust
pub struct AssetId(pub String);          // e.g. "embed/example-multilingual/2026.12"

pub enum AssetClass { Runtime, ExecutionProvider, EmbeddingModel, RerankerModel, OcrPack, VisualPack, Notices }
pub enum FileRole {
    RuntimeLib, RuntimeData, RuntimeAuxiliary,
    ModelJson, Tokenizer, Onnx, Parity,
    License, Notice, ThirdPartyNotice, Other,
}

pub struct AssetFile { pub role: FileRole, pub path: String, pub bytes: u64, pub sha256: [u8; 32] }

pub struct PlatformReq { pub os: PlatformOs, pub arch: PlatformArch, pub isa_min: Option<CpuIsaLevel> }
pub struct HardwareReq { pub vendor: String, pub driver_min: Option<String> }

pub struct AssetEntry {
    pub id: AssetId, pub class: AssetClass, pub version: String, pub provider: String,
    pub platform: PlatformReq, pub hardware: Option<HardwareReq>,
    pub license: AssetLicense, pub files: Vec<AssetFile>,
}

pub struct AssetLicense {
    pub spdx: String, pub status: LicenseStatus,       // Allowed | ReviewRequired
    pub license_file: String, pub notice_file: String, pub upstream_url: Option<String>,
}

// The WebGPU pack is `class = ExecutionProvider`, `license.status = Allowed`,
// and one or more `AssetFile`s selected by `platform` (R39–R40). There is no
// vendor terms type, archive spec, or local acceptance record in 1.0 (R44).

pub struct AssetManifest {
    pub schema: u16,               // must equal 2
    pub channel: String,
    pub manifest_id: String,
    pub generated_at: String,      // RFC 3339 UTC
    pub minimum_app_version: String,
    pub signing_key_id: Option<String>, // absent in a pinned manifest (ADR-0042)
    pub assets: Vec<AssetEntry>,
}
```

### 4.3 Provisioner surface (`seeky-provision`)

```rust
pub struct ProvisionConfig {
    pub data_dir: PathBuf,          // -> assets/ below
    pub sources: Vec<String>,       // compile-time in release (§4.8); file URL = <source>/<sha256>
    pub app_version: String,
    pub channel: String,
    pub dev_manifest: Option<PathBuf>, // debug builds only (R3); absent in release
}

/// Everything that touches the network goes through this trait so tests are
/// hermetic. The real implementation and its crate are chosen in WP-6.2 and
/// must pass ADR-0022. Implementations must be `Send + Sync + 'static`: the
/// download queue runs on a worker pool, and each `GetResponse` body is read on
/// the worker that owns it.
pub trait HttpTransport: Send + Sync + 'static {
    fn get(&self, url: &str, req: GetRequest) -> Result<GetResponse, TransportError>;
}

/// `range` is an inclusive `(first, last)` byte range. `if_none_match` is unused
/// since v0.5, because no manifest is fetched. A server that ignores a range is
/// detected from the response, never assumed (R8).
pub struct GetRequest { pub range: Option<(u64, u64)>, pub if_none_match: Option<String> }

pub struct GetResponse {
    pub status: u16,                       // 200, 206, or 304
    pub body: Box<dyn Read + Send>,
    pub etag: Option<String>,
    pub content_range: Option<(u64, u64)>, // what the server actually sent
    pub content_length: Option<u64>,
}

pub trait Clock: Send + Sync { fn now_unix_s(&self) -> u64; }   // fake in tests

pub struct Provisioner { /* config, transport, clock, verifier, event sink */ }

impl Provisioner {
    pub fn load_cached_or_fetch_manifest(&self) -> Result<VerifiedManifest, ProvisionError>;
    pub fn plan(&self, manifest: &VerifiedManifest, profile: &HardwareProfile) -> Result<ProvisionPlan, ProvisionError>;
    pub fn apply(&self, plan: &ProvisionPlan, progress: &dyn ProgressSink) -> Result<ProvisionOutcome, ProvisionError>;
    pub fn repair(&self, progress: &dyn ProgressSink) -> Result<RepairOutcome, ProvisionError>;
    pub fn import_bundle(&self, path: &Path) -> Result<BundleOutcome, ProvisionError>;
    pub fn remove_bundle(&self, bundle: &BundleId) -> Result<(), ProvisionError>;
    pub fn installed_set(&self) -> InstalledSet;
    pub fn capabilities(&self) -> ProvisionCapabilities;   // current value (R18)
    pub fn write_record(&self) -> Result<(), ProvisionError>;     // R30
    // Opt-in WebGPU pack operations (WP-6.8, R39–R41):
    pub fn install_webgpu_pack(&self, manifest: &VerifiedManifest, profile: &HardwareProfile, progress: &dyn ProgressSink) -> Result<ProvisionOutcome, ProvisionError>;
    pub fn remove_webgpu_pack(&self) -> Result<(), ProvisionError>;
}

pub struct ProvisionPlan {
    pub manifest_id: String, pub manifest_sha256: [u8; 32],
    pub to_download: Vec<AssetEntry>, pub already_valid: Vec<AssetEntry>,
    pub skipped: Vec<(AssetId, SkipReason)>,          // platform/hardware mismatch
    pub required_bytes: u64,
}

pub struct ProvisionOutcome {
    pub installed: Vec<AssetId>, pub verified_sha256: Vec<(AssetId, [u8; 32])>,
    pub bytes_downloaded: u64, pub elapsed_ms: u64,
    pub capabilities: ProvisionCapabilities,
}
```

### 4.4 Capability and coverage types (in `seeky-core`)

```rust
pub enum CapabilityKind { Filename, Lexical, Semantic, Rerank, Ocr, Visual, Npu }
pub enum CapabilityState { Unavailable, Provisioning, Ready, Failed(CapabilityFailure) }

pub enum CapabilityFailure {
    AssetMissing(AssetId), AssetCorrupt(AssetId), ManifestRejected,
    ParityRejected { provider: ProviderId }, UnsupportedPlatform, RepairRequired(AssetId),
}

pub struct ProvisionCapabilities { pub states: Vec<(CapabilityKind, CapabilityState)> }

pub struct RootCoverage {
    pub root_id: String,                  // opaque engine root ID, never a path
    pub generation_id: Option<i64>,
    pub passages_total: u64,
    pub passages_embedded: u64,
    pub coverage: f64,                    // embedded / total; 1.0 when total == 0; 0.0 when no generation
    pub counting: bool,                   // v0.11: still being counted; the counts and coverage are 0
}

/// v0.4: where the OCR capability comes from. SPEC-0009 §4.2 owns this enum and
/// `seeky-core` holds it; it is a resolver/config value, not a manifest entry.
pub enum OcrCapabilityIdentity {
    Asset { asset_id: String, revision: String },     // a provisioned `ocr-pack` asset
    OsComponent { api: String, revision: String },    // the OS API: no manifest, no files[]
}
```

**The OS-native OCR component is a capability, not an asset (v0.4,
[SPEC-0009](SPEC-0009-ocr-asset-pack.md) §7.1 A-4).** The resolver reports it as
`OcrCapabilityIdentity::OsComponent { api, revision }`, resolved from the
capability probe of R17 — `api` names the documented local API and
`revision` is the OS API/build revision the probe reported, which is what
SPEC-0008's provenance then stores (SPEC-0009-R19). Consequences:

- `AssetClass` and `files[]` stay untouched: there is **no** non-redistributed
  or OS-component asset variant, and nothing is fabricated so that the existing
  manifest shape can carry one.
- R25's licence refusal applies to the manifest's redistributed assets only. It
  never asks the OS component for SPDX, licence, or notice metadata it cannot
  have; a `review_required` **asset** still installs only through the explicit
  review flag (R6, R25).
- Nothing about the OS component is downloaded, hashed, signed, repaired, or
  recorded in `provisioned.json` as a release artifact: `plan`, `apply`,
  `repair`, `import_bundle`, and `remove_bundle` never see it, so it adds no
  bytes to D2 and none to the installed set (R11, R28, R30).
- The OCR capability can therefore be `Ready` while the installed set holds no
  OCR asset — R17's model already allows a `Ready` capability with nothing
  provisioned, as filename and lexical are at install — and when the OS API or a
  language pack is missing its state is `Unavailable`/`Failed { reason }` with a
  typed reason, not a manifest error (SPEC-0009-R14, R27).

The engine-level `Capabilities` type (architecture
[overview](../architecture/overview.md) §3) is API v2 and belongs to SPEC-0002's
v2 work (WP-4.3); this spec supplies the provisioner-side values, exposes them
today only through `ProvisionEvent`/`ProvisionCapabilities`, and changes no v1 or
v1.1 signature. R31 records the conditional exposure when that surface lands.

### 4.5 Events

```rust
pub enum ProvisionEvent {
    ManifestFetched { manifest_id: String, digest: [u8; 32], from_cache: bool },
    AssetDownloadStarted  { id: AssetId, bytes: u64 },
    AssetDownloadProgress { id: AssetId, received: u64, total: u64 },
    AssetVerified { id: AssetId, sha256: [u8; 32] },
    AssetInstalled { id: AssetId, version: String },
    AssetSkipped { id: AssetId, reason: SkipReason },
    CapabilityChanged { kind: CapabilityKind, state: CapabilityState },
    ProvisionFailed { id: Option<AssetId>, error: ProvisionErrorKind },
}
```

Events carry asset IDs, byte counts, and states only. `seeky-engine` delivers
them to a **provisioner-owned sink** (`ProvisionEventSink`) that
`apps/desktop/src-tauri` implements and forwards to the shell's
`provisioning-progress` / `capabilities-changed` channels (architecture
overview §6). SPEC-0002's v1 `EngineEvents` (SPEC-0002 §4.1) is not extended by
this spec; adding those two events to it is an additive SPEC-0002 v1.x row
proposed in §7 Q11. The UI is SPEC-0014's.

### 4.6 Cache layout and metadata

```text
<app-data>/assets/
  manifests/<channel>/<manifest-sha256>/manifest.json
                                     /manifest.json.sig
  runtime/<asset-id>/<version>/...
  execution-provider/<asset-id>/<version>/...
  embedding-model/<asset-id>/<version>/...
  reranker-model/<asset-id>/<version>/...
  ocr-pack/<asset-id>/<version>/...
  visual-pack/<asset-id>/<version>/...
  notices/<asset-id>/<version>/{LICENSE.txt,NOTICE.txt}
  cache/ort/...                       (SPEC-0012)
  tmp/<asset-id>/<attempt>.part
  provisioned.json
  provisioning-record.json
```

```json
{
  "format": 1,
  "channel": "stable",
  "manifest_id": "stable-2026.12.01",
  "manifest_sha256": "<64 hex>",
  "assets": [
    { "id": "embed/example-multilingual/2026.12", "class": "embedding-model",
      "version": "2026.12",
      "files": [ { "role": "onnx", "rel_path": "text_int8.onnx", "bytes": 130099079, "sha256": "<64 hex>" } ],
      "installed_at_unix_s": 1764547200 }
  ],
  "previous": null
}
```

`rel_path` is relative to the asset's version directory, so the metadata file
never contains an absolute or user path. `provisioned.json` is written by
temp-file-and-rename. `previous` holds the last known-good set *only while its
files exist*: the metadata write that clears `previous` is the same write that
permits removal of a superseded version (R11), so `previous` is either a
complete installed set or `null` — never a reference to deleted files.

### 4.7 Bundle format

```text
seeky-assets-<manifest_id>-<os>-<arch>.zip
  <sha256-hex>          one entry per file, named by its lowercase SHA-256
  README.txt            optional, ignored by import
```

Import checks every entry's containment inside the archive root, and installs
an entry only when its name and computed SHA-256 both equal a file of the
embedded manifest (R13). No signature is needed: the pin is in the binary.
Removal drops only assets that the active set does not require.

### 4.8 Configuration keys (defaults; each has an owner)

| Key | Default | Owner |
|---|---|---|
| `provisioning.channel` | `stable` | WP-6.1 |
| `provisioning.max_concurrency` | `3` (measured, not guessed) | WP-6.2 |
| `provisioning.retry_limit` | `3` attempts per file (initial + 2 retries; R8 and R9 share it) | WP-6.2 |
| `provisioning.retry_base_delay_ms` | `250` (exponential, jittered) | WP-6.2 |
| `provisioning.free_space_margin_bytes` | `64 MiB` | WP-6.2 |
| `provisioning.verify_on_load` | `true` (hash re-check of the active set) | WP-6.2 |
| `provisioning.sources` | compile-time in release: `["https://github.com/bgeneto/seeky/releases/download/assets-<manifest_id>"]`; a debug override may replace it (R3) | WP-6.1 |
| `provisioning.dev_manifest` | absent in release; unset in debug (R3) | WP-6.1 |

### 4.9 Pinned ONNX Runtime and WebGPU plugin matrix (WP-6.8, ADR-0053)

Exact filenames, patch versions, byte sizes, and SHA-256 digests are populated in
`crates/seeky-provision/manifests/<channel>.json` by WP-6.8 from the ONNX
Runtime 1.32.x release and the `onnxruntime-ep-webgpu` 0.6.x package. The
runtime and plugin are MIT (`allowed`) and are fetched from the standard Seeky
content-addressed origin; no NVIDIA origin is involved.

| Component | Asset class | Licence | Version | Windows x64 files | Linux x64 files | macOS arm64 files |
|---|---|---|---|---|---|---|
| ONNX Runtime | `Runtime` (`runtime/onnxruntime/1.32.0`) | MIT (`allowed`) | `1.32.x` (matches `ort = "=2.0.0-rc.15"`, API-31) | `onnxruntime.dll` | `libonnxruntime.so` | `libonnxruntime.dylib` |
| WebGPU EP plugin | `ExecutionProvider` (`ep/webgpu/0.6.0`) | MIT (`allowed`) | `0.6.x` | `onnxruntime_providers_webgpu.dll`, `dxcompiler.dll`, optional `D3D12Core.dll`, optional `d3d12SDKLayers.dll` | `libonnxruntime_providers_webgpu.so` (system `libvulkan.so.1` is a documented prerequisite, not bundled) | `libonnxruntime_providers_webgpu.dylib` |

The plugin files are ordinary `AssetFile` entries with `role`, `path`, `bytes`,
and `sha256`; there is no archive, member list, terms record, or second origin.
A host platform with no matching file is refused at planning (R40). The
`NOTICE` names ONNX Runtime, Dawn, DXC, and the Agility SDK files the Windows
pack carries (R39, R45).

## 5. Behavior details

### 5.1 First run

1. Start; filename and lexical capabilities are `Ready` (no asset needed).
2. Probe the hardware profile (SPEC-0012-R3).
3. Read the channel manifest compiled into the build. There is no network
   request for it (R2). In a debug build, the R3 override may replace it, with
   a warning.
4. Plan: select the smallest compatible set and subtract assets already valid by
   hash.
5. Check free space; fail early if the margin is not met.
6. Download with resume, in a bounded-concurrency queue, ordered so the runtime
   and embedder finish before the reranker.
7. Verify each file; install atomically; update `provisioned.json`.
8. Load, run parity, flip capabilities; background embedding starts.

The UI is never blocked by this sequence.

### 5.2 Verification order

Embedded manifest bytes (trusted by construction, R2) → schema → platform →
file SHA-256 → `model.json` pin → parity (at load, SPEC-0005-R17). Nothing is
planned, downloaded, or activated unless the embedded manifest pins it. A
failure at any later step is terminal for that asset and never for the whole
installation. A schema failure of the embedded manifest is a build defect,
which the release build's tests catch before shipping.

### 5.3 Crash consistency

Every write is either a rename from `tmp/` or a rename of a complete metadata
file. On start, `provisioned.json` is read; unparsable → rebuild from the cache
by hashing installed files (bounded by the manifest's small file count), and
mark the affected capabilities `Provisioning` until re-verified. `tmp/` entries
older than one day are deleted.

### 5.4 Repair

Repair re-hashes the active set (R12). Corrupt assets are deleted and re-fetched;
the capability that depends on them moves to `Provisioning` and then back to
`Ready` or `Failed`. Repair never deletes a version another live generation uses.
A pack that the manifest does not name any more is checked by the hashes of the
list of replaced packs; when it is damaged, the new pack is offered (R48).

### 5.5 Offline and air-gapped use

With no network, the engine keeps working lexically and offers retry and bundle
import. Bundle import is the only path that reads a user-selected directory, it
is read-only, and it validates containment before extracting anything.

### 5.6 Error taxonomy

| Condition | Typed error | User action |
|---|---|---|
| No network / DNS failure | `Offline` | retry, import a bundle |
| No embedded manifest for the configured channel | `ManifestUnavailable` | none; report (build defect) |
| Bad schema/field | `ManifestInvalid` | none; report |
| Manifest from a non-embedded source in a release build | `ManifestRejected` | none; report (security) |
| Hash mismatch after retry | `ChecksumMismatch { asset, role }` | retry / repair |
| Platform/driver mismatch | `UnsupportedPlatform` | none; asset skipped |
| Free space below margin | `InsufficientSpace { required, available }` | free space |
| `minimum_app_version` too new | `VersionMismatch` | update the app |
| Another provisioner running | `Busy` | wait |
| No WebGPU pack file for the host platform | `WebGpuPackUnavailable { platform, arch }` | none; the pack is not offered there (R40) |
| WebGPU pack file missing or corrupt | `WebGpuPackIncomplete { asset, role }` | retry / repair (R39–R41) |
| Disk I/O error | `Io` | retry / check disk |

No variant carries a filesystem path in its `Display` output.

### 5.7 Concurrency and lifecycle

One provisioner per data directory, enforced by an advisory lock file; a second
instance returns `Busy`. Within the app the update of the OCR pack and the actions
of the user take turns (R50). Downloads are cancellable between chunks; cancellation
leaves the partial file in `tmp/` for resume and never touches the installed
set. Capability events are emitted from the provisioner and forwarded by the
engine.

## 6. Acceptance

### 6.1 Tests

Written before implementation; all hardware-free (a fake transport, a temp
directory, and a fake clock).

| Test | Kind | Verifies |
|---|---|---|
| `manifest_v2_roundtrips` | unit | R1 |
| `manifest_rejects_unknown_schema_and_field` | unit | R1 |
| `manifest_rejects_absolute_or_traversal_path` | unit | R1 |
| `manifest_rejects_duplicate_asset_id` | unit | R1 |
| `manifest_parser_never_panics` | property | R1, R16 |
| `manifest_without_signing_key_id_parses` | unit | R1 |
| `release_build_trusts_only_the_embedded_manifest` | unit | R2 |
| `file_not_pinned_by_the_embedded_manifest_is_refused` | unit | R2 |
| `foreign_manifest_is_rejected_in_release` | unit | R2 |
| `no_runtime_manifest_key_or_signature_fetch` | inspection | R2 |
| `embedded_manifest_equals_the_committed_file` | inspection | R2 |
| `dev_override_is_absent_in_release_build` | compilation test (`#[cfg(debug_assertions)]`) | R3 |
| `dev_override_warns_and_is_recorded` | unit | R3 |
| `release_path_does_not_call_the_signature_verifier` | inspection | R3 |
| `no_private_key_material_in_repository` | inspection (CI scan) | R4 |
| `seeky_provision_has_no_publish_credential` | inspection (crate graph) | R4 |
| `publish_job_uses_only_the_job_token` | inspection (workflow) | R4 |
| `publish_refuses_asset_replacement` | test (fake store) | R5 |
| `publish_verifies_by_redownload_before_writing_the_manifest` | test (fake store) | R5 |
| `publish_rejects_asset_without_notice` | test (fake store) | R5 |
| `publish_writes_the_manifest_after_the_assets` | test (fake store) | R5 |
| `publish_names_assets_by_sha256` | test (fake store) | R5 |
| `default_set_selection_is_profile_deterministic` | unit | R6 |
| `newer_minimum_app_version_keeps_current_set` | unit | R7 |
| `unmatched_platform_asset_is_skipped_not_failed` | unit | R7 |
| `interrupted_download_resumes_from_offset` | unit | R8 |
| `server_ignoring_range_restarts_cleanly` | unit | R8 |
| `download_never_exceeds_declared_size` | unit | R8 |
| `retry_backoff_is_bounded_and_jittered` | unit | R8 |
| `retry_stops_at_the_configured_attempt_limit` | unit | R8 |
| `checksum_mismatch_retries_then_fails_at_the_attempt_limit` | unit | R9 |
| `checksum_error_names_role_not_path` | unit | R9, R16 |
| `verified_file_is_installed` | unit | R9 |
| `crash_before_rename_leaves_no_install` | fault injection | R10 |
| `crash_after_rename_before_metadata_write_is_recovered` | fault injection | R10 |
| `torn_provisioned_json_is_rebuilt_from_cache` | fault injection | R10 |
| `previous_set_survives_failed_update` | integration | R10, R29 |
| `superseded_version_removed_only_after_verification` | unit | R11 |
| `previous_is_cleared_in_the_write_that_permits_removal` | unit | R11 |
| `rollback_target_is_never_a_missing_set` | unit | R11 |
| `cache_path_is_derived_from_ids_not_manifest_strings` | unit | R11 |
| `previous_set_is_reusable_after_failed_update` | integration | R11 |
| `repair_redownloads_corrupt_asset` | unit | R12 |
| `repair_skips_valid_assets` | unit | R12 |
| `repair_never_touches_other_versions` | unit | R12 |
| `search_stays_available_during_repair` | integration | R12, R21 |
| `offline_bundle_import_installs_verified_assets` | integration | R13 |
| `tampered_bundle_is_rejected` | fault injection | R13 |
| `bundle_entry_not_in_the_manifest_is_ignored` | unit | R13 |
| `bundle_zip_slip_is_rejected` | fault injection | R13 |
| `bundle_removal_keeps_required_assets` | integration | R13 |
| `insufficient_space_fails_before_download` | unit | R14 |
| `space_check_subtracts_already_valid_assets` | unit | R14 |
| `requests_contain_only_static_fields` | unit | R15 |
| `request_url_is_source_plus_sha256` | unit | R15 |
| `redirect_to_non_https_is_refused` | unit | R15 |
| `user_paths_never_reach_requests_or_logs` | unit | R15 |
| `no_installation_identifier_is_generated` | inspection | R15 |
| `provision_errors_are_typed_and_actionable` | unit | R16 |
| `error_text_contains_no_path_or_content` | unit | R16 |
| `provision_parser_never_panics` | fuzz | R16 |
| `lexical_is_ready_before_any_asset` | integration | R17 |
| `semantic_requires_verified_assets_and_parity` | integration | R17 |
| `capability_state_survives_restart_from_installed_set` | integration | R17 |
| `capability_change_emits_one_event_per_transition` | unit | R18 |
| `capability_event_contains_no_paths_or_content` | unit | R18 |
| `capability_events_use_the_provisioner_sink` | inspection | R18 |
| `v1_status_payload_is_unchanged` | inspection | R18, R31 |
| `coverage_uses_exact_counts` | unit | R19 |
| `coverage_of_empty_root_is_complete` | unit | R19 |
| `coverage_without_generation_is_zero` | unit | R19 |
| `coverage_is_per_root_and_generation` | unit | R19 |
| `counting_coverage_is_never_complete` | unit | R19 (v0.11, ADR-0097) |
| `coverage_read_p95_is_within_budget` | integration + gate Coverage poll (§6.2) | R19 |
| `search_works_during_provisioning` | integration | R20 |
| `search_never_uses_a_model_different_from_the_recipe` | integration | R20 |
| `v1_search_response_shape_is_unchanged_during_provisioning` | inspection | R20 |
| `failed_asset_demotes_capability_and_keeps_lexical` | integration | R21 |
| `repair_offer_carries_the_asset_id_not_a_path` | unit | R21 |
| `no_gety_path_references_in_workspace` | inspection | R22 |
| `release_build_ignores_path_env_overrides` | unit | R22 |
| `pdfium_and_runtime_load_from_asset_ids_only` | unit | R22 |
| `no_model_weights_or_ir_in_git` | inspection | R23 |
| `no_model_lfs_rule` | inspection | R23 |
| `adr_0007_is_marked_deprecated` | inspection | R23 |
| `lexical_search_on_a_clean_profile_with_no_assets` | integration | R24 |
| `pdfium_loads_from_app_dir_not_path` | unit | R24 |
| `asset_without_licence_or_notice_is_refused` | unit | R25 |
| `review_required_asset_needs_explicit_flag` | unit | R25 |
| `forbidden_spdx_is_refused` | unit | R25 |
| `notices_include_every_installed_asset_and_dependency` | unit | R26 |
| `notices_are_deterministic_and_stably_ordered` | unit | R26 |
| `release_gate_allows_review_required_only_with_the_flag` | unit | R26 |
| `release_gate_fails_on_forbidden_spdx_or_missing_notice` | test (release script) | R26 |
| `no_account_or_key_prompt_in_provisioning` | inspection | R27 |
| `provisioning_flow_has_no_authentication_call` | unit | R27 |
| `download_report_sums_exact_bytes_per_class` | unit | R28 |
| `newer_manifest_activates_after_verification` | integration | R29 |
| `failed_activation_rolls_back_to_previous_set` | fault injection | R29 |
| `no_self_update_of_app_binary` | inspection | R29 |
| `provisioning_record_is_complete_and_path_free` | unit | R30 |
| `provisioning_record_omits_user_identifiers` | unit | R30 |
| `capability_flags_are_reported_on_every_stage` | integration (deferred to WP-4.3 / SPEC-0002 v2) | R31 |
| `publish_job_requires_maintainer_provisioned_secrets` | inspection | R32 |
| `publish_job_has_a_maintainer_trigger_only` | inspection | R32 |
| `no_key_generation_code_outside_the_documented_ceremony` | inspection | R32 |
| `webgpu_pack_is_a_normal_allowed_asset` | unit | R39 |
| `webgpu_pack_files_are_content_addressed` | unit | R39 |
| `webgpu_pack_has_no_vendor_origin_or_terms` | inspection | R39 |
| `webgpu_pack_notice_names_dawn_dxc` | inspection | R39 |
| `webgpu_pack_selects_windows_x64_files` | unit | R40 |
| `webgpu_pack_selects_linux_x64_system_vulkan` | unit | R40 |
| `webgpu_pack_selects_macos_arm64_dylib` | unit | R40 |
| `webgpu_pack_refuses_unsupported_host` | unit | R40 |
| `webgpu_pack_install_is_atomic` | unit | R41 |
| `partial_webgpu_pack_install_leaves_previous_set_untouched` | fault injection | R41 |
| `webgpu_pack_removal_preserves_cpu_runtime_and_models` | unit | R41 |
| `webgpu_removal_during_install_returns_busy` | fault injection | R41 |
| `publish_uploads_webgpu_plugin_as_allowed_asset` | test (fake store, `tools/seeky-publish`) | R42 |
| `webgpu_pack_sizes_reported_separately_outside_d2` | unit | R42, R28 |
| `no_vendor_user_accepted_publish_path` | inspection | R42 |
| `onnxruntime_asset_is_1_32_for_cpu_and_webgpu` | unit | R43 |
| `cpu_provider_of_1_32_matches_previous_reference` | `hw-tests` | R43 |
| `no_second_ort_runtime_asset` | inspection | R43 |
| `no_cuda_or_vendor_runtime_asset_in_1_0` | inspection | R44 |
| `license_status_has_no_vendor_user_accepted` | unit | R44 |
| `manifest_rejects_nvidia_origin` | unit | R44 |
| `webgpu_pack_sizes_are_reported_per_platform` | unit | R45 |
| `first_run_plan_includes_webgpu_only_when_supported_gpu_present` | integration | R46 |
| `first_run_apply_fails_open_to_cpu_when_webgpu_download_fails` | integration | R47 |
| `webgpu_failure_is_a_typed_refusal_and_keeps_the_cpu_set` | unit | R47 |
| `notices_cover_a_replaced_pack`, `repair_checks_a_replaced_pack_by_its_recorded_hashes`, `a_damaged_replaced_pack_offers_the_new_one`, `a_rebuild_finds_a_replaced_pack`, `a_rebuild_takes_the_old_pack_while_the_new_one_is_not_proved`, `a_replaced_pack_is_never_downloaded`, `an_unknown_asset_without_a_replacement_is_still_refused`, `no_pack_is_in_both_lists` | unit | R48 |
| `the_old_ocr_pack_stays_until_the_new_one_has_read_a_page`, `a_new_ocr_pack_that_does_not_load_is_refused_and_the_rest_is_installed`, `a_proof_that_cannot_be_made_keeps_both_packs`, `files_of_an_interrupted_apply_are_proved_too`, `a_first_ocr_pack_needs_no_proof`, `a_locked_folder_of_a_replaced_ocr_pack_does_not_fail_the_update`, `a_left_folder_of_a_replaced_pack_goes_at_a_later_start` | unit | R49 |
| `ocr_reads_with_the_old_pack_until_the_new_one_has_read_a_page`, `the_new_ocr_pack_reads_the_next_pass_without_a_restart` | integration | R49 |
| `a_replaced_ocr_pack_in_use_is_updated_after_the_start`, `turning_ocr_on_starts_the_waiting_update`, `a_failed_ocr_update_keeps_the_old_pack_and_waits_for_the_next_start`, `no_ocr_update_when_ocr_is_off_or_was_never_installed`, `an_ocr_update_waits_for_the_runtime_of_the_manifest`, `an_ocr_update_downloads_nothing_else`, `an_ocr_update_keeps_the_switches_of_the_user`, `a_new_ocr_model_that_does_not_load_leaves_the_old_pack_and_is_not_downloaded_again`, `an_action_of_the_user_ends_the_download_of_the_ocr_update`, `an_action_during_the_change_of_the_pack_waits_and_then_runs`, `the_ocr_update_waits_for_another_installation` | integration | R50 |
| `another_version_of_the_app_tries_a_refused_pack_again` | unit | R50 |
| `an_unchanged_file_is_taken_from_the_installed_pack`, `a_damaged_unchanged_file_is_downloaded`, `the_plan_counts_only_what_has_to_be_downloaded` | unit | R51 |
| `repair_fetches_the_files_that_the_manifest_still_names`, `the_shown_plan_counts_a_replaced_text_pack_as_installed`, `two_replaced_packs_show_no_card`, `a_replaced_text_pack_with_a_missing_file_is_offered_again`, `the_folder_of_a_replaced_text_pack_stays_until_the_next_start`, `a_late_sweep_keeps_the_text_folder_in_use`, `a_renewal_is_due_only_for_the_same_model`, `a_damaged_text_pack_is_not_renewed` | unit | R52 |
| `a_text_pack_with_the_same_model_is_renewed_after_the_start`, `a_renewal_makes_no_vector_again`, `a_failed_renewal_keeps_the_text_pack_and_waits_for_the_next_start`, `another_text_model_is_never_installed_by_itself`, `a_new_text_pack_is_used_at_once_when_the_opened_one_has_lost_a_file` | integration | R52 |

Fault injection uses a rigged `HttpTransport`, a rigged `Clock`, and a
crash-point enum (after download, before verify, after verify, before rename,
after rename, before metadata write, during metadata write) compiled into
`cfg(test)`; nothing in production exposes those hooks.

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| D1 (installer size) | release installer per platform | Windows x64, macOS arm64/x64, Linux x64 | ≤ 200 MB (ADR-0062) | WP-6.4 report |
| D2 (default first-run download) | CPU set: runtime + embedder + reranker | Windows x64, Windows ARM64, macOS, Linux | ≤ 350 MB (ADR-0037) | WP-6.1 report |
| O3 (CPU OCR pack) | OCR pack: models + any runtime delta | CPU | ≤ 150 MB | WP-3.8 report, re-measured in WP-6.1 |
| Coverage poll | `sdc-m` at about 100 000 passages, one root, active generation | T1 | p95 ≤ 5 ms per read | WP-6.3 report |
| No user data in requests | captured traffic of a full provisioning run | any | zero user-derived fields | WP-6.6 validation record (maintainer) |

**D1/D2 status at this draft.** The WP-0.6 gate report measured the best
parity-passing proxy pair at 470 MB (embedder) + 1.22 GB (reranker), 6.8× D2;
its smallest **parity-passing** supplementary pair is `bekko-a8m`
published-default (130,099,079 B) + `hs-rerank-1` published-default
(160,582,339 B) together with the ORT CPU runtime (14,877,304 B) ≈ **305.6 MB,
about 1.22× D2**. Those are supplementary, not kill-criterion, rows, but they are
the number a budget decision needs. [ADR-0037](../adr/0037-d2-default-download-350-mb.md)
(maintainer, 2026-11-29) raised D2 from 250 MB to **350 MB**; that set fits it
with about 44.4 MB of headroom, and the WP-6.1 report still proves the selected
set.

Reports live in `docs/benchmarks/results/<date>-distribution/`; a gate is
`Verified` only with the report committed and linked here. WP-6.6 (clean VMs) is
the maintainer's validation and is **not** a CI gate.

### 6.3 Inspection

- No private key, token, or credential in the repository, in a workflow file, or
  in the client crate graph. The asset publish job uses only its own GitHub
  token. Publishing the asset release and merging the manifest are maintainer
  actions only (R4, R32).
- The release build embeds the committed manifest, and no release code path
  fetches a manifest, key, or signature or calls the dormant verifier (R2, R3).
- The publisher lives in `tools/seeky-publish` (a non-shipping workspace member)
  and `seeky-provision` still has no write-capable storage client (R5, R4).
- No Gety path reference, no bundled IR, no model LFS rule (R22, R23), and
  ADR-0007 is retired in the ADR index (R23).
- No account, login, activation, or licence-key prompt in any provisioning path
  (R27).
- No engine crate depends on `tauri`; `seeky-provision` depends only on
  `seeky-core` among internal crates (SPEC-0001 §4.4).
- The publish workflow's `contents: write` token is scoped to that job only and
  is absent from build jobs that produce the client binary.
- Every dependency of the provisioner **and of the publisher** passes ADR-0022;
  a failing licence stops the work package (Q3).
- v1 and v1.1 engine status and search payloads are unchanged; capability
  exposure waits for SPEC-0002 v2 (R18, R31).
- The WebGPU pack is an `ExecutionProvider` asset on the standard Seeky origin
  with `allowed` (MIT) files and no vendor origin, terms record, archive, or
  `vendor_user_accepted` status (R39, R44).
- The pack carries per-platform plugin files only; no real plugin binary is
  committed in the repository, and WP-6.8 tests use synthetic files with pinned
  hashes (R40).

## 7. Risks and open questions

| ID | Question / risk | Owner, when | Blocking? |
|---|---|---|---|
| Q1 | **Resolved in §4.1:** the manifest carries a hash-pinned `model_json` file reference instead of embedding the full `model.json`. Architecture §5 allows either; pinning avoids two copies of one truth and keeps SPEC-0005's schema the only model schema. The same section records the `files[]`/`bytes` and `manifest_id`/`signing_key_id` refinements of architecture §5 and §7's asset directories; the lower document is corrected with this change. | WP-6.1 | No |
| Q2 | **Superseded by ADR-0042 (v0.5):** there is no asset-manifest signature; SPEC-0015 v0.5 records the embedded manifest digest instead of a key set. *Historical text:* **Boundary with SPEC-0015 (unwritten):** key generation, custody, rotation ceremony, the installer signing certificate, and the update manifest belong to release packaging. **Recommendation for SPEC-0015:** keep Ed25519 detached signatures over the exact manifest bytes, with this spec owning the client trust set and the publish contract; if SPEC-0015 chooses another container (for example JWS), §4.1 and R2 change together before WP-6.1 starts. | WP-6.1 author, coordinated with SPEC-0015 | No (must be settled before implementation) |
| Q3 | (v0.5: the Ed25519 crate is dormant, R3, and no longer on the release path.) The verification crate and the HTTP client are not named here; each must pass ADR-0022, and so must every dependency of `tools/seeky-publish` (Ed25519 verification is expected from a permissive crate such as `ed25519-dalek` (BSD-3-Clause) or `ed25519-compact` (Apache-2.0/MIT)). A licence that fails the gate stops the work package; the choice is recorded in the WP-6.1/WP-6.2 PR. | WP-6.1, WP-6.2 | No |
| Q4 | **Resolved** by [ADR-0037](../adr/0037-d2-default-download-350-mb.md) (2026-11-29): D2 is 350 MB; the smallest parity-passing set plus ORT (≈ 305.6 MB, §6.2) fits it. | maintainer | No |
| Q5 | `provisioning.max_concurrency` = 3 is a guess until measured against the real CDN; it is benchmark-owned by WP-6.2 and must not be tuned on `test`. | WP-6.2 | No |
| Q6 | The bundle format is ZIP of hash-named entries (v0.5). A future change (for example a different container) must keep R13's containment and verification rules; if it changes the file format, bump §4.7 and this spec's version. | WP-6.2 / future ADR | No |
| Q7 | `provisioned.json` rebuild by re-hashing is O(installed bytes); on a multi-GB set it is a startup cost. R6's 3 s covers the semantic cold start, not a rebuild; a rebuild is bounded by the small file count and reported as `Provisioning`. | WP-6.2 | No |
| Q8 | No locked budget covers hardware-conditional execution-provider libraries (D2 counts the CPU set). This spec reports them separately, as SPEC-0012 §7 Q3 also records; a ceiling needs the budgets ADR. | maintainer / budgets ADR | No |
| Q9 | **Plan §7 WP-6.5 says "third-party notices view"; this spec delivers the notices data and leaves the view to SPEC-0014 / WP-7.6** (a screen is not engine work). The plan row is corrected to "notices data (view in SPEC-0014/WP-7.6)" with this change. | orchestrator, on merge | No |
| Q10 | Plan §16 items **proposed** with this revision (the orchestrator adds them on merge): (a) no measured CPU set meets D2 — budget ADR or a smaller selected model; (b) (v0.5: replaced by ADR-0042 — the remaining maintainer actions are triggering the publish workflow, publishing the draft asset release, and merging the manifest) key custody/bucket/CI secrets/first publish remain maintainer actions. | orchestrator, on merge | No |
| Q11 | **Proposed additive SPEC-0002 v1.x row:** `EngineEvents` (SPEC-0002 §4.1) currently has `index_progress`/`index_health` only. This spec avoids amending it by delivering `ProvisionEvent` through a provisioner-owned `ProvisionEventSink` implemented by the shell; adding `provisioning_progress`/`capabilities_changed` to `EngineEvents` is recorded as a proposal for the orchestrator, not assumed here. | orchestrator + SPEC-0002 owner | No |
| Q12 | **Windows WebGPU installed tree.** The plugin archive is 18.1 MB, but the installed tree includes DXC (~18 MB) and optional Agility files; WP-6.8 measures the exact installed bytes and decides which files the pack must carry. The report is outside D2 (ADR-0053 decision 9). | WP-6.8 + WP-5.11 | No |
| Q13 | **Linux/macOS pack coverage.** `libvulkan.so.1` is a system prerequisite on Linux and Metal is a system framework on macOS arm64; WP-6.8 records the supported distributions and the typed refusal when the loader or GPU is absent. The pack is not offered on a platform until the WP-5.11 gate runs there. | WP-6.8 + WP-5.11 | No |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.14 | 2026-12-28 | **A text pack with the same model ([ADR-0133](../adr/0133-a-text-pack-with-the-same-model-is-renewed-by-itself.md), plan `2026-12-28-usual-meaning-range`).** Adds R51 (an apply takes the files that an installed pack has) and R52 (the renewal by itself, and the repair of a file that the manifest still names), both `Open` until the steps of Wave 2 bring their tests. R48 names that exception |
| 0.13 | 2026-12-27 | **A replaced OCR pack ([ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md), plan `2026-12-27-sumoocr-default`).** Adds R48 (the list of replaced packs), R49 (a new OCR pack reads a page before the old one goes), and R50 (the update by itself). All three are Implemented by the steps of Wave 2 |
| 0.12 | 2026-12-23 | **What code leaves out is not missing (plan `2026-12-23-idle-gpu-memory-and-code-coverage`).** Amends R19: `total` leaves out the passages that a finished source file does not embed on purpose. |
| 0.11 | 2026-12-23 | **Coverage is read, not computed (ADR-0097, plan `2026-12-22-large-index-responsiveness`, step S3.1).** Amends R19: the counts come from the store's per-file rows and are exact as before; while an upgraded or new index is still being counted, each root reports the additive `counting` and no counts. |
| 0.10 | 2026-12-06 | **Plan `2026-12-06-performance-auto-storage-and-bench-hardening` step S1.2 and Wave 6, ADR-0073 decisions 1-4.** Adds R46 (the first-run plan carries the platform-matching `ep/webgpu/*` asset only when the platform is supported and a supported GPU is detected, with a probe that downloads nothing and loads no runtime, the pack staying outside D2) and R47 (a WebGPU download, verification, or activation failure fails open to a complete CPU install with a typed refusal, no retry loop, and no failure of the default set). Additive and `Open`; R1-R45 are unchanged, `DefaultSetPlan` and `FirstRunPlanView` keep their wire shapes because the pack uses the existing `execution-provider` asset class, and an install that already finished first-run is untouched. |
| 0.9 | 2026-12-04 | Maintainer revision for [ADR-0062](../adr/0062-installer-budget-200-mb.md): D1 becomes 200,000,000 bytes in the header, R6, and §6.2; no other requirement changes. |
| 0.8 | 2026-12-01 | Records only, no requirement text changed: R45 reads Implemented with the U4 gate report (exact archive and installed bytes for windows-x64, linux-x64 and macos-arm64, reported apart from D2) and unit `webgpu_pack_sizes_are_reported_per_platform`. |
| 0.8 | 2026-12-01 | Records only, no requirement text changed: R22 and R43 read Implemented with WP-6.8's release asset path (the ONNX Runtime 1.32.0 `runtime` asset per platform, `InstalledAssets` by asset ID, no path variable in a release build). R43's `hw-tests` row is `cpu_provider_of_1_32_matches_previous_reference` in `crates/seeky-infer/tests/ort_runtime_132.rs`, which the hardware lane runs ([PR #149](https://github.com/bgeneto/seeky/pull/149)). R45 stays Open. |
| 0.8 | 2026-12-01 | Records only, no requirement text changed: §3 statuses. R39, R40, R41, R42 and R44 read Implemented with the pack tests their §6.1 rows name (`webgpu_pack_notice_names_dawn_dxc`, `webgpu_pack_sizes_are_reported_per_platform`, `webgpu_pack_selects_*`, `webgpu_pack_install_is_atomic`, `webgpu_pack_removal_preserves_cpu_runtime_and_models`, and the publish-side R42 tests); R43 arrives with the release-asset path (WP-6.8) and R45 waits for the WP-5.11 gate. |
| 0.8 | 2026-11-30 | **Revision for [ADR-0053](../adr/0053-webgpu-replaces-cuda.md) (maintainer direction).** Supersedes v0.7's R33–R38 (CUDA) and §4.9; adds §3.7 R39–R45 for the opt-in WebGPU pack: a normal MIT `ExecutionProvider` asset on the standard Seeky origin, per-platform plugin files, atomic install/removal without a core-runtime swap, publisher pins and size reporting, the ORT 1.32.0 runtime asset, and the removal of every vendor origin/terms/archive path. Updates §4.2 types, §4.3 pack methods, §4.6 cache layout, §4.8 keys, §5.6 errors, §6.1 tests, §6.3 inspection, and Q12/Q13. |
| 0.7 | 2026-11-30 | **Draft v0.7 revision for [ADR-0050](../adr/0050-opt-in-cuda-acceleration-pack-in-1-0.md) (Lane CU1).** Adds §3.7 (R33–R38) for WP-6.7: `vendor_user_accepted` licence status restricted to the four ADR-0050 NVIDIA components, second compile-time origin `NVIDIA_REDIST_ORIGIN = "https://developer.download.nvidia.com/compute/"`, archive-plus-member SHA-256 pinning and contained extraction (`.zip` Windows x64, `.tar.xz` Linux x64), local-only `vendor-acceptances.json` checked before any network request, CUDA-enabled ORT 1.22.0 build as a standard Seeky runtime asset, atomic pack install/removal, publisher refusal of `vendor_user_accepted` uploads, and separate pack size reporting outside D2. Adds §4.2 archive/terms types, §4.3 pack methods, §4.6 `vendor-acceptances.json`, §4.8 origin key, §4.9 pinned ORT 1.22.0 / CUDA 12.x / cuDNN 9.x matrix, §5.6 errors (`TermsNotAccepted`, `ArchiveExtractionFailed`), §6.1 tests, §6.3 inspection items, and §7 Q12–Q13. |
| 0.5 | 2026-11-30 | Maintainer revision for [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md), which supersedes ADR-0011's source and trust. The manifest is compiled into the app; files are content-addressed (`<source>/<sha256>`) on the GitHub release `assets-<manifest_id>`; there is no signing key, bucket, or CI secret beyond the job token. Requirement changes: R1 (`signing_key_id` optional), R2 (embedded manifest only), R3 (debug-only override; dormant verifier), R4, R5 (GitHub release store, draft plus manifest PR), R13 (hash-named bundle), R15 (content-addressed requests, HTTPS-only redirects), R16 (`ManifestRejected` replaces `SignatureRejected`), R29 (a newer manifest arrives with an app update), and R32 (maintainer clicks instead of a key ceremony). Also §1, §2, §4.1, §4.2, §4.3, §4.7, §4.8, §5.1, §5.2, §5.6, §6.1, §6.3, and §7 Q2/Q3/Q6/Q10. R1–R5, R13, R15, and R16 move to Open until the WP-6.1/6.2 rework re-implements them. |
| 0.6 | 2026-11-30 | Corrects R6's D2 figure from ≤ 250 MB to ≤ 350 MB so the requirement matches [ADR-0037](../adr/0037-d2-default-download-350-mb.md), the header, §6.2, and Q4; no other requirement text changed. |
| 0.4 | 2026-11-29 | Maintainer decision (ADR-0037, D-0080): D2 is 350 MB in the header, §6.2, and §7 Q4 (resolved); no requirement text changed |
| 0.4 | 2026-11-29 | Records the OS-native OCR component as a non-downloadable capability identity ([SPEC-0009](SPEC-0009-ocr-asset-pack.md) §7.1 A-4, decision log D-0041): §4.4 adds `OcrCapabilityIdentity` with `OsComponent { api, revision }`, resolved from the capability probe and stored in the resolver/config; §4.1 states that `assets[]` lists redistributed assets only; `AssetClass` and `files[]` stay untouched (no OS or non-redistributed asset variant), R25's licence refusal applies to redistributed manifest assets only, and nothing about the OS component is downloaded, hashed, signed, repaired, or recorded as an installed asset. No requirement ID or requirement text changed. |
| 0.3 | 2026-11-29 | Delegated acceptance (ADR-0029) after the second review of v0.3: status set to `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)`; no requirement text changed. Decision log D-0023–D-0027. |
| 0.3 | 2026-11-29 | Second-review corrections: R20 drops result-carried capability flags and points at ProvisionEvent/ProvisionCapabilities, with the v1 search-response shape left unchanged and an inspection for it; R32 permits the maintainer-triggered CI publish job while still forbidding any agent-run or unattended write; R18 names the accessor (Provisioner::capabilities()) and the provisioner-owned ProvisionEventSink, and records the EngineEvents addition as a proposed additive SPEC-0002 v1.x row (Q11); R23 uses the ADR index's **Deprecated** status; Q10 is marked as a proposal for the orchestrator. |
| 0.2 | 2026-11-29 | First-review corrections: R2 fixes the verification order (only `signing_key_id` is read first) and routes an unknown key to `SignatureRejected`; R8/R9/§4.8 agree on 3 attempts per file; R5 names `tools/seeky-publish` as the publisher and R32 states the maintainer-only hard stops; R18 no longer reaches the frozen v1 status surface and the conditional exposure moves to R31; R17 cites SPEC-0005-R17; R11 clears `previous` in the write that permits removal; R19 bounds the coverage read; D2 is escalated with the 305.6 MB measured pair; R26 and §2 agree that the notices view is SPEC-0014's; §4.1/§4.6/§6.3 record the architecture refinements and the ADR-0007 retirement. |
| 0.1 | 2026-11-29 | Initial draft (Lane P13): WP-6.1–WP-6.5, 30 requirements |
