# Seeky Desktop Corpus (SDC)

Data layout and regeneration for SPEC-0004. Only `sdc-smoke` and the focused
`code-semantic-distill` set are committed; `sdc-s`, `sdc-m`, and `sdc-desk` are
generated locally and must stay untracked.

```text
bench/corpora/sdc/
  renderers.lock.json     pinned renderer implementation, assets, and scan recipes
  renderers.desk.lock.json  the renderers that only sdc-desk adds
  sources/                pinned source manifests, synthetic templates, notices
  profiles/               sdc-smoke.json, sdc-s.json, sdc-m.json, sdc-desk.json
  sdc-smoke/              committed generated corpus (200 files, < 64 MiB)
  code-semantic-distill/  committed focused code corpus (35 files) for ADR-0075
  logs/                   generation evidence for scale profiles
  sdc-s/                  generated on demand, gitignored
  sdc-m/                  generated on demand, gitignored
  sdc-desk/               generated on demand, gitignored
```

## Regenerating the committed smoke corpus

From the repository root:

```powershell
$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator build `
  --profile bench/corpora/sdc/profiles/sdc-smoke.json `
  --seed sdc-smoke-v1 `
  --sources bench/corpora/sdc/sources `
  --cache <source-cache> `
  --output bench/corpora/sdc/sdc-smoke
python -m sdc_generator verify --output bench/corpora/sdc/sdc-smoke
```

Git does not keep file mtimes, and the engine answers date filters from them.
After a checkout, a copy, or any `touch`, restore each file's declared
`modified_at` before indexing (`seeky-bench index` refuses the tree otherwise,
with `CORPUS_MTIME_MISMATCH`, SPEC-0003-R40):

```powershell
$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/sdc-smoke
```

The same command applies to `code-semantic-distill`, `sdc-context-dev`, and a
generated `sdc-s` or `sdc-m` tree.

The build is byte-identical for the same seed, profile, source cache, and
renderer lock. It needs no network: every source in v1 is a committed synthetic
template. `fetch` exists for future external source sets.

## Scale profiles

```powershell
python -m sdc_generator build `
  --profile bench/corpora/sdc/profiles/sdc-s.json `
  --seed sdc-s-v1 `
  --sources bench/corpora/sdc/sources `
  --cache <source-cache> `
  --output bench/corpora/sdc/sdc-s
python -m sdc_generator verify --output bench/corpora/sdc/sdc-s
```

`sdc-m` extends `sdc-s` with distractors; only its reduced recipe is validated
until the profile is materialized for a benchmark gate.

## The desk corpus

`sdc-desk` has the proportions of a real desk (SPEC-0004-R28): 6,000 files of
documents, source code, data files, and pictures, with exact copies, long files,
and files without text. It is the deciding corpus of the ranking (ADR-0105).
Its sources are public datasets, files of this repository at a pinned commit,
and committed templates. Nothing is downloaded by the build.

Prepare the two datasets once (96 MB and 1.1 GB to download), and keep the pinned
commit in the clone:

```powershell
$env:PYTHONPATH = "tools/dataset-fetch"
foreach ($id in "mldr-pt", "mldr-en") {
  python -m dataset_fetch prepare --dataset $id
}
```

Then build and verify it:

```powershell
$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator build `
  --profile bench/corpora/sdc/profiles/sdc-desk.json `
  --sources bench/corpora/sdc/sources `
  --cache <source-cache> `
  --output bench/corpora/sdc/sdc-desk
python -m sdc_generator verify --output bench/corpora/sdc/sdc-desk
```

Then index it. The configuration has `semantic` true, and the run names its
models (`SEEKY_MODEL_DIR`, `SEEKY_OCR_DIR`):

```powershell
cargo run -p seeky-bench --release -- index --corpus sdc-desk `
  --config <config.json> --data-dir <dir> --output <dir> --with-images
```

`--with-images` is there because a real desk with this setting on has its
pictures in the index; without it they are left out.

`--datasets <dir>` names another folder of prepared datasets (default:
`bench/datasets`). The counts of the corpus are the `desk` part of its profile.
The build stops when a proportion is more than 2 points away from the profile.

The public texts are articles of the Portuguese and the English Wikipedia,
CC BY-SA 4.0 (`sources/notices/desk-public-v1.txt`). A copy
of the corpus that leaves the machine must keep that notice and its terms.

## Sources and licensing

`redistribution_class = permissive-core` requires public domain, CC0, CC-BY-4.0,
or an ADR-0022-compatible permissive license, a complete pin, and a notice.
Ineligible sources (sharealike, non-commercial, no-derivatives, research-only)
are rejected. The committed v1 corpus uses only the MIT-licensed synthetic
templates listed in `sources/synthetic-office-v1.json`; every company, person
role, identifier, and address is fictitious, and e-mails use reserved example
domains. See `sources/notices/` for attribution and `renderers.lock.json` for
the renderer/font asset licenses.

## Focused code-distillation corpus

`code-semantic-distill/` is a 35-file, dev-only synthetic set for the ADR-0075
mini-evaluation: 34 source files across C, C++, Fortran 77/90, PHP, Shell,
Python, Rust, and SQL plus one bilingual policy document, with 28
`code_search` queries and their document/passage judgments in
`bench/qrels/sdc/code-semantic-distill-v1/`. Every file is generated text, not
copied from a third-party project, and every company and identifier is
fictitious. The tree is verified with:

```powershell
$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator verify --output bench/corpora/sdc/code-semantic-distill
```

The focused set is not a replacement for the SDC smoke/scale corpora and is
never used for the default gate; its report is
[`docs/benchmarks/results/2026-12-06-code-semantic-distillation/report.md`](../../../docs/benchmarks/results/2026-12-06-code-semantic-distillation/report.md).

## What is committed

`sdc-smoke/` (rendered files and sidecars), `code-semantic-distill/`, the source
manifests/templates, profiles, renderer lock, notices, and `logs/`. Never commit
`sdc-s/`, `sdc-m/`, the source cache, model weights, or personal documents.

## Verified scale run

`sdc-s` was materialized on 2026-11-27 with seed `sdc-s-v1` from the committed
synthetic sources, and `python -m sdc_generator verify` passed on the result:
10,000 rendered files, 109,689 canonical passages, 112.5 MB, corpus hash
`1d65b8ff04091850b8deefa34f5658bee0b87ec4ff29667f002f6cec88ac2ef0`. The tree
stays git-ignored; this records the SPEC-0004 R5 scale proof.

On 2026-11-28 `sdc-s` and `sdc-m` switched to `needle_mode: per_document`
(WP-1.4 C3): every long report's needle sentence now carries its own code
(`XT-<4471 + work index>`), so a needle query can single out one report. Only
the 85 long-report documents (with their copies) and their 85 needle passages
changed; every document and passage ID is the same. The rebuilt `sdc-s` still
verifies at 10,000 files and 109,689 passages, corpus hash
`3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4`. `sdc-smoke` keeps the default
`needle_mode: shared` and is byte-identical.
