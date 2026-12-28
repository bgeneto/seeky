"""Stage the files a pinned asset manifest names, from committed pack recipes.

The ``publish-assets`` workflow (SPEC-0013-R32, ADR-0042) runs on a hosted
runner whose checkout holds no model weights (AGENTS 7). This module rebuilds
every file of a channel manifest into a staging directory at its manifest path,
from the ``pack.json`` of the recipe whose ``asset`` matches, so that
``seeky-publish`` can hash and upload it:

* ``{"recipe": "<file>"}`` copies a file committed in the recipe directory;
* ``{"url": "<https url>", "sha256": "<hex>"}`` downloads a pinned upstream
  file and checks its digest;
* ``{"wrap_published": {"url": ..., "sha256": ..., "pooling": "mean"|"cls"}}``
  downloads a pinned vendor ONNX graph, checks its digest, and appends the
  manifest's pooling and L2 normalisation (``wrap_published.py``);
* ``{"dequantize_published": {"url": ..., "sha256": ...}}`` downloads a pinned
  vendor INT8 ONNX graph, checks its digest, and rewrites it in FP32
  (``dequantize_published.py``);
* ``{"wheel_member": {"url": ..., "sha256": ..., "member": "<path>"}}``
  downloads a pinned Python wheel, checks its digest, and extracts one member
  (the WebGPU plugin and its DXC/Agility files).

Every staged file is then checked against the manifest's ``bytes`` and
``sha256`` before anything is uploaded. A file that does not rebuild byte for
byte is refused, so the runner never publishes bytes the manifest does not pin.
A manifest asset without a recipe is refused too; such an asset is published
from the maintainer's machine instead (D-0156).

A release gets all the files of its manifest, also those that did not change.
With ``--reuse <folder>``, a file that is in the folder under its SHA-256 (as
in an asset release) is checked and copied from there and not built. This also
stages an asset without a recipe, when the folder has every one of its files.

    python -m seeky_model_export.stage_pack --manifest <stable.json> \
        --recipes tools/model-export/recipes --out <staging dir> \
        [--reuse <folder>]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sys
import tempfile
import urllib.request
import zipfile
from collections.abc import Callable
from pathlib import Path, PurePosixPath

USER_AGENT = "seeky-stage-pack"
CHUNK = 1024 * 1024

Fetch = Callable[[str, Path], None]

# Source-built packs have no wheel/url recipe: they are built from the pinned
# ORT source with a committed patch and staged by hand from the maintainer
# machine (D-0156). Keep this list narrow and named so a new unpinned asset
# cannot silently skip the recipe check.
MANUAL_ASSETS = {
    "ep/webgpu/0.6.0-seeky.1-linux-x64": (
        "Linux adapter-aware WebGPU pack built from pinned ONNX Runtime "
        "2b68ec0f + select-vulkan-adapter.patch; see "
        "tools/model-export/recipes/webgpu-ep-linux-x64/adapter-selection.md"
    ),
    "ep/webgpu/0.6.0-seeky.2-windows-x64": (
        "Windows adapter-aware WebGPU pack built from pinned ONNX Runtime "
        "2b68ec0f + select-physical-adapter.patch and the pinned DXC patch; "
        "see tools/model-export/recipes/webgpu-ep-windows-x64/adapter-selection.md"
    ),
    "rerank/hs-rerank-1/6bc7caf4": (
        "Reranker model staged from the pinned Hugging Face revision; see "
        "tools/model-export/recipes/reranker-hs-rerank-1/README.md"
    ),
}


class StageError(Exception):
    """A manifest file could not be staged exactly as the manifest pins it."""


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(CHUNK), b""):
            digest.update(block)
    return digest.hexdigest()


def _https_only(url: str) -> None:
    if not url.startswith("https://"):
        raise StageError(f"source is not an HTTPS URL: {url}")


def https_fetch(url: str, destination: Path) -> None:
    """Download ``url`` to ``destination``; redirects must stay on HTTPS."""
    _https_only(url)
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(request, timeout=120) as response:  # noqa: S310 - HTTPS checked
        _https_only(response.geturl())
        with destination.open("wb") as out:
            shutil.copyfileobj(response, out, CHUNK)


def _relative(path: str) -> PurePosixPath:
    posix = PurePosixPath(path)
    if (
        not path
        or "\\" in path
        or posix.is_absolute()
        or any(part in ("", ".", "..") for part in path.split("/"))
        or ":" in posix.parts[0]
    ):
        raise StageError(f"not a contained relative POSIX path: {path!r}")
    return posix


def _load_recipes(recipes_root: Path) -> dict[str, tuple[Path, dict]]:
    recipes: dict[str, tuple[Path, dict]] = {}
    for pack_file in sorted(recipes_root.glob("*/pack.json")):
        pack = json.loads(pack_file.read_text(encoding="utf-8"))
        asset = pack.get("asset")
        if not isinstance(asset, str) or not isinstance(pack.get("files"), list):
            raise StageError(f"{pack_file}: needs an 'asset' id and a 'files' list")
        if asset in recipes:
            raise StageError(f"two pack recipes name asset {asset}")
        recipes[asset] = (pack_file.parent, pack)
    return recipes


def _download_pinned(source: dict, scratch: Path, fetch: Fetch, label: str) -> Path:
    url, sha256 = source.get("url"), source.get("sha256")
    if not isinstance(url, str) or not isinstance(sha256, str):
        raise StageError(f"{label}: a downloaded source needs 'url' and 'sha256'")
    _https_only(url)
    target = scratch / hashlib.sha256(url.encode()).hexdigest()
    fetch(url, target)
    actual = _sha256(target)
    if actual != sha256.lower():
        raise StageError(f"{label}: upstream {url} has sha256 {actual}, recipe pins {sha256}")
    return target


def _wrap(source: Path, destination: Path, pooling: str) -> None:
    from seeky_model_export.wrap_published import wrap  # needs onnx; imported on use

    wrap(source, destination, pooling)


def _dequantize(source: Path, destination: Path, label: str) -> None:
    # needs onnx; imported on use
    from seeky_model_export.dequantize_published import DequantizeError, convert

    try:
        convert(source, destination)
    except DequantizeError as error:
        raise StageError(f"{label}: {error}") from error


def _build(
    recipe_dir: Path, source: dict, destination: Path, scratch: Path, fetch: Fetch, label: str
) -> None:
    known = ("recipe", "url", "wrap_published", "dequantize_published", "wheel_member")
    kinds = [kind for kind in known if kind in source]
    if len(kinds) != 1:
        raise StageError(f"{label}: exactly one of {', '.join(known)} is required")
    kind = kinds[0]
    if kind == "recipe":
        relative = _relative(source["recipe"])
        shutil.copyfile(recipe_dir.joinpath(*relative.parts), destination)
    elif kind == "url":
        shutil.copyfile(_download_pinned(source, scratch, fetch, label), destination)
    elif kind == "wheel_member":
        spec = source["wheel_member"]
        member = spec.get("member")
        if not isinstance(member, str):
            raise StageError(f"{label}: wheel_member needs a 'member'")
        archive = _download_pinned(spec, scratch, fetch, label)
        try:
            with zipfile.ZipFile(archive) as wheel:
                with wheel.open(member) as source_file, destination.open("wb") as out:
                    shutil.copyfileobj(source_file, out, CHUNK)
        except (KeyError, zipfile.BadZipFile) as error:
            raise StageError(f"{label}: cannot read {member!r} from the wheel: {error}") from error
    elif kind == "dequantize_published":
        pinned = _download_pinned(source["dequantize_published"], scratch, fetch, label)
        _dequantize(pinned, destination, label)
    else:
        wrapped = source["wrap_published"]
        pooling = wrapped.get("pooling")
        if pooling not in ("mean", "cls"):
            raise StageError(f"{label}: wrap_published pooling must be mean or cls")
        _wrap(_download_pinned(wrapped, scratch, fetch, label), destination, pooling)


def stage(
    manifest_path: Path,
    recipes_root: Path,
    out_dir: Path,
    fetch: Fetch = https_fetch,
    reuse: Path | None = None,
) -> list[str]:
    """Stage every manifest file under ``out_dir``; returns the staged paths.

    ``reuse`` is a folder with files that are named by their SHA-256.
    """
    if reuse is not None and not reuse.is_dir():
        raise StageError(f"--reuse is not a folder: {reuse}")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    recipes = _load_recipes(recipes_root)
    staged: list[str] = []
    out_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="seeky-stage-") as scratch_dir:
        scratch = Path(scratch_dir)
        for asset in manifest.get("assets", []):
            asset_id = asset.get("id")
            files = asset.get("files", [])
            published = {
                file["path"]: reuse / file["sha256"]
                for file in files
                if reuse is not None and (reuse / file["sha256"]).is_file()
            }
            # Only an asset with a file to build needs a recipe.
            sources: dict = {}
            if not files or len(published) < len(files):
                if asset_id in MANUAL_ASSETS:
                    raise StageError(
                        f"{asset_id} has no automated recipe; stage it on the maintainer's "
                        f"machine (D-0156): {MANUAL_ASSETS[asset_id]}"
                    )
                if asset_id not in recipes:
                    raise StageError(
                        f"no pack recipe for asset {asset_id}; publish it from the "
                        "maintainer's machine (seeky-publish --store gh, D-0156)"
                    )
                recipe_dir, pack = recipes[asset_id]
                sources = {entry.get("path"): entry.get("from") for entry in pack["files"]}
            for file in files:
                path = file["path"]
                label = f"{asset_id}: {path}"
                stored = published.get(path)
                source = sources.get(path)
                if stored is None and not isinstance(source, dict):
                    raise StageError(f"{label}: the pack recipe has no source for this file")
                destination = out_dir.joinpath(*_relative(path).parts)
                destination.parent.mkdir(parents=True, exist_ok=True)
                if stored is None:
                    _build(recipe_dir, source, destination, scratch, fetch, label)
                else:
                    shutil.copyfile(stored, destination)
                size, digest = destination.stat().st_size, _sha256(destination)
                if size != file["bytes"] or digest != file["sha256"]:
                    destination.unlink()
                    origin = "rebuilt" if stored is None else "reused"
                    raise StageError(
                        f"{label}: {origin} {size} B sha256 {digest}, manifest pins "
                        f"{file['bytes']} B sha256 {file['sha256']}"
                    )
                staged.append(path)
            if reuse is not None:
                built = len(files) - len(published)
                print(f"{asset_id}: {len(published)} reused, {built} built")
    return staged


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--recipes", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument(
        "--reuse",
        type=Path,
        help="folder with files named by their SHA-256, as in an asset release: "
        "a file that is there is copied, not built, also for an asset without a recipe",
    )
    args = parser.parse_args(argv)
    try:
        staged = stage(args.manifest, args.recipes, args.out, reuse=args.reuse)
    except (StageError, OSError, ValueError, KeyError) as error:
        print(f"stage-pack: {error}", file=sys.stderr)
        return 1
    print(f"staged {len(staged)} files under {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
