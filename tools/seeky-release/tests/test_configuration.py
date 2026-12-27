"""The settings by which the installers are made (SPEC-0015 R1, R2, R3, R6, R20)."""

from __future__ import annotations

import json
import tomllib
import unittest

import support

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
