# Dense-only on the post-mtime `sdc-s` index (pool input)

Run for the `sdc-v2` depth-20 dev pool (decision log D-0104): the dense-only
variant (`tools/seeky-bench/configs/b0-dense-only.json`) re-indexed from a
freshly generated `sdc-s` tree with materialized mtimes (corpus hash
`3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`), so the
42 `mixed_semantic_metadata` queries return results as in the
`quality-mtime-*` runs. `seeky-bench` was built at `96a59b1`; `commit.dirty`
is true because only untracked docs/tool files were present.

It is pool input, not a quality claim: no comparison or gate is drawn from it
here. Weighted nDCG@10 is 0.2807 on `sdc-v1` dev, which still has 82-89 %
unjudged top-20 results.
