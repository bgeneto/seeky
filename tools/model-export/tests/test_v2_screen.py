# SPEC-0005 R29: Stage A cache keying, reuse, and canonical SPEC-0003 TREC runs.
import json
import math
import re
from pathlib import Path

import pytest

from seeky_model_export.deadline import Deadline
from seeky_model_export.screen_run import ScreenError, load_dev_dataset, load_screen_spec, run_screen

RANKER_MODULE = '''
from pathlib import Path

COUNT = Path(__file__).with_name("rank-calls.txt")


class Bundle:
    def rank(self, queries, documents):
        COUNT.write_text(str(int(COUNT.read_text()) + 1) if COUNT.exists() else "1")
        result = {}
        for query in queries:
            words = set(query["text"].lower().split())
            result[query["id"]] = [
                (document["id"], float(len(words & set(document["text"].lower().split()))))
                for document in documents
            ]
        return result


def build():
    return Bundle()
'''


def _dataset(directory: Path, corpus_text: str = "contracts renewal") -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    rows = [
        {"_id": "d0", "text": f"document about {corpus_text}"},
        {"_id": "d1", "text": "unrelated cooking recipe"},
        {"_id": "d2", "text": "contracts and invoices"},
    ]
    (directory / "corpus.jsonl").write_text(
        "".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8"
    )
    queries = [
        {"_id": "q1", "text": "contracts renewal"},
        {"_id": "q0", "text": "invoices"},
    ]
    (directory / "queries.dev.jsonl").write_text(
        "".join(json.dumps(row) + "\n" for row in queries), encoding="utf-8"
    )
    return directory


def _candidates(directory: Path, *, split="dev") -> Path:
    (directory / "ranker.py").write_text(RANKER_MODULE, encoding="utf-8")
    document = {
        "schema_version": 1,
        "area": "embedder",
        "corpus": "sdc-smoke",
        "split": split,
        "limit": 10,
        "candidates": [
            {
                "id": "tiny-embed",
                "revision": "r1",
                "variant": "fp32",
                "module": "ranker.py",
                "factory": "build",
            }
        ],
    }
    path = directory / "candidates.json"
    path.write_text(json.dumps(document), encoding="utf-8")
    return path


class _Completed:
    returncode = 0


def _fake_bench(record: Path):
    def runner(command, **_kwargs):
        record.write_text(json.dumps(command), encoding="utf-8")
        output = Path(command[command.index("--output") + 1])
        output.mkdir(parents=True, exist_ok=True)
        (output / "results.json").write_text("{}\n", encoding="utf-8")
        (output / "summary.md").write_text("# summary\n", encoding="utf-8")
        (output / "pareto.json").write_text("{}\n", encoding="utf-8")
        return _Completed()

    return runner


def test_screen_cache_key_and_reuse(tmp_path):
    dataset = _dataset(tmp_path / "dataset")
    source = _candidates(tmp_path)
    cache = tmp_path / "cache"
    calls = tmp_path / "rank-calls.txt"
    command_record = tmp_path / "command.json"
    runner = _fake_bench(command_record)

    first = run_screen(
        candidates_path=source,
        dataset_path=dataset,
        cache_dir=cache,
        seeky_bench="seeky-bench",
        out_dir=tmp_path / "out-a",
        deadline=Deadline(120),
        bench_command=runner,
    )
    assert first["computed"] == 1
    assert first["reused"] == 0
    assert calls.read_text() == "1"
    assert first["bakeoff_command"][:4] == ["seeky-bench", "bakeoff", "embedder", "--stage"]
    recorded = json.loads(command_record.read_text())
    assert recorded[0] == "seeky-bench"
    assert recorded[2] == "embedder"
    assert "--candidates" in recorded and "--output" in recorded

    second = run_screen(
        candidates_path=source,
        dataset_path=dataset,
        cache_dir=cache,
        seeky_bench="seeky-bench",
        out_dir=tmp_path / "out-b",
        deadline=Deadline(120),
        bench_command=runner,
    )
    assert second["computed"] == 0
    assert second["reused"] == 1
    assert calls.read_text() == "1"

    # A changed corpus changes the input hash and recomputes exactly once.
    _dataset(tmp_path / "dataset", corpus_text="completely different words")
    third = run_screen(
        candidates_path=source,
        dataset_path=dataset,
        cache_dir=cache,
        seeky_bench="seeky-bench",
        out_dir=tmp_path / "out-c",
        deadline=Deadline(120),
        bench_command=runner,
    )
    assert third["computed"] == 1
    assert calls.read_text() == "2"

    entries = list((cache / "stage-a").glob("tiny-embed/r1/fp32/*/run.trec"))
    assert len(entries) == 2


def test_screen_emits_valid_spec0003_trec_run(tmp_path):
    dataset = _dataset(tmp_path / "dataset")
    source = _candidates(tmp_path)
    out = tmp_path / "out"

    run_screen(
        candidates_path=source,
        dataset_path=dataset,
        cache_dir=tmp_path / "cache",
        seeky_bench="seeky-bench",
        out_dir=out,
        deadline=Deadline(120),
        bench_command=_fake_bench(tmp_path / "command.json"),
    )

    runs = list((tmp_path / "cache" / "stage-a").glob("tiny-embed/r1/fp32/*/run.trec"))
    assert len(runs) == 1
    raw = runs[0].read_bytes()
    assert b"\r" not in raw
    lines = raw.decode("utf-8").splitlines()
    assert lines
    run_ids = set()
    seen_queries = []
    for line in lines:
        fields = line.split(" ")
        assert len(fields) == 6, line
        query_id, literal, target, rank, score, run_id = fields
        assert literal == "Q0"
        assert target in {"d0", "d1", "d2"}
        assert math.isfinite(float(score))
        assert re.match(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$", run_id)
        run_ids.add(run_id)
        if not seen_queries or seen_queries[-1] != query_id:
            seen_queries.append(query_id)
        assert rank.isdigit()
    assert run_ids == {"tiny-embed-r1-fp32"}
    assert seen_queries == sorted(seen_queries)
    for query in seen_queries:
        ranks = [int(line.split(" ")[3]) for line in lines if line.split(" ")[0] == query]
        assert ranks == list(range(1, len(ranks) + 1))


def test_screen_forwards_the_judgment_set_to_bakeoff(tmp_path):
    dataset = _dataset(tmp_path / "dataset")
    source = _candidates(tmp_path)
    record = tmp_path / "command.json"
    summary = run_screen(
        candidates_path=source,
        dataset_path=dataset,
        cache_dir=tmp_path / "cache",
        seeky_bench="seeky-bench",
        out_dir=tmp_path / "out-named",
        deadline=Deadline(120),
        judgment_set="sdc-v2",
        bench_command=_fake_bench(record),
    )
    recorded = json.loads(record.read_text())
    index = recorded.index("--judgment-set")
    assert recorded[index + 1] == "sdc-v2"
    assert summary["judgment_set"] == "sdc-v2"
    assert summary["bakeoff_command"][-2:] == ["--judgment-set", "sdc-v2"]

    # Without the flag the command still lets the corpus resolve its default.
    record = tmp_path / "command-default.json"
    default = run_screen(
        candidates_path=source,
        dataset_path=dataset,
        cache_dir=tmp_path / "cache",
        seeky_bench="seeky-bench",
        out_dir=tmp_path / "out-default",
        deadline=Deadline(120),
        bench_command=_fake_bench(record),
    )
    assert "--judgment-set" not in json.loads(record.read_text())
    assert "judgment_set" not in default
    assert default["bakeoff_command"][-2:] == ["--output", "<out>"]


def test_screen_rejects_test_split_candidates(tmp_path):
    path = _candidates(tmp_path, split="test")
    with pytest.raises(ScreenError):
        load_screen_spec(path)


def test_screen_dataset_rows_survive_unicode_line_separators(tmp_path):
    # MLDR texts carry U+2028/U+0085 inside a JSON string. Splitting the file
    # with str.splitlines() breaks those rows mid-string; only U+000A ends a
    # JSONL row.
    directory = _dataset(tmp_path / "dataset")
    rows = [
        {"_id": "d0", "text": "before\u2028after"},
        {"_id": "d1", "text": "nel\u0085inside"},
    ]
    (directory / "corpus.jsonl").write_text(
        "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows), encoding="utf-8"
    )
    dataset = load_dev_dataset(directory)
    assert [row["id"] for row in dataset["documents"]] == ["d0", "d1"]
    assert dataset["documents"][0]["text"] == "before\u2028after"
