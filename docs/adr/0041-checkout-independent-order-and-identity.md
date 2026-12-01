# ADR-0041 — Checkout-independent deterministic order and document identity

- **Status:** Proposed (acceptance review by a separate session on 2026-12-01 under ADR-0029: accepted with required changes; the twelve edits and the re-review are recorded in decision log D-0164)
- **Date:** 2026-11-30
- **Related:** decision log D-0099, D-0100, D-0117;
  [SPEC-0002](../specs/SPEC-0002-engine-api.md) R18/R38/R41;
  [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) 4.2;
  [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R17;
  [mtime report](../benchmarks/results/2026-11-30-baseline-b0/quality-mtime.md);
  [variants report](../benchmarks/results/2026-11-30-baseline-b0/quality-variants.md);
  WP-1.7

## Context

Two reproducibility defects are recorded and unfixed:

1. **D-0099: equal-score order depends on the checkout path.** `files.doc_id` is
   `hash_key` over the **absolute** path (`crates/seeky-store/src/writer.rs`),
   and the final order among equal fused scores is `doc_id` ascending
   (`crates/seeky-search/src/outcome.rs`). Rebuilding the same corpus from
   another checkout changes `doc_id`, so tie-heavy categories reorder. In the
   `sdc-s` mtime run this churn accounted for -3.3 (BM25-only) and -0.7 (PoC)
   weighted points while document Recall@100 was unchanged; the overall
   before/after was therefore a mixture, and the isolated date fix is
   +5.94 / +5.81 on the rebuilt identities. No quality gate was claimed from
   either number.
2. **D-0100: an index is not reconstructible from its record.** The SDC
   manifest `corpus_hash` is shared by several generated trees, and
   `index.metadata.json` stores no chunker recipe, generator profile, or tree
   identity. The schema-2 config snapshot also makes schema-1 indexes unusable
   (`INDEX_INCOMPATIBLE`), so every post-WP-4.3 comparison rebuilds.

Both are measurement problems, not ranking-quality problems. Meanwhile the
engine must keep its rename guarantee (a renamed file keeps its embeddings,
SPEC-0006) and must never merge two distinct documents that share a relative
path under different roots.

## Decision

**Proposed.** No code implements this until a separate reviewer accepts it
(ADR-0029).

1. **Comparisons now.** Until rule 2 lands, a benchmark comparison must use one
   tree, one checkout, and one commit; a report states that explicitly and never
   mixes runs across rebuilds. The `sdc-v2` B0 re-baseline follows this rule.
2. **Order (first step, cheap).** The final tie-break among equal scores becomes
   `(root-relative path, passage start, passage id)` before `doc_id`, so the
   order is independent of where the tree is checked out. `doc_id` remains the
   identity and the primary key; no schema change is needed for this step, but
   the ranked view must carry the root-relative path (already stored in
   `files`). This amends SPEC-0002 R18's frozen v1 hit order, so the spec
   changes first, the progressive fixture is re-captured, and the change is
   measured as its own before/after on one tree.
3. **Identity (second step, schema change).** `doc_id` becomes
   `hash(root_key + "\x00" + rel_path)` where `root_key` is a **declared**,
   stable identifier for the registered root (not its absolute path), recorded
   in the store and in the index sidecar. Absolute paths stay in `files.path`
   only. This changes the primary key, so it carries a store schema-version bump
   and a rebuild (`INDEX_INCOMPATIBLE` on old indexes). Two roots must not share
   a `root_key`; registration refuses that instead of silently merging files.
4. **Provenance (parallel, additive).** `index.metadata.json` records the corpus
   manifest SHA-256, the generator profile and seed when the manifest names
   them, the chunking recipe the index was built with, and the mtime policy
   (`declared` or `generation_clock`, with a mismatch count). Together with the
   existing config hash and model hashes a past index is then reconstructible
   from its record. This changes SPEC-0003 R17 additively.

## Consequences

- Tie-heavy category deltas become attributable across rebuilds; the
  `quality-variants.md` mixture is no longer possible after rule 2.
- Rule 3 invalidates every existing index once and requires a re-index; no
  shipped-format compatibility promise exists yet (pre-1.0), so the cost is
  local.
- Rule 4 makes rebuild provenance checkable in CI: a rebuild of one commit from
  the recorded inputs must reproduce the sidecar.
- SPEC-0002 R18/R41 and SPEC-0006 4.2 are amended before code; the golden
  fixture is re-captured in the same change that alters the order.
- No gate, budget, or default changes. The Q gates remain decided only from
  same-tree runs until rules 2 and 4 land.

## Alternatives considered

- **Content-hash identity** (`sha256` of the file bytes): two files with equal
  content collide, duplicate detection and the rename guarantee break.
- **Keep the absolute-path identity and change nothing**: tie-heavy category
  comparisons stay unattributable, which is what D-0099 records.
- **Drop the `doc_id` tie-break entirely** (stable sort only): the order would
  depend on insertion order, which is also non-deterministic across rebuilds.
