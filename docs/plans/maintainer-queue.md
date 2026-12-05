# Maintainer queue

Only the hard stops of [`AGENTS.md`](../../AGENTS.md) §4.5 wait here:
licenses, the vision and ADR-0029, money, accounts and keys, releases,
secrets, and anything that needs a person or a physical device. Agents add an
item, do not act on it, and keep working on everything else. The maintainer
removes an item when it is resolved, noting the outcome in the plan it
blocks (or in the commit, when no plan exists).

Seeded on 2026-12-04 from the archived work-package plan's §16
([`../archive/plans/seeky-implementation-plan.md`](../archive/plans/seeky-implementation-plan.md)),
keeping only items that are still real
([ADR-0059](../adr/0059-plan-driven-change-process.md), plan
[`2026-12-04-plan-driven-process`](2026-12-04-plan-driven-process/plan.md) D4).

| Item | Options | Recommendation | Unlocks / blocks |
|---|---|---|---|
| **Legacy `golden_hybrid_cpu` fixture** (SPEC-0002 R3, R15) | provide an ADR-0022-compliant fixture that reproduces the existing golden; approve a replacement baseline built on a redistributable model | approve a reproducible replacement if no compliant matching fixture exists | full local `hw-tests` verification |
| **Repository settings**: make `Smoke gate` a required check; automatically delete merged head branches; apply the `smoke-rebaseline` label to PRs that carry an ADR-authorized config-hash change | change the settings; leave them | do all three | the smoke gate protects `main`; no stale branches pile up |
| **Agent permissions**: let the orchestrator run `gh pr merge` without a prompt (Claude Code permission settings) | allow the rule; keep prompting | allow | unattended merges of reviewed, green plan PRs |
| **Manual desktop checks — remainder** on `tauri dev`: the theme × locale matrix (both themes × en/pt over Folders, Settings and diagnostics, filters, preview with the reranked reorder, history disclosure, onboarding) was **confirmed by the maintainer on 2026-12-04** ([record](../validation/2026-12-04-theme-locale-manual-check.md)). Still open for the 1.0 candidate: full speed on AC loss on a battery laptop with a live backlog (SPEC-0007-R5); first paint and Settings responsiveness while toggling reranking, OCR, and code indexing; and F5 (preview locator labels) and F8 (native query suggestion) from the [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md) | run the remainder per release candidate | run once on the 1.0 release candidate | release confidence in the UI; nothing else waits on it |
| **Visual retrieval pack** (the former Phase 10, closed as Dropped): write a plan for it, and when | plan it for 1.1; drop it | plan it for 1.1; ADR-0023 keeps the contracts in place. It needs human-produced visual judgments | a truthful scope statement for 1.0 and 1.1 |
| **OCR/provider plan hardware checks**: a live two-root restart with a text and OCR backlog on the field database (SPEC-0007-R46); five back-to-back speed tests on the RTX 3090 (same verdict per component 5/5, medians within ±10%, SPEC-0012-R57-R59); the S4.5 pass-budget benchmark on the field image-only PDF set; the `hw-tests` `ocr_probe_page_triggers_both_detector_and_recognizer` run; an end-to-end OCR reload after a provider-policy or background-GPU change with an installed pack (SPEC-0012-R55); the status bar and lane activity on `tauri dev` in both themes and en/pt (SPEC-0014-R101-R102) | run on the RTX 3090 workstation and the 1.0 release candidate | run once before the 1.0 release candidate | the field fixes and the measured provider verdicts are confirmed on real hardware |
| **Provider routing & GPU diagnostics manual check** (`2026-12-05-provider-routing-and-gpu-diagnostics`): click **Test speed (CPU vs GPU)** and open **Settings > Advanced diagnostics** on `tauri dev` in both themes and en/pt (including on a multi-GPU machine) to verify model IDs, disabled/not-installed roles, and detected GPU names (SPEC-0014-R103-R104) | run on `tauri dev` | run once before merging or releasing | confirms real DXGI/DRM GPU names and layout in both themes and locales |
| **Settings disclosures manual check**: open **Settings**, expand **Third-party notices**, and open **Advanced diagnostics** on `tauri dev` in both themes and en/pt; confirm the notices document opens and closes from its disclosure, and the index-health reason rows line up with the tables above and below (SPEC-0014-R36, R45) | run on `tauri dev` | run once before the next release | confirms the collapsed notices and the health rows in both themes and locales |
| **Search hint and tour tip manual check** (direct change): on `tauri dev`, confirm the rotating search hint and its caret in both themes and en/pt, that it hides on the first keystroke and returns when the draft is cleared, that reduced motion shows a complete example without typing, and that the combined tour example fits its code column | run on `tauri dev` | run once before the next release candidate | confirms the WebView2 typewriter and layout; no code work waits on it |
