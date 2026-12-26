# Retrieval Engine

| Field | Value |
|---|---|
| Status | Accepted target contract (stages exist; defaults are benchmark-owned) |
| Date | 2026-11-27 (v2; supersedes v1 of 2026-11-26); updated 2026-12-26 for one relevance score |
| Governs | Query analysis, candidate generation, the relevance score, ranking stages, snippets, progressive delivery |
| Related | [ADR-0110](../adr/0110-one-relevance-score.md), [ADR-0115](../adr/0115-a-word-that-no-file-has-is-missing.md), [ADR-0013](../adr/0013-hierarchical-multilingual-retrieval.md), [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md), [methodology](../benchmarks/methodology.md), [candidates](../benchmarks/candidates.md) |

The retrieval engine optimizes, in order: **finding the right documents**, then
**showing the right passages**, then **avoiding redundancy** — while meeting
interactive latency budgets on CPU. It is a cascade: cheap, high-recall stages
first; expensive neural stages on a bounded candidate set; results delivered
progressively.

The numbers in this document are the defaults of `RankingConfig` (SPEC-0010
§4.2). They change only with a benchmark report.

## 1. Definitions

| Term | Meaning |
|---|---|
| Passage | Contiguous span of extracted text with source offsets and a locator (page/slide/sheet/line) |
| Document | One indexed file; one or more passages |
| Candidate set | Passages/documents produced by first-stage retrievers |
| Retriever | Filename/path, lexical (BM25), dense, (gated) learned-sparse, and (optional pack) visual first-stage search |
| Visual unit | An image, slide, figure, or page region embedded as one vector by the visual pack ([ADR-0023](../adr/0023-multimodal-ready-engine.md)); never sent to the text cross-encoder or snippet engine |
| Reranker | Multilingual cross-encoder scoring `(query, passage)` pairs |
| Relevance score | The one number from 0 to 1 that orders candidates and documents; the reranker can add to it |
| Near-duplicate | Substantially redundant document/passage (copies, versions, boilerplate) |
| Snippet engine | Query-aware extractive selection of original sentences for display (the search-engine "pruner") |

## 2. Pipeline

```text
query
  │
  ├─ 0. Query analysis (no LLM)
  │      normalize · language ID · words · quoted phrases · identifiers ·
  │      filename-like · inline filters (ext:, in:, date) · query class → stage budget
  │
  ├─ 1. Candidate generation (parallel) and score
  │      filename/path ─┐
  │      lexical BM25 ──┼─► copies joined ─► one relevance score per candidate
  │      dense ANN/flat ┘
  │      [learned sparse: gated] [visual: optional pack]
  │                         ═══ Stage "Instant": filename+lexical, score without meaning ═══
  │
  ├─ 2. Document layer
  │      group by document · per-document candidate cap · passage and
  │      near-duplicate collapsing · a document is worth its best candidate
  │                         ═══ Stage "Hybrid" emitted ═══
  │
  ├─ 3. Diversity and presentation
  │      diversity (MMR, off by default) · final per-document limits ·
  │      extractive snippets + highlights · locators
  │                         ═══ Stage "Refined" emitted ═══
  │
  └─ 4. Reranking (bounded, adaptive, optional)
         cross-encoder on best passages of top documents · adds to the score
                            ═══ Stage "Reranked" emitted ═══
```

## 3. Query analysis

Deterministic, sub-millisecond, multilingual:

- Unicode normalization; case folding and diacritic folding for lexical keys
  (the original query is kept for dense/reranker input).
- The words of the query are one list of concepts (a word with its singular and
  plural), read by every stage ([ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md)).
- Quoted phrases → exact phrase constraints; must be preserved through every
  stage (exact-match candidates are never dropped by neural stages).
- **Identifier detection** (UUIDs, hashes, letters with at least three digits,
  version strings, e-mail-like tokens, paths that end in the name of a file) →
  class `identifier`.
- **Filename-like detection** (the name of a file with its extension, a path that
  ends in one, snake case) → class `navigational`. An extension typed as a
  word is a word.
- Inline filters: `ext:pdf`, `in:<folder>`, date expressions (pt/en) → metadata
  pre-filters pushed into every retriever (filtering after retrieval destroys
  recall).
- Query class (navigational / identifier / mixed) only decides the stage budget
  and whether the reranker may run. It changes no weight and no order.
  Identifier queries stop after Hybrid; the other classes may run every stage.
  A class rule that hurts any query category beyond tolerance is removed.

## 4. Candidate generation

| Retriever | Unit | Default depth | Notes |
|---|---|---:|---|
| Filename/path | document | 40 | Prefix/substring/fuzzy over names and path segments; instant |
| Lexical BM25 | passage | 200 | Language-aware analyzers (stemming for pt/en is benchmark-gated); phrase support |
| Dense | passage | 200 | Quantized first pass + rescoring if selected; metadata pre-filtering |
| Learned sparse (gated) | passage | 200 | Inference-free document-side models only if they beat BM25 at equal latency |
| Visual (optional pack) | visual unit | 0 (pack off) | Text queries are embedded by the visual channel's text encoder (or reuse the text query vector in a unified model); image queries load the vision encoder on demand. Never runs on the text query path when the pack is off |

### 4.1 One relevance score

One score orders every query ([ADR-0110](../adr/0110-one-relevance-score.md),
[ADR-0115](../adr/0115-a-word-that-no-file-has-is-missing.md), SPEC-0010 §5.9).
The lists only say which passages and files are candidates, and give the cosines.
No ranks are joined. Each candidate gets the evidence of all sources for each
word: places in the passage (`p`), words of the file name (`n_name`), folders
(`n_folder`), and places in all passages of the file (`d`). Rarer words weigh
more (`w`).

```text
x       = p / L_passage + 40 · n_name / L_name + 3 · n_folder + 0.05 · d / L_document
text    = ( Σ w · x / (x + 0.3)  /  Σ w )²
a       = min(0.6, 0.2 + 3 · (1 − cover))
meaning = 0.7 · (cosine − lowest) / max(highest − lowest, u)
score   = a · meaning + (1 − a) · text
```

- `cover` is the largest weighted share of the words that one candidate has. A
  word that no file has counts as missing in it, and takes no part in `text`.
- `u` is the usual difference of cosines of the model, from its manifest.
- Without a vector, or without a list by meaning, `score = text`. A candidate
  with a vector outside that list has `meaning = 0`.
- **Files with a code first.** Files that have more codes of the query (in a
  passage, the name, or a folder) come first, then the score. Equal scores: the
  newer file, then the better path (SPEC-0010-R88, R89).
- The place of each result in each list, and the parts of its score, are kept for
  diagnostics and result tags.
- **Cross-modal rule** ([ADR-0023](../adr/0023-multimodal-ready-engine.md)):
  raw similarity scores from different modalities are never compared or
  summed, even inside one shared embedding space (modality gap). A visual
  channel needs its own scaling inside its own list before it enters the score;
  this is not designed yet. Whether image results are interleaved with
  documents or shown as a separate group is decided in SPEC-0014, informed by
  gate Q8 (text-intent slices must not regress with the pack enabled).

## 5. Document layer

### 5.1 Grouping and candidate caps

- Group passage candidates by document.
- At most **8** passages per document are kept, for the snippet and the preview.

### 5.2 A document is worth its best candidate

A document, and a group of copies, has the score of its best candidate. Its other
passages add nothing. Equal scores are ordered as in §4.1.

### 5.3 Copies and near duplicates

- Copies (files with the same text, also recognized text) are one document. They are joined before the
  candidates are scored; the file whose name fits the query is shown, else the newest
  ([ADR-0106](../adr/0106-every-file-can-be-found.md), SPEC-0010-R76).
- Near-duplicate documents: SimHash (64-bit over word shingles) computed at
  index time; Hamming threshold tuned; optional MinHash-LSH clusters.
- Near-duplicate passages of one document: passage hash + embedding cosine threshold.
- Boilerplate: passages whose hash appears in many documents (copies count once) are
  down-weighted before the document takes its best.
- Canonical selection by score, then freshness, then path quality; alternates
  remain reachable through a duplicate-cluster indicator.
- False-collapse guard: documents with small but meaningful differences (two
  contract versions) must not merge; thresholds are tuned on labeled pairs.

### 5.4 Length-bias correction

- BM25 keeps its length normalization; `k1` and `b` are tuned per analyzer.
- Dense: very short passages (titles, fragments) produce spuriously high
  cosines → minimum-length handling and length-bucket calibration (off by default).
- Cross-encoder: score calibration by passage length bucket (neutral by default).
- Score: the counts of a passage, a name, and a file are divided by their length,
  `L = 1 − b + b · length / average`, so long files do not win by having more
  chances to match.
- Evaluated on length-stratified queries; reported as its own ablation.

## 6. Refinement

### 6.1 Cascaded, adaptive reranking

- Off by default; a setting turns it on.
- Rerank the **best passage of the top N documents** (default N = 10, up to 2
  passages each; depth is a benchmark knob), not all passages. The depth is the
  largest that meets S6, with a floor of 10 pairs (ADR-0027).
- For each document that it reads, `score + 0.35 · r`, where `r` is the highest
  probability of its read passages. Other documents keep their score and may stay
  above. Files with a code stay first (SPEC-0010-R91).
- Progressive: reranked results replace the Refined ordering when they
  arrive and never block it; the reorder does not move the item under the
  pointer or keyboard focus.
- Passage input truncated to a tuned token budget (default 512 tokens) — the
  cost driver on CPU.
- Adaptive budget by query class and observed latency; a confident filename hit
  can skip it (off until a margin is tuned).
- Score caching per `(query, passage-hash)` for incremental typing.
- **Fail open:** reranker absent, slow, or failing → keep the Refined ordering.
- Visual units are not reranked; a multimodal reranker is out of scope until a
  bake-off justifies its cost (ADR-0023).
- Optionally offloaded to the NPU when validated.

### 6.2 Diversity

- Cross-document diversity with MMR over document vectors (mean of passage
  vectors), off by default:
  `MMR(d) = λ·rel(d) − (1−λ)·max_sim(d, selected)`, `λ = 0.8`.
  Diversity never promotes an irrelevant document to fill a quota, and reorders
  only files with the same number of codes.
- Final per-document passage limit: **3** shown passages, and only when they
  cover different aspects.

## 7. Presentation: query-aware extractive snippets

The file-search equivalent of a pruner selects original text for a human; it
never compresses, summarizes, or rewrites.

- Sentence segmentation (Unicode rules, multilingual).
- Candidate sentences scored by lexical overlap plus semantic similarity
  (reusing the embedder or, if a bake-off proves it worth the cost, a small
  scorer model) — only for **visible** results.
- Readable windows (initial 200–320 characters), original boundaries, exact
  term highlights, best-sentence highlight for semantic-only matches.
- Locators let the shell open the file at the page/line when the OS app
  supports it.
- Evaluated with snippet evidence-hit rate and span F1 on annotated passages.
- Visual results show a locally generated thumbnail and their locator (page,
  slide); no generated caption or description is ever produced
  ([ADR-0021](../adr/0021-no-generative-models-in-product.md)).

## 8. Progressive delivery and latency

| Stage | Includes | Budget source |
|---|---|---|
| Instant | Analysis, filename, lexical, score without meaning, copies, grouping, snippets | S1 in methodology |
| Hybrid | + dense, score with meaning, document layer | S2 |
| Refined | + diversity, snippets | S3 |
| Reranked | + cross-encoder added to the score, reordered in place ([ADR-0027](../adr/0027-progressive-reranking-budget.md)) | S6 |

Performance techniques required by design: resident models; query embedding in
parallel with lexical/filename retrieval; LRU cache of query embeddings; bounded
candidate sets; cancellation between stages; reranking and snippet extraction
only for visible results; memory-mapped indexes.

## 9. Configuration

All knobs live in one versioned `RankingConfig`
(`crates/seeky-core/src/ranking.rs`), with defaults owned by benchmark reports:

| Parameter | Default |
|---|---:|
| Filename / lexical / dense / visual depth | 40 / 200 / 200 / 0 (no pack) |
| What a depth of the lexical and the dense list counts | places: equal passages share one, one file holds at most 8 (ADR-0112) |
| BM25 `k1` / `b` | 1.2 / 0.75 |
| Score: saturation | 0.3 |
| Score: name / folder / document weight | 40 / 3 / 0.05 |
| Score: text power / meaning height | 2 / 0.7 |
| Score: share of meaning (min / slope / max) | 0.2 / 3 / 0.6 |
| Score: cover saturation | 1.2 |
| Passages per document kept | 8 |
| Reranker (off): documents / passages of each / pairs per call | 10 / 1 / 10 |
| Reranker passage token budget / weight | 512 / 0.35 |
| MMR `λ` (diversity off) | 0.8 |
| Passages shown per document | 3 |
| SimHash Hamming / passage cosine threshold | unset (exact hash only) |

## 10. Invariants (property-tested)

1. Quoted exact matches present in the corpus appear in results.
2. No document appears twice in a result list; cluster alternates are hidden.
3. Each stage's output is a re-ordering/subset of its input plus documented
   additions; stages never invent documents.
4. Disabling any optional stage yields the previous stage's ordering
   (fail-open).
5. Metadata filters are honored by every stage.
6. Results are deterministic for a fixed index, config, and query.

## 11. Modules (`crates/seeky-search`)

| Module | Responsibility |
|---|---|
| `query/` | Normalization, concepts, classification, filter and Boolean parsing |
| `retrieve/` | Filename, lexical, and dense adapters over the `seeky-core` index traits |
| `score.rs`, `score/` | The relevance score: counts, candidates, order, why a result is there |
| `document/` | Copies, grouping, dedupe, length correction |
| `rerank.rs` | Cross-encoder orchestration, budgets, caching, fail-open |
| `diversity.rs` | MMR, final limits |
| `snippet/` | Sentence segmentation, scoring, highlighting, locators |
| `pipeline.rs` | Stage orchestration, cancellation |
| `progressive.rs`, `outcome.rs` | Progressive emission, result and diagnostics types |
