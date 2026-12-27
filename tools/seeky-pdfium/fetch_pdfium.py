"""Fetch and stage the pinned PDFium library a Seeky installer ships.

Seeky ships PDFium as a Tier-0 extraction dependency so that filename and
lexical search work on a machine with no network and no provisioned asset
(SPEC-0013-R24, SPEC-0015-R2). The shared library is *not* committed: it is
downloaded at packaging time from a hash-pinned upstream release, verified, and
staged where the Tauri bundle picks it up and the engine resolves it from the
application directory (never from `PATH`, the current directory, or a Gety
installation: SPEC-0013-R22, R24).

Both the downloaded archive and the extracted library are pinned by byte size
and SHA-256 in `pins.json`, so a re-tagged or tampered archive is refused, and
an archive that holds a different library than the reviewed one is refused too.
The archive digest is the upstream one: `bblanchon/pdfium-binaries` publishes a
SHA-256 for every release asset (`release.json` of each release names the version).

Internal tooling (ADR-0008): never a workspace member, never shipped, stdlib
only, and the only network access is a `GET` of a pinned `https://` URL.

    python tools/seeky-pdfium/fetch_pdfium.py --host
    python tools/seeky-pdfium/fetch_pdfium.py --target macos-arm64 --dry-run
    python tools/seeky-pdfium/fetch_pdfium.py --all --json

Exit codes: `0` success, `1` a digest/library/check rule failed, `2` usage,
`3` an input could not be read or written.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import sys
import tarfile
import urllib.request
from pathlib import Path
from typing import Callable, Iterable, Sequence

TOOL_DIR = Path(__file__).resolve().parent
REPO_ROOT = TOOL_DIR.parents[1]

PINS_FILE = TOOL_DIR / "pins.json"
DEFAULT_DEST = REPO_ROOT / "apps" / "desktop" / "src-tauri" / "resources" / "pdfium"
DEFAULT_CACHE = REPO_ROOT / "target" / "pdfium-cache"

#: Fixed product token on the only request this tool makes. It carries no user,
#: machine, or installation identifier (the same rule the provisioner follows,
#: SPEC-0013-R15).
USER_AGENT = "seeky-pdfium-fetch/1 (packaging tool)"

#: Release-tool build ids (`tools/seeky-release`) to a pinned target id, so one
#: matrix value names the same platform in both tools.
ALIASES = {
    "windows-x86_64": "windows-x64",
    "windows-aarch64": "windows-arm64",
    "macos-aarch64": "macos-arm64",
    "macos-x86_64": "macos-x64",
    "linux-x86_64": "linux-x64",
}

_HOST_TARGETS = {
    ("windows", "x86_64"): "windows-x64",
    ("windows", "aarch64"): "windows-arm64",
    ("macos", "x86_64"): "macos-x64",
    ("macos", "aarch64"): "macos-arm64",
    ("linux", "x86_64"): "linux-x64",
}

_MACHINES = {
    "amd64": "x86_64",
    "x86_64": "x86_64",
    "x64": "x86_64",
    "arm64": "aarch64",
    "aarch64": "aarch64",
}

_SHA256 = re.compile(r"^[0-9a-f]{64}$")

E_USAGE = "E_USAGE"
E_PINS_INVALID = "E_PINS_INVALID"
E_TARGET_UNSUPPORTED = "E_TARGET_UNSUPPORTED"
E_IO = "E_IO"
E_DOWNLOAD = "E_DOWNLOAD"
E_DIGEST_MISMATCH = "E_DIGEST_MISMATCH"
E_MEMBER_MISSING = "E_MEMBER_MISSING"
E_CHECK_FAILED = "E_CHECK_FAILED"

_EXIT_CODES = {
    E_USAGE: 2,
    E_TARGET_UNSUPPORTED: 2,
    E_IO: 3,
    E_DOWNLOAD: 3,
    E_PINS_INVALID: 3,
    E_DIGEST_MISMATCH: 1,
    E_MEMBER_MISSING: 1,
    E_CHECK_FAILED: 1,
}

#: A fetcher writes the URL body to `destination`, failing when it would exceed
#: `max_bytes`. Injected so tests never touch the network.
Fetcher = Callable[[str, Path, int], None]

CHUNK = 1024 * 1024


class PdfiumError(Exception):
    """A typed failure: a stable `code` and a message with no host path."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(message)
        self.code = code
        self.message = message

    @property
    def exit_code(self) -> int:
        return _EXIT_CODES.get(self.code, 1)


# --------------------------------------------------------------------------
# Pins
# --------------------------------------------------------------------------


def _fail(code: str, message: str) -> PdfiumError:
    return PdfiumError(code, message)


def _strict_object(value: object, keys: set[str], where: str) -> dict:
    if not isinstance(value, dict):
        raise _fail(E_PINS_INVALID, f"{where} must be a JSON object")
    unknown = set(value) - keys
    missing = keys - set(value)
    if unknown:
        raise _fail(E_PINS_INVALID, f"{where} has unknown field {sorted(unknown)[0]}")
    if missing:
        raise _fail(E_PINS_INVALID, f"{where} is missing {sorted(missing)[0]}")
    return value


def _positive_int(value: object, where: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or value <= 0:
        raise _fail(E_PINS_INVALID, f"{where} must be a positive integer")
    return value


def _digest(value: object, where: str) -> str:
    if not isinstance(value, str) or not _SHA256.match(value):
        raise _fail(E_PINS_INVALID, f"{where} must be 64 lowercase hexadecimal characters")
    return value


def _file_name(value: object, where: str) -> str:
    if (
        not isinstance(value, str)
        or not value
        or "/" in value
        or "\\" in value
        or value in (".", "..")
    ):
        raise _fail(E_PINS_INVALID, f"{where} must be a plain file name")
    return value


def _archive_path(value: object, where: str) -> str:
    if not isinstance(value, str) or not value:
        raise _fail(E_PINS_INVALID, f"{where} must be a relative POSIX path")
    parts = value.replace("\\", "/").split("/")
    if value.startswith("/") or any(part in ("", ".", "..") for part in parts):
        raise _fail(E_PINS_INVALID, f"{where} must be a relative POSIX path without '..'")
    return "/".join(parts)


def _text(value: object, where: str) -> str:
    if not isinstance(value, str) or not value:
        raise _fail(E_PINS_INVALID, f"{where} must be a non-empty string")
    return value


def load_pins(path: Path | None = None) -> dict:
    """Load and strictly validate the pin table (no network, no defaults)."""

    source = PINS_FILE if path is None else path
    try:
        raw = source.read_text(encoding="utf-8")
    except OSError as exc:
        raise _fail(E_IO, f"cannot read the pin table ({exc.strerror or 'I/O error'})")
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise _fail(E_PINS_INVALID, f"the pin table is not valid JSON (line {exc.lineno})")

    root = _strict_object(data, {"schema", "pdfium", "targets"}, "pins")
    if root["schema"] != 1 or isinstance(root["schema"], bool):
        raise _fail(E_PINS_INVALID, "pins.schema must be 1")

    pdfium = _strict_object(
        root["pdfium"],
        {"version", "release", "base_url", "upstream", "binaries", "license"},
        "pins.pdfium",
    )
    version = _text(pdfium["version"], "pins.pdfium.version")
    base_url = _text(pdfium["base_url"], "pins.pdfium.base_url")
    if not base_url.startswith("https://"):
        raise _fail(E_PINS_INVALID, "pins.pdfium.base_url must be an https URL")
    if not base_url.rstrip("/").endswith("/" + version):
        raise _fail(
            E_PINS_INVALID,
            "pins.pdfium.base_url must end with the pinned version, so one field names the release",
        )

    targets = root["targets"]
    if not isinstance(targets, dict) or not targets:
        raise _fail(E_PINS_INVALID, "pins.targets must be a non-empty object")

    resolved: dict[str, dict] = {}
    for target_id, entry in targets.items():
        where = f"pins.targets.{target_id}"
        if not isinstance(target_id, str) or not target_id:
            raise _fail(E_PINS_INVALID, "a target id must be a non-empty string")
        target = _strict_object(entry, {"os", "arch", "archive", "library"}, where)
        if target["os"] not in ("windows", "macos", "linux"):
            raise _fail(E_PINS_INVALID, f"{where}.os must be windows, macos, or linux")
        if target["arch"] not in ("x86_64", "aarch64"):
            raise _fail(E_PINS_INVALID, f"{where}.arch must be x86_64 or aarch64")
        archive = _strict_object(target["archive"], {"file", "bytes", "sha256"}, f"{where}.archive")
        library = _strict_object(
            target["library"],
            {"archive_path", "file", "bytes", "sha256"},
            f"{where}.library",
        )
        archive_file = _file_name(archive["file"], f"{where}.archive.file")
        resolved[target_id] = {
            "id": target_id,
            "os": target["os"],
            "arch": target["arch"],
            "archive": {
                "file": archive_file,
                "bytes": _positive_int(archive["bytes"], f"{where}.archive.bytes"),
                "sha256": _digest(archive["sha256"], f"{where}.archive.sha256"),
                "url": f"{base_url.rstrip('/')}/{archive_file}",
            },
            "library": {
                "archive_path": _archive_path(
                    library["archive_path"], f"{where}.library.archive_path"
                ),
                "file": _file_name(library["file"], f"{where}.library.file"),
                "bytes": _positive_int(library["bytes"], f"{where}.library.bytes"),
                "sha256": _digest(library["sha256"], f"{where}.library.sha256"),
            },
        }

    return {
        "schema": 1,
        "pdfium": {
            "version": version,
            "release": _text(pdfium["release"], "pins.pdfium.release"),
            "base_url": base_url,
            "upstream": _text(pdfium["upstream"], "pins.pdfium.upstream"),
            "binaries": _text(pdfium["binaries"], "pins.pdfium.binaries"),
            "license": _text(pdfium["license"], "pins.pdfium.license"),
        },
        "targets": resolved,
    }


# --------------------------------------------------------------------------
# Target selection
# --------------------------------------------------------------------------


def normalize_target(name: str) -> str:
    """Accept a pin id or a release-tool build id and return the pin id."""

    key = name.strip().lower()
    return ALIASES.get(key, key)


def host_target() -> str:
    if sys.platform.startswith("win"):
        os_name = "windows"
    elif sys.platform == "darwin":
        os_name = "macos"
    elif sys.platform.startswith("linux"):
        os_name = "linux"
    else:
        raise _fail(E_TARGET_UNSUPPORTED, f"no pinned PDFium target for {sys.platform}")
    machine = platform.machine().lower()
    arch = _MACHINES.get(machine)
    if arch is None:
        raise _fail(E_TARGET_UNSUPPORTED, f"no pinned PDFium target for machine {machine!r}")
    target = _HOST_TARGETS.get((os_name, arch))
    if target is None:
        raise _fail(E_TARGET_UNSUPPORTED, f"no pinned PDFium target for {os_name}/{arch}")
    return target


# --------------------------------------------------------------------------
# Hashing, downloading, staging
# --------------------------------------------------------------------------


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(CHUNK), b""):
            digest.update(block)
    return digest.hexdigest()


def verify_file(path: Path, expected_bytes: int, expected_sha256: str, what: str) -> str:
    """Verify size and SHA-256; `what` names the artifact, never a path."""

    try:
        size = path.stat().st_size
        actual = sha256_file(path)
    except OSError as exc:
        raise _fail(E_IO, f"{what}: cannot be read ({exc.strerror or 'I/O error'})")
    if size != expected_bytes or actual != expected_sha256:
        raise _fail(
            E_DIGEST_MISMATCH,
            f"{what}: expected {expected_bytes} bytes / {expected_sha256}, "
            f"got {size} bytes / {actual}",
        )
    return actual


def _urllib_fetch(url: str, destination: Path, max_bytes: int) -> None:
    """The only production fetcher: one `GET`, `https://` only, bounded."""

    if not url.startswith("https://"):
        raise _fail(E_DOWNLOAD, "refusing a non-https download")
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    written = 0
    try:
        with urllib.request.urlopen(request, timeout=60) as response:  # noqa: S310 - https only
            status = getattr(response, "status", 200)
            if status != 200:
                raise _fail(E_DOWNLOAD, f"the download returned HTTP {status}")
            if not response.geturl().startswith("https://"):
                raise _fail(E_DOWNLOAD, "refusing a redirect away from https")
            declared = response.headers.get("Content-Length")
            if declared is not None and declared.isdigit() and int(declared) > max_bytes:
                raise _fail(E_DOWNLOAD, "the download is larger than the pinned archive")
            with destination.open("wb") as handle:
                for block in iter(lambda: response.read(CHUNK), b""):
                    written += len(block)
                    if written > max_bytes:
                        raise _fail(E_DOWNLOAD, "the download is larger than the pinned archive")
                    handle.write(block)
    except PdfiumError:
        raise
    except OSError as exc:
        raise _fail(E_DOWNLOAD, f"the download failed ({exc.strerror or type(exc).__name__})")


def ensure_archive(
    pins_entry: dict,
    cache_dir: Path,
    fetch: Fetcher | None = None,
) -> tuple[Path, str]:
    """Return the verified cached archive and whether it was a hit or a miss.

    A cache entry that does not match the pin is deleted and re-downloaded; a
    cache is never trusted on existence alone.
    """

    fetcher = _urllib_fetch if fetch is None else fetch
    archive = pins_entry["archive"]
    cached = cache_dir / archive["file"]
    if cached.is_file():
        try:
            verify_file(cached, archive["bytes"], archive["sha256"], f"archive {archive['file']}")
        except PdfiumError as exc:
            if exc.code != E_DIGEST_MISMATCH:
                raise
            cached.unlink(missing_ok=True)
        else:
            return cached, "hit"

    try:
        cache_dir.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise _fail(E_IO, f"cannot create the download cache ({exc.strerror or 'I/O error'})")

    partial = cached.with_name(cached.name + ".part")
    try:
        fetcher(archive["url"], partial, archive["bytes"])
        verify_file(partial, archive["bytes"], archive["sha256"], f"archive {archive['file']}")
        os.replace(partial, cached)
    except BaseException:
        partial.unlink(missing_ok=True)
        raise
    return cached, "miss"


def _find_member(archive: tarfile.TarFile, archive_path: str) -> tarfile.TarInfo:
    wanted = archive_path.replace("\\", "/")
    for name in archive.getnames():
        candidate = name.replace("\\", "/")
        while candidate.startswith("./"):
            candidate = candidate[2:]
        if candidate == wanted:
            return archive.getmember(name)
    raise _fail(E_MEMBER_MISSING, f"the archive does not hold {archive_path}")


def stage_library(archive_path: Path, pins_entry: dict, dest_dir: Path) -> str:
    """Extract the pinned library and atomically place it where the app looks.

    Only the one named member is read (no whole-archive extraction, so a
    hostile archive cannot write outside the staging directory), and the
    extracted bytes are verified against the library pin before the rename.
    """

    library = pins_entry["library"]
    try:
        dest_dir.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise _fail(E_IO, f"cannot create the staging directory ({exc.strerror or 'I/O error'})")

    partial = dest_dir / (library["file"] + ".part")
    try:
        try:
            with tarfile.open(archive_path, "r:*") as tar:
                member = _find_member(tar, library["archive_path"])
                if not member.isfile():
                    raise _fail(E_MEMBER_MISSING, f"{library['archive_path']} is not a file")
                handle = tar.extractfile(member)
                if handle is None:
                    raise _fail(E_MEMBER_MISSING, f"{library['archive_path']} cannot be read")
                with handle, partial.open("wb") as out:
                    shutil.copyfileobj(handle, out, CHUNK)
        except tarfile.TarError as exc:
            raise _fail(E_MEMBER_MISSING, f"the archive is not a valid tarball ({exc})")
        digest = verify_file(
            partial, library["bytes"], library["sha256"], f"library {library['file']}"
        )
        os.replace(partial, dest_dir / library["file"])
    except BaseException:
        partial.unlink(missing_ok=True)
        raise
    return digest


def check_library(dest_dir: Path, pins_entry: dict) -> dict:
    """Report `ok`, `missing`, or `mismatch` for a staged library."""

    library = pins_entry["library"]
    path = dest_dir / library["file"]
    if not path.is_file():
        return {"state": "missing"}
    size = path.stat().st_size
    digest = sha256_file(path)
    state = "ok" if size == library["bytes"] and digest == library["sha256"] else "mismatch"
    return {"state": state, "bytes": size, "sha256": digest}


# --------------------------------------------------------------------------
# Command line
# --------------------------------------------------------------------------


def _display(path: Path) -> str:
    """A repository-relative path when possible, so logs carry no host path."""

    try:
        return path.relative_to(REPO_ROOT).as_posix()
    except ValueError:
        return path.as_posix()


def _select_targets(args: argparse.Namespace, pins: dict) -> list[str]:
    available = pins["targets"]
    selected = [name for name in (args.all, args.host, bool(args.target)) if name]
    if len(selected) > 1:
        raise _fail(E_USAGE, "use one of --all, --host, or --target")
    if args.all:
        chosen = list(available)
    elif args.target:
        chosen = []
        for raw in args.target:
            for name in raw.split(","):
                normalized = normalize_target(name)
                if not normalized:
                    continue
                if normalized not in available:
                    raise _fail(
                        E_USAGE,
                        f"unknown target {name!r}; choose from {', '.join(sorted(available))}",
                    )
                chosen.append(normalized)
    else:
        chosen = [host_target()]
    if not chosen:
        raise _fail(E_USAGE, "no target selected")
    return sorted(set(chosen))


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="fetch_pdfium.py",
        description="Fetch, verify, and stage the pinned PDFium library for packaging.",
    )
    parser.add_argument(
        "--target",
        action="append",
        metavar="ID",
        help="pin id or release-tool build id (repeatable, comma-separated)",
    )
    parser.add_argument("--all", action="store_true", help="every pinned target")
    parser.add_argument(
        "--host",
        action="store_true",
        help="the build host's target (the default when nothing else is selected)",
    )
    parser.add_argument(
        "--dest",
        type=Path,
        default=DEFAULT_DEST,
        help="staging directory the Tauri bundle ships (resources/pdfium)",
    )
    parser.add_argument(
        "--cache",
        type=Path,
        default=DEFAULT_CACHE,
        help="verified archive cache (default: target/pdfium-cache)",
    )
    parser.add_argument("--pins", type=Path, default=None, help="pin table to use")
    parser.add_argument("--dry-run", action="store_true", help="print the plan; fetch nothing")
    parser.add_argument(
        "--check",
        action="store_true",
        help="verify the staged libraries against the pins; change nothing",
    )
    parser.add_argument("--json", action="store_true", help="emit one canonical JSON document")
    return parser


def _result(target_id: str, pins_entry: dict, state: str, **extra: object) -> dict:
    result = {
        "target": target_id,
        "os": pins_entry["os"],
        "arch": pins_entry["arch"],
        "state": state,
        "archive": {
            "file": pins_entry["archive"]["file"],
            "bytes": pins_entry["archive"]["bytes"],
            "sha256": pins_entry["archive"]["sha256"],
        },
        "library": {
            "file": pins_entry["library"]["file"],
            "bytes": pins_entry["library"]["bytes"],
            "sha256": pins_entry["library"]["sha256"],
        },
    }
    result.update(extra)
    return result


def _write_results(results: Iterable[dict], pins: dict, as_json: bool, stream) -> None:
    results = list(results)
    if as_json:
        payload = {
            "schema": 1,
            "pdfium_version": pins["pdfium"]["version"],
            "results": results,
        }
        stream.write(json.dumps(payload, sort_keys=True, separators=(",", ":")) + "\n")
        return
    for result in results:
        library = result["library"]
        archive = result["archive"]
        if result["state"] == "planned":
            stream.write(
                f"pdfium[{result['target']}]: planned {library['file']} "
                f"{library['bytes']} bytes sha256={library['sha256']} "
                f"from {archive['file']} {archive['bytes']} bytes "
                f"sha256={archive['sha256']} ({pins['pdfium']['version']})\n"
            )
        elif result["state"] == "staged":
            stream.write(
                f"pdfium[{result['target']}]: staged {library['file']} "
                f"{library['bytes']} bytes sha256={library['sha256']} "
                f"-> {result.get('destination', '')}\n"
            )
        else:
            measured = ""
            if "bytes" in result:
                measured = f" {result['bytes']} bytes sha256={result['sha256']}"
            stream.write(f"pdfium[{result['target']}]: {result['state']}{measured}\n")


def run(
    argv: Sequence[str] | None = None,
    *,
    fetch: Fetcher | None = None,
    out=None,
    err=None,
) -> int:
    """Run one command; returns the process exit code and never raises."""

    stdout = sys.stdout if out is None else out
    stderr = sys.stderr if err is None else err
    try:
        args = _parser().parse_args(list(argv) if argv is not None else None)
        pins = load_pins(args.pins)
        targets = _select_targets(args, pins)
        dest = args.dest
        results: list[dict] = []

        if args.check:
            failed = False
            for target_id in targets:
                entry = pins["targets"][target_id]
                report = check_library(dest, entry)
                if report["state"] != "ok":
                    failed = True
                results.append(_result(target_id, entry, report["state"], **{
                    key: report[key] for key in ("bytes", "sha256") if key in report
                }))
            _write_results(results, pins, args.json, stdout)
            if failed:
                raise _fail(E_CHECK_FAILED, "a staged PDFium library is missing or stale")
            return 0

        if args.dry_run:
            for target_id in targets:
                entry = pins["targets"][target_id]
                results.append(_result(target_id, entry, "planned"))
            _write_results(results, pins, args.json, stdout)
            return 0

        for target_id in targets:
            entry = pins["targets"][target_id]
            archive, cache_state = ensure_archive(entry, args.cache, fetch)
            stage_library(archive, entry, dest)
            results.append(
                _result(
                    target_id,
                    entry,
                    "staged",
                    cache=cache_state,
                    destination=_display(dest / entry["library"]["file"]),
                )
            )
        _write_results(results, pins, args.json, stdout)
        return 0
    except PdfiumError as exc:
        stderr.write(f"{exc.code}: {exc.message}\n")
        return exc.exit_code
    except KeyboardInterrupt:
        stderr.write(f"{E_IO}: interrupted\n")
        return 3


def main(argv: Sequence[str] | None = None) -> int:
    return run(argv)


if __name__ == "__main__":
    sys.exit(main())
