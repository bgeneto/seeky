"""What a release says about its installers, and the comparison of its two builds (SPEC-0015).

`.github/workflows/release.yml` calls it from the root of the checkout, in each build job:

  python tools/seeky-release/record.py measure --build windows-x86_64 --target <triple> \\
      --formats msi,nsis --contents <folder> [--second]

It writes `target/release-bundles/<build>/measure.json`: the size and digest of each installer,
what is in it (as `payload.py` listed it in `<folder>`), the tools, the lock files, and the image.
The first build also copies the installers beside it. `tag_release.py assemble` uses the rest of
this file to compare the two builds of each system and to write `release.json`.

It needs only Python. Whatever is wrong ends the run with `release: <reason>`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import subprocess
import sys
from pathlib import Path
from typing import Any, Mapping, NoReturn, Sequence

import payload

# D1 (SPEC-0015-R5, ADR-0062).
INSTALLER_BUDGET_BYTES = 200_000_000
# The kinds of installer that may differ between two builds as a whole, and why (ADR-0110).
DECLARED: dict[str, str] = dict.fromkeys(
    ("msi", "nsis", "deb", "rpm"), "the packer writes the time of the build"
)
# The files inside that the packer makes itself, by kind: {pattern of the name: cause}. None of
# Seeky's own files can be among them.
MADE_BY_THE_PACKER: dict[str, dict[str, str]] = {
    # `msiexec /a` leaves the tables of the installer beside the files that it unpacks.
    "msi": {"*.msi": "the installer itself, without the files in it"}
}

CHANNEL = "stable"
WORKFLOW = ".github/workflows/release.yml"
MANIFEST = Path("crates/seeky-provision/manifests/stable.json")
PINS = Path("tools/seeky-pdfium/pins.json")
LOCKFILES = {"cargo": Path("Cargo.lock"), "npm": Path("apps/desktop/package-lock.json")}
TOOLS = ("rust", "node", "npm", "python")
SUFFIX = {"msi": ".msi", "nsis": ".exe", "appimage": ".AppImage", "deb": ".deb", "rpm": ".rpm"}
UNSIGNED = "Seeky has no signing certificate yet (SPEC-0015-R14)"
# SPEC-0015 §4.1: what must be on the system already (R6). The AppImage brings its libraries.
MINIMUM_OS = {"windows": "10.0.17763", "linux": "ubuntu-24.04"}
NEEDS = {
    "msi": ["webview2-evergreen"],
    "nsis": ["webview2-evergreen"],
    "appimage": [],
    "deb": ["libwebkit2gtk-4.1-0", "libgtk-3-0"],
    "rpm": ["webkit2gtk4.1", "gtk3"],
}
# How many differences a message lists.
SHOWN = 20


def refuse(reason: str) -> NoReturn:
    sys.exit(f"release: {reason}")


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def over_budget(artifacts: Sequence[Mapping[str, Any]]) -> list[str]:
    """One line for each installer above D1, with its exact size."""

    return [
        f"D1 MISS: {a['file']} is {a['bytes']} bytes, {a['bytes'] - INSTALLER_BUDGET_BYTES} "
        f"over the budget of {INSTALLER_BUDGET_BYTES} bytes"
        for a in artifacts
        if a["bytes"] > INSTALLER_BUDGET_BYTES
    ]


def tool(*command: str) -> str:
    try:
        done = subprocess.run(command, capture_output=True, text=True)
    except OSError:
        # `npm` of Windows is a script, which only the shell finds.
        done = subprocess.run(" ".join(command), capture_output=True, text=True, shell=True)
    lines = done.stdout.strip().splitlines()
    return lines[0] if done.returncode == 0 and lines else "unavailable"


def measure(build: str, target: str, formats: list[str], contents: Path, second: bool) -> None:
    system, arch = build.split("-", 1)
    bundles = Path("target") / target / "release" / "bundle"
    out = Path("target") / "release-bundles" / build
    out.mkdir(parents=True, exist_ok=True)
    artifacts = []
    for kind in formats:
        found = sorted(p for p in (bundles / kind).glob("*" + SUFFIX[kind]) if p.is_file())
        if len(found) != 1:
            refuse(
                f"{build}/{kind}: expected exactly one *{SUFFIX[kind]} under {bundles / kind}, "
                f"found {len(found)}"
            )
        data = found[0].read_bytes()
        name, sha = found[0].name, hashlib.sha256(data).hexdigest()
        listed = contents / f"{kind}.json"
        if not listed.is_file():
            refuse(f"{build}/{kind}: no list of what is in the installer")
        if not second:
            (out / name).write_bytes(data)
            line = f"{sha}  {name}\n"
            (out / f"{name}.sha256").write_text(line, encoding="utf-8", newline="\n")
        artifacts.append(
            {
                "build": build,
                "os": system,
                "arch": arch,
                "format": kind,
                "file": name,
                "bytes": len(data),
                "sha256": sha,
                "signature": {"state": "unsigned", "reason": UNSIGNED},
                "contents": json.loads(listed.read_text(encoding="utf-8")),
            }
        )
    measured = {
        "schema": 1,
        "build": build,
        **({"second": True} if second else {}),
        "target": target,
        "bundles": formats,
        "commit": os.environ.get("RELEASE_SHA") or os.environ.get("GITHUB_SHA", ""),
        "run": {
            "id": os.environ.get("GITHUB_RUN_ID", ""),
            "attempt": os.environ.get("GITHUB_RUN_ATTEMPT", ""),
            "workflow": WORKFLOW,
            "ref": os.environ.get("GITHUB_REF", ""),
        },
        "source_date_epoch": os.environ.get("SOURCE_DATE_EPOCH", ""),
        "builder": {
            "runner_label": os.environ.get("RUNNER_LABEL", ""),
            "image_os": os.environ.get("ImageOS", ""),
            "image_version": os.environ.get("ImageVersion", ""),
        },
        "toolchain": {
            "rust": tool("rustc", "--version"),
            "node": tool("node", "--version"),
            "npm": tool("npm", "--version"),
            "python": platform.python_version(),
        },
        "lockfiles": {name: digest(path) for name, path in LOCKFILES.items()},
        "artifacts": artifacts,
    }
    text = json.dumps(measured, indent=2) + "\n"
    (out / "measure.json").write_text(text, encoding="utf-8", newline="\n")
    for artifact in artifacts:
        size, kind = artifact["bytes"], artifact["format"]
        print(f"{artifact['file']:<34} {kind:<8} {size:>12} bytes / {INSTALLER_BUDGET_BYTES}")
    missed = over_budget(artifacts)
    if missed:
        print("\n".join(missed))
        sys.exit(1)


def differences(first: Mapping[str, Any], second: Mapping[str, Any]) -> list[str]:
    """What differs between the two builds of one system and is not declared (SPEC-0015-R35)."""

    system = first["build"]
    found = []
    for name in TOOLS:
        one, other = first["toolchain"][name], second["toolchain"][name]
        if one != other:
            found.append(f"{system}: the version of {name}: {one!r} and {other!r}")
    for name in LOCKFILES:
        one, other = first["lockfiles"][name], second["lockfiles"][name]
        if one != other:
            found.append(f"{system}: the {name} lock file: {one[:12]} and {other[:12]}")
    twins = {artifact["format"]: artifact for artifact in second["artifacts"]}
    for artifact in first["artifacts"]:
        kind, twin = artifact["format"], twins[artifact["format"]]
        name = artifact["file"]
        if name != twin["file"]:
            found.append(f"{name}: the second build calls it {twin['file']}")
        if artifact["sha256"] != twin["sha256"] and kind not in DECLARED:
            one, other = artifact["sha256"][:12], twin["sha256"][:12]
            found.append(f"{name}: the installer itself: {one} and {other}")
        files, others = artifact["contents"]["files"], twin["contents"]["files"]
        ours, theirs = set(artifact["contents"]["ours"]), set(twin["contents"]["ours"])
        for inside in sorted(ours ^ theirs):
            found.append(f"{name}: {inside}: a file of Seeky in one build only")
        patterns = MADE_BY_THE_PACKER.get(kind, {})
        for inside in sorted(set(files) | set(others)):
            one, other = files.get(inside), others.get(inside)
            made = any(payload.matches(inside, pattern) for pattern in patterns)
            if one == other or (one and other and made and inside not in ours | theirs):
                continue
            found.append(f"{name}: {inside}: {_short(one)} and {_short(other)}")
    return found


def _short(entry: Mapping[str, Any] | None) -> str:
    if entry is None:
        return "not there"
    if "link" in entry:
        return f"a link to {entry['link']}"
    return entry["sha256"][:12] + (" (may be run)" if entry.get("run") else "")


def compare(pairs: Sequence[tuple[Mapping[str, Any], Mapping[str, Any]]]) -> None:
    """Refuse with every difference between the first and the second build of each system."""

    found: list[str] = []
    images = []
    for first, second in pairs:
        here = differences(first, second)
        one, other = (build["builder"]["image_version"] for build in (first, second))
        if here and one != other:
            images.append(
                f"the two builds had different versions of the image ({one}, {other}): "
                "start all jobs again"
            )
        found += here
    if found:
        more = [f"and {len(found) - SHOWN} more"] if len(found) > SHOWN else []
        refuse("\n".join(["the two builds differ:", *found[:SHOWN], *more, *images]))


def reproducibility(first: Mapping[str, Any], second: Mapping[str, Any]) -> dict[str, str]:
    """What the record says of two artifacts that `compare` let pass."""

    if first["sha256"] == second["sha256"]:
        return {"status": "reproduced"}
    return {"status": "declared_differences", "cause": DECLARED[first["format"]]}


def build_entry(first: Mapping[str, Any], second: Mapping[str, Any]) -> dict[str, Any]:
    system, arch = first["build"].split("-", 1)
    builder, run = first["builder"], first["run"]
    return {
        "id": first["build"],
        "os": system,
        "arch": arch,
        "target": first["target"],
        "formats": first["bundles"],
        "toolchain": {name: first["toolchain"][name] for name in TOOLS},
        "lockfiles": {name: first["lockfiles"][name] for name in LOCKFILES},
        "builder": {
            "workflow": run["workflow"],
            "run": run["id"],
            "attempt": run["attempt"],
            "image": builder["runner_label"],
            "image_version": builder["image_version"],
            "second_image_version": second["builder"]["image_version"],
        },
        "source_date_epoch": int(first["source_date_epoch"]),
    }


def asset_trust(version: str) -> dict[str, str]:
    """The list of models that is compiled into the program (SPEC-0015 R17, R18)."""

    content = MANIFEST.read_bytes()
    manifest = json.loads(content)
    minimum = manifest["minimum_app_version"]
    if _numbers(minimum) > _numbers(version):
        refuse(f"the manifest asks for Seeky {minimum} or newer, and this is {version}")
    return {
        "channel": manifest["channel"],
        "manifest_id": manifest["manifest_id"],
        "minimum_app_version": minimum,
        "manifest_sha256": hashlib.sha256(content).hexdigest(),
        "asset_release": f"assets-{manifest['manifest_id']}",
    }


def _numbers(version: str) -> tuple[int, ...]:
    return tuple(map(int, version.split(".")))


def record(
    version: str,
    tag: str,
    commit: str,
    builds: Sequence[Mapping[str, Any]],
    artifacts: Sequence[Mapping[str, Any]],
) -> str:
    """The text of `release.json`. The same builds give the same bytes (SPEC-0015-R7)."""

    pins = json.loads(PINS.read_text(encoding="utf-8"))
    entries = []
    for artifact in artifacts:
        contents = artifact["contents"]
        entries.append(
            {
                "build": artifact["build"],
                "os": artifact["os"],
                "arch": artifact["arch"],
                "format": artifact["format"],
                "file": artifact["file"],
                "bytes": artifact["bytes"],
                "sha256": artifact["sha256"],
                "minimum_os": MINIMUM_OS[artifact["os"]],
                "minimum_os_verified": False,
                "needs": NEEDS[artifact["format"]],
                "signature": {
                    "state": artifact["signature"]["state"],
                    "reason": artifact["signature"]["reason"],
                },
                "files": {
                    name: contents["files"][name]["sha256"] for name in sorted(contents["ours"])
                },
                "reproducibility": artifact["reproducibility"],
            }
        )
    whole = {
        "schema": 1,
        "product": "seeky",
        "version": version,
        "channel": CHANNEL,
        "tag": tag,
        "commit": commit,
        "pdfium": pins["pdfium"]["version"],
        "builds": list(builds),
        "asset_trust": asset_trust(version),
        "artifacts": entries,
    }
    return json.dumps(whole, indent=2, ensure_ascii=False) + "\n"


def refuse_traces(name: str, text: str) -> None:
    """Refuse a text of the release with a secret or a folder of this machine (SPEC-0015-R30)."""

    traces = payload.traces_of_the_builder(text.encode("utf-8"), [Path.cwd(), Path.home()])
    # Without the folder itself, which would then stand in the public log.
    found = sorted({trace.split(":")[0] for trace in traces})
    if found:
        refuse(f"{name} has {' and '.join(found)}")


def main(arguments: Sequence[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    measuring = commands.add_parser("measure")
    measuring.add_argument("--build", required=True)
    measuring.add_argument("--target", required=True)
    measuring.add_argument("--formats", required=True)
    measuring.add_argument("--contents", type=Path, required=True)
    measuring.add_argument("--second", action="store_true")
    given = parser.parse_args(arguments)
    formats = [kind for kind in given.formats.split(",") if kind]
    measure(given.build, given.target, formats, given.contents, given.second)


if __name__ == "__main__":
    main()
