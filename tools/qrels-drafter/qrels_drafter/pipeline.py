"""Draft pipeline: templates + local model -> audited quarantined draft."""

from __future__ import annotations

from pathlib import Path

from . import config
from .audit import audit_rows
from .corpus import Corpus
from .emit import assign_ids, assign_splits, build_rows, write_set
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

    drafter = TemplateDrafter(corpus, spec.draft_seed)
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
