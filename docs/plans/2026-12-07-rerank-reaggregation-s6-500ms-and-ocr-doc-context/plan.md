# Rerank Reaggregation Fix, S6 500 ms Budget, OCR `doc_context`, and `token_budget` Bake-Off

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, 2026-12-07
- **Updated:** 2026-12-07
- **Branch:** `plan/2026-12-07-rerank-reaggregation-s6-500ms-and-ocr-doc-context`
- **Records:** ADR-0081 (amends ADR-0027 and ADR-0040 S6 budget to 500 ms; locks prefix-isolated post-rerank reaggregation and `token_budget` default; extends ADR-0077 to OCR and reranker prepend), SPEC-0002 (S6 budget), SPEC-0005 (S6 budget), SPEC-0006 (R56), SPEC-0007 (R60), SPEC-0009 (R21), SPEC-0010 (R49, R69, §4.2 `rerank.token_budget`, §6 S6 budget), `docs/benchmarks/methodology.md` (§5.1 S6)

## Current state

- **Next:** none — all waves (`S1.1`–`S5.1`) are complete and verified on `plan/2026-12-07-rerank-reaggregation-s6-500ms-and-ocr-doc-context`. Ready for PR merge.
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check && python tools/spec-tests/spec_tests.py --check`
- **Notes for the next agent:**
  - **Two distinct bugs cause reranked top-10 documents with negative logits to vanish:**
    1. `run_reranked_stage` (`crates/seeky-search/src/pipeline.rs:1625-1646`) overwrites `candidate.score` with raw cross-encoder logits (unbounded signed floats, e.g. `[-12, +12]` for `hs-rerank-1` with `output_activation: "none"`) *only* for scored passages (default top 10 documents × 1 passage) while leaving all unreranked tail documents (`#11..#N`) and unscored sibling passages of multi-passage documents with positive RRF scores (`+0.01..+0.05`), then runs `aggregate_documents` (`minmax`) over the mixed pool.
    2. `collapse_to_document_hits` (`crates/seeky-search/src/pipeline.rs:2155-2191`) pushes `best.score` (raw passage score) instead of `document.score` and re-sorts all documents by `best.score`, both discarding `Reaggregate` signals (`coverage`, `title`, `consensus`, `p_topk`) and directly comparing negative cross-encoder logits against positive tail RRF scores.
  - **Keep non-reranked Hybrid/Refined hit scoring untouched** in `collapse_to_document_hits` (`reranked_passages.is_none()`) so the ADR-0054 baseline (`u0b-cand-b`) and all frozen Hybrid goldens remain bit-for-bit unchanged; only the `Reranked` emission (`reranked_passages.is_some()`) switches to `document.score` from prefix-isolated `Reaggregate`.
  - **S6 budget tightening (`1_500 ms` → `500 ms`):** `S6_RERANK_BUDGET_MS` lives in `crates/seeky-core/src/ranking.rs:38` and is consumed in `crates/seeky-search/src/rerank.rs:464` and `crates/seeky-search/src/pipeline.rs:2511`. Because ADR-0040 locked S6 at 1.5 s, ADR-0081 must explicitly amend ADR-0040 and ADR-0027.
  - **OCR `doc_context`:** `crates/seeky-store/src/ocr.rs::commit` currently never sets `files.doc_context` and inserts raw `passage.text` into `lexical_fts_<id>` without `\n<doc_context>` on `ordinal = 0`. Note `SPEC-0009-R21` (`ocr_persistence_leaves_existing_rows_unchanged` in `crates/seeky-store/tests/ocr_provenance.rs:533`) checks `SELECT id, doc_id, rel_path, size FROM files`, so updating `files.doc_context` preserves that test while requiring an explicit, narrow amendment to `SPEC-0009-R21`.
  - **Do not run Wave 4 `token_budget` benchmarks before Wave 2 and Wave 3 land** — measuring `192` vs `384` vs `512` before fixing `Reaggregate` and prepending `doc_context` would produce invalid numbers. Never touch the sealed `test` split (ADR-0047).

## Context and goal

Field investigation of live desktop search with opt-in progressive reranking (`hs-rerank-1/6bc7caf4`, `10×1` profile) exposed four interacting defects that severely degrade reranked search quality and responsiveness:

1. **Catastrophic cross-scale score inversion in `Reaggregate` and `collapse_to_document_hits` (`crates/seeky-search/src/pipeline.rs:1625-1646, 2155-2191`):**
   - `RerankConfig::default()` scores only the top 10 documents (`documents = 10`, `passages_per_document = 1`, `max_pairs = 10`).
   - `hs-rerank-1` declares `output_activation: "none"` and emits signed raw logits (spanning roughly `[-12, +12]`; its parity fixture spans `[-2.66, +9.21]`).
   - During `Reaggregate`, `reaggregation.documents` retains the *entire* candidate pool (`50–200+` documents). Scored passages receive signed logits while unreranked tail documents (`#11..#N`) and unscored sibling passages inside multi-passage reranked documents keep positive stage-1 RRF scores (`~+0.01..+0.05`).
   - Running `aggregate_documents` (`minmax` over `p_max` and `p_topk`) across that mixed pool causes any reranked document with a negative logit (even `-0.1`) to rank **below 100% of unreranked tail documents**, pushing low-relevance tail files into the visible top 24 and evicting the true #1 Hybrid result from the visible list altogether.
   - Inside multi-passage reranked documents, unscored sibling passages with positive RRF override a negative logit in `p_max = max(...)` and mix logits with RRF in `p_topk = mean(...)`.
   - Furthermore, `collapse_to_document_hits` pushes `best.score` (the raw passage score) instead of `document.score` and re-sorts all documents by `best.score`, discarding `Reaggregate`'s document-level signals (`coverage`, `title`, `consensus`, `p_topk`) and repeating the negative-logit vs positive-RRF inversion at the final hit list.
   - This defect also explains the previously observed `−9.52` nDCG@10 regression on `conceptual` queries in the U5 reranker report (`docs/benchmarks/results/2026-12-01-u5-reranker/report.md:44`), where `small_store()` unit tests (only 4 documents, all positive fake scores) never exercised a pool larger than `rerank.documents` with negative logits.

2. **Overly permissive S6 reranking latency budget (`1,500 ms` vs `500 ms`):**
   - `S6_RERANK_BUDGET_MS` (`crates/seeky-core/src/ranking.rs:38`), ADR-0027, ADR-0040, `docs/benchmarks/methodology.md`, and `SPEC-0002`/`0005`/`0010` currently allow up to `1,500 ms` p95 for the progressive `Reranked` emission.
   - Under `10×1` on modern ORT 1.32 (`docs/benchmarks/results/2026-12-02-inference-ep-bakeoff/report.md:59-61`), `10p × 192` takes ~`96 ms` p95 on CPU and ~`20 ms` p95 on WebGPU. A `1,500 ms` cap is 3× too sluggish for interactive desktop search and fails to trigger adaptive budget shedding promptly on slower CPUs or heavy contention. Tightening S6 to **`500 ms`** enforces snappy interactive refinement while leaving headroom for a richer `token_budget`.

3. **Severe passage truncation at `token_budget = 192` tokens (`crates/seeky-core/src/ranking.rs:441`):**
   - `192` was a provisional SPEC-0010 initial value sized for 50-pair CPU reranking before U5 reduced depth to 10 pairs.
   - Standard extracted chunks are ~375 tokens and single-page OCR passages reach 600–800 tokens. Truncating every `(query, passage)` pair at 192 tokens discards the second half of normal chunks and ~75% of OCR pages — causing the cross-encoder to miss key terms and dates located past the header (for example, utility bills whose reference month/year and body terms appear below a verbose DANFE header) and emit a negative logit even on the exact target document.
   - `hs-rerank-1` supports up to 8,192 tokens, and CPU-only latency at 10 pairs leaves headroom to evaluate `384` and `512` tokens strictly within the tightened `500 ms` S6 budget.

4. **Missing OCR `doc_context` and truncated reranker `doc_context` position (ADR-0077 gap):**
   - `files.doc_context` (`ADR-0077`, `SPEC-0006-R56`, `SPEC-0007-R60`) is currently populated only during fast-lane text extraction (`crates/seeky-engine/src/indexer.rs:274`). Image-only PDFs and standalone images have no text layer at fast-lane time, so 100% of OCR-transcribed files stay at `files.doc_context = NULL`, missing bilingual date enrichment in FTS5, passage-0 embeddings, and cross-encoder scoring — precisely where scanned bills, receipts, and forms benefit most from `T1a`.
   - Commit `55abe2b` appended `doc_context` at the **end** of passage 0 for the cross-encoder (`format!("{}\n{ctx}", context.text)` in `crates/seeky-search/src/pipeline.rs:1549`), so `token_budget` truncation silently strips `doc_context` off every long passage or OCR page before the model sees it.

**Goal:** make progressive cross-encoder reranking mathematically sound, fast (`S6 ≤ 500 ms` p95 CPU-only), and context-aware across both text-extracted and OCR-transcribed documents — by (a) isolating the reranked prefix and its scored passages during `Reaggregate` and honoring `document.score` in `collapse_to_document_hits`, (b) tightening S6 to `500 ms`, (c) computing, persisting, FTS-indexing, and backfilling `files.doc_context` for OCR documents while prepending `doc_context` on passage 0 for the cross-encoder, and (d) running a controlled `seeky-bench` bake-off over `rerank.token_budget ∈ {192, 384, 512}` to adopt the winning default under S6 ≤ 500 ms.

## Scope and non-scope

- **In scope:**
  - `ADR-0081` (`docs/adr/0081-rerank-reaggregation-s6-budget-and-ocr-context.md`) and `docs/adr/README.md` update.
  - Amendments to `docs/benchmarks/methodology.md`, `SPEC-0002`, `SPEC-0005`, `SPEC-0006` (`R56`), `SPEC-0007` (`R60`), `SPEC-0009` (`R21`), and `SPEC-0010` (`R49`, `R69`, §4.2, §6).
  - Tightening `S6_RERANK_BUDGET_MS` from `1_500` to `500` in `crates/seeky-core/src/ranking.rs` and updating dependent tests/docs.
  - Prefix-isolated `Reaggregate`, reranked-only `p_max`/`p_topk` inside multi-passage reranked documents, monotonic affine band stitching ($R > U$), and `document.score` hit collapse for the `Reranked` emission in `crates/seeky-search`.
  - Prepending `doc_context` (instead of appending) to passage 0 for cross-encoder scoring in `crates/seeky-search/src/pipeline.rs` while keeping `context.text` verbatim for snippets.
  - Computing and persisting `files.doc_context` (plus ordinal-0 FTS5 enrichment) on OCR commit (`seeky-engine` + `seeky-store`), plus a one-shot, idempotent startup backfill for existing OCR'd documents in upgraded v12 databases without re-running OCR.
  - Controlled CPU-only `seeky-bench` evaluation of `rerank.token_budget ∈ {192, 384, 512}` vs ADR-0054 no-rerank baseline on `sdc-v3` dev, `sdc-context-dev`, and `sdc-smoke` dev with 95% paired bootstrap CIs and p50/p95/p99 latency under S6 ≤ 500 ms, committed in `docs/benchmarks/results/2026-12-07-rerank-reagg-token-budget/report.md`, followed by adopting the winning default.
  - Unit, property, and integration tests covering every new invariant and requirement, plus `CHANGELOG.md` entry and maintainer-queue live-app check.
- **Not in scope:**
  - Changing the non-reranked Hybrid/Refined hit scoring path (`collapse_to_document_hits` when `reranked_passages.is_none()`), ADR-0054 fusion weights, or `DocumentWeights::default()`.
  - Changing `rerank.enabled` default (`false`, opt-in pack) or `rerank.documents`/`max_pairs` (`10×1`) unless Wave 4 evidence warrants a separate follow-up plan.
  - Splitting OCR pages into smaller sub-page chunks (tracked separately if needed; higher `token_budget` + prepended `doc_context` addresses reranker visibility directly without changing OCR provenance semantics).
  - Passing filenames or folder paths into the cross-encoder or embedding inputs (forbidden by `SPEC-0010-R44` and `SPEC-0008-R18`).
  - Evaluating or tuning on the sealed `test` split (forbidden by `ADR-0047`).
  - Adding any new Rust/npm dependencies or generative models (`ADR-0021`, P6).

## Approach and rejected alternatives

### 1. Prefix-isolated `Reaggregate`, reranked-only passage evidence, and monotonic band stitching (`SPEC-0010-R49`)

Let $D$ be the pre-diversity document list from Hybrid aggregation (ordered by Hybrid `document.score` descending). After `rerank::run` returns `scores: BTreeMap<i64, f32>`:

1. **Partition $D = (R, U)$:**
   - $R = \{ d \in D \mid \exists c \in d.\text{candidates}: c.\text{passage} \in \text{scores} \}$ (documents actually scored by the cross-encoder, preserving pre-diversity order prior to reaggregation).
   - $U = D \setminus R$ (unreranked tail documents, keeping their exact Hybrid order and Hybrid `document.score`).
2. **Isolate passage-score evidence inside each $d \in R$:**
   - Update `candidate.score = f64::from(score)` for scored candidates.
   - Pass `scored_passages: Option<&HashSet<i64>>` (or compute `p_max` and `p_topk` using a scoped candidate filter in `aggregate`) so that for every $d \in R$, **`p_max` and `p_topk` read ONLY candidates in `scores`** (never an unscored sibling passage's positive RRF score), while document-level signals (`coverage`, `title`, `consensus`, `length_prior`) continue to read all capped passages of $d$ identically to Hybrid (`SPEC-0010-R49`).
3. **Run `aggregate_documents` strictly over $R$:**
   - `minmax` normalizes `p_max` and `p_topk` strictly within $R$. Negative logits vs positive logits inside $R$ normalize cleanly to `[0.0, 1.0]` with zero contamination from $U$'s RRF scores.
   - When `ranking.document.enabled == false`, `order_by_best_passage` orders $R$ strictly by each document's best *reranked* passage score.
4. **Monotonic affine band stitching when both $R$ and $U$ are non-empty:**
   - Let $B = 0.25$ (the reranked band floor) and $\delta = 10^{-3}$ (strict separation gap, ensuring even after 3-decimal `0.001` rounding in `outcome::build_hits`, the lowest reranked hit strictly exceeds the highest unreranked hit).
   - Map $R$'s reaggregated `document.score` affinely into $[B, 1.0]$:
     - If $r_{\max} > r_{\min}$: $s'(r) = B + (1.0 - B) \cdot \frac{s(r) - r_{\min}}{r_{\max} - r_{\min}}$.
     - If $r_{\max} == r_{\min}$ (singleton or tied $R$): $s'(r) = 1.0$.
   - Map $U$'s Hybrid `document.score` affinely into $(0.0, B - \delta]$:
     - Let $u_{\text{top}} = B - \delta = 0.249$ and $u_{\text{floor}} = 0.01$.
     - If $u_{\max} > u_{\min}$: $s'(u) = u_{\text{floor}} + (u_{\text{top}} - u_{\text{floor}}) \cdot \frac{s(u) - u_{\min}}{u_{\max} - u_{\min}}$.
     - If $u_{\max} == u_{\min}$: $s'(u) = u_{\text{top}}$.
   - Reassemble `reaggregation.documents = R ++ U`.
   - When $U$ is empty (all candidates were reranked), keep $R$'s raw `aggregate_documents` scores directly (preserving existing small-corpus test invariants).
   - **Properties guaranteed:**
     - Strict prefix invariant: $\forall r \in R, \forall u \in U: s'(r) \ge 0.25 > 0.249 \ge s'(u) > 0.0$ (even if all cross-encoder logits are `-10.0`).
     - Exact intra-group order and relative score ratio preservation inside both $R$ and $U$.
     - All scores finite and strictly positive in `(0, 1]` → `Diversify` (MMR `rel(d)`) and `outcome::build_hits` (`ScoreScale::DivideByMax(1.0)` + `rank_hits`) are strictly order-preserving without distortion.
5. **Honor `document.score` in `collapse_to_document_hits` on the `Reranked` emission:**
   - When `reranked_passages.is_some()`, push `(context.clone(), document.score)` instead of `(context.clone(), best.score)`, and preserve `documents` ordering (with R8 tie-break and R14 quoted-phrase protection).
   - When `reranked_passages.is_none()` (Hybrid/Refined), keep existing `best.score` behavior unchanged so ADR-0054 non-reranked results and goldens are unaffected.

### 2. S6 latency budget tightening (`1,500 ms` → `500 ms`)

- Change `pub const S6_RERANK_BUDGET_MS: u64 = 500;` in `crates/seeky-core/src/ranking.rs`.
- `rerank::run` and `rerank_would_run` already compute remaining headroom as `S6_RERANK_BUDGET_MS.saturating_sub(elapsed_ms)` and shed whole micro-batches (or skip via `SkipReason::Budget`) when predicted cost exceeds headroom. Thus tightening the constant automatically tightens both upfront skip admission and mid-pass micro-batch shedding with zero new runtime state.
- Update ADR-0081 (amending ADR-0027 & ADR-0040), `docs/benchmarks/methodology.md`, `SPEC-0002`, `SPEC-0005`, and `SPEC-0010`.

### 3. Prepending `doc_context` for cross-encoder reranking (`SPEC-0010-R69`)

- In `crates/seeky-search/src/pipeline.rs:1548-1551`, change passage-0 reranker input construction from:
  `format!("{}\n{ctx}", context.text)` → `format!("{ctx}\n{}", context.text)`.
- Because `OrtCrossEncoderReranker::encode_pair` truncates `(query, passage)` from the right at `max_tokens`, placing the compact bilingual date summary (`~10–30` tokens) at the head of passage 0 guarantees it is never truncated away on long passages or OCR pages.
- `context.text` remains untouched, preserving `SPEC-0011` snippet/highlight verbatim isolation (`doc_context` never leaks into snippets).

### 4. OCR `doc_context` enrichment + one-shot existing-DB backfill (`SPEC-0006-R56`, `SPEC-0007-R60`, `SPEC-0009-R21`)

- **On OCR commit (`CommitOcr`):**
  - Add `pub doc_context: Option<String>` to `OcrWrite` (`crates/seeky-engine/src/indexing/ocr.rs`) and `OcrCommit` (`crates/seeky-store/src/ocr.rs`).
  - In `crates/seeky-engine/src/indexing/ocr.rs`, when building `OcrWrite` for non-empty transcribed passages (and `FileClass::Document`, never `Code`):
    - Concatenate the transcribed page texts, detect language via `seeky_extract::HeuristicLanguageIdentifier::new().identify(&combined)` (so Portuguese OCR documents disambiguate `DD/MM/YYYY` instead of falling back to English `MM/DD`), and compute `extract_bilingual_date_context(&combined, language.as_deref())`.
  - In `crates/seeky-store/src/ocr.rs::commit`:
    - When `commit.doc_context` is non-empty, read existing `files.doc_context`: if `NULL`/empty, `UPDATE files SET doc_context = ?2 WHERE id = ?1`; if already non-empty (mixed text+OCR PDF), merge any new semicolon-separated `YYYY-MM ...` tokens without duplicates and update `files.doc_context`.
    - When inserting a newly written OCR passage with `ordinal == 0` into `lexical_fts_<id>`, index `format!("{}\n{ctx}", passage.text)` when effective `doc_context` is non-empty, leaving `passages.text_zstd` strictly verbatim.
    - If `files.doc_context` changed on a mixed PDF whose `ordinal == 0` passage was an already-stored text passage (not inserted in this `CommitOcr`), refresh that `ordinal == 0` row in `lexical_fts_<id>` in the same transaction.
  - Because the semantic lane reads `snapshot.file_doc_context(file)` immediately after `commit_ocr` (`lanes.rs:759, 1155`), OCR passage 0 automatically gets `build_denoised_doc_head(passage0_text) + "\n" + doc_context` with zero extra embedding calls.
- **One-shot idempotent backfill for existing v12 databases (no re-OCR):**
  - Add a lightweight store command `WriteCommand::BackfillOcrDocContext` guarded by a `meta` flag (`ocr_doc_context_backfilled_v1 = '1'`), invoked once at engine startup/open (only if the flag is absent).
  - For each `FileClass::Document` file with `files.doc_context IS NULL` that already has `source = 'ocr'` passages: decompress stored OCR passages, detect language via `HeuristicLanguageIdentifier`, compute `extract_bilingual_date_context`, and if `Some(ctx)`:
    1. `UPDATE files SET doc_context = ?2 WHERE id = ?1`,
    2. refresh passage `ordinal = 0` in all live `lexical_fts_<id>` tables (and mark instances touched for external outbox sync),
    3. return the list of updated `(root_id, rel_path)` pairs so the engine enqueues semantic re-embedding for only those files (updating passage 0's vector via the normal semantic lane without re-running OCR!).
  - Set `meta['ocr_doc_context_backfilled_v1'] = '1'` in the same transaction so subsequent launches execute zero backfill work.

### 5. `rerank.token_budget` bake-off (`192` vs `384` vs `512`) under S6 ≤ 500 ms

- After Waves 2 and 3 land, run `seeky-bench` CPU-only (`hs-rerank-1/6bc7caf4`, `published_mixed`, `10×1`, `S6 = 500 ms`) comparing:
  - Baseline: ADR-0054 progressive default (`rerank.enabled = false`)
  - Arm A: `rerank.token_budget = 192` (fixed reaggregation + prepended `doc_context`)
  - Arm B: `rerank.token_budget = 384`
  - Arm C: `rerank.token_budget = 512`
- Measure Weighted nDCG@10, per-category nDCG@10 (including `conceptual`, `pt`, `en`, `cross_lingual`, `exploratory`), MRR@10, paired 95% bootstrap CIs, and CPU-only rerank latency (p50/p95/p99 + S6 budget-skip/reduction counts) on `sdc-v3` dev, `sdc-context-dev`, and `sdc-smoke` dev.
- **Pre-registered selection rule:**
  - Any arm whose CPU-only p95 exceeds `500 ms` or triggers >2% S6 budget skips on `sdc-v3` dev is disqualified from default.
  - Among S6-compliant arms, adopt `512` if its nDCG@10 ≥ `384` and ≥ `192` (or strictly wins on `sdc-context-dev` / long passages with no regression on `sdc-v3` dev); otherwise adopt `384` if it beats `192` within S6; otherwise retain `192`.

### Rejected alternatives

- **Apply sigmoid ($\sigma(z) = 1/(1+e^{-z})$) to cross-encoder logits and keep mixing $R \cup U$ in one `minmax`:** Rejected. Even after sigmoid, a modestly relevant reranked passage with logit `-4.0` maps to $\sigma(-4.0) \approx 0.018$, which is *still* smaller than an unreranked tail document's RRF score (`+0.025..+0.05`)! Sigmoid does not solve cross-scale comparison between stage-2 probabilities and stage-1 RRF sums; only prefix isolation solves it fundamentally.
- **Drop unreranked tail documents $U$ completely after reranking:** Rejected. Violates `SPEC-0010-R6` ("no unit is invented or lost") and breaks `limit > rerank.documents` (e.g., the desktop UI displays 24 results while `rerank.documents = 10`).
- **Switch non-reranked Hybrid/Refined `collapse_to_document_hits` from `best.score` to `document.score` in this same plan:** Rejected. That would alter the ADR-0054 non-reranked baseline (`u0b-cand-b`) without an isolated Hybrid bake-off and conflate two unrelated ranking changes in Wave 4's measurements.
- **Set `rerank.token_budget = 8192` (full model context):** Rejected. Cross-encoder self-attention scales as $O(n^2)$ in sequence length; a single multi-thousand-token pair would blow past the `500 ms` CPU S6 budget and cause frequent `Degraded(RerankerBudget)` fallbacks. `384–512` matches Seeky's chunk size (~375 tokens) + query + `doc_context` while respecting S6.
- **Force re-OCR of all existing OCR files on upgrade to populate `doc_context`:** Rejected. Re-running PDFium + PP-OCRv6 over hundreds of already-transcribed pages wastes minutes of CPU/GPU when the exact OCR text is already stored in `passages.text_zstd`. A one-shot backfill over stored passages takes milliseconds.
- **Append `doc_context` at the end of passage 0 for the reranker and rely on higher `token_budget`:** Rejected. OCR pages routinely exceed 512 tokens; prepending `doc_context` (`~15–30` tokens) guarantees date context is *always* visible regardless of passage length.

## Waves

### Wave 1 — ADR-0081, Spec Amendments, and Methodology Update

- [x] S1.1 Write `docs/adr/0081-rerank-reaggregation-s6-budget-and-ocr-context.md` (with Wave 4 `token_budget` outcome section clearly marked pending Wave 4 report) and add ADR-0081 to `docs/adr/README.md`.
- [x] S1.2 Amend `docs/benchmarks/methodology.md` (§5.1 S6 ≤ 500 ms), `docs/specs/SPEC-0002-engine-api.md` (S6 ≤ 500 ms), `docs/specs/SPEC-0005-model-manifest-and-ort-adapter.md` (S6 ≤ 500 ms), `docs/specs/SPEC-0006-storage-index-backends-and-generations.md` (R56), `docs/specs/SPEC-0007-indexing-pipeline.md` (R60), `docs/specs/SPEC-0009-ocr-asset-pack.md` (R21), and `docs/specs/SPEC-0010-ranking-pipeline.md` (R49, R69, §4.2, §6 S6 ≤ 500 ms, §6.1 test names marked `Open` until implemented).

**Acceptance:** ADR-0081 is reviewed and Accepted (maintainer or delegated reviewer per ADR-0029); all spec and methodology amendments agree on S6 ≤ 500 ms, prefix-isolated `Reaggregate`, prepended reranker `doc_context`, and OCR `doc_context`; `python tools/plan-status/plan_status.py --check` passes.
**Tests:** new §6.1 test names registered in `SPEC-0006`, `SPEC-0007`, and `SPEC-0010` (initially `Open` so `spec_tests.py --check` stays green, then flipped to `Implemented` as Waves 2–3 land).

### Wave 2 — S6 500 ms Enforcement, Prefix-Isolated Reaggregation, and Prepended Reranker `doc_context`

- [x] S2.1 Tighten `S6_RERANK_BUDGET_MS` from `1_500` to `500` in `crates/seeky-core/src/ranking.rs`, update affected tests in `seeky-core` and `seeky-search`, and add unit test `s6_rerank_budget_default_is_500ms`.
- [x] S2.2 Implement prefix-isolated `Reaggregate`, reranked-only `p_max`/`p_topk` inside multi-passage documents, monotonic affine band stitching ($R > U$), and `document.score` hit collapse for the `Reranked` emission in `crates/seeky-search/src/pipeline.rs` and `crates/seeky-search/src/document/aggregate.rs`. Write failing tests first.
- [x] S2.3 Prepend `doc_context` (instead of appending) to passage 0 for cross-encoder scoring in `crates/seeky-search/src/pipeline.rs` while leaving `context.text` verbatim for snippets. Write failing tests first.

**Acceptance:**
- Zero cross-scale comparison between cross-encoder logits and RRF scores in `Reaggregate` or `collapse_to_document_hits`.
- A top-10 reranked document with a negative logit never drops below unreranked tail documents (`#11..#N`).
- Multi-passage reranked documents compute `p_max`/`p_topk` exclusively from scored passages while keeping `coverage`/`title`/`consensus`.
- Non-reranked Hybrid/Refined results and goldens are 100% unchanged.
- `doc_context` appears at the start of passage 0's reranker input and survives truncation at `token_budget`, never leaking into snippets.
- All hardware-free checks (§5) pass.
**Tests:**
- `seeky-core`: `s6_rerank_budget_default_is_500ms`.
- `seeky-search` (SPEC-0010-R49):
  - `reranked_negative_logits_never_sink_below_unreranked_tail`
  - `reranked_multi_passage_doc_ignores_unscored_sibling_rrf_in_reaggregate`
  - `reranked_hit_collapse_preserves_reaggregate_document_score_order`
  - property `reranked_prefix_strictly_outranks_unreranked_tail_property` (random signed logits + random tail sizes + multi-passage docs)
  - existing `reranked_order_replaces_refined_order` and `reranked_negative_logit_is_not_overridden_by_unscored_sibling_chunk` remain green
- `seeky-search` (SPEC-0010-R69):
  - `reranker_prepends_doc_context_before_truncation_budget`
  - updated `reranker_receives_doc_context_without_leaking_into_snippets`

### Wave 3 — OCR `doc_context` Enrichment and One-Shot Existing-DB Backfill

- [x] S3.1 Extend `OcrWrite` / `OcrCommit` (`seeky-engine` + `seeky-store`) to compute `doc_context` (with `HeuristicLanguageIdentifier` for `pt`/`en` disambiguation, `FileClass::Document` only, never including filenames/paths), persist `files.doc_context` atomically in `ocr::commit` (merging cleanly for mixed text+OCR PDFs), and enrich passage `ordinal = 0` in `lexical_fts_<id>` while keeping `passages.text_zstd` verbatim. Write failing tests first.
- [x] S3.2 Implement one-shot, idempotent `WriteCommand::BackfillOcrDocContext` (guarded by `meta` key `ocr_doc_context_backfilled_v1`) in `crates/seeky-store/` and invoke it at startup in `crates/seeky-engine/` to backfill `files.doc_context`, refresh `ordinal = 0` FTS5 entries, and enqueue semantic passage-0 re-embedding for updated OCR files — without re-running OCR. Write failing tests first.

**Acceptance:**
- Newly OCR'd documents (scanned PDFs and standalone images) populate `files.doc_context`, index it on passage 0 in FTS5, embed passage 0 with `T1a` denoised head + `doc_context`, and pass it prepended to the cross-encoder reranker without leaking into snippets.
- Existing v12 databases with previously OCR'd files backfill `files.doc_context` and FTS5 once on startup with zero OCR engine calls and remain idempotent on subsequent opens.
- `ocr_persistence_leaves_existing_rows_unchanged` stays green.
**Tests:**
- `seeky-store` (SPEC-0006-R56, SPEC-0009-R21):
  - `ocr_commit_populates_doc_context_and_fts_without_mutating_passage_text`
  - `ocr_commit_merges_doc_context_on_mixed_text_and_ocr_file`
  - `existing_ocr_files_backfill_doc_context_once_without_reocr`
  - `ocr_doc_context_backfill_is_idempotent_across_reopens`
  - existing `ocr_persistence_leaves_existing_rows_unchanged` stays green
- `seeky-engine` (SPEC-0007-R60, SPEC-0010-R69):
  - `ocr_commit_disambiguates_portuguese_dates_for_doc_context`
  - `ocr_doc_context_boosts_retrieval_and_rerank_without_leaking_into_snippets`

### Wave 4 — `rerank.token_budget` Bake-Off (`192` vs `384` vs `512`) and Default Adoption

- [x] S4.1 Run CPU-only `seeky-bench` evaluations (`hs-rerank-1/6bc7caf4`, `published_mixed`, `10×1`, `S6 = 500 ms`) comparing no-rerank baseline vs `token_budget ∈ {192, 384, 512}` on `sdc-v3` dev, `sdc-context-dev`, and `sdc-smoke` dev; commit full report with paired 95% bootstrap CIs and p50/p95/p99 latencies at `docs/benchmarks/results/2026-12-07-rerank-reagg-token-budget/report.md`.
- [x] S4.2 Apply the pre-registered decision rule to set `RerankConfig::default().token_budget` in `crates/seeky-core/src/ranking.rs` (and unit tests), update `ADR-0081` with the final measured evidence table and chosen default, and update `SPEC-0010` §4.2.

**Acceptance:**
- Benchmark report committed with reproducible commands, config hashes, paired 95% CIs, per-category breakdown (`conceptual`, `pt`, `en`, `cross_lingual`, `exploratory`), and CPU-only p95 latency ≤ 500 ms (S6 verified).
- Chosen `token_budget` default matches the pre-registered rule and passes `cargo test --workspace`.
**Tests & Benchmark Gate:**
- Gate S6: CPU-only reranked refinement p95 ≤ `500 ms` on `sdc-v3` dev.
- Gate Q6 observation: document paired nDCG@10 delta (with 95% CI) vs ADR-0054 no-rerank baseline and vs pre-fix U5 numbers.
- Report path: `docs/benchmarks/results/2026-12-07-rerank-reagg-token-budget/report.md`.

### Wave 5 — Spec Alignment, Full Verification, and Closeout

- [x] S5.1 Flip amended spec requirements (`SPEC-0006-R56`, `SPEC-0007-R60`, `SPEC-0009-R21`, `SPEC-0010-R49`, `SPEC-0010-R69`) to `Implemented`, run full §5 green suite (including `cargo clippy --workspace --all-targets -- -D warnings`, `--features hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, and desktop checks), add `CHANGELOG.md` entry under `Unreleased`, queue live desktop manual check in `docs/plans/maintainer-queue.md`, and mark this plan `done`.

**Acceptance:** Every §5 hardware-free check passes green, all spec-named tests exist and pass, `CHANGELOG.md` and `maintainer-queue.md` are updated (on merge per §4.6), and the plan status is `done`.
**Tests:** Full workspace test suite + `spec_tests.py --check` + `plan_status.py --check`.

## Affected files and modules

- **ADRs, specs, methodology, benchmarks:**
  - `docs/adr/0081-rerank-reaggregation-s6-budget-and-ocr-context.md` (new)
  - `docs/adr/README.md` (shared — update on merge if parallel)
  - `docs/benchmarks/methodology.md`
  - `docs/benchmarks/results/2026-12-07-rerank-reagg-token-budget/report.md` (new)
  - `docs/specs/SPEC-0002-engine-api.md`
  - `docs/specs/SPEC-0005-model-manifest-and-ort-adapter.md`
  - `docs/specs/SPEC-0006-storage-index-backends-and-generations.md`
  - `docs/specs/SPEC-0007-indexing-pipeline.md`
  - `docs/specs/SPEC-0009-ocr-asset-pack.md`
  - `docs/specs/SPEC-0010-ranking-pipeline.md`
  - `CHANGELOG.md` (shared — propose in PR / add on merge)
  - `docs/plans/maintainer-queue.md` (shared — add live desktop check)
- **Rust crates:**
  - `crates/seeky-core/src/ranking.rs` (`S6_RERANK_BUDGET_MS`, `RerankConfig::default().token_budget`)
  - `crates/seeky-search/src/pipeline.rs` (`run_reranked_stage`, `collapse_to_document_hits`, prepended `doc_context`)
  - `crates/seeky-search/src/document/aggregate.rs` (optional scored-passage filter for `p_max`/`p_topk` in `Reaggregate`)
  - `crates/seeky-search/src/rerank.rs` (S6 budget tests)
  - `crates/seeky-search/tests/pipeline.rs` (new regression & property tests)
  - `crates/seeky-store/src/ocr.rs` (`OcrCommit.doc_context`, atomic `files.doc_context` update, ordinal-0 FTS5 enrichment, backfill helper)
  - `crates/seeky-store/src/writer.rs` (`WriteCommand::BackfillOcrDocContext`)
  - `crates/seeky-store/src/db.rs` / `crates/seeky-store/src/reader.rs` (if helper needed for backfill meta check)
  - `crates/seeky-store/tests/ocr_provenance.rs` (OCR `doc_context` & backfill tests)
  - `crates/seeky-engine/src/indexing/ocr.rs` (`OcrWrite.doc_context` computation)
  - `crates/seeky-engine/src/indexing/ocr_store.rs` (pass `doc_context` to `OcrCommit`)
  - `crates/seeky-engine/src/indexing/ocr_lane.rs` (default `doc_context: None` on terminal empty outcome)
  - `crates/seeky-engine/src/engine.rs` (invoke one-shot `BackfillOcrDocContext` at startup and enqueue semantic re-embed for updated files)
  - `crates/seeky-engine/tests/ocr_store.rs` and `crates/seeky-engine/tests/search_ranked.rs` (end-to-end OCR `doc_context` + rerank tests)
- **Public contract compatibility (AGENTS.md §4.2):**
  - `RankingConfig` JSON shape version (`RANKING_CONFIG_VERSION = 2`) is **unchanged** — only default values (`S6_RERANK_BUDGET_MS` constant and `rerank.token_budget` default) change; existing settings files continue to load without migration.
  - SQLite schema version (`user_version = 12`) is **unchanged** — `files.doc_context` already exists in v12, and the one-shot backfill uses the existing `meta` key-value table.
  - `OcrCommit` (internal to `seeky-store` / `seeky-engine`) gains an optional `doc_context: Option<String>` field; no Tauri command, event payload, or TypeScript API wrapper changes.

## Risks and rollback

| Risk | How it would show | Mitigation / Rollback |
|---|---|---|
| `token_budget = 512` exceeds `500 ms` p95 on CPU-only T1/T2 | Wave 4 `seeky-bench` p95 > 500 ms or high `SkipReason::Budget` / `reduced_by_budget` rate | Pre-registered Wave 4 rule automatically selects `384` (or keeps `192`); rollback is a 1-line constant change in `RerankConfig::default()`. |
| `S6 = 500 ms` causes excessive budget skips on slower CPUs even at `192`/`384` | Wave 4 telemetry shows elevated `SkipReason::Budget` on CPU | Measured directly in Wave 4; adaptive micro-batch shedding gracefully reduces pairs rather than failing queries, and `rerank.latency_budget_ms` remains overridable in config. |
| Prepending `doc_context` hurts cross-encoder accuracy on short prose passages without date queries | Wave 4 `sdc-v3` dev paired 95% CI shows regression on non-date categories | Compare prepend vs no-doc-context on `sdc-v3` dev in Wave 4 if any drop appears; rollback is a 1-line change in `pipeline.rs`. |
| Changing `collapse_to_document_hits` on `Reranked` emission alters `hit.score` scale or breaks a test expecting raw logit ordering | Existing `seeky-search` tests fail | Tested in Wave 2 before Wave 4; affine band mapping preserves exact `Reaggregate` ordering and strictly positive `(0, 1]` scores; isolated to `reranked_passages.is_some()`. |
| One-shot OCR `doc_context` backfill slows cold startup (`R5 ≤ 1.5 s`) on databases with many OCR files | Startup timing rises on first launch after upgrade | Backfill runs on a background/post-open task (or bounded batch) without blocking window visibility or Instant search; guarded by `meta` flag so subsequent launches do zero work. |
| Mixed text+OCR PDF gets duplicate or noisy dates when merging `doc_context` | Duplicate tokens in `files.doc_context` | Deduplicate semicolon-separated `YYYY-MM ...` segments preserving order; `extract_bilingual_date_context` already suppresses secondary/due dates. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should the one-shot OCR `doc_context` backfill run synchronously during `Engine::open` or asynchronously on the background startup worker (after Instant search is ready)? | A: Async background startup task (preserves `R5 ≤ 1.5 s` cold-start budget); B: Synchronous in `Engine::open` | Option A — preserves `R5` cold-start budget and never delays window display or Instant search | S3.2 |
| 2 | Should Wave 4 also record an exploratory arm with `rerank.documents = 20` (for comparison only, not default) or keep Wave 4 strictly focused on `token_budget ∈ {192, 384, 512}` at `10×1`? | A: Strictly `10×1` × `{192, 384, 512}` (clean attribution); B: Add `20×1` exploratory row | Option A — clean single-variable attribution under S6 ≤ 500 ms; depth changes belong in a separate plan if Q6 merits it | S4.1 |

## Decisions

### D2 — Wave 4 `token_budget` bake-off scope (2026-12-07)

- By: maintainer
- Options: A: strictly `10×1 × {192, 384, 512}`; B: add `20×1` exploratory arm
- Chosen: Option A (`10×1 × {192, 384, 512}`), for clean single-variable attribution under S6 ≤ 500 ms.
- Revert: run an additional `seeky-bench` arm in a follow-up plan if needed.

### D1 — Existing-DB OCR `doc_context` backfill execution mode (2026-12-07)

- By: maintainer
- Options: A: async background startup task; B: synchronous in `Engine::open`
- Chosen: Option A (async background startup task), preserving the `R5 ≤ 1.5 s` cold-start budget and never blocking window display or Instant search.
- Revert: invoke `BackfillOcrDocContext` synchronously in `Engine::open`.

## Log

- 2026-12-07 — agent:antigravity — plan written (`draft`) following root-cause investigation of rerank score inversion, S6 budget review, and OCR `doc_context` audit.
- 2026-12-07 — antigravity — plan approved by maintainer (D1=Option A, D2=Option A); `S1.1` done (ADR-0081 + index). Next: `S1.2`.
- 2026-12-07 — antigravity — `S1.2` done (methodology.md + SPEC-0002/0005/0006/0007/0009/0010 amended; Wave 1 complete). Next: `S2.1`.
- 2026-12-07 — antigravity — `S2.1` done (`S6_RERANK_BUDGET_MS = 500`, `seeky-core` + `seeky-search` green). Next: `S2.2`.
- 2026-12-07 — antigravity — `S2.2` done (prefix-isolated `Reaggregate`, reranked-only `p_max`/`p_topk`, affine band stitching, `document.score` hit collapse on `Reranked`, 48/48 pipeline tests green). Next: `S2.3`.
- 2026-12-07 — antigravity — `S2.3` done (prepended `doc_context` on reranker passage 0 + truncation regression test; Wave 2 complete). Next: `S3.1`.
- 2026-12-07 — antigravity — `S3.1` done (`CommitOcr` computes/persists/merges `files.doc_context` with `pt`/`en` disambiguation and enriches ordinal-0 FTS5; 11/11 `ocr_provenance` + `ocr_commit_disambiguates_portuguese_dates_for_doc_context` green). Next: `S3.2`.
- 2026-12-07 — antigravity — `S3.2` done (one-shot idempotent `WriteCommand::BackfillOcrDocContext` via `store_meta`, background startup trigger per D1, 13/13 `ocr_provenance` + 6/6 `search_ranked` green; Wave 3 complete). Next: `S4.1`.
- 2026-12-07 — antigravity — `S4.1` & `S4.2` done (CPU-only `seeky-bench` bake-off committed; `rerank.token_budget = 512` clears S6 ≤ 500 ms at 7.48 ms warm p95 / 162.39 ms uncached max and beats 192 by +1.56 nDCG@10 on `sdc-smoke`; adopted in `RerankConfig::default()`, ADR-0081, SPEC-0010 §4.2; Wave 4 complete). Next: `S5.1`.
- 2026-12-07 — antigravity — `S5.1` done (all specs flipped to `Implemented`, full §5 green suite passed, plan closed as `done`).
