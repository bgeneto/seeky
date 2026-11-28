"""Draft pipeline: templates + local model -> audited quarantined draft."""

from __future__ import annotations

from pathlib import Path

from . import config
from .audit import audit_rows
from .corpus import Corpus
from .emit import assign_ids, assign_splits, build_rows, pair_strata, write_set
from .judge import build_judgments
from .model import Runner
from .semantic import build_all_llm
from .templates import build_all_templates


def run_draft(
    corpus_root: Path,
    output: Path,
    runner: Runner | None,
    *,
    spec: config.SetSpec = config.FULL_SET,
    plan: dict | None = None,
    check_minima: bool = True,
    progress=None,
) -> dict:
    """Draft the full set (or only the template categories when ``runner`` is None)."""

    plan = plan or spec.plan
    corpus = Corpus.load(Path(corpus_root))
    if progress is not None:
        progress(f"corpus loaded: {len(corpus.documents)} documents")
    drafts = build_all_templates(corpus, plan, spec.draft_seed)
    if progress is not None:
        progress(f"templates: {len(drafts)} queries ready")
    if runner is not None:
        drafts.extend(build_all_llm(corpus, runner, plan, progress))
    identified = assign_ids(drafts, spec.set_id)
    splits = assign_splits(identified, spec.split_seed, smoke=spec.smoke)
    judgments = build_judgments(corpus, [draft for _, draft in identified])
    queries, documents, passages = build_rows(corpus, identified, judgments, splits, spec)
    # Refuse to write a draft that cannot pass the WP-1.4 minima and scope rules.
    summary = audit_rows(
        queries, documents, passages, [], check_minima=check_minima, corpus=corpus, spec=spec
    )
    if progress is not None:
        progress(f"audit passed: {summary['queries']} queries")
    write_set(output, corpus.corpus_hash, splits, queries, documents, passages, spec)
    summary["output"] = str(output)
    return summary


def run_redraft(
    corpus_root: Path,
    draft_dir: Path,
    categories: list[str],
    *,
    spec: config.SetSpec = config.FULL_SET,
    unique_needles: bool = False,
) -> dict:
    """Append fresh tool drafts for ``categories`` to an existing draft set.

    Used after a review rejects a whole template category: the reviewed and
    rejected records stay byte-for-byte as they are (the audit trail), and the
    new queries get IDs after the current maximum, splits paired inside each
    new stratum (SPEC-0004 5.4), and `state: draft` provenance from this tool
    version. Query texts already in the set are never reused.
    """

    from .jsonio import load_json, read_jsonl

    unknown = sorted(set(categories) - set(config.TEMPLATE_CATEGORIES))
    if unknown:
        raise ValueError(f"not a template category: {', '.join(unknown)}")
    corpus = Corpus.load(Path(corpus_root))
    manifest = load_json(draft_dir / "judgment-set.json")
    if corpus.corpus_hash not in manifest["compatible_corpus_hashes"]:
        raise ValueError("the corpus does not match the draft set")
    queries = read_jsonl(draft_dir / "queries.draft.jsonl")
    documents = read_jsonl(draft_dir / "qrels.draft.documents.jsonl")
    passages = read_jsonl(draft_dir / "qrels.draft.passages.jsonl")
    used = {row["text"].casefold() for row in queries}
    prefix = f"q-{spec.set_id}-"
    last = max(int(row["_id"].removeprefix(prefix)) for row in queries)

    from .templates import TemplateDrafter

    drafter = TemplateDrafter(corpus, spec.draft_seed, unique_needles=unique_needles)
    drafts = []
    for category in config.TEMPLATE_CATEGORIES:
        if category not in categories:
            continue
        for slice_name, count in spec.plan.get(category, {}).items():
            drafts.extend(drafter.build(category, slice_name, count, used))
    ordered = [draft for _, draft in assign_ids(drafts, spec.set_id)]
    identified = [
        (f"{prefix}{last + index:06d}", draft) for index, draft in enumerate(ordered, start=1)
    ]
    splits = assign_splits(identified, spec.split_seed, smoke=spec.smoke)
    judgments = build_judgments(corpus, [draft for _, draft in identified])
    new_queries, new_documents, new_passages = build_rows(corpus, identified, judgments, splits, spec)
    all_queries = sorted([*queries, *new_queries], key=lambda row: row["_id"])
    all_documents = sorted(
        [*documents, *new_documents], key=lambda row: (row["query_id"], row["document_id"])
    )
    all_passages = sorted(
        [*passages, *new_passages],
        key=lambda row: (row["query_id"], row["document_id"], row["passage_id"]),
    )
    all_splits = {row["_id"]: row["split"] for row in all_queries}
    write_set(draft_dir, corpus.corpus_hash, all_splits, all_queries, all_documents, all_passages, spec)
    return {
        "added_queries": len(new_queries),
        "added_documents": len(new_documents),
        "added_passages": len(new_passages),
        "first_id": identified[0][0] if identified else None,
        "last_id": identified[-1][0] if identified else None,
    }


def run_resplit(draft_dir: Path) -> dict:
    """Re-pair dev/test over the non-rejected queries of a draft set.

    `judgments freeze-split` recomputes the SPEC-0004 5.4 assignment over the
    queries that are not rejected, so after a review rejects queries (or new
    drafts are appended) the stored splits must be recomputed the same way.
    Rejected queries keep their old split; no other field and no qrels file
    changes. An odd stratum is a drafting error: nothing is written.
    """

    from .jsonio import jsonl_bytes, load_json, pretty_bytes, read_jsonl, write_bytes

    manifest_path = draft_dir / "judgment-set.json"
    current = load_json(manifest_path)
    if current["state"] != "draft":
        raise ValueError("only a draft set can be re-split")
    queries = read_jsonl(draft_dir / "queries.draft.jsonl")
    strata: dict[tuple[str, str, str], list[str]] = {}
    for row in queries:
        if row["provenance"]["state"] != "rejected":
            key = (row["category"], row["language_slice"], row["configuration"])
            strata.setdefault(key, []).append(row["_id"])
    odd = {key: len(ids) for key, ids in strata.items() if len(ids) % 2}
    if odd:
        listed = ", ".join(f"{'/'.join(key)}={count}" for key, count in sorted(odd.items()))
        raise ValueError(f"odd strata (add or reject one draft first): {listed}")
    splits = pair_strata(strata, current["split_seed"])
    moved = 0
    for row in queries:
        new = splits.get(row["_id"])
        if new is not None and new != row["split"]:
            row["split"] = new
            moved += 1
    write_bytes(draft_dir / "queries.draft.jsonl", jsonl_bytes(queries))
    current["query_counts"] = {
        split: sum(1 for row in queries if row["split"] == split) for split in ("dev", "test")
    }
    write_bytes(manifest_path, pretty_bytes(current))
    eligible = {
        split: sum(1 for qid, value in splits.items() if value == split) for split in ("dev", "test")
    }
    return {"moved": moved, "eligible": eligible, "strata": len(strata)}


def remap_spans(old_text: str, new_text: str, spans: list[dict]) -> list[dict] | None:
    """Move UTF-8 evidence spans from ``old_text`` to the same words in ``new_text``.

    Returns None when a span's exact text no longer occurs in the new passage,
    so the caller can refuse instead of pointing evidence at other words.
    """

    old_bytes, new_bytes = old_text.encode("utf-8"), new_text.encode("utf-8")
    result: list[dict] = []
    for span in spans:
        piece = old_bytes[span["start_utf8"] : span["end_utf8"]]
        start = new_bytes.find(piece)
        if not piece or start < 0:
            return None
        nearest = start
        while start >= 0:
            if abs(start - span["start_utf8"]) < abs(nearest - span["start_utf8"]):
                nearest = start
            start = new_bytes.find(piece, start + 1)
        result.append({"end_utf8": nearest + len(piece), "start_utf8": nearest})
    return result


def run_retarget(old_corpus_root: Path, corpus_root: Path, draft_dir: Path) -> dict:
    """Point a draft set at a regenerated corpus with the same document and passage IDs.

    Used when a generator change rewrites some documents (C3: per-document
    needles) but keeps every ID: target text hashes are refreshed and evidence
    spans move to the same words. Grades and provenance are unchanged, so run it
    only after checking that the judged text still supports them; it refuses a
    missing document or passage and a span whose words disappeared.
    """

    from .jsonio import load_json, read_jsonl

    old = Corpus.load(Path(old_corpus_root))
    new = Corpus.load(Path(corpus_root))
    manifest = load_json(draft_dir / "judgment-set.json")
    if old.corpus_hash not in manifest["compatible_corpus_hashes"]:
        raise ValueError("the old corpus does not match the draft set")
    queries = read_jsonl(draft_dir / "queries.draft.jsonl")
    documents = read_jsonl(draft_dir / "qrels.draft.documents.jsonl")
    passages = read_jsonl(draft_dir / "qrels.draft.passages.jsonl")

    def passage(corpus: Corpus, document_id: str, passage_id: str):
        return next((item for item in corpus.passages(document_id) if item.id == passage_id), None)

    changed_documents = changed_passages = 0
    for row in documents:
        document = new.documents.get(row["document_id"])
        if document is None:
            raise ValueError(f"document {row['document_id']} is missing from the new corpus")
        if row["document_text_sha256"] != document.text_sha256:
            row["document_text_sha256"] = document.text_sha256
            changed_documents += 1
    for row in passages:
        before = passage(old, row["document_id"], row["passage_id"])
        after = passage(new, row["document_id"], row["passage_id"])
        if before is None or after is None:
            raise ValueError(f"passage {row['passage_id']} is missing")
        if row["passage_text_sha256"] == after.text_sha256:
            continue
        spans = remap_spans(before.text, after.text, row["evidence_spans"])
        if spans is None:
            raise ValueError(f"{row['query_id']}: evidence in {row['passage_id']} no longer occurs")
        row["evidence_spans"] = spans
        row["passage_text_sha256"] = after.text_sha256
        changed_passages += 1
    splits = {row["_id"]: row["split"] for row in queries}
    spec = config.FULL_SET if manifest["judgment_set_id"] == config.FULL_SET.set_id else config.SMOKE_SET
    write_set(draft_dir, new.corpus_hash, splits, queries, documents, passages, spec)
    return {
        "corpus_hash": new.corpus_hash,
        "document_rows": changed_documents,
        "passage_rows": changed_passages,
    }
