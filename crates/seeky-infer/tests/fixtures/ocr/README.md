# OCR fixture pages (SPEC-0009-R9, WP-3.8)

Synthetic, redistributable page images for the `hw-tests` OCR parity and
determinism tests in `tests/ocr_ppocrv6.rs`. No model weights live here.

| File | Content |
|---|---|
| `en-lines.png` | Three original English sentences, 1240 x 360, black on white |
| `pt-lines.png` | Three original Portuguese sentences with diacritics, same layout |
| `blank.png` | A blank 1240 x 360 page (no-text case) |
| `reference.json` | Per page: the ground truth, the RapidOCR screening output (`reference`, six lines per recognizer batch), and RapidOCR run one line per batch (`reference_line_by_line`) |

- **Text**: written for this fixture (no third-party text).
- **Font**: Libertinus Serif Regular, SIL Open Font License 1.1; only the
  rendered pixels are committed, never the font file.
- **Rendering**: Pillow 12, font size 40, lines at y = 50, 140, 230, x = 70.
- **Reference**: RapidOCR 3.10 on ONNX Runtime 1.22 (CPU, 4 threads) with the
  WP-2.11 screening recipe (`tools/model-export` `ocr_run._new_engine`:
  PP-OCRv6 tiny det `2ba1506c` + rec `2612ab37`, the vendor `inference.yml`
  normalization and DB post-processing, no angle classifier). On these clean
  pages the screening output equals the ground truth. Batching pads every
  line to the widest line of its batch, which changes the recognizer's input:
  run line by line, RapidOCR drops the final `.` of the second Portuguese
  line. Seeky recognizes each line on its own, so it matches
  `reference_line_by_line` exactly.

Running the tests needs `SEEKY_ORT_LIB` and the debug-only `SEEKY_OCR_DIR`
pointing at a PP-OCRv6 tiny `model.json` directory (det/rec ONNX, the
recognizer dictionary, LICENSE, NOTICE, parity file).
