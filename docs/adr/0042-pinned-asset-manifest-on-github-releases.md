# ADR-0042 — Pinned asset manifest, assets on GitHub Releases

- **Status:** Accepted (maintainer decision, 2026-11-30); decision 3 amended by [ADR-0050](0050-opt-in-cuda-acceleration-pack-in-1-0.md) (superseded) and [ADR-0053](0053-webgpu-replaces-cuda.md) (the CUDA pack and its NVIDIA origin are replaced by the WebGPU pack); the release-trust helper of its Consequences leaves with [ADR-0110](0110-a-release-is-checked-by-its-workflow.md)
- **Date:** 2026-11-30
- **Supersedes:** [ADR-0011](0011-slim-first-run-provisioning.md) (its source
  and trust parts; the slim installer and first-run download stay, and
  [ADR-0018](0018-lexical-first-availability.md) still applies)
- **Related:** [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md)
  v0.5, [SPEC-0015](../specs/SPEC-0015-release-packaging-and-signing.md) v0.5,
  [architecture/distribution-and-provisioning.md](../architecture/distribution-and-provisioning.md),
  [ADR-0010](0010-no-account-no-license-key.md),
  [ADR-0022](0022-permissive-license-gate.md)

## Context

ADR-0011 downloads assets from a Cloudflare R2 bucket and selects them through a
remote manifest. Because that manifest arrives over the network and decides
what gets installed, SPEC-0013 signs it with Ed25519 and compiles the public
key into the app. That design needs a key ceremony, key custody and rotation, a
bucket, a Cloudflare account, and CI secrets before the first model can reach a
user. All of those are maintainer hard stops (AGENTS.md §4), and none of them
had happened by 2026-11-30. As a result the app shipped no embedding model, and
semantic search existed only through the developer override `SEEKY_MODEL_DIR`.

The remote manifest buys one capability: changing or revoking assets without
an app release. Release 1.0 does not use it. 1.0 is CPU-only (ADR-0038), has
one default model set, and has no in-app updater (SPEC-0015-R20), so every
meaningful asset change already arrives with a new app version.

A SHA-256 compiled into the binary protects the bytes as well as a signed
manifest does. In both designs the root of trust is the application binary:
whoever can change the binary can change the embedded key just as easily as an
embedded hash. Whoever can change the hosted files cannot produce a file with
the pinned SHA-256.

## Decision

1. **The manifest is compiled into the app.** Each channel's manifest is a
   committed file, `crates/seeky-provision/manifests/<channel>.json`, and the
   release build embeds its exact bytes. The client trusts only those bytes. It
   never fetches a manifest, a signature, or a key at runtime. The manifest
   schema stays at version 2, with `signing_key_id` optional and absent.
2. **Files are content-addressed.** The download name of every file is its
   lowercase SHA-256 hex. The client requests `<source>/<sha256>`, verifies the
   hash, and installs under the path that the manifest's `path` and the asset
   ID determine (SPEC-0013-R11). A file the embedded manifest does not name is
   never downloaded or installed.
3. **The primary source is a GitHub Release of this repository.** It uses the
   tag `assets-<manifest_id>`, so the base URL is
   `https://github.com/bgeneto/seeky/releases/download/assets-<manifest_id>/`.
   The list of sources is a compile-time constant. A further mirror may be
   added later, because the hash is the identity of a file and not its URL.
   Redirects are followed only to HTTPS URLs.
4. **Publishing uses the GitHub token CI already has.** A maintainer-triggered
   workflow runs `tools/seeky-publish`. It hashes and uploads each file to a
   *draft* release `assets-<manifest_id>` with the job's `GITHUB_TOKEN`
   (`contents: write`), re-downloads and re-hashes every file, and then writes
   the manifest as a pull request. Uploads never replace an existing asset
   name. There is no project signing key, no bucket, no Cloudflare account,
   and no CI secret beyond the default token.
5. **The order is assets first, then the app.** The maintainer publishes the
   `assets-<manifest_id>` release, merges the manifest PR, and only then ships
   the app that embeds that manifest. Publishing a release and merging the
   manifest stay maintainer actions (AGENTS.md §4). They are clicks, not a
   ceremony.
6. **Offline bundles need no signature.** A bundle is a ZIP whose entries are
   named by SHA-256. Import installs only the entries whose name and computed
   hash both match a file in the embedded manifest. Containment (zip-slip)
   rules are unchanged.
7. **Installer code signing is unchanged.** It remains SPEC-0015's separate,
   OS-level mechanism (Authenticode, Developer ID and notarization), declared
   per artifact. It is never an asset trust root.
8. **The Ed25519 code may stay in `seeky-provision`, dormant**, for a future
   remote catalog. No release path calls it. Re-introducing a runtime-fetched
   or signed manifest requires a new ADR.

## Consequences

- The first real model pack can ship as soon as the maintainer runs the publish
  workflow and publishes the draft release. Nothing waits on a key ceremony or
  on a bucket.
- Changing or revoking an asset needs an app release. This is accepted for 1.0.
  A hosted catalog can return later through its own ADR if updating assets
  without a release becomes necessary.
- Distribution depends on GitHub availability and on the repository staying
  public. A release asset is limited to 2 GiB per file, which is far above D2.
  The transfer behavior of GitHub's download host (range requests, redirect
  host, unauthenticated limits) is verified by the WP-6.x rework and in WP-6.6.
  SPEC-0013-R8 already restarts a download cleanly when a server ignores a
  range request.
- Privacy is unchanged in substance (P3). Each request carries only a file
  hash and the fixed product token. GitHub, like R2 before it, sees the
  requesting IP address.
- Code rework (WP-6.1/6.2, owned by `seeky-provision` and `tools/seeky-publish`):
  - the embedded manifest replaces the remote fetch and signature check;
  - content-addressed URLs replace path URLs;
  - the bundle format becomes hash-named entries;
  - the publisher targets a GitHub release store, which can be faked behind a
    trait for hermetic tests.

  The SPEC-0015 release-trust helper reports the embedded manifest's digest
  instead of a key set.
- **Forbidden:** fetching a manifest, a key, or a signature at runtime in a
  release build; installing any byte that the embedded manifest does not pin;
  replacing a published release asset; treating the installer signature as
  asset trust.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep ADR-0011 (R2 + signed remote manifest) | It needs a key ceremony, custody, a bucket, an account, and CI secrets before any model ships. The only gain, asset changes without an app release, is unused in 1.0. |
| Signed manifest hosted on GitHub Releases | It keeps the key ceremony and custody for the same unused gain. |
| Bundle the model in the installer | It breaks D1 (25 MB) and the slim-installer goal. |
| Download from the upstream Hugging Face revision only | No control over availability. It may be added later as a mirror, because the hash is the identity. |
| Commit weights with Git LFS | Forbidden (AGENTS.md §7; ADR-0007 is deprecated). |

## Evidence

- On `main` at `f4173c9` the engine names no default model; a model is found only
  through `SEEKY_MODEL_DIR` (`crates/seeky-engine/src/engine.rs`).
- SPEC-0013-R4 and R32 (key custody, bucket, first publish) were still Open,
  and the plan's maintainer queue held them.
- The hash verification, resumable download, atomic install, repair, and
  bundle containment of SPEC-0013 R8–R14 are implemented and unaffected.
