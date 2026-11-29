"""Write the ``license.json`` bundle ``emit-manifest`` requires, offline.

The Stage B manifests are benchmark artifacts and never ship; the ADR-0022
license screen was done at Stage 0 on the model cards, and the SPDX identifiers
below repeat that record. The bundle names the upstream repository and the
resolved commit so the shipped-artifact review (WP-2.12) starts from provenance
rather than from this file.

    python stage-b/make_license.py --candidate bekko-a8m --root <model root> --out <dir>
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

RECORDS = {
    "bekko-a8m": {
        "spdx": "MIT",
        "repo_id": "hotchpotch/bekko-embedding-v1-a8m",
        "upstream_url": "https://huggingface.co/hotchpotch/bekko-embedding-v1-a8m",
    },
    "bekko-a25m": {
        "spdx": "MIT",
        "repo_id": "hotchpotch/bekko-embedding-v1-a25m",
        "upstream_url": "https://huggingface.co/hotchpotch/bekko-embedding-v1-a25m",
    },
    "granite-97m-r2": {
        "spdx": "Apache-2.0",
        "repo_id": "ibm-granite/granite-embedding-97m-multilingual-r2",
        "upstream_url": "https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2",
    },
    "gte-multilingual-base": {
        "spdx": "Apache-2.0",
        "repo_id": "Alibaba-NLP/gte-multilingual-base",
        "upstream_url": "https://huggingface.co/Alibaba-NLP/gte-multilingual-base",
    },
}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--candidate", required=True)
    parser.add_argument("--root", required=True, help="external Stage A model root")
    parser.add_argument("--out", required=True, help="output license directory")
    parser.add_argument("--lock", help="model-lock.json with resolved commits")
    args = parser.parse_args()

    record = dict(RECORDS[args.candidate])
    resolved = None
    if args.lock:
        lock = json.loads(Path(args.lock).read_text(encoding="utf-8"))
        entry = lock.get(args.candidate, {})
        record["repo_id"] = entry.get("repo_id", record["repo_id"])
        resolved = entry.get("resolved_commit")
        record["upstream_url"] = f"https://huggingface.co/{record['repo_id']}/tree/{resolved}"

    target = Path(args.out)
    target.mkdir(parents=True, exist_ok=True)
    licence = target / "LICENSE.txt"
    licence.write_text(
        f"{record['spdx']}\n\n"
        f"{record['repo_id']} is distributed under {record['spdx']}.\n"
        f"The canonical license text is published with the weights at\n"
        f"{record['upstream_url']} and is not redistributed here: this manifest\n"
        "is an offline benchmark artifact, not a shipped product asset.\n",
        encoding="utf-8",
    )
    notice = target / "NOTICE.txt"
    notice.write_text(
        f"{args.candidate}: {record['repo_id']}\n"
        f"Revision: {resolved or 'see model-lock.json'}\n"
        f"License: {record['spdx']} (ADR-0022 gate: allowed)\n"
        "Used as a Stage B bake-off candidate under SPEC-0005; weights are\n"
        "downloaded by the operator and never committed or redistributed.\n",
        encoding="utf-8",
    )
    (target / "license.json").write_text(
        json.dumps(
            {
                "spdx": record["spdx"],
                "status": "allowed",
                "license_file": "LICENSE.txt",
                "notice_file": "NOTICE.txt",
                "upstream_url": record["upstream_url"],
                "use_policy_note": None,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    print(f"wrote license bundle for {args.candidate} to {target.name}")


if __name__ == "__main__":
    main()
