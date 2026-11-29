# 2026-11-29 - eval: real `sdc-smoke` dev smoke evaluation (lexical)

| Field | Value |
|---|---|
| Work package / spec | WP-1.2 / SPEC-0003 (R15-R22, R32); evidence for the WP-1.8 gate |
| Hypothesis | The published `sdc-smoke-v1` judgments make the harness's real, hardware-free lexical run reproducible; it fixes the quality baseline the WP-1.8 smoke gate compares against |
| Gate(s) | None claimed by this report. Q2 (quality) evidence only; S1/S2/S3, I3, and R3 are not measured here (no latency, throughput, or memory run) |
| Decision | NotApplicable - benchmark evidence, no default, model, or budget changes |
| Commit | `b1a61b4f7fa0954b17a05f3404d3ee6efa47ea6c` (clean tree, `--require-clean`) |
| Config hash | `fe55cc5329f8f42de7784ffbab3cd7976a621a27c66a75a36c760c4e7bf88b49` (harness hash of the canonical engine snapshot, corpus, and eval settings) |
| Hardware tier | **T2** (this workstation, not T1): Intel Core Ultra 7 265KF, 20 logical cores, Windows 11 Pro. No latency or throughput entry is a budget claim |

## 1. Setup

- **Corpus**: `sdc-smoke` (`bench/corpora/sdc/sdc-smoke/`), split **`dev`** only,
  configuration `default`. Corpus hash
  `365511dd074fea2c577f75cf160fc933c398954b8b3949a8c67d0a5c80118234`.
  The default root is `files/documents` (180 files); the source-code root is
  not indexed (`code_enabled = false`).
- **Judgments**: `sdc-smoke-v1` (`bench/qrels/sdc/sdc-smoke-v1/`), frozen
  (`state: frozen`, `test_exposure: not-applicable`). Judgment-set hash
  `524300c7b5378ae2e8d96bdf9e06b131da99a285a00952a993327049c0e74c10`;
  dataset fingerprint
  `7f6cd6369ef49a6251a65fcce1ee542c0993792f94350438f36a1ba763bb4821`.
  The set has **45 dev queries and 0 test queries**, so no `test` split can be
  run and none was; there is no tuning on a test split.
- **Queries evaluated**: the 40 queries whose `configuration` is `default`
  (5 `code_search` queries require `code_enabled` and are excluded, as in the
  CI smoke gate). Categories: 8 categories x 5 queries; language slices:
  20 `en`, 15 `pt`, 5 `cross_lingual`.
- **Metric**: document-level judgments only (`qrels.dev.documents.jsonl`);
  documents are scored by the harness's document-level pooling of passage
  hits. Passage metrics are not produced (`passage_run: null`) because the
  corpus's block-locator mapping is out of scope for WP-1.2.
  Metrics: nDCG@10, MRR@10, Recall@100, Success@1; retrieval depth 100
  (`--limit` default). The "weighted nDCG@10" column is `null` because the
  judgment set defines no category weights; the macro and language-slice
  figures below are unweighted means over their queries.
- **Configuration**: `tools/seeky-bench/configs/ci-smoke-lexical.json`
  (`{"schema_version":1,"name":"ci-smoke-lexical","backend":"cpu","semantic":false}`),
  file SHA-256 `861423c803a27cb735d19cb438cdb10f363424ce6576ee1f527419eaa7d75394`.
  **This is lexical-only (`semantic = false`): no embedding model, no model
  download, no ORT session, CPU provider.** The embedding-model evaluation is
  WP-2.6 Stage B, not this report.
- **Canonical engine settings** (`raw/config.snapshot.json`): FTS5 lexical
  candidate depth 80, filename depth 40, dense depth 80 (unused), RRF
  `k = 60` with equal weights, `default_limit = 20`,
  `evaluation_max_hits = 1000`, query cache off, document aggregation off,
  `intra_op_threads = 20`.

### Index

The evaluation needs a fresh index of the same corpus and config:

```powershell
$env:CARGO_TARGET_DIR="<shared target>"
cargo run -p seeky-bench --release -- index --corpus sdc-smoke `
  --data-dir <scratch>/dev-data `
  --config tools/seeky-bench/configs/ci-smoke-lexical.json `
  --output <scratch>/dev-index
# indexed 93 documents / 98 chunks into <data-dir> (95 ms)
```

Index config hash `aa7c871458860cba93f929e6569d29644f7ae0a0ee5fcf5d8e044fe440564ee8`
(`raw/index.json`). The 95 ms is a T2 wall-clock note, never a budget claim.

**Extraction coverage (validity limit, stated up front).** 93 of the 180
documents are indexed:

| Corpus files (default root) | Count | Indexed |
|---|---:|---|
| `.md` | 27 | 27 |
| `.txt` | 20 | 20 |
| `.html` | 14 | 14 |
| `.docx` | 13 | 13 |
| `.xlsx` | 11 | 11 |
| `.pptx` | 8 | 8 |
| `.pdf` | 17 | **0** (skipped) |
| `.epub`, `.eml`, `.rtf`, `.odt`, `.png` | 70 | **0** (outside the extractor allowlist) |

The 17 PDFs are skipped because the lexical engine mode points PDFium at
`<data-dir>/missing-pdfium.dll` by design
(`crates/seeky-engine/src/engine.rs`, `Engine::open_lexical`); the runner's
pinned PDFium is therefore not used, and this also holds in the WP-1.8 CI
job. Six of the 17 PDFs are image-only scans; the remaining 11 contain text.

Of the **164 relevant document judgments** (grade > 0) for the 40 evaluated
queries, only **71 (43.3%)** point at a document the lexical index holds;
30 point at a skipped PDF and 63 at an unsupported format. The figures below
are therefore a **lower bound** for lexical retrieval over the full corpus,
not an estimate of lexical quality on all 180 texts. `needle_in_haystack`
is affected most (10 of its 15 relevant judgments are PDFs).

### Evaluation

```powershell
cargo run -p seeky-bench --release -- eval --corpus sdc-smoke --split dev `
  --config tools/seeky-bench/configs/ci-smoke-lexical.json `
  --data-dir <scratch>/dev-data --output <scratch>/dev `
  --require-clean --work-package WP-1.2 --spec SPEC-0003
# eval sdc-smoke Dev: 40 queries, 1649 hits (filter mode pushdown)
```

Exit code 0. The recorded commit is `b1a61b4` with `dirty: false`. A second
identical run (fresh output, same index) reproduced `run.trec` byte for byte
(SHA-256 `27b1b037...`), so the run is deterministic in that checkout; see
the checkout sensitivity in section 3.

## 2. Results

### Quality

Document-level, `dev`, depth 100, 40 queries. All values are as emitted by
`seeky-bench` (`raw/summary.md`, `raw/results.json`); nothing is hand-edited.

| System | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |
|---|---:|---:|---:|---:|---:|---:|---:|
| `fe55cc53` (lexical, CPU) | - | 0.220418 | 0.329025 | 0.164882 | - | 0.387683 | 0.352976 |

Macro over the 40 queries: **nDCG@10 0.267780**, **MRR@10 0.352976**,
**Recall@100 0.387683**, **Success@1 0.275000**. 1,649 hits total
(41.2 per query); 0 unmapped chunks; 0 queries without a positive judgment;
no harness warnings.

### Per-category (n = 5 each)

| Category | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|
| conceptual | 0.334698 | 0.453571 | 0.583333 | 0.400000 |
| cross_language | 0.164882 | 0.233333 | 0.393333 | 0.200000 |
| exact_identifier | 0.289279 | 0.191667 | 0.600000 | 0.000000 |
| exploratory | 0.396589 | 0.661905 | 0.424798 | 0.600000 |
| filename_partial | 0.261315 | 0.266667 | 0.300000 | 0.200000 |
| known_item | 0.326557 | 0.300000 | 0.466667 | 0.200000 |
| mixed_semantic_metadata | 0.000000 | 0.000000 | 0.000000 | 0.000000 |
| needle_in_haystack | 0.368917 | 0.716667 | 0.333333 | 0.600000 |

### Language slices

| Slice | Queries | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| `pt` | 15 | 0.220418 | 0.251190 | 0.350000 | 0.200000 |
| `en` | 20 | 0.329025 | 0.459226 | 0.414533 | 0.350000 |
| `cross_lingual` | 5 | 0.164882 | 0.233333 | 0.393333 | 0.200000 |

### Performance

Not measured in this run; `raw/results.json` has no performance block for an
`eval` run. No S1/S2/S3 latency, I3 throughput, or R3 memory claim is made.
Environment: T2, 20 logical cores, AVX2, Windows (`raw/environment.json`).

### Pareto view

Not generated; this report makes no quality/latency trade-off claim.

## 3. Analysis

- **Lexical-only by construction.** `semantic = false` opens
  `Engine::open_lexical`, so only the FTS5 lexical and filename channels can
  match. This is the configuration the WP-1.8 smoke gate compares, so these
  numbers are its baseline shape, not a candidate model result.
- **`mixed_semantic_metadata` is 0.0 in this lexical run.** Its five queries
  pair a document title with exact extension/date/folder filters; the lexical
  channels retrieve none of the relevant documents (three of the five
  relevant judgments are for indexable formats), so every metric is 0. This
  category is what WP-2.6 Stage B is expected to separate; it is not evidence
  of a ranking regression here.
- **Coverage, not ranking, is the dominant limit.** Only 93/180 documents are
  in the index (see the table above), and only 71/164 relevant document
  judgments are retrievable at all. The categories with the largest skipped
  share show it: `needle_in_haystack` has 10 of 15 relevant judgments on PDFs
  and Recall@100 0.333, and `filename_partial` has 5 of 8 on unsupported
  formats and Recall@100 0.300.
- **Document metrics only.** Passage metrics would need the block-locator
  mapping (SPEC-0004) which the corpus does not expose to the harness yet;
  the run records `passage_run: null` and `unmapped_chunks: 0`.
- **Determinism within a checkout; path sensitivity across checkouts.** The
  second run in the same worktree reproduced the TREC run exactly. The
  filename channel still matches the absolute path (decision log D-0006), so
  changing the checkout directory name changes the en/`needle_in_haystack`
  results: the CI run of this same engine (`eba1c04`, docs-only on top of
  `b1a61b4`) reports macro nDCG@10 0.272380 and `needle_in_haystack` 0.469279,
  while this checkout reports 0.267780 and 0.368917. Only comparisons inside
  one checkout pair (the WP-1.8 gate) are like-for-like; the absolute numbers
  here are specific to this environment.

### CI corroboration and checkout sensitivity

The same command runs in `.github/workflows/smoke-gate.yml` on every PR. On
this report's own PR ([#52](https://github.com/bgeneto/seeky/pull/52), head
`eba1c04`, docs-only on top of `b1a61b4`) the gate passed `WITHIN_THRESHOLD`
([run 46232164166](https://github.com/bgeneto/seeky/actions/runs/46232164166)):
baseline `a4467d3` macro nDCG@10 **0.266008** vs candidate **0.272380**.

The candidate artifact is the same engine as this report, but it scores
differently because the filename channel matches the absolute checkout path
(decision log D-0006): the CI candidate has en 0.338226 (here 0.329025) and
`needle_in_haystack` 0.469279 (here 0.368917), while `pt` (0.220418) and
`cross_lingual` (0.164882) match exactly. An earlier run on PR #72
([run 46230764502](https://github.com/bgeneto/seeky/actions/runs/46230764502),
baseline `f4aafbb`, candidate `1d8b546`) likewise passed, 0.267579 vs
0.274024. Only comparisons inside one checkout pair are like-for-like; the
gate does exactly that.

The harness config hashes differ (`f2680892` in CI vs `fe55cc53` here) because
the canonical snapshot includes `intra_op_threads` (4 on the 4-vCPU runner, 20
here); the config **file** and the corpus/judgment inputs are identical.

## 4. Decision and follow-ups

- No default, model, threshold, or budget changes: status `NotApplicable`.
  No ADR is created or updated.
- This run completes WP-1.2's last open item (the real `sdc-smoke` eval on the
  published judgments). The WP-1.8 gate already consumes the same command and
  config; see the activation record in
  [`../../smoke-gate-activation.md`](../../smoke-gate-activation.md).
- **Follow-up (WP-2.6 Stage B):** the embedding-model evaluation
  (`semantic = true`) is the first run that can measure the semantic
  categories and the full language slices on the same corpus.
- **Follow-up (orchestrator decision, not this report):** the lexical mode's
  deliberate PDFium disablement makes the WP-1.8 workflow's pinned-PDFium
  step ineffective and caps smoke coverage at 93/180 documents. Either the
  gate should gain a supported lexical-with-extraction mode (a code and CI
  change) or the gate's contract should be documented as PDF-free and the
  PDFium runner step dropped. This report changes neither.
- **Follow-up (extraction, later phases):** `.epub`, `.eml`, `.rtf`, `.odt`
  are outside the current allowlist and account for 63 of the 164 relevant
  judgments; adding them is WP-2.x/Phase 3 extraction work, not a benchmark
  change.

## 5. Reproduction

Raw artifacts are committed beside this report under `raw/` exactly as the
harness wrote them (contents unchanged):

| File | SHA-256 |
|---|---|
| `raw/results.json` | `ad74640c38d0e178f46844fb27eee1fb578af4af47e92f77d0a6f0d99e5e7bee` |
| `raw/run.trec` | `27b1b0372b8503857e33633b7bb0c349bd9402820414642678dd015d6a99330f` |
| `raw/config.snapshot.json` | `aa7c871458860cba93f929e6569d29644f7ae0a0ee5fcf5d8e044fe440564ee8` |
| `raw/environment.json` | `21b019bed32be24f1e3e7d3cbe36f62034ad2b6eb608b1ef603edcebef36abae` |
| `raw/summary.md` | `fb1df5a8b7078f7a07e5f5be5310f2e2277a9e3d4ae3a2abf9a8b1189fe461c3` |
| `raw/checksums.sha256` | the harness's own list of the five artifacts above |
| `raw/index.json` | `0534c281db5f82ae6e01926a7a127450721382d82c6afd2e14b095bc86113926` (index sidecar) |

Steps, from the repository root at `b1a61b4` with a clean tree:

1. Build: `cargo build --release -p seeky-bench` (shared `CARGO_TARGET_DIR`).
2. Index: the `index` command in section 1, into a scratch `data-dir` outside
   the worktree.
3. Evaluate: the `eval` command in section 1 with `--require-clean`.
4. Copy the five emitted artifacts and the index sidecar into `raw/`; do not
   re-serialize them. The `checksums.sha256` in `raw/` verifies the result.
5. `test` split: not run and not runnable (`query_counts.test = 0`); no test
   judgments are exposed by `sdc-smoke-v1`.
