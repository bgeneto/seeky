"""Scratch frozen copy of the sdc-xlang-dev-v1 draft, ONLY to produce pooling runs (plan D6).
Never committed or published; its metrics are discarded. Records are marked with a
reviewer id that says it is not a review."""
import json, hashlib, sys, shutil
from pathlib import Path
src, dst = Path(sys.argv[1]), Path(sys.argv[2])
if dst.exists(): shutil.rmtree(dst)
dst.mkdir(parents=True)
MARK = "llm:pooling-scratch-not-a-review@d6"
def conv(name_in, name_out):
    rows = []
    for line in open(src / name_in, encoding="utf-8"):
        r = json.loads(line)
        r["provenance"]["state"] = "verified"
        r["provenance"]["verified_by"] = [MARK]
        if "judgment_set_id" in r:
            r["judgment_set_id"] = dst.name
        rows.append(json.dumps(r, ensure_ascii=False, sort_keys=True))
    (dst / name_out).write_text("".join(x + "\n" for x in rows), encoding="utf-8", newline="\n")
conv("queries.draft.jsonl", "queries.dev.jsonl")
conv("qrels.draft.documents.jsonl", "qrels.dev.documents.jsonl")
conv("qrels.draft.passages.jsonl", "qrels.dev.passages.jsonl")
(dst / "pools.dev.jsonl").write_text("", encoding="utf-8")
sha = lambda n: hashlib.sha256((dst / n).read_bytes()).hexdigest()
m = json.loads((src / "judgment-set.json").read_text(encoding="utf-8"))
n = sum(1 for _ in open(dst / "queries.dev.jsonl", encoding="utf-8"))
m.update({"state": "frozen", "judgment_set_id": dst.name,
          "file_sha256": {f: sha(f) for f in ["pools.dev.jsonl", "qrels.dev.documents.jsonl", "qrels.dev.passages.jsonl", "queries.dev.jsonl"]},
          "query_file_sha256": {"dev": sha("queries.dev.jsonl")}, "query_counts": {"dev": n, "test": 0}})
(dst / "judgment-set.json").write_text(json.dumps(m, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n")
print("scratch", dst, n)
