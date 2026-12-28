# SumoOCR tiny OCR pack recipe (ADR-0130)

The CPU OCR pack: the text detector and recognizer of Docsumo's SumoOCR tiny,
Apache-2.0, both derived from PP-OCRv6 tiny (PaddlePaddle).

**Source:** `docsumo/sumoOCR-tiny` on Hugging Face at
`09471fb1612668491f9904a14e0407e76d7aaae8`: `sumoocr/models/det.onnx` and
`rec.onnx` (INT8). `LICENSE` is the file of the source, unchanged; `rec_dict.txt`
is `rec.classes.json` without its blank (first) and space (last), one character
per line; `model.json` holds the settings the comparison measured.

**Our change:** the published files are slower than their FP32 form, so
`dequantize_published` removes the quantization steps and stores the weights as
FP32. No model weights are committed: `stage_pack` downloads the two graphs,
checks their SHA-256, converts them, and checks the result against the manifest.

**Command** (Python 3.11 with `requirements-stage.txt`), for a manifest that
names this asset:

```powershell
$env:PYTHONPATH = "tools/model-export/src"
python -m seeky_model_export.stage_pack --manifest <manifest.json> `
    --recipes tools/model-export/recipes --out <staging dir>
```

**Versions:** onnx 1.19.1, protobuf 7.36.2, numpy 2.3.5. The measured files
were made with onnx 1.24.0 and have the same bytes.

| Built file | Bytes | SHA-256 |
|---|---:|---|
| `det.onnx` | 1,787,145 | `ae50405091b864e77c702fe1586e5d3f8fb128edd1f042a7d661dd9a9a794863` |
| `rec.onnx` | 2,461,710 | `a85f22a4c79ba05ebd8bdc8aca797812765f64d6eafeac547ac7db10faeefada` |
