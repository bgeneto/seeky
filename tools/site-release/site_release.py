"""Render the release-dependent blocks of the Seeky landing page.

The site is static: `site/index.html` and `site/sitemap.xml` are the deployed
bytes. This tool reads a GitHub release payload, validates the application
release, and rewrites the marked download/version blocks and the JSON-LD
fields. It never creates, uploads, or publishes a release; a tag-triggered
release is published by the Release workflow (SPEC-0015-R33), and the site
workflow runs from the completed Release run or a manual dispatch (ADR-0074).

Offline, stdlib only (Python 3.12+), internal tooling that is never shipped
(ADR-0008).

Usage:
    python tools/site-release/site_release.py update --event event.json
    python tools/site-release/site_release.py update --release release.json
    python tools/site-release/site_release.py update --release release.json --check

Exit codes: 0 success or already current; 1 a validation gate failed (or
--check found the site out of date); 2 usage; 3 an input could not be read or
parsed.
"""

from __future__ import annotations

import argparse
import datetime as _dt
import html
import json
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any

EXIT_OK = 0
EXIT_GATE = 1
EXIT_USAGE = 2
EXIT_INPUT = 3

E_INPUT = "E_INPUT"
E_TAG = "E_TAG"
E_ASSET = "E_ASSET"
E_TEMPLATE = "E_TEMPLATE"

TAG_RE = re.compile(
    r"^v(?P<version>(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*))$"
)
ACTIONS_START = "<!-- release:actions:start -->"
ACTIONS_END = "<!-- release:actions:end -->"
VERSION_START = "<!-- release:version:start -->"
VERSION_END = "<!-- release:version:end -->"
ACTIONS_INDENT = " " * 12
MONTHS = (
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
)


class SiteError(Exception):
    """A typed, path-free failure."""

    def __init__(self, code: str, message: str, exit_code: int) -> None:
        super().__init__(message)
        self.code = code
        self.message = message
        self.exit_code = exit_code


@dataclass(frozen=True)
class Asset:
    name: str
    url: str
    size: int


@dataclass(frozen=True)
class Result:
    message: str
    changed: bool
    exit_code: int = EXIT_OK


@dataclass(frozen=True)
class Rendered:
    actions: str
    version_line: str
    human_date: str
    iso_date: str
    setup_url: str
    has_linux: bool


def fail(code: str, message: str, exit_code: int = EXIT_GATE) -> None:
    raise SiteError(code, message, exit_code)


def read_json(path: Path) -> Any:
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        fail(E_INPUT, "release payload cannot be read", EXIT_INPUT)
    try:
        return json.loads(text)
    except (json.JSONDecodeError, UnicodeDecodeError):
        fail(E_INPUT, "release payload is not valid JSON", EXIT_INPUT)


def unwrap_release(payload: Any) -> dict[str, Any] | None:
    if not isinstance(payload, dict):
        fail(E_INPUT, "release payload is not a JSON object", EXIT_INPUT)
    if "release" in payload:
        if payload.get("action") != "published":
            return None
        release = payload["release"]
    else:
        release = payload
    if not isinstance(release, dict):
        fail(E_INPUT, "release payload has no release object", EXIT_INPUT)
    return release


def asset_index(release: dict[str, Any]) -> dict[str, list[dict[str, Any]]]:
    raw = release.get("assets")
    if not isinstance(raw, list):
        fail(E_ASSET, "release payload has no assets list")
    index: dict[str, list[dict[str, Any]]] = {}
    for item in raw:
        if not isinstance(item, dict):
            continue
        name = item.get("name")
        if isinstance(name, str) and name:
            index.setdefault(name, []).append(item)
    return index


def require_asset(
    index: dict[str, list[dict[str, Any]]], name: str
) -> Asset:
    matches = index.get(name, [])
    if len(matches) != 1:
        fail(E_ASSET, f"release must contain exactly one {name!r} asset")
    return asset_meta(matches[0])


def optional_asset(
    index: dict[str, list[dict[str, Any]]], name: str
) -> Asset | None:
    matches = index.get(name, [])
    if not matches:
        return None
    if len(matches) != 1:
        fail(E_ASSET, f"release must contain at most one {name!r} asset")
    return asset_meta(matches[0])


def asset_meta(item: dict[str, Any]) -> Asset:
    name = item.get("name")
    url = item.get("browser_download_url")
    size = item.get("size")
    if not isinstance(name, str) or not name:
        fail(E_ASSET, "release asset has no name")
    if not isinstance(url, str) or not url.startswith("https://"):
        fail(E_ASSET, f"release asset {name!r} has no https download URL")
    if not isinstance(size, int) or isinstance(size, bool) or size <= 0:
        fail(E_ASSET, f"release asset {name!r} has no positive byte size")
    return Asset(name=name, url=url, size=size)


def optional_linux(
    index: dict[str, list[dict[str, Any]]], version: str
) -> tuple[Asset, Asset, Asset | None] | None:
    appimage_name = f"Seeky_{version}_amd64.AppImage"
    deb_name = f"Seeky_{version}_amd64.deb"
    rpm_name = f"Seeky-{version}-1.x86_64.rpm"
    linux_like = [
        name
        for name in index
        if name.endswith((".AppImage", ".deb", ".rpm"))
    ]
    if not linux_like:
        return None
    if appimage_name not in index or deb_name not in index:
        fail(
            E_ASSET,
            "release Linux assets must be "
            f"{appimage_name!r} and {deb_name!r}",
        )
    unexpected_rpm = [
        name for name in index if name.endswith(".rpm") and name != rpm_name
    ]
    if unexpected_rpm:
        fail(E_ASSET, f"release RPM must be named {rpm_name!r}")
    return (
        require_asset(index, appimage_name),
        require_asset(index, deb_name),
        optional_asset(index, rpm_name),
    )


def display_size(size: int) -> str:
    return f"{size / 1_000_000:.1f} MB"


def release_dates(release: dict[str, Any]) -> tuple[str, str]:
    raw = release.get("published_at") or release.get("created_at")
    if not isinstance(raw, str) or not raw:
        fail(E_INPUT, "release payload has no publication date")
    try:
        moment = _dt.datetime.fromisoformat(raw.replace("Z", "+00:00"))
    except ValueError:
        fail(E_INPUT, "release payload has an invalid publication date")
    return (
        f"{MONTHS[moment.month - 1]} {moment.day}, {moment.year}",
        f"{moment.year:04d}-{moment.month:02d}-{moment.day:02d}",
    )


def release_url(release: dict[str, Any], tag: str) -> str:
    raw = release.get("html_url")
    if isinstance(raw, str) and raw.startswith("https://"):
        return raw
    return f"https://github.com/bgeneto/seeky/releases/tag/{tag}"


def render_actions(
    setup: Asset,
    msi: Asset,
    linux: tuple[Asset, Asset, Asset | None] | None,
    checksums: Asset | None,
    release_url_value: str,
) -> str:
    blocks: list[str] = [
        f"""            <a
              class="download-button"
              href="{html.escape(setup.url, quote=True)}"
            >
              <svg class="icon" aria-hidden="true"><use href="#i-download" /></svg>
              <span>
                <strong>Installer for Windows</strong>
                <small>{html.escape(setup.name)} · {display_size(setup.size)}</small>
              </span>
            </a>""",
        f"""            <a
              class="download-button download-button-secondary"
              href="{html.escape(msi.url, quote=True)}"
            >
              <svg class="icon" aria-hidden="true"><use href="#i-windows" /></svg>
              <span>
                <strong>MSI package</strong>
                <small>{html.escape(msi.name)} · {display_size(msi.size)}</small>
              </span>
            </a>""",
    ]

    if linux is not None:
        appimage, deb, rpm = linux
        blocks.extend(
            [
                f"""            <a
              class="download-button download-button-secondary"
              href="{html.escape(appimage.url, quote=True)}"
            >
              <svg class="icon" aria-hidden="true"><use href="#i-download" /></svg>
              <span>
                <strong>Linux AppImage</strong>
                <small>{html.escape(appimage.name)} · {display_size(appimage.size)}</small>
              </span>
            </a>""",
                f"""            <a
              class="download-button download-button-secondary"
              href="{html.escape(deb.url, quote=True)}"
            >
              <svg class="icon" aria-hidden="true"><use href="#i-download" /></svg>
              <span>
                <strong>Debian package</strong>
                <small>{html.escape(deb.name)} · {display_size(deb.size)}</small>
              </span>
            </a>""",
            ]
        )
        if rpm is not None:
            blocks.append(
                f"""            <a
              class="download-button download-button-secondary"
              href="{html.escape(rpm.url, quote=True)}"
            >
              <svg class="icon" aria-hidden="true"><use href="#i-download" /></svg>
              <span>
                <strong>RPM package</strong>
                <small>{html.escape(rpm.name)} · {display_size(rpm.size)}</small>
              </span>
            </a>"""
            )

    notes = [
        "              <li>Per-user install. No administrator rights needed.</li>",
        "              <li>First run downloads about 194 MB of local models, runtimes, and the OCR pack.</li>",
        "              <li>",
        "                The installer is not code-signed yet. SmartScreen may ask you to",
        "                choose <strong>More info → Run anyway</strong>.",
        "              </li>",
    ]
    if linux is not None:
        notes.append(
            "              <li>Linux: run the AppImage directly, or install the .deb "
            "or .rpm with your package manager.</li>"
        )
    blocks.append(
        '            <ul class="download-notes">\n' + "\n".join(notes) + "\n            </ul>"
    )

    links = []
    if checksums is not None:
        links.append(
            f'              <a href="{html.escape(checksums.url, quote=True)}">Checksums</a>'
        )
    links.append(
        f'              <a href="{html.escape(release_url_value, quote=True)}">Release notes</a>'
    )
    links.append('              <a href="https://github.com/bgeneto/seeky">Source code</a>')
    blocks.append(
        '            <div class="download-links">\n'
        + "\n".join(links)
        + "\n            </div>"
    )
    return "\n\n".join(blocks)


def replace_inline(text: str, start: str, end: str, body: str) -> str:
    if text.count(start) != 1 or text.count(end) != 1:
        fail(E_TEMPLATE, f"site template must contain {start!r} and {end!r} once")
    before, rest = text.split(start, 1)
    _old, after = rest.split(end, 1)
    return before + start + body + end + after


def replace_block(text: str, start: str, end: str, body: str) -> str:
    if text.count(start) != 1 or text.count(end) != 1:
        fail(E_TEMPLATE, f"site template must contain {start!r} and {end!r} once")
    before, rest = text.split(start, 1)
    _old, after = rest.split(end, 1)
    return before + start + "\n" + body + "\n" + ACTIONS_INDENT + end + after


def replace_json_string(text: str, key: str, value: str) -> str:
    pattern = re.compile(r'("' + re.escape(key) + r'"\s*:\s*")[^"]*(")')
    new, count = pattern.subn(
        lambda match: match.group(1) + json.dumps(value)[1:-1] + match.group(2),
        text,
    )
    if count != 1:
        fail(E_TEMPLATE, f"site template must contain the JSON-LD field {key!r} once")
    return new


def replace_lastmod(text: str, date: str) -> str:
    pattern = re.compile(r"<lastmod>[^<]*</lastmod>")
    new, count = pattern.subn(f"<lastmod>{date}</lastmod>", text)
    if count != 1:
        fail(E_TEMPLATE, "sitemap must contain exactly one <lastmod> element")
    return new


def render(
    release: dict[str, Any], tag: str, version: str
) -> Rendered:
    index = asset_index(release)
    setup = require_asset(index, f"Seeky_{version}_x64-setup.exe")
    msi = require_asset(index, f"Seeky_{version}_x64_en-US.msi")
    checksums = optional_asset(index, "SHA256SUMS.txt")
    linux = optional_linux(index, version)
    human_date, iso_date = release_dates(release)
    return Rendered(
        actions=render_actions(
            setup, msi, linux, checksums, release_url(release, tag)
        ),
        version_line=f"v{version} <span aria-hidden=\"true\">·</span> released {human_date}",
        human_date=human_date,
        iso_date=iso_date,
        setup_url=setup.url,
        has_linux=linux is not None,
    )


def update(payload: Any, root: Path, check: bool = False) -> Result:
    release = unwrap_release(payload)
    if release is None:
        return Result("skipped: not a published release event", changed=False)

    tag = release.get("tag_name")
    if not isinstance(tag, str) or not tag:
        fail(E_TAG, "release payload has no tag name")
    if tag.startswith("assets-"):
        return Result(f"skipped asset release {tag}", changed=False)
    if release.get("draft") is True or release.get("prerelease") is True:
        return Result(f"skipped draft or prerelease {tag}", changed=False)

    match = TAG_RE.fullmatch(tag)
    if match is None:
        fail(E_TAG, f"release tag {tag!r} is not v<major>.<minor>.<patch>")
    version = match.group("version")

    rendered = render(release, tag, version)

    index_path = root / "site" / "index.html"
    sitemap_path = root / "site" / "sitemap.xml"
    try:
        index_text = index_path.read_text(encoding="utf-8")
        sitemap_text = sitemap_path.read_text(encoding="utf-8")
    except OSError:
        fail(E_INPUT, "site files cannot be read", EXIT_INPUT)

    new_index = replace_json_string(index_text, "softwareVersion", version)
    new_index = replace_json_string(new_index, "downloadUrl", rendered.setup_url)
    new_index = replace_json_string(
        new_index,
        "operatingSystem",
        "Windows 10, Windows 11, Linux"
        if rendered.has_linux
        else "Windows 10, Windows 11",
    )
    new_index = replace_inline(
        new_index, VERSION_START, VERSION_END, rendered.version_line
    )
    new_index = replace_block(
        new_index, ACTIONS_START, ACTIONS_END, rendered.actions
    )
    new_sitemap = replace_lastmod(sitemap_text, rendered.iso_date)

    changed = new_index != index_text or new_sitemap != sitemap_text
    if check:
        if changed:
            fail(E_TEMPLATE, f"site is out of date for {tag}", EXIT_GATE)
        return Result(f"already current for {tag}", changed=False)

    if not changed:
        return Result(f"already current for {tag}", changed=False)

    try:
        index_path.write_text(new_index, encoding="utf-8", newline="\n")
        sitemap_path.write_text(new_sitemap, encoding="utf-8", newline="\n")
    except OSError:
        fail(E_INPUT, "site files cannot be written", EXIT_INPUT)
    return Result(f"updated site for {tag}", changed=True)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="site_release.py",
        description="Render the release blocks of the static landing page.",
    )
    sub = parser.add_subparsers(dest="command", required=True)
    command = sub.add_parser("update", help="update site/index.html and site/sitemap.xml")
    source = command.add_mutually_exclusive_group(required=True)
    source.add_argument("--event", type=Path, help="GitHub release event payload")
    source.add_argument("--release", type=Path, help="bare GitHub release object")
    command.add_argument("--root", type=Path, default=Path("."))
    command.add_argument(
        "--check",
        action="store_true",
        help="exit 1 instead of writing when the site is out of date",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    try:
        payload = read_json(args.event or args.release)
        result = update(payload, args.root, check=args.check)
    except SiteError as error:
        print(f"site-release: {error.code}: {error.message}", file=sys.stderr)
        return error.exit_code
    print(f"site-release: {result.message}")
    return result.exit_code


if __name__ == "__main__":
    raise SystemExit(main())
