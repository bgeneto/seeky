# ADR-0117 — The upgrade to schema 16 waits for the page check, as the one to 15 does

- **Status:** Accepted (delegated: a separate reviewer, llm:claude-opus-5-6, 2026-12-26, ADR-0029)
- **Date:** 2026-12-26
- **Related:** extends [ADR-0097](0097-status-is-read-not-computed.md) decision 6 and
  [ADR-0096](0096-background-store-verification.md) decision 3; SPEC-0006-R61, R63, R80; plan
  `2026-12-26-changed-scans`

## Context

After an unclean stop, the window opens before the pages of the database are checked (ADR-0096). A
store that needs an upgrade is checked first, because an upgrade never runs on unchecked pages. Only
the step from 14 to 15 may wait for the check in the background (ADR-0097), so that the first
start after an update stays fast. Schema 16 adds two columns that say from which version of a file a
recognized page was read. Without a new decision, the first start after this update would wait for
the whole check again.

## Decision

1. The step to 16 follows the same rule as the step to 15, for a store of version 14 or 15. After a
   clean stop the open runs it. After an unclean stop the writer runs it when the page check has
   passed, before the lanes start. When it fails, for example because the disk is full, the store
   stays open at its version, and the step is tried again.
2. Until the store has version 16, no OCR work runs. Search and all other indexing do not need the
   two columns, and an OCR job that waits does not hold up the others.
3. The rule stands that an upgrade never runs on unchecked pages.

## Consequences

- A store below 14 is checked and upgraded before the open returns, as before.
- A later step that only adds empty columns or tables can follow the same path; it needs an ADR of
  its own.
