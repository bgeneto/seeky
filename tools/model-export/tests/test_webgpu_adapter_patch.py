"""Development check against the exact ONNX Runtime WebGPU source."""

import os
from pathlib import Path
import re
import subprocess
import unittest


SOURCE_REVISION = "2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff"
RECIPE = (
    Path(__file__).resolve().parents[1]
    / "recipes"
    / "webgpu-ep-windows-x64"
)


class WebGpuAdapterPatchTests(unittest.TestCase):
    def test_capability_revision_matches_the_engine_and_patch(self):
        patch = (RECIPE / "select-physical-adapter.patch").read_text(encoding="utf-8")
        self.assertIn(
            'ep_metadata->Add(kSeekyAdapterSelectionCapability, "2")', patch
        )
        engine = (
            Path(__file__).resolve().parents[3]
            / "crates"
            / "seeky-infer"
            / "src"
            / "webgpu_adapter"
            / "windows_adapters.rs"
        ).read_text(encoding="utf-8")
        self.assertIn('c"2"', engine)

    def test_explicit_adapter_option_uses_the_ort_plugin_config_prefix(self):
        patch = (RECIPE / "select-physical-adapter.patch").read_text(encoding="utf-8")
        option = re.search(r'kSeekySelectEpAdapter\s*=\s*"([^"]+)"', patch)
        self.assertIsNotNone(option)
        self.assertEqual(option.group(1), "ep.webgpuexecutionprovider.seekyUseEpAdapter")

    def test_adapter_selection_patch_applies_to_pinned_source(self):
        source = os.environ.get("SEEKY_ORT_WEBGPU_SOURCE")
        if not source:
            self.skipTest("requires an unmodified checkout of the pinned ORT source")

        revision = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=source, text=True
        ).strip()
        self.assertEqual(revision, SOURCE_REVISION)
        subprocess.run(
            [
                "git", "apply", "--check", "--whitespace=error",
                str(RECIPE / "select-physical-adapter.patch"),
                str(RECIPE / "use-pinned-dxc.patch"),
            ],
            cwd=source,
            check=True,
        )


if __name__ == "__main__":
    unittest.main()
