# ADR-0118 — Two options that gain nothing leave the search

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-26
- **Amends / Supersedes:** ends the diversity part of [ADR-0013](0013-hierarchical-multilingual-retrieval.md) and of
  [ADR-0051](0051-progressive-ranking-default.md) (both have it off already)
- **Related:** SPEC-0010-R32, R35, R36, R38, R39, R51 to R54, SPEC-0002-R30; [ADR-0110](0110-one-relevance-score.md);
  [ADR-0105](0105-a-measurement-names-what-it-measured-and-expires.md) (a measurement expires)

## Context

The search has mechanisms that were measured before 2026-12-25, on sets of documents only, with an order that no longer
exists. ADR-0105 says that such a measurement expires. Three of them were measured again on `sdc-desk-v1` (`dev`, 988
questions), where documents, code, data files, pictures, copies, and scans live together. The control is the order of
Wave 6. nDCG@10 and recall@100 × 100, difference with its 95 % interval:

| Mechanism | Default | nDCG@10 | The right file first | Recall@100 |
|---|---|---|---|---|
| Diversity (MMR, λ 0.8, floor 0.25) switched on | off | -0.0 [-0.2, +0.1] | +0.0 | **-3.3 [-4.3, -2.3]** |
| Meaning of passages up to 16 words × 0.8 | off | +0.0 [-0.0, +0.0] | +0.0 | +0.0 |
| The factor for repeated text switched off | on (× 0.5) | +0.0 [+0.0, +0.0] | +0.0 | +0.0 |

The short passages change nothing on `sdc-v1`, `sdc-v2`, and `sdc-v3` either.

- **Diversity** was made for a list with many files that say the same. Copies are now one result (ADR-0106), and equal passages take one
  place (ADR-0112). What is left for it to do is to take right files out of the list.
- **The length correction** also has a defect (finding C65): with it, a search in which one passage has a negative cosine fails. Such passages are
  ordinary. So nobody could have used it.
- About 1,000 lines and as many lines of tests keep both alive, and each change of the order has to carry them.

## Decision

1. **MMR leaves the code and the settings of the ranking**: `diversity.enabled`, `lambda`, `min_rel_ratio`, and
   `fallback_similarity`. The limit of passages of one document (R53, `diversity.passages_per_document`) leaves with it: it
   stood inside MMR, so with the default settings it never ran, and a result shows one passage of its document. So the
   section `diversity` and the stage `Diversify` are gone.
2. **The length correction leaves too**: `length.dense_min_tokens`, `length.buckets`, the correction of the reranker by
   length, and the report by length group, which nothing outside the crate reads. The stage
   `Length` goes too. `length.bm25_k1` and `length.bm25_b` stay.
3. **The factor for repeated text stays as it is.** It is a tie, and a tie keeps what exists (plan, Wave 8).
4. `RankingConfig` has fewer fields, so its version becomes 5. The order of the results does not change, and the golden files prove it.

## Consequences

- No search changes. No stored file changes. No setting of the application changes: none of these keys was ever in it.
- The telemetry and the events of a search have two stages less (SPEC-0002 v0.28). In the application both were always reported as
  switched off.
- A file of settings for `seeky-bench` that names an ended key is refused. The files of the repository lose the keys, or go
  when they exist only for one of these mechanisms.
- Reports from before stay as they are; the program of their commit makes them again.

## Alternatives considered

| Alternative | Why not |
|---|---|
| Keep both, switched off | Code that no measurement supports and that each change has to carry; one of the two fails on ordinary data |
| Repair the length correction and keep it | The candidate without the defect was measured, and it changes nothing |
| Tune λ and the floor of MMR | The loss of recall comes from what MMR is for; the first place does not move at all |
| Switch the factor for repeated text off too | Nothing is gained, and it protects from text that is in every file, which these sets have little of |

## Evidence / Revert

Records `s85-*` in the private repository `seeky-bench-data`; the report of Wave 8 has the table. Revert: revert the commit of step S8.5. Nothing
stored depends on it.
