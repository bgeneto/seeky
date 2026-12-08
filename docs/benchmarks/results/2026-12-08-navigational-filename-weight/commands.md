# Navigational filename weight sweep — pre-registered command lines

Pre-registered by [ADR-0085](../../../adr/0085-navigational-filename-fusion-weight.md) in plan step `S2.1`, before any arm ran. Every command runs from the repository root, with one `seeky-bench` release binary built from the plan branch at the `S2.1` commit, on SDC trees stamped with their declared dates (SPEC-0003-R40):

```sh
PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/sdc-s
PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/sdc-smoke
PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/sdc-context-dev
PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/code-semantic-distill
```

`<cfg>` is one of [`configs/`](configs/):

- `e1.json`: the shipped default (its `.ranking.json` equals the `prog-final` ranking of ADR-0083).
- `nav-w{2,4,8,16,32}.json`: the five arms. Each differs from `e1` only in `fusion.class_weights.navigational.filename`.
- `rr512-e1.json`, `rr512-nav-w{w}.json`: the informational rerank pair, which is `e1` or an arm plus `rerank.enabled: true` (`token_budget = 512`). Only `rr512-e1` and the selected arm's file run.

`<run>` is the label of one run: `e1`, `e1b`, `e1c` (adjudication only), `nav-w<w>`, `nav-w<w>-repeat` (adjudication only), or `rr512-e1` / `rr512-nav-w<w>`. Every run builds its own fresh indexes; no index is reused across runs.

## Index (six per run)

```sh
seeky-bench index --corpus sdc-s                               --data-dir <idx>/<run>/sdc-s           --config <cfg> --output <out>/index/<run>/sdc-s
seeky-bench index --corpus sdc-s --code-enabled                --data-dir <idx>/<run>/sdc-s-code      --config <cfg> --output <out>/index/<run>/sdc-s-code
seeky-bench index --corpus sdc-smoke                           --data-dir <idx>/<run>/sdc-smoke       --config <cfg> --output <out>/index/<run>/sdc-smoke
seeky-bench index --corpus sdc-smoke --code-enabled            --data-dir <idx>/<run>/sdc-smoke-code  --config <cfg> --output <out>/index/<run>/sdc-smoke-code
seeky-bench index --corpus code-semantic-distill --code-enabled --data-dir <idx>/<run>/csd            --config <cfg> --output <out>/index/<run>/csd
seeky-bench index --corpus sdc-context-dev                     --data-dir <idx>/<run>/sdc-context-dev --config <cfg> --output <out>/index/<run>/sdc-context-dev
```

The `rr512` runs index and evaluate `sdc-s` default only.

## Eval (dev split only)

```sh
seeky-bench eval --corpus sdc-s --split dev --judgment-set sdc-v3                --config <cfg> --data-dir <idx>/<run>/sdc-s           --output <out>/eval/<run>-sdc-v3
seeky-bench eval --corpus sdc-s --code-enabled --split dev --judgment-set sdc-v3 --config <cfg> --data-dir <idx>/<run>/sdc-s-code      --output <out>/eval/<run>-sdc-v3-code
seeky-bench eval --corpus sdc-smoke --split dev                                 --config <cfg> --data-dir <idx>/<run>/sdc-smoke       --output <out>/eval/<run>-sdc-smoke
seeky-bench eval --corpus sdc-smoke --code-enabled --split dev                  --config <cfg> --data-dir <idx>/<run>/sdc-smoke-code  --output <out>/eval/<run>-sdc-smoke-code
seeky-bench eval --corpus code-semantic-distill --code-enabled --split dev      --config <cfg> --data-dir <idx>/<run>/csd             --output <out>/eval/<run>-csd
seeky-bench eval --corpus sdc-context-dev --split dev                           --config <cfg> --data-dir <idx>/<run>/sdc-context-dev --output <out>/eval/<run>-sdc-context-dev
```

## Compare (G1 significance, Holm family of five)

```sh
seeky-bench compare --baseline <out>/eval/e1-sdc-v3/results.json \
  --candidate <out>/eval/nav-w2-sdc-v3/results.json --candidate <out>/eval/nav-w4-sdc-v3/results.json --candidate <out>/eval/nav-w8-sdc-v3/results.json \
  --candidate <out>/eval/nav-w16-sdc-v3/results.json --candidate <out>/eval/nav-w32-sdc-v3/results.json \
  --allow-config-change ADR-0085 --output <out>/compare/nav-sdc-v3
```

## Perf (G6, E1 and the selected arm, back to back)

```sh
seeky-bench perf --corpus sdc-s --config <cfg> --data-dir <idx>/<run>/sdc-s --output <out>/perf/<run> \
  --suite search --stage hybrid --query-cache cold --tier T1-emulated --cpus 0-7 --memory-limit 12884901888 --repetitions 30
```

If the first pair misses, one re-measurement runs in a quiet window, interleaved as `e1`, arm, `e1`, arm (ADR-0085, latency protocol).

## Class membership

[`classes/`](classes/) holds one `query_id<TAB>class` TSV per set and configuration, which the analyzer computes with the extension set of that set's `e1` index:

```sh
cargo run --release -q -p seeky-search --example query-classes -- --extensions <files.ext of the index> < <dev queries filtered by configuration>.tsv
```
