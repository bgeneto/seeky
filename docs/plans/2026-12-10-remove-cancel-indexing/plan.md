# Remove the Cancel indexing button

- **Status:** done
- **Owner:** unassigned
- **Approved:** llm:gpt-6.2-sol@revision-unavailable, 2026-12-10 (ADR-0029)
- **Updated:** 2026-12-10
- **Branch:** main
- **Records:** SPEC-0014-R35 amendment

## Current state

- **Next:** None. The native theme and locale check is in the maintainer queue.
- **Work in progress:** none.
- **Verify before continuing:** Run `npm run test:unit` from `apps/desktop`.
- **Notes for the next agent:** The removal preserves the v1 engine and IPC contracts.

## Context and goal

The maintainer asked to remove the Cancel indexing button permanently and keep
the working Pause and Resume controls. The button is gated by a legacy
indexing flag, while the desktop indexes ordinary folder changes separately
through the scheduler.

## Scope and non-scope

- Remove the button, its Folders screen/controller wiring, and button-specific
  copy from the desktop in both locales.
- Keep the engine scheduler, v1 IPC commands and API wrapper signatures,
  persisted pause preference, Full speed toggle, and other Cancel actions.

## Approach and rejected alternatives

Amend SPEC-0014-R35 and the workflow in §5.9 to describe the existing governor
actions with no one-shot cancellation control. Replace the superseded
placement test with a regression rendering an active indexing status and
checking that Pause and Resume remain actionable without an indexing Cancel
button. Renaming Cancel or moving it to another desktop surface would retain
a control the maintainer asked to remove.

## Waves

### Wave 1 — Indexing controls

- [x] S1.1 Remove the desktop Cancel indexing control and its unused UI
  wiring, amend the spec, and verify the governor.

**Acceptance** — The Folders screen has no indexing Cancel action even during
active indexing in English and Portuguese. Pause and Resume still dispatch
their existing requests and display the governor reply. Full speed retains
its behavior and the app's API boundary is compatible.

**Tests** — Write `indexing_controls_offer_pause_and_resume_without_cancel`
first. Run it with `pause_and_resume_call_set_index_mode`,
`mode_control_shows_the_engine_reply`, the Full speed coverage, the desktop
build and checks, and the spec checker. No engine, runtime, throughput, or
quality budget changes. Queue the native theme and locale matrix.

## Affected files and modules

- Desktop Folders screen, controller, App wiring, en/pt catalogs, and affected
  component tests.
- SPEC-0014 and the spec index.
- Unreleased changelog and maintainer queue.

## Risks and rollback

An accidental change to the governor controls would block users from pausing
background work. Keep the existing handlers and assert the remaining controls
in active indexing. Revert the step commit to restore the button and the
previous spec.

## Open questions

None.

## Decisions

### D1 — Retire one desktop action (2026-12-10)

- By: Codex, implementing the maintainer's request.
- Options: Retire the action, relocate it, or extend the engine scheduler.
- Chosen: Retire the action and keep the v1 engine and IPC contracts for
  existing callers under SPEC-0002-R10 and SPEC-0007-R41.
- Revert: Revert S1.1.

## Log

- 2026-12-10 — Codex drafted the plan for the requested removal.
- 2026-12-10 — The separate reviewer accepted the plan and intended R35 amendment under ADR-0029.
- 2026-12-10 — S1.1 removed the desktop action. The regression failed before removal and passed afterward. Desktop build and 611 unit tests passed, and the rendered controls were checked in light English and dark Portuguese.
- 2026-12-10 — The maintainer directed the verified change to main.
