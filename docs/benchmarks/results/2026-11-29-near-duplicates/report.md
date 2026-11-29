# 2026-11-29 — search: near-duplicate detection and collapsing (WP-4.5)

| Field | Value |
|---|---|
| Work package / spec | WP-4.5 / [SPEC-0010](../../../specs/SPEC-0010-ranking-pipeline.md) v0.2 (R28–R33, §5.4) |
| Hypothesis | Collapsing exact and SimHash near-duplicates removes redundant results without losing relevant content: duplicate rate@10 on the duplicate-heavy slice falls toward Q4's ≤ 5 % while Recall@10 and nDCG@10 do not drop |
| Gate(s) | **Q4** (duplicate rate@10 on the duplicate-heavy slice, with Recall@10 not lower). Q1/Q2/Q6/Q7 are **not** measured: this work package reorders/drops duplicates and never changes retrieval, fusion, reranking, or diversity |
| Decision | **Mechanism adopted; Q4 as written not met on `sdc-smoke` dev.** The duplicate rate falls from 27.1 % to 15.4 %, but the residual is entirely duplicate kinds R29 deliberately refuses to collapse (same text in a different recorded extension, or a labeled version group). Family-aware nDCG@10 and Recall@10 are unchanged, so no content is lost. No default changes: `dedupe.enabled` stays `false` in the as-built v1 path and `simhash_hamming_threshold` stays unset |
| Commit | the WP-4.5 code commit; this report and the raw runs are committed on top |
| Config hash | `ed861df4ecb28cf4186c2b75a0ec69771dd283a9b57798cebba5a27d2f1b8aec` (`RankingConfig::default()`; **unchanged** from WP-4.1/4.2/4.4/4.7 — no knob, default, or shape moved; the measured systems are non-default configurations used offline) |
| Hardware tier | **T2** (this workstation: Intel Core Ultra 7 265KF, 20 logical cores, Windows 11 Pro). No latency, throughput, or memory entry is a budget claim |

## 1. Setup

- **Corpus and split**: `sdc-smoke`, **`dev` only**, corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`. The
  judgment set `sdc-smoke-v1` is frozen, hash
  `524300c7b5378ae2e8d96bdf9e06b131da99a285a00952a993327049c0e74c10`. The
  **40** `default`-configuration dev queries are evaluated; the `test` split
  does not exist for `sdc-smoke` and nothing here is tuned on it.
- **Candidate run**: the committed document-level lexical replay
  [`2026-11-29-lexical-bakeoff/raw/fts5.trec`](../../2026-11-29-lexical-bakeoff/raw/fts5.trec)
  (1,989 rows), which surfaced the duplicate pairs in adjacent ranks. It is a
  fixed input, not re-retrieved here.
- **Identities**: every document's content hash, byte count, modified time,
  relative path, version group, and duplicate-cluster label come from
  `corpus.jsonl`; the SimHash is the index-time
  `seeky_store::document_simhash`, the same function the fast lane records in
  `files.simhash`. The extension is the lowercased recorded extension.
- **Systems compared** (the collapse rule is the real
  `seeky_search::collapse_documents`; the metrics are the real
  `seeky_eval::evaluate`):

  | system | collapse | `simhash_hamming_threshold` | `max_size_ratio` |
  |---|---|---:|---:|
  | `as-is` | none | — | — |
  | `exact` | exact content hash only | unset | 1.5 |
  | `near-h4` | exact + SimHash | 4 | 1.5 |
  | `near-h8` | exact + SimHash | 8 | 1.5 |
  | `near-h12` | exact + SimHash | 12 | 1.5 |
  | `near-h16` | exact + SimHash | 16 | 1.5 |
  | `near-h16-ratio1` | exact + SimHash | 16 | 1.0 (guard check) |

  The canonical member is chosen by fused score descending, then indexed
  modified time newest first, then path quality (fewest components, shortest
  path in bytes, byte-wise ascending), then document ID ascending (R28). The
  version-group and duplicate-cluster labels are the R29 guard.
- **Metrics**: nDCG@10 (exponential gains), Recall@10, MRR@10, and duplicate
  rate@10 from `seeky_eval`. **Family-aware** nDCG@10 and Recall@10 are a
  secondary analysis in the same harness: every duplicate family (the union-find
  of `duplicate-clusters.jsonl`) counts once with its best grade, so the metric
  answers "did the collapse lose relevant *content*" instead of "did it stop
  returning the same content twice".
- **Command** (from the workspace root, Windows PowerShell; the harness is a
  scratch crate in `%TEMP%`, so no dev-dependency enters `seeky-search`):

  ```powershell
  pwsh -File docs/benchmarks/results/2026-11-29-near-duplicates/run.ps1
  ```

  Raw output: [`raw/metrics.tsv`](raw/metrics.tsv),
  [`raw/duplicate-heavy.tsv`](raw/duplicate-heavy.tsv),
  [`raw/residual.tsv`](raw/residual.tsv),
  [`raw/simhash-distances.txt`](raw/simhash-distances.txt),
  [`raw/boilerplate.txt`](raw/boilerplate.txt),
  [`raw/setup.txt`](raw/setup.txt), [`raw/inputs.sha256`](raw/inputs.sha256).
  Running it twice produced a byte-identical `metrics.tsv`.

## 2. Results

### 2.1 Quality on the duplicate-heavy slice (24 queries)

| system | nDCG@10 | Recall@10 | dup rate@10 | MRR@10 | family nDCG@10 | family Recall@10 |
|---|---:|---:|---:|---:|---:|---:|
| `as-is` | **0.4977** | **0.4772** | 27.08 % | 0.5500 | 0.5279 | 0.5851 |
| `exact` | 0.4429 | 0.4046 | 18.75 % | 0.5542 | 0.5279 | 0.5851 |
| `near-h4` | 0.4367 | 0.3907 | 18.33 % | 0.5542 | 0.5279 | 0.5851 |
| `near-h8` | 0.4292 | 0.3865 | 16.67 % | 0.5563 | 0.5279 | 0.5851 |
| **`near-h12`** | 0.4289 | 0.3957 | **15.42 %** | **0.5604** | **0.5282** | 0.5851 |
| `near-h16` | 0.4289 | 0.3957 | 15.42 % | 0.5604 | 0.5282 | 0.5851 |
| `near-h16-ratio1` | 0.4429 | 0.4046 | 18.75 % | 0.5542 | 0.5279 | 0.5851 |

All 40 dev queries behave the same way: `as-is` 0.5003 nDCG / 28.50 %
duplicate rate, `near-h12` 0.4674 / 17.75 %, family nDCG 0.5320 → 0.5322.

### 2.2 What remains in the top 10, by labeled duplicate kind

Summed over the 24 duplicate-heavy queries, top-10 only
([`raw/residual.tsv`](raw/residual.tsv)):

| system | exact_byte | exact_text | near_duplicate | scanned_variant | version | total |
|---|---:|---:|---:|---:|---:|---:|
| `as-is` | 40 | 20 | 14 | 25 | 15 | 114 |
| `exact` | 0 | 23 | 16 | 27 | 17 | 83 |
| `near-h12` | 0 | 23 | **0** | 29 | 19 | 71 |

The near-duplicate kind is fully collapsed. The three remaining kinds are
**not collapsible under R29 as written**:

- `exact_text` pairs are the same text in a different recorded extension
  (`.rtf` vs `.html`; the store's content hash is over bytes, so they also
  differ by hash);
- `scanned_variant` pairs are the text document and its scan (`.md` vs `.pdf`);
- `version` pairs carry a labeled version group, which R29's
  `version_group_members_never_collapse` keeps visible.

### 2.3 SimHash separability

Labeled near-duplicate pairs and a 500-pair negative control restricted to the
same extension and a size ratio of at most 1.5
([`raw/simhash-distances.txt`](raw/simhash-distances.txt)):

| population | pairs | Hamming min | Hamming p05/median | Hamming max |
|---|---:|---:|---:|---:|
| labeled `near_duplicate` | 12 | 4 | 10 (median) | 16 |
| negative control | 500 | 14 | 16 / 29 | 44 |

Nine of the twelve labeled near pairs are at or below 12; the other three are
13, 16, and 16. The control's minimum is 14, so **12 is the largest threshold
with no control pair inside it**; 16 overlaps the control's 5th percentile. On
this corpus 12 and 16 produce identical top-10 metrics and both remove every
near-duplicate from the slice, so 12 is the conservative value. The size guard
is visible in `near-h16-ratio1`: every labeled near pair has a size ratio
strictly above 1.0, so `max_size_ratio = 1.0` collapses none of them.

### 2.4 Boilerplate

Over 2,224 passages and 200 documents, 813 distinct passage hashes; the maximum
document frequency is 11 and **264 passages** sit at or above
`boilerplate_df_threshold = 8` (31 distinct hashes at df ≥ 8). Applying the real
`down_weight_boilerplate` with `boilerplate_factor = 0.5` multiplies exactly
those 264 scores by 0.5 and removes none
([`raw/boilerplate.txt`](raw/boilerplate.txt)). Boilerplate is not part of the
retrieval run here (the lexical replay is document-level), so the entry is a
mechanism check and a corpus statistic, not a quality claim.

### 2.5 Performance

Not measured. The document collapse is `O(n log n)` over the score-ordered
document list plus one canonical comparison per remaining document; the passage
cosine rule is `O(n²)` over the capped candidate set (≤ 160 passages at the
§4.2 defaults) and only runs when `passage_cosine_threshold` is set and the
snapshot hydrates vectors. S1–S6 remain WP-4.12/WP-1.7's; no budget is claimed
or changed here.

## 3. Analysis

### 3.1 The literal quality drop is duplicate-counting in the qrels, not lost content

The literal nDCG@10 and Recall@10 fall because `sdc-smoke-v1` grades **both**
members of an exact pair as separate positives with the same grade (verified:
`doc-contracts-pt-00001` and its `-copy-byte-01` are both grade 2 and 3 on the
same queries). Returning the pair twice is therefore "better" for a
document-ID metric, which is exactly the behavior Q4 asks the engine to stop.
Once the metric counts a duplicate **family** once with its best grade, the
ranking is unchanged: family nDCG@10 `0.5279 → 0.5282` and family Recall@10
`0.5851 → 0.5851`. The mechanism removes redundancy and loses no relevant
content on this corpus.

### 3.2 Why Q4's 5 % cannot be reached on this corpus

Q4's duplicate rate uses the union-find of **every** SPEC-0004 cluster kind,
while R29 deliberately refuses to collapse a pair across a recorded extension
or inside a labeled version group. On `sdc-smoke` the collapsible kinds
(`exact_byte`, the non-version `exact_text`/`scanned_variant` pairs that share
an extension) are only part of the duplicate-heavy slice; 71 of 240 top-10
slots (29.6 %) are still family repeats after the strongest configuration, and
all of them are kinds R29 forbids. **The gate and the rule are inconsistent on
this corpus**; this is a specification question for WP-4.12/ADR-0029, not a
defect in the collapse.

### 3.3 The residual has one clear follow-up

`exact_text` and `scanned_variant` pairs are the same *content* in another
representation. Collapsing them safely needs a representation-level identity
(SPEC-0008's content hash / a scan-to-text link) or the visual pack
(SPEC-0016), not a wider SimHash threshold: their extensions differ, and the
R29 extension guard exists to stop a `.md` from hiding a `.pdf` that may carry
figures the text lost. Extending dedupe across extensions is a spec change, not
a tuning change.

### 3.4 Behaviour changes to report

- **v1 path unchanged**: `baseline_config` still sets `dedupe.enabled = false`
  (and `document.enabled = false`); `golden_lexical` passes byte-identically,
  `golden_hybrid_cpu` is hardware-gated (local model, ONNX Runtime, PDFium) and
  is not run in this hardware-free session, and the `RankingConfig` default hash
  is unchanged. The v1 call site passes the store snapshot as the dedupe seam,
  but with the stage disabled it is never consulted.
- **New internal outcome field**: `RankingOutcome::duplicates` carries the
  canonical-to-alternates clusters (R33). The frozen SPEC-0002 payload and
  `RankingDiagnostics` shape are untouched; no shell command changed.
- **Passage dedupe is now genuinely idempotent** (transitive hash/cosine
  clusters, best member kept) and boilerplate is a separate, non-idempotent
  multiplier applied once before aggregation. The old WP-4.1 passage pass
  counted hashless passages in `missing_digest`; R30/R33 define that counter
  for **documents**, so it now counts documents once and hashless passages stay
  unique without inflating it.
- **A quoted-phrase match is never hidden** (R14): a document that matches a
  query phrase is excluded from the collapse, so a phrase result cannot be
  demoted to an alternate.
- **The `version_group` reading is recorded**: R29's verification name
  (`version_group_members_never_collapse`) is read as "a labeled version is
  never a near-duplicate", stronger than the sentence's "whose identity
  differs"; the report's `near-h12` residual keeps 19 version repeats for that
  reason. This is noted for the acceptance reviewer.

### 3.5 Threats to validity

- 40 dev queries, one corpus, one retrieval run; no confidence interval is
  meaningful for a deterministic post-ranking transform, so none is reported.
- The run is document-level lexical only. A dense channel changes which
  documents are adjacent, not the collapse rule.
- The family-aware metric is a secondary analysis in the harness, not a
  `seeky_eval` metric; its gains (`2^g − 1`, log2 discount, family best grade)
  are stated in §1 and implemented in `harness.rs`.
- `duplicate rate@10` is the eval harness's union-find definition, not a
  per-query judgement of "would a user call these the same".

## 4. Decision and follow-ups

**Decision: the mechanism ships; no default changes; Q4 as written is not met
on `sdc-smoke` dev and is escalated.** R28–R33 are implemented and tested. The
§4.2 values stay as written: `dedupe.enabled` remains `false` in the as-built
v1 `baseline_config` (the spec's table says true, but nothing consumes the
document layer in v1; flipping it would change the frozen v1 hits and is a
WP-4.12 decision), and `simhash_hamming_threshold` stays unset (exact-hash
collapse only) until a report adopts a value.

Follow-ups:

- **WP-4.12 / ADR-0029**: decide Q4's duplicate rate over *collapsible* kinds,
  or define the gate on family-aware recall. The evidence here shows the
  current pair of definitions cannot both hold on `sdc-smoke` dev.
- **WP-4.12**: if a threshold is adopted, **12** is the measured conservative
  value (no negative-control pair at or below it; same top-10 result as 16).
- **Spec change (needs an ADR)**: cross-extension or scan-to-text collapse is
  the remaining source of duplicate rate; it must not be smuggled in through
  the SimHash threshold.
- **SPEC-0006/WP-4.3**: `DedupeHydration::passage_vectors` returns empty on the
  store snapshot, so the R31 cosine rule is always the counted skip in the
  real path; the rule and its counter are proven with fake vectors in
  `passage_cosine_threshold_is_enforced`. Hydrating the active generation's
  vectors is the follow-up.

## 5. Reproduction

All commands from the workspace root, Windows PowerShell.

```powershell
# 1. The R28-R33 unit and property tests.
cargo test -p seeky-search --lib document::dedupe

# 2. The pipeline wiring (collapse in the hit list, top result, R30 no-op).
cargo test -p seeky-search --test pipeline dedupe

# 3. The store read seam (digest, document identity, document frequency).
cargo test -p seeky-store --test dedupe_hydration

# 4. The Q4 tables and raw runs (scratch crate; writes raw/ beside this report).
pwsh -File docs/benchmarks/results/2026-11-29-near-duplicates/run.ps1

# 5. The v1 identity and inspection.
cargo test -p seeky-engine --test golden_lexical
cargo tree -p seeky-search
```

Checks run for the code commit: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`,
`cargo test --workspace`, `cargo deny check`, `cargo tree -p seeky-search` (no
`seeky-store`).
