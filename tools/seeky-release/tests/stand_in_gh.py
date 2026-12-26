"""Stands in for the `gh` program of GitHub in the tests of the release workflow.

It knows only the calls that the workflow makes, and refuses every other one. The made-up GitHub
is a folder: `state.json` has the runs of the workflows, the merged pull requests, the release,
and the calls so far, and `assets` has the files of the release. `workflow.GitHub` writes it and
reads it.
"""

import hashlib
import json
import os
import shutil
import sys
from pathlib import Path

GITHUB = Path(os.environ["STAND_IN_GITHUB"])
ASSETS = GITHUB / "assets"
STATE = GITHUB / "state.json"
state = json.loads(STATE.read_text(encoding="utf-8"))


def end(message: str = "") -> None:
    STATE.write_text(json.dumps(state), encoding="utf-8")
    sys.exit(message or 0)


def option(name: str, default: str | None = None) -> str:
    if name not in rest and default is not None:
        return default
    return rest[rest.index(name) + 1]


command, rest = " ".join(sys.argv[1:3]), sys.argv[3:]
if command.startswith("api "):
    command, rest = "api", sys.argv[2:]
release = state["release"]
state["calls"].append([command, *rest])
if state["fault"] == command:
    end("a made-up failure of GitHub")

if command == "run list":
    fields = option("--json").split(",")
    print(json.dumps([
        {field: run[field] for field in fields}
        for run in state["runs"]
        if run["workflow"] == option("--workflow")
        and run["headSha"] == option("--commit", run["headSha"])
        and run["headBranch"] == option("--branch", run["headBranch"])
    ]))
elif command == "api":
    commit = rest[0].removeprefix("repos/made-up/seeky/commits/").removesuffix("/pulls")
    pulls = state["pulls"].get(commit, [])
    if option("--jq") == 'any(.[].labels[]; .name == "smoke-rebaseline")':
        print(json.dumps(any("smoke-rebaseline" in pull["labels"] for pull in pulls)))
    else:
        assert option("--jq") == ".[].body", rest
        print("\n".join(pull["body"] for pull in pulls))
elif command == "release view":
    if release is None or release["tag"] != rest[0]:
        end("release not found")
    assert rest[1:] == ["--json", "isDraft", "-q", ".isDraft"], rest
    print(json.dumps(release["draft"]))
elif command == "release create":
    assert "--verify-tag" in rest, "a tag that does not exist would be made"
    # The worst case: a draft beside a public release of the same tag, where the next calls find
    # the public one.
    if release is None or release["draft"]:
        notes = Path(option("--notes-file")).read_text(encoding="utf-8")
        state["release"] = {"tag": rest[0], "draft": "--draft" in rest, "notes": notes}
        shutil.rmtree(ASSETS, ignore_errors=True)
elif command == "release edit":
    if "--notes-file" in rest:
        release["notes"] = Path(option("--notes-file")).read_text(encoding="utf-8")
    if "--draft=false" in rest:
        release["draft"] = False
elif command == "release upload":
    ASSETS.mkdir(exist_ok=True)
    for name in rest[1:]:
        if name != "--clobber":
            shutil.copy2(name, ASSETS)
elif command == "release download":
    folder = Path(option("-D"))
    shutil.copytree(ASSETS, folder, dirs_exist_ok=True)
    installers = [path for path in folder.iterdir() if path.suffix != ".txt"]
    if state["fault"] == "a damaged file":
        installers[0].write_bytes(installers[0].read_bytes()[::-1])
    if state["fault"] == "an older run":
        lines = []
        for path in sorted(installers):
            path.write_bytes(b"older " + path.read_bytes())
            lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n")
        (folder / "SHA256SUMS.txt").write_text("".join(lines), encoding="utf-8", newline="\n")
else:
    end(f"the stand-in for gh does not know: {command}")
end()
