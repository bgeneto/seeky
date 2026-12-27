"""What a release may contain (SPEC-0015 R2, R11, R17, R20, R30, R35)."""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import re
import shutil
import struct
import tempfile
import time
import unittest
from collections.abc import Iterator
from pathlib import Path
from unittest import mock

import support  # first: it adds the folder of the tool
import payload
import tag_release
import workflow

RELEASE = workflow.read("release.yml")
BUNDLE = RELEASE["jobs"]["bundle"]

SOURCES = [
    *sorted((support.REPO_ROOT / "crates").glob("*/src")),
    support.REPO_ROOT / "apps" / "desktop" / "src-tauri" / "src",
]
TEST_MODULE = re.compile(
    r"^#\[cfg\((?:test|(?:any|all)\(test[^\n]*)\)\]\n(?:#\[[^\n]*\]\n)*"
    r"(?:pub(?:\(crate\))? )?mod (\w+)(?:;| \{\n.*?^\})",
    re.MULTILINE | re.DOTALL,
)


def shipped_code() -> Iterator[tuple[str, str]]:
    """The code of the released program, without its tests."""

    for source in SOURCES:
        files = {path: path.read_text(encoding="utf-8") for path in source.rglob("*.rs")}
        tests = set()
        for path, text in files.items():
            folder = path.parent
            if path.name not in ("lib.rs", "main.rs", "mod.rs"):
                folder /= path.stem
            tests.update(folder / name for name in TEST_MODULE.findall(text))
        for path, text in files.items():
            if not tests.intersection([path.with_suffix(""), *path.parents]):
                name = path.relative_to(support.REPO_ROOT).as_posix()
                yield name, TEST_MODULE.sub("", text)


def windows_program(stamp: int, texts: bytes) -> bytes:
    """The start of a program of Windows, with the time in its header, and the texts in it."""

    header = b"PE" + bytes(6) + struct.pack("<I", stamp)
    return b"MZ" + bytes(58) + struct.pack("<I", 64) + header + texts


def wide(text: bytes) -> bytes:
    """A text as Windows has it, with two bytes for each character."""

    return text.decode().encode("utf-16-le")


BUILDER_FILES = (
    ".DirIcon",
    "AppRun",
    "AppRun.wrapped",
    "Seeky.desktop",
    "Seeky.png",
    "seeky.png",
    "apprun-hooks/linuxdeploy-plugin-gtk.sh",
    "usr/lib/im-am-et.so",
    "usr/lib/libjbig.so.0",
    "usr/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache",
    "usr/lib/gdk-pixbuf-2.0/2.10.0/loaders/libpixbufloader-png.so",
    "usr/lib/gio/modules/giomodule.cache",
    "usr/lib/gio/modules/libdconfsettings.so",
    "usr/lib/girepository-1.0/Gtk-3.0.typelib",
    "usr/lib/gtk-3.0/3.0.0/immodules.cache",
    "usr/lib/gtk-3.0/3.0.0/immodules/im-xim.so",
    "usr/lib/gtk-3.0/3.0.0/printbackends/libprintbackend-file.so",
    "usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/WebKitNetworkProcess",
    "usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/WebKitWebProcess",
    "usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/injected-bundle/libwebkit2gtkinjectedbundle.so",
    "usr/share/doc/libgtk-3-0t64/copyright",
    "usr/share/glib-2.0/schemas/gschemas.compiled",
)
TAURI_FILES = ("usr/lib/Seeky/gstreamer-1.0/libgsttauriasset.so",)
# What the program that packs each kind adds, as named in the unpacked installer.
ADDED = {
    "msi": ("Seeky_1.2.3_x64_en-US.msi",),
    "nsis": ("$PLUGINSDIR/System.dll", "$PLUGINSDIR/modern-wizard.bmp", "uninstall.exe"),
    "appimage": tuple(f"squashfs-root/{name}" for name in BUILDER_FILES),
    "deb": (*TAURI_FILES, "DEBIAN/control", "DEBIAN/md5sums"),
    "rpm": TAURI_FILES,
}


class Installer:
    """An installer that is unpacked in a folder, with nothing wrong."""

    pages = {"index.html": b"<html>", "assets/index.js": b'"https://react.dev/errors/1"'}
    # Nothing separates the texts of a program.
    texts = b"/index.html/assets/index.jsSEEKY_STARTUP_LOGSEEKY_LOGGetUpdateRectno telemetry"
    # The library for D-Bus, which the program for Linux has in it, names these.
    texts += b'http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">'
    texts += b"https://dbus.freedesktop.org/doc/dbus-specification.html#addresses"

    def __init__(self, case: "PayloadTest", kind: str) -> None:
        self.folder = case.folder()
        self.package = payload.PACKAGES[kind]
        self.builder = [self.folder / "Checkout", self.folder / "Home"]
        for name, content in self.pages.items():
            self.write(f"pages/{name}", content)
        for name in self.package.files:
            self.put(name)
        for name in ADDED[kind]:
            self.write(f"unpacked/{name}", b"made up")
        self.add_to_program(b"")

    def write(self, name: str, content: bytes) -> None:
        path = self.folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)

    def put(self, name: str, content: bytes = b"made up") -> None:
        self.write(f"unpacked/{self.package.folder}{name}", content)

    def add_to_program(
        self, texts: bytes, stamp: int = 0x17650F39, downloads: bytes | None = None
    ) -> None:
        if downloads is None:
            downloads = payload.DOWNLOAD_LIST.read_bytes()
        texts = self.texts + texts + b"".join(payload.ADDRESSES) + downloads
        self.put(self.package.files[0], windows_program(stamp, texts))

    def problems(self) -> list[str]:
        return payload.look_inside(
            self.package, self.folder / "unpacked", self.folder / "pages", self.builder
        )


class PayloadTest(unittest.TestCase):
    def folder(self) -> Path:
        temporary = tempfile.TemporaryDirectory(prefix="seeky-payload-")
        self.addCleanup(temporary.cleanup)
        return Path(temporary.name)

    def look_at(
        self, installers: dict[str, Installer], scripts: bytes = b"", without: str = ""
    ) -> tuple[int, str, Path]:
        """`main` over these installers, with nothing unpacked for real and no `rpm`. Gives its
        result, its output, and the folder of the lists."""

        bundles = self.folder()
        pages = self.folder()
        for name, content in Installer.pages.items():
            (pages / name).parent.mkdir(exist_ok=True)
            (pages / name).write_bytes(content)
        for kind, installer in installers.items():
            (bundles / kind).mkdir()
            if kind != without:
                name = installer.package.name.replace("*", "Seeky")
                (bundles / kind / name).write_bytes(b"packed")

        def unpack(package: payload.Package, file: Path, folder: Path) -> None:
            for path in (installers[file.parent.name].folder / "unpacked").iterdir():
                path.rename(folder / path.name)

        self.asked: list[tuple[str, ...]] = []

        def ask_rpm(file: Path, *questions: str) -> bytes:
            self.asked.append(questions)
            return scripts if "--scripts" in questions else b"libc.so.6\n"

        lists = bundles / "lists" / "here"
        given = ["--bundles", str(bundles), "--formats", ",".join(installers)]
        given += ["--pages", str(pages), "--contents", str(lists)]
        output = io.StringIO()
        with (
            mock.patch.object(payload, "unpack", unpack),
            mock.patch.object(payload, "ask_rpm", ask_rpm),
            contextlib.redirect_stdout(output),
        ):
            return payload.main(given), output.getvalue(), lists

    def assert_refused(self, installer: Installer, text: str) -> None:
        problems = installer.problems()
        self.assertEqual(len(problems), 1, problems)
        self.assertIn(text, problems[0])

    def assert_unexpected(self, names: list[str]) -> None:
        for kind in payload.PACKAGES:
            self.assertEqual(Installer(self, kind).problems(), [], kind)
            for name in names:
                with self.subTest(kind=kind, name=name):
                    installer = Installer(self, kind)
                    installer.put(name)
                    self.assert_refused(installer, f"{name} is not expected")

    def test_installer_contains_no_model_weights_or_ir(self) -> None:
        """R2: Seeky downloads its models when the user asks for them."""

        names = ["model.onnx", "model.json", "model.safetensors", "openvino.xml", "openvino.bin"]
        self.assert_unexpected([f"resources/models/{name}" for name in names])
        # A pattern of what a packer adds says these, too.
        for kind, name in (
            ("nsis", "$PLUGINSDIR/model.onnx"),
            ("nsis", "$PLUGINSDIR/onnxruntime.dll"),
            ("nsis", "$PLUGINSDIR/DXCompiler.dll"),
            ("appimage", "usr/lib/model.onnx"),
            ("appimage", "usr/lib/libonnxruntime.so.1"),
            ("appimage", "usr/lib/libpdfium.so"),
        ):
            installer = Installer(self, kind)
            installer.put(name)
            self.assert_refused(installer, f"{name} is not expected")

    def test_installer_excludes_development_tooling(self) -> None:
        """R2: nothing of the workshop, and everything that Seeky needs."""

        self.assert_unexpected(
            ["tools/seeky-bench/run.ps1", "seeky-bench.exe", "bench/qrels.tsv", "seeky.pdb", ".env"]
        )
        # Close to what a packer adds, but not the same.
        self.assert_unexpected(
            [
                "more.msi",
                "uninstall.exe.bak",
                "$PLUGINSDIR/more/more.dll",
                "usr/lib/more/libmore.so",
                "usr/lib/Seeky/libonnxruntime.so",
                "usr/lib/Seeky/libgsttauriasset.so",
                "usr/lib/gstreamer-1.0/libgsttauriasset.so",
                "usr/share/doc/more/tool.py",
            ]
        )
        for kind, package in payload.PACKAGES.items():
            for name in package.files:
                with self.subTest(kind=kind, name=name):
                    installer = Installer(self, kind)
                    (installer.folder / "unpacked" / package.folder / name).unlink()
                    self.assertIn(f"{name} is missing", installer.problems())
                    installer = Installer(self, kind)
                    installer.put(name, b"")
                    self.assertIn(f"{name} is empty or a link", installer.problems())
                    # Windows asks for a special right to make a link.
                    for target in ("pages/index.html", "nowhere") if os.name == "posix" else ():
                        installer = Installer(self, kind)
                        path = installer.folder / "unpacked" / package.folder / name
                        path.unlink()
                        path.symlink_to(installer.folder / target)
                        self.assertIn(f"{name} is empty or a link", installer.problems())
        without_page = Installer(self, "msi")
        without_page.write("pages/assets/index-2.js", b"")
        self.assert_refused(without_page, "the program has no /assets/index-2.js")
        # Without the folder of the pages, or with an empty one, no page is read.
        for empty in (False, True):
            without_pages = Installer(self, "msi")
            shutil.rmtree(without_pages.folder / "pages")
            if empty:
                (without_pages.folder / "pages").mkdir()
            self.assert_refused(without_pages, "the folder of pages has no index.html")

    def test_artifacts_contain_no_build_paths_or_wall_clock_timestamps(self) -> None:
        """R11: the program does not say where and when it was built."""

        for kind in payload.PACKAGES:
            for folder in ("Checkout/target/release", "home/.cargo/registry"):
                # The last one is how Rust and JSON print a folder of Windows.
                for slash in ("/", "\\", "\\\\"):
                    with self.subTest(kind=kind, folder=folder, slash=slash):
                        installer = Installer(self, kind)
                        path = f"{installer.folder.as_posix()}/{folder}".replace("/", slash)
                        installer.add_to_program(path.encode())
                        self.assert_refused(installer, "a folder of the builder")
            in_wide = Installer(self, kind)
            in_wide.add_to_program(wide(str(in_wide.builder[0]).encode()))
            self.assert_refused(in_wide, "a folder of the builder")
            in_notices = Installer(self, kind)
            notices = next(name for name in in_notices.package.files if "notices" in name)
            in_notices.put(notices, f"from {in_notices.builder[0]}".encode())
            self.assert_refused(in_notices, f"{notices} has a folder of the builder")
        for age in (0, 60 * 60):
            stamped = Installer(self, "msi")
            stamped.add_to_program(b"", stamp=int(time.time()) - age)
            self.assert_refused(stamped, "the time of its build")

        steps = [step for step in BUNDLE["steps"] if step.get("name", "").endswith("(SPEC-0015-R11)")]
        for system in ("windows", "linux"):
            github = workflow.GitHub(self.folder() / "github")
            job = {**BUNDLE, "env": {}, "steps": steps}
            failure, _ = github.run_job(job, support.REPO_ROOT, {"matrix.os_name": system})
            self.assertIsNone(failure)
            given = (github.folder / "environment.txt").read_text(encoding="utf-8")
            self.assertRegex(given, r"(?m)^SOURCE_DATE_EPOCH=\d{10}$")
            flags = given.partition("CARGO_ENCODED_RUSTFLAGS=")[2].strip().split("\x1f")
            self.assertIn(f"--remap-path-prefix={support.REPO_ROOT}=/src", flags)
            self.assertEqual("-Clink-arg=/Brepro" in flags, system == "windows")

    def test_built_artifact_has_no_telemetry_or_update_endpoint(self) -> None:
        """R30: no address that nobody decided on, and no secret."""

        for text, problem in (
            # An address of Sentry has a key before the host, an older one a password too.
            (b"https://0123456789abcdef@o1.ingest.sentry.io/1", "the address"),
            (b"https://0123456789:abcdef@sentry.example.org/1", "the address"),
            (b"HTTPS://Telemetry.Example.ORG/collect", "the address"),
            (b"https://my_collector.example.org", "the address"),
            (b"https://www.google-analytics.com/collect", "the address"),
            (b"http://192.0.2.1:4318/v1/traces", "the address"),
            (b"wss://telemetry.example.org", "the address"),
            (b"-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA0000", "a secret"),
            (b"ghp_" + b"0" * 36, "a secret"),
            # As in the file of a service account of Google: `\n` is written out.
            (b"-----BEGIN PRIVATE KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQEF", "a secret"),
            (b"-----BEGIN PRIVATE KEY-----\\r\\nMIIEvQIBADANBgkqhkiG9w0BAQEF", "a secret"),
        ):
            with self.subTest(text=text):
                in_program = Installer(self, "nsis")
                in_program.add_to_program(text)
                self.assert_refused(in_program, problem)
                in_wide = Installer(self, "nsis")
                in_wide.add_to_program(wide(text))
                self.assert_refused(in_wide, problem)
                in_page = Installer(self, "nsis")
                in_page.write("pages/index.html", text)
                self.assert_refused(in_page, f"/index.html has {problem}")
        # Two texts with two bytes for each character are not one.
        apart = Installer(self, "nsis")
        apart.add_to_program(wide(b"open http://") + bytes(4) + wide(b"hardware.vendor"))
        self.assertEqual(apart.problems(), [])
        # In the program nothing separates a scheme alone from the next text, and the two can
        # look like an address.
        alone = re.compile(r'"(?:https?|wss?|ftps?)://["{]', re.IGNORECASE)
        self.assertEqual([name for name, code in shipped_code() if alone.search(code)], [])

    def test_built_artifact_has_no_update_or_release_manifest_fetch(self) -> None:
        """R20: nothing in the program asks for a newer one."""

        for text in (
            b"https://github.com/bgeneto/seeky/releases/latest",
            b"/releases/download/v1.2.3/latest.json",
            b"https://api.github.com/repos/bgeneto/seeky/releases",
            b"plugin:updater|check",
            b"tauri-plugin-updater-2.9.0",
            # Below our own addresses, which the program may name.
            b"https://github.com/bgeneto/seeky/releases.atom",
            b"https://bgeneto.github.io/seeky/version.json",
            b"https://bgeneto.github.io/seeky/update.json",
            b"https://bgeneto.github.io/seeky/appcast.xml",
            wide(b"https://github.com/bgeneto/seeky/releases/latest"),
        ):
            with self.subTest(text=text):
                installer = Installer(self, "deb")
                installer.add_to_program(text)
                self.assert_refused(installer, "usr/bin/seeky has")

    def test_no_installer_leaves_the_builder_unseen(self) -> None:
        """R2, R11, R20, R30: the workflow looks at each installer before anybody can get it."""

        steps = {step["name"].split(" (")[0]: step for step in BUNDLE["steps"] if "name" in step}
        look = steps["Look inside the installers"]
        copied = "Measure the bundles and declare them unsigned"
        order = ["Build the unsigned bundles", "Look inside the installers", copied]
        self.assertEqual([name for name in steps if name in order], order)
        self.assertFalse({"if", "continue-on-error"} & look.keys())
        self.assertIn("payload.py", look["run"])

        self.assertEqual(set(payload.PACKAGES), {kind for _, kind in tag_release.INSTALLERS})

        for formats in ("msi,nsis", "appimage,deb,rpm"):
            kinds = formats.split(",")
            faults = [(kind, fault) for kind in kinds for fault in ("no installer", "an address")]
            for wrong, fault in [("", ""), *faults]:
                with self.subTest(formats, wrong=wrong, fault=fault):
                    installers = {kind: Installer(self, kind) for kind in kinds}
                    if fault == "an address":
                        installers[wrong].add_to_program(b"http://a.bc")
                    without = wrong if fault == "no installer" else ""
                    code, _, _ = self.look_at(installers, without=without)
                    self.assertEqual(code, 1 if wrong else 0)

        # The step itself, with a `python` that notes what it was asked for and fails.
        github = workflow.GitHub(self.folder() / "github")
        failure, outputs = github.run_job(RELEASE["jobs"]["plan"], support.REPO_ROOT, {})
        self.assertIsNone(failure)
        builds = json.loads(outputs["matrix"])["include"]
        python = github.folder / "bin" / "python"
        script = '#!/bin/sh\nprintf "%s\\n" "$@" > "$STAND_IN_GITHUB/asked.txt"\nexit 1\n'
        python.write_text(script, encoding="utf-8", newline="\n")
        python.chmod(0o755)
        for build in builds:
            values = {f"matrix.{key}": value for key, value in build.items()}
            failure, _ = github.run_job({"steps": [look]}, support.REPO_ROOT, values)
            self.assertIsNotNone(failure, build["id"])
            asked = (github.folder / "asked.txt").read_text(encoding="utf-8").splitlines()
            # Where the lists go is for the workflow to say.
            at = asked.index("--contents")
            self.assertTrue(asked.pop(at + 1))
            asked.pop(at)
            expected = ["tools/seeky-release/payload.py"]
            expected += ["--bundles", f"target/{build['target']}/release/bundle"]
            expected += ["--formats", build["bundles"], "--pages", "apps/desktop/dist"]
            self.assertEqual(asked, expected)
        kinds = {kind for build in builds for kind in build["bundles"].split(",")}
        self.assertEqual(kinds, set(payload.PACKAGES))
        tauri = support.REPO_ROOT / "apps" / "desktop" / "src-tauri"
        config = json.loads((tauri / "tauri.conf.json").read_text(encoding="utf-8"))
        built = (tauri / config["build"]["frontendDist"]).resolve()
        self.assertEqual(built, (support.REPO_ROOT / "apps" / "desktop" / "dist").resolve())

        # Only what the step after the look copied is uploaded, and it needs a look that passed.
        uploads = [s for s in BUNDLE["steps"] if "upload-artifact" in s.get("uses", "")]
        folders = [step["with"]["path"] for step in uploads]
        self.assertEqual(folders, ["target/release-bundles/${{ matrix.id }}/"])
        self.assertNotIn("if", steps[copied])
        for step in BUNDLE["steps"][: BUNDLE["steps"].index(steps[copied])]:
            self.assertNotIn("release-bundles", step.get("run", ""))

    def test_the_program_has_the_list_of_the_record(self) -> None:
        """R17: what the program downloads is what this commit says."""

        downloads = payload.DOWNLOAD_LIST.read_bytes()
        refused = "the program has not the list of downloads of this commit"
        for kind in payload.PACKAGES:
            for other in (b"", downloads[:-1], downloads.replace(b'"', b"'", 1)):
                with self.subTest(kind=kind, length=len(other)):
                    installer = Installer(self, kind)
                    installer.add_to_program(b"", downloads=other)
                    self.assertEqual(installer.problems(), [refused])

    def test_the_list_has_links_rights_and_what_the_system_is_told(self) -> None:
        """R35: two builds are compared by these lists."""

        kinds = ("nsis", "appimage", "deb", "rpm")
        installers = {kind: Installer(self, kind) for kind in kinds}
        # Windows cannot show a right to run, and asks for a special right to make a link.
        posix = os.name == "posix"
        if posix:
            (installers["deb"].folder / "unpacked" / "usr/bin/seeky").chmod(0o755)
            link = installers["appimage"].folder / "unpacked" / "squashfs-root" / "AppRun"
            link.unlink()
            link.symlink_to("usr/bin/seeky")
        code, output, lists = self.look_at(installers)
        self.assertEqual(code, 0, output)

        written = {kind: (lists / f"{kind}.json").read_bytes() for kind in kinds}
        listed = {kind: json.loads(content) for kind, content in written.items()}
        for content in written.values():
            self.assertTrue(content.startswith(b'{\n  "files": {\n    "'))
            self.assertNotIn(b"\r", content)
        for kind, one in listed.items():
            package = payload.PACKAGES[kind]
            own = sorted(package.folder + name for name in package.files)
            self.assertEqual(one["ours"], own, kind)
            names = {*own, *ADDED[kind], *(["(needs)"] if kind == "rpm" else [])}
            self.assertEqual(list(one["files"]), sorted(one["files"]), kind)
            # On Windows `Seeky.png` and `seeky.png` are one file.
            found, expected = ({name.lower() for name in them} for them in (one["files"], names))
            self.assertEqual(found, expected, kind)

        def entry(content: bytes, run: bool = False) -> dict[str, object]:
            return {"sha256": hashlib.sha256(content).hexdigest(), "run": run}

        files = listed["nsis"]["files"]
        self.assertEqual(files["resources/pdfium/pdfium.dll"], entry(b"made up"))
        self.assertEqual(files["uninstall.exe"], entry(b"made up"))
        # Python says on Windows that one may run an `.exe`.
        self.assertFalse(files["seeky.exe"]["run"])
        self.assertEqual(listed["deb"]["files"]["DEBIAN/control"], entry(b"made up"))
        self.assertEqual(listed["deb"]["files"]["usr/bin/seeky"]["run"], posix)
        link = listed["appimage"]["files"]["squashfs-root/AppRun"]
        self.assertEqual(link, {"link": "usr/bin/seeky"} if posix else entry(b"made up"))
        self.assertEqual(listed["rpm"]["files"]["(needs)"], entry(b"libc.so.6\n"))
        questions = ("--requires", "--provides", "--conflicts", "--obsoletes")
        self.assertIn(questions, self.asked)
        # Only so are the files that tell the system in the folder.
        self.assertIn("--raw-extract", payload.PACKAGES["deb"].unpack)

    def test_the_order_of_the_md5sums_is_no_difference(self) -> None:
        """R35: the disk of the builder decides that order. A changed line is still seen."""

        def listed(sums: bytes) -> dict[str, object]:
            installer = Installer(self, "deb")
            installer.put("DEBIAN/md5sums", sums)
            code, output, lists = self.look_at({"deb": installer})
            self.assertEqual(code, 0, output)
            return json.loads((lists / "deb.json").read_bytes())["files"]

        first = listed(b"11  usr/bin/seeky\n22  usr/lib/x\n")
        self.assertEqual(first, listed(b"22  usr/lib/x\n11  usr/bin/seeky\n"))
        self.assertNotEqual(first, listed(b"33  usr/bin/seeky\n22  usr/lib/x\n"))

    def test_a_script_of_a_package_is_refused(self) -> None:
        """R35: Seeky runs nothing when it is installed."""

        for name in ("preinst", "postinst", "prerm", "postrm", "config", "triggers", "conffiles"):
            with self.subTest(name):
                installer = Installer(self, "deb")
                installer.write(f"unpacked/DEBIAN/{name}", b"#!/bin/sh")
                self.assert_refused(installer, f"DEBIAN/{name} is not expected")

        script = b"postinstall scriptlet (using /bin/sh):\nrm -r made-up\n"
        code, output, lists = self.look_at({"rpm": Installer(self, "rpm")}, scripts=script)
        self.assertEqual(code, 1)
        self.assertIn("Seeky.rpm: it runs a script at the installation", output)
        self.assertNotIn("made-up", output)
        self.assertIn(("--scripts", "--triggers", "--filetriggers"), self.asked)
        # The list is written also then.
        self.assertTrue((lists / "rpm.json").is_file())

    def test_dev_overrides_absent_from_release(self) -> None:
        """R30: no variable for developers in the program file, and one place that reads them."""

        for name in ("SEEKY_MODEL_DIR", "SEEKY_STORE_FAIL_POINT", "SEEKY_X"):
            installer = Installer(self, "rpm")
            installer.add_to_program(b"open" + name.encode() + b"close")
            self.assert_refused(installer, f"a variable for developers: {name}")
            installer = Installer(self, "rpm")
            installer.add_to_program(wide(name.encode()))
            self.assert_refused(installer, f"a variable for developers: {name}")

        readers = {
            ("crates/seeky-core/src/environment.rs", "name"),
            ("apps/desktop/src-tauri/src/logging.rs", "LOG_ENV"),
            ("apps/desktop/src-tauri/src/logging.rs", '"SEEKY_STARTUP_LOG"'),
        }
        # What the system tells every program. Any other name may be one for developers.
        system = ("APPDATA", "HOME", "LOCALAPPDATA", "WAYLAND_DISPLAY")
        system += ("XDG_DATA_HOME", "XDG_SESSION_TYPE")
        known = {f'"{name}"' for name in system}
        found = set()
        for path, code in shipped_code():
            code = re.sub(r"#\[cfg\(debug_assertions\)\]\n[^\n]*\n", "", code)
            for name in re.findall(r"\benv::vars?(?:_os)?\b(?:\(([^)]*)\))?", code):
                if name not in known:
                    found.add((path, name))
        # The language of the computer: `LC_ALL`, `LC_MESSAGES`, `LANG`.
        readers.add(("apps/desktop/src-tauri/src/tray.rs", "key"))
        self.assertEqual(found, readers)


if __name__ == "__main__":
    unittest.main()
