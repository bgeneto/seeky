# Emitted-manifest fixture (SPEC-0005-R28)

This directory is the output of `tools/model-export emit-manifest`, unedited,
and exists only to prove the cross-language contract: a manifest and parity
vectors produced by the offline toolchain load through `seeky-infer` exactly as
emitted.

- Synthetic and redistributable: a five-token `WordLevel` tokenizer and a
  392-byte `Gather` plus `ReduceMean` ONNX graph. No third-party weights, no
  private data, no network access.
- Apache-2.0 (the `LICENSE.txt`/`NOTICE.txt` here are generated placeholders for
  the fixture, not a claim about any shipped asset).
- Every text file uses LF endings because the manifest pins the SHA-256 of the
  bytes on disk.
- `parity_text.jsonl` holds real graph outputs rounded to six decimals; the
  graph is deterministic, so parity-on-load reproduces them.

Regenerate with the pinned Python 3.11 environment (see
`tools/model-export/README.md`): build a candidate directory with
`candidate.json`, `text.onnx`, `tokenizer.json`, and a minimal
`export-provenance.json`, run `parity` against a `dev` parity dataset, then
`emit-manifest` with an Apache-2.0 license directory, and copy the emitted
directory here. The generator is described in the WP-2.2 pull request.
