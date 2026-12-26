"""The programs that pack the AppImage are exact files.

    python tools/seeky-release/packers.py fetch    # before the build, on Linux x86_64
    python tools/seeky-release/packers.py check    # after the build

Tauri downloads what packs the AppImage and compares almost nothing, but takes a file from its
cache when it is there already. `fetch` puts each file of the table into that cache once its digest is right,
and names the runtime in `$GITHUB_ENV`, so that the packer does not download one. `check` refuses
unless the cache then has exactly those files: a new Tauri that wants another one is noticed.

It needs only Python. Whatever is wrong ends the run with `release: <reason>`.
"""

from __future__ import annotations

import argparse
import hashlib
import http.client
import os
import sys
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from urllib.request import urlopen

import payload
from record import digest, refuse

TRIES = 3
# For each try, in seconds.
TIMEOUT = 60


@dataclass(frozen=True)
class Packer:
    place: str  # below the cache of Tauri
    address: str
    sha256: str


TAURI = "https://github.com/tauri-apps/binary-releases/releases/download"
PACKERS = (
    Packer(
        "AppRun-x86_64",
        f"{TAURI}/apprun-old/AppRun-x86_64",
        "f30140a43a0a59e46db21bdefdf749b9e9f2c6946e92afabbacf98b8ae73fb4f",
    ),
    # Tauri compares this one itself, with the same digest.
    Packer(
        "gstreamer-1.0/x86_64/libgsttauriasset.so",
        "https://github.com/tauri-apps/tauri-gstreamer-plugin/releases/download/"
        "gst-plugin-tauri-v0.0.2/libgsttauriasset-x86_64.so",
        "7e94585bd146e20022df4fee574f10967840bae9ded3b5099a13b182cdb0d2f8",
    ),
    Packer(
        "linuxdeploy-07333c6-x86_64/linuxdeploy-07333c6-x86_64.AppImage",
        f"{TAURI}/linuxdeploy-07333c6/linuxdeploy-x86_64.AppImage",
        "36a2d7e274d12e1050d0e9ecfe11d339ed54720b2bec464c286d53f8b07f5c62",
    ),
    Packer(
        "linuxdeploy-plugin-appimage-x86_64/linuxdeploy-plugin-appimage.AppImage",
        "https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/"
        "1-alpha-20250213-1/linuxdeploy-plugin-appimage-x86_64.AppImage",
        "992d502a248e14ab185448ddf6f6e7d25558cb84d4623c354c3af350c25fccb3",
    ),
    Packer(
        "runtime-x86_64",
        "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
        "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
    ),
)
# The first bytes of the AppImage that users get. The packer downloads one unless it is named.
RUNTIME = "runtime-x86_64"


def tauri_cache() -> Path:
    """Where Tauri looks on Linux."""

    cache = Path(os.environ.get("XDG_CACHE_HOME", ""))
    return (cache if cache.is_absolute() else Path.home() / ".cache") / "tauri"


def download(address: str) -> bytes:
    error: Exception | None = None
    for _ in range(TRIES):
        try:
            with urlopen(address, timeout=TIMEOUT) as answer:
                if not answer.geturl().startswith("https://"):
                    refuse(f"{address} leads to an address without https")
                return answer.read()
        except (OSError, http.client.HTTPException) as failed:
            error = failed
    refuse(f"cannot download {address} in {TRIES} tries: {error}")


def fetch(cache: Path) -> None:
    env = os.environ.get("GITHUB_ENV")
    if not env:
        refuse("GITHUB_ENV is not set: the build would not learn where the runtime is")
    # Every digest first: nothing is written when one of them is wrong.
    contents = {}
    for packer in PACKERS:
        content = download(packer.address)
        came = hashlib.sha256(content).hexdigest()
        if came != packer.sha256:
            refuse(f"{packer.place} should have the digest {packer.sha256} and has {came}")
        contents[packer.place] = content
    for place, content in contents.items():
        path = cache / place
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
        path.chmod(0o755)
        print(f"fetched {place}")
    with open(env, "a", encoding="utf-8", newline="\n") as file:
        file.write(f"LDAI_RUNTIME_FILE={cache / RUNTIME}\n")


def check(cache: Path) -> None:
    there = payload.files_in(cache)
    problems = []
    for packer in PACKERS:
        path = there.pop(packer.place, None)
        if path is None:
            problems.append(f"{packer.place} is missing")
        elif path.is_symlink() or digest(path) != packer.sha256:
            problems.append(f"{packer.place} is changed")
    problems += [f"{name} is not expected" for name in sorted(there)]
    if problems:
        refuse(f"the packers in {cache}: {'; '.join(problems)}")
    print(f"{len(PACKERS)} packers are as expected")


def main(arguments: Sequence[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("command", choices=("fetch", "check"))
    command = parser.parse_args(arguments).command
    {"fetch": fetch, "check": check}[command](tauri_cache())


if __name__ == "__main__":
    sys.exit(main())
