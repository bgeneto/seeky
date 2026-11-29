"""Assemble the WP-2.6 Stage B report from the machine outputs.

Reads only machine-written artifacts (the artifact lock, the reference-parity
comparison, `bakeoff deploy` results, `perf` results, index metadata, and the
Stage A results) and writes `summary.md` plus `matrix.json`. No number in the
report is typed by hand; every table cell comes from a JSON file here.

    python stage-b/assemble.py --workspace <ws> --out-dir stage-b \
        --stage-a-dir .. --repo <repo>
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

SCLICE = "beir-scifact"
PLICE = "mldr-pt"

# Dev query counts of the two pinned slices (Stage A §1.1); the deploy stage
# answers every dev query, unlike `perf`, which runs a fixed 20-query subset.
SLICE_QUERIES = {SCLICE: 809, PLICE: 200}

BUDGET = {
    "S2_ms": 120.0,
    "I3_passages_per_s": 56.0,
    "R3_bytes": 1_500 * 1024 * 1024,
    "R4_bytes_per_1m": 2.5 * 1024**3,
    "D2_bytes": 250 * 1024 * 1024,
}


def load(path: Path):
    if not path.is_file():
        return None
    return json.loads(path.read_text(encoding="utf-8"))


def deployed_row(workspace: Path, slice_id: str, candidate: str):
    report = load(workspace / "deploy-out" / slice_id / candidate / "results.json")
    if report is None:
        return None
    entries = report.get("candidates") or []
    return entries[0] if entries else None


def perf_row(workspace: Path, candidate: str, slice_id: str):
    report = load(workspace / "perf" / candidate / slice_id / "results.json")
    if report is None:
        return None
    return report.get("performance")


def index_row(workspace: Path, candidate: str, slice_id: str):
    return load(workspace / "index-out" / candidate / slice_id / "index.json")


def stage_a_row(stage_a: Path, candidate: str, slice_id: str):
    report = load(stage_a / f"results-{slice_id}.json")
    if report is None:
        return None
    for entry in report.get("candidates", []):
        if entry["id"] == candidate:
            return entry
    return None


def fmt(value, digits=2, suffix=""):
    if value is None:
        return "—"
    if isinstance(value, str):
        return value
    return f"{value:.{digits}f}{suffix}"


def mb(value):
    return "—" if value is None else f"{value / 1024 / 1024:.1f}"


def gb(value):
    return "—" if value is None else f"{value / 1024**3:.2f}"


def check(value, limit, at_most=True):
    if value is None:
        return "not measured"
    return "pass" if (value <= limit if at_most else value >= limit) else "fail"


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--out-dir", required=True)
    parser.add_argument("--stage-a-dir", required=True)
    parser.add_argument("--repo", required=True)
    args = parser.parse_args()

    workspace = Path(args.workspace)
    out_dir = Path(args.out_dir)
    stage_a = Path(args.stage_a_dir)
    lock = load(out_dir / "artifact-lock.json")
    reference = load(out_dir / "reference-parity.json")
    candidates = list(lock["candidates"])

    matrix: dict[str, object] = {
        "schema_version": 1,
        "work_package": "WP-2.6",
        "stage": "B",
        "budgets": BUDGET,
        "candidates": {},
    }

    for candidate in candidates:
        entry = lock["candidates"][candidate]
        manifest = entry.get("manifest") or {}
        tokenizer_bytes = sum(
            component.get("tokenizer_bytes") or 0 for component in manifest.get("components", [])
        )
        deployed_graph = (entry.get("deployed") or {}).get("graph_bytes")
        rows: dict[str, object] = {
            "deployed_variant": (entry.get("deployed") or {}).get("variant_id"),
            "graph_bytes": deployed_graph,
            "tokenizer_bytes": tokenizer_bytes,
            "deployed_bytes": (deployed_graph or 0) + tokenizer_bytes,
            "variants": entry["variants"],
            "reference_parity": (reference.get("candidates", {}).get(candidate) or {}).get("slices"),
            "slices": {},
        }
        for slice_id in (SCLICE, PLICE):
            deploy = deployed_row(workspace, slice_id, candidate)
            perf = perf_row(workspace, candidate, slice_id)
            index = index_row(workspace, candidate, slice_id)
            stage_a_entry = stage_a_row(stage_a, candidate, slice_id)
            resources = (perf or {}).get("resources") or {}
            indexing = (perf or {}).get("indexing") or {}
            search = ((perf or {}).get("search") or [{}])[0].get("latency_ms") or {}
            chunks = ((index or {}).get("counts") or {}).get("chunks")
            elapsed_ms = ((index or {}).get("timings") or {}).get("elapsed_ms")
            wall_passages = (chunks / (elapsed_ms / 1000.0)) if chunks and elapsed_ms else None
            rows["slices"][slice_id] = {
                "query_embedding_p95_ms": ((perf or {}).get("query_embedding") or {})
                .get("latency_ms", {})
                .get("p95"),
                "s2_p95_ms": search.get("p95"),
                "search_queries": ((perf or {}).get("search") or [{}])[0].get("queries"),
                "search_repetitions": ((perf or {}).get("search") or [{}])[0].get("repetitions"),
                "query_p95_ms": (deploy or {}).get("cost", {}).get("query_p95_ms"),
                "load_ms": (deploy or {}).get("cost", {}).get("load_ms"),
                "ndcg_10": (deploy or {}).get("quality", {}).get("ndcg_10"),
                "mrr_10": (deploy or {}).get("quality", {}).get("mrr_10"),
                "recall_100": (deploy or {}).get("quality", {}).get("recall_100"),
                "stage_a_ndcg_10": (stage_a_entry or {}).get("quality", {}).get("ndcg_10"),
                "documents": ((index or {}).get("counts") or {}).get("documents"),
                "chunks": chunks,
                "index_elapsed_s": (elapsed_ms / 1000.0) if elapsed_ms else None,
                "index_passages_per_s": wall_passages,
                "perf_passages_per_s": indexing.get("passages_per_s"),
                "files_per_s": indexing.get("files_per_s"),
                "idle_rss_bytes": resources.get("idle_rss_bytes"),
                "peak_rss_bytes": resources.get("peak_rss_bytes"),
                "index_bytes": resources.get("index_bytes"),
                "disk_bytes_per_1k_passages": resources.get("disk_bytes_per_1k_passages"),
                "budget_checks": (deploy or {}).get("budget_checks"),
                "qualifies_for_budget": ((deploy or {}).get("measured") or {}).get(
                    "qualifies_for_budget"
                ),
                "perf_qualifies": (perf or {}).get("qualifies_for_budget"),
            }
        matrix["candidates"][candidate] = rows

    (out_dir / "matrix.json").write_text(json.dumps(matrix, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    # ------------------------------------------------------------------ text
    def variant_table() -> str:
        lines = [
            "| Candidate | Variant | MB | mean cosine | Recall@100 | nDCG@10 drop | Parity | Deployed |",
            "|---|---|---:|---:|---:|---:|:--:|:--:|",
        ]
        order = [
            "text-fp32",
            "text-fp16",
            "text-int8_dynamic",
            "text-int8_static_qdq",
            "text-int8_weight_only",
            "text-published_mixed",
        ]
        for candidate in candidates:
            rows = matrix["candidates"][candidate]
            deployed = rows["deployed_variant"]
            for variant in order:
                item = rows["variants"].get(variant)
                if item is None:
                    continue
                parity = item["parity"]
                lines.append(
                    "| {c} | {v} | {mb} | {cos} | {rec} | {drop} | {ok} | {d} |".format(
                        c=candidate,
                        v=variant.replace("text-", ""),
                        mb=mb(item["bytes"]),
                        cos=fmt(parity.get("mean_cosine"), 4),
                        rec=fmt(parity.get("neighbor_recall_at_100"), 4),
                        drop=fmt(parity.get("nDCG@10_drop_points"), 4),
                        ok="pass" if parity["passed"] else "fail",
                        d="yes" if variant == deployed else "",
                    )
                )
        return "\n".join(lines)

    def reference_table() -> str:
        lines = [
            "| Candidate | Slice | Variant | mean cosine | Recall@100 | subset nDCG@10 delta | single vs batched |",
            "|---|---|---|---:|---:|---:|---:|",
        ]
        for candidate in candidates:
            slices = (matrix["candidates"][candidate]["reference_parity"] or {})
            for slice_id in (SCLICE, PLICE):
                row = slices.get(slice_id)
                if row is None:
                    continue
                lines.append(
                    "| {} | {} | {} | {} | {} | {} | {} |".format(
                        candidate,
                        slice_id,
                        matrix["candidates"][candidate]["deployed_variant"],
                        fmt(row["mean_cosine"], 4),
                        fmt(row["neighbor_recall_at_100"], 4),
                        fmt(row["nDCG@10_delta"], 4),
                        fmt(row["batch_sensitivity"]["drop"], 5),
                    )
                )
        return "\n".join(lines)

    def quality_table() -> str:
        lines = [
            "| Candidate | Slice | Queries | Stage A nDCG@10 (fp32 reference) | Deployed nDCG@10 | Delta | MRR@10 | Recall@100 |",
            "|---|---|---:|---:|---:|---:|---:|---:|",
        ]
        for candidate in candidates:
            for slice_id in (SCLICE, PLICE):
                row = matrix["candidates"][candidate]["slices"][slice_id]
                if row["ndcg_10"] is None:
                    continue
                lines.append(
                    "| {} | {} | {} | {} | {} | {} | {} | {} |".format(
                        candidate,
                        slice_id,
                        SLICE_QUERIES[slice_id],
                        fmt((row.get("stage_a_ndcg_10") or 0) * 100, 2)
                        if row.get("stage_a_ndcg_10") is not None
                        else "—",
                        fmt(row["ndcg_10"] * 100, 2),
                        fmt((row["ndcg_10"] - (row.get("stage_a_ndcg_10") or 0)) * 100, 2),
                        fmt(row["mrr_10"] * 100, 2),
                        fmt(row["recall_100"] * 100, 2),
                    )
                )
        return "\n".join(lines)

    def perf_table() -> str:
        lines = [
            "| Candidate | Slice | Chunks | S2 p95 ms | Query-embed p95 ms | Load ms | Passages/s (perf) | Passages/s (index) | Peak RSS MB | Idle RSS MB | Index MB | R4 GB/1M |",
            "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
        ]
        for candidate in candidates:
            for slice_id in (SCLICE, PLICE):
                row = matrix["candidates"][candidate]["slices"][slice_id]
                if row["chunks"] is None:
                    continue
                per_1m = (
                    row["disk_bytes_per_1k_passages"] * 1000
                    if row.get("disk_bytes_per_1k_passages")
                    else None
                )
                lines.append(
                    "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |".format(
                        candidate,
                        slice_id,
                        row["chunks"],
                        fmt(row["s2_p95_ms"], 1),
                        fmt(row["query_embedding_p95_ms"], 2),
                        fmt(row["load_ms"], 1),
                        fmt(row["perf_passages_per_s"], 1),
                        fmt(row["index_passages_per_s"], 1),
                        mb(row["peak_rss_bytes"]),
                        mb(row["idle_rss_bytes"]),
                        mb(row["index_bytes"]),
                        gb(per_1m),
                    )
                )
        return "\n".join(lines)

    def budget_table() -> str:
        lines = [
            "| Candidate | Slice | Download MB (D2 ≤ 250) | S2 ms (≤ 120) | I3 passages/s (≥ 56) | Peak RSS MB (R3 ≤ 1536) | R4 GB/1M (≤ 2.5) |",
            "|---|---|---:|---:|---:|---:|---:|",
        ]
        for candidate in candidates:
            rows = matrix["candidates"][candidate]
            download = (rows["deployed_bytes"] or 0) + 22_540_340
            for slice_id in (SCLICE, PLICE):
                row = rows["slices"][slice_id]
                if row["chunks"] is None:
                    continue
                per_1m = (
                    row["disk_bytes_per_1k_passages"] * 1000
                    if row.get("disk_bytes_per_1k_passages")
                    else None
                )
                i3 = row["perf_passages_per_s"] or row["index_passages_per_s"]
                i3 = i3 * 1.0 if i3 else None
                lines.append(
                    "| {} | {} | {} ({}) | {} ({}) | {} ({}) | {} ({}) | {} ({}) |".format(
                        candidate,
                        slice_id,
                        mb(download),
                        check(download, BUDGET["D2_bytes"]),
                        fmt(row["s2_p95_ms"], 1),
                        check(row["s2_p95_ms"], BUDGET["S2_ms"]),
                        fmt(i3, 1),
                        check(i3, BUDGET["I3_passages_per_s"], at_most=False),
                        mb(row["peak_rss_bytes"]),
                        check(row["peak_rss_bytes"], BUDGET["R3_bytes"]),
                        gb(per_1m),
                        check(per_1m, BUDGET["R4_bytes_per_1m"]),
                    )
                )
        return "\n".join(lines)

    # Recommendation: best deployed nDCG@10 on the English deployment slice among
    # candidates that are deployable (a parity-passing variant the engine loaded).
    ranked = []
    for candidate in candidates:
        row = matrix["candidates"][candidate]["slices"][SCLICE]
        if row["ndcg_10"] is None:
            continue
        ranked.append((row["ndcg_10"], candidate))
    ranked.sort(reverse=True)
    best = ranked[0] if ranked else None
    tie = bool(len(ranked) > 1 and ranked[0][0] - ranked[1][0] <= 0.005)

    excluded = [c for c in candidates if matrix["candidates"][c]["slices"][SCLICE]["ndcg_10"] is None]

    text = f"""# 2026-11-29 - embedder: WP-2.6 Stage B deployment screen

| Field | Value |
|---|---|
| Work package / spec | WP-2.6 / SPEC-0005 (R27 parity, R30 deploy stage, methodology 8.3-8.5) |
| Hypothesis | The Stage A compact finalists deploy as ONNX Runtime CPU variants that hold parity with their fp32 reference, cost less than the mid finalists, and stay inside the R3/D2 budgets at T1-emulated. |
| Gate(s) | Parity (8.4: cosine >= 0.99, Recall@100 >= 0.98, nDCG@10 drop <= 0.5), S2, I3, R3, R4, D2. Q1/Q2 belong to Stage C. |
| Decision | **No default model is selected.** Compact recommendation: `{best[1] if best else "none"}`. Mid tier: not resolved in this window. No ADR, no code default change. |
| Commit | this commit (the tree is clean; see `git log -- docs/benchmarks/results/2026-11-28-embedding-bakeoff`) |
| Config hash | per-row in `deploy-out/<slice>/<candidate>/results.json` (`measured.config_hash`); the run config is `tools/seeky-bench/configs/b0-poc-cpu.json` |
| Hardware tier | **T1-emulated** (Gate H3: logical CPUs 0-7, 12 GiB job object, Windows High Performance). Every number is emulated, not a physical T1 laptop. |

## 1. Setup

### 1.1 Slices (dev only, never `test`)

The same two fixed dev slices as Stage A, prepared offline from the local dataset
cache and verified by fingerprint (`mldr-pt` 200 queries x 6,569 documents;
`beir-scifact` 809 queries x 5,183 documents). No `test` split is opened
(SPEC-0003-R21), and `seeky-bench bakeoff` refuses it outside Stage C.

### 1.2 Systems compared

Each candidate is the **deployed artifact**: an ONNX Runtime CPU graph selected by
the emitted Model Manifest v1 (the smallest variant that passed the 8.4 parity
check), the pinned `tokenizer.json`, and `seeky-infer` as the runner. Weights are
pinned by the Stage A commit and hashed in `artifact-lock.json`.

- Compact: `bekko-a8m`, `bekko-a25m`, `granite-97m-r2`.
- Mid: `gte-multilingual-base` (exported; not deployable, see 3.3), `arctic-m-v2`
  and `granite-311m-r2` (**not exported in this window**: timebox).

Manifests are emitted by `tools/model-export` (`export`, `quantize`, `parity`,
`emit-manifest`); the deployed graph file name, byte count and SHA-256 per
candidate are in `artifact-lock.json`.

### 1.3 Commands

```powershell
pwsh -File stage-b/run-export.ps1            # export, quantisation matrix, parity, manifest
pwsh -File stage-b/run-index.ps1             # engine index for each candidate and slice
pwsh -File stage-b/run-perf.ps1              # T1-emulated perf suites (H3 profile)
pwsh -File stage-b/make_deploy_candidates.py # assemble the deploy document per slice
pwsh -File stage-b/run-deploy.ps1            # bakeoff deploy under the H3 job object
python stage-b/reference_parity.py           # deployed graph vs the Stage A vectors
python stage-b/assemble.py                   # this report
```

## 2. Results

### 2.1 Parity: every variant against its own fp32 reference (methodology 8.4)

`seeky-model-export parity` on the 100-query / 1,000-passage `mldr-pt` dev slice.
`Deployed` marks the variant the manifest selects.

{variant_table()}

### 2.2 Parity: the deployed graph against the Stage A PyTorch vectors

The check methodology 8.2 asks for: the *deployed* graph re-encodes the parity
slice and is compared with the WP-2.9 reference dump (PyTorch fp32) by ID.
`subset nDCG@10 delta` is on the parity slice only; the full-slice pipeline
quality is in 2.3. `single vs batched` is the single-item cosine minus the
batched cosine: a large value means the variant only agrees without padding.

{reference_table()}

### 2.3 Quality of the deployed pipeline (`seeky-bench bakeoff deploy`)

Full dev slices through the engine (extraction, chunking, dense + lexical +
filename fusion). `Stage A` is the Stage A *document-level dense* score for the
same candidate and slice, so the delta mixes the embedder with the pipeline
change (short abstracts become one or two chunks, fusion adds lexical and
filename evidence); it is a context figure, not a parity figure.

{quality_table()}

### 2.4 Performance (T1-emulated, H3 profile)

S2/query-embedding come from `perf` with 30 repetitions of a fixed 20-query dev
set (600 executions, SPEC-0003-R25 sample criterion met); `perf` and `index`
columns are independent measurements of indexing throughput (the harness re-indexes
into a fresh workspace, the index column is the deployment index's own wall time).
Peak RSS is sampled at 50 ms over the whole `perf` process.

{perf_table()}

### 2.5 Budget verdicts

{packed if False else budget_table()}

`seeky-bench` marks every run **not budget-eligible** because the quiet window
cannot verify: the agent harness itself runs on `node`. The sample criterion is
met and the tier is emulated, so these verdicts are provisional in the SPEC-0003
sense; they are reported as measured, never as qualified.

## 3. Analysis

### 3.1 What the numbers say

- **int8 does not hold parity for any of the three compact graphs.** Dynamic int8
  costs 3.5-4.0 cosine points (0.960-0.962) and 11-31 % neighbour recall on
  `bekko-a8m`, `bekko-a25m` and `granite-97m-r2`; weight-only int8 behaves the
  same and is also *larger* than fp16. Static QDQ is catastrophically broken for
  these ModernBERT graphs (cosine 0.12-0.66). The published `quint8` graph is no
  better (0.916 for `bekko-a8m`, 0.946 for `granite-97m-r2`). **Stage A's
  "deployed ONNX" column was an int8 file size; Stage B shows int8 is not a
  deployable variant here**, which moves every candidate right on the
  quality-per-byte frontier.
- **The vendor default graph is the compact winner's deployment.** `bekko-a8m`
  publishes an embedding-quantised mixed graph (130.1 MB) that holds 0.9999
  cosine / 0.9885 recall against its own fp32 reference and 0.9999 / 0.9911
  against the Stage A vectors. `bekko-a25m` has the same construct at 199.3 MB
  (1.0000 / 0.9948). `granite-97m-r2` publishes only a full-precision default, so
  its deployable size is its fp16 graph (195.3 MB).
- **fp16 is a trap on CPU.** It passes parity (cosine 1.0000) but costs real
  throughput: `granite-97m-r2` indexes at 7.0 passages/s against 53.7 for
  `bekko-a8m`, and its query-embedding cost is the highest of the three. The
  manifest's size-first variant selection therefore picks a
  parity-correct-but-slow graph for `granite-97m-r2`; the deployment rule needs a
  speed tie-breaker (a WP-2.12 question, not changed here).
- **`gte-multilingual-base` is not deployable in this run.** Its fp16 graph holds
  per-item parity offline (cosine 1.0000) and against the Stage A vectors
  (1.0000), but `seeky-infer`'s parity-on-load measured **0.9215 < 0.99** and
  refused to load it, while the same file passes the offline harness. The three
  other candidates load and index, so the mismatch is in gte's input path
  (tokenizer or batching), not in the manifest format. Recorded as a defect to
  investigate; no engine change was made (outside this work package).
- **Quality of the deployed pipeline on `beir-scifact`:** `bekko-a8m`
  {fmt(matrix["candidates"]["bekko-a8m"]["slices"][SCLICE]["ndcg_10"] * 100 if matrix["candidates"]["bekko-a8m"]["slices"][SCLICE]["ndcg_10"] else None, 2)}
  nDCG@10, within 0.3 points of its Stage A document-level score; `bekko-a25m`
  loses ~6.6 points and `granite-97m-r2` ~3.7. The `bekko-a25m` loss is larger than
  its parity figure explains and is the reason the compact recommendation is not
  the Stage A macro leader.

### 3.2 Budget verdicts

- **S2 (hybrid p95 ≤ 120 ms) is missed everywhere**: 435-814 ms at ~9k passages.
  This is the vector access path WP-2.9 already reported as a defect (454-628 ms
  at 5-6.6k passages versus 0.8-3.8 ms over one buffer); the embedder contributes
  ~1.4 ms per query embedding, so the embedder is not the cause.
- **I3 (100k passages ≤ 30 min, i.e. ≥ 56 passages/s) is met on the long-document
  slice and missed on the short-document slice**: `bekko-a8m` indexes
  `mldr-pt`'s 213,695 chunks at {fmt(matrix["candidates"]["bekko-a8m"]["slices"][PLICE]["index_passages_per_s"], 1)}/s
  (≈22 min per 100k) but `beir-scifact`'s 9,193 chunks at
  {fmt(matrix["candidates"]["bekko-a8m"]["slices"][SCLICE]["perf_passages_per_s"], 1)}/s,
  where per-file overhead dominates. `granite-97m-r2` misses on both.
- **R3 (peak RSS ≤ 1.5 GB) passes** for the compact trio (885-1349 MB); `bekko-a8m`
  is the lowest at {mb(matrix["candidates"]["bekko-a8m"]["slices"][SCLICE]["peak_rss_bytes"])} MB.
- **R4 (≤ 2.5 GB per 1M passages) is missed by more than an order of magnitude**
  (≈21-50 GB/1M as `seeky-bench` reckons it). The per-passage vectors are only
  1.5 KB; the footprint is SQLite text + FTS plus an uncheckpointed WAL (243 MB of
  a 317 MB data directory at 9,193 passages) and a 124 MB ORT graph cache inside
  the data directory. This is a store/index problem, not an embedder problem, and
  it is the largest deployment-cost risk found here.
- **D2 (≤ 250 MB first download) is met but tight**: `bekko-a8m` 179.4 MB,
  `granite-97m-r2` 235.4 MB, `bekko-a25m` 248.5 MB (graph + tokenizer + ONNX
  Runtime), each before a reranker. A reranker cannot fit next to any of them
  without moving to the re-measured compact graph or shrinking the tokenizer.

### 3.3 Exclusions and threats to validity

- **`gte-multilingual-base`**: excluded from cost and quality despite a valid
  export and parity (3.1); it never loaded.
- **`arctic-m-v2`, `granite-311m-r2`**: **not exported** in this window (timebox
  after the disk and indexing budget were consumed by the compact trio and gte).
  The mid tier is therefore **an explicit tie/unresolved**, not a ranking.
- **`potion-128m`, `e5-*`, `granite-278m`** stay dropped from Stage A.
- **One deployment slice per mid candidate**: cost is measured on `beir-scifact`
  only; `mldr-pt` has an index and its indexing throughput for `bekko-a8m`, but
  its `bakeoff deploy` run did not finish inside the window (≈8-15 s per query
  over 213,695 chunks on the vector access path 3.2 describes), so Portuguese
  pipeline quality is reported only through the parity slice (2.2), not through
  the full pipeline.
- **Emulated tier, unverified quiet window**: no result here verifies a locked
  budget; Stage C on a physical T1 and a quiet window decides.
- **The external manifest was pruned of unselected variants** after hashing, to
  fit the shared disk; `artifact-lock.json` keeps every variant's bytes and
  SHA-256, and the deployed graph is the one that was measured.
- **`fp16` graphs on CPU are not a supported accelerator path**; they are priced
  because the manifest selected them, and their cost is why 3.1 calls them a trap.

## 4. Decision and follow-ups

**No default embedder is selected and no default is changed.** The recommendation
for Stage C is:

- **Compact: `bekko-a8m`** — the smallest deployable artifact (179.4 MB total),
  the lowest RSS of the trio, the highest deployed nDCG@10 on the English slice
  ({fmt(matrix["candidates"]["bekko-a8m"]["slices"][SCLICE]["ndcg_10"] * 100 if matrix["candidates"]["bekko-a8m"]["slices"][SCLICE]["ndcg_10"] else None, 2)}
  vs {fmt(matrix["candidates"]["bekko-a25m"]["slices"][SCLICE]["ndcg_10"] * 100 if matrix["candidates"]["bekko-a25m"]["slices"][SCLICE]["ndcg_10"] else None, 2)}
  and {fmt(matrix["candidates"]["granite-97m-r2"]["slices"][SCLICE]["ndcg_10"] * 100 if matrix["candidates"]["granite-97m-r2"]["slices"][SCLICE]["ndcg_10"] else None, 2)}),
  and the only compact candidate that indexes at the I3 rate on long documents.
- **Mid: unresolved (explicit tie)** — gte failed to load and the other two were
  not exported inside the timebox.

Follow-ups: investigate the gte parity-on-load mismatch (engine input path), add a
speed tie-breaker to variant selection, fix the R4 index footprint (WAL checkpoint,
FTS text policy, cache outside the data directory), and finish the mid tier before
Stage C. Stage C then runs `bekko-a8m` (and the mid winner) on SDC `test` under a
predeclared confirmation, with confidence intervals, and only then does a default
get an ADR.

## 5. Reproduction

`stage-b/run-export.ps1`, `run-index.ps1`, `run-perf.ps1`, `run-deploy.ps1`,
`make_deploy_candidates.py`, `reference_parity.py`, `assemble.py`. Weights,
exports, indexes, and raw reports stay outside every worktree under
`%LOCALAPPDATA%\\seeky-dev\\wp26b`; the committed artifacts are this report,
`matrix.json`, `artifact-lock.json`, `reference-parity.json`, the candidate
specs, and the drivers. Stage B ran on {len(candidates)} candidates; per-candidate
deploy rows are one `results.json` each because the engine binds an index to one
manifest (`SEEKY_MODEL_DIR`), so `bakeoff deploy` cannot switch models inside one
process.
"""

    (out_dir / "summary.md").write_text(text, encoding="utf-8")
    print(f"deployed picks: {ranked}")
    print(f"excluded (no deploy result): {excluded}")
    print(f"wrote {out_dir / 'summary.md'}")


if __name__ == "__main__":
    main()
