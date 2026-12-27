# Search within its limits on an index of millions of passages

- **Status:** draft
- **Owner:** unassigned
- **Approved:**
- **Updated:** 2026-12-27
- **Branch:** plan/2026-12-27-very-large-indexes
- **Records:** none yet. An approximate search would supersede a part of ADR-0067; a cut in the full text would amend SPEC-0006

## Current state

- **Next:** S1.1, after the maintainer or a reviewer approves the plan.
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-store`
- **Notes for the next agent:** the synthetic index needs about 13 GB of disk. Ask before building it, and delete it at the end.

## Context and goal

Wave 6 of [2026-12-25-search-ranking](../2026-12-25-search-ranking/plan.md) timed the reads of one search on a synthetic index of
4,588,446 passages ([report](../../benchmarks/results/2026-12-26-search-wave-6/report.md)). The limit of S2 is 120 ms (p95) for the whole stage.

| Read | Median | p95 |
|---|---:|---:|
| Search by meaning, all vectors | 173 ms | 175 ms |
| Full text, four words of the content | 133 ms | 280 ms |
| Full text, four words of any kind | 128 ms | 803 ms |
| Counts of the candidates | 46 ms | 52 ms |

The copy of a real index with 617,589 passages stays within the limit (p95 98 ms), but its slowest searches take 0.4 s, nearly all of it in the full
text, for a code with a number.

**The goal:** on an index of 4.6 million passages the hybrid stage takes at most 120 ms (p95), and what a search finds stays the same within Q2 and Q3.

## Scope and non-scope

- In scope: the search by meaning, the full text, and the counts of the candidates; the time and the memory to build and to change them.
- Not in scope: the order of the results, the embedding model, the interference while indexing (S5).

## Approach and rejected alternatives

Measure first, then choose. For the vectors there are three ways, from the least to the most change:

1. **Fewer vectors.** Data files no longer have vectors (ADR-0116). On the copy of the real index that takes away about half of them. How many a real
   index of millions of passages would lose is not known.
2. **A first scan with one bit per dimension, then the exact scores of the best.** It still reads every passage, so it needs no graph, and a
   change of a file stays as cheap as today.
3. **An approximate index (IVF or a graph).** The fastest one to ask, but filters, deletions, and memory cost more.

For the full text: find out which of the reads costs the time (the rows of common words, or the evidence for each word), then limit that one.

Rejected: a lower limit of passages for everyone. It would hide files.

## Waves

### Wave 1 — Know where the time goes

- [ ] S1.1 Take the times of the full text apart: rows of each word, evidence for each word, order. The same for the slowest code searches of a
  real-sized index
- [ ] S1.2 Build a large index with real passages, from the public test files, because random words have no meaning to search for and cannot show
  what an approximate search loses
- [ ] S1.3 Compare ways 2 and 3 with the full scan: time, recall@100 against the full scan, memory, time to change one file. Write the
  ADR for the one that wins, or refuse both with the numbers

**Acceptance:** a report with the three tables, and an Accepted ADR.
**Tests:** benchmark only.

### Wave 2 — Build it

- [ ] S2.1 The vectors, behind the trait of `seeky-core`; a small index keeps the full scan
- [ ] S2.2 The full text
- [ ] S2.3 The report: S1 to S5, R1 to R3, Q2 and Q3

**Acceptance:** the goal above; no loss on an index of today's size.
**Tests:** `an_approximate_search_finds_what_the_full_scan_finds`, `a_deleted_file_leaves_the_approximate_index`,
`a_filter_reads_only_allowed_passages`, and an upgrade test when a format changes.

## Affected files and modules

`crates/seeky-store` (vectors, full text), `crates/seeky-core` (traits), `docs/specs/SPEC-0006-storage-index-backends-and-generations.md`. A new format
of the vector file would be a persisted format (AGENTS.md §4.2).

## Risks and rollback

- An approximate search can miss a file that is there. The full scan stays in the code, and a small index uses it.
- A new library needs a license check (ADR-0022) before any other work on it.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Is an index of this size worth the work now? | Now; when somebody has one | When somebody has one: the largest known real index is 7 times smaller and within the limit | Wave 2 |

## Decisions

## Log

- 2026-12-27 — llm:claude-opus-5-6 — plan written, from the measurements of S6.10 of 2026-12-25-search-ranking.
