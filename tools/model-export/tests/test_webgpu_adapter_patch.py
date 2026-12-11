"""Development check against the exact ONNX Runtime WebGPU source."""

import os
from pathlib import Path
import subprocess
import unittest


SOURCE_REVISION = "2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff"
PATCH = (
    Path(__file__).resolve().parents[1]
    / "recipes"
    / "webgpu-ep-windows-x64"
    / "select-physical-adapter.patch"
)


class WebGpuAdapterPatchTests(unittest.TestCase):
    def test_adapter_selection_patch_applies_to_pinned_source(self):
        source = os.environ.get("SEEKY_ORT_WEBGPU_SOURCE")
        if not source:
            self.skipTest("requires an unmodified checkout of the pinned ORT source")

        revision = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=source, text=True
        ).strip()
        self.assertEqual(revision, SOURCE_REVISION)
        subprocess.run(
            ["git", "apply", "--check", "--whitespace=error", str(PATCH)],
            cwd=source,
            check=True,
        )


if __name__ == "__main__":
    unittest.main()
