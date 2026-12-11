"""Development checks for the Linux WebGPU adapter-aware pack patch."""

import os
from pathlib import Path
import re
import subprocess
import unittest


SOURCE_REVISION = "2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff"
# The WSL build source is a re-import of the pinned tree with this local
# commit; the patched files are byte-identical to the upstream revision.
REIMPORT_REVISION = "b24b479d54e2b5a52b225311f4593e03d956c9ed"
RECIPE = Path(__file__).resolve().parents[1] / "recipes" / "webgpu-ep-linux-x64"
WINDOWS_RECIPE = Path(__file__).resolve().parents[1] / "recipes" / "webgpu-ep-windows-x64"
ENGINE = (
    Path(__file__).resolve().parents[3]
    / "crates"
    / "seeky-infer"
    / "src"
    / "webgpu_adapter"
)

C_STRUCT_FIELDS = [
    "abi_version",
    "vendor_id",
    "device_id",
    "is_discrete",
    "is_software",
    "identity_kind",
    "reserved",
    "luid",
    "device_uuid",
    "driver_uuid",
    "name",
    "driver_version",
]


def patch_text() -> str:
    return (RECIPE / "select-vulkan-adapter.patch").read_text(encoding="utf-8")


def c_struct_fields(text: str, start: str, end: str) -> list[str]:
    body = text.split(start, 1)[1].split(end, 1)[0]
    return re.findall(
        r"^\+?\s*[A-Za-z_][A-Za-z0-9_]*\s+(?:\*\s*)?([a-z_][a-z0-9_]*)"
        r"(?:\[\s*[0-9]+\s*\])?\s*;",
        body,
        re.MULTILINE,
    )


def rust_struct_fields(text: str, start: str, end: str) -> list[str]:
    body = text.split(start, 1)[1].split(end, 1)[0]
    return re.findall(r"^\s*(?:pub\s+)?([a-z_][a-z0-9_]*)\s*:", body, re.MULTILINE)


class LinuxAdapterPatchTests(unittest.TestCase):
    def test_linux_adapter_patch_applies_to_pinned_source(self):
        source = os.environ.get("SEEKY_ORT_WEBGPU_SOURCE")
        if not source:
            self.skipTest("requires an unmodified checkout of the pinned ORT source")

        revision = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=source, text=True
        ).strip()
        self.assertIn(revision, (SOURCE_REVISION, REIMPORT_REVISION))
        subprocess.run(
            [
                "git",
                "apply",
                "--check",
                "--whitespace=error",
                str(RECIPE / "select-vulkan-adapter.patch"),
            ],
            cwd=source,
            check=True,
        )

    def test_linux_adapter_patch_names_the_runtime_identity(self):
        patch = patch_text()
        self.assertIn("SeekyWebGpuEnumerateAdaptersV1;", patch)
        self.assertIn("RequestAdapterOptionsVulkanUUIDs", patch)
        self.assertIn("AdapterPropertiesVulkanUUIDs", patch)
        self.assertIn(
            '"ep.webgpuexecutionprovider.seekyAdapterUuid"', patch
        )
        self.assertIn(
            '"ep.webgpuexecutionprovider.seekyAdapterDriverUuid"', patch
        )
        self.assertIn("EnumerateBundledDawnAdapters", patch)
        self.assertIn("entry.identity_kind = 2;", patch)
        self.assertNotIn(
            "SeekyWebGpuEnumerateAdaptersV1",
            (WINDOWS_RECIPE / "select-physical-adapter.patch").read_text(
                encoding="utf-8"
            ),
        )

    def test_webgpu_adapter_export_abi_is_versioned(self):
        patch = patch_text()
        self.assertIn("#define SEEKY_WEBGPU_ADAPTER_ABI_VERSION 1u", patch)
        self.assertIn("static_assert(sizeof(SeekyWebGpuAdapterV1) == 376", patch)
        for offset in ("luid) == 16", "device_uuid) == 24", "driver_uuid) == 40",
                       "name) == 56", "driver_version) == 312"):
            self.assertIn(f"offsetof(SeekyWebGpuAdapterV1, {offset}", patch)
        engine = (ENGINE / "linux_adapters.rs").read_text(encoding="utf-8")
        self.assertIn("const ABI_VERSION: u32 = 1;", engine)
        self.assertIn("const IDENTITY_VULKAN_UUID: u8 = 2;", engine)
        self.assertIn("size_of::<SeekyWebGpuAdapterV1>() == 376", engine)
        self.assertIn("offset_of!(SeekyWebGpuAdapterV1, driver_version) == 312", engine)

        patch_fields = c_struct_fields(
            patch, "struct SeekyWebGpuAdapterV1 {", "};"
        )
        engine_fields = rust_struct_fields(
            engine, "struct SeekyWebGpuAdapterV1 {", "}"
        )
        self.assertEqual(patch_fields, C_STRUCT_FIELDS)
        self.assertEqual(engine_fields, C_STRUCT_FIELDS)

    def test_linux_adapter_export_source_matches_the_frozen_abi(self):
        patch = patch_text()
        export = patch.split(
            "extern \"C\" size_t SeekyWebGpuEnumerateAdaptersV1", 1
        )[1]
        self.assertIn("EnumerateBundledDawnAdapters(instance.Get(), options)", export)
        self.assertIn("out[count] = entry;", export)
        self.assertIn("if (out != nullptr && count < capacity)", export)
        self.assertIn("++count;", export)
        self.assertIn("return count;", export)

    def test_linux_adapter_export_returns_the_runtime_adapters(self):
        library = os.environ.get("SEEKY_WEBGPU_LIB")
        if not library:
            self.skipTest("requires SEEKY_WEBGPU_LIB pointing at the built pack")

        import ctypes

        class Adapter(ctypes.Structure):
            _fields_ = [
                ("abi_version", ctypes.c_uint32),
                ("vendor_id", ctypes.c_uint32),
                ("device_id", ctypes.c_uint32),
                ("is_discrete", ctypes.c_uint8),
                ("is_software", ctypes.c_uint8),
                ("identity_kind", ctypes.c_uint8),
                ("reserved", ctypes.c_uint8),
                ("luid", ctypes.c_uint64),
                ("device_uuid", ctypes.c_uint8 * 16),
                ("driver_uuid", ctypes.c_uint8 * 16),
                ("name", ctypes.c_char * 256),
                ("driver_version", ctypes.c_char * 64),
            ]

        plugin = ctypes.CDLL(library)
        enumerate_adapters = plugin.SeekyWebGpuEnumerateAdaptersV1
        enumerate_adapters.argtypes = [ctypes.POINTER(Adapter), ctypes.c_size_t]
        enumerate_adapters.restype = ctypes.c_size_t

        count = enumerate_adapters(None, 0)
        self.assertGreater(count, 0, "the runtime export returns at least one adapter")
        entries = (Adapter * count)()
        filled = enumerate_adapters(entries, count)
        self.assertEqual(filled, count)
        self.assertEqual(ctypes.sizeof(Adapter), 376)
        for entry in entries:
            self.assertEqual(entry.abi_version, 1)
            self.assertEqual(entry.identity_kind, 2)
            self.assertTrue(entry.name, "every entry has a public name")
            device_uuid = list(entry.device_uuid)
            driver_uuid = list(entry.driver_uuid)
            self.assertEqual(len(device_uuid), 16)
            self.assertEqual(len(driver_uuid), 16)
            if entry.is_software:
                # WSL2 lavapipe: software adapters are filtered by the engine.
                self.assertEqual(entry.is_software, 1)
            else:
                self.assertNotEqual(device_uuid, [0] * 16)
                self.assertNotEqual(driver_uuid, [0] * 16)


if __name__ == "__main__":
    unittest.main()
