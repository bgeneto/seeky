"""The programs that pack the AppImage are exact files (F88)."""

from __future__ import annotations

import contextlib
import dataclasses
import hashlib
import io
import os
import tempfile
import unittest
import urllib.error
from pathlib import Path
from unittest import mock

import support  # noqa: F401  first: it adds the folder of the tool
import packers
import workflow

# Where Tauri looks for each file, below `<cache>/tauri`.
PLACES = (
    "AppRun-x86_64",
    "gstreamer-1.0/x86_64/libgsttauriasset.so",
    "linuxdeploy-07333c6-x86_64/linuxdeploy-07333c6-x86_64.AppImage",
    "linuxdeploy-plugin-appimage-x86_64/linuxdeploy-plugin-appimage.AppImage",
    "runtime-x86_64",
)
ENV = "BEFORE=1\n"
# Read now: each test replaces the table with one for its small files.
REAL_PACKERS = packers.PACKERS


def content(place: str) -> bytes:
    return f"the file {place}\n".encode()


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class Answer(io.BytesIO):
    def __init__(self, data: bytes, address: str) -> None:
        super().__init__(data)
        self.address = address

    def geturl(self) -> str:
        return self.address


class Packers(unittest.TestCase):
    """A temporary cache and `$GITHUB_ENV`, and a table with the digests of small files."""

    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        folder = Path(temporary.name).resolve()
        self.cache = folder / "tauri"
        self.env = folder / "env"
        self.env.write_text(ENV, encoding="utf-8", newline="\n")
        environment = {"XDG_CACHE_HOME": str(folder), "GITHUB_ENV": str(self.env)}
        table = tuple(
            dataclasses.replace(packer, sha256=sha256(content(packer.place)))
            for packer in packers.PACKERS
        )
        self.served = {packer.address: content(packer.place) for packer in table}
        self.asked: list[str] = []
        for patch in (
            mock.patch.dict(os.environ, environment),
            mock.patch.object(packers, "PACKERS", table),
            mock.patch.object(packers, "urlopen", self.open_address),
        ):
            patch.start()
            self.addCleanup(patch.stop)

    def open_address(self, address: str, timeout: float) -> Answer:
        self.assertGreater(timeout, 0)
        self.asked.append(address)
        return Answer(self.served[address], address)

    def run_command(self, command: str) -> str:
        with contextlib.redirect_stdout(io.StringIO()) as printed:
            packers.main([command])
        return printed.getvalue()

    def refusal(self, command: str) -> str:
        with self.assertRaises(SystemExit) as refused:
            self.run_command(command)
        message = str(refused.exception.code)
        self.assertTrue(message.startswith("release: "), message)
        return message

    def files(self) -> list[str]:
        return sorted(
            path.relative_to(self.cache).as_posix()
            for path in self.cache.rglob("*")
            if path.is_file()
        )

    def assert_nothing_written(self) -> None:
        self.assertEqual(self.files(), [])
        self.assertEqual(self.env.read_text(encoding="utf-8"), ENV)

    def test_a_changed_packer_is_refused(self) -> None:
        for packer in packers.PACKERS:
            with self.subTest(packer.place):
                changed = content(packer.place) + b"and more"
                with mock.patch.dict(self.served, {packer.address: changed}):
                    message = self.refusal("fetch")
                for part in (packer.place, packer.sha256, sha256(changed)):
                    self.assertIn(part, message)
                self.assert_nothing_written()

    def test_the_packers_are_where_tauri_looks(self) -> None:
        self.run_command("fetch")

        self.assertEqual(self.files(), sorted(PLACES))
        for place in PLACES:
            self.assertEqual((self.cache / place).read_bytes(), content(place))
            if os.name == "posix":
                self.assertEqual((self.cache / place).stat().st_mode & 0o777, 0o755)
        runtime = self.cache / "runtime-x86_64"
        self.assertEqual(
            self.env.read_text(encoding="utf-8"), f"{ENV}LDAI_RUNTIME_FILE={runtime}\n"
        )

    def test_the_cache_is_the_one_tauri_takes(self) -> None:
        home = self.cache.parent / "home"
        # As Tauri does: a path that is not absolute does not count.
        for value in ("", "relative"):
            with (
                self.subTest(value),
                mock.patch.dict(os.environ, {"XDG_CACHE_HOME": value}),
                mock.patch.object(Path, "home", return_value=home),
            ):
                self.assertEqual(packers.tauri_cache(), home / ".cache" / "tauri")

    def test_without_github_env_nothing_is_downloaded(self) -> None:
        with mock.patch.dict(os.environ, {"GITHUB_ENV": ""}):
            self.assertIn("GITHUB_ENV", self.refusal("fetch"))
        self.assertEqual(self.asked, [])
        self.assert_nothing_written()

    def test_the_check_notices_what_tauri_added(self) -> None:
        self.run_command("fetch")
        self.assertIn("5 packers", self.run_command("check"))

        more = self.cache / "linuxdeploy-07333c6-x86_64" / "one-more.sh"
        more.write_bytes(b"new")
        self.assertIn("linuxdeploy-07333c6-x86_64/one-more.sh", self.refusal("check"))
        more.unlink()

        for place in PLACES:
            with self.subTest(place):
                path = self.cache / place
                path.unlink()
                self.assertIn(f"{place} is missing", self.refusal("check"))
                path.write_bytes(b"something else")
                self.assertIn(f"{place} is changed", self.refusal("check"))
                path.write_bytes(content(place))

        self.run_command("check")

    def test_the_release_fetches_them_before_the_build_and_checks_after_it(self) -> None:
        jobs = workflow.read("release.yml")["jobs"]
        steps = jobs["bundle"]["steps"]
        runs = [step.get("run", "").strip() for step in steps]
        order = [
            runs.index("python tools/seeky-release/packers.py fetch"),
            next(n for n, run in enumerate(runs) if run.startswith("npm run tauri -- build")),
            runs.index("python tools/seeky-release/packers.py check"),
            next(n for n, run in enumerate(runs) if "release-bundles" in run or "measure" in run),
        ]
        self.assertEqual(order, sorted(order))
        for number in (order[0], order[2]):
            self.assertEqual(steps[number]["if"], "matrix.os_name == 'linux'")

    def test_the_folders_of_gtk_have_the_time_of_the_commit(self) -> None:
        """R35: the time of a folder depends on the machine and goes into the AppImage."""

        bundle = workflow.read("release.yml")["jobs"]["bundle"]
        names = [step.get("name", "") for step in bundle["steps"]]
        at = names.index("Give the folders of GTK the time of the commit (SPEC-0015-R35)")
        self.assertLess(names.index("Install Tauri's Linux system dependencies"), at)
        self.assertLess(at, names.index("Build the unsigned bundles"))
        step = bundle["steps"][at]
        self.assertEqual(step["if"], "matrix.os_name == 'linux'")
        self.assertIn("/usr/lib/x86_64-linux-gnu", step["env"]["FOLDERS"].split())

        with tempfile.TemporaryDirectory() as temporary:
            github = workflow.GitHub(Path(temporary) / "github")
            sudo = github.folder / "bin" / "sudo"
            sudo.write_text('#!/bin/sh\nexec "$@"\n', encoding="utf-8", newline="\n")
            sudo.chmod(0o755)
            modules = Path(temporary) / "one" / "gtk-3.0" / "immodules"
            modules.mkdir(parents=True)
            (Path(temporary) / "two").mkdir()
            library = modules / "library.so"
            library.write_bytes(b"")
            os.utime(library, (1_700_000_000, 1_700_000_000))
            given = {"FOLDERS": "one two", "SOURCE_DATE_EPOCH": "1750000000"}
            job = {"env": {}, "steps": [step]}
            failure, _ = github.run_job(job, Path(temporary), {}, given)
            self.assertIsNone(failure)
            for folder in (modules, modules.parent, Path(temporary) / "two"):
                self.assertEqual(int(folder.stat().st_mtime), 1_750_000_000, folder)
            self.assertEqual(int(library.stat().st_mtime), 1_700_000_000)

    def test_every_address_has_a_fixed_version(self) -> None:
        self.assertEqual(tuple(packer.place for packer in REAL_PACKERS), PLACES)
        for packer in REAL_PACKERS:
            with self.subTest(packer.place):
                self.assertTrue(packer.address.startswith("https://"))
                self.assertNotIn("continuous", packer.address)
                self.assertNotIn("latest", packer.address)
                self.assertRegex(packer.sha256, r"\A[0-9a-f]{64}\Z")

    def test_a_download_that_fails_twice_works_then(self) -> None:
        def open_address(address: str, timeout: float) -> Answer:
            if len(self.asked) < 2:
                self.asked.append(address)
                raise urllib.error.URLError("no connection")
            return self.open_address(address, timeout)

        with mock.patch.object(packers, "urlopen", open_address):
            self.run_command("fetch")

        first = packers.PACKERS[0].address
        self.assertEqual(self.asked.count(first), 3)
        self.assertEqual(self.files(), sorted(PLACES))

    def test_a_download_that_always_fails_is_a_message(self) -> None:
        def open_address(address: str, timeout: float) -> Answer:
            self.asked.append(address)
            raise TimeoutError("too slow")

        with mock.patch.object(packers, "urlopen", open_address):
            message = self.refusal("fetch")

        self.assertIn(packers.PACKERS[0].address, message)
        self.assertIn("too slow", message)
        self.assertEqual(len(self.asked), packers.TRIES)
        self.assert_nothing_written()

    def test_only_https_is_taken(self) -> None:
        def open_address(address: str, timeout: float) -> Answer:
            # Sent on to an address without encryption.
            return Answer(self.served[address], "http://elsewhere.invalid/file")

        with mock.patch.object(packers, "urlopen", open_address):
            self.assertIn("https", self.refusal("fetch"))
        self.assert_nothing_written()


if __name__ == "__main__":
    unittest.main()
