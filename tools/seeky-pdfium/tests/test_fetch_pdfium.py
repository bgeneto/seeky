"""Hermetic tests for the pinned PDFium fetch and staging tool (WP-6.4).

Every test uses a temporary directory: a synthetic tarball with a fake library,
an injected fetcher, and no network. The pin table's real digests are checked
for shape and for agreement with the release matrix and the release tool's
configuration, never downloaded.
"""

from __future__ import annotations

import copy
import hashlib
import io
import json
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

TOOL_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = TOOL_DIR.parents[1]

if str(TOOL_DIR) not in sys.path:
    sys.path.insert(0, str(TOOL_DIR))

import fetch_pdfium as F  # noqa: E402

PINS = F.load_pins()
SRC_TAURI = REPO_ROOT / "apps" / "desktop" / "src-tauri"

#: The five (OS, architecture) builds of SPEC-0015 section 4.1 that bundle PDFium.
RELEASE_MATRIX = {
    "windows-x64": ("windows", "x86_64", "pdfium.dll"),
    "windows-arm64": ("windows", "aarch64", "pdfium.dll"),
    "macos-arm64": ("macos", "aarch64", "libpdfium.dylib"),
    "macos-x64": ("macos", "x86_64", "libpdfium.dylib"),
    "linux-x64": ("linux", "x86_64", "libpdfium.so"),
}


def _digest(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def _archive(path: Path, members: dict[str, bytes]) -> Path:
    """Build a small real tarball so extraction is exercised honestly."""

    with tarfile.open(path, "w:gz") as tar:
        for name, payload in members.items():
            info = tarfile.TarInfo(name)
            info.size = len(payload)
            info.mtime = 0
            tar.addfile(info, io.BytesIO(payload))
    return path


def _fake_pin(archive_payload: bytes, library_payload: bytes, archive_path="bin/pdfium.dll"):
    entry = copy.deepcopy(PINS["targets"]["windows-x64"])
    entry["archive"]["bytes"] = len(archive_payload)
    entry["archive"]["sha256"] = _digest(archive_payload)
    entry["library"]["archive_path"] = archive_path
    entry["library"]["bytes"] = len(library_payload)
    entry["library"]["sha256"] = _digest(library_payload)
    return entry


class PinsTest(unittest.TestCase):
    def test_pins_follow_the_release_matrix(self) -> None:
        """SPEC-0013-R24, SPEC-0015-R2: every shipped platform has a pin."""

        self.assertEqual(set(PINS["targets"]), set(RELEASE_MATRIX))
        for target_id, (os_name, arch, library) in RELEASE_MATRIX.items():
            entry = PINS["targets"][target_id]
            self.assertEqual(entry["os"], os_name)
            self.assertEqual(entry["arch"], arch)
            self.assertEqual(entry["library"]["file"], library)

    def test_pins_cover_the_whole_archive_and_the_library(self) -> None:
        """SPEC-0015-R26: the pinned version names both bytes and digests."""

        self.assertEqual(PINS["pdfium"]["version"], "chromium/8179")
        for target_id, entry in PINS["targets"].items():
            for part in ("archive", "library"):
                self.assertGreater(entry[part]["bytes"], 0, target_id)
                self.assertRegex(entry[part]["sha256"], r"^[0-9a-f]{64}$", target_id)
            self.assertTrue(entry["archive"]["url"].startswith("https://github.com/"))
            self.assertTrue(entry["archive"]["url"].endswith(entry["archive"]["file"]))
            self.assertTrue(entry["library"]["archive_path"])
            self.assertNotIn("..", entry["library"]["archive_path"])
        # The archive digest is the upstream one; the Windows x64 pair is the
        # measured value of the WP-9.1 release report.
        self.assertEqual(
            PINS["targets"]["windows-x64"]["archive"]["sha256"],
            "836a77c9053f624839c66010cddea7b675628a36b8831d2330178bb169d241b6",
        )
        self.assertEqual(
            PINS["targets"]["windows-x64"]["library"]["sha256"],
            "b9324fe77556753e24443b8ff1d03b39a3aa01ccd6e56e7debb82922438e8965",
        )

    def test_unknown_pin_field_is_refused(self) -> None:
        """A typo in the pin table is a typed failure, never a silent default."""

        with tempfile.TemporaryDirectory(prefix="seeky-pdfium-") as tmp:
            path = Path(tmp) / "pins.json"
            data = json.loads((TOOL_DIR / "pins.json").read_text(encoding="utf-8"))
            data["targets"]["windows-x64"]["archive"]["size"] = 1
            path.write_text(json.dumps(data), encoding="utf-8")
            with self.assertRaises(F.PdfiumError) as caught:
                F.load_pins(path)
        self.assertEqual(caught.exception.code, F.E_PINS_INVALID)

    def test_release_config_version_agrees(self) -> None:
        """One pinned version: the release tool and the fetch pins agree."""

        config = REPO_ROOT / "tools" / "seeky-release" / "release.config.json"
        if not config.is_file():
            self.skipTest("the release tool configuration is absent on this branch")
        published = json.loads(config.read_text(encoding="utf-8"))["pdfium"]["version"]
        self.assertEqual(published, PINS["pdfium"]["version"])


class StagingTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="seeky-pdfium-")
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.cache = self.root / "cache"
        self.dest = self.root / "resources" / "pdfium"
        self.library = b"MZ" + bytes(range(64))

    def test_verified_archive_stages_the_library(self) -> None:
        """SPEC-0013-R24: the pinned library lands where the app resolves it."""

        archive = _archive(self.root / "a.tgz", {"bin/pdfium.dll": self.library})
        payload = archive.read_bytes()
        entry = _fake_pin(payload, self.library)
        calls: list[str] = []

        def fetch(url: str, destination: Path, limit: int) -> None:
            calls.append(url)
            self.assertEqual(limit, len(payload))
            destination.write_bytes(payload)

        cached, state = F.ensure_archive(entry, self.cache, fetch)
        self.assertEqual(state, "miss")
        digest = F.stage_library(cached, entry, self.dest)
        self.assertEqual(digest, _digest(self.library))
        self.assertEqual((self.dest / "pdfium.dll").read_bytes(), self.library)
        self.assertEqual(len(calls), 1)
        self.assertFalse((self.dest / "pdfium.dll.part").exists())

    def test_archive_digest_mismatch_is_refused(self) -> None:
        """A tampered archive is a typed failure and leaves no staged library."""

        archive = _archive(self.root / "a.tgz", {"bin/pdfium.dll": self.library})
        payload = archive.read_bytes()
        entry = _fake_pin(payload, self.library)
        entry["archive"]["sha256"] = "0" * 64

        def fetch(_url: str, destination: Path, _limit: int) -> None:
            destination.write_bytes(payload)

        with self.assertRaises(F.PdfiumError) as caught:
            F.ensure_archive(entry, self.cache, fetch)
        self.assertEqual(caught.exception.code, F.E_DIGEST_MISMATCH)
        self.assertFalse((self.cache / "pdfium-win-x64.tgz").exists())

    def test_library_digest_mismatch_is_refused(self) -> None:
        """An archive that holds a different library is refused (SPEC-0015-R26)."""

        archive = _archive(self.root / "a.tgz", {"bin/pdfium.dll": self.library})
        entry = _fake_pin(archive.read_bytes(), self.library)
        entry["library"]["sha256"] = "1" * 64

        with self.assertRaises(F.PdfiumError) as caught:
            F.stage_library(archive, entry, self.dest)
        self.assertEqual(caught.exception.code, F.E_DIGEST_MISMATCH)
        self.assertFalse((self.dest / "pdfium.dll").exists())

    def test_archive_without_the_library_is_refused(self) -> None:
        """A differently packaged archive is refused, not guessed around."""

        archive = _archive(self.root / "a.tgz", {"bin/something-else.dll": self.library})
        entry = _fake_pin(archive.read_bytes(), self.library)

        with self.assertRaises(F.PdfiumError) as caught:
            F.stage_library(archive, entry, self.dest)
        self.assertEqual(caught.exception.code, F.E_MEMBER_MISSING)

    def test_cache_hit_skips_the_network(self) -> None:
        """A verified cache is reused; nothing is downloaded twice."""

        archive = _archive(self.root / "a.tgz", {"bin/pdfium.dll": self.library})
        payload = archive.read_bytes()
        entry = _fake_pin(payload, self.library)

        def first(url: str, destination: Path, limit: int) -> None:
            destination.write_bytes(payload)

        def second(url: str, destination: Path, limit: int) -> None:
            raise AssertionError("a verified cache must not be downloaded again")

        cached, state = F.ensure_archive(entry, self.cache, first)
        self.assertEqual(state, "miss")
        again, state = F.ensure_archive(entry, self.cache, second)
        self.assertEqual(state, "hit")
        self.assertEqual(again, cached)

    def test_a_corrupt_cache_is_redownloaded(self) -> None:
        """A cache entry that does not match the pin is never trusted."""

        archive = _archive(self.root / "a.tgz", {"bin/pdfium.dll": self.library})
        payload = archive.read_bytes()
        entry = _fake_pin(payload, self.library)
        self.cache.mkdir(parents=True)
        (self.cache / entry["archive"]["file"]).write_bytes(b"stale")

        def fetch(_url: str, destination: Path, _limit: int) -> None:
            destination.write_bytes(payload)

        _, state = F.ensure_archive(entry, self.cache, fetch)
        self.assertEqual(state, "miss")
        self.assertEqual((self.cache / entry["archive"]["file"]).read_bytes(), payload)

    def test_check_reports_missing_and_stale_library(self) -> None:
        """`--check` reports a missing library and a library that drifted."""

        entry = PINS["targets"]["windows-x64"]
        self.assertEqual(F.check_library(self.dest, entry)["state"], "missing")

        self.dest.mkdir(parents=True)
        (self.dest / entry["library"]["file"]).write_bytes(b"not the pinned bytes")
        self.assertEqual(F.check_library(self.dest, entry)["state"], "mismatch")

        (self.dest / entry["library"]["file"]).write_bytes(b"x" * entry["library"]["bytes"])
        self.assertEqual(F.check_library(self.dest, entry)["state"], "mismatch")


class CommandLineTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="seeky-pdfium-")
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def _run(self, argv, fetch=None):
        out, err = io.StringIO(), io.StringIO()
        code = F.run(argv, fetch=fetch, out=out, err=err)
        return code, out.getvalue(), err.getvalue()

    def test_dry_run_fetches_nothing(self) -> None:
        """A dry run prints the plan and never touches the network or the disk."""

        def refuse(*_args):
            raise AssertionError("a dry run must not download")

        code, out, err = self._run(
            [
                "--target",
                "macos-arm64",
                "--dry-run",
                "--json",
                "--dest",
                str(self.root / "dest"),
                "--cache",
                str(self.root / "cache"),
            ],
            fetch=refuse,
        )
        self.assertEqual(code, 0, err)
        payload = json.loads(out)
        self.assertEqual(payload["pdfium_version"], PINS["pdfium"]["version"])
        self.assertEqual(payload["results"][0]["target"], "macos-arm64")
        self.assertEqual(payload["results"][0]["state"], "planned")
        self.assertFalse((self.root / "dest").exists())
        self.assertFalse((self.root / "cache").exists())

    def test_release_tool_build_id_names_the_same_target(self) -> None:
        """CI matrix values from `tools/seeky-release` resolve to a pin."""

        code, out, err = self._run(
            ["--target", "linux-x86_64", "--dry-run", "--json"], fetch=None
        )
        self.assertEqual(code, 0, err)
        self.assertEqual(json.loads(out)["results"][0]["target"], "linux-x64")

    def test_check_fails_with_a_typed_code_when_absent(self) -> None:
        """The absent case is a typed failure, not a panic or a silent pass."""

        code, out, err = self._run(["--target", "linux-x64", "--check", "--dest", str(self.root)])
        self.assertEqual(code, 1)
        self.assertIn(F.E_CHECK_FAILED, err)
        self.assertIn("missing", out)

    def test_unknown_target_is_a_usage_error(self) -> None:
        code, _, err = self._run(["--target", "solaris-sparc", "--dry-run"])
        self.assertEqual(code, 2)
        self.assertIn(F.E_USAGE, err)


class RepositoryHygieneTest(unittest.TestCase):
    """The repository ships the notice and the wiring, never the binary."""

    def test_no_pdfium_binary_is_committed(self) -> None:
        """SPEC-0013-R23: no shared library lives in git, only the notice."""

        staged = SRC_TAURI / "resources" / "pdfium"
        self.assertTrue((staged / "NOTICE.txt").is_file())
        for name in ("pdfium.dll", "libpdfium.dylib", "libpdfium.so"):
            self.assertFalse((staged / name).exists(), f"{name} must be staged, not committed")

    def test_staged_library_names_are_git_ignored(self) -> None:
        """Every file the tool stages is excluded from git."""

        ignored = (SRC_TAURI / ".gitignore").read_text(encoding="utf-8")
        for entry in PINS["targets"].values():
            self.assertIn(f"resources/pdfium/{entry['library']['file']}", ignored)

    def test_bundle_resources_point_at_the_staging_directory(self) -> None:
        """SPEC-0015-R2, R6: the staging directory is the bundled resource."""

        config = json.loads((SRC_TAURI / "tauri.conf.json").read_text(encoding="utf-8"))
        self.assertIn("resources/pdfium", config["bundle"]["resources"])
        self.assertEqual(
            F.DEFAULT_DEST.resolve(),
            (SRC_TAURI / "resources" / "pdfium").resolve(),
        )

    def test_no_gety_or_path_discovery_in_the_tool(self) -> None:
        """SPEC-0013-R22: the tool knows one pinned URL and no other source."""

        source = (TOOL_DIR / "fetch_pdfium.py").read_text(encoding="utf-8")
        # No executable lookup, no environment override, no PATH handling: the
        # only source of a library is the pinned https archive.
        for forbidden in ("shutil.which", "os.environ", "os.getenv", '"PATH"', "'PATH'"):
            self.assertNotIn(forbidden, source)
        pins = (TOOL_DIR / "pins.json").read_text(encoding="utf-8").lower()
        self.assertNotIn("gety", pins)
        for entry in PINS["targets"].values():
            self.assertTrue(entry["archive"]["url"].startswith(PINS["pdfium"]["base_url"]))


if __name__ == "__main__":
    unittest.main()
