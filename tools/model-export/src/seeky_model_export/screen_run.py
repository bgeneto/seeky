"""Stage A screening: reference-runtime candidates over the frozen dev set (R29).

The reference runtime produces ranks; this module caches them under
``(candidate, revision, variant, input_sha256)``, writes canonical SPEC-0003
six-column TREC runs, and hands every run to ``seeky-bench bakeoff --stage
screen``. No retrieval metric is implemented here: ``seeky-eval`` computes them.
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
from pathlib import Path
from typing import Any

from .artifacts import failure_reason, write_json
from .candidates import _load_module
from .deadline import Deadline

SCREEN_AREA = ("embedder", "reranker", "sparse", "snippet", "ocr", "visual")
RUN_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
DEFAULT_LIMIT = 100


class ScreenError(RuntimeError):
    """A typed Stage A screening failure."""


def parse_area(value: str) -> str:
    if value not in SCREEN_AREA:
        raise ScreenError(f"area must be one of: {', '.join(SCREEN_AREA)}")
    return value


def load_screen_spec(path: str | Path) -> dict[str, Any]:
    source = Path(path).expanduser().resolve()
    try:
        document = json.loads(source.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ScreenError("candidates document cannot be read as JSON") from error
    if not isinstance(document, dict):
        raise ScreenError("candidates document must be an object")
    if document.get("schema_version") != 1:
        raise ScreenError("candidates document schema_version must be 1")
    area = parse_area(document.get("area"))
    if document.get("split") != "dev":
        raise ScreenError("Stage A screening runs the dev split only")
    candidates = document.get("candidates")
    if not isinstance(candidates, list) or not candidates:
        raise ScreenError("candidates document needs a non-empty candidates list")
    seen = set()
    normalized = []
    for index, candidate in enumerate(candidates):
        if not isinstance(candidate, dict):
            raise ScreenError(f"candidate {index} must be an object")
        for key in ("id", "revision", "variant", "module", "factory"):
            if not isinstance(candidate.get(key), str) or not candidate[key]:
                raise ScreenError(f"candidate {index} needs a string {key}")
        key = (candidate["id"], candidate["revision"], candidate["variant"])
        if key in seen:
            raise ScreenError("candidate (id, revision, variant) tuples must be unique")
        seen.add(key)
        module = (source.parent / candidate["module"]).resolve()
        if not module.is_file():
            raise ScreenError(f"candidate {candidate['id']} module is missing")
        normalized.append({**candidate, "module_path": module})
    limit = document.get("limit", DEFAULT_LIMIT)
    if isinstance(limit, bool) or not isinstance(limit, int) or not 1 <= limit <= 1000:
        raise ScreenError("limit must be an integer in 1..=1000")
    return {
        "schema_version": 1,
        "area": area,
        "corpus": document.get("corpus"),
        "split": "dev",
        "limit": limit,
        "candidates": normalized,
        "source": source,
    }


def _read_jsonl(path: Path) -> list[dict[str, Any]]:
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        raise ScreenError(f"dataset file {path.name} cannot be read") from error
    # JSONL rows end at U+000A only. str.splitlines() also breaks on U+2028,
    # U+2029, and U+0085, which occur inside document text and split a row
    # mid-string.
    rows = []
    for index, raw in enumerate(text.split("\n"), start=1):
        line = raw.removesuffix("\r")
        if not line.strip():
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError as error:
            raise ScreenError(f"dataset row {index} in {path.name} is not JSON") from error
        if not isinstance(row, dict) or not isinstance(row.get("_id"), str):
            raise ScreenError(f"dataset row {index} in {path.name} needs an _id")
        rows.append(row)
    if not rows:
        raise ScreenError(f"dataset file {path.name} is empty")
    return rows


def load_dev_dataset(path: str | Path) -> dict[str, Any]:
    """Load a BEIR-layout dev screening set (corpus + queries.dev.jsonl)."""
    directory = Path(path)
    corpus = _read_jsonl(directory / "corpus.jsonl")
    queries = _read_jsonl(directory / "queries.dev.jsonl")
    for row in corpus:
        if not isinstance(row.get("text"), str):
            raise ScreenError(f"corpus row {row['_id']} needs text")
    for row in queries:
        if not isinstance(row.get("text"), str):
            raise ScreenError(f"query row {row['_id']} needs text")
    if len({row["_id"] for row in corpus}) != len(corpus):
        raise ScreenError("corpus IDs must be unique")
    if len({row["_id"] for row in queries}) != len(queries):
        raise ScreenError("query IDs must be unique")
    return {
        "documents": [{"id": row["_id"], "text": row["text"]} for row in corpus],
        "queries": [{"id": row["_id"], "text": row["text"]} for row in queries],
    }


def dataset_digest(dataset: dict[str, Any]) -> str:
    payload = json.dumps(
        {
            "documents": sorted(dataset["documents"], key=lambda row: row["id"]),
            "queries": sorted(dataset["queries"], key=lambda row: row["id"]),
        },
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=True,
    )
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def run_id_for(candidate: dict[str, Any]) -> str:
    stem = f"{candidate['id']}-{candidate['revision']}-{candidate['variant']}"
    value = re.sub(r"[^A-Za-z0-9._-]+", "-", stem).strip("-")[:64]
    if not value or not value[0].isalnum():
        raise ScreenError("candidate IDs cannot form a TREC run ID")
    if not RUN_ID.match(value):
        raise ScreenError("candidate TREC run ID is invalid")
    return value


def _key(candidate: dict[str, Any], digest: str) -> Path:
    return (
        Path(candidate["_cache"])
        / "stage-a"
        / re.sub(r"[^A-Za-z0-9._-]+", "_", candidate["id"])
        / re.sub(r"[^A-Za-z0-9._-]+", "_", candidate["revision"])
        / re.sub(r"[^A-Za-z0-9._-]+", "_", candidate["variant"])
        / digest
    )


def _format_score(value: float) -> str:
    if value != value or value in (float("inf"), float("-inf")):
        raise ScreenError("a candidate returned a non-finite score")
    return repr(float(value))


def write_trec_run(
    hits: dict[str, list[tuple[str, float]]],
    *,
    queries: list[dict[str, Any]],
    documents: set[str],
    run_id: str,
    limit: int,
    path: Path,
) -> None:
    """Write the canonical SPEC-0003 six-column run (LF, contiguous ranks)."""
    if not RUN_ID.match(run_id):
        raise ScreenError("run ID does not match the SPEC-0003 pattern")
    lines = []
    for query in sorted(queries, key=lambda row: row["id"]):
        rows = hits.get(query["id"], [])
        seen = set()
        ordered = []
        for target, score in sorted(rows, key=lambda item: (-float(item[1]), str(item[0]))):
            if target in seen:
                continue
            if target not in documents:
                raise ScreenError("a candidate returned an unknown target ID")
            seen.add(target)
            ordered.append((target, float(score)))
            if len(ordered) == limit:
                break
        for rank, (target, score) in enumerate(ordered, start=1):
            lines.append(f"{query['id']} Q0 {target} {rank} {_format_score(score)} {run_id}")
    text = "".join(line + "\n" for line in lines)
    temporary = path.with_name(path.name + ".tmp")
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        temporary.write_text(text, encoding="utf-8", newline="\n")
        temporary.replace(path)
    except OSError as error:
        temporary.unlink(missing_ok=True)
        raise ScreenError("TREC run cannot be written") from error


def _rank(bundle: Any, dataset: dict[str, Any], deadline: Deadline, key: str) -> dict[str, list[tuple[str, float]]]:
    method = getattr(bundle, "rank", None)
    if not callable(method):
        raise ScreenError("candidate bundle has no rank method for Stage A")
    deadline.check(f"screen:{key}:rank")
    try:
        result = method(dataset["queries"], dataset["documents"])
    except Exception as error:
        raise ScreenError(f"candidate ranking failed: {failure_reason(error)}") from error
    if not isinstance(result, dict):
        raise ScreenError("candidate rank must return a query-ID mapping")
    hits: dict[str, list[tuple[str, float]]] = {}
    for query_id, rows in result.items():
        if not isinstance(query_id, str) or not isinstance(rows, list):
            raise ScreenError("candidate rank returned a malformed query entry")
        parsed = []
        for row in rows:
            if (
                not isinstance(row, (list, tuple))
                or len(row) != 2
                or not isinstance(row[0], str)
                or isinstance(row[1], bool)
                or not isinstance(row[1], (int, float))
            ):
                raise ScreenError("candidate rank rows must be (target_id, score) pairs")
            parsed.append((row[0], float(row[1])))
        hits[query_id] = parsed
    return hits


def _bench_command(
    bench: str,
    *,
    area: str,
    candidates_path: Path,
    corpus: str | None,
    output: Path,
    judgment_set: str | None = None,
) -> list[str]:
    command = [
        bench,
        "bakeoff",
        area,
        "--stage",
        "screen",
        "--candidates",
        str(candidates_path),
        "--output",
        str(output),
    ]
    if corpus:
        command.extend(["--corpus", corpus])
    if judgment_set:
        command.extend(["--judgment-set", judgment_set])
    return command


def run_screen(
    *,
    candidates_path: str | Path,
    dataset_path: str | Path,
    cache_dir: str | Path,
    seeky_bench: str,
    out_dir: str | Path,
    deadline: Deadline,
    judgment_set: str | None = None,
    bench_command: Any = None,
) -> dict[str, Any]:
    """Rank every candidate, reuse cached runs, and score them with seeky-bench."""
    spec = load_screen_spec(candidates_path)
    dataset = load_dev_dataset(dataset_path)
    digest = dataset_digest(dataset)
    documents = {row["id"] for row in dataset["documents"]}
    out = Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    corpus = spec["corpus"]
    if not isinstance(corpus, str) or not corpus:
        raise ScreenError("candidates document needs a corpus ID")
    bakeoff_candidates = []
    summary = {"candidates": [], "reused": 0, "computed": 0}
    for candidate in spec["candidates"]:
        candidate = {**candidate, "_cache": cache_dir}
        key = _key(candidate, digest)
        run_file = key / "run.trec"
        meta_file = key / "cache-meta.json"
        reused = run_file.is_file() and meta_file.is_file()
        if reused:
            try:
                meta = json.loads(meta_file.read_text(encoding="utf-8"))
            except (OSError, UnicodeError, json.JSONDecodeError):
                meta = None
            reused = bool(meta) and meta.get("input_sha256") == digest
        if not reused:
            if key.exists():
                for path in key.iterdir():
                    path.unlink(missing_ok=True)
            module = _load_module(
                candidate["module_path"],
                f"seeky_stage_a_{hashlib.sha256(str(key).encode('utf-8')).hexdigest()[:12]}",
            )
            factory = getattr(module, candidate["factory"], None)
            if not callable(factory):
                raise ScreenError(f"candidate {candidate['id']} has no callable factory")
            bundle = factory()
            hits = _rank(bundle, dataset, deadline, candidate["id"])
            write_trec_run(
                hits,
                queries=dataset["queries"],
                documents=documents,
                run_id=run_id_for(candidate),
                limit=spec["limit"],
                path=run_file,
            )
            write_json(
                meta_file,
                {
                    "schema_version": 1,
                    "candidate": candidate["id"],
                    "revision": candidate["revision"],
                    "variant": candidate["variant"],
                    "input_sha256": digest,
                    "run_id": run_id_for(candidate),
                    "limit": spec["limit"],
                },
            )
            summary["computed"] += 1
        else:
            summary["reused"] += 1
        summary["candidates"].append(
            {
                "candidate": candidate["id"],
                "revision": candidate["revision"],
                "variant": candidate["variant"],
                "input_sha256": digest,
                "run_trec": str(run_file),
                "reused": reused,
            }
        )
        bakeoff_candidates.append(
            {
                "id": candidate["id"],
                "revision": candidate["revision"],
                "variant": candidate["variant"],
                "engine": candidate.get("engine", "reference"),
                "run_trec": str(run_file),
            }
        )
    bakeoff_path = out / "stage-a-candidates.json"
    write_json(
        bakeoff_path,
        {
            "schema_version": 1,
            "area": spec["area"],
            "corpus": corpus,
            "split": "dev",
            "limit": spec["limit"],
            "candidates": bakeoff_candidates,
        },
    )
    deadline.check("screen:bakeoff")
    command = _bench_command(
        seeky_bench,
        area=spec["area"],
        candidates_path=bakeoff_path,
        corpus=corpus,
        output=out,
        judgment_set=judgment_set,
    )
    runner = bench_command or subprocess.run
    try:
        completed = runner(command, capture_output=True, text=True, timeout=max(1.0, deadline.remaining()))
    except (OSError, subprocess.TimeoutExpired) as error:
        raise ScreenError(f"seeky-bench bakeoff screen could not run: {failure_reason(error)}") from error
    if getattr(completed, "returncode", 1) != 0:
        raise ScreenError("seeky-bench bakeoff screen returned a failure")
    summary["bakeoff_command"] = [
        "seeky-bench",
        "bakeoff",
        spec["area"],
        "--stage",
        "screen",
        "--candidates",
        "<out>/stage-a-candidates.json",
        "--corpus",
        corpus,
        "--output",
        "<out>",
    ]
    if judgment_set:
        summary["bakeoff_command"].extend(["--judgment-set", judgment_set])
        summary["judgment_set"] = judgment_set
    summary["results"] = "<out>/results.json"
    write_json(out / "screen.json", {"schema_version": 1, **summary})
    return summary


__all__ = [
    "DEFAULT_LIMIT",
    "SCREEN_AREA",
    "ScreenError",
    "dataset_digest",
    "load_dev_dataset",
    "load_screen_spec",
    "parse_area",
    "run_id_for",
    "run_screen",
    "write_trec_run",
]
