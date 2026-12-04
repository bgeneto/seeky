# Archive

Superseded documents, kept for history. They are **not** build contracts; the
current sources of truth are listed in [`../README.md`](../README.md).

| Document | Why archived | Replaced by |
|---|---|---|
| [`seeky-scope-pt-br.md`](seeky-scope-pt-br.md) | Original Portuguese scope brief; partly superseded (NPU deferral, GPU-class embedders, llama.cpp, optional CLI) | [`../product/vision.md`](../product/vision.md) |
| [`minimal-rag-app-blueprint-python.md`](minimal-rag-app-blueprint-python.md) | Early blueprint on a retired Python stack | [`../architecture/`](../architecture/README.md) |
| [`minimal-rag-implementation-plan-python.md`](minimal-rag-implementation-plan-python.md) | Early phase plan for the retired prototype path | [`plans/seeky-implementation-plan.md`](plans/seeky-implementation-plan.md) |
| [`architecture-decisions-python-first.md`](architecture-decisions-python-first.md) | Python-first ADRs | [`../adr/`](../adr/README.md) |
| [`answer-generation-python.md`](answer-generation-python.md) | Answer-generation layer — permanently out of scope | [ADR-0021](../adr/0021-no-generative-models-in-product.md) |
| [`minimal-schema-python-era.sql`](minimal-schema-python-era.sql) | Research schema for the retired minimal app | Storage spec (SPEC-0006) and `seeky-store` migrations |
| [`plans/seeky-implementation-plan.md`](plans/seeky-implementation-plan.md) | The phased work-package plan (phases 0–10, WP-x.y); closed 2026-12-04, open work packages closed as Done or Dropped | Plans in [`../plans/`](../plans/README.md) ([ADR-0059](../adr/0059-plan-driven-change-process.md)) |
| [`plans/agent-briefs.md`](plans/agent-briefs.md) | Worker briefs and orchestrator prompts for the work-package waves | Plan folders in [`../plans/`](../plans/README.md) |
| [`plans/repo-audit-2026-12-01.md`](plans/repo-audit-2026-12-01.md) | Repository audit that drove the last work-package next actions | Plans in [`../plans/`](../plans/README.md) |
| [`plans/performance-optimization-plan.md`](plans/performance-optimization-plan.md) | Performance workstreams PERF-1–PERF-8, delivered | Plans in [`../plans/`](../plans/README.md) |
| [`plans/decision-log.md`](plans/decision-log.md) | Global agent decision log D-0001–D-0220 (ADR-0029) | Each plan's Decisions section ([ADR-0059](../adr/0059-plan-driven-change-process.md)) |
| [`changelog/2026-12-04-changelog.md`](changelog/2026-12-04-changelog.md) | Every change from 0.1.0 to 2026-12-04 (incl. releases 0.6.0 and 0.6.1); grew to ~33k tokens | [`../../CHANGELOG.md`](../../CHANGELOG.md) with a size rule |

Earlier versions of the product decisions, scope summary, ADR list, and v1.1
plan were consolidated into the current documents; their text remains in git
history.
