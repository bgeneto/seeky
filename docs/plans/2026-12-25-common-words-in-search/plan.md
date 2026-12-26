# Common words leave the full-text query

- **Status:** done
- **Owner:** llm:claude-opus-5-6
- **Approved:** maintainer (bgeneto) via session directive, 2026-12-25
- **Updated:** 2026-12-25
- **Branch:** plan/2026-12-25-common-words-in-search
- **Records:** [ADR-0104](../../adr/0104-function-words-leave-the-full-text-query.md) (amends ADR-0070 decisions 2-5),
  SPEC-0010-R63, SPEC-0006-R44

## Current state

- **Next:** nothing. The change lands with its pull request.
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-store high_df`
- **Notes for the next agent:** measure on a copy of an index, never on the user's own
  data folder. `seeky-bench` reads `SEEKY_HIGH_DF_RATIO=1.0` as "no rewrite at all".

## Context and goal

On a real index with 562,361 passages (Portuguese, English, and source code), a search
takes 0.4 to 1.4 s. The stages were timed with the engine on a copy of that index, CPU
queries:

| Query | Total | Dense scan (542,664 vectors) | Full text |
|---|---:|---:|---:|
| two content words, English | 57 ms, then 370 ms of reranking | 30 ms | 10 ms |
| three words, one of them `do` | 363 ms | 28 ms | 317 ms |
| seven words, three of them `da`, `do`, `de` | 1,010 ms | 31 ms | 960 ms |
| question of fourteen words, Portuguese | 1,381 ms | 55 ms | 1,282 ms |

The vector scan is not the problem; an approximate vector index (ANN) would save less
than 30 ms. The full-text query is. Each word becomes a prefix term, and FTS5 reads the
entries of every word that starts with it:

- **The rule that drops common words never fires.** ADR-0070 drops a word that is in at
  least 50 % of the passages. In an index with two languages no word is: `de` is in 26 %,
  `the` in 27 %, `in` in 30 %. The set of that index is empty.
- **The rule looks at the word, but the cost is of the prefix.** `"de"*` reads 1.43
  entries per passage, `"in"*` 1.81. A short fragment that is no word costs the same:
  `"con"*` takes 284 ms, `"con"` 4 ms. Live search sends such fragments while the user types.

The slow full-text stage also uses the 500 ms that the reranker needs, so exactly the long
queries, which gain most from it, are not reranked.

**Done when** a natural-language query of the size above spends at most 60 ms in the
full-text stage on that index, and retrieval quality in Portuguese and English is not worse
outside the confidence interval.

## Scope and non-scope

- In scope: the full-text query in `seeky-store`; the set of common words; the order in
  which that query reads `passages`.
- Not in scope: the index (it keeps every word, so quoted phrases and Boolean searches work
  as before); the file-name search; the words that a snippet highlights; ANN; the query of
  one single short word, which stays as it is.

## Approach and rejected alternatives

Three changes, all at query time (ADR-0104):

1. **A list of Portuguese and English function words** (articles, prepositions and their
   contractions, pronouns, conjunctions, auxiliary verbs). A listed word leaves the query
   when it is in at least 10 % of the passages of this index, and is searched as a whole word
   from 1 % on. A rare one costs nothing and may be a real word there, so it stays (D1).
2. **A fragment of two or three Latin letters that very many words start with** is searched
   as a whole word, not as a prefix (the limits are in ADR-0104, decision 3).
3. **The passages table is read for the best rows only.** Today it is read for each match,
   before the sort.

The set is computed where ADR-0070 computes it: on the writer connection, after the engine
opens, from the vocabulary of the index, and is stored in `store_meta`. A search runs no
additional SQL.

| Alternative | Why not |
|---|---|
| ANN for the vectors | Saves less than 30 ms of 1,000; approximate results; slower indexing (ADR-0034, ADR-0067) |
| Lower the 50 % limit only | `de`, `the`, and content words of one domain have the same frequency; 30 % already cost quality in the ADR-0070 sweep |
| The list only, always | Drops a word that is rare and meaningful in a one-language index (`dos` in English) |
| Remove the words from the index | Breaks quoted phrases (ADR-0055) and needs a rebuild |
| A FTS5 prefix index (`prefix='2 3'`) | Rebuild, larger file; the occurrences are still read and scored |
| Another engine with block-max WAND | ADR-0030 chose FTS5; a second index on disk to skip words that carry no information |

## Waves

### Wave 1 — The rewrite

- [x] S1.1 This plan and ADR-0104
- [x] S1.2 The word list, the set (`high_df_v2`), and the rewrite of the query, with SPEC-0010 v0.10
  (R63) and SPEC-0006 v0.26 (R44)
- [x] S1.3 The passages table is read for the best rows only
- [x] S1.4 The findings of the independent review and of the first quality run (D1, D2)

**Acceptance:** the common words are not in the expression that FTS5 gets; quoted phrases,
Boolean searches, and identifiers are byte-identical; a query never becomes empty.
**Tests:** `function_word_list_is_sorted_folded_and_unique`,
`function_words_common_in_the_corpus_leave_the_query`,
`a_function_word_that_is_rare_in_the_corpus_stays`,
`a_short_word_common_by_itself_stays_a_prefix`,
`a_short_fragment_with_a_wide_prefix_becomes_a_whole_word`,
`a_query_of_common_words_only_keeps_every_word`, the property test for phrases, Boolean
queries, and identifiers, `an_old_memo_is_replaced`,
`best_rows_first_returns_the_same_hits_as_the_join`.

### Wave 2 — Evidence

- [x] S2.1 Quality and latency report on `sdc-s`, `mldr-pt`, `beir-scifact` (dev splits)
- [x] S2.2 The timing of the table above, again, on the copy of the real index

**Acceptance:** the "Done when" above.

## Affected files and modules

`crates/seeky-store` (`function_words.rs`, `high_df.rs`, `bm25.rs`, `db.rs`, `index.rs`,
tests), the documents in Records, `CHANGELOG.md`, `docs/benchmarks/results/`.

Public contracts: one derived row of `store_meta` changes its key and shape
(`high_df_v1:<id>` to `high_df_v2:<id>`). An existing database computes the new row in the
background after its first start and deletes the old one; until then it searches as today. An
older version ignores the new row and computes its own. No schema change.

## Risks and rollback

- A listed word that is a real word in a query (`dos`, `it`) leaves the full-text query. The
  index folds case, so it could not tell them apart before either; the dense search and
  quotes still can. Short words that are also common names or acronyms (`sao`, `eu`, `us`,
  `tem`, `sem`) are not in the list; rule 2 makes the wide ones cheap.
- A short complete word can lose its other forms (`pro`, `int`) when very many other words
  start with it. The dense search still covers them.
- Rollback: revert the code. The index is unchanged.

## Open questions

None.

## Decisions

### D3 — The quality was measured on the wrong pipeline (2026-12-25)

- By: llm:claude-opus-5-6
- Problem: the first report ran a configuration without a `ranking` section, and
  `seeky-bench eval` then uses the frozen v1 pipeline. The numbers in D1 are of that pipeline.
- Options: keep the numbers with a note; measure again on the pipeline that the app runs
- Chosen: measured again. 10 % is a tie in the five sets (−0.04 to +0.54 nDCG@10 points,
  worst category −1.0). 1 % is a tie overall too, but conceptual queries in `sdc-v2` (15) lose
  3.3, so D1 stays. The report keeps the first tables with their right name. The trap in the
  evaluator itself is work for the search-ranking plan.
- Revert: none, documents only

### D1 — From which frequency does a function word leave the query? (2026-12-25)

- By: llm:claude-opus-5-6
- Options: 1 % (as first approved); 5 % or 10 %, with the rarer ones as whole words
- Chosen: 10 %, because 1 % fails gate Q2 in the full pipeline on the default judgment set
  (`sdc-v1`: conceptual -4.4, Portuguese -1.8) and 10 % passes it. 5 % is a tie with 10 %; the
  one that removes less was taken. The words that the maintainer named are all above 10 %.
- Revert: the constant `FUNCTION_WORD_DROP_RATIO` and a new memo key

### D2 — Findings of the independent review (2026-12-25)

- By: llm:claude-opus-5-6
- Chosen: `sao`, `eu`, `num`, `alias`, `except`, and `mine` left the list, because folded they
  are names, acronyms, or content words; a last fragment stays a prefix; rule 2 only covers
  Latin letters and words that are not common themselves.
- Revert: the commit

## Log

- 2026-12-25 — llm:claude-opus-5-6 — plan and ADR written; S1.1 done; next S1.2.
- 2026-12-25 — llm:claude-opus-5-6 — S1.2 done; next S1.3.
- 2026-12-25 — llm:claude-opus-5-6 — S1.3 done; next S2.1.
- 2026-12-25 — llm:claude-opus-5-6 — S1.4 done: 10 % limit after the first run missed gate Q2, review findings fixed; next S2.1.
- 2026-12-25 — llm:claude-opus-5-6 — S2.1 and S2.2 done:
  [report](../../benchmarks/results/2026-12-25-common-words-in-search/report.md). Full text at
  most 56 ms on the real index (before: 1,337); full pipeline -0.11 to +0.28 nDCG@10 points,
  gate Q2 passes on the default judgment set. Workspace: 2,845 tests passed. Plan done.
- 2026-12-25 — llm:claude-opus-5-6 — evidence corrected (D3): the quality tables now come from
  the pipeline that the app runs, and the report has a before and after on the copy of the real
  index. No code changed.
