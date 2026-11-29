# embedder bake-off — stage "screen"

| Field | Value |
|---|---|
| Work package / spec | WP-2.2 / SPEC-0005-R30 |
| Stage | screen |
| Tier | not declared |
| Dataset | mldr-pt (Dev, limit 100) |
| Corpus hash | `4ebb4f421afa897a35b95b6c0390fea20a4d42b2d0fd114684f41ee9b25f87f3` |
| Generated | 2026-11-29T11:44:06Z |

No model is selected by this report. Stage A ranks reference-runtime candidates; Stage B measures deployed variants on the declared tier; Stage C confirms on the test split under a predeclared confirmation. Metrics come from `seeky-eval` only.

## 1. Setup

- Candidates: 60.
- Command: `seeky-bench embedder --stage screen --candidates docs/benchmarks/results/2026-11-29-vector-bakeoff/candidates-mldr-pt.json --corpus mldr-pt --split dev --output docs/benchmarks/results/2026-11-29-vector-bakeoff/stage-a-mldr-pt`

## 2. Results

### Quality

| Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| arctic-m-v2-mldr-pt-binary | — | 0.5615 | 0.5319 | 0.7450 | 0.4750 |
| arctic-m-v2-mldr-pt-binary-rescore | — | 0.6059 | 0.5818 | 0.7900 | 0.5250 |
| arctic-m-v2-mldr-pt-exact-f32 | — | 0.6059 | 0.5818 | 0.8000 | 0.5250 |
| arctic-m-v2-mldr-pt-flat-f32 | — | 0.6059 | 0.5818 | 0.8000 | 0.5250 |
| arctic-m-v2-mldr-pt-int8 | — | 0.6077 | 0.5843 | 0.8000 | 0.5300 |
| arctic-m-v2-mldr-pt-int8-rescore | — | 0.6059 | 0.5818 | 0.8000 | 0.5250 |
| arctic-m-v2-mldr-pt-usearch-f32 | — | 0.6059 | 0.5818 | 0.7900 | 0.5250 |
| arctic-m-v2-mldr-pt-usearch-i8 | — | 0.6077 | 0.5843 | 0.7950 | 0.5300 |
| bekko-a25m-mldr-pt-binary | — | 0.5135 | 0.4783 | 0.7950 | 0.4100 |
| bekko-a25m-mldr-pt-binary-mrl128 | — | 0.3537 | 0.3188 | 0.7100 | 0.2550 |
| bekko-a25m-mldr-pt-binary-mrl256 | — | 0.4671 | 0.4270 | 0.7550 | 0.3550 |
| bekko-a25m-mldr-pt-binary-rescore | — | 0.6213 | 0.5879 | 0.8350 | 0.5150 |
| bekko-a25m-mldr-pt-exact-f32 | — | 0.6204 | 0.5865 | 0.8400 | 0.5100 |
| bekko-a25m-mldr-pt-flat-f32 | — | 0.6204 | 0.5865 | 0.8400 | 0.5100 |
| bekko-a25m-mldr-pt-int8 | — | 0.6209 | 0.5870 | 0.8400 | 0.5100 |
| bekko-a25m-mldr-pt-int8-mrl128 | — | 0.5946 | 0.5638 | 0.8150 | 0.4950 |
| bekko-a25m-mldr-pt-int8-mrl256 | — | 0.6178 | 0.5820 | 0.8400 | 0.5050 |
| bekko-a25m-mldr-pt-int8-rescore | — | 0.6204 | 0.5865 | 0.8400 | 0.5100 |
| bekko-a25m-mldr-pt-usearch-f32 | — | 0.6183 | 0.5852 | 0.8350 | 0.5100 |
| bekko-a25m-mldr-pt-usearch-i8 | — | 0.6187 | 0.5857 | 0.8350 | 0.5100 |
| bekko-a25m-mldr-pt-usearch-i8-mrl128 | — | 0.5946 | 0.5638 | 0.8150 | 0.4950 |
| bekko-a25m-mldr-pt-usearch-i8-mrl256 | — | 0.6193 | 0.5826 | 0.8400 | 0.5050 |
| bekko-a8m-mldr-pt-binary | — | 0.5236 | 0.4954 | 0.7600 | 0.4300 |
| bekko-a8m-mldr-pt-binary-mrl128 | — | 0.3467 | 0.3108 | 0.6800 | 0.2400 |
| bekko-a8m-mldr-pt-binary-mrl256 | — | 0.4718 | 0.4402 | 0.7100 | 0.3750 |
| bekko-a8m-mldr-pt-binary-rescore | — | 0.6152 | 0.5928 | 0.7900 | 0.5500 |
| bekko-a8m-mldr-pt-exact-f32 | — | 0.6152 | 0.5928 | 0.7950 | 0.5500 |
| bekko-a8m-mldr-pt-flat-f32 | — | 0.6152 | 0.5928 | 0.7950 | 0.5500 |
| bekko-a8m-mldr-pt-int8 | — | 0.6152 | 0.5928 | 0.7950 | 0.5500 |
| bekko-a8m-mldr-pt-int8-mrl128 | — | 0.5720 | 0.5344 | 0.7850 | 0.4500 |
| bekko-a8m-mldr-pt-int8-mrl256 | — | 0.6114 | 0.5836 | 0.7950 | 0.5300 |
| bekko-a8m-mldr-pt-int8-rescore | — | 0.6152 | 0.5928 | 0.7950 | 0.5500 |
| bekko-a8m-mldr-pt-usearch-f32 | — | 0.6152 | 0.5928 | 0.7950 | 0.5500 |
| bekko-a8m-mldr-pt-usearch-i8 | — | 0.6152 | 0.5928 | 0.7950 | 0.5500 |
| bekko-a8m-mldr-pt-usearch-i8-mrl128 | — | 0.5720 | 0.5344 | 0.7850 | 0.4500 |
| bekko-a8m-mldr-pt-usearch-i8-mrl256 | — | 0.6114 | 0.5836 | 0.7950 | 0.5300 |
| granite-311m-r2-mldr-pt-binary | — | 0.5129 | 0.4831 | 0.7750 | 0.4150 |
| granite-311m-r2-mldr-pt-binary-rescore | — | 0.5935 | 0.5598 | 0.8050 | 0.4950 |
| granite-311m-r2-mldr-pt-exact-f32 | — | 0.5935 | 0.5598 | 0.8000 | 0.4950 |
| granite-311m-r2-mldr-pt-flat-f32 | — | 0.5935 | 0.5598 | 0.8000 | 0.4950 |
| granite-311m-r2-mldr-pt-int8 | — | 0.5885 | 0.5543 | 0.8000 | 0.4850 |
| granite-311m-r2-mldr-pt-int8-rescore | — | 0.5935 | 0.5598 | 0.8000 | 0.4950 |
| granite-311m-r2-mldr-pt-usearch-f32 | — | 0.5935 | 0.5598 | 0.8050 | 0.4950 |
| granite-311m-r2-mldr-pt-usearch-i8 | — | 0.5885 | 0.5543 | 0.8000 | 0.4850 |
| granite-97m-r2-mldr-pt-binary | — | 0.4574 | 0.4124 | 0.7150 | 0.3250 |
| granite-97m-r2-mldr-pt-binary-rescore | — | 0.5695 | 0.5386 | 0.7800 | 0.4700 |
| granite-97m-r2-mldr-pt-exact-f32 | — | 0.5727 | 0.5411 | 0.8050 | 0.4700 |
| granite-97m-r2-mldr-pt-flat-f32 | — | 0.5727 | 0.5411 | 0.8050 | 0.4700 |
| granite-97m-r2-mldr-pt-int8 | — | 0.5823 | 0.5541 | 0.8050 | 0.4950 |
| granite-97m-r2-mldr-pt-int8-rescore | — | 0.5727 | 0.5411 | 0.8050 | 0.4700 |
| granite-97m-r2-mldr-pt-usearch-f32 | — | 0.5727 | 0.5411 | 0.8050 | 0.4700 |
| granite-97m-r2-mldr-pt-usearch-i8 | — | 0.5823 | 0.5541 | 0.8050 | 0.4950 |
| gte-multilingual-base-mldr-pt-binary | — | 0.5976 | 0.5760 | 0.7850 | 0.5300 |
| gte-multilingual-base-mldr-pt-binary-rescore | — | 0.6264 | 0.6058 | 0.8350 | 0.5600 |
| gte-multilingual-base-mldr-pt-exact-f32 | — | 0.6264 | 0.6058 | 0.8300 | 0.5600 |
| gte-multilingual-base-mldr-pt-flat-f32 | — | 0.6264 | 0.6058 | 0.8300 | 0.5600 |
| gte-multilingual-base-mldr-pt-int8 | — | 0.6278 | 0.6063 | 0.8300 | 0.5600 |
| gte-multilingual-base-mldr-pt-int8-rescore | — | 0.6264 | 0.6058 | 0.8300 | 0.5600 |
| gte-multilingual-base-mldr-pt-usearch-f32 | — | 0.6264 | 0.6058 | 0.8250 | 0.5600 |
| gte-multilingual-base-mldr-pt-usearch-i8 | — | 0.6278 | 0.6063 | 0.8300 | 0.5600 |

### Deployment costs

| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s | Budget-eligible |
|---|---|---:|---:|---:|---:|---:|---:|---|
| arctic-m-v2-mldr-pt-binary | false | — | 1167680 | 25.8 | — | 0.20 | 254397.45 | not applicable |
| arctic-m-v2-mldr-pt-binary-rescore | false | — | 21347647 | 36.7 | — | 0.34 | 179140.21 | not applicable |
| arctic-m-v2-mldr-pt-exact-f32 | false | — | 41584488 | 14814.8 | — | 628.47 | 443.41 | not applicable |
| arctic-m-v2-mldr-pt-flat-f32 | false | — | 20717015 | 43.3 | — | 3.30 | 151658.92 | not applicable |
| arctic-m-v2-mldr-pt-int8 | false | — | 5582050 | 20.6 | — | 1.45 | 318520.13 | not applicable |
| arctic-m-v2-mldr-pt-int8-rescore | false | — | 25762017 | 34.2 | — | 1.29 | 191929.55 | not applicable |
| arctic-m-v2-mldr-pt-usearch-f32 | true | — | 21155936 | 1866.7 | — | 0.83 | 3519.00 | not applicable |
| arctic-m-v2-mldr-pt-usearch-i8 | true | — | 6020960 | 500.4 | — | 0.32 | 13127.13 | not applicable |
| bekko-a25m-mldr-pt-binary | false | — | 849126 | 12.5 | — | 0.15 | 526594.25 | not applicable |
| bekko-a25m-mldr-pt-binary-mrl128 | false | — | 636876 | 3.9 | — | 0.13 | 1676791.91 | not applicable |
| bekko-a25m-mldr-pt-binary-mrl256 | false | — | 745455 | 8.0 | — | 0.14 | 826164.60 | not applicable |
| bekko-a25m-mldr-pt-binary-rescore | false | — | 10939109 | 17.7 | — | 0.22 | 371264.19 | not applicable |
| bekko-a25m-mldr-pt-exact-f32 | false | — | 41600968 | 14441.0 | — | 577.27 | 454.88 | not applicable |
| bekko-a25m-mldr-pt-flat-f32 | false | — | 10623789 | 12.2 | — | 1.01 | 538288.20 | not applicable |
| bekko-a25m-mldr-pt-int8 | false | — | 3056312 | 10.2 | — | 0.59 | 645031.42 | not applicable |
| bekko-a25m-mldr-pt-int8-mrl128 | false | — | 1372606 | 3.3 | — | 0.25 | 1968239.70 | not applicable |
| bekko-a25m-mldr-pt-int8-mrl256 | false | — | 2216913 | 6.2 | — | 0.41 | 1063013.79 | not applicable |
| bekko-a25m-mldr-pt-int8-rescore | false | — | 13146295 | 15.6 | — | 0.66 | 422389.40 | not applicable |
| bekko-a25m-mldr-pt-usearch-f32 | true | — | 11065952 | 1027.8 | — | 0.38 | 6391.37 | not applicable |
| bekko-a25m-mldr-pt-usearch-i8 | true | — | 3498464 | 417.6 | — | 0.17 | 15729.62 | not applicable |
| bekko-a25m-mldr-pt-usearch-i8-mrl128 | true | — | 1816800 | 359.9 | — | 0.14 | 18251.01 | not applicable |
| bekko-a25m-mldr-pt-usearch-i8-mrl256 | true | — | 2657632 | 391.3 | — | 0.16 | 16786.12 | not applicable |
| bekko-a8m-mldr-pt-binary | false | — | 849027 | 12.5 | — | 0.16 | 524140.46 | not applicable |
| bekko-a8m-mldr-pt-binary-mrl128 | false | — | 636961 | 4.0 | — | 0.13 | 1652204.53 | not applicable |
| bekko-a8m-mldr-pt-binary-mrl256 | false | — | 745589 | 8.0 | — | 0.14 | 818444.59 | not applicable |
| bekko-a8m-mldr-pt-binary-rescore | false | — | 10939010 | 17.4 | — | 0.23 | 378328.88 | not applicable |
| bekko-a8m-mldr-pt-exact-f32 | false | — | 41613136 | 14432.5 | — | 587.25 | 455.15 | not applicable |
| bekko-a8m-mldr-pt-flat-f32 | false | — | 10623690 | 12.5 | — | 0.99 | 525982.86 | not applicable |
| bekko-a8m-mldr-pt-int8 | false | — | 3056212 | 10.1 | — | 0.59 | 650989.02 | not applicable |
| bekko-a8m-mldr-pt-int8-mrl128 | false | — | 1372691 | 3.0 | — | 0.25 | 2169132.22 | not applicable |
| bekko-a8m-mldr-pt-int8-mrl256 | false | — | 2217047 | 6.4 | — | 0.41 | 1027610.48 | not applicable |
| bekko-a8m-mldr-pt-int8-rescore | false | — | 13146195 | 15.4 | — | 0.66 | 425632.55 | not applicable |
| bekko-a8m-mldr-pt-usearch-f32 | true | — | 11065952 | 1041.6 | — | 0.39 | 6306.37 | not applicable |
| bekko-a8m-mldr-pt-usearch-i8 | true | — | 3498464 | 414.9 | — | 0.16 | 15833.22 | not applicable |
| bekko-a8m-mldr-pt-usearch-i8-mrl128 | true | — | 1816800 | 367.9 | — | 0.16 | 17857.62 | not applicable |
| bekko-a8m-mldr-pt-usearch-i8-mrl256 | true | — | 2657632 | 395.9 | — | 0.16 | 16591.73 | not applicable |
| granite-311m-r2-mldr-pt-binary | false | — | 1167172 | 28.1 | — | 0.30 | 233967.08 | not applicable |
| granite-311m-r2-mldr-pt-binary-rescore | false | — | 21347139 | 36.2 | — | 0.53 | 181672.86 | not applicable |
| granite-311m-r2-mldr-pt-exact-f32 | false | — | 41564032 | 14839.8 | — | 607.77 | 442.66 | not applicable |
| granite-311m-r2-mldr-pt-flat-f32 | false | — | 20716507 | 25.8 | — | 3.10 | 254273.37 | not applicable |
| granite-311m-r2-mldr-pt-int8 | false | — | 5581542 | 24.1 | — | 1.50 | 272919.14 | not applicable |
| granite-311m-r2-mldr-pt-int8-rescore | false | — | 25761509 | 35.9 | — | 1.85 | 183205.04 | not applicable |
| granite-311m-r2-mldr-pt-usearch-f32 | true | — | 21155936 | 1923.5 | — | 0.91 | 3415.06 | not applicable |
| granite-311m-r2-mldr-pt-usearch-i8 | true | — | 6020960 | 515.8 | — | 0.26 | 12736.28 | not applicable |
| granite-97m-r2-mldr-pt-binary | false | — | 843499 | 13.0 | — | 0.15 | 504032.10 | not applicable |
| granite-97m-r2-mldr-pt-binary-rescore | false | — | 10933482 | 18.2 | — | 0.23 | 360866.65 | not applicable |
| granite-97m-r2-mldr-pt-exact-f32 | false | — | 41584536 | 14421.4 | — | 592.33 | 455.50 | not applicable |
| granite-97m-r2-mldr-pt-flat-f32 | false | — | 10618162 | 12.7 | — | 1.00 | 517692.49 | not applicable |
| granite-97m-r2-mldr-pt-int8 | false | — | 3050685 | 13.6 | — | 0.57 | 482085.98 | not applicable |
| granite-97m-r2-mldr-pt-int8-rescore | false | — | 13140668 | 18.8 | — | 0.65 | 349842.89 | not applicable |
| granite-97m-r2-mldr-pt-usearch-f32 | true | — | 11065952 | 988.2 | — | 0.38 | 6647.34 | not applicable |
| granite-97m-r2-mldr-pt-usearch-i8 | true | — | 3498464 | 403.8 | — | 0.16 | 16267.55 | not applicable |
| gte-multilingual-base-mldr-pt-binary | false | — | 1167249 | 25.7 | — | 0.23 | 255498.73 | not applicable |
| gte-multilingual-base-mldr-pt-binary-rescore | false | — | 21347216 | 37.1 | — | 0.41 | 177287.07 | not applicable |
| gte-multilingual-base-mldr-pt-exact-f32 | false | — | 41523024 | 14452.0 | — | 628.12 | 454.54 | not applicable |
| gte-multilingual-base-mldr-pt-flat-f32 | false | — | 20716584 | 25.8 | — | 2.67 | 254399.42 | not applicable |
| gte-multilingual-base-mldr-pt-int8 | false | — | 5581619 | 22.0 | — | 1.16 | 299036.75 | not applicable |
| gte-multilingual-base-mldr-pt-int8-rescore | false | — | 25761586 | 32.3 | — | 1.35 | 203577.56 | not applicable |
| gte-multilingual-base-mldr-pt-usearch-f32 | true | — | 21155936 | 2033.5 | — | 0.92 | 3230.37 | not applicable |
| gte-multilingual-base-mldr-pt-usearch-i8 | true | — | 6020960 | 532.9 | — | 0.24 | 12327.03 | not applicable |

### Pareto view

Frontier: bekko-a25m-mldr-pt-binary-mrl128, bekko-a25m-mldr-pt-binary-mrl256, bekko-a25m-mldr-pt-int8, bekko-a25m-mldr-pt-int8-mrl256, bekko-a25m-mldr-pt-usearch-i8-mrl256, bekko-a8m-mldr-pt-binary, bekko-a8m-mldr-pt-binary-mrl256, gte-multilingual-base-mldr-pt-binary, gte-multilingual-base-mldr-pt-int8

## 3. Analysis

### Budget checks

- arctic-m-v2-mldr-pt-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-mldr-pt-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-mldr-pt-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- arctic-m-v2-mldr-pt-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-mldr-pt-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-mldr-pt-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-mldr-pt-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-mldr-pt-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-binary-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-binary-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- bekko-a25m-mldr-pt-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-int8-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-int8-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-usearch-i8-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-mldr-pt-usearch-i8-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-binary-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-binary-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- bekko-a8m-mldr-pt-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-int8-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-int8-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-usearch-i8-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-mldr-pt-usearch-i8-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-mldr-pt-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-mldr-pt-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-mldr-pt-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- granite-311m-r2-mldr-pt-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-mldr-pt-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-mldr-pt-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-mldr-pt-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-mldr-pt-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-mldr-pt-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-mldr-pt-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-mldr-pt-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- granite-97m-r2-mldr-pt-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-mldr-pt-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-mldr-pt-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-mldr-pt-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-mldr-pt-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-mldr-pt-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-mldr-pt-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-mldr-pt-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- gte-multilingual-base-mldr-pt-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-mldr-pt-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-mldr-pt-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-mldr-pt-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-mldr-pt-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass

### New-engine margins (methodology section 8.6)

- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -2.20 points, throughput 0.01x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -2.01 points, throughput 0.04x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -0.96 points, throughput 0.02x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -0.91 points, throughput 0.05x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -3.32 points, throughput 0.06x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -0.85 points, throughput 0.06x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -1.26 points, throughput 0.02x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -1.26 points, throughput 0.05x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -5.58 points, throughput 0.06x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -1.65 points, throughput 0.06x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -3.44 points, throughput 0.01x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -3.94 points, throughput 0.04x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -5.52 points, throughput 0.02x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -4.56 points, throughput 0.05x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap -0.14 points, throughput 0.01x)
- against gte-multilingual-base-mldr-pt-int8: below the section 8.6 new-engine margin (gap 0.00 points, throughput 0.04x)

## 4. Decision and follow-ups

Stage A only. Run Stage B (`--stage deploy`) on T1 and Stage C (`--stage confirm`) with a confirmation manifest.

## 5. Reproduction

- Raw runs and candidate outputs stay outside the repository and are referenced by hash.
