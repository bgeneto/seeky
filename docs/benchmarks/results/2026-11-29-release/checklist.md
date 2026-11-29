# 2026-11-29 — release: the fail-closed checklist (WP-9.2)

| Field | Value |
|---|---|
| Work package / spec | WP-9.2 / [SPEC-0015](../../../specs/SPEC-0015-release-packaging-and-signing.md) R22-R34 |
| Hypothesis | One offline command over committed evidence can prove that a tagged tree meets every applicable budget and quality gate, that its artifacts match the record, and that nothing in the record contradicts the privacy principles — and it can fail closed on every named condition without a real bucket, key, certificate, or release. |
| Gate(s) | Release checklist (SPEC-0015 §6.2): every item `pass`, `provisional` with a measured value, or `not_applicable` with a reason. D1/D2/O3 are only read here; D2 = 350,000,000 bytes ([ADR-0037](../../../adr/0037-d2-default-download-350-mb.md)). |
| Decision | Adopt the checklist command and the evidence declaration. The synthetic conformance fixture passes; a real release remains unverified until the pinned runners produce a record, the evidence declaration, and the manifest. This report does **not** claim a published release. |
| Commit | This commit (the report ships with the change) |
| Config hash | The fixture's evaluation snapshot; the checklist compares every report's recorded hash with the record's `builds[].config_hash`. A packaging-only release uses the snapshot digest, not this report. |
| Hardware tier | Synthetic fixture only; no latency, memory, quality, or budget figure in this report is a product measurement. |

## 1. Setup

**What changed.**

1. `tools/seeky-release/seeky_release.py` gains a `checklist` command (alias
   `check`). It reads `release.json`, `releases/<version>/evidence.json`, the
   built artifacts, the notes/notices/trusted keys, and the asset manifest, and
   writes `checklist.json` in the fixed order of SPEC-0015 §5.4: `ci`,
   `artifacts`, `provenance`, `rebuild`, `budget.*`, `quality.*`, `license`,
   `advisories`, `manifest`, `secrets`, `privacy`, `notes`, `pack.*`.
2. `release.config.json` carries the locked byte budgets the tool reads (D2
   350,000,000 from ADR-0037, O3 150,000,000, V3 250,000,000) and the release
   evidence tiers (`T1`, `T1-emulated`). D1 remains
   `release.installer_budget_bytes` (25,000,000). The checklist embeds no budget
   value: a report that declares a different threshold is `E_EVIDENCE_STALE`.
3. The evidence declaration names each gate's committed report and its recorded
   measurement, configuration hash, and hardware tier. The report must exist in
   the tree of the release commit (`git cat-file -e <commit>:<path>`); a
   missing, uncommitted, or stale report cannot become a warning.
4. The manifest item shells out to the non-shipping `seeky-provision`
   release-trust helper before reading any other manifest field; the Python
   tool implements no Ed25519 and carries no second verifier.
5. The secrets/privacy scan covers artifact bytes, `.env`/key file names,
   telemetry and crash/update endpoints, an enabled development override, and
   host paths or personal identifiers in the record, evidence, notices, and
   notes.

**Synthetic fixture.** `support.build_checklist_fixture` builds a clean, tagged
temporary tree with five synthetic build outputs, the record's notes/notices/
trusted keys, a `reproduced` rebuild comparison, a recorded declaration for every
budget and quality gate, a stub release-trust helper, and a committed report per
gate. It runs `record`, writes the evidence declaration for the record's commit,
and evaluates the checklist. The passing run has 38 items and `result: pass`;
the two pack items are `not_applicable` with reasons.

**Environment.** Python 3.12+ standard library; `git` for the clean-tree/tag and
committed-report checks. No network, no model, no certificate, no archive tool.

## 2. Results

| Check | Evidence |
|---|---|
| Fail closed: missing evidence and a missing artifact exit `1` | `test_checklist_fails_closed` |
| Determinism: two runs write identical bytes | `test_checklist_is_deterministic` |
| `not_applicable` needs a reason | `test_not_applicable_requires_a_reason` |
| Missing/stale budget report blocks | `test_checklist_blocks_on_missing_or_stale_budget_report` |
| A budget miss reports measured value and threshold | `test_checklist_reports_a_budget_miss_as_a_miss` |
| D1 is measured from exact bytes and a 25,000,001-byte artifact fails | `test_checklist_reports_a_d1_miss` |
| Unlocked budget is `provisional`, never omitted | `test_checklist_marks_provisional_budgets_without_omitting_them` |
| D2 is read from the provisioning report and cannot be silently raised | `test_checklist_reads_d2_from_the_provisioning_report` |
| A report needs a tier label; `T2` never claims a budget | `test_checklist_requires_a_tier_label` |
| Q1-Q7 need a decision/report and an ADR on adopt | `test_checklist_requires_each_quality_gate_decision` |
| Missing quality report or Q2 regression > 2.0 fails | `test_checklist_blocks_on_missing_quality_report` |
| Forbidden licence, missing notice, deny licence failure | `test_checklist_blocks_on_forbidden_or_missing_notice` |
| `review_required` only with the recorded flag | `test_review_required_asset_passes_only_with_the_recorded_flag` |
| Open advisory or deny advisory failure | `test_checklist_blocks_on_open_advisory` |
| Bundled runtime needs a CVE review | `test_native_runtime_review_is_required` |
| Advertised provisioned runtime needs a CVE review | `test_advertised_provisioned_runtime_is_reviewed` |
| Notes exist in both locales and match the record | `test_notes_exist_in_both_locales` |
| Notes reject an unbacked claim | `test_notes_reject_unbacked_claims` |
| Notes state systems, signature status, privacy | `test_notes_state_privacy_and_signature_status` |
| Missing artifact, short digest, incomplete provenance | `test_checklist_blocks_on_missing_artifact_or_provenance` |
| Undeclared signature state or `not_run` rebuild | `test_checklist_blocks_on_undeclared_signature_or_rebuild_state` |
| Helper rejection is final | `test_checklist_fails_on_a_manifest_the_helper_rejects` |
| Manifest key/channel/id/minimum-version mismatch | `test_checklist_blocks_on_manifest_version_or_key_mismatch` |
| Evidence or record names another version/channel | `test_checklist_rejects_a_foreign_version_or_channel` |
| Secret, endpoint, or host path blocks | `test_secret_and_privacy_scan_blocks_release` |
| Green CI at the commit and pinned builder images | `test_checklist_requires_green_ci_and_pinned_images` |
| OCR pack keeps O3 and never enters D1/D2 | `test_opt_in_pack_keeps_its_own_download_budget` |
| Malformed input is typed and path-free | `test_checklist_errors_are_typed_and_path_free` |

All 30 checklist tests and the 57 existing tool tests pass under
`python -m unittest discover -s tools/seeky-release/tests` (87 total).

## 3. Analysis

- **The checklist is a gate, not a report generator.** It never recomputes D2 or
  O3; it reads the SPEC-0013 report and compares the recorded value with the
  configuration's locked threshold. D1 is the one budget it can measure itself,
  because the release record already carries each artifact's exact on-disk byte
  count. That split is the SPEC-0015/SPEC-0013 boundary.
- **Fail closed is observable, not aspirational.** Every named failure has a
  test that mutates one committed input and asserts a specific item and typed
  code. A missing report, a stale `config_hash`, a `T2` label, an unbacked note
  claim, a short digest, and a deviation from a declared signature or rebuild
  state all stop the release.
- **Determinism comes from the commit, not the clock.** The only timestamp is
  `generated_at_unix_s`, defaulted to the release commit time; no artifact or
  signed byte receives a wall-clock value. The evidence lists are sorted and the
  item order is fixed, so the same inputs produce identical checklist bytes.
- **Threats to validity.** The fixture uses synthetic artifacts and reports.
  The real gate needs the pinned runners' artifacts, a real `seeky-provision`
  release-trust helper, Cargo/deny output, and a manifest signed with the
  maintainer's key. Those are `[human]` or CI work; this report claims none of
  them. The notes-content checks are deliberately simple (version, systems,
  signature, privacy terms, and a report link for a numeric claim); a human
  still reviews the wording.
- **The record is immutable in practice.** A correction is a new version; the
  checklist never writes to the record, the artifacts, or the network.

## 4. Decision and follow-ups

Adopt the checklist command and the evidence declaration. The remaining work is
the first real release: the pinned runners must produce the artifacts, the
`seeky-provision` helper must be built, the maintainer must supply the signing
material (a hard stop), and the record/evidence/checklist must be committed at
the tag.

Follow-ups:

- The release workflow runs `checklist` with `--helper-command` pointing at the
  non-shipping `cargo run -p seeky-provision --example release_trust --offline --
  verify` helper.
- WP-9.3 consumes the checklist record for the user documentation.
- WP-9.4 records the real per-platform D1/D2/O3 table and the checklist result;
  this report is not that evidence.

## 5. Reproduction

```powershell
python -m unittest discover -s tools/seeky-release/tests
```

The passing fixture is built by `tests/support.py`; the evidence shape is
`tools/seeky-release/evidence.example.json`. No release is created, no key or
certificate is read, and no network request is made.
