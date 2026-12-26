"""What the release workflow does with the installers that were built (SPEC-0015).

`.github/workflows/release.yml` calls it from the root of the checkout:

  python tools/seeky-release/tag_release.py last-green < runs.json
      prints the commit of the newest green run, read from `gh run list`
  python tools/seeky-release/tag_release.py state --tag v1.2.3 < releases.json
      reads `gh release list`; prints `draft` when a draft of this tag is there; refuses when the
      public release of the same or of a newer version is there
  python tools/seeky-release/tag_release.py exceptions
      refuses an exception of `deny.toml` that is over, or does not say until when
  python tools/seeky-release/tag_release.py models < view.json
      reads `gh release view` of the asset release; refuses unless it is public and has every
      file that the program downloads
  python tools/seeky-release/tag_release.py assemble --version 1.2.3 --commit <sha>
<<<<<<< HEAD
      checks and compares the two builds of each system in `incoming` and fills `dist` with the
      installers, `release.json`, `SHA256SUMS.txt`, and `release-notes.md`, in English and
      Portuguese; with `--trial`, the changes of the version can still stand under Unreleased
=======
      checks the builds in `incoming` and fills `dist` with the installers, `SHA256SUMS.txt`, and
      `release-notes.md`, in English and Portuguese; with `--trial`, the notes have the changes
      under Unreleased when there are some
>>>>>>> plan/2026-12-25-spec-promised-tests-release
  python tools/seeky-release/tag_release.py verify
      compares the files in `verify`, which GitHub gave back, with `SHA256SUMS.txt` in `dist`

It needs only Python. Whatever is wrong ends the run with `release: <reason>`.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import sys
import tomllib
from datetime import date
from pathlib import Path
from typing import Any, Mapping, Sequence

import record
from record import digest, refuse

# The installers of a release (SPEC-0015 §4.1), and for whom each one is, in both languages.
INSTALLERS = {
    ("windows-x86_64", "nsis"): (
        "Windows, for your user only, without an administrator (recommended)",
        "Windows, só para o seu usuário, sem administrador (recomendado)",
    ),
    ("windows-x86_64", "msi"): (
        "Windows, as a Windows Installer package",
        "Windows, como pacote do Windows Installer",
    ),
    ("linux-x86_64", "appimage"): (
        "Linux, runs without being installed",
        "Linux, funciona sem ser instalado",
    ),
    ("linux-x86_64", "deb"): (
        "Ubuntu and similar: `sudo apt install ./{file}`",
        "Ubuntu e semelhantes: `sudo apt install ./{file}`",
    ),
    ("linux-x86_64", "rpm"): (
        "Fedora and similar: `sudo dnf install ./{file}`",
        "Fedora e semelhantes: `sudo dnf install ./{file}`",
    ),
}
NOTES = """\
Seeky {version} for Windows and Linux. *Em português: veja **Instalação**, abaixo.*

## Install

| File | For | Signature |
|---|---|---|
{english}

- **Windows** 10 version 1809 or newer, 64-bit (x64). Seeky needs the Microsoft Edge WebView2 \
Runtime. Windows 11 has it; Windows 10 may need it from Microsoft.
- **Linux**: Ubuntu 24.04 or newer, or another system with glibc 2.39 or newer, 64-bit \
(x86_64). Seeky needs WebKitGTK 4.1 and GTK 3: the `.deb` and the `.rpm` ask for them, the \
AppImage brings them along.
- These minimum versions are declared, not tested on a clean machine.
- No file is signed. Windows may say "Windows protected your PC": choose **More info**, then \
**Run anyway**. Compare your download with `SHA256SUMS.txt`.
- No account, key, telemetry, or upload: your files, their names, and your searches stay on \
your computer.

## Instalação

| Arquivo | Para | Assinatura |
|---|---|---|
{portuguese}

- **Windows** 10 versão 1809 ou mais recente, de 64 bits (x64). O Seeky precisa do Microsoft \
Edge WebView2 Runtime. O Windows 11 já o tem; no Windows 10 pode ser preciso instalá-lo.
- **Linux**: Ubuntu 24.04 ou mais recente, ou outro sistema com glibc 2.39 ou mais recente, de \
64 bits (x86_64). O Seeky precisa do WebKitGTK 4.1 e do GTK 3: o `.deb` e o `.rpm` os pedem, o \
AppImage já os traz.
- Essas versões mínimas são declaradas, não testadas em um computador limpo.
- Nenhum arquivo é assinado. O Windows pode dizer "O Windows protegeu o computador": escolha \
**Mais informações** e depois **Executar assim mesmo**. Compare o arquivo baixado com o \
`SHA256SUMS.txt`.
- Sem conta, chave, telemetria ou envio de dados: seus arquivos, os nomes deles e suas buscas \
ficam no seu computador.
- As mudanças estão abaixo, em inglês.

## Changes

{changes}

Full changelog: https://github.com/bgeneto/seeky/blob/main/CHANGELOG.md

Built from {commit} on {images}. Built twice and compared; release.json has the result.
"""
CLAIM = re.compile(
    r"\b(?:faster|fastest|quicker|speeds? up|sped up|less time|less memory|better|best"
    r"|more accurate|sota|state[- ]of[- ]the[- ]art|ndcg|p95|throughput)\b",
    re.IGNORECASE,
)
REPORT = re.compile(r"docs/benchmarks/results/[\w./-]*\w")
SUMS = "SHA256SUMS.txt"
VERSION_TAG = re.compile(r"v(\d+)\.(\d+)\.(\d+)")
EXCEPTION = re.compile(r"Approved by \S.* until (\d{4}-\d{2}-\d{2}); remove after \S")
SHA256 = re.compile(r"[0-9a-f]{64}")


def last_green(runs: Sequence[Mapping[str, str]]) -> str:
    """The commit of the newest green run, or nothing.

    The run of a pull request does not count: it passes over the tests, and it can come from a
    copy of the repository.
    """

    for run in runs:
        if run["conclusion"] == "success" and run["event"] in ("push", "workflow_dispatch"):
            return run["headSha"]
    return ""


def version_of(tag: str) -> tuple[int, ...] | None:
    """The numbers of a version tag; another tag, such as one of assets, has none."""

    found = VERSION_TAG.fullmatch(tag)
    return tuple(map(int, found.groups())) if found else None


def release_state(releases: Sequence[Mapping[str, Any]], tag: str) -> str:
    """`draft` when a draft of this very tag is there, or nothing.

    Refuses when a public release has this version or a higher one: publishing would change it,
    or make an older version the newest one.
    """

    version = version_of(tag)
    state = ""
    for release in releases:
        name = release["tagName"]
        if release["isDraft"]:
            if name == tag:
                state = "draft"
            continue
        public = version_of(name)
        if public is None or public < version:
            continue
        kind = "has the same version as" if public == version else "is a newer version than"
        refuse(f"the public release {name} {kind} {tag}")
    return state


def refuse_exceptions(deny: str, today: date) -> None:
    """Refuse an exception for a known defect that is over, or does not say why and until when."""

    for entry in tomllib.loads(deny).get("advisories", {}).get("ignore", []):
        # cargo-deny also takes a name alone, and a `crate` in place of an `id`.
        if isinstance(entry, str):
            entry = {"id": entry}
        defect = entry.get("id") or entry.get("crate")
        approved = EXCEPTION.match(entry.get("reason", ""))
        try:
            last_day = date.fromisoformat(approved[1] if approved else "")
        except ValueError:
            refuse(f"the exception of deny.toml for {defect} does not say why and until when")
        if last_day < today:
            refuse(f"the exception of deny.toml for {defect} ended on {last_day}")


def refuse_missing_models(release: Mapping[str, Any], manifest: Mapping[str, Any]) -> None:
    """Refuse unless the public asset release has every file that the program downloads."""

    name = f"assets-{manifest['manifest_id']}"
    if release["isDraft"]:
        refuse(f"the release {name} is a draft: publish it first")
    there = {asset["name"]: asset["size"] for asset in release["assets"]}
    files = {f["sha256"]: f["bytes"] for asset in manifest["assets"] for f in asset["files"]}
    missing = [sha for sha, size in files.items() if there.get(sha) != size]
    if missing:
        refuse(
            f"{len(missing)} of {len(files)} files of the manifest are not in the release "
            f"{name} under their digest and with their size"
        )


def check_build(name: str, measure: Mapping[str, Any], commit: str) -> None:
    """Refuse a measurement that lacks something the record says, or says it wrongly."""

    system = measure["build"]
    if measure.get("commit") != commit:
        refuse(f"{name} measures a different commit")
    builder, run = measure.get("builder", {}), measure.get("run", {})
    toolchain, locks = measure.get("toolchain", {}), measure.get("lockfiles", {})
    recorded = {
        "the target": measure.get("target"),
        "the time of the commit": str(measure.get("source_date_epoch", "")).isdigit(),
        "the run": run.get("id"),
        "the attempt": run.get("attempt"),
        "the workflow": run.get("workflow"),
        "the image": builder.get("runner_label"),
        "the version of the image": builder.get("image_version"),
        **{
            f"the version of {tool}": toolchain.get(tool) not in (None, "", "unavailable")
            for tool in record.TOOLS
        },
        **{
            f"the digest of the {lock} lock file": SHA256.fullmatch(str(locks.get(lock)))
            for lock in record.LOCKFILES
        },
    }
    missing = [what for what, value in recorded.items() if not value]
    if missing:
        refuse(f"{name} does not record {', '.join(missing)}")

    kinds = sorted(kind for build, kind in INSTALLERS if build == system)
    artifacts = measure.get("artifacts", [])
    found = sorted(str(artifact.get("format")) for artifact in artifacts)
    if found != kinds or sorted(measure.get("bundles", [])) != kinds:
        refuse(f"{name} should have {kinds} and has {found}")
    for artifact in artifacts:
        file = artifact.get("file")
        if artifact.get("build") != system:
            refuse(f"{name}: {file} names another build")
        size = artifact.get("bytes")
        if type(size) is not int or size <= 0 or not SHA256.fullmatch(str(artifact.get("sha256"))):
            refuse(f"{name}: {file} has no size or digest")
        for miss in record.over_budget([artifact]):
            refuse(f"{name}: {miss}")
        signature = artifact.get("signature")
        declared = isinstance(signature, dict) and signature.get("reason")
        if not declared or signature != {"state": "unsigned", "reason": signature["reason"]}:
            refuse(f"{name}: the signature of {file} is not declared: {signature}")
        contents = artifact.get("contents") or {}
        files, ours = contents.get("files", {}), contents.get("ours", [])
        if not ours or not all("sha256" in files.get(inside, {}) for inside in ours):
            refuse(f"{name}: no list of what is in {file}")


def assemble(
    incoming: Path, dist: Path, commit: str
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """Check both builds of each system against each other, and copy the installers of the first.

    Gives the builds and the installers, as the record and the notes need them.
    """

    systems = list(dict.fromkeys(build for build, _ in INSTALLERS))
    builds: dict[tuple[str, bool], tuple[Path, dict[str, Any]]] = {}
    measures = sorted(incoming.rglob("measure.json"))
    if not measures:
        refuse("no build measurements were downloaded")
    for path in measures:
        measure = json.loads(path.read_text(encoding="utf-8"))
        system, second = measure.get("build"), measure.get("second") is True
        name = f"the {'second' if second else 'first'} build of {system}"
        if system not in systems:
            refuse(f"{name} is of a system that nobody expects")
        if (system, second) in builds:
            refuse(f"{name} is there twice")
        check_build(name, measure, commit)
        builds[system, second] = (path.parent, measure)
    for system in systems:
        for second, which in ((False, "first"), (True, "second")):
            if (system, second) not in builds:
                refuse(f"the {which} build of {system} is missing")

    found: dict[tuple[str, str], tuple[Path, dict[str, Any]]] = {}
    for system in systems:
        folder, measure = builds[system, False]
        for artifact in measure["artifacts"]:
            source = folder / artifact["file"]
            if not source.is_file():
                refuse(f"missing artifact {artifact['file']}")
            if source.stat().st_size != artifact["bytes"]:
                refuse(f"byte count mismatch for {artifact['file']}")
            if digest(source) != artifact["sha256"]:
                refuse(f"digest mismatch for {artifact['file']}")
            found[system, artifact["format"]] = (source, artifact)
    pairs = [(builds[system, False][1], builds[system, True][1]) for system in systems]
    record.compare(pairs)

    dist.mkdir(exist_ok=True)
    artifacts = []
    for system, kind in INSTALLERS:
        source, artifact = found[system, kind]
        shutil.copy2(source, dist / artifact["file"])
        twin = next(a for a in builds[system, True][1]["artifacts"] if a["format"] == kind)
        artifacts.append(
            {
                **artifact,
                "builder": builds[system, False][1]["builder"],
                "reproducibility": record.reproducibility(artifact, twin),
            }
        )
    if len(list(dist.iterdir())) != len(INSTALLERS):
        refuse("unexpected installer count")
    return [record.build_entry(*pair) for pair in pairs], artifacts


def write_sums(dist: Path) -> None:
    # By name: paths of Windows are sorted without regard to capital letters.
    files = sorted((path for path in dist.iterdir() if path.name != SUMS), key=lambda p: p.name)
    lines = [f"{digest(path)}  {path.name}\n" for path in files]
    (dist / SUMS).write_text("".join(lines), encoding="utf-8", newline="\n")
    print("".join(lines), end="")


def changes(changelog: str, *names: str) -> str:
    """The first of these sections of the changelog that says something."""

    for name in names:
        heading = re.search(r"^##\s+" + re.escape(name) + r"\b.*$", changelog, re.M)
        if heading:
            rest = changelog[heading.end() :]
            following = re.search(r"^##\s+", rest, re.M)
            text = (rest[: following.start()] if following else rest).strip()
            if text:
                return text
    refuse(f"CHANGELOG.md says nothing about {names[-1]}")


def refuse_claims_without_report(changed: str, root: Path) -> None:
    """Refuse an entry that calls something faster or better and links no report of this tree."""

    for entry in re.split(r"\n\s*\n|\n(?=\s*[-*] )", changed):
        reports = [root / link for link in REPORT.findall(entry)]
        if CLAIM.search(entry) and not any(report.is_file() for report in reports):
            refuse(f"a claim without a committed report: {' '.join(entry.split())[:200]}")


def notes(version: str, commit: str, artifacts: Sequence[Mapping[str, Any]], changed: str) -> str:
    """The text of the release, first in English and then in Portuguese."""

    rows: tuple[list[str], list[str]] = ([], [])
    for artifact in artifacts:
        signature = artifact.get("signature") or {}
        # Nothing signs yet. Whoever adds it also decides what the notes say about it.
        if signature.get("state") != "unsigned" or not signature.get("reason"):
            refuse(f"the notes cannot state the signature of {artifact['file']}: {signature}")
        purposes = INSTALLERS[artifact["build"], artifact["format"]]
        for language, purpose, state in zip(rows, purposes, ("not signed", "sem assinatura")):
            language.append(f"| `{artifact['file']}` | {purpose.format(**artifact)} | {state} |")
    builders = [artifact["builder"] for artifact in artifacts]
    images = {f"`{builder['runner_label']}` ({builder['image_version']})" for builder in builders}
    return NOTES.format(
        version=version,
        english="\n".join(rows[0]),
        portuguese="\n".join(rows[1]),
        changes=changed,
        commit=commit,
        images=" and ".join(sorted(images)),
    )


def verify(returned: Path, dist: Path) -> None:
    """Refuse when GitHub gives back anything else than what was built."""

    # The list was written where the installers were checked against their builds. A file of
    # `dist` itself may have been damaged on its way here.
    lines = (dist / SUMS).read_text(encoding="utf-8").splitlines()
    expected = {name: sha for sha, name in (line.split("  ", 1) for line in lines)}
    expected[SUMS] = digest(dist / SUMS)
    actual = {path.name: digest(path) for path in returned.iterdir()}
    if set(actual) != set(expected):
        missing, extra = sorted(set(expected) - set(actual)), sorted(set(actual) - set(expected))
        refuse(f"asset set mismatch; missing={missing} extra={extra}")
    for name in expected:
        if actual[name] != expected[name]:
            refuse(f"re-downloaded digest mismatch for {name}")
    print(f"verified {len(expected)} assets")


def main(arguments: Sequence[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    assembling = commands.add_parser("assemble")
    assembling.add_argument("--version", required=True)
    assembling.add_argument("--commit", required=True)
    assembling.add_argument("--trial", action="store_true")
    commands.add_parser("verify")
    commands.add_parser("models")
    commands.add_parser("last-green")
    commands.add_parser("state").add_argument("--tag", required=True)
    commands.add_parser("exceptions")
    given = parser.parse_args(arguments)
    if given.command == "last-green":
        print(last_green(json.load(sys.stdin)))
        return
    if given.command == "state":
        print(release_state(json.load(sys.stdin), given.tag))
        return
    if given.command == "models":
        manifest = json.loads(record.MANIFEST.read_text(encoding="utf-8"))
        refuse_missing_models(json.load(sys.stdin), manifest)
        return
    if given.command == "exceptions":
        refuse_exceptions(Path("deny.toml").read_text(encoding="utf-8"), date.today())
        return
    dist = Path("dist")
    if given.command == "verify":
        verify(Path("verify"), dist)
        return
<<<<<<< HEAD
    builds, artifacts = assemble(Path("incoming"), dist, given.commit)
    sections = (given.version, "Unreleased") if given.trial else (given.version,)
=======
    artifacts = assemble(Path("incoming"), dist, given.commit)
    # After a release, the version stays the same until the next one, and its section is old.
    sections = ("Unreleased", given.version) if given.trial else (given.version,)
>>>>>>> plan/2026-12-25-spec-promised-tests-release
    changed = changes(Path("CHANGELOG.md").read_text(encoding="utf-8"), *sections)
    refuse_claims_without_report(changed, Path("."))
    text = notes(given.version, given.commit, artifacts, changed)
    tag = "" if given.trial else f"v{given.version}"
    written = record.record(given.version, tag, given.commit, builds, artifacts)
    record.refuse_traces("release.json", written)
    record.refuse_traces("release-notes.md", text)
    (dist / "release.json").write_text(written, encoding="utf-8", newline="\n")
    write_sums(dist)
    (dist / "release-notes.md").write_text(text, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
