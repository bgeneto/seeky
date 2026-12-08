# sdc-xlang-dev-v1

Dev-only cross-language judgment set over `sdc-s`: 156 queries, 78 pt-BR → en-US and 78 en-US → pt-BR, every one anchored on a city found only in the target language (plan `2026-12-08-sdc-xlang-dev-set`, D3). `test_exposure: not-applicable`: there is no test split, so the set never gates a release on its own.

- **Queries and the first judgments:** drafted by `llm:claude-opus-5-5@claude-opus-5-5` (brief v1, sha256 `b293859e…`).
- **Pooled pairs:** drafted by model A, `llm:qwen4-35b-a3b-ud-iq4_xs@252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c` (pool brief, sha256 `018811ed…`). The pool is the top 20 of a lexical, a dense, and a fused run.
- **Review:** model B, `llm:deepseek-v4.1-flash@2026-12-08`, prompt v1, reasoning off (D8). Model A's records were reviewed again with the D4 rubric note `rubric-d4.txt` (D9).
- **Adjudication** (adjudication-v1, with the D4 note):
  - model A adjudicated the disputes on Claude's records;
  - Claude adjudicated the disputes on model A's records (D10).
  No record is verified or adjudicated by its drafter (ADR-0026).
- **Rubric (D4):** grade 3 means the fact asked for, in the anchor city's document. The fact without the city is 1, and so is the city's document of the same kind without the fact. Documents outside the target language are 0.
- **Halves for select-then-confirm:** half A holds the queries whose `sha256("sdc-xlang-dev-v1-halves-v1:" + query_id)` is even (86 queries); half B the rest (70).
- **Logs:** `bench/qrels/sdc/reviews/sdc-xlang-dev-v1.*`.
