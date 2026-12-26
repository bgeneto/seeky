# ADR-0070 — Query-time high-DF pruning on unquoted FTS5 `OR` queries

- **Status:** Accepted (maintainer directive, 2026-12-05, implement in full; refines [ADR-0030](0030-lexical-engine-and-analyzer.md); records the future plural/inflection intention without implementing it; decision 5 superseded by [ADR-0095](0095-startup-critical-path.md); decisions 2 to 5 amended by [ADR-0104](0104-function-words-leave-the-full-text-query.md))
- **Date:** 2026-12-05
- **Related:** [ADR-0030](0030-lexical-engine-and-analyzer.md), [ADR-0046](0046-bm25-parameters-with-the-query.md), [ADR-0055](0055-strict-boolean-and-phrase-search.md), [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md), [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md), plan `2026-12-05-lexical-query-pruning-and-nfc`

## Context

Seeky deliberately keeps every token in the FTS5 index (ADR-0030): exact
phrase and strict Boolean search depend on it, the neural encoders need intact
sentences, and a static `pt`/`en` stopword list fails on the other languages of
P5 and on corpus-specific boilerplate. BM25's idf already down-weights common
terms, so leaving them in the index costs no ranking quality.

It does cost query time. The ranking pipeline translates a plain multi-term
query into an unquoted FTS5 `OR` expression (`"term1"* OR "term2"* OR ...`).
On a 190k-passage corpus, function words such as `de`, `do`, `o`, `a`, `the`,
`of`, and `and` match 50–95% of passages. SQLite FTS5 still walks and scores
every posting entry for those terms even though their idf is near zero, adding
tens to hundreds of milliseconds to the instant stage (`S1`, ≤ 30 ms p95 warm).

A second, related correctness gap is Unicode normalization. Extraction and
query parsing already produce NFC, but `files.title`, OCR-transcribed passages,
and the Rust-side custom BM25 term counting could still see NFD input (common
on macOS APFS/HFS+ file names and some PDF/OCR engines), so an NFC query could
miss a visually identical name or passage.

## Decision

1. **No index-time stopword removal and no stemming.** ADR-0030 stays in force
   for the default hybrid FTS5 index. The index keeps every token, the exact
   phrase and Boolean paths keep their semantics (ADR-0055), and no schema or
   FTS table is rebuilt.
2. **Prune only at query time, only from the match expression.** The store may
   omit high-document-frequency terms from a lexical query immediately before
   FTS5 sees it:
   - the expression must be a pure flat, unquoted `OR` list of the form
     `"term"* OR "term"*` (the ranking pipeline's natural-language form) with
     at least two terms; `AND`, `NOT`, `NEAR`, column filters, nested
     expressions, quoted multi-word phrases, and identifier-required forms are
     never touched;
   - a term is pruned when its NFC-normalized, case- and diacritic-folded text
     is in the instance's high-DF set. A prefix term is pruned only when the
     folded text has at most four characters, so `"de"*`, `"the"*`, and
     `"para"*` can prune while a rare content prefix such as `"contract"*`
     never does;
   - if every term would be pruned, the original expression is kept unchanged.
     Search never silently turns into an empty query.
3. **The high-DF set is corpus-adaptive and per lexical instance.** It is built
   with `fts5vocab(..., 'row')` from the terms whose document frequency is at
   least `ceil(total_passages × df_ratio)`. It is language-agnostic: the same
   rule finds Portuguese function words, English function words, and a legal
   folder's boilerplate.
4. **`df_ratio` defaults to `0.50`; a corpus smaller than 1,000 passages is
   never pruned.** `df_ratio = 1.0` disables pruning. The S4.1 sweep may confirm
   this value or justify a superseding ADR; this ADR records the default the
   code ships.
5. **The cache lives in memory on the store, never on disk.** It holds roughly
   20–100 folded terms per instance (< 10 KB), is refreshed at startup and on
   generation promotion, and again only when an instance's unit count changes
   by at least 20%. Query-only readers cannot create the `temp` virtual table
   `fts5vocab` needs (`PRAGMA query_only=ON` rejects the write), so the writer
   connection refreshes the set and publishes an immutable snapshot. A search
   performs zero extra SQL to decide what to prune.
6. **NFC at the store and OCR boundaries.** `files.title` is stored in NFC
   while `files.path` keeps the exact OS bytes (so `open_file` still works);
   filename query terms are NFC-normalized; the custom BM25 `terms` and
   `term_frequency` normalize and fold both sides identically; and OCR passage
   text is NFC before it is committed. This is a normalization guarantee, not a
   second analyzer: no token is added, removed, or folded differently than
   FTS5 `unicode61 remove_diacritics 2` already does.
7. **Light plural/inflection handling is not implemented here.** Portuguese
   morphology (`contrato`/`contratos`, `rescindir`/`rescisão`) remains a future,
   benchmark-gated candidate under ADR-0030's no-index-stemming rule; it needs
   its own hybrid bake-off before it can change any default.

## Consequences

- A natural-language `OR` query no longer scans the full posting lists of
  function words at query time. The index, its build key, and the generation
  recipe are unchanged, so rollback is a code revert or `df_ratio = 1.0`.
- Exact phrases, strict Boolean expressions, identifier queries, and
  all-high-DF queries behave byte-for-byte as before.
- A query whose only informative term is absent from the corpus but whose
  function words are high-DF returns the same empty set as before (the
  all-high-DF fallback keeps the original expression).
- The pruning set is approximate between refreshes: a term that stops being
  high-DF after a small corpus change can remain in the cached set until the
  20% refresh. The cache only ever removes near-zero-information terms, and
  S4.1 measures the quality delta.
- Query-only readers stay read-only; no reader ever writes a temp schema.
- `unicode-normalization` (MIT OR Apache-2.0, ADR-0022) becomes a direct
  dependency of `seeky-store` and `seeky-engine`; it is pure Rust, has no
  `unsafe`, and adds no inference engine or content path.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Index-time stopword list in FTS5 | Breaks exact phrase search (ADR-0055), fails on cross-language collisions (`no`, `do`, `as`, `os`), needs a schema rebuild, and saves negligible disk |
| Hardcoded static `pt`/`en` stopword list at query time | Fails on other languages (P5) and on corpus-specific boilerplate; corpus-adaptive document frequency handles every language and domain |
| `SELECT COUNT(*) ... MATCH` per term at query time | Scans the full postings list of every stopword on every query, making `S1` slower instead of faster |
| Create a `temp` `fts5vocab` table on the reader | `query_only=ON` rejects the temp write; keeping readers strictly read-only is worth the writer-side refresh |
| Light stemming or plural expansion now | Index-side stemming regressed `-3.1` nDCG@10 in ADR-0030; query-side morphology needs its own benchmark-gated decision |
| Normalize `files.path` to NFC | `open_file` must use the exact OS bytes; normalizing the display title is the reversible boundary |

## Evidence

- Baseline field profile: 6,490 files / 190,771 passages, instant-stage p95
  above the `S1 ≤ 30 ms` budget, with high-DF function words dominating the
  FTS5 postings walk.
- Unit, property, integration, and microbenchmark evidence is recorded in the
  plan `2026-12-05-lexical-query-pruning-and-nfc` and its S4.1 report at
  `docs/benchmarks/results/2026-12-05-lexical-query-pruning/report.md`.
- The S4.1 sweep on `sdc-s` dev (322 queries × 10 repetitions) measured the
  shipped `0.50`: p50 **15.473 → 13.969 ms (−9.7 %)** with non-overlapping
  95 % CIs, p95 **22.759 → 22.658 ms** (flat, inside `S1`), and paired
  nDCG@10 **−0.035 points** with a 95 % CI of `[−0.104, 0.000]` (not
  significant). `0.30` cost −0.108 points and was rejected; `0.70` kept
  quality but did not move latency. The 190k synthetic microbenchmark measured
  a 91.9× reduction in the multi-term postings walk. `sdc-smoke` top-10 was
  identical at `0.50`.
- On the materialized multilingual corpora, `0.50` is **exactly equal to off**
  on every reported metric: `mldr-pt` dev (200 queries, 6,569 Portuguese
  documents, **213,655 chunks**) nDCG@10 **0.663705**, Recall@100 **0.950000**,
  MRR@10 **0.583964**; `beir-scifact` dev (809 queries, 5,183 English
  documents) nDCG@10 **0.570087**, Recall@100 **0.766687**, MRR@10
  **0.540676**. `0.30` moved `mldr-pt` nDCG@10 by −0.250 points and
  `beir-scifact` by −0.086 points, both inside their paired CIs, and was
  rejected. The semantic/model-dependent hybrid `Q1`/`Q2` arm remains queued
  for a T1 host with model assets.
