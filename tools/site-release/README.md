# site-release

Renders the release-dependent blocks of the static landing page in `site/`
from a GitHub release payload.

Offline, stdlib Python 3.12+, internal tooling that is never shipped
(ADR-0008). It never creates, uploads, or publishes a release; a tag-triggered
release is published by the Release workflow (SPEC-0015-R33), and this tool
only renders it. The site workflow runs from the completed Release run
(`workflow_run`) or a manual dispatch (ADR-0074).

```powershell
python tools/site-release/site_release.py update --release release.json
python tools/site-release/site_release.py update --event event.json
python tools/site-release/site_release.py update --release release.json --check
python -m unittest discover -s tools/site-release/tests
```

`--release` takes a bare GitHub release object; `--event` takes the webhook
payload with `action` and `release`. `--check` exits `1` without writing when
the site is out of date.

## What it updates

- `site/index.html` JSON-LD: `softwareVersion`, `downloadUrl`,
  `operatingSystem`.
- The block between `<!-- release:version:start -->` and
  `<!-- release:version:end -->`.
- The block between `<!-- release:actions:start -->` and
  `<!-- release:actions:end -->`: the Windows installer and MSI buttons, the
  Linux AppImage and `.deb` buttons when both assets exist, the download
  notes, and the checksum/release/source links.
- `site/sitemap.xml`: `<lastmod>`.

Sizes are decimal MB (`bytes / 1_000_000`, one decimal) to match the existing
copy. Asset names must name the release version; the Windows setup and MSI are
required, `SHA256SUMS.txt` is optional, and Linux is rendered only when both
`Seeky_<version>_amd64.AppImage` and `Seeky_<version>_amd64.deb` exist.
Releases tagged `assets-*`, drafts, and prereleases are skipped.

Exit codes: `0` success or already current; `1` a validation gate failed (or
`--check` found the site out of date); `2` usage; `3` an input could not be
read or parsed. Failures are typed (`E_*`) and never print a host path.
