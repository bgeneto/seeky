# ADR-0055 — Strict Boolean and exact-phrase search

- **Status:** Accepted (maintainer decision, 2026-12-01)
- **Date:** 2026-12-01
- **Amends:** [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) R14 (tightens
  quoted phrases from non-dropping protection to strict inclusion) and adds
  Boolean query analysis and candidate gating (R59–R62).
- **Related:** [ADR-0003](0003-hybrid-retrieval-rrf.md),
  [ADR-0018](0018-lexical-first-availability.md),
  [ADR-0030](0030-lexical-engine-and-analyzer.md),
  [ADR-0054](0054-query-class-weighted-fusion-default.md),
  [retrieval-engine.md](../architecture/retrieval-engine.md) §3, §10.

## Context

Seeky's default search is hybrid: lexical BM25, filename/path, and dense
semantic vectors are fused via RRF. That design maximizes recall for natural,
conceptual, and cross-lingual queries (`physics relativity`).

However, **semantic similarity must complement lexical search, not compromise
its determinism when the user explicitly requests strict matching.** Today:

- `AND` and `OR` are tokenized as ordinary words and joined with `OR`.
- `+term` and `-term` have their leading sign stripped by `lexical_keys()`.
- Quoted phrases (`"general relativity"`) are protected from being dropped
  (`SPEC-0010-R14`), but non-matching documents are not excluded.
- Because dense and filename retrievers run independently and fuse into RRF, a
  high semantic similarity score can surface documents that lack mandatory
  terms or contain excluded terms.

Users expect strict Boolean and exact-phrase queries to have **zero tolerance**
for missing mandatory terms or present excluded terms, regardless of semantic
similarity scores, while still benefiting from hybrid ranking among the
documents that satisfy the Boolean predicate.

## Decision

1. **Deterministic syntax triggers strict mode; plain queries are unchanged.**
   Plain queries without explicit Boolean operators or quoted phrases
   (`physics relativity`) continue to run the existing hybrid pipeline
   unchanged, preserving all existing benchmarks and golden tests.

2. **Supported strict syntax and semantics:**

   | Syntax | Expected behavior |
   |---|---|
   | `physics relativity` | Hybrid search (unchanged default) |
   | `physics AND relativity` | Both words mandatory (document-level) |
   | `physics OR relativity` | At least one word mandatory (document-level) |
   | `+physics +relativity` | Both words mandatory (document-level) |
   | `"general relativity"` | Exact contiguous phrase mandatory (passage-level) |
   | `physics -quantum` | `physics` searched/matched; documents containing `quantum` excluded |
   | `ext:pdf +einstein +gravity` | PDFs containing both `einstein` and `gravity` |

3. **Exact scoping and parsing rules:**
   - **Document-level Boolean scope, passage-level phrase scope:** `AND`, `OR`,
     `+term`, and `-term` are evaluated at the **document** level (e.g.
     `+einstein +gravity` matches a PDF with `einstein` on page 1 and `gravity`
     on page 5; `-quantum` excludes a document if `quantum` appears anywhere in
     it). Quoted phrases (`"general relativity"`, `-"general relativity"`) match
     a contiguous folded token sequence within a passage.
   - **Uppercase-only `AND` / `OR`:** Only uppercase `AND` and `OR` act as
     Boolean infix operators. Lowercase `and` / `or` remain normal query terms
     so natural-language queries (`cats and dogs`, `rent or buy`) stay in
     hybrid mode.
   - **Whole folded-token matching for strict terms:** Strict terms in `AND`,
     `OR`, `+term`, `-term`, and `"phrase"` match whole case- and
     diacritic-folded tokens (no implicit `*` prefix), so `-car` does not
     exclude `carbon`. Plain unprefixed terms keep their existing prefix
     matching when ranking.
   - **Precedence and grouping:** Parentheses `(...)`, quoted phrases, and
     unary `+`/`-` bind tightest, followed by `AND`, followed by `OR`.
   - **Total parsing (SPEC-0010-R21):** Malformed syntax (dangling `AND`/`OR`,
     unbalanced quotes or parentheses, bare `+` or `-`) never panics or fails a
     search; unrecognized fragments degrade safely to literal text.
   - **Negation-only queries (`-quantum`):** When a query contains only
     exclusions and no positive terms (and optionally metadata filters), the
     exclusion still applies (or returns empty if no positive retrieval term
     exists to rank against, unless metadata-only filtering is active).

4. **Strict candidate gating across all retrievers (zero tolerance):**
   - When a query carries any strict Boolean or exact-phrase constraint, the
     lexical backend resolves the exact `FileSet` of documents satisfying the
     Boolean predicate (intersected with any metadata filter `FileSet`, e.g.
     `ext:pdf`).
   - That intersected `FileSet` is pushed down as `UnitFilter::Files` to
     **every** retriever (lexical, dense, filename) and enforced as a hard
     post-filter invariant before fusion and document aggregation.
   - If the strict `FileSet` is empty, the search returns zero hits
     immediately — **no dense or filename hit can ever bypass a strict
     constraint.**
   - Within the strictly matching `FileSet`, dense similarity, BM25, filename,
     and reranking continue to rank the surviving documents.

5. **Clean semantic query text:**
   - The text sent to the dense embedder and cross-encoder strips Boolean
     operator keywords (`AND`, `OR`), unary `+`, and **removes all `-excluded`
     terms and phrases**, so semantic retrieval never embeds negated concepts.

6. **Tightening of `SPEC-0010-R14`:**
   - Quoted phrases are now strict mandatory constraints (and `-"phrase"` is a
     strict exclusion), rather than merely non-dropping boosts.

## Consequences

- **Zero tolerance guaranteed:** No document missing a mandatory term/phrase or
  containing an excluded term/phrase can appear in Instant, Hybrid, Refined, or
  Reranked emissions.
- **No schema or index rebuild required:** Document-level Boolean resolution
  uses the existing SQLite FTS5 index (`chunks_fts` joined to `file_id`) and
  reuses the existing `UnitFilter::Files(&FileSet)` pushdown (`SPEC-0006-R22`).
- **P4 (performance):** Plain queries incur only an O(tokens) parser scan
  (well under the 1 ms p95 budget of `SPEC-0010-R21`). Strict queries push down
  a smaller `FileSet`, reducing dense scan work.
- **No new dependency, model, or license impact.**

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Passage-only `AND` inside a single FTS5 `MATCH` | Fails when mandatory terms appear on different pages/chunks of the same document (common in PDFs and long reports). |
| Post-filtering RRF top-K after dense retrieval | Violates recall when dense top-200 does not overlap with the strict lexical matches; push-down `UnitFilter::Files` keeps full recall inside the strict set. |
| Disabling dense retrieval completely in strict mode | Loses semantic ranking among strictly matching documents (violates "semantic similarity should complement lexical search"). |
| Case-insensitive `and`/`or` operators | Breaks natural-language queries in English (`cats and dogs`, `true or false`) by unexpectedly switching them out of hybrid mode. |

## Revert

Supersede this ADR and disable Boolean/phrase strict-mode parsing in
`seeky-search::query`; no stored state or index format changes are involved.
