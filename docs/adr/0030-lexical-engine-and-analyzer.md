# ADR-0030 — Lexical engine and analyzer default

- **Status:** Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)
- **Date:** 2026-11-29
- **Relates to:** ADR-0020 (pluggable index backends), ADR-0018 (lexical-first
  availability), ADR-0022 (license gate)
- **Evidence:** [WP-2.7 Stage A report](../benchmarks/results/2026-11-29-lexical-bakeoff/report.md)

## Context

[ADR-0020](0020-pluggable-index-backends.md) leaves the lexical engine to a
bake-off: SQLite FTS5 is the as-built baseline behind the SPEC-0006
`LexicalIndex` trait, Tantivy is the challenger, and the analyzer
configuration (diacritics, stemming, stopwords, trigram) is part of the
component's build key, not a query flag.

WP-2.7 built the challengers behind the trait and behind an off-by-default
Cargo feature, and screened eight candidates on the only committed fixed `dev`
set (`sdc-smoke`, 180 documents, 2,172 passages, 40 `default`-configuration
queries: 25 en, 15 pt, 5 cross-lingual), scoring TREC runs with
`seeky-bench`/`seeky-eval` only. Stage B on T1 and Stage C on `test` have not
run: no T1 host was available, so every latency and throughput figure is
provisional and no requirement is Verified. Every quality figure here is a
point estimate at n = 40 with no confidence interval and no paired test, so
none of the differences below is a significance claim.

## Decision

1. **The default lexical backend stays SQLite FTS5 with `unicode61
   remove_diacritics 2`.** No challenger demonstrates a quality gain on the
   fixed dev set, and none is cheaper to build or serve:
   - `unicode61 remove_diacritics 0`: the identical top-10 order on all 40
     queries, so folding costs nothing where quality is measured.
   - `porter` (English stemming): −3.1 nDCG@10; it cannot fold diacritics in
     SQLite 3.54.1, and FTS5 has no Portuguese stemmer and no stopword filter.
   - `trigram`: −0.3 nDCG@10 (inside noise), +0.9 MRR@10, but a 3.5× larger
     index, 2.2× the p95, a query-translation shim, and no match for terms
     under three characters.
   - Tantivy 0.27 with per-language pipelines: −6.8 to −9.2 nDCG@10 at the
     deployed 100-passage candidate depth. Re-run at 400 passages, the
     `tantivy-plain` variant (ASCII folding, no stemming, no stopwords) covers
     more relevant documents per query (3.075 vs 2.875), so at equal *document*
     depth the deficit is a candidate-depth effect in `seeky-search`, not an
     engine verdict.
2. **Tantivy remains an eligible challenger, not the default.** Its code stays
   behind the off-by-default `lexical-challenger` feature and is not registered
   in `IndexBackends`, so no default path can select it.
3. **A later ADR may adopt Tantivy only with** (a) document-level candidate
   depth or per-document collapse during retrieval, (b) per-language analyzer
   routing for a mixed pt/en corpus, (c) the external-component obligations of
   SPEC-0006 §4.1/§4.5 and R19 (generation marker, `GENERATION.json`
   checksums, rebuild on corruption, disk accounting) plus the idempotent
   outbox replay of R17, and (d) Stage B on T1 plus a paired significance test.
4. **The FTS5 trigram variant stays available as a component** for
   `code_enabled` search, where substring and identifier matching is the point;
   it is not the default and has not been screened on that configuration.

The status-quo default is the reversible choice required by ADR-0029: nothing
switches, and the measured challengers are one feature flag away.

## Consequences

- No change to the shipped lexical behavior, the goldens, or the
  whole-second filename ordering. The store keeps its FTS5 table, build key,
  and generation recipe byte-for-byte.
- The analyzer is now data, not code: `{"tokenizer": ...}` in the component
  config selects the FTS5 tokenizer, a different config is a different
  component with its own table, and an unreadable config is a typed
  `Corrupt` instead of a silent fallback.
- The Tantivy dependency (MIT, with `frostem` BSD-3-Clause for the stemmers) is
  compiled only with `lexical-challenger`; the default build and installer are
  unchanged.
- WP-2.7 stays **In progress** until this ADR is accepted and a winner is the
  default; if the reviewer keeps FTS5, the closing record is an accepted
  status here plus the `Done` plan row, not a code change.
- Known gaps to close before any adoption, with their owners (plan
  [§15.3](../archive/plans/seeky-implementation-plan.md#153-work-packages) rows):
  Stage B on T1, the paired test path in the bake-off harness, and the
  document-level candidate-depth experiment stay with **WP-2.7**; per-language
  analyzer routing for a mixed pt/en corpus is **WP-3.9** (language ID and
  per-language analyzer wiring, SPEC-0008); external-component wiring belongs
  to the work package that adopts Tantivy.
