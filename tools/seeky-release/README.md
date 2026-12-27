# seeky-release

What the [Release workflow](../../.github/workflows/release.yml) runs to check, describe, and
publish a version ([SPEC-0015](../../docs/specs/SPEC-0015-release-packaging-and-signing.md),
[ADR-0110](../../docs/adr/0110-a-release-is-checked-by-its-workflow.md)). Python 3.12 without other
packages; never shipped.

| Script | What it does |
|---|---|
| `payload.py` | unpacks each installer, refuses whatever nobody expects in it, and lists what is in it |
| `record.py` | measures the installers of a build, compares the two builds, and makes `release.json` |
| `tag_release.py` | looks at tags, releases, exceptions of `deny.toml`, and the public files of the models; gathers the files, writes `SHA256SUMS.txt` and the notes, and compares what GitHub gives back |

`python tools/seeky-release/<script> --help` says how each one is called.

## Publish a version

Push the tag `v<major>.<minor>.<patch>`. That is a decision of the maintainer. CI and the smoke gate
must be green for the commit, and the models that the program downloads must be public already.

## Try a branch first

Start the workflow by hand, without a tag. It builds and checks everything and publishes nothing:

```powershell
gh workflow run release.yml --ref <branch> -f publish=false
```

The notes and the files are at the end of the page of the run.

## When a release stops

The log of the job says what is wrong; nothing is public yet.

- **An unexpected file or address:** if Seeky really needs it, add it to the list in `payload.py`.
  Whoever adds one decides that Seeky may have it.
- **The two builds differ:** if the message names two versions of the image, start *all* jobs again;
  the failed job alone would compare the same files. Otherwise look for what wrote the difference.
  Only what a packer writes can be declared, with its evidence, in ADR-0110.

## Tests

```powershell
python -m unittest discover -s tools/seeky-release/tests
```

They run the steps of the workflow with made-up installers and a made-up GitHub.
