"""Looks inside the installers of a release (SPEC-0015 R2, R11, R17, R20, R30, R35).

    payload.py --bundles <folder> --formats msi,nsis --pages <folder> --contents <folder>

`release.yml` calls it before anybody can download them. Each installer is unpacked into a
temporary folder, not installed. One thing that nobody expects stops the release.

For each kind it writes `<contents>/<kind>.json`, by which two builds are compared: each file
with its digest and whether it may be run, or where a link leads, and which files are of Seeky.
For an rpm, `(needs)` is what it tells the system to install. For a deb, `DEBIAN/md5sums` is
listed by its sorted lines: Tauri writes them in the order in which the disk names the files.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import stat
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from collections.abc import Iterable, Iterator
from dataclasses import dataclass
from pathlib import Path

# The list of what Seeky downloads, from the working folder. The program has it in itself (R17).
DOWNLOAD_LIST = Path("crates/seeky-provision/manifests/stable.json")
PDFIUM = ("libpdfium.so", "pdfium.dll")
WINDOWS = (
    "seeky.exe",
    "resources/notices.md",
    "resources/pdfium/NOTICE.txt",
    "resources/pdfium/pdfium.dll",
)
LINUX = (
    "usr/bin/seeky",
    "usr/lib/Seeky/resources/notices.md",
    "usr/lib/Seeky/resources/pdfium/NOTICE.txt",
    "usr/lib/Seeky/resources/pdfium/libpdfium.so",
    "usr/share/applications/Seeky.desktop",
    "usr/share/icons/hicolor/128x128/apps/seeky.png",
    "usr/share/icons/hicolor/256x256@2/apps/seeky.png",
    "usr/share/icons/hicolor/32x32/apps/seeky.png",
)
# The AppImage brings WebKitGTK and GTK of the builder along, with all that they need (ADR-0062).
# One of these libraries, `libjbig`, waits for a decision about its license
# (`docs/plans/maintainer-queue.md`).
FROM_THE_BUILDER = (
    ".DirIcon",
    "AppRun",
    "AppRun.wrapped",
    "Seeky.desktop",
    "Seeky.png",
    "seeky.png",
    "apprun-hooks/linuxdeploy-plugin-gtk.sh",
    "usr/lib/*.so",
    "usr/lib/*.so.*",
    "usr/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache",
    "usr/lib/gdk-pixbuf-2.0/2.10.0/loaders/*.so",
    "usr/lib/gio/modules/giomodule.cache",
    "usr/lib/gio/modules/*.so",
    "usr/lib/girepository-1.0/*.typelib",
    "usr/lib/gtk-3.0/3.0.0/immodules.cache",
    "usr/lib/gtk-3.0/3.0.0/immodules/*.so",
    "usr/lib/gtk-3.0/3.0.0/printbackends/*.so",
    "usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/WebKitNetworkProcess",
    "usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/WebKitWebProcess",
    "usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/injected-bundle/libwebkit2gtkinjectedbundle.so",
    "usr/share/doc/*/copyright",
    "usr/share/glib-2.0/schemas/*",
)
# Tauri's packer adds it. It plays media, which Seeky does not turn on.
FROM_TAURI = ("usr/lib/Seeky/gstreamer-1.0/libgsttauriasset.so",)
# Seeky downloads these when the user asks for them, or has them at another place (R2).
DOWNLOADED = re.compile(r"onnxruntime|openvino|webgpu|dxcompiler|d3d12|pdfium", re.IGNORECASE)


@dataclass(frozen=True)
class Package:
    """One kind of installer."""

    name: str
    unpack: tuple[str, ...]
    # The files of Seeky, and the folder where they are.
    files: tuple[str, ...]
    folder: str = ""
    # What the program that packs it adds. A `*` stands for a part of one name, not for a `/`.
    added: tuple[str, ...] = ()


PACKAGES = {
    "msi": Package(
        name="*.msi",
        unpack=("msiexec", "/a", "{file}", "/qn", "TARGETDIR={folder}"),
        files=WINDOWS,
        folder="PFiles/Seeky/",
        added=("*.msi",),
    ),
    "nsis": Package(
        name="*.exe",
        unpack=("7z", "x", "-y", "-o{folder}", "{file}"),
        files=WINDOWS,
        added=("$PLUGINSDIR/*.dll", "$PLUGINSDIR/modern-wizard.bmp", "uninstall.exe"),
    ),
    "appimage": Package(
        name="*.AppImage",
        unpack=("{file}", "--appimage-extract"),
        files=LINUX,
        folder="squashfs-root/",
        added=tuple(f"squashfs-root/{name}" for name in FROM_THE_BUILDER),
    ),
    "deb": Package(
        name="*.deb",
        # With `DEBIAN/`, where the package tells the system what to do. A script there is one
        # file more, which nobody expects.
        unpack=("dpkg-deb", "--raw-extract", "{file}", "{folder}"),
        files=LINUX,
        added=(*FROM_TAURI, "DEBIAN/control", "DEBIAN/md5sums"),
    ),
    "rpm": Package(
        name="*.rpm",
        unpack=("bash", "-c", 'rpm2cpio "$0" | cpio -idm', "{file}"),
        files=LINUX,
        added=FROM_TAURI,
    ),
}

# The addresses that the program and its pages may contain. Whoever adds one decides that Seeky
# may know it.
ADDRESSES = (
    b"https://bgeneto.github.io/seeky",
    b"https://github.com/bgeneto",
    b"https://developer.microsoft.com/en-us/microsoft-edge/webview2",
    # Where the models and libraries come from that Seeky downloads when the user asks for them.
    b"https://github.com/microsoft/onnxruntime/",
    b"https://huggingface.co/PaddlePaddle/",
    b"https://huggingface.co/hindsight-ai/",
    b"https://huggingface.co/hotchpotch/",
    b"https://pypi.org/project/onnxruntime",
    # The window talks to the engine.
    b"http://ipc.localhost",
    # Names in the form of an address, and texts in the code of others.
    b"http://dummy.test",
    b"http://www.freedesktop.org/standards/dbus/",
    b"https://dbus.freedesktop.org/doc/dbus-specification.html",
    b"http://ns.adobe.",
    b"http://www.w3.org/",
    b"https://github.com/ajrcarey/pdfium-render/",
    b"https://github.com/markedjs/marked",
    b"https://github.com/tauri-apps/",
    b"https://github.com/whatwg/",
    b"https://react.dev/errors/",
)
# In the program nothing separates a text from the next one. A name and a password can stand
# before the host, as in an address of Sentry.
ADDRESS = re.compile(
    rb"(?:https?|wss?|ftps?)://(?:[\w.~!$&()*+,;=:%-]+@)?(?:[a-z0-9_-]+\.)+[a-z0-9]", re.IGNORECASE
)
# Also below our own addresses, which `ADDRESSES` allows.
UPDATE = re.compile(
    rb"plugin[-_:]updater|releases/latest|releases\.atom|appcast|(?:latest|version|update)\.json"
)
# Windows has texts with two bytes for each character.
WIDE = re.compile(rb"(?:[ -~]\0){6,}")
# `SEEKY_LOG` and `SEEKY_STARTUP_LOG` are for everybody.
DEVELOPMENT_VARIABLE = re.compile(rb"SEEKY_(?!LOG|STARTUP_LOG)[A-Z0-9_]*")
SECRET = re.compile(
    # A JSON file writes the line break of a key as `\n`.
    rb"-----BEGIN [A-Z ]*PRIVATE KEY-----(?:\s|\\[nr])+[A-Za-z0-9+/]{16}"
    rb"|gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9]{20}|AKIA[0-9A-Z]{16}"
    rb"|GITHUB_TOKEN|SEEKY_ASSET_WRITE_TOKEN"
)
DAY = 24 * 60 * 60


def look_inside(package: Package, folder: Path, pages: Path, builder: Iterable[Path]) -> list[str]:
    """What is wrong with the installer that was unpacked into `folder`.

    `pages` has the files of the window. They are in the program, but compressed. `builder` are
    the folders of the machine that built the program.
    """

    names = files_in(folder)
    problems = []
    ours = {}
    for name in package.files:
        path = names.pop(package.folder + name, None)
        if path is None:
            problems.append(f"{name} is missing")
        # The link first: one that leads nowhere cannot be opened.
        elif path.is_symlink() or not path.stat().st_size:
            problems.append(f"{name} is empty or a link")
        elif path.name not in PDFIUM:
            ours[name] = path.read_bytes()
    for name in sorted(names):
        added = any(matches(name, pattern) for pattern in package.added)
        if not added or DOWNLOADED.search(name.rsplit("/", 1)[-1]):
            problems.append(f"{name} is not expected")

    program = without_words_of_brotli(ours.get(package.files[0], b""))
    if is_stamped_with_its_build(program):
        problems.append("the program has the time of its build")
    if DOWNLOAD_LIST.read_bytes() not in program:
        problems.append("the program has not the list of downloads of this commit")
    # Without it no page would be read, and nobody would notice.
    if not (pages / "index.html").is_file():
        problems.append("the folder of pages has no index.html")
    in_window = {package.files[0]: program}
    for path in sorted(path for path in pages.rglob("*") if path.is_file()):
        page = "/" + path.relative_to(pages).as_posix()
        if page.encode() not in program:
            problems.append(f"the program has no {page}")
        in_window[page] = ours[page] = path.read_bytes()
    wide = wide_texts(program)
    for texts in (in_window, ours):
        texts[package.files[0]] = texts.get(package.files[0], b"") + wide
    for name, content in in_window.items():
        problems.extend(f"{name} has {text}" for text in sorted(set(foreign_texts(content))))
    for name, content in ours.items():
        problems.extend(f"{name} has {text}" for text in traces_of_the_builder(content, builder))
    return problems


def files_in(folder: Path) -> dict[str, Path]:
    """Each file and link below `folder`, by its name from there."""

    return {
        path.relative_to(folder).as_posix(): path
        for path in folder.rglob("*")
        if path.is_symlink() or not path.is_dir()
    }


def contents(package: Package, folder: Path) -> dict:
    """The list of what is in the installer that was unpacked into `folder`."""

    files = {}
    for name, path in files_in(folder).items():
        if path.is_symlink():
            files[name] = {"link": os.readlink(path)}
        else:
            # Windows has no right to run a file. Python makes one up for an `.exe`.
            run = os.name != "nt" and bool(path.stat().st_mode & stat.S_IXUSR)
            content = path.read_bytes()
            if name == "DEBIAN/md5sums":
                content = b"".join(sorted(content.splitlines(keepends=True)))
            files[name] = entry(content, run)
    return {"files": files, "ours": sorted(package.folder + name for name in package.files)}


def entry(content: bytes, run: bool = False) -> dict:
    return {"sha256": hashlib.sha256(content).hexdigest(), "run": run}


def matches(name: str, pattern: str) -> bool:
    return re.fullmatch("[^/]*".join(map(re.escape, pattern.split("*"))), name) is not None


def wide_texts(program: bytes) -> bytes:
    """The texts with two bytes for each character, as texts with one. Each starts a line, so
    that two of them are not read as one."""

    return b"".join(b"\n" + text[::2] for text in WIDE.findall(program))


def foreign_texts(content: bytes) -> Iterator[str]:
    for address in ADDRESS.finditer(content):
        text = content[address.start() : address.start() + 100]
        if not text.startswith(ADDRESSES):
            yield f"the address {text.decode('ascii', 'replace')!r}"
    for text in UPDATE.findall(content):
        yield f"a way to update itself: {text.decode()}"
    for text in DEVELOPMENT_VARIABLE.findall(content):
        yield f"a variable for developers: {text.decode()}"


def traces_of_the_builder(content: bytes, builder: Iterable[Path]) -> Iterator[str]:
    # The secret itself stays out of the log.
    if SECRET.search(content):
        yield "a secret"
    content = content.lower()
    for folder in builder:
        # As Linux, a program of Windows, and Rust or JSON print it.
        path = str(folder).lower().replace("\\", "/")
        forms = (path.replace("/", slash) for slash in ("/", "\\", "\\\\"))
        if any(form.encode() in content for form in forms):
            yield f"a folder of the builder: {folder}"


def is_stamped_with_its_build(program: bytes) -> bool:
    """Whether the linker of Windows wrote the time into the header. With `/Brepro` it writes a
    number made from the content."""

    if not program.startswith(b"MZ"):
        return False
    (header,) = struct.unpack_from("<I", program, 0x3C)
    (stamp,) = struct.unpack_from("<I", program, header + 8)
    return abs(time.time() - stamp) < DAY


def without_words_of_brotli(program: bytes) -> bytes:
    """The program without the words that its unpacker of pages knows, such as parts of
    addresses."""

    start = program.find(b"timedownlifeleftback")
    end = start + 122_784
    known = start >= 0 and zlib.crc32(program[start:end]) == 0x5136CB04
    return program[:start] + program[end:] if known else program


def dates_of_files(folder: Path) -> str:
    """For the log only: the tools that pack an installer write dates of their own."""

    dates = [path.stat().st_mtime for path in folder.rglob("*") if path.is_file()]
    first, last = (time.strftime("%Y-%m-%d %H:%M", time.gmtime(f(dates))) for f in (min, max))
    return f"{len(dates)} files from {first} to {last} UTC"


def unpack(package: Package, file: Path, folder: Path) -> None:
    command = [part.format(file=file, folder=folder) for part in package.unpack]
    subprocess.run(command, cwd=folder, check=True, stdout=subprocess.DEVNULL)


def ask_rpm(file: Path, *questions: str) -> bytes:
    command = ["rpm", "-qp", *questions, str(file)]
    return subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout


def main(arguments: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--bundles", type=Path, required=True)
    parser.add_argument("--formats", required=True)
    parser.add_argument("--pages", type=Path, required=True)
    parser.add_argument("--contents", type=Path, required=True)
    given = parser.parse_args(arguments)
    given.contents.mkdir(parents=True, exist_ok=True)
    problems = []
    for kind in given.formats.split(","):
        package = PACKAGES[kind]
        files = sorted((given.bundles.resolve() / kind).glob(package.name))
        for file in files:
            with tempfile.TemporaryDirectory(prefix="seeky-payload-") as temporary:
                folder = Path(temporary).resolve()
                unpack(package, file, folder)
                found = look_inside(package, folder, given.pages, [Path.cwd(), Path.home()])
                listed = contents(package, folder)
                dates = dates_of_files(folder)
            if kind == "rpm":
                # The script itself stays out of the log.
                if ask_rpm(file, "--scripts", "--triggers", "--filetriggers").strip():
                    found.append("it runs a script at the installation")
                needs = ask_rpm(file, "--requires", "--provides", "--conflicts", "--obsoletes")
                listed["files"]["(needs)"] = entry(needs)
            text = json.dumps(listed, indent=2, sort_keys=True) + "\n"
            (given.contents / f"{kind}.json").write_text(text, encoding="utf-8", newline="\n")
            print(f"{file.name}: {len(found)} problems, {dates}")
            problems += [f"{file.name}: {problem}" for problem in found]
        if not files:
            problems.append(f"{kind}: no installer")
    print("\n".join(problems))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
