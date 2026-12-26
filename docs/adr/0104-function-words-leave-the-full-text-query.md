# ADR-0104 — Function words leave the full-text query

- **Status:** Accepted (maintainer directive, 2026-12-25; plan `2026-12-25-common-words-in-search`)
- **Date:** 2026-12-25
- **Related:** [ADR-0070](0070-query-time-high-df-lexical-pruning.md) (decisions 2 to 5 amended here),
  [ADR-0030](0030-lexical-engine-and-analyzer.md), [ADR-0055](0055-strict-boolean-and-phrase-search.md),
  [ADR-0095](0095-startup-critical-path.md), SPEC-0010-R63, SPEC-0006-R44

## Context

ADR-0070 drops a word from a plain query when it is in at least 50 % of the passages. It
rejected a list of stop words because a list knows some languages only and not the corpus.

A real index of 562,361 passages in Portuguese, English, and source code shows the limit of
a rule by frequency alone. No word reaches 50 %, so nothing is dropped: `de` is in 26 % of
the passages, `the` in 27 %, `in` in 30 %. A plain query spends 0.3 to 1.3 s in the
full-text stage, and the vector search 30 ms. The cost comes from the prefix form:
`"de"*` reads 1.43 entries per passage, and `"con"*` takes 284 ms while `"con"` takes 4.

A lower limit does not solve it. The more languages an index has, the less frequent each
function word is, until it is as frequent as a content word of one domain.

## Decision

1. **A curated list of function words in Portuguese and English** ships in `seeky-store`:
   articles, prepositions and their contractions, pronouns, conjunctions, common adverbs, and
   the forms of the auxiliary verbs, folded like the index. It is not used for indexing.
   Words that are also common names, acronyms, or content words once case and accents are
   folded (`sao` as in São Carlos, `eu`, `us`, `tem`, `sem`, `may`, `who`, `num`, `alias`,
   `contra`, `segundo`) are left out on purpose.
2. **A listed word leaves a plain query when it is in at least 10 % of the passages** of the
   index, at any length. From 1 % to 10 % it stays as a whole word, not as a prefix. Below
   1 % nothing changes: it is cheap, and it may be a real word there.
3. **A short, wide prefix is searched as a whole word.** That is a prefix term of two or
   three Latin letters for which the passages of each word that starts with it, added up,
   are at least 30 % of the passages of the index: FTS5 reads that many entries. A short word
   that has more than half of that sum itself (`lei` in legal text) stays a prefix, and so
   does a word of another script. When only such fragments remain, the last one stays a
   prefix, because a fragment may be no word at all.
4. The 50 % rule of ADR-0070 stays for every other word, and so do its limits: only a flat
   `OR` list with at least two terms, and the optional group of a scored identifier query; no
   phrase, Boolean, or required identifier form is touched; nothing below 1,000 passages.
5. **A query never loses all its words.** When every term is common, none is dropped; rule 3
   still applies.
6. The set is computed on the writer after the engine opens and kept in `store_meta` as
   `high_df_v2:<instance>`. It replaces `high_df_v1`, which is deleted.

## Consequences

- The search time hardly depends on how many small words the user types. The time saved
  goes to the reranker, which long queries used to skip.
- A passage that shares only function words with the query is no longer a full-text hit.
- Other languages keep the behavior of ADR-0070 plus rule 3. A list for one more language is
  a change of one table and a measurement.
- Until the set exists (the first seconds after the first start with this version), a query
  is as slow as before.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| A lower limit without a list | 30 % cost quality in the ADR-0070 sweep, and `de` has 26 % |
| Drop every listed word from 1 % on | On the pipeline that the app runs, a category of 15 conceptual queries loses 3.3 nDCG@10 points, above the 2.0 of gate Q2; on the frozen pipeline 37 conceptual queries lose 4.4. A word such as `sobre` or `como` can still help the ranking, and as a whole word it is cheap |
| A list without a gate by the corpus | `dos` or `as` is a real word in an index without Portuguese |
| Stop words removed from the index | Breaks quoted phrases (ADR-0055) and needs a rebuild |
| ANN for the vectors | The vector scan is 30 ms of 1,000 (ADR-0067) |
| Block-max WAND in another engine | FTS5 does not have it; a second index (ADR-0030) to skip words without information |

## Evidence

[Report](../benchmarks/results/2026-12-25-common-words-in-search/report.md).
