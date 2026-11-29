"""Fetch the Stage A reference-runtime weights, outside every Git worktree.

Pinned by commit revision. The script downloads only the files the reference
runtime needs (fp32/bf16 PyTorch weights, tokenizer, sentence-transformers
pooling and prompt configuration, any in-repo remote code), and writes
``model-lock.json`` with the resolved commit and SHA-256 of every local file so
the screen can be reproduced and audited.

No network after this step: the screen runs with HF_HUB_OFFLINE=1.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from pathlib import Path

from huggingface_hub import snapshot_download

# key -> (repo_id, resolved commit revision)
CANDIDATES: dict[str, tuple[str, str]] = {
    "e5-small": ("intfloat/multilingual-e5-small", "614241f622f53c4eeff9890bdc4f31cfecc418b3"),
    "e5-base": ("intfloat/multilingual-e5-base", "d128750597153bb5987e10b1c3493a34e5a4502a"),
    "granite-97m-r2": ("ibm-granite/granite-embedding-97m-multilingual-r2", "835ad14087e140460703cf0fae09f97d469d65c2"),
    "granite-278m": ("ibm-granite/granite-embedding-278m-multilingual", "a9cb5338491faf32b73dd17b714a31821c021bbf"),
    "granite-311m-r2": ("ibm-granite/granite-embedding-311m-multilingual-r2", ""),
    "bekko-a25m": ("hotchpotch/bekko-embedding-v1-a25m", "44f0b8af0f487acd0ccf1a7cb7ae7a29a6dfc09c"),
    "bekko-a8m": ("hotchpotch/bekko-embedding-v1-a8m", "c721113d59a1d91b447450324f51c4b3332c924a"),
    "arctic-m-v2": ("Snowflake/snowflake-arctic-embed-m-v2.0", "95c2741480856aa9666782eb4afe11959938017f"),
    "gte-multilingual-base": ("Alibaba-NLP/gte-multilingual-base", "6dde5e2ebcac02a5459a3cf310346901fa1dc8ff"),
    "potion-128m": ("minishlab/potion-multilingual-128M", "73908c3438cf03b6a01bcb9611d62b23d0726f08"),
    "bge-m3": ("BAAI/bge-m3", "5617a9f61b028005a4858fdac845db406aefb181"),
    "qwen3-embedding-0.6b": ("Qwen/Qwen3-Embedding-0.6B", "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3"),
}

ALLOW = [
    "*.json", "*.txt", "*.model", "*.safetensors", "*.py", "*.md",
    "1_Pooling/*", "2_Normalize/*", "modules.json",
]
IGNORE = [
    "onnx/*", "*onnx*", "*.bin", "*.h5", "*.msgpack", "*.gguf", "*.ot",
    "openvino/*", "*/*.png", "*/*.jpg", "*/*.webp", "*/*.gif", "imgs/*",
    "*.onnx", "*.onnx_data", "pytorch_model*",
]


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", required=True, help="external model root (never inside a worktree)")
    parser.add_argument("--only", action="append", default=None, help="fetch only these keys")
    args = parser.parse_args()
    root = Path(args.root).expanduser().resolve()
    if (root / ".git").exists():
        raise SystemExit("refusing a model root inside a Git worktree")
    root.mkdir(parents=True, exist_ok=True)
    lock_path = root / "model-lock.json"
    lock = json.loads(lock_path.read_text(encoding="utf-8")) if lock_path.is_file() else {}
    for key, (repo_id, revision) in CANDIDATES.items():
        if args.only and key not in args.only:
            continue
        target = root / "models" / key
        print(f"fetch {key}: {repo_id}@{revision or 'main'}", flush=True)
        kwargs = {"local_dir": str(target), "allow_patterns": ALLOW, "ignore_patterns": IGNORE}
        kwargs["revision"] = revision or "main"
        snapshot_download(repo_id, **kwargs)
        commit = None
        tree_dir = target / ".cache" / "huggingface" / "trees"
        for item in sorted(tree_dir.glob("*.json")) if tree_dir.is_dir() else []:
            commit = item.stem
            break
        if commit is None:
            metadata_dir = target / ".cache" / "huggingface" / "download"
            for item in sorted(metadata_dir.glob("*.metadata")):
                commit = item.read_text(encoding="utf-8").strip().splitlines()[0]
                break
        files = {}
        total = 0
        for path in sorted(target.rglob("*")):
            if not path.is_file() or ".cache" in path.parts:
                continue
            digest = sha256_file(path)
            size = path.stat().st_size
            files[str(path.relative_to(target)).replace(os.sep, "/")] = {"sha256": digest, "bytes": size}
            total += size
        lock[key] = {
            "repo_id": repo_id,
            "requested_revision": revision,
            "resolved_commit": commit or resolved.get("commit_hash"),
            "local_dir": key,
            "files": files,
            "total_bytes": total,
        }
        print(f"  {len(files)} files, {total / 1e6:.1f} MB", flush=True)
        lock_path.write_text(json.dumps(lock, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"lock: {lock_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
