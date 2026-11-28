"""Per-document needles for long reports (WP-1.4 C3, first sdc-v1 H6 review).

Every long report used to repeat one fixed needle sentence, so no
needle_in_haystack query could single out one report. Profiles may now ask for
``needle_mode: per_document``; the default ``shared`` keeps the committed
``sdc-smoke`` tree byte-identical.
"""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path
from types import SimpleNamespace

from support import PROFILES_DIR, SDC_ROOT, temporary_directory

from sdc_generator.compose import compose_work
from sdc_generator.errors import SdcError
from sdc_generator.profiles import load_profile

_TEMPLATES = SDC_ROOT / "sources" / "templates"


def _template(name: str) -> SimpleNamespace:
    data = json.loads((_TEMPLATES / f"{name}.json").read_text(encoding="utf-8"))
    return SimpleNamespace(template_id=name, source_item_id=name, data=data)


def _needles(work, needle: str) -> list[str]:
    """Blocks that are the template needle up to its code (the shared
    paragraph pool also mentions XT-4471, in other sentences)."""

    return [
        block.text
        for block in work.blocks
        if re.sub(r"\bXT-\d+\b", "XT-4471", block.text) == needle
    ]


class NeedleModeTests(unittest.TestCase):
    def test_per_document_needles_are_unique_per_report(self) -> None:
        for name in ("syn-long-report-en-v1", "syn-long-report-pt-v1"):
            template = _template(name)
            texts = set()
            for index in (7, 107, 207, 307):
                work = compose_work(template, index, "seed-v1", format_hint="txt", needle_mode="per_document")
                needles = _needles(work, template.data["needle"])
                self.assertEqual(len(needles), 1, name)
                texts.add(needles[0])
            self.assertEqual(len(texts), 4, name)

    def test_shared_mode_keeps_the_template_needle(self) -> None:
        template = _template("syn-long-report-en-v1")
        for index in (7, 107):
            work = compose_work(template, index, "seed-v1", format_hint="txt")
            self.assertEqual(_needles(work, template.data["needle"]), [template.data["needle"]])

    def test_profiles_choose_the_needle_mode(self) -> None:
        self.assertEqual(load_profile(PROFILES_DIR / "sdc-smoke.json").needle_mode, "shared")
        self.assertEqual(load_profile(PROFILES_DIR / "sdc-s.json").needle_mode, "per_document")
        self.assertEqual(load_profile(PROFILES_DIR / "sdc-m.json").needle_mode, "per_document")

    def test_unknown_needle_mode_is_rejected(self) -> None:
        value = json.loads((PROFILES_DIR / "sdc-s.json").read_text(encoding="utf-8"))
        value["needle_mode"] = "random"
        with temporary_directory() as directory:
            path = Path(directory) / "bad.json"
            path.write_text(json.dumps(value), encoding="utf-8")
            with self.assertRaises(SdcError):
                load_profile(path)


if __name__ == "__main__":
    unittest.main()
