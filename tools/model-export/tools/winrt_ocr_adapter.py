"""Windows.Media.Ocr transcription helper for the WP-2.11 Stage A screen.

`Windows.Media.Ocr` is recorded as an OCR candidate in
`docs/benchmarks/candidates.md` section 5 (an OS component: no engine to ship and
no model download). It has no Python binding in the bake-off environment, so the
screening driver (`seeky_model_export.ocr_screen`) calls this script as a
subprocess with an interpreter that has the `winsdk` projection installed
(`tools/model-export/requirements-winrt.txt`).

Usage:

    python winrt_ocr_adapter.py <image> <language-tag>

The page text is written to stdout as UTF-8. Exit status 2 means the arguments
are wrong; any other non-zero status means the OS OCR call failed.

Not shipped and not part of the product runtime: Windows-only screening tooling.
Licence: MIT (this file); `winsdk` is MIT (see requirements-winrt.txt).
"""

from __future__ import annotations

import asyncio
import sys
from pathlib import Path

# The language packs an OCR engine was actually found for, reported on failure so
# a missing pack reads as a configuration problem instead of a model failure.
LANGUAGE_TAGS = {"en": "en-US", "pt": "pt-BR"}


async def transcribe(image: Path, language_tag: str) -> str:
    from winsdk.windows.globalization import Language
    from winsdk.windows.graphics.imaging import BitmapDecoder
    from winsdk.windows.media.ocr import OcrEngine
    from winsdk.windows.storage import FileAccessMode, StorageFile

    engine = OcrEngine.try_create_from_language(Language(language_tag))
    if engine is None:
        available = sorted(
            item.language_tag for item in OcrEngine.available_recognizer_languages
        )
        raise SystemExit(
            f"no Windows.Media.Ocr engine for {language_tag}; available: {', '.join(available)}"
        )
    file = await StorageFile.get_file_from_path_async(str(image))
    stream = await file.open_async(FileAccessMode.READ)
    decoder = await BitmapDecoder.create_async(stream)
    bitmap = await decoder.get_software_bitmap_async()
    result = await engine.recognize_async(bitmap)
    return "\n".join(line.text for line in result.lines)


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print("usage: winrt_ocr_adapter.py <image> <language-tag>", file=sys.stderr)
        return 2
    try:
        text = asyncio.run(transcribe(Path(argv[1]), argv[2]))
    except ImportError as error:
        print(
            "winsdk is missing from this interpreter; install "
            "tools/model-export/requirements-winrt.txt (MIT)",
            file=sys.stderr,
        )
        return 1
    except SystemExit as error:
        print(str(error), file=sys.stderr)
        return 1
    sys.stdout.buffer.write(text.encode("utf-8"))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
