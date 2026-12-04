"""Hermetic fixtures for the seeky-release tests (SPEC-0015 section 6.1).

Every fixture is a temporary directory: a minimal seeky tree with a clean,
tagged git repository, five synthetic build outputs (one per matrix entry), and
the committed inputs a record needs. Nothing is downloaded, no certificate or
key exists, and no test reads a real user directory.
"""

from __future__ import annotations

import base64
import json
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

TOOL_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = TOOL_DIR.parents[1]
if str(TOOL_DIR) not in sys.path:
    sys.path.insert(0, str(TOOL_DIR))

import seeky_release as release  # noqa: E402

VERSION = "1.0.0"
COMMIT = "0123456789abcdef0123456789abcdef01234567"
SNAPSHOT = {
    "ranking": {"lexical": {"weight": 1.0}},
    "engine": {"chunk": {"max_tokens": 256}},
    "seed": 42,
}
CONFIG_HASH = release.sha256_bytes(release.canonical_json_bytes(SNAPSHOT))
TRUSTED_KEY = base64.b64encode(bytes(range(32))).decode("ascii")
PDFIUM_PAYLOADS = {
    "windows": b"MZ" + bytes(range(30)),
    "macos": b"\xcf\xfa\xed\xfe" + bytes(range(28)),
    "linux": b"\x7fELF" + bytes(range(28)),
}

ARTIFACT_NAMES = {
    "windows-x86_64": {"msi": f"Seeky_{VERSION}_x64_en-US.msi", "nsis": f"Seeky_{VERSION}_x64-setup.exe"},
    "windows-aarch64": {"nsis": f"Seeky_{VERSION}_arm64-setup.exe"},
    "macos-aarch64": {"dmg": f"Seeky_{VERSION}_aarch64.dmg"},
    "macos-x86_64": {"dmg": f"Seeky_{VERSION}_x64.dmg"},
    "linux-x86_64": {
        "appimage": f"seeky_{VERSION}_amd64.AppImage",
        "deb": f"seeky_{VERSION}_amd64.deb",
    },
}

BUILD_COMMANDS = {
    "windows-x86_64": "npm run tauri build -- --bundles msi,nsis",
    "windows-aarch64": "npm run tauri build -- --target aarch64-pc-windows-msvc --bundles nsis",
    "macos-aarch64": "npm run tauri build -- --target aarch64-apple-darwin --bundles dmg",
    "macos-x86_64": "npm run tauri build -- --target x86_64-apple-darwin --bundles dmg",
    "linux-x86_64": "npm run tauri build -- --bundles appimage,deb",
}

RUNNER_IMAGES = {
    "windows-x86_64": "windows-2025",
    "windows-aarch64": "windows-2025",
    "macos-aarch64": "macos-15",
    "macos-x86_64": "macos-15-intel",
    "linux-x86_64": "ubuntu-24.04",
}


@dataclass(frozen=True)
class Fixture:
    root: Path
    artifacts: Path
    inputs: Path
    out: Path
    extra: Path

    def input(self, name: str) -> Path:
        return self.inputs / name


def _write(path: Path, data: bytes | str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(data, str):
        path.write_text(data, encoding="utf-8", newline="\n")
    else:
        path.write_bytes(data)


def _json(value: object) -> str:
    return json.dumps(value, indent=2) + "\n"


def _git(root: Path, *args: str) -> str:
    environment = {
        "GIT_AUTHOR_NAME": "Seeky Tests",
        "GIT_AUTHOR_EMAIL": "tests@seeky.invalid",
        "GIT_COMMITTER_NAME": "Seeky Tests",
        "GIT_COMMITTER_EMAIL": "tests@seeky.invalid",
        "GIT_AUTHOR_DATE": "2026-11-29T00:00:00+00:00",
        "GIT_COMMITTER_DATE": "2026-11-29T00:00:00+00:00",
        "GIT_CONFIG_NOSYSTEM": "1",
    }
    completed = subprocess.run(
        ["git", "-C", str(root), *args],
        capture_output=True,
        text=True,
        check=False,
        env=environment,
    )
    if completed.returncode != 0:
        raise AssertionError(f"git {args[0]} failed: {completed.stderr}")
    return completed.stdout.strip()


def init_repo(root: Path, *, tag: str = f"v{VERSION}") -> None:
    _git(root, "init", "-q", "-b", "main")
    _git(root, "config", "user.name", "Seeky Tests")
    _git(root, "config", "user.email", "tests@seeky.invalid")
    _git(root, "config", "commit.gpgsign", "false")
    _git(root, "add", "-A")
    _git(root, "commit", "-q", "-m", "fixture")
    _git(root, "tag", tag)


def commit_all(root: Path, *, tag: str = f"v{VERSION}") -> None:
    """Fold a test's input change into the release commit and move the tag."""

    _git(root, "add", "-A")
    _git(root, "commit", "-q", "--amend", "--no-edit")
    _git(root, "tag", "-f", tag)


def commit(root: Path, message: str) -> str:
    """Create a new commit and return its full id."""

    _git(root, "add", "-A")
    _git(root, "commit", "-q", "-m", message)
    return _git(root, "rev-parse", "HEAD")


def tag(root: Path, name: str, ref: str = "HEAD") -> None:
    _git(root, "tag", name, ref)


def git(root: Path, *args: str) -> str:
    return _git(root, *args)


def builds_document(root: Path) -> dict[str, object]:
    builds = []
    for target in release.MATRIX:
        builds.append(
            {
                "id": target.id,
                "os": target.os,
                "arch": target.arch,
                "target": target.triple,
                "toolchain": {
                    "rust": "1.99.1",
                    "node": "26.13.1",
                    "npm": "12.2.3",
                    "python": "3.12.9",
                },
                "lockfiles": {
                    "cargo": release.sha256_bytes(b"cargo lock"),
                    "npm": release.sha256_bytes(b"npm lock"),
                },
                "builder": {
                    "workflow": ".github/workflows/release.yml",
                    "run": "1234567890",
                    "image": RUNNER_IMAGES[target.id],
                },
                "command": BUILD_COMMANDS[target.id],
            }
        )
    return {"schema": 1, "builds": sorted(builds, key=lambda entry: entry["id"])}


def write_artifacts(root: Path) -> None:
    for target in release.MATRIX:
        for fmt, name in ARTIFACT_NAMES[target.id].items():
            payload = f"{target.id}/{fmt}/{name}\n".encode("utf-8")
            _write(root / target.id / fmt / name, payload)
        library = {"windows": "pdfium.dll", "macos": "libpdfium.dylib", "linux": "libpdfium.so"}[
            target.os
        ]
        _write(root / target.id / "pdfium" / library, PDFIUM_PAYLOADS[target.os])


def build_fixture(root: Path, *, version: str = VERSION) -> Fixture:
    """Create a complete, clean, tagged fixture tree and return its paths."""

    root.mkdir(parents=True, exist_ok=True)
    _write(
        root / "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n"
        f"[workspace.package]\nversion = \"{version}\"\n",
    )
    _write(
        root / "apps" / "desktop" / "package.json",
        _json({"name": "seeky", "private": True, "version": version}),
    )
    _write(
        root / "apps" / "desktop" / "src-tauri" / "Cargo.toml",
        "[package]\nname = \"seeky-desktop\"\nversion.workspace = true\npublish = false\n",
    )
    _write(
        root / "apps" / "desktop" / "src-tauri" / "tauri.conf.json",
        _json({"productName": "Seeky", "identifier": "ai.seeky.desktop"}),
    )

    artifacts = root / "artifacts"
    write_artifacts(artifacts)

    inputs = root / "release-inputs"
    _write(inputs / "builds.json", _json(builds_document(root)))
    _write(inputs / "config.snapshot.json", _json(SNAPSHOT))
    _write(inputs / "notes" / "notes.en.md", "# Seeky 1.0.0\n\nEnglish notes.\n")
    _write(inputs / "notes" / "notes.pt.md", "# Seeky 1.0.0\n\nNotas em português.\n")
    _write(inputs / "notices.md", "# Third-party notices\n\nPDFium, BSD-3-Clause.\n")
    _write(
        inputs / "checklist.json",
        _json(
            {
                "schema": 1,
                "version": version,
                "commit": COMMIT,
                "generated_at_unix_s": 1798761600,
                "items": [],
                "result": "pass",
            }
        ),
    )
    _write(
        inputs / "trusted-keys.json",
        _json({"schema": 1, "keys": {"k1": TRUSTED_KEY}}),
    )
    _write(
        inputs / "asset-trust.json",
        _json(
            {
                "channel": "stable",
                "manifest_id": "stable-2026.12.01",
                "signing_key_id": "k1",
                "minimum_app_version": "0.9.0",
            }
        ),
    )
    _write(
        inputs / "signatures.json",
        _json(
            {
                "schema": 1,
                "release_date": "2026-11-29",
                "default": {
                    "state": "unsigned",
                    "reason": "no signing certificate was supplied for this fixture",
                },
            }
        ),
    )

    out = root.parent / "record-output"
    out.mkdir(parents=True, exist_ok=True)
    extra = root.parent / "test-inputs"
    extra.mkdir(parents=True, exist_ok=True)
    init_repo(root)
    return Fixture(root=root, artifacts=artifacts, inputs=inputs, out=out, extra=extra)


def record_arguments(fixture: Fixture) -> list[str]:
    return [
        "record",
        "--root",
        str(fixture.root),
        "--version",
        VERSION,
        "--artifacts",
        str(fixture.artifacts),
        "--builds",
        str(fixture.input("builds.json")),
        "--config-snapshot",
        str(fixture.input("config.snapshot.json")),
        "--notes",
        str(fixture.input("notes")),
        "--notices",
        str(fixture.input("notices.md")),
        "--checklist",
        str(fixture.input("checklist.json")),
        "--trust",
        str(fixture.input("trusted-keys.json")),
        "--asset-trust",
        str(fixture.input("asset-trust.json")),
        "--signatures",
        str(fixture.input("signatures.json")),
        "--out",
        str(fixture.out),
    ]


def signed_signatures(*, not_after: str, notarized: bool = True, timestamped: bool = True) -> dict:
    """A declaration that signs every artifact of the matrix."""

    artifacts = {}
    for target in release.MATRIX:
        for fmt in target.formats:
            key = f"{target.id}/{fmt}"
            if target.os == "windows":
                artifacts[key] = {
                    "state": "signed",
                    "kind": "authenticode",
                    "identity": "Seeky",
                    "timestamped": timestamped,
                    "certificate": {"identity": "Seeky", "not_after": not_after},
                }
            elif target.os == "macos":
                artifacts[key] = {
                    "state": "signed",
                    "kind": "apple-developer-id",
                    "identity": "Seeky",
                    "timestamped": timestamped,
                    "notarized": notarized,
                    "stapled": notarized,
                    "certificate": {"identity": "Seeky", "not_after": not_after},
                }
            else:
                artifacts[key] = {
                    "state": "unsigned",
                    "reason": "no Linux signing key in 1.0 (SPEC-0015 Q4)",
                }
    return {"schema": 1, "release_date": "2026-11-29", "artifacts": artifacts}


def read_record(fixture: Fixture) -> dict:
    return json.loads((fixture.out / "release.json").read_text(encoding="utf-8"))


def replace_json(path: Path, value: object) -> None:
    _write(path, _json(value))


# ---------------------------------------------------------------------------
# WP-9.2 checklist fixtures.
# ---------------------------------------------------------------------------

CHECKLIST_REPORT_DIR = "docs/benchmarks/results/2026-11-29-release"
CHECKLIST_ADR = "docs/adr/0001-fixture-decision.md"
CHECKLIST_MANIFEST_ID = "stable-2026.12.01"

NOTES_EN = """# Seeky {version} release notes

Supported systems: Windows 10 1809, Windows 11 ARM64, macOS 12, Ubuntu 22.04.

Signature status: the Windows and macOS artifacts are signed; the Linux
artifacts are unsigned.

No account, no key, no telemetry, and no document upload is involved.
"""

NOTES_PT = """# Notas da versão {version} do Seeky

Sistemas suportados: Windows, macOS e Linux.

Estado da assinatura: os artefatos do Windows e do macOS são assinados; os do
Linux são não assinados.

Sem conta, sem chave, sem telemetria e sem envio de documentos.
"""

NOTICES = """# Third-party notices

- pdfium — BSD-3-Clause
- serde — MIT
- seeky-app — MIT
"""

HELPER_SOURCE = """import json
import pathlib
import sys

signature = pathlib.Path(sys.argv[3])
if "REJECT" in signature.read_text(errors="ignore"):
    print(json.dumps({"verdict": "rejected", "reason": "fixture rejection"}))
else:
    print(json.dumps({"verdict": "accepted", "reason": "ok"}))
"""


def checklist_paths(fixture: Fixture) -> dict[str, Path]:
    release = fixture.root / "releases" / VERSION
    return {
        "release": release,
        "record": release / "release.json",
        "evidence": release / "evidence.json",
        "out": release / "checklist.json",
        "manifest": fixture.extra / "manifest.json",
        "sig": fixture.extra / "manifest.json.sig",
        "helper": fixture.extra / "release_trust.py",
    }


def _gate_report(root: Path, gate: str) -> str:
    rel = f"{CHECKLIST_REPORT_DIR}/{gate.lower()}.md"
    _write(
        root / rel,
        f"# {gate} report\n\n| Field | Value |\n|---|---|\n"
        f"| Gate | {gate} |\n| Config hash | {CONFIG_HASH} |\n| Hardware tier | T1 |\n",
    )
    return rel


def _unit_budgets() -> list[dict[str, object]]:
    gates = [*release._SEARCH_BUDGETS, *release._INDEX_BUDGETS, *release._RESOURCE_BUDGETS]
    return [
        {
            "gate": gate,
            "report": f"{CHECKLIST_REPORT_DIR}/{gate.lower()}.md",
            "config_hash": CONFIG_HASH,
            "tier": "T1",
            "locked": True,
            "measured": "12 units",
            "threshold": "<= 30 units",
            "verdict": "pass",
        }
        for gate in gates
    ]


def _quality_entries() -> list[dict[str, object]]:
    entries = []
    for gate in release._QUALITY_GATES:
        entry: dict[str, object] = {
            "gate": gate,
            "report": _gate_report_path(gate),
            "config_hash": CONFIG_HASH,
            "tier": "T1",
            "decision": "adopt",
            "adr": CHECKLIST_ADR,
        }
        if gate == "Q2":
            entry["max_regression_points"] = 1.0
        entries.append(entry)
    return entries


def _gate_report_path(gate: str) -> str:
    return f"{CHECKLIST_REPORT_DIR}/{gate.lower()}.md"


def checklist_evidence(commit: str) -> dict[str, object]:
    budgets = _unit_budgets()
    budgets.append(
        {
            "gate": "D1",
            "report": f"{CHECKLIST_REPORT_DIR}/d1.md",
            "config_hash": CONFIG_HASH,
            "tier": "T1",
            "locked": True,
            "measured_bytes": 11186176,
            "threshold_bytes": 200_000_000,
        }
    )
    budgets.append(
        {
            "gate": "D2",
            "report": "docs/benchmarks/results/2026-11-29-distribution/summary.md",
            "config_hash": CONFIG_HASH,
            "tier": "T1",
            "locked": True,
            "measured_bytes": 305_558_722,
            "threshold_bytes": 350_000_000,
            "source": "ADR-0037",
        }
    )
    return {
        "schema": 1,
        "version": VERSION,
        "budgets": budgets,
        "quality": _quality_entries(),
        "licenses": {
            "report": f"{CHECKLIST_REPORT_DIR}/licenses.md",
            "dependencies": [
                {"name": "serde", "spdx": "MIT", "status": "allowed", "notice": True},
                {"name": "seeky-app", "spdx": "MIT", "status": "allowed", "notice": True},
            ],
            "assets": [
                {
                    "name": "pdfium",
                    "spdx": "BSD-3-Clause",
                    "status": "allowed",
                    "notice": True,
                }
            ],
            "review_flag": False,
        },
        "advisories": {
            "report": f"{CHECKLIST_REPORT_DIR}/advisories.md",
            "unignored": [],
            "ignores": [
                {
                    "id": "RUSTSEC-0000-0000",
                    "reason": "fixture ignore with a recorded justification",
                    "expires": "2027-01-01",
                }
            ],
            "runtimes": [
                {
                    "name": "pdfium",
                    "version": "chromium/8179",
                    "reviewed": "2026-11-29",
                    "advisories": [],
                },
                {
                    "name": "onnxruntime",
                    "version": "1.22.0",
                    "reviewed": "2026-11-29",
                    "advisories": [],
                },
            ],
            "provisioned": [{"name": "onnxruntime", "version": "1.22.0"}],
        },
        "deny": {
            "report": f"{CHECKLIST_REPORT_DIR}/deny.md",
            "licenses": "pass",
            "advisories": "pass",
            "bans": "pass",
            "sources": "pass",
        },
        "ci": {
            "report": f"{CHECKLIST_REPORT_DIR}/ci.md",
            "commit": commit,
            "green": True,
            "checks": list(release._REQUIRED_CI_CHECKS),
        },
    }


def build_checklist_fixture(root: Path) -> Fixture:
    """A complete release tree whose checklist passes (R22-R34)."""

    fixture = build_fixture(root)
    release_dir = fixture.root / "releases" / VERSION
    paths = checklist_paths(fixture)

    _write(release_dir / "notes.en.md", NOTES_EN.format(version=VERSION))
    _write(release_dir / "notes.pt.md", NOTES_PT.format(version=VERSION))
    _write(release_dir / "notices.md", NOTICES)
    _write(
        release_dir / "trusted-keys.json",
        _json({"schema": 1, "keys": {"k1": TRUSTED_KEY}}),
    )

    for gate in [*release._SEARCH_BUDGETS, *release._INDEX_BUDGETS, *release._RESOURCE_BUDGETS]:
        _gate_report(fixture.root, gate)
    for gate in (*release._QUALITY_GATES, "D1", "D2", "licenses", "advisories", "deny", "ci"):
        _gate_report(fixture.root, gate)
    _write(
        fixture.root / "docs/benchmarks/results/2026-11-29-distribution/summary.md",
        "# D2 provisioning report\n\nDefault first-run download measured for the fixture.\n",
    )
    _write(fixture.root / CHECKLIST_ADR, "# ADR-0001 fixture decision\n\nAdopt the fixture.\n")

    _write(paths["manifest"], _json({
        "schema": 2,
        "channel": "stable",
        "manifest_id": CHECKLIST_MANIFEST_ID,
        "minimum_app_version": "0.9.0",
        "signing_key_id": "k1",
        "assets": [],
    }))
    _write(paths["sig"], "fixture manifest signature\n")
    _write(paths["helper"], HELPER_SOURCE)
    _write(
        paths["helper"].with_name("signatures.json"),
        _json(signed_signatures(not_after="2027-11-29")),
    )
    _write(
        paths["helper"].with_name("rebuild.json"),
        _json(
            {
                "schema": 1,
                "version": VERSION,
                "reference_run": "1234567890",
                "status": "reproduced",
                "differences": [],
            }
        ),
    )

    commit_all(fixture.root)
    record, _artifacts, _warnings = release.emit_record(
        root=fixture.root,
        artifacts_dir=fixture.artifacts,
        builds_path=fixture.input("builds.json"),
        snapshot_path=fixture.input("config.snapshot.json"),
        notes_dir=release_dir,
        notices_path=release_dir / "notices.md",
        checklist_path=fixture.input("checklist.json"),
        trust_path=release_dir / "trusted-keys.json",
        asset_trust_path=fixture.input("asset-trust.json"),
        signatures_path=paths["helper"].with_name("signatures.json"),
        rebuild_path=paths["helper"].with_name("rebuild.json"),
        out_dir=release_dir,
        config_path=support_config(),
        version=VERSION,
    )
    replace_json(paths["evidence"], checklist_evidence(str(record["commit"])))
    return fixture


def support_config() -> Path:
    return TOOL_DIR / "release.config.json"


def checklist_arguments(fixture: Fixture) -> list[str]:
    paths = checklist_paths(fixture)
    return [
        "checklist",
        "--root",
        str(fixture.root),
        "--version",
        VERSION,
        "--record",
        str(paths["record"]),
        "--evidence",
        str(paths["evidence"]),
        "--artifacts",
        str(fixture.artifacts),
        "--manifest",
        str(paths["manifest"]),
        "--sig",
        str(paths["sig"]),
        "--helper",
        str(paths["helper"]),
        "--out",
        str(paths["out"]),
    ]
