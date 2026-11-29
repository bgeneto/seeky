"""WP-2.11 Stage A OCR screening: cache, metrics, licence registry, reporting."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import pytest

from seeky_model_export import ocr_screen
from seeky_model_export.ocr_screen import (
    CANDIDATES,
    EXCLUDED_CANDIDATES,
    OcrScreenError,
    bm25_ranking,
    build_transcriber,
    cache_directory,
    inputs_digest,
    page_records,
    phrase_queries,
    reference_retrieval_baseline,
    retrieval_impact,
    screen,
    screen_candidate,
    score_transcripts,
    select,
    transcribe,
)

EN_TEXT = (
    "the moor was dark and the wind carried a thin rain across the empty "
    "platform where the signal lamp burned steadily"
)
PT_TEXT = (
    "a carruagem parou ao pé de uma casa amarela e o cocheiro desceu com "
    "cuidado para não acordar o passageiro adormecido"
)


def _workspace(root: Path) -> Path:
    """A synthetic screening set: two text pages and one no-text page."""
    pages = [
        ("en-00", "en", EN_TEXT),
        ("pt-00", "pt", PT_TEXT),
        ("blank-00", None, ""),
    ]
    directory = root / "data" / "ocr"
    directory.mkdir(parents=True)
    records = []
    truth = {}
    for page_id, language, text in pages:
        image = directory / f"{page_id}.png"
        image.write_bytes(f"image:{page_id}".encode())
        records.append(
            {
                "id": page_id,
                "language": language,
                "kind": "text" if text else "no-text",
                "image": image.name,
                "bytes": image.stat().st_size,
                "sha256": hashlib.sha256(image.read_bytes()).hexdigest(),
            }
        )
        truth[page_id] = text
    (directory / "manifest.json").write_text(
        json.dumps({"schema": 1, "pages": records}), encoding="utf-8"
    )
    (directory / "ground-truth.json").write_text(json.dumps(truth), encoding="utf-8")
    return root


@pytest.fixture()
def workspace(tmp_path: Path) -> Path:
    return _workspace(tmp_path / "ws")


def test_cache_digest_is_stable_and_tracks_the_image_bytes(workspace):
    manifest, _truth = page_records(workspace)
    first = inputs_digest(manifest["pages"])
    assert first == inputs_digest(manifest["pages"])
    image = workspace / "data" / "ocr" / "en-00.png"
    image.write_bytes(b"different")
    manifest["pages"][0]["sha256"] = hashlib.sha256(image.read_bytes()).hexdigest()
    assert inputs_digest(manifest["pages"]) != first


def test_cache_key_separates_candidate_revision_and_variant(workspace):
    candidate = select("ppocrv6-tiny")
    digest = "0" * 64
    key = cache_directory(workspace, candidate, "fp32", digest)
    assert key.parts[-4:] == (
        candidate.id,
        candidate.revision.replace("/", "_"),
        "fp32",
        digest,
    )
    assert cache_directory(workspace, candidate, "int8", digest) != key


def test_repeat_run_reuses_the_cache_without_loading_the_candidate(workspace):
    candidate = select("windows-media-ocr")
    calls = []

    def transcriber(image: Path, record: dict) -> str:
        calls.append(record["id"])
        return EN_TEXT if record["id"] == "en-00" else ""

    first = screen_candidate(workspace, candidate, transcriber=transcriber, repeat_pages=0)
    assert first["cached"] is False
    assert len(calls) == 3

    def never_loaded() -> ocr_screen.Transcriber:
        raise AssertionError("a cached run must not build or load the candidate")

    second = screen_candidate(workspace, candidate, factory=never_loaded, repeat_pages=0)
    assert second["cached"] is True
    assert second["transcript_sha256"] == first["transcript_sha256"]


def test_a_cached_entry_with_a_different_frame_set_is_not_reused(workspace):
    candidate = select("windows-media-ocr")
    screen_candidate(
        workspace,
        candidate,
        transcriber=lambda image, record: "",
        pages=("en-00",),
        repeat_pages=0,
    )
    runs = []

    def transcriber(image: Path, record: dict) -> str:
        runs.append(record["id"])
        return ""

    result = transcribe(
        workspace,
        candidate,
        factory=lambda: transcriber,
        pages=("en-00", "pt-00"),
        repeat_pages=0,
    )
    assert result["reused"] is False
    assert runs == ["en-00", "pt-00"]


def test_transcription_refuses_the_network_unless_downloads_are_allowed(workspace):
    import socket

    candidate = select("ppocrv6-tiny")

    def downloading() -> ocr_screen.Transcriber:
        socket.create_connection(("huggingface.co", 443), timeout=1)
        raise AssertionError("the connection should be refused")

    with pytest.raises(ocr_screen.OfflineViolation):
        transcribe(workspace, candidate, factory=downloading)


def test_a_runtime_failure_names_the_candidate_and_page(workspace):
    candidate = select("ppocrv6-tiny")

    def broken(image: Path, record: dict) -> str:
        raise ValueError("decoder returned no tokens")

    with pytest.raises(OcrScreenError) as raised:
        transcribe(workspace, candidate, factory=lambda: broken)
    assert "ppocrv6-tiny" in str(raised.value)
    assert "en-00" in str(raised.value)


def test_score_transcripts_reports_cer_wer_and_o4_hallucination():
    truth = {"en-00": EN_TEXT, "pt-00": PT_TEXT, "blank-00": ""}
    hypotheses = {
        "en-00": EN_TEXT,
        "pt-00": PT_TEXT.replace("carruagem", "caruagem"),
        "blank-00": "three invented words",
    }
    scores = score_transcripts(truth, hypotheses)
    assert scores["CER"] == pytest.approx(0.0, abs=0.01)
    assert 0.0 < scores["WER"] <= 1.0
    assert scores["no_text_pages_with_output"] == 1
    assert scores["no_text_output_share"] == pytest.approx(1.0)
    assert scores["inserted_word_rate_clean"] > 0.0
    assert scores["empty_text_pages"] == []


def test_score_transcripts_accepts_empty_and_over_long_output():
    truth = {"en-00": EN_TEXT, "blank-00": ""}
    hypotheses = {"en-00": "", "blank-00": ""}
    scores = score_transcripts(truth, hypotheses)
    assert scores["CER"] == pytest.approx(1.0)
    assert scores["empty_text_pages"] == ["en-00"]
    assert scores["no_text_pages_with_output"] == 0
    long_scores = score_transcripts(truth, {"en-00": EN_TEXT * 3, "blank-00": ""})
    assert long_scores["over_generation_pages"] == ["en-00"]


def test_score_transcripts_rejects_a_page_set_without_overlap():
    with pytest.raises(OcrScreenError):
        score_transcripts({"en-00": EN_TEXT}, {"pt-00": PT_TEXT})


def test_phrase_queries_are_unique_to_one_page_and_deterministic():
    truth = {"en-00": EN_TEXT, "pt-00": PT_TEXT, "blank-00": ""}
    queries = phrase_queries(truth)
    assert queries == phrase_queries(truth)
    assert {query["target"] for query in queries} == {"en-00", "pt-00"}
    assert all(query["id"].startswith("q-") for query in queries)
    for query in queries:
        tokens = query["text"].split()
        assert len(tokens) == 4
        assert any(
            token in truth[query["target"]].lower()
            and sum(token in text.lower() for text in truth.values()) == 1
            for token in tokens
        )


def test_phrase_queries_keep_the_ground_truth_ceiling_at_one():
    truth = {
        "en-00": EN_TEXT + " and the weather held for another long grey afternoon",
        "pt-00": PT_TEXT,
        "en-01": "the the the the and and and the weather was always grey again",
    }
    baseline = reference_retrieval_baseline(truth)
    assert baseline["ndcg_at_10"] == pytest.approx(1.0)


def test_phrase_queries_need_distinct_pages():
    with pytest.raises(OcrScreenError):
        phrase_queries({"en-00": "one two three four", "pt-00": "one two three four"})


def test_bm25_ranks_the_source_page_first_for_its_own_phrase():
    documents = {"en-00": EN_TEXT, "pt-00": PT_TEXT}
    query = "the moor was dark"
    assert bm25_ranking(documents, query)[0] == "en-00"


def test_retrieval_impact_falls_when_the_ocr_text_loses_the_query_phrase():
    truth = {f"page-{index:02d}": f"filler number {index} lorem ipsum dolor sit amet" for index in range(11)}
    truth["page-11"] = "zebra quokka narwhal pangolin"
    queries = [{"id": "q-a", "text": "zebra quokka narwhal", "target": "page-11"}]
    baseline = reference_retrieval_baseline(truth, queries)
    assert baseline["ndcg_at_10"] == pytest.approx(1.0)
    assert baseline["recall_at_10"] == pytest.approx(1.0)

    mangled = dict(truth)
    mangled["page-11"] = "filler number 11 lorem ipsum"
    degraded = retrieval_impact(truth, mangled, queries)
    assert degraded["ndcg_at_10"] == pytest.approx(0.0)
    assert degraded["recall_at_10"] == pytest.approx(0.0)
    assert degraded["missed_queries"] == ["q-a"]


def test_registry_rows_name_a_licence_a_revision_and_a_tier():
    for candidate in CANDIDATES:
        assert candidate.id
        assert candidate.tier in {"cpu-default", "gpu-opt-in"}
        assert candidate.adapter in {"rapidocr", "winrt", "transformers", "florence-onnx"}
        assert candidate.revision
        assert candidate.license
        assert candidate.repository
        assert candidate.notes
        row = candidate.as_manifest_row()
        assert row["tier"] == candidate.tier
        assert set(row) >= {"id", "label", "revision", "license", "repository"}


def test_the_allowed_seed_list_is_registered_or_excluded_with_a_reason():
    registered = {candidate.id for candidate in CANDIDATES}
    excluded = {row.id: row for row in EXCLUDED_CANDIDATES}
    assert not registered & set(excluded)
    assert {"ppocrv6-tiny", "florence2-base", "paddleocr-vl-1.5"} <= registered
    assert {"minicpm-ocr-1.0", "deepseek-ocr"} <= registered
    for row in EXCLUDED_CANDIDATES:
        assert row.reason
        assert row.authority
        assert row.license
    assert "ocria-1 / ocria-nano-1" in excluded
    assert "gety-ocr-v0" in excluded
    assert "dots.ocr" in excluded


def test_unknown_candidate_is_a_typed_error():
    with pytest.raises(OcrScreenError):
        select("no-such-ocr")
    with pytest.raises(OcrScreenError):
        build_transcriber(
            ocr_screen.ScreenCandidate(
                id="x",
                label="x",
                tier="cpu-default",
                adapter="nope",
                revision="r",
                license="MIT",
                repository="none",
            ),
            Path("."),
        )


def test_the_windows_ocr_adapter_is_committed_and_needs_only_an_interpreter(monkeypatch):
    adapter = ocr_screen.DEFAULT_WINRT_ADAPTER
    assert adapter.is_file(), "the Windows.Media.Ocr adapter must be reproducible from the repo"
    assert adapter.name == "winrt_ocr_adapter.py"
    requirements = adapter.parent.parent / "requirements-winrt.txt"
    assert requirements.is_file()
    pinned = requirements.read_text(encoding="utf-8")
    assert "winsdk==" in pinned
    assert "MIT" in pinned

    monkeypatch.delenv("SEEKY_OCR_WINRT_PYTHON", raising=False)
    monkeypatch.delenv("SEEKY_OCR_WINRT_ADAPTER", raising=False)
    with pytest.raises(OcrScreenError) as raised:
        ocr_screen.winrt_transcriber()
    assert "requirements-winrt.txt" in str(raised.value)

    monkeypatch.setenv("SEEKY_OCR_WINRT_PYTHON", "python")
    assert callable(ocr_screen.winrt_transcriber())
    with pytest.raises(OcrScreenError):
        ocr_screen.winrt_transcriber(adapter=str(adapter.with_name("missing.py")))


def test_render_tables_is_sanitized():
    report = {
        "variant": "fp32",
        "candidates": [
            {
                "id": "fake",
                "label": "Fake OCR",
                "tier": "cpu-default",
                "adapter": "fake",
                "revision": "r1",
                "license": "MIT",
                "repository": "example/fake",
                "measurement": "full screening set",
                "transcript_sha256": "a" * 64,
                "quality": {
                    "page_count": 20,
                    "CER": 0.0123,
                    "CER_diacritic_insensitive": 0.0100,
                    "WER": 0.0300,
                    "inserted_word_rate_clean": 0.0,
                    "no_text_pages_with_output": 0,
                    "no_text_page_count": 4,
                    "over_generation_pages": [],
                },
                "retrieval": {"queries": 32, "ndcg_at_10": 0.95, "recall_at_10": 0.97},
                "retrieval_baseline": {"ndcg_at_10": 1.0},
                "deterministic": {"checked": 1, "identical": True},
            }
        ],
        "excluded": [row.as_manifest_row() for row in EXCLUDED_CANDIDATES],
        "registry": [
            {
                "id": "fake",
                "label": "Fake OCR",
                "tier": "cpu-default",
                "adapter": "fake",
                "revision": "r1",
                "license": "MIT",
                "repository": "example/fake",
            },
            {
                "id": "unrun",
                "label": "Unrun OCR",
                "tier": "gpu-opt-in",
                "adapter": "transformers",
                "revision": "r2",
                "license": "Apache-2.0",
                "repository": "example/unrun",
            },
        ],
        "failures": [{"id": "broken", "reason": "Runtime: no engine"}],
    }
    tables = ocr_screen.render_tables(report)
    assert "Stage A retrieval impact" in tables
    assert "Stage 0 exclusions" in tables
    assert "Fake OCR" in tables
    assert "| Unrun OCR | gpu-opt-in | `r2` | Apache-2.0 | transformers | not run |" in tables
    assert "1.23%" in tables
    assert "C:\\" not in tables
    assert "a" * 64 not in tables


def test_screen_records_a_runtime_failure_without_aborting(workspace, monkeypatch):
    def failing(*_args, **_kwargs):
        raise OcrScreenError("reference runtime is unavailable")

    monkeypatch.setattr(ocr_screen, "build_transcriber", failing)
    report = screen(workspace, candidate_ids=("florence2-base", "windows-media-ocr"))
    assert [row["id"] for row in report["failures"]] == ["florence2-base", "windows-media-ocr"]
    assert report["candidates"] == []
