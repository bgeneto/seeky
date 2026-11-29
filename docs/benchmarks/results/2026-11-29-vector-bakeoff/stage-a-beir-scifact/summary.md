# embedder bake-off — stage "screen"

| Field | Value |
|---|---|
| Work package / spec | WP-2.2 / SPEC-0005-R30 |
| Stage | screen |
| Tier | not declared |
| Dataset | beir-scifact (Dev, limit 100) |
| Corpus hash | `52fd2923f7f6942f38dfc583645ac50ee558c9ce488ad9792971abd18ad1d17f` |
| Generated | 2026-11-29T11:44:20Z |

No model is selected by this report. Stage A ranks reference-runtime candidates; Stage B measures deployed variants on the declared tier; Stage C confirms on the test split under a predeclared confirmation. Metrics come from `seeky-eval` only.

## 1. Setup

- Candidates: 60.
- Command: `seeky-bench embedder --stage screen --candidates docs/benchmarks/results/2026-11-29-vector-bakeoff/candidates-beir-scifact.json --corpus beir-scifact --split dev --output docs/benchmarks/results/2026-11-29-vector-bakeoff/stage-a-beir-scifact`

## 2. Results

### Quality

| Candidate | Weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|---:|
| arctic-m-v2-beir-scifact-binary | — | 0.6975 | 0.6700 | 0.9103 | 0.5946 |
| arctic-m-v2-beir-scifact-binary-rescore | — | 0.7323 | 0.7012 | 0.9446 | 0.6205 |
| arctic-m-v2-beir-scifact-exact-f32 | — | 0.7323 | 0.7012 | 0.9458 | 0.6205 |
| arctic-m-v2-beir-scifact-flat-f32 | — | 0.7323 | 0.7012 | 0.9458 | 0.6205 |
| arctic-m-v2-beir-scifact-int8 | — | 0.7327 | 0.7017 | 0.9446 | 0.6218 |
| arctic-m-v2-beir-scifact-int8-rescore | — | 0.7323 | 0.7012 | 0.9458 | 0.6205 |
| arctic-m-v2-beir-scifact-usearch-f32 | — | 0.7323 | 0.7012 | 0.9446 | 0.6205 |
| arctic-m-v2-beir-scifact-usearch-i8 | — | 0.7327 | 0.7017 | 0.9433 | 0.6218 |
| bekko-a25m-beir-scifact-binary | — | 0.6370 | 0.6036 | 0.9065 | 0.5167 |
| bekko-a25m-beir-scifact-binary-mrl128 | — | 0.4980 | 0.4674 | 0.8440 | 0.3795 |
| bekko-a25m-beir-scifact-binary-mrl256 | — | 0.6007 | 0.5665 | 0.8884 | 0.4821 |
| bekko-a25m-beir-scifact-binary-rescore | — | 0.7293 | 0.6968 | 0.9454 | 0.6106 |
| bekko-a25m-beir-scifact-exact-f32 | — | 0.7303 | 0.6979 | 0.9528 | 0.6119 |
| bekko-a25m-beir-scifact-flat-f32 | — | 0.7303 | 0.6979 | 0.9528 | 0.6119 |
| bekko-a25m-beir-scifact-int8 | — | 0.7296 | 0.6972 | 0.9491 | 0.6094 |
| bekko-a25m-beir-scifact-int8-mrl128 | — | 0.6915 | 0.6590 | 0.9361 | 0.5723 |
| bekko-a25m-beir-scifact-int8-mrl256 | — | 0.7248 | 0.6950 | 0.9479 | 0.6119 |
| bekko-a25m-beir-scifact-int8-rescore | — | 0.7303 | 0.6979 | 0.9528 | 0.6119 |
| bekko-a25m-beir-scifact-usearch-f32 | — | 0.7307 | 0.6980 | 0.9528 | 0.6119 |
| bekko-a25m-beir-scifact-usearch-i8 | — | 0.7300 | 0.6973 | 0.9504 | 0.6094 |
| bekko-a25m-beir-scifact-usearch-i8-mrl128 | — | 0.6915 | 0.6590 | 0.9349 | 0.5723 |
| bekko-a25m-beir-scifact-usearch-i8-mrl256 | — | 0.7248 | 0.6950 | 0.9479 | 0.6119 |
| bekko-a8m-beir-scifact-binary | — | 0.6321 | 0.6047 | 0.8972 | 0.5216 |
| bekko-a8m-beir-scifact-binary-mrl128 | — | 0.4782 | 0.4447 | 0.8297 | 0.3548 |
| bekko-a8m-beir-scifact-binary-mrl256 | — | 0.5870 | 0.5560 | 0.8761 | 0.4710 |
| bekko-a8m-beir-scifact-binary-rescore | — | 0.7212 | 0.6933 | 0.9351 | 0.6168 |
| bekko-a8m-beir-scifact-exact-f32 | — | 0.7226 | 0.6943 | 0.9504 | 0.6168 |
| bekko-a8m-beir-scifact-flat-f32 | — | 0.7226 | 0.6943 | 0.9504 | 0.6168 |
| bekko-a8m-beir-scifact-int8 | — | 0.7222 | 0.6938 | 0.9504 | 0.6156 |
| bekko-a8m-beir-scifact-int8-mrl128 | — | 0.6781 | 0.6485 | 0.9304 | 0.5698 |
| bekko-a8m-beir-scifact-int8-mrl256 | — | 0.7065 | 0.6777 | 0.9425 | 0.5995 |
| bekko-a8m-beir-scifact-int8-rescore | — | 0.7226 | 0.6943 | 0.9504 | 0.6168 |
| bekko-a8m-beir-scifact-usearch-f32 | — | 0.7226 | 0.6943 | 0.9479 | 0.6168 |
| bekko-a8m-beir-scifact-usearch-i8 | — | 0.7222 | 0.6938 | 0.9479 | 0.6156 |
| bekko-a8m-beir-scifact-usearch-i8-mrl128 | — | 0.6781 | 0.6485 | 0.9304 | 0.5698 |
| bekko-a8m-beir-scifact-usearch-i8-mrl256 | — | 0.7065 | 0.6777 | 0.9425 | 0.5995 |
| granite-311m-r2-beir-scifact-binary | — | 0.6791 | 0.6417 | 0.9359 | 0.5637 |
| granite-311m-r2-beir-scifact-binary-rescore | — | 0.7307 | 0.7019 | 0.9536 | 0.6218 |
| granite-311m-r2-beir-scifact-exact-f32 | — | 0.7307 | 0.7019 | 0.9561 | 0.6218 |
| granite-311m-r2-beir-scifact-flat-f32 | — | 0.7307 | 0.7019 | 0.9561 | 0.6218 |
| granite-311m-r2-beir-scifact-int8 | — | 0.7304 | 0.7019 | 0.9574 | 0.6218 |
| granite-311m-r2-beir-scifact-int8-rescore | — | 0.7307 | 0.7019 | 0.9561 | 0.6218 |
| granite-311m-r2-beir-scifact-usearch-f32 | — | 0.7307 | 0.7019 | 0.9561 | 0.6218 |
| granite-311m-r2-beir-scifact-usearch-i8 | — | 0.7304 | 0.7019 | 0.9574 | 0.6218 |
| granite-97m-r2-beir-scifact-binary | — | 0.6158 | 0.5850 | 0.8976 | 0.4994 |
| granite-97m-r2-beir-scifact-binary-rescore | — | 0.6918 | 0.6623 | 0.9335 | 0.5847 |
| granite-97m-r2-beir-scifact-exact-f32 | — | 0.6921 | 0.6624 | 0.9452 | 0.5847 |
| granite-97m-r2-beir-scifact-flat-f32 | — | 0.6921 | 0.6624 | 0.9452 | 0.5847 |
| granite-97m-r2-beir-scifact-int8 | — | 0.6930 | 0.6639 | 0.9464 | 0.5847 |
| granite-97m-r2-beir-scifact-int8-rescore | — | 0.6921 | 0.6624 | 0.9452 | 0.5847 |
| granite-97m-r2-beir-scifact-usearch-f32 | — | 0.6921 | 0.6624 | 0.9440 | 0.5847 |
| granite-97m-r2-beir-scifact-usearch-i8 | — | 0.6930 | 0.6639 | 0.9452 | 0.5847 |
| gte-multilingual-base-beir-scifact-binary | — | 0.6538 | 0.6193 | 0.9249 | 0.5253 |
| gte-multilingual-base-beir-scifact-binary-rescore | — | 0.7197 | 0.6842 | 0.9506 | 0.5958 |
| gte-multilingual-base-beir-scifact-exact-f32 | — | 0.7193 | 0.6841 | 0.9530 | 0.5958 |
| gte-multilingual-base-beir-scifact-flat-f32 | — | 0.7193 | 0.6841 | 0.9530 | 0.5958 |
| gte-multilingual-base-beir-scifact-int8 | — | 0.7191 | 0.6841 | 0.9518 | 0.5958 |
| gte-multilingual-base-beir-scifact-int8-rescore | — | 0.7193 | 0.6841 | 0.9530 | 0.5958 |
| gte-multilingual-base-beir-scifact-usearch-f32 | — | 0.7193 | 0.6841 | 0.9518 | 0.5958 |
| gte-multilingual-base-beir-scifact-usearch-i8 | — | 0.7191 | 0.6841 | 0.9506 | 0.5958 |

### Deployment costs

| Candidate | New engine | Model bytes | Runtime bytes | Load ms | Peak RSS | Query p95 ms | Passages/s | Budget-eligible |
|---|---|---:|---:|---:|---:|---:|---:|---|
| arctic-m-v2-beir-scifact-binary | false | — | 920421 | 20.3 | — | 0.19 | 255847.02 | not applicable |
| arctic-m-v2-beir-scifact-binary-rescore | false | — | 16842596 | 30.2 | — | 0.34 | 171405.71 | not applicable |
| arctic-m-v2-beir-scifact-exact-f32 | false | — | 33711976 | 11000.8 | — | 468.38 | 471.15 | not applicable |
| arctic-m-v2-beir-scifact-flat-f32 | false | — | 16345020 | 22.5 | — | 3.68 | 230076.40 | not applicable |
| arctic-m-v2-beir-scifact-int8 | false | — | 4403399 | 27.9 | — | 1.41 | 185727.34 | not applicable |
| arctic-m-v2-beir-scifact-int8-rescore | false | — | 20325574 | 25.7 | — | 1.10 | 201797.21 | not applicable |
| arctic-m-v2-beir-scifact-usearch-f32 | true | — | 16691216 | 1427.5 | — | 0.69 | 3630.89 | not applicable |
| arctic-m-v2-beir-scifact-usearch-i8 | true | — | 4749584 | 413.5 | — | 0.20 | 12533.66 | not applicable |
| bekko-a25m-beir-scifact-binary | false | — | 669846 | 9.3 | — | 0.13 | 556175.56 | not applicable |
| bekko-a25m-beir-scifact-binary-mrl128 | false | — | 501659 | 3.1 | — | 0.11 | 1664579.12 | not applicable |
| bekko-a25m-beir-scifact-binary-mrl256 | false | — | 587918 | 6.2 | — | 0.13 | 832931.57 | not applicable |
| bekko-a25m-beir-scifact-binary-rescore | false | — | 8630933 | 14.1 | — | 0.19 | 367917.43 | not applicable |
| bekko-a25m-beir-scifact-exact-f32 | false | — | 33773536 | 10992.6 | — | 467.75 | 471.50 | not applicable |
| bekko-a25m-beir-scifact-flat-f32 | false | — | 8382141 | 8.2 | — | 0.79 | 630113.67 | not applicable |
| bekko-a25m-beir-scifact-int8 | false | — | 2411336 | 7.6 | — | 0.48 | 685310.06 | not applicable |
| bekko-a25m-beir-scifact-int8-mrl128 | false | — | 1082157 | 2.5 | — | 0.21 | 2064200.09 | not applicable |
| bekko-a25m-beir-scifact-int8-mrl256 | false | — | 1748912 | 5.3 | — | 0.33 | 985173.92 | not applicable |
| bekko-a25m-beir-scifact-int8-rescore | false | — | 10372423 | 12.3 | — | 0.56 | 422350.43 | not applicable |
| bekko-a25m-beir-scifact-usearch-f32 | true | — | 8730128 | 746.8 | — | 0.32 | 6940.24 | not applicable |
| bekko-a25m-beir-scifact-usearch-i8 | true | — | 2759312 | 314.4 | — | 0.15 | 16486.14 | not applicable |
| bekko-a25m-beir-scifact-usearch-i8-mrl128 | true | — | 1432464 | 265.2 | — | 0.13 | 19542.15 | not applicable |
| bekko-a25m-beir-scifact-usearch-i8-mrl256 | true | — | 2095888 | 286.0 | — | 0.14 | 18125.08 | not applicable |
| bekko-a8m-beir-scifact-binary | false | — | 669732 | 9.7 | — | 0.14 | 532556.54 | not applicable |
| bekko-a8m-beir-scifact-binary-mrl128 | false | — | 502387 | 3.2 | — | 0.11 | 1634706.36 | not applicable |
| bekko-a8m-beir-scifact-binary-mrl256 | false | — | 587899 | 6.6 | — | 0.13 | 783451.24 | not applicable |
| bekko-a8m-beir-scifact-binary-rescore | false | — | 8630819 | 14.7 | — | 0.20 | 353298.84 | not applicable |
| bekko-a8m-beir-scifact-exact-f32 | false | — | 33724312 | 11165.7 | — | 446.95 | 464.19 | not applicable |
| bekko-a8m-beir-scifact-flat-f32 | false | — | 8382027 | 8.5 | — | 0.79 | 609908.21 | not applicable |
| bekko-a8m-beir-scifact-int8 | false | — | 2411222 | 7.5 | — | 0.46 | 688258.57 | not applicable |
| bekko-a8m-beir-scifact-int8-mrl128 | false | — | 1082885 | 2.5 | — | 0.21 | 2062311.00 | not applicable |
| bekko-a8m-beir-scifact-int8-mrl256 | false | — | 1748893 | 5.2 | — | 0.34 | 993597.12 | not applicable |
| bekko-a8m-beir-scifact-int8-rescore | false | — | 10372309 | 12.6 | — | 0.54 | 412784.12 | not applicable |
| bekko-a8m-beir-scifact-usearch-f32 | true | — | 8730128 | 742.9 | — | 0.34 | 6976.28 | not applicable |
| bekko-a8m-beir-scifact-usearch-i8 | true | — | 2759312 | 310.5 | — | 0.15 | 16694.78 | not applicable |
| bekko-a8m-beir-scifact-usearch-i8-mrl128 | true | — | 1432464 | 264.8 | — | 0.13 | 19574.67 | not applicable |
| bekko-a8m-beir-scifact-usearch-i8-mrl256 | true | — | 2095888 | 287.4 | — | 0.14 | 18037.00 | not applicable |
| granite-311m-r2-beir-scifact-binary | false | — | 920881 | 20.1 | — | 0.22 | 257819.65 | not applicable |
| granite-311m-r2-beir-scifact-binary-rescore | false | — | 16843056 | 29.8 | — | 0.46 | 173707.58 | not applicable |
| granite-311m-r2-beir-scifact-exact-f32 | false | — | 33822616 | 11078.0 | — | 454.35 | 467.86 | not applicable |
| granite-311m-r2-beir-scifact-flat-f32 | false | — | 16345480 | 18.4 | — | 3.81 | 282189.35 | not applicable |
| granite-311m-r2-beir-scifact-int8 | false | — | 4403857 | 29.2 | — | 1.25 | 177308.73 | not applicable |
| granite-311m-r2-beir-scifact-int8-rescore | false | — | 20326032 | 27.9 | — | 1.20 | 185655.49 | not applicable |
| granite-311m-r2-beir-scifact-usearch-f32 | true | — | 16691216 | 1395.9 | — | 0.68 | 3712.92 | not applicable |
| granite-311m-r2-beir-scifact-usearch-i8 | true | — | 4749584 | 393.3 | — | 0.21 | 13179.47 | not applicable |
| granite-97m-r2-beir-scifact-binary | false | — | 665580 | 11.6 | — | 0.17 | 445022.58 | not applicable |
| granite-97m-r2-beir-scifact-binary-rescore | false | — | 8626667 | 15.0 | — | 0.28 | 344483.81 | not applicable |
| granite-97m-r2-beir-scifact-exact-f32 | false | — | 33797992 | 12536.7 | — | 443.85 | 413.43 | not applicable |
| granite-97m-r2-beir-scifact-flat-f32 | false | — | 8377875 | 14.6 | — | 1.13 | 355136.22 | not applicable |
| granite-97m-r2-beir-scifact-int8 | false | — | 2407070 | 10.6 | — | 0.70 | 490986.43 | not applicable |
| granite-97m-r2-beir-scifact-int8-rescore | false | — | 10368157 | 16.3 | — | 0.65 | 318119.88 | not applicable |
| granite-97m-r2-beir-scifact-usearch-f32 | true | — | 8730128 | 770.7 | — | 0.43 | 6725.48 | not applicable |
| granite-97m-r2-beir-scifact-usearch-i8 | true | — | 2759312 | 328.8 | — | 0.20 | 15763.08 | not applicable |
| gte-multilingual-base-beir-scifact-binary | false | — | 920409 | 20.5 | — | 0.26 | 252692.44 | not applicable |
| gte-multilingual-base-beir-scifact-binary-rescore | false | — | 16842584 | 30.8 | — | 0.44 | 168355.75 | not applicable |
| gte-multilingual-base-beir-scifact-exact-f32 | false | — | 33982408 | 10647.1 | — | 475.64 | 486.80 | not applicable |
| gte-multilingual-base-beir-scifact-flat-f32 | false | — | 16345008 | 27.8 | — | 3.87 | 186669.84 | not applicable |
| gte-multilingual-base-beir-scifact-int8 | false | — | 4403387 | 28.2 | — | 1.52 | 183504.10 | not applicable |
| gte-multilingual-base-beir-scifact-int8-rescore | false | — | 20325562 | 26.2 | — | 1.26 | 198020.18 | not applicable |
| gte-multilingual-base-beir-scifact-usearch-f32 | true | — | 16691216 | 1337.1 | — | 0.64 | 3876.20 | not applicable |
| gte-multilingual-base-beir-scifact-usearch-i8 | true | — | 4749584 | 371.9 | — | 0.18 | 13936.82 | not applicable |

### Pareto view

Frontier: arctic-m-v2-beir-scifact-binary, arctic-m-v2-beir-scifact-int8, bekko-a25m-beir-scifact-binary, bekko-a25m-beir-scifact-binary-mrl128, bekko-a25m-beir-scifact-binary-mrl256, bekko-a25m-beir-scifact-int8, bekko-a25m-beir-scifact-int8-mrl256, bekko-a25m-beir-scifact-usearch-i8, bekko-a8m-beir-scifact-binary, bekko-a8m-beir-scifact-binary-mrl256, bekko-a8m-beir-scifact-int8-mrl256, granite-97m-r2-beir-scifact-binary, gte-multilingual-base-beir-scifact-binary

## 3. Analysis

### Budget checks

- arctic-m-v2-beir-scifact-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-beir-scifact-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-beir-scifact-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- arctic-m-v2-beir-scifact-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-beir-scifact-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-beir-scifact-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-beir-scifact-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- arctic-m-v2-beir-scifact-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-binary-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-binary-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- bekko-a25m-beir-scifact-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-int8-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-int8-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-usearch-i8-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a25m-beir-scifact-usearch-i8-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-binary-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-binary-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- bekko-a8m-beir-scifact-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-int8-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-int8-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-usearch-i8-mrl128: D2 pass; I3 pass; R3 not_measured; S2 pass
- bekko-a8m-beir-scifact-usearch-i8-mrl256: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-beir-scifact-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-beir-scifact-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-beir-scifact-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- granite-311m-r2-beir-scifact-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-beir-scifact-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-beir-scifact-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-beir-scifact-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-311m-r2-beir-scifact-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-beir-scifact-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-beir-scifact-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-beir-scifact-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- granite-97m-r2-beir-scifact-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-beir-scifact-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-beir-scifact-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-beir-scifact-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- granite-97m-r2-beir-scifact-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-beir-scifact-binary: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-beir-scifact-binary-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-beir-scifact-exact-f32: D2 pass; I3 pass; R3 not_measured; S2 fail
- gte-multilingual-base-beir-scifact-flat-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-beir-scifact-int8: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-beir-scifact-int8-rescore: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-beir-scifact-usearch-f32: D2 pass; I3 pass; R3 not_measured; S2 pass
- gte-multilingual-base-beir-scifact-usearch-i8: D2 pass; I3 pass; R3 not_measured; S2 pass

### New-engine margins (methodology section 8.6)

- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -0.04 points, throughput 0.02x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap 0.00 points, throughput 0.07x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -0.20 points, throughput 0.04x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -0.27 points, throughput 0.09x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -4.11 points, throughput 0.11x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -0.79 points, throughput 0.10x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -1.01 points, throughput 0.04x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -1.04 points, throughput 0.09x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -5.46 points, throughput 0.11x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -2.61 points, throughput 0.10x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -0.20 points, throughput 0.02x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -0.23 points, throughput 0.07x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -4.06 points, throughput 0.04x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -3.97 points, throughput 0.08x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -1.34 points, throughput 0.02x)
- against arctic-m-v2-beir-scifact-int8: below the section 8.6 new-engine margin (gap -1.35 points, throughput 0.08x)

## 4. Decision and follow-ups

Stage A only. Run Stage B (`--stage deploy`) on T1 and Stage C (`--stage confirm`) with a confirmation manifest.

## 5. Reproduction

- Raw runs and candidate outputs stay outside the repository and are referenced by hash.
