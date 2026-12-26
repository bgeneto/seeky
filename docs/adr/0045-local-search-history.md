# ADR-0045 — Local search history is a required UI feature

- **Status:** Accepted (maintainer decision, 2026-11-30; decision 4 superseded by [ADR-0080](0080-search-history-deduplication.md)); decision 3 changed by [ADR-0111](0111-the-screen-says-what-happened.md): no record after a time on the screen
- **Date:** 2026-11-30
- **Related:** [vision](../product/vision.md) §4, §5.2, §5.3;
  [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) §2.1;
  [SPEC-0002](../specs/SPEC-0002-engine-api.md) §10;
  [ADR-0010](0010-no-account-no-license-key.md),
  [ADR-0012](0012-two-themes-minimal-ui-en-pt.md),
  [ADR-0015](0015-engine-first-architecture.md),
  [ADR-0021](0021-no-generative-models-in-product.md)

## Context

Users search the same material repeatedly. They need to find a query they ran
before, see when they ran it, and run it again without retyping it and
rebuilding its filters. Before this decision the product had no such feature:

- the vision listed "search history beyond a small local recent-queries list"
  as **Deferred** (post-1.0);
- SPEC-0014 v2 §2.1 listed "query or result persistence, search history" as
  **forbidden** for WP-7.3–WP-7.9.

The maintainer decided that search history is a mandatory part of the Search
surface. This ADR sets the rule, its retention, its privacy limits, and its
ownership, so the specs and the plan can implement it.

Search history is compatible with the principles. It stays on the device
(P3), it records only what the user typed (no generated content, P6), and it
is not conversational history: it is a list of the user's own past queries.

## Decision

1. **History is required.** The Search surface shall give the user access to
   their previous searches. Each entry shows the query text and the **date and
   time** the search was performed, formatted in the UI locale and the user's
   time zone. Selecting an entry restores its query text and filters and runs
   the search again.

2. **What an entry stores.** The query text exactly as submitted, the active
   metadata filters, and the timestamp (stored in UTC; displayed in local
   time). Nothing else: no result list, no document identifiers, no snippets,
   no paths, no scores.

3. **What counts as a performed search.** A search is recorded when the user
   commits it: by pressing Enter, by opening or revealing a result, or when the
   query stays unchanged while its final emission is displayed for a dwell
   time the spec fixes (default 2 s). Intermediate queries typed and superseded
   keystroke by keystroke are never recorded. Empty or whitespace-only queries
   are never recorded.

4. **Repeated searches keep every timestamp.** Running the same query again
   adds a new entry; the history is a dated log of searches, not a set of
   unique queries. The UI may group repeated queries, but each date and time
   stays visible.

5. **Retention: 180 days and 1,000 entries, whichever is reached first.**
   Entries older than 180 days are deleted; when there are more than 1,000
   entries, the oldest are deleted first. The engine enforces both limits on
   every write and at startup. Changing either limit needs a new ADR.

6. **User control.** History is **on by default**. Settings offers a switch
   to turn it off. The user can always delete a single entry and clear the
   whole history. Turning history off stops recording immediately and, after
   a confirmation that says so, deletes the existing entries. Deletion is real:
   deleted entries must not be recoverable from the store file (for example
   SQLite `secure_delete`; the spec chooses the mechanism).

7. **Ownership follows ADR-0015.** The engine owns the history: storage in
   `seeky-store` (a table in the metadata database, independent of index
   generations, so a rebuild or reindex does not erase it), the retention rule,
   and an `Engine` API to record, list, delete, and clear entries. The shell
   exposes it through narrow Tauri commands; the UI renders it. The shell never
   reads or writes the database directly.

8. **Privacy limits (P3).** History never leaves the machine: it is never sent
   over the network and never written to logs, crash reports, telemetry, or
   benchmark outputs. It is not used to personalize or re-rank results; any
   such use needs its own ADR. It is not shared across user accounts of the
   operating system: it lives in the per-user application data directory.

9. **UI rules (ADR-0012).** The history is reachable from the Search surface
   with the keyboard alone, follows the two themes and the accessibility
   baseline, and has every string in the English and Portuguese catalogs. It
   is a plain list: no charts, counts, or dashboards. Query suggestions or
   autocompletion drawn from history are not part of this decision.

## Consequences

- Positive: users can find, date, and repeat earlier searches; the feature is
  fully local and bounded in size.
- Negative: the product now persists user-typed text. That text can be
  sensitive, which is why entries are minimal, bounded, deletable, never logged,
  and can be turned off.
- [`vision.md`](../product/vision.md) moves search history from Deferred to In
  scope (§4) and records it in §5.2 and §5.3 (maintainer change).
- SPEC-0014 v2 keeps search history out of WP-7.3–WP-7.9 and points to this
  ADR. A new spec version (SPEC-0014 addendum for the UI, SPEC-0002 addendum
  for the engine API and store) must define the requirements and tests before
  any code is written; the plan tracks the work as WP-7.10.
- Forbidden: recording keystroke-level intermediate queries; storing results,
  paths, or document content in history; logging or transmitting history;
  using history for ranking without a new ADR; retention beyond the limits of
  decision 5.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep history deferred (status quo) | The maintainer requires it for the product |
| Count only (last 50 searches) | A short burst of searches erases last week's history, which defeats the dates |
| Time only (last 6 months) | Unbounded entry count for heavy users; storage and list size grow without limit |
| Unique queries with only the latest timestamp | Loses the date and time of earlier searches, which the requirement asks for |
| Always on, no off switch | Weaker privacy for a feature that stores user-typed text (P3) |
| Store history in the webview (`localStorage`) | Breaks ADR-0015 ownership; cannot enforce retention or secure deletion in the engine |

## Evidence

Product decision by the maintainer; no benchmark applies. History does not
change retrieval quality or the search latency budgets; the record call must
stay off the search critical path, which the spec verifies.
