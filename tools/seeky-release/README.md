# seeky-release

Emits a Seeky release record (`release.json`, schema 1), its `SHA256SUMS`, a
rebuild comparison, and the fail-closed release checklist (`checklist.json`).
Implements [SPEC-0015](../../docs/specs/SPEC-0015-release-packaging-and-signing.md)
WP-9.1 (artifact contract and provenance) and WP-9.2 (the checklist) — not
publication.

Stdlib Python 3.12, offline, read-only over the tree except for the output
directory. Internal tooling: never a workspace member, never shipped
(ADR-0008). It never signs, never takes a key or certificate path, never
uploads, and never creates a release.

```powershell
python -m unittest discover -s tools/seeky-release/tests
```

## Commands

```text
record   --artifacts DIR --builds FILE --config-snapshot FILE
         --notes DIR --notices FILE --checklist FILE --trust FILE
         --asset-trust FILE --signatures FILE
         [--rebuild FILE] [--expect FILE] [--version V] [--out DIR]
         [--root DIR] [--config FILE]
rebuild  --first DIR --second DIR --reference-run ID --version V
         --out FILE [--declarations FILE]
checklist --version V --artifacts DIR [--record FILE] [--evidence FILE]
         [--manifest FILE --sig FILE] [--helper FILE | --helper-command CMD]
         [--out FILE | --report FILE] [--generated-at UNIX_S] [--root DIR]
         [--config FILE]
```

`record` refuses a dirty tree, a missing or misplaced tag, a version that does
not increase over every published tag, an artifact outside the matrix, an
artifact whose file name does not name the release version, a missing PDFium
library, an incomplete provenance block, a differing `config_hash`, an
undeclared rebuild difference, an unknown signing state, and an expired signing
certificate. It writes the record, then re-hashes every file the record links.

`rebuild` compares two builds of one commit and writes
`{status, reference_run, differences}`; `record --rebuild` embeds the per-build
verdict. A difference without a declared cause is `E_NOT_REPRODUCIBLE` and
stops the release. Omitting `--rebuild` records `not_run` honestly; the
checklist fails it.

`checklist` (alias `check`) evaluates R22-R34 over committed evidence and writes
`checklist.json`. It exits `1` when any item fails, `3` when the record or the
evidence file cannot be read, and `0` only when every item is `pass`,
`provisional` with a measured value, or `not_applicable` with a reason. It
never writes to the network and never publishes.

Exit codes (SPEC-0015 section 4.5): `0` pass, `1` a gate failed (D1, or a
checklist item), `2` usage, `3` an input could not be read or a record rule was
violated. Failures are typed (`E_*`) and never print a host path.

## Build output layout

`--artifacts` names a directory with one subdirectory per build entry of the
release matrix. Each holds the bundler output and the staged PDFium library
that was bundled:

```text
<artifacts>/
  linux-x86_64/       appimage/…  deb/…          pdfium/libpdfium.so
  macos-aarch64/      dmg/…                      pdfium/libpdfium.dylib
  macos-x86_64/       dmg/…                      pdfium/libpdfium.dylib
  windows-aarch64/    nsis/…                     pdfium/pdfium.dll
  windows-x86_64/     msi/…  nsis/…              pdfium/pdfium.dll
```

Exactly one file per format directory, and no format directory outside the
matrix. CI collects each build entry's `target/release/bundle/<format>/`
artifacts and the staged library into this shape.

## Inputs

| Flag | Contents |
|---|---|
| `--builds` | `{"schema":1,"builds":[{id, os, arch, target, toolchain{rust,node,npm,python}, lockfiles{cargo,npm}, builder{workflow,run,image}, command, config_hash?}]}` — one entry per build, `builder.run` a numeric public CI run id, `builder.image` a public runner label, `builder.workflow` repository-relative. An optional `config_hash` must equal the snapshot digest. |
| `--config-snapshot` | The `config.snapshot.json` `seeky-bench` writes for the release configuration. `config_hash` is the SHA-256 of its canonical (compact, key-sorted) JSON — the same digest `seeky-bench` records (SPEC-0003 section 4.9, R16), not a lockfile or installer digest. |
| `--notes` | Directory holding `notes.en.md` and `notes.pt.md` (one per `required_locales` entry). |
| `--notices` | The third-party notices document. |
| `--checklist` | `checklist.json` from WP-9.2. |
| `--trust` | Build-emitted `trusted-keys.json`: `{"schema":1,"keys":{"k1":"<base64 32-byte Ed25519 public key>"}}`. Produced by the non-shipping `seeky-provision` release-trust helper (SPEC-0015 section 4.9); the Python tool never guesses a key and contains no crypto. |
| `--asset-trust` | `{channel, manifest_id, signing_key_id, minimum_app_version}` for the channel manifest the release is published with. `signing_key_id` must be in `--trust`; `minimum_app_version` must not exceed the release version. |
| `--signatures` | Signature **states**, never key material (below). |
| `--expect` | Digests an upstream step reported; any disagreement with the measured file fails (`E_DIGEST_MISMATCH`). |

## Signing boundary

`--signatures` declares, per artifact, what the OS will verify — it carries no
key, certificate, password, or token:

```json
{
  "schema": 1,
  "release_date": "2026-11-29",
  "default": { "state": "unsigned", "reason": "no certificate was supplied" },
  "artifacts": {
    "windows-x86_64/nsis": {
      "state": "signed", "kind": "authenticode", "identity": "Seeky",
      "timestamped": true,
      "certificate": { "identity": "Seeky", "not_after": "2027-11-29" }
    },
    "macos-aarch64/dmg": {
      "state": "signed", "kind": "apple-developer-id", "identity": "Seeky",
      "timestamped": true, "notarized": true, "stapled": true,
      "certificate": { "identity": "Seeky", "not_after": "2027-11-29" }
    },
    "linux-x86_64/deb": { "state": "unsigned", "reason": "no Linux signing key in 1.0 (SPEC-0015 Q4)" }
  }
}
```

- `unsigned` requires a reason; `signed` requires a kind the platform allows
  (`authenticode` on Windows, `apple-developer-id` on macOS, nothing on Linux
  in 1.0), a public signer identity, `timestamped`, and for macOS
  `notarized` + `stapled`.
- A certificate expiring before the release date fails; 60 days or fewer is a
  warning on stderr and stays in the record. Generating, holding, rotating, and
  using a certificate is a `[human]` maintainer step: nothing here creates,
  reads, or needs a secret.
- `release.signature_policy` defaults to `declared`; `required` refuses any
  unsigned artifact (tightening it needs an ADR).
- The record keeps `artifacts[].signature` (OS-verified) and `asset_trust`
  (client-verified Ed25519 manifest key) in separate blocks. An installer
  signature never becomes an asset trust root.

`signatures.example.json` is the unsigned 1.0 shape.

## Release checklist

`checklist` is one offline command over committed evidence. It reads
`release.json`, the evidence declaration (`releases/<version>/evidence.json`),
the artifacts on disk, the release notes/notices/trusted keys, and the asset
manifest, and writes `checklist.json` in the fixed item order of SPEC-0015
section 5.4: `ci`, `artifacts`, `provenance`, `rebuild`, `budget.*`,
`quality.*`, `license`, `advisories`, `manifest`, `secrets`, `privacy`, `notes`,
`pack.*`.

The evidence declaration names, per gate, the committed report and the recorded
measurement. `evidence.example.json` is the shape:

```json
{
  "schema": 1,
  "budgets": [
    {
      "gate": "D2",
      "report": "docs/benchmarks/results/<date>-distribution/summary.md",
      "config_hash": "<64 hex, the record's config_hash>",
      "tier": "T1",
      "locked": true,
      "measured_bytes": 340000000,
      "threshold_bytes": 350000000
    }
  ],
  "quality": [
    {
      "gate": "Q2",
      "report": "docs/benchmarks/results/<date>-ranking/report.md",
      "config_hash": "<64 hex>",
      "tier": "T1",
      "decision": "adopt",
      "adr": "docs/adr/0027-progressive-reranking-budget.md",
      "max_regression_points": 1.0
    }
  ],
  "licenses": { "report": "...", "dependencies": [], "assets": [], "review_flag": false },
  "advisories": { "report": "...", "unignored": [], "ignores": [], "runtimes": [], "provisioned": [] },
  "deny": { "report": "...", "licenses": "pass", "advisories": "pass", "bans": "pass", "sources": "pass" },
  "ci": { "report": "...", "commit": "<40 hex>", "green": true, "checks": ["fmt", "clippy", "clippy-hw", "test", "deny", "frontend", "locales", "smoke"] }
}
```

Rules the tool enforces:

- **Fail closed.** A missing report, a report not committed at the release
  commit, a missing/absent measured value, a failed item, or a
  `not_applicable` item without a reason is a failure, never a warning. The
  result is `pass` only when no item is `fail`.
- **Budgets are read, never hardcoded.** D1's threshold is
  `release.installer_budget_bytes`; D2, O3, and V3 thresholds come from
  `release.config.json`'s `gate_budgets` (D2 = 350,000,000 from ADR-0037) and a
  report that declares a different threshold is `E_EVIDENCE_STALE`. A budget
  the methodology has not locked yet is `provisional` with its measured value,
  never omitted. D1 is measured from the record's exact artifact bytes; D2 and
  the pack downloads are read from the SPEC-0013 report and never recomputed.
  A miss reports the measured value and the threshold (`E_GATE_FAILED`).
- **Evidence lineage.** Every budget/quality report must exist and be committed
  at the record's commit, and its recorded `config_hash` must equal the build
  entries' `config_hash`; its `tier` must be in `release.evidence_tiers`
  (default `T1`, `T1-emulated`; `T2` never claims a budget).
- **Quality.** Q1-Q7 (Q8 only with the visual pack) each need a recorded
  methodology decision, a committed report, and — for `adopt` — an ADR. Q2
  records `max_regression_points` and fails above 2.0 nDCG@10 points.
- **Licences and notices.** Every dependency and advertised asset has an
  ADR-0022 status; forbidden or unknown families, a missing notice, a
  `review_required` entry without the recorded review flag, a notices file that
  does not name it, or a `cargo deny` licence failure is `E_LICENSE`.
- **Advisories.** An unignored advisory, an ignore without a justification and a
  future expiry, a bundled or advertised runtime without a recorded review, an
  unmitigated critical/high advisory, or a `cargo deny` failure is `E_ADVISORY`.
- **Artifacts and provenance.** Every recorded artifact exists with its exact
  bytes and SHA-256, `SHA256SUMS` matches, every build has a complete
  provenance block and a pinned builder image, and every build has a rebuild
  comparison (`not_run` fails).
- **Signatures.** Every artifact declares `signed` with its fields or
  `unsigned` with a reason; an unknown or absent state is
  `E_SIGNATURE_UNDECLARED`. The signed/unsigned state is stated in the notes.
- **Manifest.** The checklist invokes the non-shipping `seeky-provision`
  release-trust helper (SPEC-0015 section 4.9) with the manifest bytes, the
  detached signature, and the build's key set before reading any other field.
  The Python tool implements no Ed25519 and carries no second verifier. A
  rejected verdict, an unknown key, a channel/id mismatch, or a
  `minimum_app_version` above the release fails. The record's trusted set and
  digest must equal the committed `trusted-keys.json`.
- **Secrets and privacy.** Artifacts and the release files are scanned for
  private-key blocks, tokens, `.env`/key files, telemetry/analytics/crash-upload
  or update endpoints, an enabled development override, and host paths or
  personal identifiers in the record, evidence, notices, and notes.
- **Determinism.** No wall-clock value is read. `generated_at_unix_s` defaults
  to the release commit time (or `--generated-at`); the file has a fixed item
  order and sorted evidence, so two runs over the same inputs write identical
  bytes.

`--helper` accepts a script (a `.py` helper runs with the current interpreter)
and `--helper-command` a command prefix such as
`cargo run -p seeky-provision --example release_trust --offline --`; the tool
appends `verify <manifest> <signature>`.

## Configuration

`release.config.json` holds the SPEC-0015 section 4.8 defaults this tool owns:
`channel`, `signature_policy`, `installer_budget_bytes` (D1, decimal bytes),
`rebuild_mode`, `required_locales`, `evidence_tiers`, the byte budgets D2/O3/V3
in `gate_budgets`, and the pinned PDFium version plus the per-platform library
file names. D1 is reported per artifact from the exact file size; a miss exits
`1` and is never rounded. The checklist reads the same keys and never embeds a
budget number.

## Not here

- The notices generator.
- The `seeky-provision` release-trust helper (`keys`, `verify`), which this
  tool consumes as `trusted-keys.json` and invokes for `checklist --manifest`.
  It is provision-owned and non-shipping (SPEC-0015 section 4.9, Q11).
- Any signing, notarization, publication, or upload. Those stay maintainer
  actions (SPEC-0015 section 6.4).
