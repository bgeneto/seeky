### Stage 0 registry and Stage A coverage

| Candidate | Tier | Revision | Licence | Runtime path | Stage A |
|---|---|---|---|---|---|
| PP-OCRv6 tiny det + rec | cpu-default | `2ba1506c/2612ab37` | Apache-2.0 | rapidocr | ran |
| PP-OCRv6 medium det + rec | cpu-default | `61323801/50c7eaca` | Apache-2.0 | rapidocr | ran |
| Windows.Media.Ocr (en-US, pt-BR packs) | cpu-default | `winrt-api-1` | OS component (no redistribution) | winrt | ran |
| Florence-2 base | cpu-default | `5ca5edf5bd017b9919c05d08aebef5e4c7ac3bac` | MIT | florence-onnx | ran |
| Florence-2 large | gpu-opt-in | `21a599d414c4d928c9032694c424fb94458e3594` | MIT | florence-onnx | ran |
| PaddleOCR-VL 1.5 | gpu-opt-in | `1e5216083435c7851caad5d691ef55aab81b5949` | Apache-2.0 | transformers | not run |
| MiniCPM-OCR 1.0 | gpu-opt-in | `883ca368d17335b9ce5aa6fef4d000ef0684fcaa` | Apache-2.0 | transformers | not run |
| DeepSeek-OCR | gpu-opt-in | `9f30c71f441d010e5429c532364a86705536c53a` | MIT | transformers | not run |

### Stage 0 exclusions

| Candidate | Licence | Reason | Authority |
|---|---|---|---|
| ocria-1 / ocria-nano-1 | Custom OCRia Model and Code License | revenue/funding limits plus a competing-OCR/product restriction; not an ADR-0022-allowed license | ADR-0022; candidates.md section 5 |
| oxr-1.0 | OXR License (Apache-2.0 plus commercial/use restrictions) | revenue/funding limits plus a competing hosted-API restriction | ADR-0022; candidates.md section 5 |
| gety-ocr-v0 | proprietary, encrypted | not usable or redistributable; no weights to run or port | ADR-0022 |
| dots.ocr | MIT plus supplemental use policy | review-only: the supplemental agreement is not cleared by the maintainer, so it stays out of the candidate portfolio | approved seed list in the WP-2.11 brief; ADR-0022 |
| olmocr-7b-0825 | Apache-2.0 | 8.292B English-only ceiling probe: no Portuguese support and outside both tiers' size limit (Stage 0 kill rule) | methodology section 8.2 |
| tesseract-5 | Apache-2.0 | licence allowed, but its own C/C++ engine is not installed on this screening host: priced under the runtime-cost rule, no Stage A run | ADR-0019 runtime-cost rule; methodology section 8.3 |
| ocrs | MIT / Apache-2.0 | pure-Rust RTen engine without a Python reference runtime: priced under the runtime-cost rule, no Stage A run | ADR-0019 runtime-cost rule; methodology section 8.3 |

### Stage A text quality and hallucination

| Candidate | Pages | CER | CER (diacritic-insensitive) | WER | Inserted-word rate (clean) | No-text pages with output | Over-generation | Deterministic |
|---|---|---|---|---|---|---|---|---|
| PP-OCRv6 tiny det + rec | 20 (full screening set) | 0.70% | 0.69% | 3.92% | 0.00% | 0/4 | 0 | True |
| PP-OCRv6 medium det + rec | 20 (full screening set) | 0.57% | 0.57% | 3.06% | 0.00% | 0/4 | 0 | True |
| Windows.Media.Ocr (en-US, pt-BR packs) | 20 (full screening set) | 0.65% | 0.64% | 3.32% | 0.00% | 0/4 | 0 | True |
| Florence-2 base | 20 (full screening set) | 43.81% | 43.12% | 66.96% | 0.05% | 4/4 | 0 | True |
| Florence-2 large | 3 (bounded probe subset) | 46.94% | 46.72% | 64.98% | 0.00% | 0/1 | 0 | True |

### Stage A retrieval impact (document nDCG@10 / Recall@10)

| Candidate | Queries | nDCG@10 | Recall@10 | Baseline nDCG@10 | Delta nDCG@10 |
|---|---|---|---|---|---|
| PP-OCRv6 tiny det + rec | 32 | 1.000 | 1.000 | 1.000 | +0.000 |
| PP-OCRv6 medium det + rec | 32 | 1.000 | 1.000 | 1.000 | +0.000 |
| Windows.Media.Ocr (en-US, pt-BR packs) | 32 | 1.000 | 1.000 | 1.000 | +0.000 |
| Florence-2 base | 32 | 0.897 | 1.000 | 1.000 | -0.103 |
| Florence-2 large | 4 | 1.000 | 1.000 | 1.000 | +0.000 |
