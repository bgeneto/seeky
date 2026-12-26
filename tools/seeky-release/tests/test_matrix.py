"""Installer matrix, bundle configuration, and payload tests (SPEC-0015 R1-R6).

The configuration assertions read the real `apps/desktop/src-tauri` tree; the
artifact assertions use the synthetic build outputs of `support.py`.
"""

from __future__ import annotations

import json
import tempfile
import tomllib
import unittest
from pathlib import Path

import support

M = support.release
SRC_TAURI = support.REPO_ROOT / "apps" / "desktop" / "src-tauri"


def _config(name: str) -> dict:
    return json.loads((SRC_TAURI / name).read_text(encoding="utf-8"))


def _setting_names(node: object) -> set[str]:
    """The names of the settings in `node`, at any depth."""

    if isinstance(node, dict):
        return set(node).union(*map(_setting_names, node.values()))
    return set().union(*map(_setting_names, node)) if isinstance(node, list) else set()


class BundleConfigurationTest(unittest.TestCase):
    def test_bundle_targets_are_explicit_per_platform(self) -> None:
        """R1, R20: no host-dependent `all`; each platform names its formats."""

        base = _config("tauri.conf.json")
        self.assertNotEqual(base["bundle"].get("targets"), "all")
        windows = _config("tauri.windows.conf.json")["bundle"]["targets"]
        macos = _config("tauri.macos.conf.json")["bundle"]["targets"]
        linux = _config("tauri.linux.conf.json")["bundle"]["targets"]
        self.assertEqual(windows, ["msi", "nsis"])
        self.assertEqual(macos, ["dmg"])
        self.assertEqual(linux, ["appimage", "deb", "rpm"])
        # Every platform file is explicit; the base fallback bundles nothing,
        # so an unlisted host cannot produce an extra shipping format.
        self.assertEqual(base["bundle"]["targets"], [])

    def test_bundle_resources_list_only_shipping_files(self) -> None:
        """R2: only the packaged PDFium directory and its notice ship."""

        bundle = _config("tauri.conf.json")["bundle"]
        self.assertEqual(bundle["resources"], ["resources/pdfium"])
        self.assertTrue(bundle["active"])
        self.assertEqual(_config("tauri.conf.json")["identifier"], "ai.seeky.desktop")
        for resource in bundle["resources"]:
            lowered = resource.lower()
            for forbidden in ("model", "openvino", "ir/", "corpus", "tools/", ".onnx", ".bin"):
                self.assertNotIn(forbidden, lowered)
        notice = SRC_TAURI / "resources" / "pdfium" / "NOTICE.txt"
        self.assertTrue(notice.is_file(), "the PDFium notice must ship")

    def test_no_updater_plugin_or_endpoint(self) -> None:
        """R20: 1.0 has no updater plugin, endpoint, or update artifact."""

        base = _config("tauri.conf.json")
        self.assertNotIn("updater", json.dumps(base.get("plugins", {})))
        self.assertFalse(base["bundle"].get("createUpdaterArtifacts", False))
        for name in (
            "tauri.conf.json",
            "tauri.windows.conf.json",
            "tauri.macos.conf.json",
            "tauri.linux.conf.json",
        ):
            text = (SRC_TAURI / name).read_text(encoding="utf-8")
            self.assertNotIn("endpoints", text)
            self.assertNotIn("pubkey", text)

    def test_installer_has_no_download_step(self) -> None:
        """R3: the Windows bundler skips WebView2 instead of downloading it."""

        windows = _config("tauri.windows.conf.json")["bundle"]["windows"]
        self.assertEqual(windows["webviewInstallMode"], {"type": "skip"})
        self.assertEqual(windows["nsis"]["installMode"], "currentUser")

        # A script, a hook, or a template of an installer runs at the installation, and no file
        # of the installer shows it. Whoever adds a setting looks here at whether something of
        # it runs then.
        names = set()
        for path in SRC_TAURI.glob("tauri*.json"):
            names |= _setting_names(_config(path.name).get("bundle", {}))
        expected = "active category copyright deb depends icon installMode linux macOS"
        expected += " minimumSystemVersion nsis publisher resources rpm shortDescription"
        expected += " targets type webviewInstallMode windows"
        self.assertEqual(names, set(expected.split()))

    def test_release_record_declares_minimum_os_and_runtime_deps(self) -> None:
        """R6: the matrix is the only source of minimum OS and runtime deps."""

        expected = {
            ("windows", "x86_64"): ("10.0.17763", ["webview2-evergreen"]),
            ("macos", "aarch64"): ("12.0", []),
            ("macos", "x86_64"): ("12.0", []),
            ("linux", "x86_64"): ("ubuntu-24.04", ["libwebkit2gtk-4.1-0", "libgtk-3-0"]),
        }
        with tempfile.TemporaryDirectory(prefix="seeky-matrix-") as tmp:
            fixture = support.build_fixture(Path(tmp) / "tree")
            record = M.build_record(
                version=support.VERSION,
                channel="stable",
                commit=support.COMMIT,
                notes={
                    "en": {"file": "notes.en.md", "sha256": "0" * 64},
                    "pt": {"file": "notes.pt.md", "sha256": "0" * 64},
                },
                notices={"file": "notices.md", "sha256": "0" * 64},
                checklist={"file": "checklist.json", "sha256": "0" * 64},
                builds=_builds(fixture),
                asset_trust=_asset_trust(),
                artifacts=_artifacts(fixture),
                signatures=_signatures(),
            )
        for artifact in record["artifacts"]:
            minimum_os, runtime_deps = expected[(artifact["os"], artifact["arch"])]
            self.assertEqual(artifact["minimum_os"], minimum_os)
            self.assertEqual(artifact["runtime_deps"], runtime_deps)

    def test_macos_artifacts_declare_no_separate_webview_runtime(self) -> None:
        """R6: WKWebView ships with macOS, so macOS lists no runtime dependency."""

        config = _config("tauri.macos.conf.json")["bundle"]["macOS"]
        self.assertEqual(config["minimumSystemVersion"], "12.0")
        with tempfile.TemporaryDirectory(prefix="seeky-macos-") as tmp:
            fixture = support.build_fixture(Path(tmp) / "tree")
            artifacts = [a for a in _artifacts(fixture) if a["os"] == "macos"]
        self.assertEqual(len(artifacts), 2)
        for artifact in artifacts:
            self.assertEqual(artifact["runtime_deps"], [])

    def test_deb_declares_webkit_and_gtk_dependencies(self) -> None:
        """R6: the .deb dependency list is the matrix runtime dependency list."""

        deb = _config("tauri.linux.conf.json")["bundle"]["linux"]["deb"]
        self.assertEqual(deb["depends"], ["libwebkit2gtk-4.1-0", "libgtk-3-0"])

    def test_rpm_declares_webkit_and_gtk_dependencies(self) -> None:
        """R6: the .rpm Requires list is the matrix runtime dependency list."""

        rpm = _config("tauri.linux.conf.json")["bundle"]["linux"]["rpm"]
        self.assertEqual(rpm["depends"], ["webkit2gtk4.1", "gtk3"])

    def test_shipped_build_has_no_test_or_challenger_features(self) -> None:
        """R2: no test-only or challenger feature ships enabled by default."""

        manifest = tomllib.loads(
            (SRC_TAURI / "Cargo.toml").read_text(encoding="utf-8")
        )
        features = manifest.get("features", {})
        self.assertEqual(sorted(features), ["hw-tests"])
        self.assertNotIn("default", features)
        self.assertFalse(manifest["package"].get("publish", True))
        for name in ("fst", "tantivy", "openvino"):
            self.assertNotIn(name, manifest.get("dependencies", {}))

        # What the shell turns on in the crates of the engine, and they in each other.
        turned_on = set()
        crates = [SRC_TAURI]
        for folder in crates:
            manifest = tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf-8"))
            self.assertFalse(manifest["features"].get("default"), folder.name)
            tables = [manifest, *manifest.get("target", {}).values()]
            for name, crate in (item for table in tables for item in table["dependencies"].items()):
                if "path" in crate:
                    turned_on.update((name, feature) for feature in crate.get("features", []))
                    path = (folder / crate["path"]).resolve()
                    crates.extend([path] if path not in crates else [])
        self.assertIn("seeky-core", [folder.name for folder in crates])
        self.assertEqual(turned_on, {("seeky-provision", "http")})


class ArtifactMatrixTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="seeky-matrix-")
        self.addCleanup(self._tmp.cleanup)
        self.fixture = support.build_fixture(Path(self._tmp.name) / "tree")
        self.config = M.load_config(support.TOOL_DIR / "release.config.json")

    def test_release_artifacts_match_the_matrix(self) -> None:
        """R1: exactly one artifact per (OS, architecture, format) of section 4.1."""

        artifacts = M.collect_artifacts(self.fixture.artifacts, support.VERSION, self.config)
        found = {(a["os"], a["arch"], a["format"]) for a in artifacts}
        expected = {
            ("windows", "x86_64", "msi"),
            ("windows", "x86_64", "nsis"),
            ("macos", "aarch64", "dmg"),
            ("macos", "x86_64", "dmg"),
            ("linux", "x86_64", "appimage"),
            ("linux", "x86_64", "deb"),
            ("linux", "x86_64", "rpm"),
        }
        self.assertEqual(found, expected)
        self.assertEqual(len(artifacts), len(expected))

    def test_an_extra_shipping_format_is_refused(self) -> None:
        """R1: a format outside the matrix never reaches the record."""

        (self.fixture.artifacts / "windows-x86_64" / "msix").mkdir()
        (self.fixture.artifacts / "windows-x86_64" / "msix" / "Seeky_1.0.0_x64.msix").write_bytes(
            b"msix"
        )
        with self.assertRaises(M.ReleaseError) as caught:
            M.collect_artifacts(self.fixture.artifacts, support.VERSION, self.config)
        self.assertEqual(caught.exception.code, M.PROVENANCE_INCOMPLETE)

    def test_a_missing_build_output_is_refused(self) -> None:
        """R1, R10: every build of the matrix must produce its artifacts."""

        import shutil

        shutil.rmtree(self.fixture.artifacts / "macos-aarch64")
        with self.assertRaises(M.ReleaseError) as caught:
            M.collect_artifacts(self.fixture.artifacts, support.VERSION, self.config)
        self.assertEqual(caught.exception.code, M.ARTIFACT_MISSING)


def _builds(fixture: support.Fixture) -> list[dict]:
    config_hash = M.sha256_bytes(M.canonical_json_bytes(support.SNAPSHOT))
    return M.load_builds(fixture.input("builds.json"), config_hash)


def _asset_trust() -> dict:
    return {
        "channel": "stable",
        "manifest_id": "stable-2026.12.01",
        "signing_key_id": "k1",
        "trusted_keys": {"k1": support.TRUSTED_KEY},
        "trusted_keys_sha256": "1" * 64,
        "minimum_app_version": "0.9.0",
    }


def _artifacts(fixture: support.Fixture) -> list[dict]:
    config = M.load_config(support.TOOL_DIR / "release.config.json")
    return M.collect_artifacts(fixture.artifacts, support.VERSION, config)


def _signatures() -> dict:
    config = M.load_config(support.TOOL_DIR / "release.config.json")
    artifacts = []
    for target in M.MATRIX:
        for fmt in target.formats:
            artifacts.append({"build": target.id, "format": fmt, "file": f"{target.id}.{fmt}"})
    blocks, _, _ = M.load_signatures(
        {
            "schema": 1,
            "release_date": "2026-11-29",
            "default": {"state": "unsigned", "reason": "fixture"},
        },
        artifacts=artifacts,
        config=config,
    )
    return blocks


if __name__ == "__main__":
    unittest.main()
