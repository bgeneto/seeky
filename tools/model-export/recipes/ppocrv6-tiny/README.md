# PP-OCRv6 tiny OCR pack recipe (ADR-0049)

The CPU OCR pack: PaddlePaddle PP-OCRv6 tiny detector + recognizer, Apache-2.0,
redistributed unmodified from the pinned Hugging Face revisions in `pack.json`.
`rec_dict.txt` is the recognizer's `character_dict` from its `inference.yml`,
one entry per line. No model weights are committed: `stage_pack` downloads the
two ONNX graphs and verifies their SHA-256 before staging.
