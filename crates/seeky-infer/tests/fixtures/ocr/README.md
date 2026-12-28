# OCR fixture pages (SPEC-0009-R9, WP-3.8)

Synthetic, redistributable page images for the `hw-tests` OCR parity and
determinism tests in `tests/ocr_models.rs`. No model weights live here.

| File | Content |
|---|---|
| `en-lines.png` | Three original English sentences, 1240 x 360, black on white |
| `pt-lines.png` | Three original Portuguese sentences with diacritics, same layout |
| `blank.png` | A blank 1240 x 360 page (no-text case) |
| `reference.json` | By model id, then by page: the ground truth, the RapidOCR screening output (`reference`, six lines per recognizer batch), and RapidOCR run one line per batch (`reference_line_by_line`) |

- **Text**: written for this fixture (no third-party text).
- **Font**: Libertinus Serif Regular, SIL Open Font License 1.1; only the
  rendered pixels are committed, never the font file.
- **Rendering**: Pillow 12, font size 40, lines at y = 50, 140, 230, x = 70.
- **Reference**: RapidOCR 3.10 on ONNX Runtime 1.22 (CPU, 4 threads), no angle
  classifier, with the settings of each pack's `model.json`. RapidOCR cuts and
  decodes lines as Seeky does. The package of the authors of SumoOCR was not
  used: it warps lines in another way, favors the space, and drops lines by
  another score, so its text would differ by design.
  - `ocr/ppocrv6-tiny`: det `2ba1506c` + rec `2612ab37`, the FP32 files that
    ship.
  - `ocr/sumoocr-tiny`: the published INT8 files of `docsumo/sumoOCR-tiny` at
    `09471fb1`, so the test also covers the conversion to the FP32 that ships.
- **Lines**: padding changes what the recognizer sees. The test asks for exactly
  `reference`, and for `reference_line_by_line` within one point of the CER. Run line by line, RapidOCR drops the final `.` of
  the second Portuguese line with PP-OCRv6 tiny. It pads that line to its own
  width; Seeky pads it to the next multiple of 32 pixels and reads the `.`.
  With SumoOCR both readings equal the truth.

To write the part of a model again, with the packages of
`tools/model-export/requirements-lock-cpu.txt`:

```powershell
$env:PYTHONPATH = "tools/model-export/src"
python -m seeky_model_export.ocr_reference `
    --manifest tools/model-export/recipes/<pack>/model.json `
    --det <det.onnx> --rec <rec.onnx> --fixtures crates/seeky-infer/tests/fixtures/ocr
```

Running the tests needs `SEEKY_ORT_LIB` and the debug-only `SEEKY_OCR_DIR`
pointing at the directory of one of these packs (`model.json`, det/rec ONNX,
the recognizer dictionary, LICENSE, NOTICE, parity file); the id in
`model.json` chooses the reference. The comparison of the processor with the
graphics card also needs `SEEKY_WEBGPU_LIB`.
