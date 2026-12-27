# ADR-0114 — Hosted models may read the public texts of an evaluation corpus (amends 0026, 0028)

- **Status:** Accepted (the use of the remote endpoint: maintainer, 2026-12-26; the limits:
  delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation)
- **Date:** 2026-12-26
- **Number:** this was ADR-0108 until 2026-12-26. `main` got another ADR-0108 on the same day, so commits before that name this one by its old number.
- **Amends:** decision 5 of [ADR-0026](0026-model-verified-evaluation-judgments.md), and decisions 1 and 4 of
  [ADR-0028](0028-hosted-drafting-for-synthetic-corpora.md)
- **Related:** [ADR-0021](0021-no-generative-models-in-product.md) decision 3,
  [ADR-0022](0022-permissive-license-gate.md),
  [SPEC-0004](../specs/SPEC-0004-sdc-corpus-and-judgments.md) 0.27 (R21, §5.5, §5.6)

## Context

A hosted model reads the text of a corpus only when the text is synthetic (ADR-0026, ADR-0028). All other text had to
stay with a model on the computer.

The corpus `sdc-desk` has three kinds of text: invented files, public datasets, and files of this repository. So a model
of 9 billion parameters on the maintainer's computer had to check the public files. That was wrong in practice:

- It kept the graphics card busy for more than three hours while the maintainer was using the computer, and it had checked
  9,203 of 18,332 pairs.
- It is a weak judge. Of 242 files that satisfy a question, it missed 48.
- The maintainer had not been asked, and wants the remote endpoint to do such work.

The reason for the old rule does not hold for these texts. It protects the documents of a person (P3), and texts whose
terms restrict their use. A public dataset with a free license, or a file of a public repository, tells a hosted model
nothing that is not public.

## Decision

1. **A hosted model may read public texts too.** A text of an evaluation corpus may go to a hosted model when it is
   synthetic, or when it is public and free: its source is pinned in the repository with a license that lets anyone pass
   the text on, or it is a file of this repository.
2. **The files of a person stay on their computer.** This holds as before for documents, for an index of them, and for
   what comes from them, such as names, searches, and histories. It also holds for a dataset with restricted terms.
   A model that reads any of these runs locally.
3. **The tools stay closed by default.** Without `--all-sources` no tool sends a file that is not synthetic to another
   computer: a run that has one stops before its first request, a question that shows one is left out, and `check-others`
   talks only to a server on this computer. The flag is given for a corpus of which decision 1 holds. For `sdc-desk` the
   maintainer allowed it on 2026-12-26.
4. **A model does not work for hours on a computer that a person is using** unless this person was asked.
5. **All else stays:** a reviewer never verifies its own draft, the record names the model and the prompt, and the rubric
   is the same for every reviewer.

## Consequences

- `pool_drafter check-others` takes a hosted model with `--all-sources`. Without the flag it refuses any address that is
  not this computer.
- A set can have checks of two models. Each published record names its own.
- The rule that gives a public file grade 0, checked by a model, stays (SPEC-0004 §5.6): two thirds of its checks exist, and
  judging these files with evidence costs two requests for each pair instead of one.

## Alternatives considered

| Alternative | Why not |
|---|---|
| Finish on the graphics card at night | Hours of full load and energy for a weaker judge |
| Leave the public files out of the pool | The questions of the set would not show what a public file does to the order |
| Allow every corpus | The files of a person must never leave the computer |

## Evidence and revert

- D24, D28, and D29 of the plan have the numbers. To revert, remove the flag from `check-others`; the published records
  keep the name of their checker.
