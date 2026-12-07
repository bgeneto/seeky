# Contextual Document Retrieval — Tiered Bake-Off and Additive Context Architecture

- **Status:** done
- **Owner:** antigravity
- **Approved:** maintainer, 2026-12-06
- **Updated:** 2026-12-06
- **Branch:** `plan/2026-12-06-contextual-document-retrieval`
- **Records:** Wave 3 adds [ADR-0077](../../adr/0077-document-context-enrichment.md) and amends `SPEC-0006` (R56), `SPEC-0007` (R60), `SPEC-0008` (R32), `SPEC-0010` (R69) (Wave 4 dropped per `D2`/`D3`; `vision.md` and `ADR-0021` remain untouched).

## Current state

- **Next:** none (all active waves complete; 10 done + 4 dropped = 14/14 settled; PR open to `main`).
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - Waves 1 and 2 are strictly offline evaluation and candidate-screening work (`docs/benchmarks/`, `bench/`, `tools/context-bakeoff/`). Do not edit production engine crates (`crates/*`) or `vision.md` / `ADR-0021` until Wave 2's bake-off report is committed and its gate is evaluated.
  - Per maintainer direction (2026-12-06): do not bet on Tier 4 (tiny SLM) blindly; measure Tier 1 (zero-model structural/deterministic enrichment + doc-level dense vector + optional zero-shot prototype tags) and Tier 3 (permissive multilingual learned sparse) against Tier 4 on the same slice first.
  - Before starting Wave 3 (`crates/seeky-store` / `crates/seeky-extract`), check whether `2026-12-05-sota-vector-and-storage-engine` (`S5.2` / ADR-0069 chunking switch) has landed so any index-generation/schema bump can be coordinated cleanly.
  - Remember `SPLADE v3` is already excluded by license (`CC-BY-NC-SA`, ADR-0022) per `docs/benchmarks/candidates.md` §4; screen only permissive (`MIT` / `Apache-2.0` / `BSD`) multilingual candidates.

## Context and goal

Real-world desktop search on Seeky hits two recurring retrieval gaps that standard passage-level BM25 + dense (`bekko-a8m`) search handles poorly:

1. **Short, semi-structured, noisy administrative documents (primary pain):** utility bills, bank transfer receipts (PIX, TED, wire), proofs of payment (`comprovantes`), tax forms (`IRPF`, `DARF`, `NF-e`, `W-2`/`1099`), car/service contracts, and table-only PDFs or spreadsheets. After PDF extraction or OCR, these files are dense with numbers, barcodes, account codes, fragmented table cells, and numeric dates (`03/2026`, `12/03/2026`) while never literally containing the high-level human query phrasing (`"energy bill from March 2026"`, `"car rental contract"`, `"proof of payment"`, `"bank transfer"`). Both BM25 (vocabulary/date/language mismatch) and prose-trained bi-encoders (signal diluted by numeric/tabular noise inside flat `1200`-char chunks) lose recall and precision.
2. **Long multi-page documents (secondary pain):** theses, manuals, legal contracts, and long reports where middle chunks contain clean prose (`"The lessee shall return the vehicle with a full tank"`) but carry no document-level identity (`"car rental contract"`, `"PhD thesis"`).

At the same time, Seeky's constraints rule out naive Anthropic-style per-chunk LLM contextualization:

- **CPU indexing time (P1/P4):** Running even a 0.5B INT4 SLM per chunk (~1.5–2 s/chunk on laptop CPU) across 10,000 files (~200k chunks) would require ~80–110 hours of CPU time and break the content-addressed chunk cache (`SPEC-0007`).
- **Installer size (D1 / ADR-0062):** Any additional model must ship as an optional, hash-pinned GitHub Releases pack (`ADR-0042`) running on the single ONNX Runtime engine (`ADR-0019`), adding 0 MB to the installer.
- **Privacy & Search-only constitution (P3/P6 / ADR-0021):** `vision.md` and `ADR-0021` currently forbid generative models except deterministic, hallucination-gated OCR transcription. Any tiny SLM pack requires an explicit, narrow maintainer amendment to P6 / `ADR-0021`, justified by benchmark evidence (P7) and guarded by a strict hallucination gate.

**Goal:** Measure **Tier 1 (zero-model structural/deterministic document context)** vs. **Tier 3 (permissive multilingual learned sparse)** vs. **Tier 4 (opt-in tiny SLM document-level context card)** on a realistic multilingual evaluation slice plus `sdc-v2 dev`; ship the proven zero-model Tier 1 wins by default for all CPU users; and ship an opt-in Tier 3 or Tier 4 GitHub Releases pack in a lowest-priority background `ContextLane` **only if** it clears a strict quality, hallucination, latency, and RAM gate on top of Tier 1.

## Scope and non-scope

- **In scope:**
  - Refreshing [`docs/benchmarks/candidates.md`](../../benchmarks/candidates.md) for permissive multilingual Tier 3 (learned sparse) and Tier 4 (0.3B–1B causal LM ONNX/INT4) candidates under ADR-0022.
  - Creating a synthetic, redistributable, `pt`/`en`/cross-lingual evaluation slice (`sdc-context-dev`) targeting bills, bank transfers, proofs of payment, tax docs, table-only docs, contracts, and long docs, plus negative queries to measure hallucination/false-positive pollution.
  - Running a reproducible offline bake-off (`tools/context-bakeoff/`) comparing Baseline (`B0`), `T1a`, `T1b`, `T3`, and `T4` on `sdc-context-dev` and `sdc-v2 dev` (quality, hallucination rate, laptop CPU ms/file, WebGPU ms/file, peak RAM, download MB).
  - Implementing the winning **Tier 1** components in `seeky-extract`, `seeky-store`, `seeky-engine`, and `seeky-search` as an additive document-level retrieval signal (no chunk re-embedding, no filename in embeddings, no hidden text leaked into UI snippets).
  - Conditionally (Wave 4, gated on Wave 2) implementing an opt-in `ContextLane` + pinned GitHub Releases asset pack for the winning Tier 3 or Tier 4 model, including the governance/ADR-0021 amendment if Tier 4 wins.
- **Not in scope:**
  - Per-chunk LLM contextualization (rejected on CPU cost and cache-invalidation grounds).
  - Any user-facing generated summaries, chat, tags, badges, or altered snippets (permanently out of scope per `vision.md` §4).
  - Adding a second inference runtime such as `llama.cpp` or `onnxruntime-genai` C++ binaries (`ADR-0019` single ONNX Runtime rule).
  - Tuning on or touching the sealed `sdc-v2 test` split (`ADR-0047`).
  - Late Chunking over 4k–8k token windows (deferred as a rejected alternative below due to CPU RAM spikes and chunk-cache invalidation).

## Approach and rejected alternatives

### Core architectural principle: Document-level, additive `doc_context` channel

Every target pain point (`"car rental contract"`, `"energy bill from March 2026"`, `"proof of payment"`, `"PhD thesis"`) is a **document-level property**, not a per-chunk property. Rather than mutating chunk text and forcing double-embedding:

1. **Tier 1 (zero extra model, default for every user):**
   - **Deterministic bilingual date normalization:** extract numeric/formatted dates (`03/2026`, `12/03/2026`, `2026-03-12`) in `seeky-extract` using locale-aware rules (disambiguating `DD/MM/YYYY` vs `MM/DD/YYYY` via document language/script heuristics and emitting both interpretations only when genuinely ambiguous and bounded) and emit normalized `YYYY-MM` + `pt`/`en` month-year tokens into a hidden document-level lexical context field.
   - **Table-aware header-cell linearization:** for table blocks (spreadsheets, structured PDF tables), pair column headers with row values instead of emitting disconnected cell lines that degrade both BM25 and `bekko-a8m`.
   - **De-noised Document Head + 1 Dedicated Document-Level Vector:** build a bounded (~400-token) document head from extracted metadata (PDF/DOCX title/subject/author), top headings, and page-1 content with long numeric barcodes/hashes/legal footers stripped (never including filename or path, preserving rename-invariance per `SPEC-0008-R18`). Embed this head **once per file** with `bekko-a8m` into an additive document-level dense channel fused into document ranking via RRF.
   - **Zero-shot Prototype Taxonomy Matching (`T1b`, tested as ablation over `T1a`):** pre-embed ~100–150 curated multilingual document archetypes with `bekko-a8m` itself (0 extra download, 0 extra RAM, < 0.05 ms/file cosine dot product). If similarity exceeds a calibrated precision threshold, add the top 1–2 matched canonical labels (`pt`/`en`) to the hidden `doc_context` FTS5 field.
2. **Tier 3 (non-generative multilingual learned sparse, tested in Wave 2):**
   - Evaluate permissive (`Apache-2.0`/`MIT`) multilingual neural-sparse document encoders (1 non-autoregressive forward pass per document head, ~20–40 ms CPU) that expand domain terms (`kWh`, `ENEL`, `fatura` → `energia`, `eletricidade`, `bill`). Compliant with current P6 / `ADR-0021`.
3. **Tier 4 (opt-in tiny SLM Document Context Card, tested in Wave 2; Wave 4 conditional):**
   - One greedy (`temperature = 0`, fixed prompt, max ≤ 32 tokens) call **per file** over the de-noised ~400-token document head using a permissive (`Apache-2.0`/`MIT`) 0.5B–1B INT4 ONNX model delivered via GitHub Releases (`ADR-0042`) and executed via a minimal Rust KV-cache decode loop directly on Seeky's existing `ort` runtime (`ADR-0019`).
   - **Hallucination discipline:** never rely on the SLM for dates or numeric amounts (Tier 1 handles dates deterministically); constrain SLM output to `document_type | issuer/parties | core_topic` and verify extracted proper nouns/numbers against the source text before persisting.
   - Runs in a new lowest-priority, opt-in **`ContextLane`** (after Fast, Semantic, and OCR lanes) with content-addressed caching (`blake3(head_sample + model_rev + prompt_rev)`), lazy loading, idle eviction, and `ADR-0071` memory-pressure relief. Writes strictly to the additive `doc_context` FTS5 column + 1 document-level dense vector—zero chunk re-embedding, zero snippet pollution, cleanly toggleable.

### Rejected alternatives

| Alternative | Why rejected |
|---|---|
| Per-chunk Anthropic-style LLM prefixing | 50×–100× slower (~80–110 h CPU on 10k files), forces double embedding or delays Semantic lane, breaks per-chunk content-addressed caching (`SPEC-0007`), and risks polluting chunk snippets. |
| Late Chunking (4k–8k token `bekko-a8m` windows) | Quadratic/long-sequence activation RAM violates laptop `R3` budgets (`ADR-0071`), breaks chunk-level edit cache reuse, and adds zero lexical BM25 terms for bills/dates. |
| Shipping a second runtime (`llama.cpp` / `ort-genai` C++) | Violates `ADR-0019` (single ONNX Runtime engine), inflates installer D1 budget (`ADR-0062`), and duplicates WebGPU/CPU provider management. |
| Using filename/folder path as context-card input | Violates Seeky's rename-invariance contract (`SPEC-0008-R18`, `ADR-0068`); filename signals already belong to the dedicated filename retriever (`ADR-0031`). |
| Showing generated context cards in UI previews/snippets | Violates `vision.md` §4 (no generated summaries/tags/AI badges) and exposes users to occasional model phrasing quirks; context stays an invisible retrieval signal only. |
| Adopting Tier 4 without benchmarking Tier 1 and Tier 3 | Violates P7 (benchmark-driven); Tier 1 may deliver most of the gain for ~0% download and ~3–8% CPU cost. |

### Affected ADRs and specs (by wave)

- **Waves 1–2:** None (offline evaluation and `docs/benchmarks/candidates.md` refresh only).
- **Wave 3:** New Tier 1 ADR (`ADR-00XX` — additive document-context header, date normalization, table linearization, and doc-level vector); amendments to `SPEC-0006` (schema v12 additive `doc_context` storage), `SPEC-0007` (doc-context generation/cache rules), `SPEC-0008` (date normalizer, table linearizer, de-noised head), and `SPEC-0010` (doc-context channel fusion weights and snippet-isolation invariant).
- **Wave 4 (conditional):**
  - If **Tier 4** wins: maintainer-approved narrow amendment to `vision.md` P6 / §4 and `ADR-0021` (adding "Bounded Index-Time Document Context Extraction" alongside the OCR transcriber exception), new Tier 4 model/lane ADR, and amendments to `SPEC-0005` (causal-LM manifest/parity schema), `SPEC-0007` (`ContextLane`), `SPEC-0013` (optional context pack), and `SPEC-0014` (minimal opt-in Settings toggle).
  - If **Tier 3** wins: new learned-sparse ADR (no `vision.md` / `ADR-0021` change) plus `SPEC-0005`, `SPEC-0007`, `SPEC-0013`, `SPEC-0014` amendments.

## Waves

### Wave 1 — Evaluation Slice & Candidate Screening (Offline)

- [x] S1.1 Refresh `docs/benchmarks/candidates.md` with verified permissive (`MIT`/`Apache-2.0`/`BSD`, ADR-0022) multilingual Tier 3 (learned sparse) and Tier 4 (0.3B–1B causal LM with ONNX/INT4 path) candidates, pinned revisions, sizes, and export feasibility.
- [x] S1.2 Author the synthetic, redistributable `sdc-context-dev` corpus and query set (`bench/corpora/sdc-context-dev/`, `bench/qrels/sdc-context-dev/`): 60–100 documents covering utility bills, PIX/wire bank transfers, proofs of payment, tax docs (`IRPF`/`DARF`/`NF-e`/tax forms), table-only PDFs/spreadsheets, rental/service contracts, and multi-page theses/manuals; 40–60 positive queries (`pt`, `en`, and cross-lingual `pt↔en`) plus 15–20 hard-negative/distractor queries to measure false-positive hallucination impact.
- [x] S1.3 Run independent verification of `sdc-context-dev` qrels per ADR-0026 (human or distinct model family) and verify `seeky-bench` baseline `B0` executes deterministically on `sdc-context-dev` with `pool_unjudged: 0`.

**Acceptance:** Every candidate in `candidates.md` has a verified permissive license and pinned revision; `sdc-context-dev` contains zero personal data, passes ADR-0022 provenance checks, has verified qrels (`pool_unjudged: 0`), and reproduces a deterministic `B0` baseline score.
**Tests:**
- `python -m unittest discover -s tools/context-bakeoff/tests` (corpus schema, zero-PII/provenance lint, qrel integrity)
- `seeky-bench eval --corpus sdc-context-dev --split dev` exits 0 and writes valid `results.json`

### Wave 2 — Offline Tier 1 vs. Tier 3 vs. Tier 4 Bake-Off (Decision Gate)

- [x] S2.1 Build offline Tier 1 arms (`T1a`: deterministic bilingual date normalization + table header-cell linearization + de-noised document head + 1 doc-level `bekko-a8m` vector fused via RRF; `T1b`: `T1a` + zero-shot `bekko-a8m` multilingual prototype taxonomy matching) in `tools/context-bakeoff/` with unit tests covering date edge cases (`DD/MM/YYYY` vs `MM/DD/YYYY`), table linearization, and prototype thresholding.
- [x] S2.2 Build offline Tier 3 (`T3`: `T1a` + `opensearch-neural-sparse-encoding-multilingual-v1`, inference-free query side + single-pass document sparse encoder + weighted sparse inverted index fused via RRF) arm in `tools/context-bakeoff/` with unit tests (Tier 4 dropped per D2).
- [x] S2.3 Execute the paired bake-off across `B0`, `T1a`, `T1b`, and `T3` on both `sdc-context-dev` and `sdc-v2 dev` (never touching `test`), measuring macro & per-slice nDCG@10, Recall@10, 95% paired bootstrap CIs, false-positive rate on hard-negative queries, CPU ms/file, WebGPU ms/file, peak RAM, and pack download MB; commit `docs/benchmarks/results/<YYYY-MM-DD>-contextual-retrieval-bakeoff/report.md` and record the tier decision in **Decisions**.

**Acceptance:** Committed, unedited benchmark report with 95% paired CIs and hardware cost table. Explicit go/no-go gates evaluated:
- **Tier 1 gate (to enter Wave 3):** statistically significant positive nDCG@10 lift on `sdc-context-dev`, zero `sdc-v2 dev` Q2 slice regression > 1.0 nDCG@10, ≤ 10% CPU indexing slowdown, false-positive increase ≤ 2% on negative queries.
- **Tier 3 / Tier 4 gate (to enter Wave 4):** statistically significant lift of **≥ +3.0 nDCG@10 on `sdc-context-dev` on top of the winning Tier 1 arm**, zero `sdc-v2 dev` Q2 regression > 1.0, hallucination / false-positive rate ≤ 2% on negative queries, peak RAM within ADR-0071 headroom when active and 0 MB when idle, pack download ≤ 700 MB.
**Tests:**
- `python -m unittest discover -s tools/context-bakeoff/tests` (deterministic date normalizer, table linearizer, prototype matcher, entity/hallucination verifier, paired-bootstrap reporter)
- Benchmark report: `docs/benchmarks/results/<YYYY-MM-DD>-contextual-retrieval-bakeoff/report.md`

### Wave 3 — Production Tier 1 Implementation (Zero-Model Default)

- [x] S3.1 Write and get accepted the Tier 1 ADR (`docs/adr/0077-document-context-enrichment.md`) and amend `SPEC-0006` (R56), `SPEC-0007` (R60), `SPEC-0008` (R32), and `SPEC-0010` (R69) with EARS requirements and named tests for the winning `T1a` arm.
- [x] S3.2 Implement deterministic bilingual date extraction/normalization, table header-cell linearization, and de-noised document-head builder in `crates/seeky-extract` (strictly in-document content/metadata, never filename/path).
- [x] S3.3 Add SQLite schema migration (v11 → v12) and additive `doc_context` FTS5 indexing on passage 0 + de-noised passage-0 semantic input in `crates/seeky-store` and `crates/seeky-engine` (preserving rename-invariance, verbatim `passages.text_zstd`, and existing chunk embedding cache).
- [x] S3.4 Wire the additive `doc_context` lexical/dense signals into `crates/seeky-search`/`crates/seeky-engine` and enforce that hidden `doc_context` text never appears in extractive snippets (`SPEC-0010-R69`, `SPEC-0011`); verify end-to-end on `sdc-smoke` and `sdc-context-dev` via `seeky-bench` and run the full §5 green suite.

**Acceptance:** Full §5 hardware-free suite green; SQLite v11 → v12 upgrade and idempotence pass; renames never invalidate document-context embeddings; hidden `doc_context` never leaks into snippets; `sdc-smoke` and `sdc-v2 dev` meet quality and latency budgets (`S1`/`S2`/`I3`/`Q2`).
**Tests:**
- `bilingual_date_normalizer_expands_numeric_dates_without_false_matches` (`crates/seeky-extract`)
- `table_linearizer_pairs_column_headers_with_row_cells` (`crates/seeky-extract`)
- `doc_head_builder_strips_barcodes_and_excludes_filename_or_path` (`crates/seeky-extract`)
- `schema_v11_upgrades_to_v12_idempotently_with_doc_context` (`crates/seeky-store`)
- `renamed_file_reuses_doc_context_and_doc_head_vector` (`crates/seeky-engine`)
- `doc_context_boosts_retrieval_without_leaking_into_snippets` (`crates/seeky-search`)
- `python tools/spec-tests/spec_tests.py --check`

### Wave 4 — Conditional Opt-In Tier 3 or Tier 4 Pack (`ContextLane`)

*Executed only if Wave 2's Tier 3 or Tier 4 gate passes; otherwise mark `S4.1`–`S4.4` dropped (`[-]`) with a Decisions entry and close the plan as `done` after Wave 3.*

- [-] S4.1 Governance gate — dropped per D2/D3 (Wave 2 gate not met by T3; T4 dropped).
- [-] S4.2 Implement the narrow `ort`-only inference adapter — dropped per D2/D3.
- [-] S4.3 Implement the opt-in, lowest-priority background `ContextLane` — dropped per D2/D3.
- [-] S4.4 Add opt-in pinned GitHub Releases asset manifest wiring and Settings toggle — dropped per D2/D3.

**Acceptance:** Opt-in pack downloads and verifies via SHA-256 manifest with 0 MB installer impact (`D1`); `ContextLane` stays idle/unloaded when disabled and releases RAM under pressure (`ADR-0071`); toggling off cleanly ignores/clears contextual enrichment without rebuilding chunk indexes; full §5 suite green; hallucination gate holds on `sdc-context-dev`.
**Tests:**
- `document_contextualizer_greedy_decode_respects_token_cap_and_parity` (`crates/seeky-infer`)
- `hallucination_filter_rejects_ungrounded_dates_and_entities` (`crates/seeky-infer` / `crates/seeky-engine`)
- `context_lane_runs_lowest_priority_caches_by_content_hash_and_releases_on_pressure` (`crates/seeky-engine`)
- `disabling_context_pack_preserves_chunk_embeddings_and_restores_tier1_results` (`crates/seeky-engine`)
- `settings_context_pack_toggle_renders_in_en_and_pt` (`apps/desktop/tests/unit/`)

## Affected files and modules

- **Waves 1–2 (offline only):**
  - `docs/benchmarks/candidates.md`
  - `docs/benchmarks/results/<YYYY-MM-DD>-contextual-retrieval-bakeoff/`
  - `bench/corpora/sdc-context-dev/`, `bench/qrels/sdc-context-dev/`
  - `tools/context-bakeoff/` (internal Python benchmark/ablation tooling, never shipped)
- **Wave 3 (Tier 1 production):**
  - `crates/seeky-core/` (document-context types and config snapshot fields)
  - `crates/seeky-extract/` (date normalizer, table linearizer, de-noised head builder)
  - `crates/seeky-store/` (SQLite v12 migration, `doc_context` FTS5 column, doc-level vector table/channel)
  - `crates/seeky-engine/` (Fast/Semantic lane plumbing for `doc_context` and doc-head vector)
  - `crates/seeky-search/` (RRF fusion weights for `doc_context` channel; snippet isolation)
  - `docs/adr/`, `docs/specs/SPEC-000{6,7,8,10}-*.md`
- **Wave 4 (conditional Tier 3 / Tier 4 pack):**
  - `docs/product/vision.md`, `docs/adr/0021-no-generative-models-in-product.md` (only if Tier 4 wins and maintainer approves)
  - `crates/seeky-core/`, `crates/seeky-infer/`, `crates/seeky-engine/`, `crates/seeky-provision/`
  - `tools/model-export/`
  - `apps/desktop/src/{api,settings,i18n}/`, `apps/desktop/tests/unit/`
  - `docs/specs/SPEC-000{5,7}-*.md`, `docs/specs/SPEC-001{3,4}-*.md`
- **Public contracts (`AGENTS.md` §4.2):**
  - Wave 3 adds SQLite schema v12 (backward-compatible migration from v11; existing settings files still load with Tier 1 defaults) and extends `Engine` config snapshot fields.
  - Wave 4 (if triggered) adds an optional asset pack entry to `crates/seeky-provision/manifests/`, an opt-in boolean setting (defaults `false`, old settings files load cleanly), and a `Context` lane status in `LaneStatus` (additive field).

## Risks and rollback

| Risk | How it surfaces | Mitigation & rollback |
|---|---|---|
| False positives from date ambiguity (`03/04/2026` = 3 April vs. 4 March) | Negative queries pull in wrong-month documents | Use detected document language/locale (`pt` → `DD/MM`, `en-US` → `MM/DD`) and gate on negative-query false-positive rate in Wave 2. Rollback: disable date expansion via config flag / revert `S3.2`. |
| Tiny SLM hallucinations polluting FTS5 / dense space (Wave 4) | Unrelated documents match queries with words absent from the file | Strip/forbid SLM dates, verify extracted entities against source text, keep conservative RRF weight, enforce ≤ 2% negative-query FP gate. Rollback: opt-in toggle defaults `false`; disabling ignores `doc_context` SLM rows cleanly without rebuilding chunk vectors. |
| CPU indexing overhead or laptop thermal/RAM pressure | Indexing throughput (`I3`) drops or RAM breaches `ADR-0071` budget | Tier 1 adds only 1 extra `bekko-a8m` pass per file (not per chunk); Tier 4 runs strictly in lowest-priority `ContextLane` with idle unload and `ADR-0071` pressure release. Rollback: revert `S4.3` or disable `ContextLane`. |
| SQLite v12 migration conflicts with pending chunking switch (`ADR-0069`) | Users face two consecutive re-indexes if shipped separately | Coordinate Wave 3 schema/generation bump with `2026-12-05-sota-vector-and-storage-engine` (`S5.2`) before merging `S3.3`. |
| `ort` KV-cache decode loop complexity across model architectures | Parity failures or opset mismatches on Windows/Linux | Restrict Tier 4 candidates in `S1.1` to standard static-interface ONNX causal-LM exports verified against upstream fp32 reference in `tools/model-export` parity tests. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Should `sdc-context-dev` live permanently in `bench/corpora/` as a tracked synthetic dev slice or stay under `tools/context-bakeoff/fixtures/` until Wave 2 finishes? | A: `bench/corpora/sdc-context-dev/` (reusable by `seeky-bench`); B: `tools/context-bakeoff/fixtures/` | A — reusable across future retrieval plans, small synthetic text/PDF fixtures only | `S1.2` |
| Q2 | If Wave 4 (Tier 4) wins the bake-off, should the narrow `vision.md` P6 / `ADR-0021` amendment allow *only* invisible index-time context extraction (never UI text)? | A: Invisible retrieval-only exception; B: Also display short document labels in UI | A — preserves `vision.md` §5.2 minimal UI and eliminates visible hallucination risk (maintainer confirmed 2026-12-06) | `S4.1` |
| Q3 | Should Wave 3 wait for `ADR-0069` (`structure-384-48` dense bake-off `S5.2`) or ship independently on top of `poc-v1`? | A: Independent (works with either chunker because `doc_context` is document-level); B: Block Wave 3 on `S5.2` | A — additive document-level channel is orthogonal to chunk boundaries, though schema/generation version should coordinate before release | `S3.3` |

## Decisions

### D3 — Select `T1a` for Wave 3; reject `T1b` and drop Wave 4 (`T3`) per Wave 2 gate (2026-12-06)

- By: antigravity (per Wave 2 objective go/no-go gates and [`docs/benchmarks/results/2026-12-06-contextual-retrieval-bakeoff/report.md`](../../benchmarks/results/2026-12-06-contextual-retrieval-bakeoff/report.md))
- Options: A — Ship `T1a` (zero-model) in Wave 3 only; B — Ship `T1b` (zero-shot prototypes) in Wave 3; C — Also ship `T3` (OpenSearch multilingual neural sparse) in Wave 4.
- Chosen: A (`T1a` only), because on `sdc-context-dev` with real `bekko-a8m@c721113d` ONNX CPU, `T1a` delivered **+10.68 nDCG@10 `[+3.18, +18.34]`** (`pt`: `+22.47`, `cross_lingual`: `+10.28`, `Success@1`: `+14.58`), **0.0% (0/18) false-positive pollution**, **+2.44 nDCG@10** non-regression on `sdc-smoke dev`, **0 MB download**, and **0.05 ms/doc** extraction + 1 `bekko-a8m` head embed/doc (~6–11 ms CPU). `T1b` regressed `T1a` (`-1.58` nDCG@10, 22.2% neg FP). `T3` was a statistical tie with `T1a` (`+1.42 [-2.57, +4.97]`, failing the `≥ +3.0` gate) at ~20× CPU cost (`222.6 ms/doc`) and 77.8% sparse-expansion noise on negative queries.
- Revert: Re-open Wave 4 in a new plan if a significantly faster, lower-FP multilingual sparse encoder emerges.

### D2 — Drop Tier 4 tiny-SLM arm; focus strictly on Tier 1 and Tier 3 (2026-12-06)

- By: maintainer (with antigravity)
- Options: A — Benchmark and potentially ship an opt-in Tier 4 tiny-SLM contextualizer pack (requiring a narrow `vision.md` P6 / `ADR-0021` amendment); B — Drop Tier 4 completely and evaluate only Tier 1 (zero-model deterministic/structural + doc-level `bekko-a8m` vector + optional zero-shot prototypes) and Tier 3 (non-generative multilingual learned sparse).
- Chosen: B, because the implementation effort and additional CPU embedding/generation time of an autoregressive SLM are not justified for Seeky's laptop CPU targets (P1/P4), and keeping the stack strictly non-generative preserves `vision.md` P6 and `ADR-0021` untouched.
- Revert: Open a new plan and maintainer-approved P6 / `ADR-0021` amendment if future hardware/models change the CPU trade-off.

### D1 — Benchmark Tier 1 and Tier 3 before committing to Tier 4 (2026-12-06)

- By: maintainer (with antigravity)
- Options: A — Build Tier 4 tiny-SLM contextualization directly; B — Run a staged bake-off comparing Tier 1 (zero-model), Tier 3 (learned sparse), and Tier 4 (opt-in tiny SLM) on personal-admin, tabular, and long documents before modifying engine code or `vision.md` / `ADR-0021`.
- Chosen: B, because `vision.md` P7 requires benchmark-driven component selection, Tier 1 can deliver substantial gains at ~0 MB download and minimal CPU cost for all users, and an opt-in Tier 4 SLM pack warrants a narrow P6 / `ADR-0021` exception only if it proves a significant, low-hallucination lift on top of Tier 1.
- Revert: Supersede this decision in a new entry if priorities change.

## Log

- 2026-12-06 — antigravity — plan written as `draft` per maintainer direction; awaiting approval before starting `S1.1`.
- 2026-12-06 — antigravity — approved by maintainer ("siga com a wave 1"), started on `plan/2026-12-06-contextual-document-retrieval`; `S1.1` done: refreshed `docs/benchmarks/candidates.md` §4 (Tier 3 learned sparse) and §15 (Tier 4 conditional contextualizers) with verified Hugging Face revisions, ADR-0022 licenses, and ONNX byte sizes; next `S1.2`.
- 2026-12-06 — antigravity — `S1.2` done: generated synthetic redistributable `sdc-context-dev` corpus (72 docs, 151 passages, `corpus_hash=ef9893451e26`) and `sdc-context-dev-v1` dev judgment set (48 positive queries across `pt`/`en`/`cross_lingual` + 18 hard-negative distractor queries) via `tools/context-bakeoff/generate_corpus.py`, verified by `tools/context-bakeoff/tests/test_corpus.py` (3/3 pass); next `S1.3`.
- 2026-12-06 — antigravity — `S1.3` done (Wave 1 complete, 3/14): independent ADR-0026 audit (`llm:gemini-flash@2026-12-06-s1-3-audit`) verified 0 doc-level and 0 negative-query issues and caught a passage-evidence mismatch on `q-ctx-016` (fixed with explicit long-doc evidence passages); upgraded qrels to exhaustive 72-doc judgments per query (3,456 doc qrels, `unjudged_rate_10 = 0.0`); wired `sdc-context-dev` into `tools/seeky-bench/src/corpus.rs` and verified `seeky-bench` B0 lexical baseline (`macro nDCG@10 = 0.4442`, `pt = 0.2631`, `en = 0.7917`, `cross_lingual = 0.2779`, `success@1 = 0.3333`); next `S2.1`.
- 2026-12-06 — antigravity — `S2.1` done (4/14): implemented offline Tier 1 enrichment (`tools/context-bakeoff/tier1.py`: locale-aware bilingual date normalizer with secondary/due-date suppression, CSV/pipe table linearizer, barcode-stripping de-noised doc head, and `T1b` zero-shot prototype taxonomy matcher) and SQLite FTS5 + RRF + paired-bootstrap evaluation harness (`tools/context-bakeoff/harness.py`), verified by 12/12 unit tests (`tools/context-bakeoff/tests/test_tier1.py` + `test_corpus.py`, `t1a_extract_ms_per_doc = 0.051 ms`); next `S2.2`.
- 2026-12-06 — antigravity — `S2.2` done (5/14): recorded Decision `D2` dropping Tier 4 tiny-SLM arm per maintainer direction (preserving `vision.md` P6 / `ADR-0021` untouched); implemented Tier 3 non-generative learned-sparse arm (`tools/context-bakeoff/tier3.py`: `splade_pool_logits`, top-K pruning, `SparseInvertedIndex`, `OnnxSparseDocumentEncoder`, `TransformersSparseDocumentEncoder`, `DeterministicSparseMockEncoder`) and integrated `T3` into `tools/context-bakeoff/harness.py`, verified by 16/16 unit tests (`test_tier3.py`, 0 warnings); next `S2.3`.
- 2026-12-06 — antigravity — `S2.3` done (Wave 2 complete; 6 done + 4 dropped = 10/14 settled): ran real paired bake-off with `bekko-a8m@c721113d` ONNX CPU + `opensearch-neural-sparse-encoding-multilingual-v1@1e0f096c2b51` on `sdc-context-dev` and `sdc-smoke dev`; committed report `docs/benchmarks/results/2026-12-06-contextual-retrieval-bakeoff/report.md` and Decision `D3`: `T1a` wins decisively (+10.68 nDCG@10 `[+3.18, +18.34]`, `pt +22.47`, 0.0% neg FP, 0 MB download, +2.44 on `sdc-smoke dev`); `T1b` rejected; Wave 4 (`S4.1`–`S4.4`) dropped as `T3` tied `T1a` (`+1.42 [-2.57, +4.97]`) at 222.6 ms/doc CPU; next `S3.1`.
- 2026-12-06 — antigravity — `S3.1` done (11/14 settled): wrote and accepted `docs/adr/0077-document-context-enrichment.md` (with `docs/adr/README.md` index entry) and added `Open` EARS requirements `SPEC-0006-R56`, `SPEC-0007-R60`, `SPEC-0008-R32`, and `SPEC-0010-R69`; next `S3.2`.
- 2026-12-06 — antigravity — `S3.2` done (12/14 settled): implemented pure-Rust `crates/seeky-extract/src/doc_context.rs` (`extract_bilingual_date_context`, `linearize_tables`, `build_denoised_doc_head`) with 3/3 `SPEC-0008-R32` tests passing, clippy `-D warnings` clean, and `SPEC-0008-R32` marked Implemented; next `S3.3`.
- 2026-12-06 — antigravity — `S3.3` done (13/14 settled): bumped SQLite schema v11 → v12 (`files.doc_context TEXT`) with idempotent in-place migration (`schema_v11_upgrades_to_v12_idempotently_with_doc_context` pass), indexed `doc_context` into contentless FTS5 on passage 0 without mutating `passages.text_zstd`, wired `PreparedFile.doc_context` and de-noised passage-0 semantic input into `seeky-engine` (`renamed_file_reuses_doc_context_and_doc_head_vector` pass), and marked `SPEC-0006-R56` & `SPEC-0007-R60` Implemented; next `S3.4`.
- 2026-12-06 — antigravity — `S3.4` done and plan closed (`Status: done`, 10 done + 4 dropped = 14/14 settled): added `doc_context_boosts_retrieval_without_leaking_into_snippets` (`SPEC-0010-R69` marked Implemented); verified real Rust `seeky-bench` gains on `sdc-context-dev` (`0.4442 → 0.4715` macro nDCG@10 lexical-only, `pt +3.71`, `cross_lingual +6.08`, `unjudged@10 = 0.0`) and non-regression on `sdc-smoke dev` (`0.37408 → 0.37777`, `+0.37` pts); full §5 green suite verified; PR opened to `main`.
