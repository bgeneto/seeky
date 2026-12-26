# ADR-0115 — A word that no file has is a word that is missing

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029;
  same-model-family limitation; plan `2026-12-25-search-ranking`, step S4.8)
- **Date:** 2026-12-26
- **Amends / Supersedes:** changes [ADR-0110](0110-one-relevance-score.md): the row "no file has it" of the table of
  weights (decision 2) and `cover` (decision 5); writes down the values that its step S4.8 chose
- **Related:** SPEC-0010-R86 and §5.9; [ADR-0105](0105-one-relevance-pipeline.md) (the guards of a new order)

## Context

ADR-0110 gives each search a share `a` for meaning: small when some candidate has all words of the query, larger the more
of the words are missing. A word that no file has took no part, neither in the text nor in this share. So the query
`ratear gastos conforme ganho`, in an index without the word `ratear`, counted as one whose words were **all** found, and
meaning got the smallest share. The file that is right was the first by meaning and came 47th. The rarer the words that a
person uses, the more this happens: it is the search that meaning is for.

The fit of step S4.8 showed it. Its grid was written down before it ran, on the 988 `dev` questions of `sdc-desk-v1`.
None of the 27,648 settings kept every guard of ADR-0110 decision 13: the best one lost 2.8 points on *conceptual*
questions (allowed: 2.0), while the mean of all kinds rose from 65.7 to more than 86 points of nDCG@10.

## Decision

1. **In `cover`, a word that no file has counts as a word that is missing.** With `m` words like this, and `N` the
   largest `N` of the other concepts of the query (also of one that a limit left out):

   ```text
   missing = m · ln(1 + (N + 0.5) / 0.5)          the weight of a word with n = 0
   cover   = largest Σ w · has / (Σ w + missing) among the candidates of this list
   ```

2. In `text` such a word still takes no part: it cannot tell one file from another, and a typing error must not make
   every result look weak.
3. **The grid, the guards, and the rule for the choice stay those of ADR-0110.** Nothing was added to the grid after its
   first result. The first run found no setting, and ADR-0110 decision 13 says that then the default does not change before
   Wave 9. This record changes a rule instead and runs the same fit again; that sentence applies to the second run.
4. **The values that the fit chose** are the defaults from step S4.11 on:

   | Value | Before the fit | Chosen |
   |---|---|---|
   | `document_weight` | 0.1 | 0.05 |
   | `meaning_height` | 0.5 | 0.7 |
   | `share_min` | 0.1 | 0.2 |
   | `share_max` | 0.8 | 0.6 |
   | `saturation`, `name_weight`, `folder_weight`, `share_slope`, `text_power` | 0.3, 40, 3, 3, 2 | the same |
   | The limits of ADR-0070 and ADR-0104 in the full text | on | on |
   | `rerank.weight` | - | 0.35 |

   The usual difference `u` of the text model is 0.1357 (95 % interval 0.1314 to 0.1415; 946 questions with a full
   list). It enters the manifest of the model when the maintainer publishes that asset.

   Of the 27,648 settings 13,824 do not keep "one more word beats repetition", 10,736 fail a guard, 3,088 pass, and 2,291
   of these lie within 1 point of the best one. The chosen one is the middle of these. The weight of the reranker is that
   with the highest mean on the 932 questions that it read; 0.2, 0.35, and 0.5 give 88.1 points, and no reranker 87.6.

## Consequences

- A query with a word that is nowhere, also one with a typing error, gives meaning more weight. Without a list by meaning
  nothing changes.
- One such word usually gives meaning the largest share, also when a file has every other word. That is what a word that
  some file has, and none of the candidates, already did. Files without a vector keep `score = text`, so they stand higher
  than before relative to the others. No kind of question of the fit has typing errors, or names and codes that no file
  has: the blind pairs of step S4.12 are the first look at them.
- No setting, no format, and nothing in the index changes. `cover` in the diagnostics can be lower than before.
- *Conceptual* questions still lose a little against the order of today (54.1 to 52.9 points on `dev`). The set has 52 of them, so a
  difference of this size is inside the noise; the report of step S4.12 reads the other half once.

## Alternatives considered

| Alternative | Why not |
|---|---|
| Raise the limit of the guard, or drop it | The limit was written down before the fit. A limit that moves after the result is none |
| Widen the grid until something passes | It does: with other ranges, among them a larger smallest share, 1,095 of 18,432 settings pass (run before the change of the rule). But it treats the symptom, and the settings that pass lie at the edge of the grid |
| A fixed share for meaning, without `cover` | Simpler, and the mean is a tie (88.3 against 87.7 points). But only 80 settings lie within 1 point of its best one (here 2,291), questions in two languages are up to 5 points lower, and in the lab of ADR-0110 a fixed share lost 12 points on them |
| Count the word as missing in `text` too | The same factor for every candidate: it changes no order of the text, and it changes the balance a second time |

## Evidence / Revert

- Evidence: the fit on `dev` with an index of the program of Wave 5: the mean of the kinds goes from 65.7 to 87.4 points of
  nDCG@10. Two languages 52.3 to 72.1, typed filters 69.5 to 88.1. Many of these questions were made from the documents by
  rules, and the pool of judged files was drawn before this order existed, so the numbers of the fit are not a proof. The
  proof is the report of step S4.12.
- Revert: the row and `cover` of ADR-0110, and the fit again.
