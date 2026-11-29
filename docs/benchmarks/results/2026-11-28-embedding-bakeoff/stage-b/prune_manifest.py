"""Keep an emitted manifest consistent with the files still on disk.

The external workspace holds one manifest per finalist; emitting copied every
variant (1.2-2.7 GB each) and the disk budget of the shared development machine
does not allow keeping the unselected ones. Every size and SHA-256 is preserved
in ``artifact-lock.json`` before a variant file is dropped; this script then
removes only the variant *entries* whose files are gone, so the manifest stays
loadable and the engine still selects the smallest parity-passing variant.

A variant is kept only when every file it declares exists with the declared
size. The script refuses to produce a component with no parity-passing variant.

    python stage-b/prune_manifest.py --manifest <ws>/manifests/<candidate>
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--manifest", required=True)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    directory = Path(args.manifest)
    path = directory / "model.json"
    manifest = json.loads(path.read_text(encoding="utf-8"))

    for component in manifest["components"]:
        kept = []
        for variant in component["variants"]:
            present = all(
                (directory / item["path"]).is_file()
                and (directory / item["path"]).stat().st_size == item["bytes"]
                for item in variant["files"]
            )
            if present:
                kept.append(variant)
            else:
                print(f"drop {component['name']}/{variant['variant_id']}")
        if not kept:
            raise SystemExit(f"{component['name']} has no locally present variant")
        if not any(variant.get("parity_group") for variant in kept):
            raise SystemExit(f"{component['name']} keeps no parity-passing variant")
        component["variants"] = kept

    if args.dry_run:
        print(json.dumps(manifest, indent=2)[:2000])
        return
    path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"pruned {path}")


if __name__ == "__main__":
    main()
