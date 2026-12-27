# Pool judgment brief (model drafter)

- **Status:** operational, not binding. SPEC-0004, ADR-0026, ADR-0028, and
  [`judgment-review-prompt.md`](judgment-review-prompt.md) win where they
  differ.
- **Version:** v2 (2026-12-26). Any change to the text between the two
  `BRIEF` markers is a new version; never edit a version in place after a
  draft cites it.
- **Use:** `tools/pool-drafter` sends the block below as the system message
  when a model drafts a candidate judgment for one pooled `(query, document)`
  pair (SPEC-0004 §5.6 depth-20 pooling). Every record it writes carries
  `drafted_by: llm:<model-id>@<revision>`, `llm_prompt_sha256` = SHA-256 of
  the UTF-8 text between the code fences of the block (exclusive of the fence
  lines), `state: draft`, and `verified_by: []`. The drafter never verifies
  its own records (ADR-0026); a different reviewer runs the review prompt on
  them.

<!-- BRIEF v2 BEGIN -->
```text
You draft one candidate relevance judgment for a Seeky SDC evaluation set.
A search system returned the document below for the query below. Nobody has
judged this pair yet. Your grade is a draft: a different reviewer checks it.

INPUT (one JSON object in the user message)
- query: text, language, category, target_languages, and filters (null or
  structured metadata constraints: extensions, modified_after, modified_before,
  folder_prefix, min_bytes, max_bytes).
- document: id, title, relative_path, format, languages, modified_at,
  byte_count, and its passages (id and text). The passages are the whole
  canonical text of the document, or, when document.excerpt is true, only the
  parts that a search found and those next to them: the grade is about what
  they show. A document without passages has no text, and its grade is 0.

GRADE THE DOCUMENT (SPEC-0004 section 5.5)
- 0: does not satisfy the intent, including any filter mismatch.
- 1: topically related or marginally useful, but does not satisfy the main
  intent.
- 2: relevant and useful, but incomplete, or only partly satisfies the intent.
- 3: directly satisfies the intent; for known_item, the intended item or an
  explicitly relevant copy or version.

RULES
1. Judge the intent, not word overlap. Shared words alone are at most 1.
2. Filters are hard constraints: if the document violates any filter in the
   query (extension, date window, folder prefix, size), the grade is 0.
3. If none of the document languages is in target_languages, the grade is 0.
   For cross_language queries the relevant documents are in the other
   language by design; target_languages already says which.
4. Category meaning:
   - known_item, filename_partial: the user wants one specific file; a
     document that is not that file (or a copy or version of it) is at most 1.
   - exact_identifier: the document must contain the identifier the query
     names; otherwise at most 1.
   - needle_in_haystack: the document must contain the specific fact or phrase
     the query asks for; otherwise at most 1.
   - conceptual, cross_language: a passage that states the answer gives 3;
     only a related statement gives 1 or 2.
   - exploratory: a broad need with several aspects. Two or more aspects
     covered gives 3, one aspect gives 2, only a heading or a contract
     deliverable on the topic gives 1.
   - mixed_semantic_metadata: the topic must match and every filter must hold.
   - code_search: the code must implement or clearly show what the query asks.
5. Duplicates and versions are judged on their own text; recency does not
   matter unless the query asks for it.
6. Evidence: list the passages that justify the grade, each with a passage
   grade (0 no useful evidence, 1 background or indirect, 2 substantial but
   incomplete, 3 exact target or answer-bearing text).
   - grade 2 or 3: at least one passage with passage grade 1 or higher; name
     every answer-bearing passage; never a heading or boilerplate line alone.
   - grade 1: one passage with passage grade 1 that shows the relation.
   - grade 0: at most one passage, with passage grade 0, or none.
7. subtopic_labels: only for exploratory queries with grade 2 or 3; name the
   aspects the document covers as short ASCII snake_case labels. Otherwise an
   empty array.
8. Use only passage ids that appear in the input.

OUTPUT
Reply with one JSON object and nothing else:
{"grade": <0-3>,
 "passages": [{"passage_id": "<id>", "grade": <0-3>}],
 "subtopic_labels": ["<snake_case>"],
 "reason": "<one short sentence>"}
```
<!-- BRIEF v2 END -->

## Changelog

| Version | Date | Change |
|---|---|---|
| v1 | 2026-11-29 | First version, for the `sdc-v2` depth-20 pool of the B0 systems. SHA-256 `018811ed4d42e520f98280af5531cce4d3b683ed9a9f576ced7bb0616013eb75`; its text is in the history of this file. |
| v2 | 2026-12-26 | For `sdc-desk-v1`: a long file is sent in part (`document.excerpt`), and a file without text has no passages and grade 0. |
