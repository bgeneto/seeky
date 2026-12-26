"""Looks inside the installers of a release (SPEC-0015 R2, R11, R20, R30).

    payload.py --bundles <folder> --formats msi,nsis --pages <folder>

`release.yml` calls it before anybody can download them. Each installer is unpacked into a
temporary folder, not installed. One thing that nobody expects stops the release.
"""

from __future__ import annotations

import argparse
import re
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from collections.abc import Iterable, Iterator
from dataclasses import dataclass
from fnmatch import fnmatchcase
from pathlib import Path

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


@dataclass(frozen=True)
class Package:
    """One kind of installer."""

    name: str
    unpack: tuple[str, ...]
    # The files of Seeky, and the folder where they are.
    files: tuple[str, ...]
    folder: str = ""
    # What the program that packs it adds. A `*` also stands for a `/`.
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
        added=("$PLUGINSDIR/*.dll", "uninstall.exe"),
    ),
    "appimage": Package(
        name="*.AppImage",
        unpack=("{file}", "--appimage-extract"),
        files=LINUX,
        folder="squashfs-root/",
    ),
    "deb": Package(
        name="*.deb", unpack=("dpkg-deb", "--extract", "{file}", "{folder}"), files=LINUX
    ),
    "rpm": Package(
        name="*.rpm", unpack=("bash", "-c", 'rpm2cpio "$0" | cpio -idm', "{file}"), files=LINUX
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
    b"http://ns.adobe.",
    b"http://www.w3.org/",
    b"https://github.com/ajrcarey/pdfium-render/",
    b"https://github.com/markedjs/marked",
    b"https://github.com/tauri-apps/",
    b"https://github.com/whatwg/",
    b"https://react.dev/errors/",
)
# In the program nothing separates a text from the next one.
ADDRESS = re.compile(rb"(?:https?|wss?|ftps?)://(?:[a-z0-9-]+\.)+[a-z0-9]")
UPDATE = re.compile(rb"plugin[-_:]updater|latest\.json|releases/latest")
# `SEEKY_LOG` and `SEEKY_STARTUP_LOG` are for everybody.
DEVELOPMENT_VARIABLE = re.compile(rb"SEEKY_(?!LOG|STARTUP_LOG)[A-Z0-9_]*")
SECRET = re.compile(
    rb"-----BEGIN [A-Z ]*PRIVATE KEY-----\s+[A-Za-z0-9+/]{16}"
    rb"|gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9]{20}|AKIA[0-9A-Z]{16}"
    rb"|GITHUB_TOKEN|SEEKY_ASSET_WRITE_TOKEN"
)
DAY = 24 * 60 * 60


def look_inside(package: Package, folder: Path, pages: Path, builder: Iterable[Path]) -> list[str]:
    """What is wrong with the installer that was unpacked into `folder`.

    `pages` has the files of the window. They are in the program, but compressed. `builder` are
    the folders of the machine that built the program.
    """

    names = {
        path.relative_to(folder).as_posix(): path
        for path in folder.rglob("*")
        if path.is_symlink() or not path.is_dir()
    }
    problems = []
    ours = {}
    for name in package.files:
        path = names.pop(package.folder + name, None)
        if path is None:
            problems.append(f"{name} is missing")
        elif path.name not in PDFIUM:
            ours[name] = path.read_bytes()
    for name in sorted(names):
        if not any(fnmatchcase(name, pattern) for pattern in package.added):
            problems.append(f"{name} is not expected")

    program = without_words_of_brotli(ours.get(package.files[0], b""))
    if is_stamped_with_its_build(program):
        problems.append("the program has the time of its build")
    in_window = {package.files[0]: program}
    for path in sorted(path for path in pages.rglob("*") if path.is_file()):
        page = "/" + path.relative_to(pages).as_posix()
        if page.encode() not in program:
            problems.append(f"the program has no {page}")
        in_window[page] = ours[page] = path.read_bytes()
    for name, content in in_window.items():
        problems.extend(f"{name} has {text}" for text in sorted(set(foreign_texts(content))))
    for name, content in ours.items():
        problems.extend(f"{name} has {text}" for text in traces_of_the_builder(content, builder))
    return problems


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
        path = str(folder).lower()
        if any(form.encode() in content for form in (path, path.replace("\\", "/"))):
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


def main(arguments: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--bundles", type=Path, required=True)
    parser.add_argument("--formats", required=True)
    parser.add_argument("--pages", type=Path, required=True)
    given = parser.parse_args(arguments)
    problems = []
    for kind in given.formats.split(","):
        package = PACKAGES[kind]
        files = sorted((given.bundles.resolve() / kind).glob(package.name))
        for file in files:
            with tempfile.TemporaryDirectory(prefix="seeky-payload-") as temporary:
                folder = Path(temporary).resolve()
                unpack(package, file, folder)
                found = look_inside(package, folder, given.pages, [Path.cwd(), Path.home()])
                print(f"{file.name}: {len(found)} problems, {dates_of_files(folder)}")
            problems += [f"{file.name}: {problem}" for problem in found]
        if not files:
            problems.append(f"{kind}: no installer")
    print("\n".join(problems))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
