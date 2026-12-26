# Draft: hosted models may read public text with an open license, for evaluation data (amends 0026 and 0028)

- **Status:** Proposed. Only the maintainer can accept it, since it loosens a limit (D5, D16). It gets its number, and its
  place in [`docs/adr/`](../../adr/README.md), when it is accepted. Until then the old limit holds.
- **Date:** 2026-12-26
- **Related:** [ADR-0021](../../adr/0021-no-generative-models-in-product.md),
  [ADR-0022](../../adr/0022-permissive-license-gate.md),
  [ADR-0026](../../adr/0026-model-verified-evaluation-judgments.md),
  [ADR-0028](../../adr/0028-hosted-drafting-for-synthetic-corpora.md),
  [ADR-0105](../../adr/0105-a-measurement-names-what-it-measured-and-expires.md),
  [SPEC-0004](../../specs/SPEC-0004-sdc-corpus-and-judgments.md) R20 to R22, R24, R29

## Context

`sdc-desk` looks like a real desk, so it needs text that people wrote. About 2,000 of its 6,000 files are articles of the
Portuguese and the English Wikipedia (CC BY-SA 4.0) and source code of this repository (MIT). Every question about them, and
every file that a search finds for them, needs a reviewer.

ADR-0026 (decision 5) and ADR-0028 (decision 4) let a hosted model read synthetic text only. They give the reason: the
text is public already, and no data of a user is in it. That is as true for these files. No model that is at hand is known to
run on a machine of the maintainer (D16), so today nobody but a person can check them.

## Decision

1. A hosted model may also read text for which all of this is true:
   - its authors published it for everyone;
   - its authors allow every use and passing it on: public domain, CC0, CC BY, CC BY-SA, or a permissive license of code. The
     license of the authors counts, not that of a copy (SPEC-0004 §4.2);
   - a committed source manifest of this project pins it by a hash.
2. For such text a hosted model may draft, verify, and grade as ADR-0026 and ADR-0028 allow for synthetic text, with the same
   records: who drafted, who reviewed, which prompt.
3. Never: a file of a person; a copy of a person's index, its searches, or its lists; a dataset for research, for academic or
   non-commercial use, or with unknown terms; any text that no manifest pins.
4. The tools go on refusing by default. The gate reads the class of each source from its manifest, and sends a file
   only when the class is synthetic or the one of point 1.

## Consequences

- `sdc-desk-v1` can be checked by the models that checked the earlier sets, and its pools can be graded.
- The provider sees public articles and public code, and that this project tests with them. It sees nothing of a user.
- SPEC-0004 R21, §5.5, §5.6, and §6.3 get the new limit, and `pool-drafter` reads it from the manifests in place of the
  option `--all-sources`.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| The local model server of the maintainer | It is off and has a key of its own. It would keep the limit as it is; it is the choice when this draft is refused |
| Count the server behind the proxy as a local one | It answers from a public address, so its name proves nothing. Only the maintainer can know better |
| Synthetic text only | The set would say nothing about long articles and real code, which are most of the text of a desk |
