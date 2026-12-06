# 2026-12-06 - code: semantic distillation mini-evaluation

| Field | Value |
|---|---|
| Work package / spec | S4 / ADR-0075, SPEC-0008-R31 |
| Hypothesis | Distilling comments, docstrings, declarations, and the in-document heading path cuts the code vector count and embedding preimage size while FTS5 keeps 100 % of the source; an uncommented file still reaches the semantic lane through the passage-0 fallback. |
| Gate(s) | Q1/Q2 only between `code_enabled` configurations; no locked budget changed, and `index.code_indexing` stays off by default (ADR-0024). |
| Decision | **Adopt the distillation policy already recorded in ADR-0075.** The hardware-free half passes: 48.9 % fewer code vectors, 88.5 % fewer embedding-input characters, complete coverage, and lexical recall unchanged by construction. The hybrid semantic quality arm needs a local model and is queued in [`maintainer-queue.md`](../../plans/maintainer-queue.md); no semantic-quality claim is made here. |
| Commit | Candidate engine `b1293a1` (Wave 3); baseline engine `9cce02f` (Wave 2 + S3.1, no semantic wiring). Measurements ran on `d99b0dc` with the corpus staged in the working tree. |
| Config hash | `0ec591c1f89b38f0ec1afc5f8a56ec0c17bf270b4714cbfa53be3811fd6421a2` (lexical configuration) |
| Hardware tier | T2 workstation, Windows, 20 logical CPUs, CPU-only; the vector A/B uses a deterministic fake embedder (no inference hardware, no model latency claim). |

## 1. Setup

- **Corpus.** `code-semantic-distill` dev: 35 committed files (34 synthetic
  source files across C, C++, Fortran 77/90, PHP, Shell, Python, Rust, and SQL,
  plus one Portuguese/English policy document), 90 engine passages, 28
  `code_search` queries (16 English, 12 Portuguese; 24 natural-language, 4
  exact-identifier), corpus hash
  `ade8fac7c468197709d6906ade2726965f1ef448fe2e4d6e0155419e03e99df8`,
  judgment set `code-semantic-distill-v1` (hash
  `c18046ad84dfab6d8840ddb0a9d9690e8cd2819b5750678eaca605b1fab70fd1`).
  Every company, person, and identifier is fictitious; the sources are
  synthetic and redistributable.
- **Baseline vs candidate.** The baseline is the Wave-2 engine at `9cce02f`
  (structured extraction, all code passages embedded verbatim). The candidate
  is the Wave-3 engine at `b1293a1` (same extraction, semantic lane distils code
  passages and skips pure bodies).
- **Embedder.** `crates/seeky-engine/tests/code_distill_measurement.rs`
  installs a deterministic fake `TextEmbedder`; it records every passage input
  and returns fixed-arity vectors. Both arms index the same copied corpus into
  fresh stores. This measures vector count, preimage size, and pipeline time,
  not model inference time.
- **Quality control.** `seeky-bench` with the committed lexical configuration
  (`semantic: false`) indexes the corpus with `--code-enabled` and evaluates
  the dev split. Lexical retrieval is unaffected by the semantic distiller, so
  the run proves the source remains fully searchable and gives a control for
  the queued hybrid arm.
- **Commands.**

  ```text
  seeky-bench index --corpus code-semantic-distill \
    --config tools/seeky-bench/configs/b0-poc-lexical.json \
    --data-dir <data> --output <out> --code-enabled --fresh
  seeky-bench eval --corpus code-semantic-distill --split dev \
    --config tools/seeky-bench/configs/b0-poc-lexical.json \
    --data-dir <data> --output <eval-out> --code-enabled
  SEEKY_CODE_DISTILL_CORPUS=<repo>/bench/corpora/sdc/code-semantic-distill \
    cargo test -p seeky-engine --test code_distill_measurement \
    -- --ignored --nocapture
  ```

## 2. Results

### Vector and embedding-preimage cost (90 passages, 35 files)

| Arm | Vectors | Embedding-input characters | Index time, median of 3 (ms) |
|---|---:|---:|---:|
| Baseline (`9cce02f`, verbatim) | 90 | 82,461 | 540 |
| Candidate (`b1293a1`, distilled) | 46 | 9,455 | 551 |
| Delta | **-44 (-48.9 %)** | **-73,006 (-88.5 %)** | +11 (+2.0 %) |

Both arms report `files_complete = 35 / 35`. The candidate keeps all 90
passages in FTS5 and embeddings for 46 of them; the remaining 44 are pure-body
passages that intentionally create no vector (ADR-0075 decision 3). The +11 ms
median is within the 3-run spread of both arms (baseline 620/540/532 ms,
candidate 561/538/551 ms) and is the deterministic distillation scan, not
model inference; with a real embedder the 44 skipped passages also remove their
tokenization and forward-pass cost.

### Lexical-only quality control (`code-semantic-distill` dev, 28 queries)

| Slice | Queries | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| All `code_search` | 28 | 0.773720 | 0.774206 | 0.982143 | 0.714286 |
| English | 16 | 0.860242 | 0.906250 | 0.968750 | 0.875000 |
| Portuguese | 12 | 0.658358 | 0.598148 | 1.000000 | 0.500000 |

The lexical arm is identical before and after distillation by design: the
extractor preserves 100 % of the source text and every passage enters FTS5.
The Portuguese slice is weaker because this control is exact-term BM25 over
bilingual comments, not the multilingual semantic model; it is not a quality
claim for the hybrid stack.

### Hybrid semantic quality (not run)

The checkout has no local embedding model or ONNX Runtime artifact
(`SEEKY_MODEL_DIR`/`SEEKY_ORT_LIB` are unset and no model is installed), so the
verbatim-vs-distilled hybrid nDCG@10 / MRR@10 comparison cannot be measured on
this host. It is queued in
[`docs/plans/maintainer-queue.md`](../../plans/maintainer-queue.md) with the
exact corpus, both engine revisions, and the required configuration. No
quality regression is claimed or hidden; the policy stays opt-in and no default
changes until that run is reported.

## 3. Analysis

- The saving comes from long pure-body regions: the synthetic files carry
  bilingual header comments and declarations followed by body regions that
  span one to several character-window chunks of loop/statement bodies. A real
  source tree with longer uncommented bodies should save at least as much; a
  comment-dense tree will save less.
- The passage-0 fallback did not fire on this corpus because every file has at
  least one comment/declaration passage. The fallback is covered by
  `uncommented_short_code_file_falls_back_to_first_passage_embedding` on a
  dedicated script fixture.
- The candidate's coverage stays complete (`35/35`) and the semantic backfill
  does not re-enqueue the skipped bodies
  (`code_semantic_backfill_marks_file_complete_when_body_passages_are_skipped`).
- **Threats to validity.** The corpus is small and synthetic, the quality arm
  is lexical-only, and the vector A/B uses a fake embedder. The hybrid semantic
  result on this corpus and on a real multilingual code folder remains the
  deciding evidence for the semantic-quality half of Q1/Q2.

## 4. Decision and follow-ups

ADR-0075 remains the accepted policy: code bodies stay in FTS5, pure-body
passages create no vector, and uncommented files fall back to passage 0. The
hardware-free cost evidence supports the decision; the queued hybrid run closes
the semantic-quality half. No budget or default changed.

## 5. Reproduction

The corpus and judgment set are committed under
`bench/corpora/sdc/code-semantic-distill/` and
`bench/qrels/sdc/code-semantic-distill-v1/`. `python -m sdc_generator verify`
passes on the committed tree. The measurement harness is
`crates/seeky-engine/tests/code_distill_measurement.rs`; run it with
`--ignored --nocapture` and `SEEKY_CODE_DISTILL_CORPUS` pointing at the corpus.
The baseline arm is the same harness copied into a detached worktree at
`9cce02f` with a separate `CARGO_TARGET_DIR`. Raw run folders are local scratch,
not committed.
