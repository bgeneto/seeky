"""Offline study of the cross-language fusion candidates (plan S1.2).

Development tooling for one plan; never shipped. For each judgment set it reads
the `seeky-bench eval` outputs of four systems on the dev split: lexical only,
dense only, the default fused config (`nav-w4`), and the same config with the
lexical weight 0 in every class (`nolex`). It then scores the candidates:

- C1  per query: `nolex` when the dense top-10's dominant language differs from
      the query's declared language, else `fused` (exact: both are engine runs).
- C1L as C1, but the "query language" is the lexical top-10's dominant language
      (no language identifier needed).
- C3  as C1, and the lexical and dense top-10s share no document (exact).
- C2  approximate: for a C1-flagged query, move the fused ranking's documents in
      dense's dominant language ahead of the rest, order otherwise kept.
- C4  approximate, every query: drop every lexical-only document whose language
      does not occur in the dense top-10.

nDCG@10 uses `seeky-eval`'s formula (linear gain, log2(rank + 1) discount, ideal
from all positive judgments); the script checks it reproduces the per-query
`fused` values before reporting anything. `sdc-xlang-dev-v1` is scored on half A
only (README rule); half B is never read here.

Usage, from the repository root:
    python docs/plans/2026-12-08-cross-language-fusion/gate_study.py --runs <dir> --output <json>
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import math
import random
import sys
from pathlib import Path

SETS = {
    # set id: (corpus dir, run dir prefix for lexical/dense/fused, nolex dir)
    "sdc-xlang-dev-v1": "sdc-s",
    "sdc-v3": "sdc-s",
    "sdc-v1": "sdc-s",
    "sdc-smoke-v1": "sdc-smoke",
    "sdc-context-dev-v1": "sdc-context-dev",
}
SYSTEMS = ("lexical", "dense", "fused", "nolex")


def half_a(query_id: str) -> bool:
    digest = hashlib.sha256(f"sdc-xlang-dev-v1-halves-v1:{query_id}".encode()).hexdigest()
    return int(digest, 16) % 2 == 0


def lang(tag: str | None) -> str | None:
    return tag.split("-")[0].lower() if tag else None


def load_jsonl(path: Path) -> list[dict]:
    with path.open(encoding="utf-8") as handle:
        return [json.loads(line) for line in handle if line.strip()]


def load_run(path: Path) -> dict[str, list[str]]:
    ranked: dict[str, list[tuple[int, str]]] = collections.defaultdict(list)
    with path.open(encoding="utf-8") as handle:
        for line in handle:
            query_id, _, document_id, rank, *_ = line.split()
            ranked[query_id].append((int(rank), document_id))
    return {query_id: [doc for _, doc in sorted(rows)] for query_id, rows in ranked.items()}


def ndcg10(ranking: list[str], grades: dict[str, int]) -> float:
    actual = sum(grades.get(doc, 0) / math.log2(i + 2) for i, doc in enumerate(ranking[:10]))
    ideal_grades = sorted((g for g in grades.values() if g > 0), reverse=True)[:10]
    ideal = sum(g / math.log2(i + 2) for i, g in enumerate(ideal_grades))
    return actual / ideal if ideal else 0.0


def dominant(ranking: list[str], doc_lang: dict[str, str | None]) -> str | None:
    counts = collections.Counter(doc_lang.get(doc) for doc in ranking[:10] if doc_lang.get(doc))
    return counts.most_common(1)[0][0] if counts else None


def bootstrap(deltas: list[float], n: int = 10_000, seed: int = 7) -> tuple[float, float, float]:
    rng = random.Random(seed)
    mean = sum(deltas) / len(deltas)
    samples = sorted(sum(deltas[rng.randrange(len(deltas))] for _ in deltas) / len(deltas) for _ in range(n))
    return 100 * mean, 100 * samples[int(0.025 * n)], 100 * samples[int(0.975 * n) - 1]


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--runs", type=Path, required=True, help="directory holding <set>-<system>/ eval outputs")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)

    report: dict[str, dict] = {}
    for set_id, corpus in SETS.items():
        corpus_dir = Path("bench/corpora/sdc") / corpus
        doc_lang = {}
        with (corpus_dir / "corpus.jsonl").open(encoding="utf-8") as handle:
            for line in handle:
                row = json.loads(line)
                languages = row["metadata"].get("languages") or []
                doc_lang[row["_id"]] = lang(languages[0]) if languages else None
        qrels_dir = Path("bench/qrels/sdc") / set_id
        queries = {q["_id"]: q for q in load_jsonl(qrels_dir / "queries.dev.jsonl")}
        grades: dict[str, dict[str, int]] = collections.defaultdict(dict)
        for row in load_jsonl(qrels_dir / "qrels.dev.documents.jsonl"):
            grades[row["query_id"]][row["document_id"]] = row["grade"]
        runs = {system: load_run(args.runs / f"{set_id}-{system}" / "run.trec") for system in SYSTEMS}
        engine = {
            system: {
                q["query_id"]: q["metrics"]["ndcg_10"]
                for q in json.loads((args.runs / f"{set_id}-{system}" / "results.json").read_text(encoding="utf-8"))["quality"]["per_query"]
            }
            for system in SYSTEMS
        }
        # Queries seeky-bench did not score (code_enabled ones without --code-enabled) are left out.
        ids = sorted(q for q in queries if q in engine["fused"] and (set_id != "sdc-xlang-dev-v1" or half_a(q)))

        # Characterization: our nDCG@10 must equal seeky-eval's on the unmodified fused run.
        worst = max(abs(ndcg10(runs["fused"].get(q, []), grades[q]) - engine["fused"][q]) for q in ids)
        if worst > 1e-9:
            raise SystemExit(f"{set_id}: nDCG@10 differs from seeky-eval by {worst}")

        scores: dict[str, dict[str, float]] = {name: {} for name in ("fused", "dense", "C1", "C1L", "C3", "C5", "C2", "C4")}
        flagged = collections.Counter()
        for q in ids:
            lex, dense, fused = runs["lexical"].get(q, []), runs["dense"].get(q, []), runs["fused"].get(q, [])
            q_lang = lang(queries[q].get("language"))
            d_dom, l_dom = dominant(dense, doc_lang), dominant(lex, doc_lang)
            c1 = d_dom is not None and d_dom != q_lang
            c1l = d_dom is not None and l_dom is not None and d_dom != l_dom
            c3 = c1 and not set(lex[:10]) & set(dense[:10])
            # C5 (fixed before scoring, the one stricter variant D2 allows): at least
            # 7 of dense's top 10 in one language other than the query's, and the
            # lexical top 10 dominated by the query's language.
            d_counts = collections.Counter(doc_lang.get(d) for d in dense[:10])
            c5 = d_dom is not None and d_dom != q_lang and d_counts[d_dom] >= 7 and l_dom == q_lang
            flagged.update({"C1": c1, "C1L": c1l, "C3": c3, "C5": c5})
            scores["fused"][q] = engine["fused"][q]
            scores["dense"][q] = engine["dense"][q]
            scores["C1"][q] = engine["nolex"][q] if c1 else engine["fused"][q]
            scores["C1L"][q] = engine["nolex"][q] if c1l else engine["fused"][q]
            scores["C3"][q] = engine["nolex"][q] if c3 else engine["fused"][q]
            scores["C5"][q] = engine["nolex"][q] if c5 else engine["fused"][q]
            lexical_only = set(lex) - set(dense)
            if c1:
                # Stable partition: dense's dominant language first, the rest after.
                kept = [d for d in fused if doc_lang.get(d) == d_dom] + [d for d in fused if doc_lang.get(d) != d_dom]
                scores["C2"][q] = ndcg10(kept, grades[q])
            else:
                scores["C2"][q] = engine["fused"][q]
            dense_langs = {doc_lang.get(d) for d in dense[:10]}
            kept = [d for d in fused if not (d in lexical_only and doc_lang.get(d) not in dense_langs)]
            scores["C4"][q] = ndcg10(kept, grades[q])

        summary = {"queries": len(ids), "flagged": {k: flagged[k] for k in ("C1", "C1L", "C3", "C5")}}
        for name, values in scores.items():
            entry = {"ndcg10": round(100 * sum(values.values()) / len(ids), 2)}
            if name != "fused":
                mean, low, high = bootstrap([values[q] - scores["fused"][q] for q in ids])
                entry["vs_fused"] = [round(mean, 2), round(low, 2), round(high, 2)]
            summary[name] = entry
        report[set_id] = summary
        print(set_id, json.dumps(summary))
    args.output.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
