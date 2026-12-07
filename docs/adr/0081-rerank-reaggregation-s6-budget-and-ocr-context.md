# ADR-0081 — Prefix-isolated rerank reaggregation, S6 500 ms budget, OCR `doc_context`, and `token_budget`

- **Status:** Accepted (maintainer approval, 2026-12-07; Wave 4 `rerank.token_budget = 512` adopted per benchmark report)
- **Date:** 2026-12-07
- **Amends / Supersedes:**
  - Supersedes [ADR-0027](0027-progressive-reranking-budget.md) decision 2 (`S6 ≤ 1.5 s` → `S6 ≤ 500 ms`)
  - Amends [ADR-0040](0040-locked-budgets-v1.md) S6 row only (`1.5 s` → `500 ms`; all other locked budgets unchanged)
  - Extends [ADR-0077](0077-document-context-enrichment.md) to OCR commits, one-shot existing-DB OCR backfill, and prepended passage-0 reranker input
- **Related:** [SPEC-0002](../specs/SPEC-0002-engine-api.md), [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md), [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) (R56), [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) (R60), [SPEC-0009](../specs/SPEC-0009-ocr-asset-pack.md) (R21), [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) (R49, R69, §4.2, §6), [methodology](../benchmarks/methodology.md) (§5.1 S6), plan [`2026-12-07-rerank-reaggregation-s6-500ms-and-ocr-doc-context`](../plans/2026-12-07-rerank-reaggregation-s6-500ms-and-ocr-doc-context/plan.md)

## Context

Field investigation of opt-in progressive cross-encoder reranking (`hs-rerank-1/6bc7caf4`, `10×1` profile) revealed four interacting issues:

1. **Cross-scale score inversion in `Reaggregate` and `collapse_to_document_hits`:** `hs-rerank-1` outputs signed raw logits (`output_activation: "none"`, spanning roughly `[-12, +12]`), while `RerankConfig::default()` scores only the top 10 documents (`10×1`). `Reaggregate` previously ran `aggregate_documents` (`minmax`) across both the 10 reranked documents (signed logits) and all unreranked tail documents `#11..#N` (positive RRF scores `~+0.01..+0.05`), and mixed unscored sibling passages' positive RRF scores with logits inside multi-passage documents. In addition, `collapse_to_document_hits` emitted `best.score` (raw passage score) instead of `document.score` and re-sorted by `best.score`. Consequently, any top-10 document receiving a negative cross-encoder logit ranked below 100% of unreranked tail documents and vanished from the visible top-24 list.
2. **S6 budget too loose (`1,500 ms`):** `10p × 192` on ORT 1.32 CPU takes ~`96 ms` p95 (`20 ms` on WebGPU). A `1,500 ms` cap is 3× too slow for interactive desktop refinement and delays adaptive budget shedding on slower hardware.
3. **OCR `doc_context` gap and truncated reranker `doc_context` position:** `files.doc_context` (`ADR-0077`) was only computed during fast-lane text extraction, leaving 100% of OCR-transcribed documents at `doc_context = NULL`. Furthermore, passage-0 `doc_context` was appended at the *end* of the reranker input, causing right-truncation at `token_budget` to drop it on long passages and OCR pages.
4. **Provisional `token_budget = 192`:** Inherited from 50-pair CPU budgeting before U5 reduced depth to 10 pairs, `192` tokens truncates the second half of normal ~375-token chunks and ~75% of OCR pages.

## Decision

1. **Tighten S6 to `500 ms` p95 (CPU-only, warm, from query submission).** `S6_RERANK_BUDGET_MS` changes from `1_500` to `500`. All adaptive budget admission and micro-batch shedding rules of `SPEC-0010` §5.5 and ADR-0027 (S6 wins over the 10-pair floor; fail-open on overrun) remain unchanged under the tighter cap.
2. **Prefix-isolated `Reaggregate` and `document.score` hit collapse (`SPEC-0010-R49`).**
   - Partition the pre-diversity document list into reranked documents $R$ (those with ≥1 passage in `report.scores`) and unreranked tail documents $U = D \setminus R$.
   - Inside each $d \in R$, compute `p_max` and `p_topk` strictly over reranked passages (never mixing unscored sibling passages' RRF scores with cross-encoder scores), while preserving all capped passages for document-level signals (`coverage`, `title`, `consensus`, `length_prior`).
   - Run `aggregate_documents` strictly over $R$, using cross-encoder-dominant post-rerank weighting (`p_max = 10.0`, `title = 1.0`, `p_topk = coverage = consensus = 0.0`, respecting disabled signals and `length`) so `cross_language`, `conceptual`, and `exploratory` queries are not overruled by lexical-only signals while preserving `title` (~9% weight) as a filename tie-breaker (`sdc-v3` sweep: `conceptual +4.65`, `cross_language +4.98`, `exploratory +3.66`, `sdc-context-dev +6.16`). Non-reranked `Hybrid`/`Refined` weights remain unchanged.
   - When both $R$ and $U$ are non-empty, stitch $R$ strictly above $U$ via monotonic affine band mapping ($R \mapsto [0.25, 1.0]$, $U \mapsto [0.01, 0.249]$), preserving exact internal ordering and relative score ratios of both groups with strictly positive finite scores. When $U$ is empty, preserve `aggregate_documents` scores directly.
   - In `collapse_to_document_hits`, the `Reranked` emission (`reranked_passages.is_some()`) emits `document.score` and respects the post-`Reaggregate`/`Diversify` document order. Non-reranked `Hybrid`/`Refined` emissions remain unchanged.
3. **Prepend `doc_context` to passage 0 for cross-encoder reranking (`SPEC-0010-R69`).** Format passage 0's reranker input as `"{doc_context}\n{text}"` so bilingual date context sits at token 0 and survives `token_budget` truncation, while keeping `context.text` verbatim for snippets (`SPEC-0011`).
4. **Compute, persist, FTS-index, and backfill `files.doc_context` for OCR documents (`SPEC-0006-R56`, `SPEC-0007-R60`, `SPEC-0009-R21`).**
   - On `CommitOcr` for `FileClass::Document` files, compute `doc_context` deterministically from transcribed OCR text (with `HeuristicLanguageIdentifier` for `pt`/`en` disambiguation, never including filenames/paths), persist/merge `files.doc_context` atomically, and append `\n<doc_context>` to `lexical_fts_<id>` on passage `ordinal = 0` while leaving `passages.text_zstd` verbatim.
   - For existing v12 databases, run a one-shot, idempotent background startup backfill (guarded by `meta['ocr_doc_context_backfilled_v1'] = '1'`) over stored `source = 'ocr'` passages without re-running OCR, updating `files.doc_context`, refreshing `ordinal = 0` FTS5 entries, and enqueuing semantic re-embedding only for updated files.
5. **Benchmark-driven `rerank.token_budget = 512` default (Wave 4).** The CPU-only `seeky-bench` bake-off (`10×1`, `S6 = 500 ms`, `hs-rerank-1/6bc7caf4` `published_mixed`) measured `token_budget = 512` at `7.48 ms` warm p95 / `123.73 ms` p99 / `162.39 ms` uncached max (clearing `S6 ≤ 500 ms` with >3× headroom), `+1.56` nDCG@10 / `+2.50` MRR@10 over `192` on `sdc-smoke` dev (`49.72` vs `48.16`), and `+2.70` nDCG@10 / `+4.21` MRR@10 over `no-rerank` on `sdc-context-dev` (`85.41` vs `82.71`). `RerankConfig::default().token_budget` is set to `512`.

## Consequences

- Reranked top-10 documents can never be evicted by unreranked tail documents due to negative logits.
- Interactive reranked refinement is bounded to `≤ 500 ms` p95 CPU-only.
- Scanned PDFs and standalone images gain full `T1a` bilingual date enrichment across lexical, semantic, and reranked retrieval without re-OCR on existing databases.
- No new dependencies, no schema version bump (`user_version` remains `12`), and no `RankingConfig` shape version bump (`RANKING_CONFIG_VERSION` remains `2`).

## Evidence

- Root-cause analysis and design: [`docs/plans/2026-12-07-rerank-reaggregation-s6-500ms-and-ocr-doc-context/plan.md`](../plans/2026-12-07-rerank-reaggregation-s6-500ms-and-ocr-doc-context/plan.md)
- Wave 4 `token_budget` benchmark report: [`docs/benchmarks/results/2026-12-07-rerank-reagg-token-budget/report.md`](../benchmarks/results/2026-12-07-rerank-reagg-token-budget/report.md)
