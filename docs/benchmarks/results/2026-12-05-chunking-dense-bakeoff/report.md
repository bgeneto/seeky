# Structure-aware chunking dense bake-off — evidence and status

| Field | Value |
|---|---|
| Plan | [`2026-12-05-sota-vector-and-storage-engine`](../../../plans/2026-12-05-sota-vector-and-storage-engine/plan.md), Wave 5 |
| ADR | [ADR-0068](../../../adr/0068-structure-aware-chunking-default.md) |
| Date | 2026-12-05 |
| Compared | PoC 1,200-char / 200-char window, `structure-384-48` with heading header, `structure-256-32` with heading header |
| Splits intended | `sdc-smoke` dev, `mldr-pt` dev, `beir-scifact` dev |
| Run status | **Structural and lexical evidence only in this checkout.** The dense `bekko-a8m` run needs the model assets and the evaluation corpus materialized from the pinned manifests; neither is present in the repository. The dense run and its paired 95 % CIs are queued for the maintainer/T1 host. |

## 1. What was measured

The commit that lands this report verifies the mechanisms the dense run needs:

- `heading_path_enters_embedding_input_without_filename_or_path` proves the
  heading path is stored and enters the embedding input while file name, folder,
  and extension never do.
- `anchored_edit_keeps_downstream_passage_embeddings_cached` proves an edit
  leaves the embedding inputs of later passages unchanged, so their cache keys
  still hit after re-chunking.
- `default_chunking_uses_structure_384_48_and_records_profile_in_snapshot`
  proves the deployed key and recipe are `structure-384-48` (384/48/24,
  heading header on).
- The chunker's own SPEC-0008 §6.1 suite still passes (boundaries, anchoring,
  coverage, budget ceiling, no empty chunks).

## 2. Prior evidence used by ADR-0068

ADR-0033's post-fix measurement on the `mldr-pt` sample:

| Recipe | Truncation over 512 real tokens | Paired lexical nDCG point estimate |
|---|---:|---:|
| PoC 1,200/200 | — | baseline |
| `structure-384-48` | 0.01–0.05 % (was 27.18 % pre-fix) | +0.17 (not significant) |
| `structure-256-32` | 0.00 % (was 3.12 % pre-fix) | target after re-measure |

The storage plan's field profile additionally measured 190,771 passages on a
6,490-file corpus with the PoC window (~29/file, 177,985 unique vectors). The
structure chunker's measured ~35–40 % passage reduction is what brings the
projected v11 store to ~300–350 MB on that corpus.

## 3. Dense bake-off procedure (queued)

1. Materialize `sdc-smoke`, `mldr-pt`, and `beir-scifact` `dev` splits from their
   pinned manifests; do not read any `test` split.
2. Index each split with `bekko-a8m@c721113d` and each of the three chunking
   plans, using the same embedder cache directory and the same extraction.
3. Evaluate `Q1` (recall@100), `Q2` (nDCG@10 by category/language), passage
   count, `I3`, and `R4` with `seeky-bench eval`; report paired bootstrap 95 %
   CIs (10,000 resamples, fixed seed) against the PoC window.
4. If `structure-384-48` loses more than 2.0 nDCG points on any slice, revert
   the default to `structure-256-32` or the PoC window per ADR-0068; Waves 1–4
   are independent of the choice.

## 4. Gate status

| Gate | Status |
|---|---|
| `Q1`/`Q2`/`Q5` dense, three recipes | Queued (needs model + corpora) |
| Passage-count reduction | Structural evidence from ADR-0033; synthetic re-run queued |
| `I3`/`R4` on the 6,490-file corpus | Queued (physical corpus) |
| Default key and heading propagation | Implemented and unit-tested |

## 5. Reproduction

```text
cargo test -p seeky-engine heading_path_enters_embedding_input_without_filename_or_path
cargo test -p seeky-engine default_chunking_uses_structure_384_48_and_records_profile_in_snapshot
cargo test -p seeky-extract anchored_edit_keeps_downstream_passage_embeddings_cached
```
