# seeky-release

Emits a Seeky release record (`release.json`, schema 1), its `SHA256SUMS`, and a
rebuild comparison. Implements the WP-9.1 half of
[SPEC-0015](../../docs/specs/SPEC-0015-release-packaging-and-signing.md) — the
artifact contract and provenance, not the release checklist (WP-9.2) and not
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
checklist (WP-9.2) fails it.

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

## Configuration

`release.config.json` holds the SPEC-0015 section 4.8 defaults this tool owns:
`channel`, `signature_policy`, `installer_budget_bytes` (D1, decimal bytes),
`rebuild_mode`, `required_locales`, and the pinned PDFium version plus the
per-platform library file names. D1 is reported per artifact from the exact
file size; a miss exits `1` and is never rounded.

## Not here

- `check` (the WP-9.2 release checklist) and the notices generator.
- The `seeky-provision` release-trust helper (`keys`, `verify`), which this
  tool consumes as `trusted-keys.json`. It is provision-owned and non-shipping
  (SPEC-0015 section 4.9, Q11).
- Any signing, notarization, publication, or upload. Those stay maintainer
  actions (SPEC-0015 section 6.4).
