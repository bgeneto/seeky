"""Compare the deployed ONNX variant with the Stage A reference vectors.

Methodology 8.2: Stage B reuses the Stage A cache as the parity reference, so a
deployed variant must reproduce its own reference before its speed counts. The
reference here is the WP-2.9 vector dump (PyTorch fp32 embeddings of every dev
query and document, keyed by ID); the candidate is the exact graph the emitted
manifest deploys, run through ONNX Runtime on the same text.

Only the fixed 100-query / 1,000-passage parity slice is encoded, so the check is
cheap; the rows are looked up by ID in the full-slice reference matrices, so the
comparison is still against the true Stage A vectors. The same items are encoded
one-at-a-time for a batch-sensitivity figure: a variant that only agrees when it
sees no padding is not deployable, because the engine always batches.

Output is committed and contains no dataset text.

    PYTHONPATH=tools/model-export/src python stage-b/reference_parity.py \
        --workspace <ws> --models <stage-a model root> --vectors <wp29 vectors> \
        --out stage-b/reference-parity.json
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

import numpy as np

from seeky_model_export.parity import embedding_parity

BATCH = 16
SINGLE_SAMPLE = 32


def deployed_graph(manifest: dict, directory: Path) -> tuple[str, Path]:
    variants = [
        variant
        for component in manifest["components"]
        for variant in component["variants"]
        if variant.get("parity_group")
    ]
    variants.sort(key=lambda variant: sum(item["bytes"] for item in variant["files"]))
    for variant in variants:
        path = directory / variant["files"][0]["path"]
        if path.is_file():
            return variant["variant_id"], path
    raise SystemExit("no parity-passing variant is present in the manifest directory")


def normalise(matrix: np.ndarray) -> np.ndarray:
    norms = np.linalg.norm(matrix, axis=1, keepdims=True)
    return matrix / np.clip(norms, 1e-12, None)


def load_matrix(directory: Path, kind: str) -> tuple[np.ndarray, list[str]]:
    raw = np.fromfile(directory / f"{kind}.f32", dtype=np.float32)
    ids = json.loads((directory / f"{kind}.ids.json").read_text(encoding="utf-8"))
    ids = ids if isinstance(ids, list) else ids.get("ids")
    if raw.size % len(ids) != 0:
        raise SystemExit(f"{directory}: {kind}.f32 does not match its id list")
    return normalise(raw.reshape(len(ids), -1).astype(np.float64)), list(ids)


class Encoder:
    def __init__(self, graph: Path, tokenizer) -> None:
        import onnxruntime as ort

        self.session = ort.InferenceSession(str(graph), providers=["CPUExecutionProvider"])
        self.tokenizer = tokenizer

    def _inputs(self, batch: list[str]) -> dict[str, np.ndarray]:
        encoded = self.tokenizer(
            batch, padding=True, truncation=True, max_length=512, return_tensors="np"
        )
        return {
            "input_ids": np.asarray(encoded["input_ids"], dtype=np.int64),
            "attention_mask": np.asarray(encoded["attention_mask"], dtype=np.int64),
        }

    def encode(self, texts: list[str]) -> np.ndarray:
        vectors = []
        for start in range(0, len(texts), BATCH):
            batch = texts[start : start + BATCH]
            outputs = self.session.run(None, self._inputs(batch))
            vectors.append(np.asarray(outputs[0], dtype=np.float64).reshape(len(batch), -1))
        return normalise(np.concatenate(vectors, axis=0))

    def encode_single(self, texts: list[str]) -> np.ndarray:
        vectors = [np.asarray(self.session.run(None, self._inputs([text]))[0],
                              dtype=np.float64).reshape(-1) for text in texts]
        return normalise(np.stack(vectors))


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--models", required=True, help="external Stage A model root")
    parser.add_argument("--vectors", required=True, help="WP-2.9 reference vector root")
    parser.add_argument("--out", required=True)
    parser.add_argument("--slices", default="mldr-pt,beir-scifact")
    args = parser.parse_args()

    from transformers import AutoTokenizer

    workspace = Path(args.workspace)
    models = Path(args.models)
    vectors = Path(args.vectors)
    slices = [item for item in args.slices.split(",") if item]

    report: dict[str, object] = {
        "schema_version": 1,
        "work_package": "WP-2.6",
        "spec": "SPEC-0005-R17",
        "methodology": "8.2, 8.4",
        "reference": "WP-2.9 PyTorch fp32 dev vectors (Stage A bundles)",
        "batch_size": BATCH,
        "candidates": {},
    }

    for manifest_dir in sorted((workspace / "manifests").iterdir()):
        candidate = manifest_dir.name
        model_json = manifest_dir / "model.json"
        if not model_json.is_file():
            continue
        manifest = json.loads(model_json.read_text(encoding="utf-8"))
        variant_id, graph = deployed_graph(manifest, manifest_dir)
        tokenizer = AutoTokenizer.from_pretrained(
            str(models / "models" / candidate), local_files_only=True
        )
        encoder = Encoder(graph, tokenizer)
        entry: dict[str, object] = {"variant_id": variant_id, "slices": {}}
        for slice_id in slices:
            dataset = json.loads(
                (workspace / "parity" / f"{slice_id}.dev.json").read_text(encoding="utf-8")
            )
            query_matrix, query_ids = load_matrix(vectors / candidate / slice_id, "queries")
            doc_matrix, doc_ids = load_matrix(vectors / candidate / slice_id, "docs")
            query_index = {value: index for index, value in enumerate(query_ids)}
            doc_index = {value: index for index, value in enumerate(doc_ids)}

            queries = [
                item
                for item in dataset["items"]
                if item["kind"] == "query" and item["id"] in query_index
            ]
            passages = [
                item
                for item in dataset["items"]
                if item["kind"] == "passage" and item["id"] in doc_index
            ]
            reference_queries = query_matrix[[query_index[item["id"]] for item in queries]]
            reference_passages = doc_matrix[[doc_index[item["id"]] for item in passages]]

            deployed_queries = encoder.encode([item["text"] for item in queries])
            deployed_passages = encoder.encode([item["text"] for item in passages])
            metrics = embedding_parity(
                reference_queries,
                reference_passages,
                deployed_queries,
                deployed_passages,
                [item["id"] for item in queries],
                [item["id"] for item in passages],
                qrels=dataset["qrels"],
            )

            sample = passages[:SINGLE_SAMPLE]
            single = encoder.encode_single([item["text"] for item in sample])
            sample_reference = doc_matrix[[doc_index[item["id"]] for item in sample]]
            single_cosine = float(np.mean(np.sum(single * sample_reference, axis=1)))
            batched_cosine = float(
                np.mean(np.sum(deployed_passages[: len(sample)] * sample_reference, axis=1))
            )

            entry["slices"][slice_id] = {
                "queries": len(queries),
                "passages": len(passages),
                "mean_cosine": metrics["mean_cosine"],
                "neighbor_recall_at_100": metrics["neighbor_recall_at_100"],
                "reference_nDCG@10": metrics["reference_nDCG@10"],
                "deployed_nDCG@10": metrics["candidate_nDCG@10"],
                "nDCG@10_delta": metrics["nDCG@10_delta"],
                "batch_sensitivity": {
                    "single_cosine": single_cosine,
                    "batched_cosine": batched_cosine,
                    "drop": single_cosine - batched_cosine,
                },
            }
            print(
                f"{candidate} {slice_id}: cos {metrics['mean_cosine']:.4f} "
                f"recall {metrics['neighbor_recall_at_100']:.4f} "
                f"single {single_cosine:.4f} batched {batched_cosine:.4f}"
            )
        report["candidates"][candidate] = entry

    Path(args.out).write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
