"""Stage A OCR screening (WP-2.11): cached reference transcripts and metrics.

Each candidate runs in its reference runtime on the frozen public-domain OCR
pages already used by the WP-0.6 gate (``ocr_data``). Transcripts are cached
under ``(candidate, revision, variant, input_sha256)`` in the same layout
``screen_run`` uses, so a repeat run loads no model, and the cached text is the
Stage B parity reference and the Stage B/C retrieval input.

The OCR quality numbers come from ``metrics``. The retrieval-impact proxy
(document nDCG@10 / Recall@10 over deterministic known-item phrase queries) uses
``metrics.ndcg_at_k``, the same discount formula as ``seeky-eval``; Stage B/C
recompute retrieval impact with ``seeky-eval`` on the scanned-document slice. See
the WP-2.11 report for why the proxy exists.
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import os
import re
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable

import numpy as np

from .artifacts import failure_reason, load_json, write_json
from .metrics import (
    character_error_rate,
    ndcg_at_k,
    normalize_ocr_text,
    strip_diacritics,
    word_error_rate,
)
from .ocr_data import load_ocr_manifest
from .offline import OfflineViolation, offline

SCREEN_VARIANT = "fp32"
RETRIEVAL_CUTOFF = 10
QUERY_WIDTH = 4
QUERIES_PER_PAGE = 2
BM25_K1 = 1.2
BM25_B = 0.75
DEFAULT_THREADS = 4
FLORENCE_COMPONENTS = ("vision_encoder", "embed_tokens", "encoder_model", "decoder_model_merged")
_MODULE_DIR = Path(__file__).resolve().parent
DEFAULT_WINRT_ADAPTER = _MODULE_DIR.parent.parent / "tools" / "winrt_ocr_adapter.py"
_WORD = re.compile(r"\w+", re.UNICODE)
_SLUG = re.compile(r"[^A-Za-z0-9._-]+")
WINRT_LANGUAGES = {"en": "en-US", "pt": "pt-BR"}

Transcriber = Callable[[Path, dict[str, Any]], str]


class OcrScreenError(RuntimeError):
    """A typed Stage A OCR screening failure."""


@dataclass(frozen=True)
class ScreenCandidate:
    """One Stage A candidate, as deployed in its reference runtime."""

    id: str
    label: str
    tier: str
    adapter: str
    revision: str
    license: str
    repository: str
    notes: str = ""
    det: tuple[str, str] | None = None
    rec: tuple[str, str] | None = None
    model_type: str | None = None
    lang_type: str | None = None
    prompt: str | None = None
    max_new_tokens: int = 1024
    probe_pages: tuple[str, ...] = ()
    onnx_repository: str | None = None
    onnx_revision: str | None = None

    def as_manifest_row(self) -> dict[str, Any]:
        """Sanitized registry row committed in the report."""
        graphs: dict[str, dict[str, str]] = {}
        for role, value in (("det", self.det), ("rec", self.rec)):
            if value is not None:
                repository, revision = value
                graphs[role] = {"repository": repository, "revision": revision}
        return {
            "id": self.id,
            "label": self.label,
            "tier": self.tier,
            "adapter": self.adapter,
            "revision": self.revision,
            "license": self.license,
            "repository": self.repository,
            "notes": self.notes,
            "prompt": self.prompt,
            "max_new_tokens": self.max_new_tokens,
            "probe_pages": list(self.probe_pages),
            "graphs": graphs,
            "onnx_snapshot": (
                {"repository": self.onnx_repository, "revision": self.onnx_revision}
                if self.onnx_repository is not None
                else None
            ),
        }


# Stage 0 survivors (candidates.md section 5); names, revisions, and licences
# re-verified at the source on 2026-11-29. Excluded rows: EXCLUDED_CANDIDATES.
CANDIDATES: tuple[ScreenCandidate, ...] = (
    ScreenCandidate(
        id="ppocrv6-tiny",
        label="PP-OCRv6 tiny det + rec",
        tier="cpu-default",
        adapter="rapidocr",
        revision="2ba1506c/2612ab37",
        license="Apache-2.0",
        repository="PaddlePaddle/PP-OCRv6_tiny_det_onnx + _rec_onnx",
        det=("PaddlePaddle/PP-OCRv6_tiny_det_onnx", "2ba1506c0380b8f0b03dd142459aac66d4421f6c"),
        rec=("PaddlePaddle/PP-OCRv6_tiny_rec_onnx", "2612ab37152ae0a677521bae4e1e3d4fb4cf7c30"),
        model_type="tiny",
        lang_type="latin",
        notes="WP-0.6 proxy; 6.2 MB; official Paddle ONNX graphs, RapidOCR reference engine",
    ),
    ScreenCandidate(
        id="ppocrv6-medium",
        label="PP-OCRv6 medium det + rec",
        tier="cpu-default",
        adapter="rapidocr",
        revision="61323801/50c7eaca",
        license="Apache-2.0",
        repository="PaddlePaddle/PP-OCRv6_medium_det_onnx + _rec_onnx",
        det=("PaddlePaddle/PP-OCRv6_medium_det_onnx", "61323801669c338b7891481ec7bac61ce31b576a"),
        rec=("PaddlePaddle/PP-OCRv6_medium_rec_onnx", "50c7eacafc52fa7bcf4194e8cd08e46f8558504b"),
        model_type="medium",
        lang_type="latin",
        notes="quality ceiling of the PP-OCRv6 size family; 73.3 MB recognizer",
    ),
    ScreenCandidate(
        id="windows-media-ocr",
        label="Windows.Media.Ocr (en-US, pt-BR packs)",
        tier="cpu-default",
        adapter="winrt",
        revision="winrt-api-1",
        license="OS component (no redistribution)",
        repository="Windows.Media.Ocr",
        notes="0 MB download, no engine to ship; Windows-only challenger",
    ),
    ScreenCandidate(
        id="florence2-base",
        label="Florence-2 base",
        tier="cpu-default",
        adapter="florence-onnx",
        revision="5ca5edf5bd017b9919c05d08aebef5e4c7ac3bac",
        license="MIT",
        repository="microsoft/Florence-2-base",
        prompt="<OCR>",
        onnx_repository="onnx-community/Florence-2-base",
        onnx_revision="d59e079711c57174f29265539fb4cc9f0f335916",
        notes=(
            "0.232B encoder-decoder; fp32 split graphs because the pinned "
            "transformers 5 stack cannot load the remote code; the card does not "
            "declare pt, so the pt CER is its eligibility evidence"
        ),
    ),
    ScreenCandidate(
        id="florence2-large",
        label="Florence-2 large",
        tier="gpu-opt-in",
        adapter="florence-onnx",
        revision="21a599d414c4d928c9032694c424fb94458e3594",
        license="MIT",
        repository="microsoft/Florence-2-large",
        prompt="<OCR>",
        onnx_repository="onnx-community/Florence-2-large",
        onnx_revision="b7751295927207b2a8c2f354af8baadea5b0404b",
        probe_pages=("en-00", "pt-00", "blank-00"),
        notes="0.777B; WP-0.6 measured it out of the CPU tier",
    ),
    ScreenCandidate(
        id="paddleocr-vl-1.5",
        label="PaddleOCR-VL 1.5",
        tier="gpu-opt-in",
        adapter="transformers",
        revision="1e5216083435c7851caad5d691ef55aab81b5949",
        license="Apache-2.0",
        repository="PaddlePaddle/PaddleOCR-VL-1.5",
        prompt="OCR:",
        notes="0.959B; the 109-language claim includes pt; community split ONNX only",
    ),
    ScreenCandidate(
        id="minicpm-ocr-1.0",
        label="MiniCPM-OCR 1.0",
        tier="gpu-opt-in",
        adapter="transformers",
        revision="883ca368d17335b9ce5aa6fef4d000ef0684fcaa",
        license="Apache-2.0",
        repository="openbmb/MiniCPM-OCR-1.0",
        notes="1.300B; the card declares en/zh, so pt coverage is measured here",
    ),
    ScreenCandidate(
        id="deepseek-ocr",
        label="DeepSeek-OCR",
        tier="gpu-opt-in",
        adapter="transformers",
        revision="9f30c71f441d010e5429c532364a86705536c53a",
        license="MIT",
        repository="deepseek-ai/DeepSeek-OCR",
        prompt="<image>\nFree OCR. ",
        notes="3.336B; GPU quality reference with a custom reference runtime",
    ),
)


@dataclass(frozen=True)
class ExcludedCandidate:
    """A Stage 0 exclusion with its reason and the governing document."""

    id: str
    license: str
    reason: str
    authority: str

    def as_manifest_row(self) -> dict[str, str]:
        return {
            "id": self.id,
            "license": self.license,
            "reason": self.reason,
            "authority": self.authority,
        }


EXCLUDED_CANDIDATES: tuple[ExcludedCandidate, ...] = (
    ExcludedCandidate(
        id="ocria-1 / ocria-nano-1",
        license="Custom OCRia Model and Code License",
        reason=(
            "revenue/funding limits plus a competing-OCR/product restriction; not an "
            "ADR-0022-allowed license"
        ),
        authority="ADR-0022; candidates.md section 5",
    ),
    ExcludedCandidate(
        id="oxr-1.0",
        license="OXR License (Apache-2.0 plus commercial/use restrictions)",
        reason="revenue/funding limits plus a competing hosted-API restriction",
        authority="ADR-0022; candidates.md section 5",
    ),
    ExcludedCandidate(
        id="gety-ocr-v0",
        license="proprietary, encrypted",
        reason="not usable or redistributable; no weights to run or port",
        authority="ADR-0022",
    ),
    ExcludedCandidate(
        id="dots.ocr",
        license="MIT plus supplemental use policy",
        reason=(
            "review-only: the supplemental agreement is not cleared by the maintainer, "
            "so it stays out of the candidate portfolio"
        ),
        authority="approved seed list in the WP-2.11 brief; ADR-0022",
    ),
    ExcludedCandidate(
        id="olmocr-7b-0825",
        license="Apache-2.0",
        reason=(
            "8.292B English-only ceiling probe: no Portuguese support and outside both "
            "tiers' size limit (Stage 0 kill rule)"
        ),
        authority="methodology section 8.2",
    ),
    ExcludedCandidate(
        id="tesseract-5",
        license="Apache-2.0",
        reason=(
            "licence allowed, but its own C/C++ engine is not installed on this "
            "screening host: priced under the runtime-cost rule, no Stage A run"
        ),
        authority="ADR-0019 runtime-cost rule; methodology section 8.3",
    ),
    ExcludedCandidate(
        id="ocrs",
        license="MIT / Apache-2.0",
        reason=(
            "pure-Rust RTen engine without a Python reference runtime: priced under the "
            "runtime-cost rule, no Stage A run"
        ),
        authority="ADR-0019 runtime-cost rule; methodology section 8.3",
    ),
)


def registry() -> dict[str, ScreenCandidate]:
    return {candidate.id: candidate for candidate in CANDIDATES}


def select(candidate_id: str) -> ScreenCandidate:
    try:
        return registry()[candidate_id]
    except KeyError as error:
        raise OcrScreenError(f"unknown OCR screening candidate: {candidate_id}") from error


def _slug(value: str) -> str:
    return _SLUG.sub("_", value).strip("_") or "candidate"


def page_records(workspace: Path) -> tuple[dict[str, Any], dict[str, str]]:
    """The frozen page manifest and its exact ground truth."""
    manifest, truth = load_ocr_manifest(workspace)
    pages = manifest.get("pages")
    if not isinstance(pages, list) or not pages:
        raise OcrScreenError("OCR screening manifest has no pages")
    for record in pages:
        if not isinstance(record, dict) or not isinstance(record.get("id"), str):
            raise OcrScreenError("OCR screening manifest page is malformed")
        if record["id"] not in truth:
            raise OcrScreenError("OCR ground truth is missing a manifest page")
    return manifest, truth


def inputs_digest(records: list[dict[str, Any]]) -> str:
    """Cache key component: the ordered (page id, image sha256) frame set."""
    payload = json.dumps(
        [[record["id"], record["sha256"]] for record in records],
        separators=(",", ":"),
        ensure_ascii=True,
    )
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def selected_records(
    records: list[dict[str, Any]], candidate: ScreenCandidate, pages: tuple[str, ...] | None
) -> list[dict[str, Any]]:
    wanted = pages if pages is not None else candidate.probe_pages
    if not wanted:
        return list(records)
    by_id = {record["id"]: record for record in records}
    missing = [page_id for page_id in wanted if page_id not in by_id]
    if missing:
        raise OcrScreenError(f"unknown OCR screening pages: {', '.join(missing)}")
    return [by_id[page_id] for page_id in wanted]


def cache_directory(
    workspace: Path, candidate: ScreenCandidate, variant: str, digest: str
) -> Path:
    return (
        workspace
        / "cache"
        / "stage-a"
        / _slug(candidate.id)
        / _slug(candidate.revision)
        / _slug(variant)
        / digest
    )


def cached_run(directory: Path) -> dict[str, Any] | None:
    """A complete cache entry, or ``None`` when it is absent or malformed."""
    meta_path = directory / "cache-meta.json"
    texts_path = directory / "texts.json"
    if not meta_path.is_file() or not texts_path.is_file():
        return None
    meta = load_json(meta_path)
    texts = load_json(texts_path)
    if not isinstance(meta, dict) or not isinstance(texts, dict):
        return None
    if set(texts) != set(meta.get("pages", [])):
        return None
    if not all(isinstance(value, str) for value in texts.values()):
        return None
    return {"texts": texts, "meta": meta}


def transcribe(
    workspace: Path,
    candidate: ScreenCandidate,
    *,
    factory: Callable[[], Transcriber],
    pages: tuple[str, ...] | None = None,
    variant: str = SCREEN_VARIANT,
    force: bool = False,
    allow_download: bool = False,
    repeat_pages: int = 1,
    deadline: Any | None = None,
) -> dict[str, Any]:
    """Run or reuse the candidate's transcripts for the selected pages.

    The cache is consulted before ``factory`` is called, so a repeat run never
    loads a model.
    """
    manifest, _truth = page_records(workspace)
    records = selected_records(manifest["pages"], candidate, pages)
    digest = inputs_digest(records)
    page_ids = [record["id"] for record in records]
    directory = cache_directory(workspace, candidate, variant, digest)
    if not force:
        cached = cached_run(directory)
        if cached is not None:
            return {
                "candidate": candidate.id,
                "variant": variant,
                "inputs_sha256": digest,
                "reused": True,
                "texts": cached["texts"],
                "per_page_seconds": {},
                "deterministic": cached["meta"].get(
                    "deterministic", {"checked": 0, "identical": None}
                ),
                "pages": page_ids,
            }
    guard = _network_guard(allow_download)
    with guard:
        transcriber = factory()
        texts: dict[str, str] = {}
        seconds: dict[str, float] = {}
        for index, record in enumerate(records):
            if deadline is not None:
                deadline.check(f"ocr-screen:{candidate.id}:page-{index}")
            image = workspace / "data" / "ocr" / record["image"]
            started = time.perf_counter()
            try:
                texts[record["id"]] = str(transcriber(image, record))
            except OcrScreenError:
                raise
            except Exception as error:  # noqa: BLE001 - a runtime failure is a result
                raise OcrScreenError(
                    f"{candidate.id} failed on page {record['id']}: {failure_reason(error)}"
                ) from error
            seconds[record["id"]] = time.perf_counter() - started
        deterministic = _determinism_check(
            transcriber, workspace, texts, repeat_pages=repeat_pages
        )
    write_json(directory / "texts.json", texts)
    write_json(
        directory / "cache-meta.json",
        {
            "schema": 1,
            "candidate": candidate.id,
            "revision": candidate.revision,
            "variant": variant,
            "repository": candidate.repository,
            "license": candidate.license,
            "adapter": candidate.adapter,
            "inputs_sha256": digest,
            "pages": page_ids,
            "page_image_sha256": {record["id"]: record["sha256"] for record in records},
            "per_page_seconds": seconds,
            "deterministic": deterministic,
        },
    )
    return {
        "candidate": candidate.id,
        "variant": variant,
        "inputs_sha256": digest,
        "reused": False,
        "texts": texts,
        "per_page_seconds": seconds,
        "deterministic": deterministic,
        "pages": page_ids,
    }


def _network_guard(allow_download: bool) -> Any:
    return contextlib.nullcontext() if allow_download else offline("ocr-screen")


def _determinism_check(
    transcriber: Transcriber,
    workspace: Path,
    texts: dict[str, str],
    *,
    repeat_pages: int,
) -> dict[str, Any]:
    """Two runs over the same page must produce identical text (methodology 8.8)."""
    if repeat_pages <= 0 or not texts:
        return {"checked": 0, "identical": None}
    manifest, _truth = page_records(workspace)
    by_id = {record["id"]: record for record in manifest["pages"]}
    checked = 0
    identical = True
    for page_id in sorted(texts)[:repeat_pages]:
        record = by_id[page_id]
        image = workspace / "data" / "ocr" / record["image"]
        try:
            again = str(transcriber(image, record))
        except Exception as error:  # noqa: BLE001 - recorded, not fatal
            return {"checked": checked, "identical": None, "error": failure_reason(error)}
        checked += 1
        identical = identical and normalize_ocr_text(again) == normalize_ocr_text(texts[page_id])
    return {"checked": checked, "identical": identical}


def score_transcripts(truth: dict[str, str], hypotheses: dict[str, str]) -> dict[str, Any]:
    """CER/WER and the O4 hallucination counters over the same page set."""
    scoring_pages = [page_id for page_id in truth if page_id in hypotheses]
    if not scoring_pages:
        raise OcrScreenError("no page is both in the ground truth and the transcripts")
    page_cer: list[float] = []
    page_wer: list[float] = []
    page_cer_insensitive: list[float] = []
    page_wer_insensitive: list[float] = []
    reference_words = 0
    hypothesis_words = 0
    inserted_words = 0
    no_text_with_output = 0
    no_text_pages = 0
    over_long: list[str] = []
    for page_id in scoring_pages:
        reference = truth[page_id]
        hypothesis = hypotheses[page_id]
        if not reference:
            no_text_pages += 1
            inserted_words += len(normalize_ocr_text(hypothesis).split())
            if normalize_ocr_text(hypothesis):
                no_text_with_output += 1
            continue
        page_cer.append(character_error_rate(reference, hypothesis))
        page_wer.append(word_error_rate(reference, hypothesis))
        page_cer_insensitive.append(
            character_error_rate(strip_diacritics(reference), strip_diacritics(hypothesis))
        )
        page_wer_insensitive.append(
            word_error_rate(strip_diacritics(reference), strip_diacritics(hypothesis))
        )
        reference_words += len(normalize_ocr_text(reference).split())
        hypothesis_words += len(normalize_ocr_text(hypothesis).split())
        if len(hypothesis) > 2 * len(reference):
            over_long.append(page_id)
    return {
        "page_count": len(scoring_pages),
        "text_page_count": len(page_cer),
        "no_text_page_count": no_text_pages,
        "CER": float(np.mean(page_cer)) if page_cer else None,
        "WER": float(np.mean(page_wer)) if page_wer else None,
        "CER_diacritic_insensitive": (
            float(np.mean(page_cer_insensitive)) if page_cer_insensitive else None
        ),
        "WER_diacritic_insensitive": (
            float(np.mean(page_wer_insensitive)) if page_wer_insensitive else None
        ),
        "page_CER_p50": float(np.median(page_cer)) if page_cer else None,
        "page_CER_p95": float(np.percentile(page_cer, 95)) if page_cer else None,
        "inserted_word_rate_clean": (
            inserted_words / reference_words if reference_words else None
        ),
        "no_text_pages_with_output": no_text_with_output,
        "no_text_output_share": (no_text_with_output / no_text_pages if no_text_pages else None),
        "empty_text_pages": sorted(
            page_id for page_id in scoring_pages if truth[page_id] and not hypotheses[page_id]
        ),
        "over_generation_pages": sorted(over_long),
        "output_reference_word_ratio": (
            hypothesis_words / reference_words if reference_words else None
        ),
    }


def tokenize(text: str) -> list[str]:
    return [match.group(0).casefold() for match in _WORD.finditer(normalize_ocr_text(text))]


def phrase_queries(
    truth: dict[str, str],
    *,
    width: int = QUERY_WIDTH,
    per_page: int = QUERIES_PER_PAGE,
) -> list[dict[str, str]]:
    """Deterministic known-item queries anchored on a page-unique token.

    A window qualifies when its phrase occurs in exactly one page and at least one
    of its tokens occurs in no other page. The anchor keeps the ground-truth
    ceiling at 1.0, so a candidate's retrieval drop comes from its OCR text and
    not from a common-word competitor outscoring the target page.
    """
    pages = sorted(page_id for page_id, text in truth.items() if text)
    tokens = {page_id: tokenize(truth[page_id]) for page_id in pages}
    joined = {page_id: " ".join(tokens[page_id]) for page_id in pages}
    document_frequency: dict[str, int] = {}
    for page_id in pages:
        for token in set(tokens[page_id]):
            document_frequency[token] = document_frequency.get(token, 0) + 1
    queries: list[dict[str, str]] = []
    for page_id in pages:
        page_tokens = tokens[page_id]
        taken = 0
        start = 0
        while taken < per_page and start + width <= len(page_tokens):
            window = page_tokens[start : start + width]
            phrase = " ".join(window)
            owners = sum(1 for other in pages if phrase in joined[other])
            anchored = any(
                document_frequency[token] == 1 for token in window
            )
            if owners == 1 and anchored:
                queries.append(
                    {
                        "id": f"q-{page_id}-{taken:02d}",
                        "text": phrase,
                        "target": page_id,
                    }
                )
                taken += 1
                start += width
            else:
                start += 1
    if not queries:
        raise OcrScreenError("the ground truth yields no unique phrase query")
    return queries


def bm25_ranking(documents: dict[str, str], query: str) -> list[str]:
    """Deterministic BM25 over page transcripts (the retrieval-impact proxy)."""
    query_tokens = tokenize(query)
    tokenized = {page_id: tokenize(text) for page_id, text in documents.items()}
    if not query_tokens:
        return sorted(documents)
    lengths = {page_id: len(tokens) for page_id, tokens in tokenized.items()}
    average = sum(lengths.values()) / len(lengths) if lengths else 0.0
    document_count = len(tokenized)
    scores: dict[str, float] = {}
    for page_id, tokens in tokenized.items():
        score = 0.0
        for term in query_tokens:
            frequency = tokens.count(term)
            if frequency == 0:
                continue
            document_frequency = sum(1 for other in tokenized.values() if term in other)
            idf = np.log(
                1.0 + (document_count - document_frequency + 0.5) / (document_frequency + 0.5)
            )
            norm = BM25_K1 * (
                1.0 - BM25_B + BM25_B * (lengths[page_id] / average if average else 0.0)
            )
            score += float(idf) * (frequency * (BM25_K1 + 1.0)) / (frequency + norm)
        scores[page_id] = score
    return sorted(scores, key=lambda page_id: (-scores[page_id], page_id))


def retrieval_impact(
    truth: dict[str, str],
    hypotheses: dict[str, str],
    queries: list[dict[str, str]] | None = None,
) -> dict[str, Any]:
    """Document nDCG@10 and Recall@10 for one candidate's cached OCR text."""
    selected = queries if queries is not None else phrase_queries(truth)
    documents = {page_id: text for page_id, text in hypotheses.items() if truth.get(page_id)}
    if not documents:
        raise OcrScreenError("retrieval impact needs at least one transcribed text page")
    ndcg: list[float] = []
    recall: list[float] = []
    missed: list[str] = []
    for query in selected:
        if query["target"] not in documents:
            continue
        ranking = bm25_ranking(documents, query["text"])
        value = ndcg_at_k(ranking, {query["target"]: 1}, RETRIEVAL_CUTOFF)
        ndcg.append(value)
        hit = query["target"] in ranking[:RETRIEVAL_CUTOFF]
        recall.append(1.0 if hit else 0.0)
        if not hit:
            missed.append(query["id"])
    if not ndcg:
        raise OcrScreenError("no phrase query targets a transcribed page")
    return {
        "queries": len(ndcg),
        "ndcg_at_10": float(np.mean(ndcg)),
        "recall_at_10": float(np.mean(recall)),
        "missed_queries": sorted(missed),
    }


def reference_retrieval_baseline(
    truth: dict[str, str], queries: list[dict[str, str]] | None = None
) -> dict[str, Any]:
    """The ceiling: the same proxy over the exact ground-truth text."""
    return retrieval_impact(truth, truth, queries)


def screen_candidate(
    workspace: Path,
    candidate: ScreenCandidate,
    *,
    transcriber: Transcriber | None = None,
    factory: Callable[[], Transcriber] | None = None,
    pages: tuple[str, ...] | None = None,
    variant: str = SCREEN_VARIANT,
    force: bool = False,
    allow_download: bool = False,
    repeat_pages: int = 1,
    threads: int = DEFAULT_THREADS,
    deadline: Any | None = None,
) -> dict[str, Any]:
    """Transcript, score, and measure one candidate."""
    _manifest, truth = page_records(workspace)
    if factory is None:
        if transcriber is not None:
            factory = lambda: transcriber  # noqa: E731 - a one-shot adapter binding
        else:
            factory = lambda: build_transcriber(candidate, workspace, threads=threads)  # noqa: E731
    run = transcribe(
        workspace,
        candidate,
        factory=factory,
        pages=pages,
        variant=variant,
        force=force,
        allow_download=allow_download,
        repeat_pages=repeat_pages,
        deadline=deadline,
    )
    texts = {page_id: run["texts"][page_id] for page_id in run["pages"]}
    scored_truth = {page_id: truth[page_id] for page_id in run["pages"]}
    scores = score_transcripts(scored_truth, texts)
    queries = phrase_queries(scored_truth)
    per_page = run["per_page_seconds"]
    return {
        "id": candidate.id,
        "label": candidate.label,
        "tier": candidate.tier,
        "adapter": candidate.adapter,
        "revision": candidate.revision,
        "license": candidate.license,
        "repository": candidate.repository,
        "variant": variant,
        "inputs_sha256": run["inputs_sha256"],
        "pages": run["pages"],
        "cached": run["reused"],
        "transcript_sha256": transcript_digest(texts),
        "quality": scores,
        "retrieval": retrieval_impact(scored_truth, texts, queries),
        "retrieval_baseline": reference_retrieval_baseline(scored_truth, queries),
        "deterministic": run["deterministic"],
        "seconds_per_page_p50": (float(np.median(list(per_page.values()))) if per_page else None),
        "measurement": (
            "full screening set" if len(run["pages"]) == len(truth) else "bounded probe subset"
        ),
    }


def transcript_digest(texts: dict[str, str]) -> str:
    payload = json.dumps(
        [[page_id, texts[page_id]] for page_id in sorted(texts)],
        separators=(",", ":"),
        ensure_ascii=True,
    )
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


# ---------------------------------------------------------------------------
# Reference-runtime adapters
# ---------------------------------------------------------------------------


def build_transcriber(
    candidate: ScreenCandidate, workspace: Path, *, threads: int = DEFAULT_THREADS
) -> Transcriber:
    """The candidate's reference-runtime page transcriber."""
    if candidate.adapter == "rapidocr":
        return rapidocr_transcriber(candidate, workspace, threads=threads)
    if candidate.adapter == "winrt":
        return winrt_transcriber()
    if candidate.adapter == "transformers":
        return transformers_transcriber(candidate, workspace, threads=threads)
    if candidate.adapter == "florence-onnx":
        return florence_onnx_transcriber(candidate, workspace, threads=threads)
    raise OcrScreenError(f"unknown adapter: {candidate.adapter}")


def rapidocr_transcriber(
    candidate: ScreenCandidate, workspace: Path, *, threads: int = DEFAULT_THREADS
) -> Transcriber:
    """PP-OCRv6 det + rec through RapidOCR on ONNX Runtime (CPU)."""
    if candidate.det is None or candidate.rec is None:
        raise OcrScreenError(f"{candidate.id} declares no PP-OCR graphs")
    assets = ppocr_assets(candidate, workspace)
    from .ocr_run import _new_engine

    engine = _new_engine(assets, threads=max(1, threads))

    def transcribe(image: Path, _record: dict[str, Any]) -> str:
        result = engine(image)
        texts = getattr(result, "txts", None)
        if texts is None:
            return ""
        return "\n".join(str(text) for text in texts)

    return transcribe


def ppocr_assets(candidate: ScreenCandidate, workspace: Path):
    """Download, hash-check, and load the candidate's graphs and vendor recipe."""
    import shutil

    import yaml
    from huggingface_hub import hf_hub_download

    from .ocr_run import OcrAssets, det_recipe, rec_characters

    slug = _slug(candidate.id)
    model_root = workspace / "models" / slug
    fp32_dir = workspace / "variants" / slug / SCREEN_VARIANT
    fp32_dir.mkdir(parents=True, exist_ok=True)
    configs: dict[str, Any] = {}
    graphs: dict[str, Path] = {}
    for role, value in (("det", candidate.det), ("rec", candidate.rec)):
        if value is None:
            raise OcrScreenError(f"{candidate.id} declares no {role} graph")
        repository, revision = value
        try:
            paths = {
                name: Path(
                    hf_hub_download(
                        repo_id=repository,
                        filename=name,
                        revision=revision,
                        local_dir=model_root / role,
                        cache_dir=workspace / "cache" / "huggingface",
                    )
                )
                for name in ("inference.onnx", "inference.yml")
            }
        except Exception as error:  # noqa: BLE001 - surfaced as a typed error
            raise OcrScreenError(
                f"pinned {candidate.id} {role} graph could not be downloaded"
            ) from error
        try:
            configs[role] = yaml.load(
                paths["inference.yml"].read_text(encoding="utf-8"), Loader=yaml.BaseLoader
            )
        except (OSError, yaml.YAMLError) as error:
            raise OcrScreenError(f"{candidate.id} {role} inference.yml cannot be read") from error
        target = fp32_dir / f"{role}.onnx"
        if not target.exists():
            try:
                os.link(paths["inference.onnx"], target)
            except OSError:
                shutil.copy2(paths["inference.onnx"], target)
        graphs[role] = target
    mean, std, postprocess = det_recipe(configs["det"])
    characters = rec_characters(configs["rec"])
    keys = model_root / "rec_keys.txt"
    keys.write_text("\n".join(characters) + "\n", encoding="utf-8")
    return OcrAssets(graphs["det"], graphs["rec"], keys, mean, std, postprocess)


def winrt_transcriber(*, python: str | None = None, adapter: str | None = None) -> Transcriber:
    """Windows.Media.Ocr through the ``winsdk`` projection in a helper process.

    The adapter script is committed (``tools/winrt_ocr_adapter.py``); only the
    interpreter has to be supplied, because that environment carries ``winsdk``
    (``requirements-winrt.txt``) and the bake-off environment does not.
    """
    interpreter = python or os.environ.get("SEEKY_OCR_WINRT_PYTHON")
    helper = Path(adapter or os.environ.get("SEEKY_OCR_WINRT_ADAPTER") or DEFAULT_WINRT_ADAPTER)
    if not interpreter:
        raise OcrScreenError(
            "Windows.Media.Ocr needs SEEKY_OCR_WINRT_PYTHON set to an interpreter with "
            "tools/model-export/requirements-winrt.txt installed"
        )
    if not helper.is_file():
        raise OcrScreenError(f"the Windows.Media.Ocr adapter script is missing: {helper.name}")

    def transcribe(image: Path, record: dict[str, Any]) -> str:
        language = record.get("language")
        if language not in WINRT_LANGUAGES:
            language = "en"
        completed = subprocess.run(
            [interpreter, str(helper), str(image), WINRT_LANGUAGES[language]],
            capture_output=True,
            check=False,
            timeout=600,
            env={**os.environ, "PYTHONIOENCODING": "utf-8"},
        )
        if completed.returncode != 0:
            detail = completed.stderr.decode("utf-8", errors="replace").strip().splitlines()
            raise OcrScreenError(
                f"Windows.Media.Ocr failed: {detail[0] if detail else completed.returncode}"
            )
        return completed.stdout.decode("utf-8", errors="replace")

    return transcribe


def florence_onnx_transcriber(
    candidate: ScreenCandidate, workspace: Path, *, threads: int = DEFAULT_THREADS
) -> Transcriber:
    """Florence-2 through its published fp32 split graphs (reference precision).

    The pinned transformers 5 stack cannot load the model's remote code, so the
    reference runtime is the official ONNX conversion, driven by the same graph
    loop WP-0.6 preregistered. ``_decode`` is greedy with the frozen prompt.
    """
    from dataclasses import replace

    from .florence_run import _Bundle, _ProcessorShim, _decode, _image_batch
    from .system import RunningProfile

    source_dir = ensure_source(candidate, workspace)
    onnx_dir = ensure_onnx_snapshot(candidate, workspace) / "onnx"
    profile = replace(RunningProfile.t1_emulated(), ort_threads=max(1, threads))
    processor = _ProcessorShim(source_dir)
    bundle = _Bundle(onnx_dir, profile, "")

    def transcribe(image: Path, _record: dict[str, Any]) -> str:
        _tokens, text = _decode(bundle, processor, _image_batch(processor, image))
        return text

    return transcribe


def ensure_onnx_snapshot(candidate: ScreenCandidate, workspace: Path) -> Path:
    """Fetch the pinned fp32 split graphs once; the measured run stays offline."""
    from huggingface_hub import hf_hub_download

    if candidate.onnx_repository is None or candidate.onnx_revision is None:
        raise OcrScreenError(f"{candidate.id} declares no ONNX snapshot")
    target = workspace / "models" / _slug(candidate.id) / "onnx-snapshot"
    marker = target / ".complete"
    if marker.is_file():
        return target
    for component in FLORENCE_COMPONENTS:
        try:
            hf_hub_download(
                repo_id=candidate.onnx_repository,
                filename=f"onnx/{component}.onnx",
                revision=candidate.onnx_revision,
                local_dir=target,
                cache_dir=workspace / "cache" / "huggingface",
            )
        except Exception as error:  # noqa: BLE001 - surfaced as a typed error
            raise OcrScreenError(
                f"{candidate.id} {component} split graph could not be downloaded"
            ) from error
    marker.write_text(candidate.onnx_revision + "\n", encoding="utf-8")
    return target


def transformers_transcriber(
    candidate: ScreenCandidate, workspace: Path, *, threads: int = DEFAULT_THREADS
) -> Transcriber:
    """A transcription VLM in its reference PyTorch runtime, greedy, one prompt."""
    import torch
    from PIL import Image

    torch.set_num_threads(max(1, threads))
    model_dir = ensure_source(candidate, workspace)
    prompt = candidate.prompt
    if prompt is None:
        raise OcrScreenError(f"{candidate.id} declares no fixed transcription prompt")
    processor, model, generator = load_vlm(candidate, model_dir, prompt)

    def transcribe(image: Path, _record: dict[str, Any]) -> str:
        with Image.open(image) as handle:
            picture = handle.convert("RGB")
        with torch.inference_mode():
            return generator(picture, processor, model)

    return transcribe


def ensure_source(candidate: ScreenCandidate, workspace: Path) -> Path:
    """Fetch the pinned snapshot once; the measured run itself stays offline."""
    from huggingface_hub import snapshot_download

    target = workspace / "models" / _slug(candidate.id) / "source"
    marker = target / ".complete"
    if marker.is_file():
        return target
    try:
        snapshot_download(
            repo_id=candidate.repository,
            revision=candidate.revision,
            local_dir=target,
            cache_dir=workspace / "cache" / "huggingface",
        )
    except Exception as error:  # noqa: BLE001 - surfaced as a typed error
        raise OcrScreenError(f"{candidate.id} snapshot could not be downloaded") from error
    marker.write_text(candidate.revision + "\n", encoding="utf-8")
    return target


def load_vlm(
    candidate: ScreenCandidate, model_dir: Path, prompt: str
) -> tuple[Any, Any, Callable[[Any, Any, Any], str]]:
    """Load the reference runtime and return a page-to-text generator."""
    import torch
    from transformers import AutoModelForCausalLM, AutoModelForImageTextToText, AutoProcessor

    max_new_tokens = candidate.max_new_tokens
    try:
        processor = AutoProcessor.from_pretrained(
            model_dir, trust_remote_code=True, local_files_only=True
        )
        model = None
        for factory in (AutoModelForImageTextToText, AutoModelForCausalLM):
            try:
                model = factory.from_pretrained(
                    model_dir,
                    trust_remote_code=True,
                    local_files_only=True,
                    dtype=torch.float32,
                    low_cpu_mem_usage=True,
                )
                break
            except (ValueError, OSError):
                continue
        if model is None:
            raise OcrScreenError(f"{candidate.id} has no loadable reference class")
        model.eval()
    except OcrScreenError:
        raise
    except Exception as error:  # noqa: BLE001 - a load failure is a result
        raise OcrScreenError(f"{candidate.id} reference runtime cannot be loaded") from error

    def generate(picture: Any, processor: Any, model: Any) -> str:
        try:
            messages = [
                {
                    "role": "user",
                    "content": [
                        {"type": "image", "image": picture},
                        {"type": "text", "text": prompt},
                    ],
                }
            ]
            inputs = processor.apply_chat_template(
                messages,
                add_generation_prompt=True,
                tokenize=True,
                return_dict=True,
                return_tensors="pt",
            )
        except Exception:
            try:
                inputs = processor(text=prompt, images=picture, return_tensors="pt")
            except Exception as error:  # noqa: BLE001 - a processor failure is a result
                raise OcrScreenError(
                    f"{candidate.id} processor rejected a screening page"
                ) from error
        output = model.generate(
            **inputs, max_new_tokens=max_new_tokens, do_sample=False, num_beams=1
        )
        input_length = inputs["input_ids"].shape[-1]
        text = processor.batch_decode(output[:, input_length:], skip_special_tokens=True)[0]
        return normalize_ocr_text(text)

    return processor, model, generate


def screen(
    workspace: Path,
    *,
    candidate_ids: tuple[str, ...] | None = None,
    variant: str = SCREEN_VARIANT,
    force: bool = False,
    allow_download: bool = False,
    repeat_pages: int = 1,
    threads: int = DEFAULT_THREADS,
    tables_path: Path | None = None,
    deadline: Any | None = None,
) -> dict[str, Any]:
    """Run every selected candidate and write the report inputs."""
    chosen = (
        [select(candidate_id) for candidate_id in candidate_ids]
        if candidate_ids
        else list(CANDIDATES)
    )
    rows: list[dict[str, Any]] = []
    failures: list[dict[str, str]] = []
    report: dict[str, Any] = {
        "schema": 1,
        "variant": variant,
        "candidates": rows,
        "registry": [candidate.as_manifest_row() for candidate in CANDIDATES],
        "excluded": [row.as_manifest_row() for row in EXCLUDED_CANDIDATES],
        "failures": failures,
    }
    for candidate in chosen:
        if deadline is not None:
            deadline.check(f"ocr-screen:{candidate.id}:start")
        try:
            rows.append(
                screen_candidate(
                    workspace,
                    candidate,
                    variant=variant,
                    force=force,
                    allow_download=allow_download,
                    repeat_pages=repeat_pages,
                    threads=threads,
                    deadline=deadline,
                )
            )
        except OcrScreenError as error:
            failures.append({"id": candidate.id, "reason": failure_reason(error)})
        write_json(workspace / "results" / "ocr-screen.json", report)
    if tables_path is not None:
        tables_path.parent.mkdir(parents=True, exist_ok=True)
        tables_path.write_text(render_tables(report), encoding="utf-8", newline="\n")
    return report


def _percent(value: Any) -> str:
    return "-" if value is None else f"{100.0 * float(value):.2f}%"


def _number(value: Any, digits: int = 3) -> str:
    return "-" if value is None else f"{float(value):.{digits}f}"


def render_tables(report: dict[str, Any]) -> str:
    """Sanitized markdown tables for the committed report (no paths, no text)."""
    lines: list[str] = []
    ran = {row["id"] for row in report["candidates"]}
    registry = report.get("registry") or [
        {key: row.get(key) for key in ("id", "label", "tier", "revision", "license", "adapter")}
        for row in report["candidates"]
    ]
    lines.append("### Stage 0 registry and Stage A coverage\n")
    lines.append("| Candidate | Tier | Revision | Licence | Runtime path | Stage A |")
    lines.append("|---|---|---|---|---|---|")
    for row in registry:
        coverage = "ran" if row["id"] in ran else "not run"
        lines.append(
            f"| {row['label']} | {row['tier']} | `{row['revision']}` | {row['license']} "
            f"| {row['adapter']} | {coverage} |"
        )
    lines.append("")
    lines.append("### Stage 0 exclusions\n")
    lines.append("| Candidate | Licence | Reason | Authority |")
    lines.append("|---|---|---|---|")
    for row in report["excluded"]:
        lines.append(
            f"| {row['id']} | {row['license']} | {row['reason']} | {row['authority']} |"
        )
    lines.append("")
    lines.append("### Stage A text quality and hallucination\n")
    lines.append(
        "| Candidate | Pages | CER | CER (diacritic-insensitive) | WER "
        "| Inserted-word rate (clean) | No-text pages with output | Over-generation | Deterministic |"
    )
    lines.append("|---|---|---|---|---|---|---|---|---|")
    for row in report["candidates"]:
        quality = row["quality"]
        determ = row["deterministic"]
        lines.append(
            f"| {row['label']} | {quality['page_count']} ({row['measurement']}) "
            f"| {_percent(quality['CER'])} | {_percent(quality['CER_diacritic_insensitive'])} "
            f"| {_percent(quality['WER'])} "
            f"| {_percent(quality['inserted_word_rate_clean'])} "
            f"| {quality['no_text_pages_with_output']}/{quality['no_text_page_count']} "
            f"| {len(quality['over_generation_pages'])} "
            f"| {determ.get('identical')} |"
        )
    lines.append("")
    lines.append("### Stage A retrieval impact (document nDCG@10 / Recall@10)\n")
    lines.append("| Candidate | Queries | nDCG@10 | Recall@10 | Baseline nDCG@10 | Delta nDCG@10 |")
    lines.append("|---|---|---|---|---|---|")
    for row in report["candidates"]:
        impact = row["retrieval"]
        baseline = row["retrieval_baseline"]
        delta = impact["ndcg_at_10"] - baseline["ndcg_at_10"]
        lines.append(
            f"| {row['label']} | {impact['queries']} | {_number(impact['ndcg_at_10'])} "
            f"| {_number(impact['recall_at_10'])} | {_number(baseline['ndcg_at_10'])} "
            f"| {delta:+.3f} |"
        )
    if report["failures"]:
        lines.append("")
        lines.append("### Runtime failures\n")
        lines.append("| Candidate | Reason |")
        lines.append("|---|---|")
        for row in report["failures"]:
            lines.append(f"| {row['id']} | {row['reason']} |")
    lines.append("")
    return "\n".join(lines)
