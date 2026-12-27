"""Reads a workflow of this repository and runs its scripts without GitHub (SPEC-0015-R33, R34).

`read` knows only the part of YAML that the workflows use, because Python has no reader of its
own. `GitHub` is a folder with a made-up release and made-up runs of CI: the `gh` program that the
scripts call is replaced by `stand_in_gh.py`, which works on that folder. `measured_builds` and
`Release` have what the jobs that gather and publish start from.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any, Callable, Mapping

import support

WORKFLOWS = support.REPO_ROOT / ".github" / "workflows"
_EXPRESSION = re.compile(r"\$\{\{\s*(.*?)\s*\}\}")


def read(name: str) -> dict[str, Any]:
    """The fields of a workflow. Every value is a text, a list, or a dict."""

    lines = (WORKFLOWS / name).read_text(encoding="utf-8").splitlines()
    fields, end = _node(lines, 0, 0)
    assert end == len(lines), f"{name}: line {end + 1} is not understood"
    return fields


def _indent(line: str) -> int:
    return len(line) - len(line.lstrip(" "))


def _skip(lines: list[str], at: int) -> int:
    while at < len(lines) and (not lines[at].strip() or lines[at].lstrip().startswith("#")):
        at += 1
    return at


def _node(lines: list[str], at: int, least: int) -> tuple[Any, int]:
    """The list, the fields, or the empty text that starts here, and the line after it."""

    at = _skip(lines, at)
    if at == len(lines) or _indent(lines[at]) < least:
        return "", at
    indent = _indent(lines[at])
    if lines[at].lstrip().startswith("- "):
        items: list[Any] = []
        while at < len(lines) and _indent(lines[at]) == indent and lines[at][indent:].startswith("- "):
            # What follows the dash is a node of its own, two columns further.
            lines[at] = " " * (indent + 2) + lines[at][indent + 2 :]
            if re.match(r"[\w-]+:(\s|$)", lines[at].lstrip()):
                item, at = _node(lines, at, indent + 2)
            else:
                item, at = _value(lines[at].strip()), at + 1
            items.append(item)
            at = _skip(lines, at)
        return items, at
    fields: dict[str, Any] = {}
    while at < len(lines) and _indent(lines[at]) == indent:
        key, _, value = lines[at].strip().partition(":")
        value = value.strip()
        if value in ("|", ">", "|-", ">-"):
            fields[key], at = _long_text(lines, at + 1, indent, value)
        elif value:
            fields[key], at = _value(value), at + 1
        else:
            fields[key], at = _node(lines, at + 1, indent + 1)
        at = _skip(lines, at)
    return fields, at


def _value(text: str) -> Any:
    if text[0] in "\"'":
        return text[1 : text.index(text[0], 1)]
    text = text.split(" #")[0].strip()
    if text.startswith("["):
        return [_value(part.strip()) for part in text[1:-1].split(",") if part.strip()]
    return text


def _long_text(lines: list[str], at: int, parent: int, style: str) -> tuple[str, int]:
    start = at
    while at < len(lines) and (not lines[at].strip() or _indent(lines[at]) > parent):
        at += 1
    block = lines[start:at]
    indent = min(_indent(line) for line in block if line.strip())
    text = "\n".join(line[indent:] for line in block).rstrip("\n")
    text = text.replace("\n", " ") if style.startswith(">") else text
    return text if style.endswith("-") else text + "\n", at


class GitHub:
    """A made-up GitHub in a folder: runs of workflows, pull requests, tags, releases, and what
    was asked."""

    def __init__(self, folder: Path) -> None:
        self.folder = folder
        (folder / "bin").mkdir(parents=True)
        program = folder / "bin" / "gh"
        script = Path(__file__).with_name("stand_in_gh.py").read_text(encoding="utf-8")
        program.write_text("#!/usr/bin/env python\n" + script, encoding="utf-8", newline="\n")
        program.chmod(0o755)
        empty = {"runs": [], "pulls": {}, "tags": {}, "releases": {}}
        self.write({**empty, "calls": [], "fault": None})

    @property
    def _state(self) -> Path:
        return self.folder / "state.json"

    def write(self, state: Mapping[str, Any]) -> None:
        self._state.write_text(json.dumps(state), encoding="utf-8")

    def read(self) -> dict[str, Any]:
        return json.loads(self._state.read_text(encoding="utf-8"))

    def change(self, **fields: Any) -> None:
        self.write({**self.read(), **fields})

    def run_job(
        self,
        job: Mapping[str, Any],
        folder: Path,
        values: Mapping[str, str],
        environment: Mapping[str, str] | None = None,
    ) -> tuple[str | None, dict[str, str]]:
        """Run the scripts of a job in order, as a runner with Linux does.

        `values` has the value of each `${{ ... }}`; one that is missing is an error. The result
        is the output of the script that failed, if one did, and what the steps gave to others.
        """

        outputs = self.folder / "outputs.txt"
        outputs.write_text("", encoding="utf-8")
        for step in job["steps"]:
            if "run" not in step:
                continue
            assert step.get("shell") == "bash", f"{step['name']}: another shell"
            given = {**job.get("env", {}), **step.get("env", {})}
            env = {
                **os.environ,
                **{key: _resolve(value, values) for key, value in given.items()},
                **(environment or {}),
                "GITHUB_ENV": str(self.folder / "environment.txt"),
                "GITHUB_OUTPUT": str(outputs),
                "GITHUB_REPOSITORY": "made-up/seeky",
                "GITHUB_STEP_SUMMARY": str(self.folder / "summary.md"),
                "STAND_IN_GITHUB": str(self.folder),
                "PYTHONIOENCODING": "utf-8",
            }
            programs = [str(self.folder / "bin"), str(Path(sys.executable).parent), env["PATH"]]
            env["PATH"] = os.pathsep.join(programs)
            done = subprocess.run(
                [_bash(), "--noprofile", "--norc", "-eo", "pipefail", "-c", _resolve(step["run"], values)],
                cwd=folder / step.get("working-directory", "."),
                env=env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
            if done.returncode != 0:
                return f"{step['name']}: {done.stdout[-1500:]}{done.stderr[-1500:]}", {}
        lines = outputs.read_text(encoding="utf-8").splitlines()
        return None, dict(line.split("=", 1) for line in lines)


def _resolve(text: str, values: Mapping[str, str]) -> str:
    return _EXPRESSION.sub(lambda found: values[found.group(1)], text)


def _bash() -> str:
    if os.name != "nt":
        return "bash"
    # `bash` alone can be the one of WSL, which does not see the files of Windows.
    git = Path(shutil.which("git") or "git").resolve()
    for folder in git.parents:
        if (folder / "bin" / "bash.exe").is_file():
            return str(folder / "bin" / "bash.exe")
    raise FileNotFoundError("the bash of Git for Windows")


VERSION = "1.2.3"
TAG = f"v{VERSION}"
CHANGELOG = (
    f"# Changelog\n\n## Unreleased\n\n## {VERSION} - 2027-01-02\n\n- A change.\n\n## 1.2.2\n"
)
INSTALLERS = {
    "msi": f"Seeky_{VERSION}_x64_en-US.msi",
    "nsis": f"Seeky_{VERSION}_x64-setup.exe",
    "appimage": f"Seeky_{VERSION}_amd64.AppImage",
    "deb": f"Seeky_{VERSION}_amd64.deb",
    "rpm": f"Seeky-{VERSION}-1.x86_64.rpm",
}
CONTENTS = {name: f"the contents of {name}".encode() for name in INSTALLERS.values()}
VALUES = {
    "needs.preflight.outputs.tag": TAG,
    "needs.preflight.outputs.version": VERSION,
    "needs.preflight.outputs.sha": support.COMMIT,
    "github.token": "made-up",
}
# The tools of the machine that runs the tests are not those of a builder.
TOOLCHAIN = {
    "rust": "rustc 1.99.0 (made-up)",
    "node": "v24.0.0",
    "npm": "11.0.0",
    "python": "3.12.0",
}
# Read from the root of the checkout by the jobs that gather the files.
COMMITTED = (
    "crates/seeky-provision/manifests/stable.json",
    "tools/seeky-pdfium/pins.json",
)


def sha256(content: bytes) -> str:
    return hashlib.sha256(content).hexdigest()


def copy_tools(work: Path) -> None:
    shutil.copytree(
        support.TOOL_DIR,
        work / "tools" / "seeky-release",
        ignore=shutil.ignore_patterns("tests", "__pycache__"),
    )


def listed(kind: str) -> dict[str, Any]:
    """What `payload.py` writes about an installer."""

    windows = kind in ("msi", "nsis")
    files = {
        name: {"sha256": sha256(f"{kind}/{name}".encode()), "run": not windows and name == "seeky"}
        for name in ("seeky", "pdfium", "notices.md", "added.so")
    }
    if kind == "appimage":
        files["AppRun"] = {"link": "usr/bin/seeky"}
    if kind in ("deb", "rpm"):
        files["(needs)"] = {"sha256": sha256(b"needs"), "run": False}
    return {"files": files, "ours": ["notices.md", "pdfium", "seeky"]}


def build_step(start: str) -> dict[str, Any]:
    """The step of the job that builds whose name starts like this."""

    [step] = [
        step
        for step in read("release.yml")["jobs"]["bundle"]["steps"]
        if step.get("name", "").startswith(start)
    ]
    return step


def matrix(github: GitHub, folder: Path) -> list[dict[str, str]]:
    failure, outputs = github.run_job(read("release.yml")["jobs"]["plan"], folder, {})
    assert failure is None, failure
    return json.loads(outputs["matrix"])["include"]


def run_build(
    github: GitHub, build: Mapping[str, str], folder: Path, budget: int | None = None
) -> str | None:
    """Measure made-up installers in `folder` with the step of the job that builds. `budget`
    takes the place of D1, so that no test has to write 200 MB."""

    copy_tools(folder)
    if budget is not None:
        lower_budget(folder, budget)
    temporary = folder / "temporary"
    (temporary / "contents").mkdir(parents=True)
    for kind in build["bundles"].split(","):
        made = folder / "target" / build["target"] / "release" / "bundle" / kind
        made.mkdir(parents=True)
        (made / INSTALLERS[kind]).write_bytes(CONTENTS[INSTALLERS[kind]])
        text = json.dumps(listed(kind))
        (temporary / "contents" / f"{kind}.json").write_text(text, encoding="utf-8")
    (folder / "apps" / "desktop").mkdir(parents=True)
    (folder / "Cargo.lock").write_bytes(b"made-up crates")
    (folder / "apps" / "desktop" / "package-lock.json").write_bytes(b"made-up packages")
    values = {**VALUES, **{f"matrix.{key}": value for key, value in build.items()}}
    job = read("release.yml")["jobs"]["bundle"]
    job = {**job, "steps": [build_step("Measure the bundles")]}
    environment = {
        "RUNNER_TEMP": temporary.as_posix(),
        "SOURCE_DATE_EPOCH": "1800000000",
        "ImageOS": "made-up",
        "ImageVersion": "20270101.1",
        "GITHUB_RUN_ID": "4711",
        "GITHUB_RUN_ATTEMPT": "1",
        "GITHUB_REF": f"refs/tags/{TAG}",
    }
    failure, _ = github.run_job(job, folder, values, environment)
    return failure


def lower_budget(work: Path, budget: int) -> None:
    path = work / "tools" / "seeky-release" / "record.py"
    text = path.read_text(encoding="utf-8")
    constant = "INSTALLER_BUDGET_BYTES = 200_000_000"
    assert constant in text
    changed = text.replace(constant, f"INSTALLER_BUDGET_BYTES = {budget}")
    path.write_text(changed, encoding="utf-8", newline="\n")


def measured_builds(folder: Path) -> Path:
    """Both builds of each system, as the job that gathers them downloads them."""

    incoming = folder / "incoming"
    github = GitHub(folder / "github")
    for number, build in enumerate(matrix(github, folder)):
        work = folder / str(number)
        failure = run_build(github, build, work)
        assert failure is None, failure
        out = work / "target" / "release-bundles" / build["id"]
        path = out / "measure.json"
        measure = json.loads(path.read_text(encoding="utf-8"))
        measure["toolchain"] = TOOLCHAIN
        path.write_text(json.dumps(measure), encoding="utf-8")
        shutil.copytree(out, incoming / f"{build['upload']}-{build['id']}")
    return incoming


class Release:
    """The folder of the jobs that gather and publish, after good builds, and a made-up GitHub."""

    def __init__(self, folder: Path, builds: Path) -> None:
        self.github = GitHub(folder / "github")
        self.work = folder / "work"
        self.dist = self.work / "dist"
        shutil.copytree(builds, self.work / "incoming")
        copy_tools(self.work)
        for name in COMMITTED:
            (self.work / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(support.REPO_ROOT / name, self.work / name)
        (self.work / "CHANGELOG.md").write_text(CHANGELOG, encoding="utf-8")
        self.github.change(tags={TAG: support.COMMIT})

    def assemble(self, **values: str) -> str | None:
        job = read("release.yml")["jobs"]["assemble"]
        failure, _ = self.github.run_job(job, self.work, {**VALUES, **values})
        return failure

    def publish(self) -> str | None:
        failure = self.assemble()
        if failure is None:
            job = read("release.yml")["jobs"]["publish"]
            failure, _ = self.github.run_job(job, self.work, VALUES)
        return failure

    def record(self) -> dict[str, Any]:
        return json.loads((self.dist / "release.json").read_text(encoding="utf-8"))

    def installer(self, kind: str) -> Path:
        return next(self.work.glob(f"incoming/*/{INSTALLERS[kind]}"))

    def measurement(self, system: str, build: str = "first") -> Path:
        upload = "release-bundle" if build == "first" else "release-rebuild"
        return self.work / "incoming" / f"{upload}-{system}" / "measure.json"

    def change(
        self, system: str, change: Callable[[dict[str, Any]], object], *builds: str
    ) -> None:
        """Change the measurement of these builds of a system, or of the first."""

        for build in builds or ("first",):
            path = self.measurement(system, build)
            measure = json.loads(path.read_text(encoding="utf-8"))
            change(measure)
            path.write_text(json.dumps(measure), encoding="utf-8")

    def measured(self, kind: str) -> tuple[Path, dict[str, Any], dict[str, Any]]:
        """The measurement of the first build, and in it the entry of one installer."""

        path = self.installer(kind).with_name("measure.json")
        measure = json.loads(path.read_text(encoding="utf-8"))
        return path, measure, next(a for a in measure["artifacts"] if a["format"] == kind)

    def measure(self, kind: str, build: str = "first", **changes: Any) -> None:
        system = "windows-x86_64" if kind in ("msi", "nsis") else "linux-x86_64"

        def apply(measure: dict[str, Any]) -> None:
            next(a for a in measure["artifacts"] if a["format"] == kind).update(changes)

        self.change(system, apply, build)

    def on_github(self, *, draft: bool, files: dict[str, bytes]) -> None:
        assets = self.github.folder / "assets"
        assets.mkdir()
        for name, content in files.items():
            (assets / name).write_bytes(content)
        self.github.change(releases={TAG: {"draft": draft, "notes": "from before"}})

    def files(self) -> dict[str, bytes]:
        assets = self.github.folder / "assets"
        return {path.name: path.read_bytes() for path in assets.glob("*")}

    def is_public(self) -> bool:
        release = self.github.read()["releases"].get(TAG)
        return release is not None and not release["draft"]
