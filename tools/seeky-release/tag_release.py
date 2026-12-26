"""What the release workflow does with the installers that were built (SPEC-0015-R33).

`.github/workflows/release.yml` calls it from the root of the checkout:

  python tools/seeky-release/tag_release.py assemble --version 1.2.3 --commit <sha>
      checks the builds in `incoming` and fills `dist` with the installers, `SHA256SUMS.txt`, and
      `release-notes.md`
  python tools/seeky-release/tag_release.py verify
      checks the files in `verify`, which GitHub gave back

It needs only Python. Whatever is wrong ends the run with `release: <reason>`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import sys
from pathlib import Path
from typing import NoReturn, Sequence

INSTALLERS = {
    ("windows-x86_64", "msi"),
    ("windows-x86_64", "nsis"),
    ("linux-x86_64", "appimage"),
    ("linux-x86_64", "deb"),
    ("linux-x86_64", "rpm"),
}
SUMS = "SHA256SUMS.txt"


def refuse(reason: str) -> NoReturn:
    sys.exit(f"release: {reason}")


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def assemble(incoming: Path, dist: Path, commit: str) -> None:
    """Copy each expected installer once, exactly as its build measured it."""

    dist.mkdir(exist_ok=True)
    found = set()
    measures = sorted(incoming.rglob("measure.json"))
    if not measures:
        refuse("no build measurements were downloaded")
    for path in measures:
        measure = json.loads(path.read_text(encoding="utf-8"))
        if measure.get("commit") != commit:
            refuse("a build measures a different commit")
        for artifact in measure.get("artifacts", []):
            key = (artifact["build"], artifact["format"])
            if key in found:
                refuse(f"duplicate artifact {key}")
            found.add(key)
            source = path.parent / artifact["file"]
            if not source.is_file():
                refuse(f"missing artifact {artifact['file']}")
            if source.stat().st_size != artifact["bytes"]:
                refuse(f"byte count mismatch for {artifact['file']}")
            if digest(source) != artifact["sha256"]:
                refuse(f"digest mismatch for {artifact['file']}")
            if artifact.get("d1") != "pass":
                refuse(f"D1 failed for {artifact['file']}")
            shutil.copy2(source, dist / artifact["file"])
    if found != INSTALLERS:
        missing, extra = sorted(INSTALLERS - found), sorted(found - INSTALLERS)
        refuse(f"matrix mismatch; missing={missing} extra={extra}")
    installers = sorted(path for path in dist.iterdir() if path.name != SUMS)
    if len(installers) != len(INSTALLERS):
        refuse("unexpected installer count")
    lines = [f"{digest(path)}  {path.name}\n" for path in installers]
    (dist / SUMS).write_text("".join(lines), encoding="utf-8", newline="\n")
    print("".join(lines), end="")


def changes(changelog: str, version: str) -> str:
    """The section of a version in the changelog."""

    heading = re.search(r"^##\s+" + re.escape(version) + r"\b.*$", changelog, re.M)
    if heading is None:
        refuse(f"CHANGELOG.md has no section for {version}")
    rest = changelog[heading.end() :]
    following = re.search(r"^##\s+", rest, re.M)
    return (rest[: following.start()] if following else rest).strip()


def notes(version: str, changed: str) -> str:
    return (
        f"Seeky {version} is available for Windows 10/11 x64 and Linux x86_64.\n\n"
        "## Install\n\n"
        "### Windows 10/11 x64\n\n"
        f"- **`Seeky_{version}_x64-setup.exe`**: per-user install, no administrator rights needed (recommended).\n"
        f"- **`Seeky_{version}_x64_en-US.msi`**: standard Windows Installer package.\n\n"
        "The Windows installers are **not code-signed**. Windows SmartScreen may show "
        "\"Windows protected your PC\": choose **More info -> Run anyway**.\n\n"
        "### Linux x86_64 (Ubuntu 24.04 or newer; glibc 2.39)\n\n"
        f"- **`Seeky_{version}_amd64.AppImage`**: run directly, no installation.\n"
        f"- **`Seeky_{version}_amd64.deb`**: `sudo apt install ./Seeky_{version}_amd64.deb`.\n"
        f"- **`Seeky-{version}-1.x86_64.rpm`**: `sudo dnf install ./Seeky-{version}-1.x86_64.rpm` "
        "on Fedora/RHEL-family systems; package names may differ.\n\n"
        "The Linux packages are **not code-signed**. Verify every download against "
        "`SHA256SUMS.txt`. The Linux minimum is declared and not clean-machine verified.\n\n"
        "No account, license key, telemetry, analytics, or document upload is involved. "
        "Your files, file names, and queries stay on this machine.\n\n"
        "## Changes\n\n"
        f"{changed}\n\n"
        "Full changelog: https://github.com/bgeneto/seeky/blob/main/CHANGELOG.md\n"
    )


def verify(returned: Path) -> None:
    """Compare the files that GitHub gave back with their digests."""

    expected = {}
    for line in (returned / SUMS).read_text(encoding="utf-8").splitlines():
        sha256, name = line.split("  ", 1)
        expected[name] = sha256
    actual = {path.name for path in returned.iterdir() if path.name != SUMS}
    if actual != set(expected):
        missing, extra = sorted(set(expected) - actual), sorted(actual - set(expected))
        refuse(f"asset set mismatch; missing={missing} extra={extra}")
    for name, sha256 in expected.items():
        if digest(returned / name) != sha256:
            refuse(f"re-downloaded digest mismatch for {name}")
    print(f"verified {len(expected)} assets")


def main(arguments: Sequence[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    assembling = commands.add_parser("assemble")
    assembling.add_argument("--version", required=True)
    assembling.add_argument("--commit", required=True)
    commands.add_parser("verify")
    given = parser.parse_args(arguments)
    if given.command == "verify":
        verify(Path("verify"))
        return
    dist = Path("dist")
    assemble(Path("incoming"), dist, given.commit)
    changelog = Path("CHANGELOG.md").read_text(encoding="utf-8")
    text = notes(given.version, changes(changelog, given.version))
    (dist / "release-notes.md").write_text(text, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
