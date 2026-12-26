"""Reads a workflow of this repository and runs its scripts without GitHub (SPEC-0015-R33, R34).

`read` knows only the part of YAML that the workflows use, because Python has no reader of its
own. `GitHub` is a folder with a made-up release and made-up runs of CI: the `gh` program that the
scripts call is replaced by `stand_in_gh.py`, which works on that folder.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any, Mapping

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
