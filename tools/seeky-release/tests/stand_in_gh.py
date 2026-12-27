"""Stands in for the `gh` program of GitHub in the tests of the release workflow.

It knows only the calls that the workflow makes, and refuses every other one. The made-up GitHub
is a folder: `state.json` has the runs of the workflows (newest first), the merged pull requests,
the tags, the releases, and the calls so far, and `assets` has the files of the release that the
workflow makes. `workflow.GitHub` writes it and reads it.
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
releases = state["releases"]
state["calls"].append([command, *rest])
if state["fault"] == command:
    end("a made-up failure of GitHub")

if command == "run list":
    fields = option("--json").split(",")
    runs = [
        {field: run[field] for field in fields}
        for run in state["runs"]
        if run["workflow"] == option("--workflow")
        and run["headSha"] == option("--commit", run["headSha"])
        and run["headBranch"] == option("--branch", run["headBranch"])
        and run["conclusion"] == option("--status", run["conclusion"])
    ]
    print(json.dumps(runs[: int(option("--limit", "20"))]))
elif command == "api" and rest[0].startswith("repos/made-up/seeky/commits/tags/"):
    assert rest[1:] == ["--jq", ".sha"], rest
    tag = rest[0].rpartition("/")[2]
    if tag not in state["tags"]:
        end(f"No commit found for SHA: tags/{tag}")
    print(state["tags"][tag])
elif command == "api":
    commit = rest[0].removeprefix("repos/made-up/seeky/commits/").removesuffix("/pulls")
    pulls = state["pulls"].get(commit, [])
    if option("--jq") == 'any(.[].labels[]; .name == "smoke-rebaseline")':
        print(json.dumps(any("smoke-rebaseline" in pull["labels"] for pull in pulls)))
    else:
        assert option("--jq") == ".[].body", rest
        print("\n".join(pull["body"] for pull in pulls))
elif command == "release list":
    assert set(rest[::2]) <= {"--limit", "--json"}, rest
    fields = option("--json").split(",")
    listed = [{"tagName": tag, "isDraft": one["draft"]} for tag, one in releases.items()]
    listed = listed[: int(option("--limit", "30"))]
    print(json.dumps([{field: one[field] for field in fields} for one in listed]))
elif command == "release view":
    release = releases.get(rest[0]) or end("release not found")
    viewed = {"isDraft": release["draft"], "assets": release.get("assets", [])}
    print(json.dumps({field: viewed[field] for field in option("--json").split(",")}))
elif command == "release create":
    assert "--verify-tag" in rest, "a tag that does not exist would be made"
    # The worst case: a draft beside a public release of the same tag, where the next calls find
    # the public one.
    if releases.get(rest[0], {"draft": True})["draft"]:
        notes = Path(option("--notes-file")).read_text(encoding="utf-8")
        releases[rest[0]] = {"draft": "--draft" in rest, "notes": notes}
        shutil.rmtree(ASSETS, ignore_errors=True)
elif command == "release edit":
    release = releases.get(rest[0]) or end("release not found")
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
