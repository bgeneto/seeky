# ADR-0031 — Filename/path index default

- **Status:** Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)
- **Date:** 2026-11-29
- **Relates to:** ADR-0020 (pluggable index backends), ADR-0018 (lexical-first
  availability), ADR-0022 (license gate)
- **Evidence:** [WP-2.8 Stage A report](../benchmarks/results/2026-11-29-filename-bakeoff/report.md)

## Context

[ADR-0020](0020-pluggable-index-backends.md) leaves every index backend to a
bake-off behind the SPEC-0006 §4.4 traits. The filename/path channel is the one
component whose as-built implementation is *not* a real index: a SQL
`instr(lower(title), term) OR instr(lower(path), term)` match over the file
table, ordered by the PoC key `modified` whole seconds descending, then title,
then id (SPEC-0006-R23). That order is deliberate and pinned — the WP-1.8 smoke
gate and decision log D-0006 depend on it — but it ranks by recency, not by how
well a file matches.

WP-2.8 built three challengers behind `FilenameIndex` and one Cargo feature and
screened them on the only committed fixed `dev` set (`sdc-smoke`, 180 documents,
40 default-configuration queries plus two five-query category slices), scoring
TREC runs with `seeky-bench`/`seeky-eval` only. Stage B on T1 and Stage C on
`test` have not run: no T1 host was available, so every latency, build, and
memory figure is provisional and no requirement is Verified.

## Decision

1. **The as-built SQL matcher is measured to be the weakest of the four and is
   no longer a quality-justified default.** On the 40-query dev set it scores
   0.0946 nDCG@10 against 0.5596–0.5954 for the challengers, and on the
   `filename_partial` category — a query is a file's own name — nothing relevant
   reaches its top ten (nDCG@10 0.0000) while every challenger answers 5/5 with
   the file at rank 1 or 2. The cause is structural: a boolean OR of
   two-character substrings followed by a recency sort.
2. **The default nevertheless stays `sql-filename` in this ADR.** No challenger
   is selected: none of the three evidence conditions an adoption needs (§3
   a–c) is met, and §3(d) is an adoption step rather than evidence, so ADR-0029
   requires the reversible, conservative choice. The measured situation is
   "the baseline should be replaced", not "this candidate should replace it".
3. **A later ADR may adopt a scored filename index only with all of:**
   - (a) Stage B on T1 (`seeky-bench bakeoff filename --stage deploy`, S1 plus
     RSS and interference) and the same screen at `sdc-s` scale, because the
     in-memory and scan-based challengers were measured at 180 documents only;
   - (b) a paired significance test (a `seeky-eval`-side statistic, or a
     `bakeoff` paired path) showing the winner outside the CI on `dev` and then
     on `test` under a predeclared confirmation — today the three challengers
     are a 3–4 point tie at n = 40;
   - (c) `modified` in `FileChange`, so a writer driven only by the trait can
     keep the PoC whole-second tie-break; the field is absent today and the
     bake-off supplies recency out of band;
   - (d) a deliberate re-baseline of the WP-1.8 smoke gate's filename channel,
     because adoption changes which files are returned, not only their order.
     That re-capture is a maintainer-visible step, never a silent drift.
   An adopted component is an external component and carries the obligations
   of SPEC-0006 §4.1/§4.5 and R19 (generation marker, `GENERATION.json`
   checksums, rebuild on corruption, disk accounting) plus the idempotent
   outbox replay of R17.
4. **When those hold, the leading candidate is `trigram-filename`.**
   It measured best or tied-best on every quality figure (nDCG@10 0.5954, MRR@10
   0.6729, Recall@100 0.8931, Success@1 0.60), it has the lowest query latency
   by a wide margin (p95 0.10 ms against 0.20 for `fts5` and 2.97 for `fst`),
   the tightest distribution (p99 0.11 ms), no query-translation shim, and no
   new dependency: the table is ours. `fts5-filename` is the fallback when
   disk (77 KB against 118 KB) or candidate breadth is the binding constraint:
   `trigram` returns 72 documents per query against 49 for the baseline, which
   feeds more candidates into RRF fusion, while `fts5` returns 39.2 — narrower
   than the baseline — at the price of 10 of 40 dev queries returning nothing.
   `fst` is not preferred: its index is the smallest (38 KB) but its per-query
   Levenshtein and prefix enumeration cost 29× the trigram table's p95 at this
   corpus size, and the fuzzy matching it buys changed nothing on the screen.
5. **All three challengers stay behind the off-by-default
   `filename-challenger` feature and outside `IndexBackends`**, so no default
   path can select one before an accepted ADR names it.

## Consequences

- No change to shipped behavior, the goldens, or the whole-second filename
  ordering. `golden_lexical` and
  `filename_channel_orders_by_whole_seconds_like_the_poc` are unchanged.
- The WP-1.8 smoke gate still passes. With `SEEKY_BENCH_ROOT` pinned to one
  tree so both binaries read the same absolute paths and mtimes, the branch and
  `main` produce byte-identical runs (0 differing lines of 1,715) and `compare`
  reports a drop of 0.000; across two worktrees the measured drop is 0.209
  points, inside the gate's 1.0 ceiling. The residual is the artifact decision
  log D-0006 records — the filename channel matches the absolute path and
  orders by the file's whole-second mtime, and two worktrees differ in both —
  not a ranking change; the two indexes' passages are identical and the file
  rows differ only in `path` and `modified`.
- `fst` 0.4.7 (dual Unlicense/MIT) is an optional dependency compiled only with
  `filename-challenger`; the default build, installer, and dependency graph are
  unchanged. It is used under the **MIT** arm, because Unlicense is not on
  ADR-0022's/`deny.toml`'s allowlist. It pulls one dependency, `utf8-ranges`
  1.0.5 (also dual Unlicense/MIT, deprecated, used under MIT). Both are stable
  rather than maintained — `fst`'s last release was 2021 and `utf8-ranges` is
  deprecated upstream — which is acceptable for an optional challenger and
  would be a review item for a default.
- `nucleo` (MPL-2.0, file-level copyleft, allowed unmodified) was screened as
  the fuzzy-matcher candidate and **not adopted**: the subsequence behavior it
  provides is implemented in-house, so the licensed surface does not grow for a
  component this ADR does not select.
- Every challenger folds case and diacritics, so `relatorio` reaches
  `Relatório` where the as-built matcher does not. That is a behavior change on
  the day a challenger becomes the default, and it is the main user-visible
  gain besides ranking.
- WP-2.8 stays **In progress** until this ADR is accepted and a winner is the
  default. If the reviewer keeps the SQL matcher, the closing record is a
  reasoned rejection here plus the report's decision section — and the 5–6×
  quality gap becomes a known limitation of the product's Instant stage.
- Known gaps and their owners (plan
  [§15.3](../archive/plans/seeky-implementation-plan.md#153-work-packages) rows): Stage
  B on T1, the `sdc-s` scale screen, and the paired test path stay with
  **WP-2.8**; `modified` in `FileChange` needs a SPEC-0006 amendment; the
  smoke-gate re-baseline is a maintainer-visible **WP-1.8** step;
  external-component wiring belongs to the work package that adopts the
  winner.
