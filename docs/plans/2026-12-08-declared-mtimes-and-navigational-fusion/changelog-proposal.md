# CHANGELOG entries proposed for the PR description (AGENTS.md §4.6)

Under `Unreleased`:

- **Benchmarks:** `seeky-bench index` refuses an SDC tree whose files do not carry their declared `modified_at` (`CORPUS_MTIME_MISMATCH`, exit 3), and `python -m sdc_generator stamp-mtimes --output <tree>` restores the dates after a checkout or copy. The CI smoke gate stamps them instead of pinning every file to 2020-01-01. The shipped default's corrected `sdc-v3` dev baseline is 80.09 nDCG@10 (70.48 on the pinned tree); see `docs/benchmarks/results/2026-12-08-declared-mtime-baseline/report.md`.
