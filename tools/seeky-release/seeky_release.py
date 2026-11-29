"""Emit a Seeky release record, its checksum list, and rebuild comparisons.

SPEC-0015 WP-9.1. Offline, stdlib only (Python 3.12+), internal tooling that is
never shipped (ADR-0008). It reads built artifacts, the bundle configuration,
the workspace version, CI provenance, and build-emitted trust data, and writes
`release.json` (schema 1) and `SHA256SUMS`. It never signs, never needs a key
or certificate, never publishes, and never touches the network.

The record is written deterministically: canonical field order, no wall-clock
timestamp, no host path, no user name, and no machine identifier (R7, R10,
R32). Two runs over the same inputs produce identical bytes.

Usage: python tools/seeky-release/seeky_release.py --help

Exit codes (SPEC-0015 section 4.5): 0 pass; 1 a gate failed (a checklist item
or the D1 installer budget); 2 usage error; 3 an input could not be read or a
record rule was violated.
"""

from __future__ import annotations

import argparse
import base64
import binascii
import datetime as _dt
import hashlib
import json
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Iterable, Mapping, Sequence

SCHEMA = 1
PRODUCT = "seeky"
DEFAULT_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_CONFIG = Path(__file__).resolve().parent / "release.config.json"

EXIT_OK = 0
EXIT_GATE = 1
EXIT_USAGE = 2
EXIT_INPUT = 3

# Typed failure codes (SPEC-0015 section 4.5). The set is closed: a new
# condition reuses a code rather than inventing one.
EVIDENCE_MISSING = "E_EVIDENCE_MISSING"
EVIDENCE_STALE = "E_EVIDENCE_STALE"
GATE_FAILED = "E_GATE_FAILED"
LICENSE = "E_LICENSE"
ADVISORY = "E_ADVISORY"
ARTIFACT_MISSING = "E_ARTIFACT_MISSING"
DIGEST_MISMATCH = "E_DIGEST_MISMATCH"
PROVENANCE_INCOMPLETE = "E_PROVENANCE_INCOMPLETE"
VERSION_MISMATCH = "E_VERSION_MISMATCH"
KEY_MISMATCH = "E_KEY_MISMATCH"
SIGNATURE_UNDECLARED = "E_SIGNATURE_UNDECLARED"
NOT_REPRODUCIBLE = "E_NOT_REPRODUCIBLE"
SECRET_PATTERN = "E_SECRET_PATTERN"
TOOLCHAIN_MISMATCH = "E_TOOLCHAIN_MISMATCH"
DIRTY_TREE = "E_DIRTY_TREE"
IO = "E_IO"
HELPER_UNAVAILABLE = "E_HELPER_UNAVAILABLE"
MANIFEST_REJECTED = "E_MANIFEST_REJECTED"

CODES = frozenset(
    {
        EVIDENCE_MISSING,
        EVIDENCE_STALE,
        GATE_FAILED,
        LICENSE,
        ADVISORY,
        ARTIFACT_MISSING,
        DIGEST_MISMATCH,
        PROVENANCE_INCOMPLETE,
        VERSION_MISMATCH,
        KEY_MISMATCH,
        SIGNATURE_UNDECLARED,
        NOT_REPRODUCIBLE,
        SECRET_PATTERN,
        TOOLCHAIN_MISMATCH,
        DIRTY_TREE,
        IO,
        HELPER_UNAVAILABLE,
        MANIFEST_REJECTED,
    }
)

_HEX40 = re.compile(r"^[0-9a-f]{40}$")
_HEX64 = re.compile(r"^[0-9a-f]{64}$")
_SEMVER = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$")
_FILE_NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._+-]*$")
_RUNNER = re.compile(r"^[a-z0-9][a-z0-9._-]*$")
_RUN_ID = re.compile(r"^[0-9]+$")
_TOKEN = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
# An absolute path, a drive-letter path, a UNC path, or a home directory: none
# may appear in a record (R7, R30).
_ABSOLUTE = re.compile(r"^(?:/|[A-Za-z]:[\\/]|\\\\|~[\\/])")
_HOME_SEGMENT = re.compile(r"(?:^|[\\/])(?:home|Users|root)[\\/]", re.IGNORECASE)

_CHUNK = 1024 * 1024
_ISO_DATE = re.compile(r"^(\d{4})-(\d{2})-(\d{2})$")


class ReleaseError(Exception):
    """A typed, path-free release failure (R32)."""

    def __init__(self, code: str, message: str) -> None:
        if code not in CODES:
            raise ValueError(f"unknown release error code {code!r}")
        super().__init__(message)
        self.code = code
        self.message = message

    def as_dict(self) -> dict[str, str]:
        return {"code": self.code, "message": self.message}

    def as_json(self) -> str:
        return json.dumps(self.as_dict(), sort_keys=True, separators=(",", ":"))


def fail(code: str, message: str) -> "ReleaseError":
    return ReleaseError(code, message)


def exit_code_for(error: ReleaseError) -> int:
    """Map a typed failure to the closed exit-code set of section 4.5."""

    return EXIT_GATE if error.code == GATE_FAILED else EXIT_INPUT


# ---------------------------------------------------------------------------
# Installer matrix (SPEC-0015 section 4.1) — the only shipping artifacts.
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class Target:
    id: str
    os: str
    arch: str
    triple: str
    formats: tuple[str, ...]
    minimum_os: str
    runtime_deps: tuple[str, ...]


MATRIX: tuple[Target, ...] = (
    Target(
        "linux-x86_64",
        "linux",
        "x86_64",
        "x86_64-unknown-linux-gnu",
        ("appimage", "deb"),
        "ubuntu-22.04",
        ("libwebkit2gtk-4.1-0", "libgtk-3-0"),
    ),
    Target(
        "macos-aarch64",
        "macos",
        "aarch64",
        "aarch64-apple-darwin",
        ("dmg",),
        "12.0",
        (),
    ),
    Target(
        "macos-x86_64",
        "macos",
        "x86_64",
        "x86_64-apple-darwin",
        ("dmg",),
        "12.0",
        (),
    ),
    Target(
        "windows-aarch64",
        "windows",
        "aarch64",
        "aarch64-pc-windows-msvc",
        ("nsis",),
        "10.0.22000",
        ("webview2-evergreen",),
    ),
    Target(
        "windows-x86_64",
        "windows",
        "x86_64",
        "x86_64-pc-windows-msvc",
        ("msi", "nsis"),
        "10.0.17763",
        ("webview2-evergreen",),
    ),
)

TARGETS = {target.id: target for target in MATRIX}
SIGNING_KINDS = {"windows": ("authenticode",), "macos": ("apple-developer-id",)}

_EXTENSIONS = {
    "msi": (".msi",),
    "nsis": (".exe",),
    "dmg": (".dmg",),
    "appimage": (".appimage",),
    "deb": (".deb",),
}


# ---------------------------------------------------------------------------
# Small, path-free primitives.
# ---------------------------------------------------------------------------


def read_bytes(path: Path, *, what: str) -> bytes:
    """Read a whole input, reporting only its file name (R32)."""

    try:
        return path.read_bytes()
    except OSError:
        raise fail(IO, f"cannot read {what} {path.name}") from None


def read_json(path: Path, *, what: str) -> Any:
    raw = read_bytes(path, what=what)
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        raise fail(IO, f"{what} {path.name} is not UTF-8") from None
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        raise fail(IO, f"{what} {path.name} is not valid JSON") from None


def read_toml(path: Path, *, what: str) -> Any:
    raw = read_bytes(path, what=what)
    try:
        return tomllib.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError):
        raise fail(IO, f"{what} {path.name} is not valid TOML") from None


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path, *, what: str = "artifact") -> tuple[str, int]:
    """Return the SHA-256 and exact byte count of a file on disk (R5, R9)."""

    digest = hashlib.sha256()
    size = 0
    try:
        with path.open("rb") as handle:
            while True:
                block = handle.read(_CHUNK)
                if not block:
                    break
                size += len(block)
                digest.update(block)
    except OSError:
        raise fail(IO, f"cannot read {what} {path.name}") from None
    return digest.hexdigest(), size


def canonical_json_bytes(value: Any) -> bytes:
    """Compact, key-sorted JSON matching `seeky-bench`'s canonical snapshot."""

    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode(
        "utf-8"
    )


def record_json(record: Mapping[str, Any]) -> str:
    """Canonical field order, two-space indent, one trailing LF, no timestamp."""

    return json.dumps(record, indent=2, ensure_ascii=False) + "\n"


def resolve(root: Path, path: Path) -> Path:
    return path if path.is_absolute() else root / path


# ---------------------------------------------------------------------------
# Version single-sourcing (R8).
# ---------------------------------------------------------------------------


def semver_key(version: str) -> tuple[int, int, int, int, str]:
    match = _SEMVER.match(version)
    if not match:
        raise fail(VERSION_MISMATCH, f"{version!r} is not a semantic version")
    major, minor, patch, pre = match.groups()
    # A pre-release sorts before the release with the same triple.
    return (int(major), int(minor), int(patch), 0 if pre else 1, pre or "")


def check_version_increases(version: str, published: Iterable[str]) -> None:
    candidate = semver_key(version)
    for older in sorted(published, key=semver_key):
        if semver_key(older) >= candidate:
            raise fail(
                VERSION_MISMATCH,
                f"version {version} does not increase over published {older}",
            )


@dataclass(frozen=True)
class VersionSources:
    workspace: str
    frontend: str
    bundle: str | None
    bundle_uses_workspace: bool


def read_version_sources(root: Path) -> VersionSources:
    workspace_manifest = root / "Cargo.toml"
    workspace = read_toml(workspace_manifest, what="workspace manifest")
    try:
        version = workspace["workspace"]["package"]["version"]
    except (KeyError, TypeError):
        raise fail(VERSION_MISMATCH, "Cargo.toml has no [workspace.package] version") from None
    if not isinstance(version, str):
        raise fail(VERSION_MISMATCH, "the workspace version is not a string")

    frontend = read_json(root / "apps" / "desktop" / "package.json", what="frontend manifest")
    frontend_version = frontend.get("version") if isinstance(frontend, dict) else None
    if not isinstance(frontend_version, str):
        raise fail(VERSION_MISMATCH, "apps/desktop/package.json has no version")

    bundle_path = root / "apps" / "desktop" / "src-tauri" / "tauri.conf.json"
    bundle = read_json(bundle_path, what="bundle configuration")
    bundle_version = bundle.get("version") if isinstance(bundle, dict) else None
    if bundle_version is not None and not isinstance(bundle_version, str):
        raise fail(VERSION_MISMATCH, "the bundle configuration version is not a string")

    desktop_manifest = read_toml(
        root / "apps" / "desktop" / "src-tauri" / "Cargo.toml", what="desktop manifest"
    )
    package = desktop_manifest.get("package", {})
    uses_workspace = package.get("version") == {"workspace": True}
    if not uses_workspace and "version" in package:
        raise fail(
            VERSION_MISMATCH,
            "apps/desktop/src-tauri/Cargo.toml duplicates the version literal",
        )
    return VersionSources(
        workspace=version,
        frontend=frontend_version,
        bundle=bundle_version,
        bundle_uses_workspace=uses_workspace,
    )


def validate_version_sources(sources: VersionSources) -> None:
    """The workspace version is the only source (R8, section 4.6)."""

    if sources.frontend != sources.workspace:
        raise fail(
            VERSION_MISMATCH,
            f"apps/desktop/package.json ({sources.frontend}) disagrees with "
            f"the workspace version ({sources.workspace})",
        )
    if sources.bundle is not None and sources.bundle != sources.workspace:
        raise fail(
            VERSION_MISMATCH,
            f"the bundle configuration ({sources.bundle}) disagrees with "
            f"the workspace version ({sources.workspace})",
        )
    if not sources.bundle_uses_workspace:
        raise fail(
            VERSION_MISMATCH,
            "apps/desktop/src-tauri/Cargo.toml must inherit version.workspace",
        )


# ---------------------------------------------------------------------------
# Git state (R8): clean tree, tag `v<version>` at the release commit.
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class GitState:
    head: str
    tag_commit: str | None
    dirty: bool


def _git(root: Path, *args: str) -> str:
    try:
        completed = subprocess.run(
            ["git", "-C", str(root), *args],
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError:
        raise fail(IO, "git is not available") from None
    if completed.returncode != 0:
        raise fail(IO, "the release tree is not a git checkout")
    return completed.stdout.strip()


def read_git_state(root: Path, version: str) -> GitState:
    head = _git(root, "rev-parse", "HEAD")
    if not _HEX40.match(head):
        raise fail(IO, "git did not report a full commit")
    dirty = bool(_git(root, "status", "--porcelain", "--untracked-files=normal"))
    tag = f"v{version}"
    tag_ref = f"refs/tags/{tag}"
    try:
        tag_commit: str | None = _git(root, "rev-parse", "--verify", f"{tag_ref}^{{commit}}")
    except ReleaseError:
        tag_commit = None
    return GitState(head=head, tag_commit=tag_commit, dirty=dirty)


def check_release_identity(version: str, state: GitState) -> str:
    """Return the release commit; refuse a dirty tree or a mismatched tag."""

    if state.dirty:
        raise fail(DIRTY_TREE, "the release tree has uncommitted changes")
    if state.tag_commit is None:
        raise fail(VERSION_MISMATCH, f"tag v{version} does not exist")
    if state.tag_commit != state.head:
        raise fail(VERSION_MISMATCH, f"tag v{version} does not point at the release commit")
    return state.head


def published_versions(root: Path, *, exclude_commit: str | None = None) -> list[str]:
    """Versions already tagged in this repository (offline, no network).

    The release tag itself points at `exclude_commit`; it is the tag being
    created for this release, not a previously published version.
    """

    tags = _git(root, "tag", "--list", "v*").splitlines()
    versions: list[str] = []
    for tag in (line.strip() for line in tags):
        if not tag.startswith("v") or not _SEMVER.match(tag[1:]):
            continue
        try:
            commit = _git(root, "rev-parse", "--verify", f"{tag}^{{commit}}")
        except ReleaseError:
            continue
        if exclude_commit is not None and commit == exclude_commit:
            continue
        versions.append(tag[1:])
    return versions


# ---------------------------------------------------------------------------
# Release configuration and the pinned PDFium runtime (R2, R5, R21).
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class ReleaseConfig:
    channel: str
    signature_policy: str
    installer_budget_bytes: int
    required_locales: tuple[str, ...]
    rebuild_mode: str
    pdfium_version: str
    pdfium_libraries: Mapping[str, str]


def _strict_object(
    value: Any, *, where: str, required: Sequence[str], optional: Sequence[str] = ()
) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise fail(PROVENANCE_INCOMPLETE, f"{where} is not an object")
    allowed = set(required) | set(optional)
    unknown = sorted(set(value) - allowed)
    if unknown:
        raise fail(PROVENANCE_INCOMPLETE, f"{where} has an unknown field {unknown[0]}")
    missing = sorted(set(required) - set(value))
    if missing:
        raise fail(PROVENANCE_INCOMPLETE, f"{where} is missing the field {missing[0]}")
    return value


def _string(value: Any, *, where: str) -> str:
    if not isinstance(value, str) or not value:
        raise fail(PROVENANCE_INCOMPLETE, f"{where} must be a non-empty string")
    return value


def load_config(path: Path) -> ReleaseConfig:
    data = _strict_object(
        read_json(path, what="release configuration"),
        where="release configuration",
        required=(
            "schema",
            "channel",
            "signature_policy",
            "installer_budget_bytes",
            "required_locales",
            "rebuild_mode",
            "pdfium",
        ),
    )
    if data["schema"] != SCHEMA:
        raise fail(PROVENANCE_INCOMPLETE, "the release configuration schema is not 1")
    channel = _string(data["channel"], where="channel")
    if not _TOKEN.match(channel):
        raise fail(PROVENANCE_INCOMPLETE, "channel must be a plain token")
    policy = data["signature_policy"]
    if policy not in ("declared", "required"):
        raise fail(PROVENANCE_INCOMPLETE, "signature_policy must be declared or required")
    budget = data["installer_budget_bytes"]
    if not isinstance(budget, int) or isinstance(budget, bool) or budget <= 0:
        raise fail(PROVENANCE_INCOMPLETE, "installer_budget_bytes must be a positive integer")
    locales = data["required_locales"]
    if not isinstance(locales, list) or not locales:
        raise fail(PROVENANCE_INCOMPLETE, "required_locales must be a non-empty list")
    for locale in locales:
        if not isinstance(locale, str) or not _TOKEN.match(locale):
            raise fail(PROVENANCE_INCOMPLETE, "required_locales must be plain locale tokens")
    rebuild_mode = _string(data["rebuild_mode"], where="rebuild_mode")
    if rebuild_mode not in ("same_image", "none"):
        raise fail(PROVENANCE_INCOMPLETE, "rebuild_mode must be same_image or none")
    pdfium = _strict_object(
        data["pdfium"],
        where="pdfium",
        required=("version", "libraries"),
    )
    libraries = pdfium["libraries"]
    if not isinstance(libraries, dict) or not libraries:
        raise fail(PROVENANCE_INCOMPLETE, "pdfium.libraries must be a non-empty object")
    for os_name, library in libraries.items():
        if os_name not in {target.os for target in MATRIX}:
            raise fail(PROVENANCE_INCOMPLETE, f"pdfium.libraries.{os_name} is not a platform")
        if not isinstance(library, str) or not _FILE_NAME.match(library):
            raise fail(PROVENANCE_INCOMPLETE, f"pdfium.libraries.{os_name} is not a file name")
    return ReleaseConfig(
        channel=channel,
        signature_policy=policy,
        installer_budget_bytes=budget,
        required_locales=tuple(locales),
        rebuild_mode=rebuild_mode,
        pdfium_version=_string(pdfium["version"], where="pdfium.version"),
        pdfium_libraries=dict(libraries),
    )


# ---------------------------------------------------------------------------
# Artifacts on disk (R1, R5, R9).
# ---------------------------------------------------------------------------


def _has_extension(name: str, fmt: str) -> bool:
    lowered = name.lower()
    return any(lowered.endswith(extension) for extension in _EXTENSIONS[fmt])


def _one_file(directory: Path, *, build: str, fmt: str) -> Path:
    try:
        entries = sorted(entry for entry in directory.iterdir() if entry.is_file())
    except OSError:
        raise fail(IO, f"{build}: cannot list the {fmt} directory") from None
    if not entries:
        raise fail(ARTIFACT_MISSING, f"{build}: no {fmt} artifact was produced")
    if len(entries) > 1:
        raise fail(
            PROVENANCE_INCOMPLETE,
            f"{build}: more than one {fmt} artifact ({len(entries)} files)",
        )
    path = entries[0]
    if not _has_extension(path.name, fmt):
        raise fail(
            PROVENANCE_INCOMPLETE,
            f"{build}: {path.name} is not a {fmt} artifact",
        )
    return path


def staged_pdfium(artifacts_root: Path, target: Target, config: ReleaseConfig) -> tuple[str, int]:
    library = config.pdfium_libraries[target.os]
    path = artifacts_root / target.id / "pdfium" / library
    if not path.is_file():
        raise fail(
            ARTIFACT_MISSING,
            f"{target.id}: the bundled PDFium library {library} is missing",
        )
    return sha256_file(path, what="PDFium library")


def collect_artifacts(
    artifacts_root: Path, version: str, config: ReleaseConfig
) -> list[dict[str, Any]]:
    """Read every artifact of the matrix and recompute its digest and bytes."""

    for entry in sorted(artifacts_root.iterdir()) if artifacts_root.is_dir() else []:
        if entry.is_dir() and entry.name not in TARGETS:
            raise fail(
                PROVENANCE_INCOMPLETE,
                f"{entry.name} is not a build of the release matrix",
            )

    artifacts: list[dict[str, Any]] = []
    for target in MATRIX:
        build_root = artifacts_root / target.id
        if not build_root.is_dir():
            raise fail(ARTIFACT_MISSING, f"{target.id}: the build output is missing")
        unexpected = sorted(
            entry.name
            for entry in build_root.iterdir()
            if entry.is_dir() and entry.name not in target.formats and entry.name != "pdfium"
        )
        if unexpected:
            raise fail(
                PROVENANCE_INCOMPLETE,
                f"{target.id}: {unexpected[0]} is not in the release matrix",
            )
        pdfium_digest, pdfium_bytes = staged_pdfium(artifacts_root, target, config)
        if pdfium_bytes == 0:
            raise fail(ARTIFACT_MISSING, f"{target.id}: the PDFium library is empty")
        bundled = [
            {
                "name": "pdfium",
                "version": config.pdfium_version,
                "sha256": pdfium_digest,
            }
        ]
        for fmt in target.formats:
            path = _one_file(build_root / fmt, build=target.id, fmt=fmt)
            digest, size = sha256_file(path)
            if size == 0:
                raise fail(ARTIFACT_MISSING, f"{target.id}: {path.name} is empty")
            # R8: a file name must name exactly the release version.
            if f"_{version}_" not in path.name and f"_{version}-" not in path.name:
                raise fail(
                    VERSION_MISMATCH,
                    f"{target.id}: {path.name} does not carry version {version}",
                )
            artifacts.append(
                {
                    "os": target.os,
                    "arch": target.arch,
                    "format": fmt,
                    "build": target.id,
                    "file": path.name,
                    "bytes": size,
                    "sha256": digest,
                    "minimum_os": target.minimum_os,
                    "runtime_deps": list(target.runtime_deps),
                    "bundled": [dict(entry) for entry in bundled],
                }
            )
    return artifacts


def sha256sums_text(artifacts: Sequence[Mapping[str, Any]]) -> str:
    """`<digest>  <file>` per artifact, sorted, LF, no path and no `*` (R9)."""

    lines = [
        f"{artifact['sha256']}  {artifact['file']}"
        for artifact in sorted(artifacts, key=lambda entry: entry["file"])
    ]
    return "".join(line + "\n" for line in lines)


def d1_verdict(artifact: Mapping[str, Any], budget_bytes: int) -> dict[str, Any]:
    """Measure D1 as the exact file size (R5): never rounded, never a pass by luck."""

    size = artifact["bytes"]
    return {
        "gate": "D1",
        "artifact": artifact["file"],
        "bytes": size,
        "budget_bytes": budget_bytes,
        "verdict": "pass" if size <= budget_bytes else "miss",
    }


def d1_verdicts(artifacts: Sequence[Mapping[str, Any]], budget_bytes: int) -> list[dict[str, Any]]:
    return [d1_verdict(artifact, budget_bytes) for artifact in artifacts]


def load_expectations(path: Path) -> dict[str, dict[str, Any]]:
    """Digests reported upstream; the tool never trusts them (R9)."""

    data = _strict_object(
        read_json(path, what="digest expectations"),
        where="digest expectations",
        required=("schema", "artifacts"),
    )
    if data["schema"] != SCHEMA:
        raise fail(PROVENANCE_INCOMPLETE, "the digest expectations schema is not 1")
    if not isinstance(data["artifacts"], list):
        raise fail(PROVENANCE_INCOMPLETE, "digest expectations need an artifacts list")
    expectations: dict[str, dict[str, Any]] = {}
    for raw in data["artifacts"]:
        item = _strict_object(
            raw,
            where="a digest expectation",
            required=("file", "bytes", "sha256"),
        )
        name = _string(item["file"], where="a digest expectation file")
        if not _FILE_NAME.match(name):
            raise fail(PROVENANCE_INCOMPLETE, "a digest expectation names a path")
        expectations[name] = item
    return expectations


def check_expectations(
    artifacts: Sequence[Mapping[str, Any]], expectations: Mapping[str, Mapping[str, Any]]
) -> None:
    """Fail on any disagreement with the files the tool measured itself."""

    by_file = {artifact["file"]: artifact for artifact in artifacts}
    for name in sorted(expectations):
        expected = expectations[name]
        measured = by_file.get(name)
        if measured is None:
            raise fail(ARTIFACT_MISSING, f"expected artifact {name} was not built")
        if measured["bytes"] != expected["bytes"] or measured["sha256"] != expected["sha256"]:
            raise fail(
                DIGEST_MISMATCH,
                f"{name} does not match the reported digest and byte count",
            )


# ---------------------------------------------------------------------------
# Build provenance (R10) and the evaluation configuration hash.
# ---------------------------------------------------------------------------


def config_snapshot_hash(path: Path) -> str:
    """SHA-256 of the canonical evaluation configuration snapshot (R10).

    `seeky-bench` hashes the compact, key-sorted JSON of the combined snapshot
    (SPEC-0003 section 4.9 / R16); the committed file is pretty-printed, so the
    digest is taken over the canonical re-serialization, never over file bytes.
    """

    snapshot = read_json(path, what="evaluation configuration snapshot")
    if not isinstance(snapshot, dict) or not snapshot:
        raise fail(EVIDENCE_MISSING, "the evaluation configuration snapshot is empty")
    return sha256_bytes(canonical_json_bytes(snapshot))


def load_builds(path: Path, config_hash: str) -> list[dict[str, Any]]:
    data = _strict_object(
        read_json(path, what="build provenance"),
        where="build provenance",
        required=("schema", "builds"),
    )
    if data["schema"] != SCHEMA:
        raise fail(PROVENANCE_INCOMPLETE, "the build provenance schema is not 1")
    builds = data["builds"]
    if not isinstance(builds, list) or not builds:
        raise fail(PROVENANCE_INCOMPLETE, "build provenance has no builds")

    normalized: list[dict[str, Any]] = []
    seen: set[str] = set()
    for raw in builds:
        if not isinstance(raw, dict) or "id" not in raw:
            raise fail(PROVENANCE_INCOMPLETE, "a build entry has no id")
        build_id = raw["id"]
        if build_id not in TARGETS:
            raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} is not in the release matrix")
        if build_id in seen:
            raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} appears twice")
        seen.add(build_id)
        target = TARGETS[build_id]
        entry = _strict_object(
            raw,
            where=f"build {build_id}",
            required=(
                "id",
                "os",
                "arch",
                "target",
                "toolchain",
                "lockfiles",
                "builder",
                "command",
            ),
            optional=("config_hash",),
        )
        if (entry["os"], entry["arch"], entry["target"]) != (
            target.os,
            target.arch,
            target.triple,
        ):
            raise fail(
                VERSION_MISMATCH,
                f"build {build_id} does not name {target.triple}",
            )
        toolchain = _strict_object(
            entry["toolchain"],
            where=f"build {build_id} toolchain",
            required=("rust", "node", "npm", "python"),
        )
        for name in ("rust", "node", "npm", "python"):
            if not _TOKEN.match(_string(toolchain[name], where=f"build {build_id} toolchain")):
                raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} {name} is not a version")
        lockfiles = _strict_object(
            entry["lockfiles"],
            where=f"build {build_id} lockfiles",
            required=("cargo", "npm"),
        )
        for name in ("cargo", "npm"):
            if not _HEX64.match(str(lockfiles[name])):
                raise fail(
                    PROVENANCE_INCOMPLETE,
                    f"build {build_id} {name} lockfile digest is not SHA-256",
                )
        builder = _strict_object(
            entry["builder"],
            where=f"build {build_id} builder",
            required=("workflow", "run", "image"),
        )
        workflow = _string(builder["workflow"], where=f"build {build_id} workflow")
        if _ABSOLUTE.match(workflow) or "\\" in workflow or _HOME_SEGMENT.search(workflow):
            raise fail(
                PROVENANCE_INCOMPLETE,
                f"build {build_id} workflow must be repository-relative",
            )
        run = str(builder["run"])
        if not _RUN_ID.match(run):
            raise fail(
                PROVENANCE_INCOMPLETE,
                f"build {build_id} run identifier must be numeric (no local machine)",
            )
        image = _string(builder["image"], where=f"build {build_id} image")
        if not _RUNNER.match(image):
            raise fail(
                PROVENANCE_INCOMPLETE,
                f"build {build_id} builder image must be a public runner label",
            )
        command = _string(entry["command"], where=f"build {build_id} command")
        if "\\" in command or _ABSOLUTE.match(command):
            raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} command contains a host path")
        for fmt in target.formats:
            if fmt not in command:
                raise fail(
                    PROVENANCE_INCOMPLETE,
                    f"build {build_id} does not build the {fmt} artifact",
                )
        if "config_hash" in entry and entry["config_hash"] != config_hash:
            raise fail(
                EVIDENCE_STALE,
                f"build {build_id} config_hash does not match the evaluation snapshot",
            )
        normalized.append(
            {
                "id": build_id,
                "os": target.os,
                "arch": target.arch,
                "target": target.triple,
                "toolchain": {name: toolchain[name] for name in ("rust", "node", "npm", "python")},
                "lockfiles": {"cargo": lockfiles["cargo"], "npm": lockfiles["npm"]},
                "builder": {"workflow": workflow, "run": run, "image": image},
                "command": command,
                "config_hash": config_hash,
            }
        )

    missing = sorted(set(TARGETS) - seen)
    if missing:
        raise fail(PROVENANCE_INCOMPLETE, f"build provenance is missing {missing[0]}")

    for entry in normalized:
        # A rebuild comparison is attached later; absent one is recorded as
        # `not_run`, which the release checklist blocks (R11, R28).
        entry["reproducibility"] = {"status": "not_run"}
    return sorted(normalized, key=lambda item: item["id"])


# ---------------------------------------------------------------------------
# Rebuild comparison (R11).
# ---------------------------------------------------------------------------


def _artifact_key(path: Path, root: Path) -> str:
    return path.relative_to(root).as_posix()


def compare_builds(
    first: Path,
    second: Path,
    *,
    version: str,
    reference_run: str,
    declarations: Mapping[str, str] | None = None,
) -> dict[str, Any]:
    """Compare two builds of one commit and classify every artifact (R11)."""

    if not _RUN_ID.match(reference_run):
        raise fail(PROVENANCE_INCOMPLETE, "the reference run identifier must be numeric")
    causes = dict(declarations or {})

    first_files = _artifact_files(first)
    second_files = _artifact_files(second)
    if not first_files:
        raise fail(ARTIFACT_MISSING, "the first build produced no artifact")
    if not second_files:
        raise fail(ARTIFACT_MISSING, "the second build produced no artifact")

    differences: list[dict[str, Any]] = []
    for key in sorted(set(first_files) | set(second_files)):
        first_path = first_files.get(key)
        second_path = second_files.get(key)
        if first_path is None or second_path is None:
            differences.append(
                {
                    "file": key.split("/")[-1],
                    "build": key.split("/")[0],
                    "first_sha256": sha256_file(first_path)[0] if first_path else None,
                    "second_sha256": sha256_file(second_path)[0] if second_path else None,
                    "first_bytes": sha256_file(first_path)[1] if first_path else None,
                    "second_bytes": sha256_file(second_path)[1] if second_path else None,
                    "cause": causes.get(key),
                }
            )
            continue
        first_digest, first_size = sha256_file(first_path)
        second_digest, second_size = sha256_file(second_path)
        if first_digest == second_digest and first_size == second_size:
            continue
        differences.append(
            {
                "file": first_path.name,
                "build": key.split("/")[0],
                "first_sha256": first_digest,
                "second_sha256": second_digest,
                "first_bytes": first_size,
                "second_bytes": second_size,
                "cause": causes.get(key),
            }
        )

    undeclared = [entry for entry in differences if not entry["cause"]]
    if not differences:
        status = "reproduced"
    elif undeclared:
        status = "undeclared"
    else:
        status = "declared_differences"
    return {
        "schema": SCHEMA,
        "version": version,
        "reference_run": reference_run,
        "status": status,
        "differences": differences,
    }


def _artifact_files(root: Path) -> dict[str, Path]:
    if not root.is_dir():
        raise fail(ARTIFACT_MISSING, f"{root.name} is not a build directory")
    files: dict[str, Path] = {}
    for target in MATRIX:
        build_root = root / target.id
        if not build_root.is_dir():
            continue
        for fmt in target.formats:
            for path in sorted((build_root / fmt).glob("*")) if (build_root / fmt).is_dir() else []:
                if path.is_file():
                    files[_artifact_key(path, root)] = path
    return files


def load_declarations(path: Path) -> dict[str, str]:
    data = _strict_object(
        read_json(path, what="rebuild declarations"),
        where="rebuild declarations",
        required=("schema", "differences"),
    )
    if data["schema"] != SCHEMA:
        raise fail(PROVENANCE_INCOMPLETE, "the rebuild declarations schema is not 1")
    if not isinstance(data["differences"], list):
        raise fail(PROVENANCE_INCOMPLETE, "rebuild declarations need a differences list")
    causes: dict[str, str] = {}
    for entry in data["differences"]:
        item = _strict_object(
            entry,
            where="a rebuild declaration",
            required=("artifact", "cause"),
        )
        artifact = _string(item["artifact"], where="a rebuild declaration artifact")
        cause = _string(item["cause"], where="a rebuild declaration cause")
        if _ABSOLUTE.match(artifact) or "\\" in artifact or ".." in artifact.split("/"):
            raise fail(PROVENANCE_INCOMPLETE, "a declaration names a path, not an artifact")
        if len(cause) > 300 or "\n" in cause:
            raise fail(PROVENANCE_INCOMPLETE, "a rebuild cause must be one short line")
        causes[artifact] = cause
    return causes


def apply_rebuild(builds: Sequence[dict[str, Any]], report: Mapping[str, Any]) -> None:
    """Attach the rebuild verdict to every build entry (R11, per build)."""

    status = report.get("status")
    if status not in ("reproduced", "declared_differences", "undeclared", "not_run"):
        raise fail(NOT_REPRODUCIBLE, "the rebuild comparison has no valid status")
    if status == "undeclared":
        raise fail(NOT_REPRODUCIBLE, "a rebuild difference has no declared cause")
    if status == "not_run":
        for entry in builds:
            entry["reproducibility"] = {"status": "not_run"}
        return
    differences = report.get("differences")
    if not isinstance(differences, list):
        raise fail(NOT_REPRODUCIBLE, "the rebuild comparison has no differences list")
    if status == "reproduced" and differences:
        raise fail(NOT_REPRODUCIBLE, "a reproduced rebuild lists differences")
    by_build: dict[str, list[dict[str, Any]]] = {}
    for entry in differences:
        item = _strict_object(
            entry,
            where="a rebuild difference",
            required=(
                "file",
                "build",
                "first_sha256",
                "second_sha256",
                "first_bytes",
                "second_bytes",
            ),
            optional=("cause",),
        )
        if not item.get("cause"):
            raise fail(NOT_REPRODUCIBLE, "a rebuild difference has no declared cause")
        by_build.setdefault(str(item["build"]), []).append(dict(item))
    reference_run = report.get("reference_run")
    if not isinstance(reference_run, str) or not _RUN_ID.match(reference_run):
        raise fail(PROVENANCE_INCOMPLETE, "the rebuild comparison has no reference run")
    for entry in builds:
        own = by_build.get(entry["id"], [])
        entry["reproducibility"] = {
            "status": "declared_differences" if own else "reproduced",
            "reference_run": reference_run,
            "differences": own,
        }


# ---------------------------------------------------------------------------
# Signing declarations (R12-R16): states only, never key material.
# ---------------------------------------------------------------------------


def parse_release_date(value: str) -> _dt.date:
    match = _ISO_DATE.match(value)
    if not match:
        raise fail(PROVENANCE_INCOMPLETE, "the release date must be YYYY-MM-DD")
    try:
        return _dt.date(int(match.group(1)), int(match.group(2)), int(match.group(3)))
    except ValueError:
        raise fail(PROVENANCE_INCOMPLETE, "the release date is not a calendar date") from None


def certificate_verdict(not_after: _dt.date, release_date: _dt.date) -> tuple[str, int]:
    """`expired`, `warning` (60 days or fewer), or `current`, and days left."""

    remaining = (not_after - release_date).days
    if remaining < 0:
        return "expired", remaining
    if remaining <= 60:
        return "warning", remaining
    return "current", remaining


def _signature_fields(
    declaration: Mapping[str, Any],
    *,
    required: Sequence[str],
    optional: Sequence[str],
    artifact_file: str,
) -> dict[str, Any]:
    unknown = sorted(set(declaration) - set(required) - set(optional))
    if unknown:
        raise fail(
            SIGNATURE_UNDECLARED,
            f"{artifact_file} signature has an unknown field {unknown[0]}",
        )
    missing = sorted(set(required) - set(declaration))
    if missing:
        raise fail(
            SIGNATURE_UNDECLARED,
            f"{artifact_file} signature is missing {missing[0]}",
        )
    return dict(declaration)


def _signature_block(
    declaration: Mapping[str, Any],
    *,
    target: Target,
    artifact_file: str,
    policy: str,
    release_date: _dt.date,
) -> tuple[dict[str, Any], str | None]:
    state = declaration.get("state")
    if state not in ("signed", "unsigned"):
        raise fail(
            SIGNATURE_UNDECLARED,
            f"{artifact_file} has no explicit signature state (signed or unsigned)",
        )
    if state == "unsigned":
        block = _signature_fields(
            declaration,
            required=("state", "reason"),
            optional=(),
            artifact_file=artifact_file,
        )
        if policy == "required":
            raise fail(
                SIGNATURE_UNDECLARED,
                f"{artifact_file} is unsigned but the signature policy is required",
            )
        reason = _string(block["reason"], where=f"{artifact_file} signature reason")
        if _ABSOLUTE.match(reason) or "\\" in reason or "\n" in reason or len(reason) > 300:
            raise fail(SIGNATURE_UNDECLARED, f"{artifact_file} signature reason is not a sentence")
        return {"state": "unsigned", "reason": reason}, None

    allowed = SIGNING_KINDS.get(target.os, ())
    if not allowed:
        raise fail(
            SIGNATURE_UNDECLARED,
            f"{artifact_file}: no signing kind exists for {target.os} in 1.0",
        )
    block = _signature_fields(
        declaration,
        required=("state", "kind", "identity", "timestamped", "certificate"),
        optional=("notarized", "stapled"),
        artifact_file=artifact_file,
    )
    kind = block["kind"]
    if kind not in allowed:
        raise fail(SIGNATURE_UNDECLARED, f"{artifact_file}: {kind} is not a {target.os} signature")
    identity = _string(block["identity"], where=f"{artifact_file} signer identity")
    if not _TOKEN.match(identity.replace(" ", "")) or _ABSOLUTE.match(identity):
        raise fail(SIGNATURE_UNDECLARED, f"{artifact_file} signer identity is not a public name")
    timestamped = block["timestamped"]
    if not isinstance(timestamped, bool):
        raise fail(SIGNATURE_UNDECLARED, f"{artifact_file} timestamped must be true or false")
    notarized = block.get("notarized")
    stapled = block.get("stapled")
    if target.os == "macos":
        if notarized is not True or stapled is not True:
            raise fail(
                SIGNATURE_UNDECLARED,
                f"{artifact_file} claims a Developer ID signature without notarization and stapling",
            )
    elif notarized is not None or stapled is not None:
        raise fail(SIGNATURE_UNDECLARED, f"{artifact_file} cannot be notarized")
    certificate = _strict_object(
        block["certificate"],
        where=f"{artifact_file} certificate",
        required=("identity", "not_after"),
    )
    certificate_identity = _string(
        certificate["identity"], where=f"{artifact_file} certificate identity"
    )
    not_after = parse_release_date(str(certificate["not_after"]))
    verdict, remaining = certificate_verdict(not_after, release_date)
    if verdict == "expired":
        raise fail(
            EVIDENCE_STALE,
            f"{artifact_file} signing certificate expired before the release date",
        )
    block_out: dict[str, Any] = {
        "state": "signed",
        "kind": kind,
        "identity": identity,
        "timestamped": timestamped,
    }
    if target.os == "macos":
        block_out["notarized"] = True
        block_out["stapled"] = True
    block_out["certificate"] = {
        "identity": certificate_identity,
        "not_after": not_after.isoformat(),
    }
    warning = (
        f"{artifact_file} signing certificate expires in {remaining} days"
        if verdict == "warning"
        else None
    )
    return block_out, warning


def load_signatures(
    declarations: Mapping[str, Any],
    *,
    artifacts: Sequence[Mapping[str, Any]],
    config: ReleaseConfig,
) -> tuple[dict[str, dict[str, Any]], list[str], _dt.date]:
    data = _strict_object(
        declarations,
        where="signature declarations",
        required=("schema", "release_date"),
        optional=("default", "artifacts"),
    )
    if data["schema"] != SCHEMA:
        raise fail(SIGNATURE_UNDECLARED, "the signature declarations schema is not 1")
    release_date = parse_release_date(str(data["release_date"]))
    default = data.get("default")
    declared = data.get("artifacts", {})
    if not isinstance(declared, dict):
        raise fail(SIGNATURE_UNDECLARED, "signature declarations artifacts must be an object")
    if default is None and not declared:
        raise fail(SIGNATURE_UNDECLARED, "no artifact declares a signature state")

    known = {f"{artifact['build']}/{artifact['format']}" for artifact in artifacts}
    for key in declared:
        if key not in known:
            raise fail(PROVENANCE_INCOMPLETE, f"signature declaration {key} is not an artifact")

    blocks: dict[str, dict[str, Any]] = {}
    warnings: list[str] = []
    for artifact in artifacts:
        key = f"{artifact['build']}/{artifact['format']}"
        declaration = declared.get(key, default)
        if declaration is None:
            raise fail(
                SIGNATURE_UNDECLARED,
                f"{artifact['file']} has no declared signature state",
            )
        if not isinstance(declaration, dict):
            raise fail(SIGNATURE_UNDECLARED, f"{artifact['file']} signature is not an object")
        block, warning = _signature_block(
            declaration,
            target=TARGETS[artifact["build"]],
            artifact_file=artifact["file"],
            policy=config.signature_policy,
            release_date=release_date,
        )
        blocks[key] = block
        if warning:
            warnings.append(warning)
    return blocks, warnings, release_date


# ---------------------------------------------------------------------------
# Recorded files and asset trust (R7, R17, R31).
# ---------------------------------------------------------------------------


def recorded_file(path: Path, *, where: str) -> dict[str, str]:
    """A `{file, sha256}` reference: bare file name only, never a path (R7)."""

    if not path.is_file():
        raise fail(EVIDENCE_MISSING, f"{where} {path.name} is missing")
    if not _FILE_NAME.match(path.name):
        raise fail(PROVENANCE_INCOMPLETE, f"{where} must be a bare file name")
    digest, _ = sha256_file(path, what=where)
    return {"file": path.name, "sha256": digest}


def load_notes(directory: Path, locales: Sequence[str]) -> dict[str, dict[str, str]]:
    notes: dict[str, dict[str, str]] = {}
    for locale in locales:
        path = directory / f"notes.{locale}.md"
        if not path.is_file():
            raise fail(EVIDENCE_MISSING, f"release notes are missing for locale {locale}")
        notes[locale] = recorded_file(path, where=f"notes.{locale}.md")
    return notes


def load_trust(path: Path) -> dict[str, Any]:
    data = _strict_object(
        read_json(path, what="trusted keys"),
        where="trusted keys",
        required=("schema", "keys"),
    )
    if data["schema"] != SCHEMA:
        raise fail(KEY_MISMATCH, "the trusted keys schema is not 1")
    keys = data["keys"]
    if not isinstance(keys, dict) or not keys:
        raise fail(KEY_MISMATCH, "the trusted keys file names no key")
    for key_id, encoded in keys.items():
        if not _TOKEN.match(str(key_id)):
            raise fail(KEY_MISMATCH, "a trusted key id is not a plain token")
        try:
            decoded = base64.b64decode(str(encoded), validate=True)
        except (binascii.Error, ValueError):
            raise fail(KEY_MISMATCH, f"trusted key {key_id} is not base64") from None
        if len(decoded) != 32:
            raise fail(KEY_MISMATCH, f"trusted key {key_id} is not a 32-byte Ed25519 key")
    digest, _ = sha256_file(path, what="trusted keys")
    return {"keys": dict(keys), "sha256": digest}


def load_asset_trust(path: Path, trust: Mapping[str, Any], version: str, channel: str) -> dict[str, Any]:
    data = _strict_object(
        read_json(path, what="asset trust declaration"),
        where="asset trust declaration",
        required=("channel", "manifest_id", "signing_key_id", "minimum_app_version"),
    )
    if data["channel"] != channel:
        raise fail(VERSION_MISMATCH, "the asset trust channel differs from the release channel")
    manifest_id = _string(data["manifest_id"], where="asset trust manifest_id")
    if not _TOKEN.match(manifest_id):
        raise fail(PROVENANCE_INCOMPLETE, "asset trust manifest_id is not a plain token")
    signing_key_id = _string(data["signing_key_id"], where="asset trust signing_key_id")
    if signing_key_id not in trust["keys"]:
        raise fail(
            KEY_MISMATCH,
            f"asset signing key {signing_key_id} is not in the build's trusted set",
        )
    minimum = _string(data["minimum_app_version"], where="asset trust minimum_app_version")
    if semver_key(minimum) > semver_key(version):
        raise fail(
            VERSION_MISMATCH,
            f"the manifest minimum app version {minimum} is above the release {version}",
        )
    return {
        "channel": channel,
        "manifest_id": manifest_id,
        "signing_key_id": signing_key_id,
        "trusted_keys": dict(trust["keys"]),
        "trusted_keys_sha256": trust["sha256"],
        "minimum_app_version": minimum,
    }


# ---------------------------------------------------------------------------
# Record assembly and strict validation (R7, R10-R16).
# ---------------------------------------------------------------------------


def build_record(
    *,
    version: str,
    channel: str,
    commit: str,
    notes: Mapping[str, Mapping[str, str]],
    notices: Mapping[str, str],
    checklist: Mapping[str, str],
    builds: list[dict[str, Any]],
    asset_trust: Mapping[str, Any],
    artifacts: list[dict[str, Any]],
    signatures: Mapping[str, Mapping[str, Any]],
    opt_in_packs: Sequence[Mapping[str, Any]] = (),
    required_locales: Sequence[str] = ("en", "pt"),
) -> dict[str, Any]:
    """Assemble the record in canonical field order; no timestamp, no host path."""

    ordered_artifacts: list[dict[str, Any]] = []
    for artifact in sorted(
        artifacts, key=lambda entry: (entry["os"], entry["arch"], entry["format"])
    ):
        key = f"{artifact['build']}/{artifact['format']}"
        ordered_artifacts.append(
            {
                "os": artifact["os"],
                "arch": artifact["arch"],
                "format": artifact["format"],
                "build": artifact["build"],
                "file": artifact["file"],
                "bytes": artifact["bytes"],
                "sha256": artifact["sha256"],
                "minimum_os": artifact["minimum_os"],
                "runtime_deps": list(artifact["runtime_deps"]),
                "signature": dict(signatures[key]),
                "bundled": [dict(entry) for entry in artifact["bundled"]],
            }
        )
    record = {
        "schema": SCHEMA,
        "product": PRODUCT,
        "version": version,
        "channel": channel,
        "tag": f"v{version}",
        "commit": commit,
        "notes": {locale: dict(notes[locale]) for locale in sorted(notes)},
        "notices": dict(notices),
        "builds": [dict(entry) for entry in builds],
        "asset_trust": dict(asset_trust),
        "artifacts": ordered_artifacts,
        "opt_in_packs": [dict(pack) for pack in opt_in_packs],
        "checklist": dict(checklist),
    }
    validate_record(record, required_locales=required_locales)
    return record


def _validate_signature(block: Any, *, artifact: Mapping[str, Any], where: str) -> None:
    if not isinstance(block, dict):
        raise fail(PROVENANCE_INCOMPLETE, f"{where} signature is not an object")
    state = block.get("state")
    if state == "unsigned":
        _strict_object(block, where=f"{where} signature", required=("state", "reason"))
        reason = _string(block["reason"], where=f"{where} signature reason")
        if _ABSOLUTE.match(reason) or "\\" in reason or "\n" in reason:
            raise fail(PROVENANCE_INCOMPLETE, f"{where} signature reason contains a path")
        return
    if state != "signed":
        raise fail(SIGNATURE_UNDECLARED, f"{where} has an unknown signature state")
    target = TARGETS[str(artifact["build"])]
    allowed = SIGNING_KINDS.get(target.os, ())
    required = ["state", "kind", "identity", "timestamped", "certificate"]
    if target.os == "macos":
        required += ["notarized", "stapled"]
    _strict_object(block, where=f"{where} signature", required=required)
    if block["kind"] not in allowed:
        raise fail(PROVENANCE_INCOMPLETE, f"{where} signature kind is wrong for {target.os}")
    if not isinstance(block["timestamped"], bool):
        raise fail(PROVENANCE_INCOMPLETE, f"{where} timestamped is not a boolean")
    if target.os == "macos" and (block["notarized"] is not True or block["stapled"] is not True):
        raise fail(PROVENANCE_INCOMPLETE, f"{where} is not notarized and stapled")
    certificate = _strict_object(
        block["certificate"], where=f"{where} certificate", required=("identity", "not_after")
    )
    parse_release_date(str(certificate["not_after"]))


def _validate_privacy(value: Any, *, where: str) -> None:
    if isinstance(value, str):
        if "\\" in value or _ABSOLUTE.match(value) or _HOME_SEGMENT.search(value):
            raise fail(PROVENANCE_INCOMPLETE, f"{where} contains a host path")
        return
    if isinstance(value, list):
        for item in value:
            _validate_privacy(item, where=where)
        return
    if isinstance(value, dict):
        for key, item in value.items():
            _validate_privacy(key, where=where)
            _validate_privacy(item, where=where)


def validate_record(
    record: Mapping[str, Any], *, required_locales: Sequence[str] = ("en", "pt")
) -> None:
    """Strict schema validation: unknown fields and invented states fail (R7)."""

    _strict_object(
        record,
        where="release record",
        required=(
            "schema",
            "product",
            "version",
            "channel",
            "tag",
            "commit",
            "notes",
            "notices",
            "builds",
            "asset_trust",
            "artifacts",
            "opt_in_packs",
            "checklist",
        ),
    )
    if record["schema"] != SCHEMA:
        raise fail(PROVENANCE_INCOMPLETE, "the release record schema is not 1")
    if record["product"] != PRODUCT:
        raise fail(PROVENANCE_INCOMPLETE, f"the release record product is not {PRODUCT}")
    version = _string(record["version"], where="version")
    semver_key(version)
    if record["tag"] != f"v{version}":
        raise fail(VERSION_MISMATCH, f"tag {record['tag']} is not v{version}")
    if not _HEX40.match(str(record["commit"])):
        raise fail(VERSION_MISMATCH, "commit is not a full lowercase commit id")
    if not _TOKEN.match(_string(record["channel"], where="channel")):
        raise fail(PROVENANCE_INCOMPLETE, "channel is not a plain token")

    for name in ("notes", "notices", "checklist"):
        entry = record[name]
        if name == "notes":
            if not isinstance(entry, dict) or not entry:
                raise fail(EVIDENCE_MISSING, "the record declares no release notes")
            for locale in required_locales:
                if locale not in entry:
                    raise fail(EVIDENCE_MISSING, f"the record has no {locale} release notes")
            for locale, reference in entry.items():
                if not _TOKEN.match(str(locale)):
                    raise fail(PROVENANCE_INCOMPLETE, "a notes locale is not a token")
                _validate_file_reference(reference, where=f"notes.{locale}")
        else:
            _validate_file_reference(entry, where=name)

    builds = record["builds"]
    if not isinstance(builds, list) or not builds:
        raise fail(PROVENANCE_INCOMPLETE, "the record has no builds")
    build_ids: list[str] = []
    config_hashes: set[str] = set()
    for raw in builds:
        build = _strict_object(
            raw,
            where="a build",
            required=(
                "id",
                "os",
                "arch",
                "target",
                "toolchain",
                "lockfiles",
                "builder",
                "command",
                "config_hash",
                "reproducibility",
            ),
        )
        build_id = build["id"]
        if build_id not in TARGETS:
            raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} is not in the release matrix")
        target = TARGETS[build_id]
        if (build["os"], build["arch"], build["target"]) != (
            target.os,
            target.arch,
            target.triple,
        ):
            raise fail(VERSION_MISMATCH, f"build {build_id} does not name {target.triple}")
        if not _HEX64.match(str(build["config_hash"])):
            raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} config_hash is not SHA-256")
        config_hashes.add(build["config_hash"])
        _validate_toolchain(build, build_id=build_id)
        _validate_builder(build, build_id=build_id)
        _validate_reproducibility(build, build_id=build_id)
        build_ids.append(build_id)
    if sorted(build_ids) != sorted(set(build_ids)):
        raise fail(PROVENANCE_INCOMPLETE, "the record repeats a build entry")
    if sorted(build_ids) != sorted(TARGETS):
        raise fail(
            PROVENANCE_INCOMPLETE,
            "the record does not cover every build of the release matrix",
        )
    if len(config_hashes) != 1:
        raise fail(EVIDENCE_STALE, "the build entries disagree on config_hash")

    artifacts = record["artifacts"]
    if not isinstance(artifacts, list) or not artifacts:
        raise fail(PROVENANCE_INCOMPLETE, "the record has no artifacts")
    seen: set[tuple[str, str, str]] = set()
    produced: set[str] = set()
    for raw in artifacts:
        artifact = _strict_object(
            raw,
            where="an artifact",
            required=(
                "os",
                "arch",
                "format",
                "build",
                "file",
                "bytes",
                "sha256",
                "minimum_os",
                "runtime_deps",
                "signature",
                "bundled",
            ),
        )
        key = (artifact["os"], artifact["arch"], artifact["format"])
        if key in seen:
            raise fail(PROVENANCE_INCOMPLETE, "the record repeats an artifact")
        seen.add(key)
        target = TARGETS.get(str(artifact["build"]))
        if target is None:
            raise fail(PROVENANCE_INCOMPLETE, f"artifact {artifact['file']} names no build")
        if (target.os, target.arch) != (artifact["os"], artifact["arch"]):
            raise fail(PROVENANCE_INCOMPLETE, f"artifact {artifact['file']} names a foreign build")
        if artifact["format"] not in target.formats:
            raise fail(PROVENANCE_INCOMPLETE, f"artifact {artifact['file']} is outside the matrix")
        if not _FILE_NAME.match(str(artifact["file"])):
            raise fail(PROVENANCE_INCOMPLETE, "an artifact file name is not a bare name")
        if f"_{version}_" not in artifact["file"] and f"_{version}-" not in artifact["file"]:
            raise fail(VERSION_MISMATCH, f"artifact {artifact['file']} is not version {version}")
        size = artifact["bytes"]
        if not isinstance(size, int) or isinstance(size, bool) or size <= 0:
            raise fail(PROVENANCE_INCOMPLETE, f"artifact {artifact['file']} has no byte count")
        if not _HEX64.match(str(artifact["sha256"])):
            raise fail(PROVENANCE_INCOMPLETE, f"artifact {artifact['file']} has no SHA-256")
        if artifact["minimum_os"] != target.minimum_os:
            raise fail(
                VERSION_MISMATCH,
                f"artifact {artifact['file']} declares the wrong minimum OS",
            )
        if list(artifact["runtime_deps"]) != list(target.runtime_deps):
            raise fail(
                PROVENANCE_INCOMPLETE,
                f"artifact {artifact['file']} declares the wrong runtime dependencies",
            )
        _validate_signature(artifact["signature"], artifact=artifact, where=artifact["file"])
        bundled = artifact["bundled"]
        if not isinstance(bundled, list) or not bundled:
            raise fail(ARTIFACT_MISSING, f"artifact {artifact['file']} bundles no native runtime")
        for component in bundled:
            item = _strict_object(
                component,
                where=f"{artifact['file']} bundled component",
                required=("name", "version", "sha256"),
            )
            if not _FILE_NAME.match(str(item["name"]) + ".x"):
                raise fail(PROVENANCE_INCOMPLETE, "a bundled component has no name")
            if not _HEX64.match(str(item["sha256"])):
                raise fail(PROVENANCE_INCOMPLETE, "a bundled component has no SHA-256")
        produced.add(str(artifact["build"]))

    if produced != set(build_ids):
        missing = sorted(set(build_ids) - produced)
        raise fail(
            PROVENANCE_INCOMPLETE,
            f"build {missing[0]} produced no artifact" if missing else "an artifact names no build",
        )
    if artifacts != sorted(
        artifacts, key=lambda entry: (entry["os"], entry["arch"], entry["format"])
    ):
        raise fail(PROVENANCE_INCOMPLETE, "artifacts are not sorted")

    _validate_asset_trust(record["asset_trust"], version=version, channel=str(record["channel"]))
    packs = record["opt_in_packs"]
    if not isinstance(packs, list):
        raise fail(PROVENANCE_INCOMPLETE, "opt_in_packs is not a list")
    bundled_names = {
        component["name"] for artifact in artifacts for component in artifact["bundled"]
    }
    for pack in packs:
        item = _strict_object(pack, where="an opt-in pack", required=("name", "gates"))
        name = _string(item["name"], where="an opt-in pack name")
        if name in bundled_names:
            raise fail(PROVENANCE_INCOMPLETE, f"pack {name} is bundled in the installer")
        if not isinstance(item["gates"], list) or not item["gates"]:
            raise fail(PROVENANCE_INCOMPLETE, f"pack {name} names no gate")

    _validate_privacy(record, where="the release record")


def _validate_file_reference(reference: Any, *, where: str) -> None:
    item = _strict_object(reference, where=where, required=("file", "sha256"))
    if not _FILE_NAME.match(str(item["file"])):
        raise fail(PROVENANCE_INCOMPLETE, f"{where} is not a bare file name")
    if not _HEX64.match(str(item["sha256"])):
        raise fail(PROVENANCE_INCOMPLETE, f"{where} has no SHA-256")


def _validate_toolchain(build: Mapping[str, Any], *, build_id: str) -> None:
    toolchain = _strict_object(
        build["toolchain"],
        where=f"build {build_id} toolchain",
        required=("rust", "node", "npm", "python"),
    )
    for name in ("rust", "node", "npm", "python"):
        if not _TOKEN.match(str(toolchain[name])):
            raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} {name} is not a version")
    lockfiles = _strict_object(
        build["lockfiles"], where=f"build {build_id} lockfiles", required=("cargo", "npm")
    )
    for name in ("cargo", "npm"):
        if not _HEX64.match(str(lockfiles[name])):
            raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} {name} lockfile is not SHA-256")


def _validate_builder(build: Mapping[str, Any], *, build_id: str) -> None:
    builder = _strict_object(
        build["builder"],
        where=f"build {build_id} builder",
        required=("workflow", "run", "image"),
    )
    workflow = str(builder["workflow"])
    if _ABSOLUTE.match(workflow) or "\\" in workflow or _HOME_SEGMENT.search(workflow):
        raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} workflow is not repository-relative")
    if not _RUN_ID.match(str(builder["run"])):
        raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} run is not a numeric run id")
    if not _RUNNER.match(str(builder["image"])):
        raise fail(PROVENANCE_INCOMPLETE, f"build {build_id} image is not a runner label")


def _validate_reproducibility(build: Mapping[str, Any], *, build_id: str) -> None:
    block = _strict_object(
        build["reproducibility"],
        where=f"build {build_id} reproducibility",
        required=("status",),
        optional=("reference_run", "differences"),
    )
    status = block["status"]
    if status not in ("reproduced", "declared_differences", "not_run"):
        raise fail(NOT_REPRODUCIBLE, f"build {build_id} has no valid reproducibility status")
    if status == "not_run":
        if "reference_run" in block or "differences" in block:
            raise fail(NOT_REPRODUCIBLE, f"build {build_id} has an unmeasured rebuild block")
        return
    if not _RUN_ID.match(str(block.get("reference_run"))):
        raise fail(NOT_REPRODUCIBLE, f"build {build_id} has no reference run")
    differences = block.get("differences", [])
    if not isinstance(differences, list):
        raise fail(NOT_REPRODUCIBLE, f"build {build_id} differences is not a list")
    if status == "reproduced" and differences:
        raise fail(NOT_REPRODUCIBLE, f"build {build_id} claims a reproduced rebuild with differences")
    if status == "declared_differences" and not differences:
        raise fail(NOT_REPRODUCIBLE, f"build {build_id} declares no difference it measured")
    for raw in differences:
        item = _strict_object(
            raw,
            where=f"build {build_id} rebuild difference",
            required=(
                "file",
                "build",
                "first_sha256",
                "second_sha256",
                "first_bytes",
                "second_bytes",
                "cause",
            ),
        )
        if item["build"] != build_id:
            raise fail(NOT_REPRODUCIBLE, f"build {build_id} lists another build's difference")
        if not item.get("cause"):
            raise fail(NOT_REPRODUCIBLE, f"build {build_id} has an undeclared difference")


def _validate_asset_trust(block: Any, *, version: str, channel: str) -> None:
    item = _strict_object(
        block,
        where="asset trust",
        required=(
            "channel",
            "manifest_id",
            "signing_key_id",
            "trusted_keys",
            "trusted_keys_sha256",
            "minimum_app_version",
        ),
    )
    if item["channel"] != channel:
        raise fail(VERSION_MISMATCH, "asset trust channel differs from the record channel")
    if not _TOKEN.match(str(item["manifest_id"])):
        raise fail(PROVENANCE_INCOMPLETE, "asset trust manifest id is not a plain token")
    keys = item["trusted_keys"]
    if not isinstance(keys, dict) or not keys:
        raise fail(KEY_MISMATCH, "asset trust names no trusted key")
    for key_id, encoded in keys.items():
        if not _TOKEN.match(str(key_id)):
            raise fail(KEY_MISMATCH, "a trusted key id is not a plain token")
        try:
            decoded = base64.b64decode(str(encoded), validate=True)
        except (binascii.Error, ValueError):
            raise fail(KEY_MISMATCH, f"trusted key {key_id} is not base64") from None
        if len(decoded) != 32:
            raise fail(KEY_MISMATCH, f"trusted key {key_id} is not 32 bytes")
    if item["signing_key_id"] not in keys:
        raise fail(KEY_MISMATCH, "the asset signing key is not in the build's trusted set")
    if not _HEX64.match(str(item["trusted_keys_sha256"])):
        raise fail(KEY_MISMATCH, "trusted_keys_sha256 is not a SHA-256")
    if semver_key(str(item["minimum_app_version"])) > semver_key(version):
        raise fail(VERSION_MISMATCH, "the manifest minimum app version is above the release")


# ---------------------------------------------------------------------------
# Commands.
# ---------------------------------------------------------------------------


def verify_record(
    record: Mapping[str, Any],
    *,
    notes_dir: Path,
    notices_path: Path,
    checklist_path: Path,
) -> None:
    """Re-hash every file the record links and refuse a disagreement (R28, R31)."""

    version = record["version"]
    if record["tag"] != f"v{version}":
        raise fail(VERSION_MISMATCH, f"tag {record['tag']} is not v{version}")
    notes = record["notes"]
    for locale in sorted(notes):
        reference = notes[locale]
        path = notes_dir / reference["file"]
        if not path.is_file():
            raise fail(EVIDENCE_MISSING, f"notes.{locale} is missing")
        digest, _ = sha256_file(path, what="release notes")
        if digest != reference["sha256"]:
            raise fail(DIGEST_MISMATCH, f"notes.{locale} does not match the record")
    for name, path in (("notices", notices_path), ("checklist", checklist_path)):
        reference = record[name]
        if not path.is_file():
            raise fail(EVIDENCE_MISSING, f"{name} is missing")
        digest, _ = sha256_file(path, what=name)
        if digest != reference["sha256"]:
            raise fail(DIGEST_MISMATCH, f"{name} does not match the record")


def emit_record(
    *,
    root: Path,
    artifacts_dir: Path,
    builds_path: Path,
    snapshot_path: Path,
    notes_dir: Path,
    notices_path: Path,
    checklist_path: Path,
    trust_path: Path,
    asset_trust_path: Path,
    signatures_path: Path,
    rebuild_path: Path | None,
    out_dir: Path,
    config_path: Path,
    version: str | None = None,
    expectations_path: Path | None = None,
) -> tuple[dict[str, Any], list[dict[str, Any]], list[str]]:
    config = load_config(config_path)
    sources = read_version_sources(root)
    validate_version_sources(sources)
    release_version = version or sources.workspace
    if release_version != sources.workspace:
        raise fail(
            VERSION_MISMATCH,
            f"--version {release_version} disagrees with the workspace version "
            f"{sources.workspace}",
        )
    state = read_git_state(root, release_version)
    commit = check_release_identity(release_version, state)
    check_version_increases(
        release_version, published_versions(root, exclude_commit=commit)
    )

    config_hash = config_snapshot_hash(snapshot_path)
    builds = load_builds(builds_path, config_hash)
    artifacts = collect_artifacts(artifacts_dir, release_version, config)
    if rebuild_path is not None:
        apply_rebuild(builds, read_json(rebuild_path, what="rebuild comparison"))

    signatures, warnings, _release_date = load_signatures(
        read_json(signatures_path, what="signature declarations"),
        artifacts=artifacts,
        config=config,
    )
    notes = load_notes(notes_dir, config.required_locales)
    notices = recorded_file(notices_path, where="notices.md")
    checklist = recorded_file(checklist_path, where="checklist.json")
    trust = load_trust(trust_path)
    asset_trust = load_asset_trust(asset_trust_path, trust, release_version, config.channel)
    for artifact in artifacts:
        if not _HEX64.match(artifact["sha256"]):
            raise fail(DIGEST_MISMATCH, f"{artifact['file']} has no SHA-256")

    if expectations_path is not None:
        check_expectations(artifacts, load_expectations(expectations_path))

    if not out_dir.is_dir():
        try:
            out_dir.mkdir(parents=True, exist_ok=True)
        except OSError:
            raise fail(IO, "cannot create the release record directory") from None

    record = build_record(
        version=release_version,
        channel=config.channel,
        commit=commit,
        notes=notes,
        notices=notices,
        checklist=checklist,
        builds=builds,
        asset_trust=asset_trust,
        artifacts=artifacts,
        signatures=signatures,
        required_locales=config.required_locales,
    )
    try:
        (out_dir / "release.json").write_text(record_json(record), encoding="utf-8")
        (out_dir / "SHA256SUMS").write_text(
            sha256sums_text(artifacts), encoding="utf-8", newline="\n"
        )
    except OSError:
        raise fail(IO, "cannot write the release record") from None
    verify_record(
        record,
        notes_dir=notes_dir,
        notices_path=notices_path,
        checklist_path=checklist_path,
    )
    return record, artifacts, warnings


def emit_rebuild(
    *,
    first: Path,
    second: Path,
    version: str,
    reference_run: str,
    declarations: Path | None,
    out_path: Path,
) -> dict[str, Any]:
    causes = load_declarations(declarations) if declarations is not None else {}
    report = compare_builds(
        first,
        second,
        version=version,
        reference_run=reference_run,
        declarations=causes,
    )
    if report["status"] == "undeclared":
        raise fail(NOT_REPRODUCIBLE, "a rebuild difference has no declared cause")
    try:
        out_path.write_text(record_json(report), encoding="utf-8")
    except OSError:
        raise fail(IO, "cannot write the rebuild comparison") from None
    return report


def _print_error(error: ReleaseError, *, as_json: bool) -> None:
    if as_json:
        print(error.as_json(), file=sys.stderr)
    else:
        print(f"{error.code}: {error.message}", file=sys.stderr)


def _add_common(parser: argparse.ArgumentParser) -> None:
    parser.add_argument("--root", type=Path, default=DEFAULT_ROOT, help="repository root")
    parser.add_argument("--json", action="store_true", help="machine-readable output on stderr")


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="seeky_release.py",
        description="Emit a Seeky release record and checksum list (SPEC-0015).",
    )
    subparsers = parser.add_subparsers(dest="command", required=True)

    record_parser = subparsers.add_parser("record", help="write release.json and SHA256SUMS")
    _add_common(record_parser)
    record_parser.add_argument("--version", help="release version (default: workspace version)")
    record_parser.add_argument("--artifacts", type=Path, required=True, help="built bundles")
    record_parser.add_argument("--builds", type=Path, required=True, help="build provenance JSON")
    record_parser.add_argument(
        "--config-snapshot", type=Path, required=True, help="evaluation config snapshot"
    )
    record_parser.add_argument("--notes", type=Path, required=True, help="directory with notes.*.md")
    record_parser.add_argument("--notices", type=Path, required=True, help="notices document")
    record_parser.add_argument("--checklist", type=Path, required=True, help="checklist record")
    record_parser.add_argument("--trust", type=Path, required=True, help="build-emitted keys")
    record_parser.add_argument("--asset-trust", type=Path, required=True, help="asset trust plan")
    record_parser.add_argument(
        "--signatures", type=Path, required=True, help="signature state declarations"
    )
    record_parser.add_argument("--rebuild", type=Path, help="rebuild comparison JSON")
    record_parser.add_argument(
        "--expect", type=Path, help="digests reported upstream, checked against the files"
    )
    record_parser.add_argument("--out", type=Path, help="output directory")
    record_parser.add_argument(
        "--config", type=Path, default=DEFAULT_CONFIG, help="release configuration"
    )

    rebuild_parser = subparsers.add_parser("rebuild", help="compare two builds of one commit")
    _add_common(rebuild_parser)
    rebuild_parser.add_argument("--first", type=Path, required=True)
    rebuild_parser.add_argument("--second", type=Path, required=True)
    rebuild_parser.add_argument("--reference-run", required=True)
    rebuild_parser.add_argument("--declarations", type=Path)
    rebuild_parser.add_argument("--out", type=Path, required=True)
    rebuild_parser.add_argument("--version", required=True)

    arguments = parser.parse_args(argv)
    as_json = bool(getattr(arguments, "json", False))

    try:
        if arguments.command == "rebuild":
            report = emit_rebuild(
                first=arguments.first,
                second=arguments.second,
                version=arguments.version,
                reference_run=arguments.reference_run,
                declarations=arguments.declarations,
                out_path=arguments.out,
            )
            summary = {
                "command": "rebuild",
                "status": report["status"],
                "differences": len(report["differences"]),
            }
            print(json.dumps(summary, sort_keys=True, separators=(",", ":")))
            return EXIT_OK

        root = arguments.root.resolve()
        config = load_config(arguments.config)
        artifacts_dir = resolve(root, arguments.artifacts)
        version = arguments.version
        out_dir = resolve(root, arguments.out) if arguments.out else None
        if out_dir is None:
            if version is None:
                version = read_version_sources(root).workspace
            out_dir = root / "releases" / version
        record, artifacts, warnings = emit_record(
            root=root,
            artifacts_dir=artifacts_dir,
            builds_path=resolve(root, arguments.builds),
            snapshot_path=resolve(root, arguments.config_snapshot),
            notes_dir=resolve(root, arguments.notes),
            notices_path=resolve(root, arguments.notices),
            checklist_path=resolve(root, arguments.checklist),
            trust_path=resolve(root, arguments.trust),
            asset_trust_path=resolve(root, arguments.asset_trust),
            signatures_path=resolve(root, arguments.signatures),
            rebuild_path=resolve(root, arguments.rebuild) if arguments.rebuild else None,
            out_dir=out_dir,
            config_path=arguments.config,
            version=version,
            expectations_path=resolve(root, arguments.expect) if arguments.expect else None,
        )
        verdicts = d1_verdicts(artifacts, config.installer_budget_bytes)
        summary = {
            "command": "record",
            "version": record["version"],
            "artifacts": len(artifacts),
            "d1": verdicts,
        }
        print(json.dumps(summary, sort_keys=True, separators=(",", ":")))
        for warning in warnings:
            print(f"warning: {warning}", file=sys.stderr)
        missed = [verdict for verdict in verdicts if verdict["verdict"] == "miss"]
        if missed:
            worst = missed[0]
            raise fail(
                GATE_FAILED,
                f"D1 missed: {worst['artifact']} is {worst['bytes']} bytes "
                f"(budget {worst['budget_bytes']})",
            )
        return EXIT_OK
    except ReleaseError as error:
        _print_error(error, as_json=as_json)
        return exit_code_for(error)


if __name__ == "__main__":
    sys.exit(main())
