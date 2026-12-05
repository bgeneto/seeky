"""Tests for the release-triggered landing-page renderer.

Run from the repository root:
    python -m unittest discover -s tools/site-release/tests
"""

from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

TOOL_ROOT = Path(__file__).resolve().parents[1]
REPO_ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(TOOL_ROOT))

import site_release  # noqa: E402

INDEX_TEMPLATE = """<!doctype html>
<html>
  <head>
    <script type="application/ld+json">
      {
        "@context": "https://schema.org",
        "operatingSystem": "Windows 10, Windows 11",
        "downloadUrl": "https://example.invalid/old.exe",
        "softwareVersion": "0.0.0"
      }
    </script>
  </head>
  <body>
    <p>Download Seeky and add your first folder.</p>
    <p class="download-version">
      <!-- release:version:start -->v0.0.0 <span aria-hidden="true">·</span> released January 1, 2000<!-- release:version:end -->
    </p>
    <div class="download-actions">
      <!-- release:actions:start -->
      old
      <!-- release:actions:end -->
    </div>
  </body>
</html>
"""

SITEMAP_TEMPLATE = """<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <url>
    <loc>https://example.invalid/</loc>
    <lastmod>2000-01-01</lastmod>
  </url>
</urlset>
"""


def release_payload(
    version: str = "0.7.2",
    *,
    tag: str | None = None,
    date: str = "2026-12-21T12:00:00Z",
    include_linux: bool = False,
    include_rpm: bool = False,
    include_checksums: bool = True,
    draft: bool = False,
    prerelease: bool = False,
    omit: tuple[str, ...] = (),
    rename: dict[str, str] | None = None,
) -> dict[str, Any]:
    tag = tag or f"v{version}"
    base = f"https://github.com/bgeneto/seeky/releases/download/{tag}"
    names = {
        "setup": f"Seeky_{version}_x64-setup.exe",
        "msi": f"Seeky_{version}_x64_en-US.msi",
        "checksums": "SHA256SUMS.txt",
        "appimage": f"Seeky_{version}_amd64.AppImage",
        "deb": f"Seeky_{version}_amd64.deb",
        "rpm": f"Seeky-{version}-1.x86_64.rpm",
    }
    sizes = {
        "setup": 10_300_000,
        "msi": 14_300_000,
        "checksums": 184,
        "appimage": 150_000_000,
        "deb": 90_000_000,
        "rpm": 14_800_000,
    }
    chosen = ["setup", "msi"]
    if include_checksums:
        chosen.append("checksums")
    if include_linux:
        chosen.extend(["appimage", "deb"])
    if include_rpm:
        chosen.append("rpm")
    chosen = [key for key in chosen if key not in omit]
    rename = rename or {}
    assets = [
        {
            "name": rename.get(key, names[key]),
            "size": sizes[key],
            "browser_download_url": f"{base}/{rename.get(key, names[key])}",
        }
        for key in chosen
    ]
    return {
        "tag_name": tag,
        "draft": draft,
        "prerelease": prerelease,
        "published_at": date,
        "html_url": f"https://github.com/bgeneto/seeky/releases/tag/{tag}",
        "assets": assets,
    }


class SiteReleaseTests(unittest.TestCase):
    def setUp(self) -> None:
        self._temp = tempfile.TemporaryDirectory()
        self.root = Path(self._temp.name)
        (self.root / "site").mkdir()
        (self.root / "site" / "index.html").write_text(
            INDEX_TEMPLATE, encoding="utf-8"
        )
        (self.root / "site" / "sitemap.xml").write_text(
            SITEMAP_TEMPLATE, encoding="utf-8"
        )

    def tearDown(self) -> None:
        self._temp.cleanup()

    def read(self, name: str) -> str:
        return (self.root / "site" / name).read_text(encoding="utf-8")

    def run_tool(
        self, payload: Any, *extra: str
    ) -> tuple[int, str, str]:
        path = self.root / "release.json"
        path.write_text(json.dumps(payload), encoding="utf-8")
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = site_release.main(
                [
                    "update",
                    "--release",
                    str(path),
                    "--root",
                    str(self.root),
                    *extra,
                ]
            )
        return code, out.getvalue(), err.getvalue()

    def snapshot(self) -> tuple[str, str]:
        return self.read("index.html"), self.read("sitemap.xml")

    def test_windows_only_release_updates_version_links_sizes_and_date(self) -> None:
        code, out, err = self.run_tool(release_payload())
        self.assertEqual(code, 0, err)
        self.assertIn(f"updated site for v0.7.2", out)
        index = self.read("index.html")
        sitemap = self.read("sitemap.xml")
        self.assertIn('"softwareVersion": "0.7.2"', index)
        self.assertIn(
            '"downloadUrl": "https://github.com/bgeneto/seeky/releases/download/v0.7.2/Seeky_0.7.2_x64-setup.exe"',
            index,
        )
        self.assertIn('"operatingSystem": "Windows 10, Windows 11"', index)
        self.assertIn(
            "v0.7.2 <span aria-hidden=\"true\">·</span> released December 21, 2026",
            index,
        )
        self.assertIn("Seeky_0.7.2_x64-setup.exe · 10.3 MB", index)
        self.assertIn("Seeky_0.7.2_x64_en-US.msi · 14.3 MB", index)
        self.assertIn(
            "https://github.com/bgeneto/seeky/releases/download/v0.7.2/SHA256SUMS.txt",
            index,
        )
        self.assertIn(
            "https://github.com/bgeneto/seeky/releases/tag/v0.7.2", index
        )
        self.assertNotIn("Linux AppImage", index)
        self.assertNotIn("Debian package", index)
        self.assertIn("<lastmod>2026-12-21</lastmod>", sitemap)
        self.assertNotIn("<lastmod>2000-01-01</lastmod>", sitemap)

    def test_windows_and_linux_release_adds_linux_buttons(self) -> None:
        code, out, err = self.run_tool(
            release_payload(include_linux=True, include_rpm=True)
        )
        self.assertEqual(code, 0, err)
        index = self.read("index.html")
        self.assertIn("Linux AppImage", index)
        self.assertIn("Debian package", index)
        self.assertIn("RPM package", index)
        self.assertIn("Seeky_0.7.2_amd64.AppImage · 150.0 MB", index)
        self.assertIn("Seeky_0.7.2_amd64.deb · 90.0 MB", index)
        self.assertIn("Seeky-0.7.2-1.x86_64.rpm · 14.8 MB", index)
        self.assertIn(
            '"operatingSystem": "Windows 10, Windows 11, Linux"', index
        )
        self.assertIn(
            "Linux: run the AppImage directly, or install the .deb or .rpm",
            index,
        )

    def test_linux_release_without_rpm_keeps_two_buttons(self) -> None:
        code, out, err = self.run_tool(release_payload(include_linux=True))
        self.assertEqual(code, 0, err)
        index = self.read("index.html")
        self.assertIn("Linux AppImage", index)
        self.assertIn("Debian package", index)
        self.assertNotIn("RPM package", index)
        self.assertNotIn("x86_64.rpm", index)

    def test_missing_windows_asset_fails_closed(self) -> None:
        before = self.snapshot()
        code, out, err = self.run_tool(release_payload(omit=("msi",)))
        self.assertEqual(code, 1)
        self.assertIn("E_ASSET", err)
        self.assertEqual(before, self.snapshot())

    def test_partial_linux_assets_fail_closed(self) -> None:
        before = self.snapshot()
        code, out, err = self.run_tool(
            release_payload(include_linux=True, omit=("deb",))
        )
        self.assertEqual(code, 1)
        self.assertIn("E_ASSET", err)
        self.assertEqual(before, self.snapshot())

    def test_prerelease_and_draft_are_skipped(self) -> None:
        for payload in (
            release_payload(prerelease=True),
            release_payload(draft=True),
        ):
            before = self.snapshot()
            code, out, err = self.run_tool(payload)
            self.assertEqual(code, 0, err)
            self.assertIn("skipped", out)
            self.assertEqual(before, self.snapshot())

    def test_asset_release_is_skipped(self) -> None:
        before = self.snapshot()
        code, out, err = self.run_tool(
            release_payload(tag="assets-stable-2026.12.01")
        )
        self.assertEqual(code, 0, err)
        self.assertIn("skipped asset release", out)
        self.assertEqual(before, self.snapshot())

    def test_malformed_tag_is_rejected(self) -> None:
        before = self.snapshot()
        code, out, err = self.run_tool(release_payload(tag="v0.7"))
        self.assertEqual(code, 1)
        self.assertIn("E_TAG", err)
        self.assertEqual(before, self.snapshot())

    def test_asset_names_must_match_the_release_version(self) -> None:
        before = self.snapshot()
        code, out, err = self.run_tool(
            release_payload(
                rename={"setup": "Seeky_0.7.1_x64-setup.exe"}
            )
        )
        self.assertEqual(code, 1)
        self.assertIn("E_ASSET", err)
        self.assertEqual(before, self.snapshot())

    def test_rpm_name_must_match_the_release(self) -> None:
        before = self.snapshot()
        code, out, err = self.run_tool(
            release_payload(
                include_linux=True,
                include_rpm=True,
                rename={"rpm": "Seeky-0.7.2-2.x86_64.rpm"},
            )
        )
        self.assertEqual(code, 1)
        self.assertIn("E_ASSET", err)
        self.assertEqual(before, self.snapshot())

    def test_malformed_release_json_is_typed_and_panic_free(self) -> None:
        (self.root / "release.json").write_text("{", encoding="utf-8")
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = site_release.main(
                [
                    "update",
                    "--release",
                    str(self.root / "release.json"),
                    "--root",
                    str(self.root),
                ]
            )
        self.assertEqual(code, 3)
        self.assertIn("E_INPUT", err.getvalue())
        self.assertNotIn("Traceback", err.getvalue())

    def test_idempotent_update_reports_no_change(self) -> None:
        payload = release_payload()
        first, _, first_err = self.run_tool(payload)
        self.assertEqual(first, 0, first_err)
        after_first = self.snapshot()
        second, out, second_err = self.run_tool(payload)
        self.assertEqual(second, 0, second_err)
        self.assertIn("already current for v0.7.2", out)
        self.assertEqual(after_first, self.snapshot())

    def test_check_mode_reports_out_of_date_without_writing(self) -> None:
        before = self.snapshot()
        code, out, err = self.run_tool(release_payload(), "--check")
        self.assertEqual(code, 1)
        self.assertIn("E_TEMPLATE", err)
        self.assertEqual(before, self.snapshot())

        self.assertEqual(self.run_tool(release_payload())[0], 0)
        code, out, err = self.run_tool(release_payload(), "--check")
        self.assertEqual(code, 0, err)
        self.assertIn("already current", out)

    def test_missing_checksums_link_is_omitted(self) -> None:
        code, out, err = self.run_tool(
            release_payload(include_checksums=False)
        )
        self.assertEqual(code, 0, err)
        self.assertNotIn(">Checksums</a>", self.read("index.html"))

    def test_published_event_payload_is_accepted(self) -> None:
        payload = {
            "action": "published",
            "release": release_payload(),
        }
        code, out, err = self.run_tool(payload)
        self.assertEqual(code, 0, err)
        self.assertIn('"softwareVersion": "0.7.2"', self.read("index.html"))

    def test_non_published_event_is_skipped(self) -> None:
        payload = {
            "action": "edited",
            "release": release_payload(),
        }
        before = self.snapshot()
        code, out, err = self.run_tool(payload)
        self.assertEqual(code, 0, err)
        self.assertIn("skipped", out)
        self.assertEqual(before, self.snapshot())

    def test_real_site_template_has_release_markers(self) -> None:
        index = (REPO_ROOT / "site" / "index.html").read_text(encoding="utf-8")
        sitemap = (REPO_ROOT / "site" / "sitemap.xml").read_text(
            encoding="utf-8"
        )
        for marker in (
            site_release.ACTIONS_START,
            site_release.ACTIONS_END,
            site_release.VERSION_START,
            site_release.VERSION_END,
        ):
            self.assertEqual(index.count(marker), 1, marker)
        for key in ("softwareVersion", "downloadUrl", "operatingSystem"):
            self.assertEqual(index.count(f'"{key}"'), 1, key)
        self.assertEqual(sitemap.count("<lastmod>"), 1)


if __name__ == "__main__":
    unittest.main()
