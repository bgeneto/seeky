"""Hermetic tests for ``draft-questions``: a fake model, a small synthetic corpus."""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TOOL_ROOT = Path(__file__).resolve().parents[1]
REPO_ROOT = TOOL_ROOT.parents[1]
sys.path.insert(0, str(TOOL_ROOT))

from pool_drafter import cli, question_drafts  # noqa: E402
from pool_drafter.client import Completion, FatalClientError  # noqa: E402
from pool_drafter.judge import load_brief  # noqa: E402

HASH = "c" * 64
DRAFTER = "llm:test-model@rev1"

# id: (source set, format, file class, language, passages). The first passage of
# an article is its heading. ``same_bytes`` and ``same_text`` name another file.
FILES = {
    "doc-pt": ("syn", "pdf", "document", "pt-BR", ["Guardar pao", "Envolva o pao em pano de algodao.", "Congele fatias separadas."]),
    "doc-pt-txt": ("syn", "txt", "document", "pt-BR", "same_text:doc-pt"),
    "doc-en": ("syn", "md", "document", "en-US", ["Bicycle chain", "Wipe the chain before adding lubricant.", "Replace a stretched chain early."]),
    "doc-en-copy": ("syn", "md", "document", "en-US", "same_bytes:doc-en"),
    "doc-es": ("syn", "txt", "document", "es-ES", ["Peces", "Los peces necesitan oxigeno."]),
    "doc-data": ("syn", "json", "document", "pt-BR", ["", "{\"DADOS\": 1}"]),
    "doc-log": ("syn", "log", "document", "en-US", ["", "LOGLINE started"]),
    "doc-picture": ("syn", "picture", "document", "und", []),
    "doc-real": ("real", "pdf", "document", "pt-BR", ["Titulo", "SEGREDO de outra origem."]),
    "doc-mixed": ("mixed", "txt", "document", "pt-BR", ["Titulo", "MISTURADO com outra origem."]),
    "doc-js": ("syn", "code", "source_code", "en", ["function sumPrices(list_of_items) { return HashMap; } // SQL adds money"]),
    "doc-py": ("syn", "code", "source_code", "en", ["def resize(picture_path): pass  # shrink photos"]),
    "doc-repo": ("repo", "code", "source_code", "en", ["REPOSITORIO = 1"]),
}

SOURCE_SETS = {
    "syn": ["synthetic", "synthetic"],
    "real": ["dataset"],
    "mixed": ["synthetic", "external"],
    "repo": ["repository"],
}


def sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


def make_corpus(root: Path) -> Path:
    corpus = root / "corpus"
    corpus.mkdir()
    (corpus / "manifest.json").write_text(json.dumps({"corpus_id": "sdc-test", "corpus_hash": HASH}), encoding="utf-8")
    documents, passages = [], []
    for document_id, (source_set, format_, file_class, language, content) in FILES.items():
        other = content.split(":", 1) if isinstance(content, str) else None
        texts = FILES[other[1]][4] if other else content
        full = "\n\n".join(texts)
        content_key = f"{other[1] if other and other[0] == 'same_bytes' else document_id}"
        documents.append(
            {
                "_id": document_id,
                "title": "TITLE-NEVER-SENT",
                "text": full,
                "metadata": {
                    "source_set_id": source_set,
                    "format": format_,
                    "file_class": file_class,
                    "languages": [language],
                    "content_sha256": sha("bytes of " + content_key),
                    "text_sha256": sha(full),
                    "relative_path": f"files/documents/{document_id}",
                },
            }
        )
        offset = 0
        for index, text in enumerate(texts, 1):
            kind = "code" if file_class == "source_code" else "heading" if index == 1 else "paragraph"
            passages.append(
                {"_id": f"{document_id}:p:{index}", "document_id": document_id, "kind": kind,
                 "start_utf8": offset, "text": text, "text_sha256": sha(text)}
            )
            offset += len(text.encode("utf-8")) + 2
    write_jsonl(corpus / "corpus.jsonl", documents)
    write_jsonl(corpus / "passages.jsonl", list(reversed(passages)))
    return corpus


def make_sources(root: Path) -> Path:
    sources = root / "sources"
    sources.mkdir()
    for name, origins in SOURCE_SETS.items():
        items = [{"source_item_id": f"{name}-{index}", "origin": origin} for index, origin in enumerate(origins)]
        (sources / f"{name}.json").write_text(json.dumps({"source_set_id": name, "items": items}), encoding="utf-8")
    return sources


def invented(seed: str) -> str:
    """A word of letters that no test file has."""

    return "zq" + "".join("abcdefghij"[int(char, 16) % 10] for char in sha(seed)[:8])


def good_searches(payload: dict) -> list[dict]:
    passages = payload["file"]["passages"]
    seed = payload["kind"] + passages[-1]["text"]
    return [
        {"text": f"{invented(seed + str(n))} {invented(str(n) + seed)}", "passage_id": passages[-1]["id"]}
        for n in range(payload["count"])
    ]


def reply(searches) -> str:
    return json.dumps({"searches": searches})


class FakeModel:
    """Answers with good searches, unless ``script`` has a reply for the request."""

    def __init__(self, script=None, fail_after: int | None = None):
        self.script = script
        self.fail_after = fail_after
        self.requests: list[list[dict]] = []

    def complete(self, messages):
        if self.fail_after is not None and len(self.requests) >= self.fail_after:
            raise FatalClientError("the model endpoint answered HTTP 402")
        self.requests.append([dict(message) for message in messages])
        payload = json.loads(messages[1]["content"])
        content = self.script(payload, messages) if self.script else None
        return Completion(content or reply(good_searches(payload)), "fp", {})

    def payloads(self) -> list[dict]:
        return [json.loads(request[1]["content"]) for request in self.requests]


class QuestionDraftTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tmp = Path(directory.name)
        self.corpus = make_corpus(self.tmp)
        self.sources = make_sources(self.tmp)
        self.output = self.tmp / "questions.json"

    def run_tool(self, model, *extra, kinds="conceptual,two_languages,code", output=None, seed="s1", drafted_by=DRAFTER):
        output = output or self.output
        argv = [
            "draft-questions", "--corpus", str(self.corpus), "--kinds", kinds, "--per-file", "2",
            "--output", str(output), "--model", "alias", "--drafted-by", drafted_by,
            "--seed", seed, "--workers", "1", *extra,
        ]
        stdout, stderr = io.StringIO(), io.StringIO()
        environment = {"SEEKY_DRAFT_API_KEY": "test-key", "SEEKY_DRAFT_BASE_URL": "http://unused.invalid/v1"}
        with mock.patch.dict(os.environ, environment), mock.patch.object(
            question_drafts, "SOURCE_SETS", self.sources
        ), mock.patch.object(question_drafts, "OpenAICompatibleClient", lambda *a, **k: model), contextlib.redirect_stdout(
            stdout
        ), contextlib.redirect_stderr(stderr):
            code = cli.main(argv)
        self.stdout, self.stderr = stdout.getvalue(), stderr.getvalue()
        return code

    def result(self, output=None) -> dict:
        return json.loads((output or self.output).read_text(encoding="utf-8"))

    def test_only_synthetic_files_are_read(self):
        model = FakeModel()
        self.assertEqual(self.run_tool(model), 0, self.stderr)
        sent = json.dumps(model.requests)
        for marker in ("SEGREDO", "MISTURADO", "REPOSITORIO", "TITLE-NEVER-SENT", "DADOS", "LOGLINE", "peces"):
            self.assertNotIn(marker, sent)
        targets = {t for q in self.result()["questions"] for t in q["target_document_ids"]}
        self.assertTrue(targets <= {"doc-pt", "doc-pt-txt", "doc-en", "doc-en-copy", "doc-js", "doc-py"}, targets)

    def test_an_unknown_source_set_is_refused_before_any_request(self):
        (self.sources / "repo.json").unlink()
        model = FakeModel()
        self.assertEqual(self.run_tool(model), 2)
        self.assertEqual(model.requests, [])
        self.assertIn("repo", self.stderr)
        self.assertFalse(self.output.exists())

    def test_a_family_and_a_text_are_asked_once(self):
        model = FakeModel()
        self.assertEqual(self.run_tool(model, kinds="conceptual"), 0, self.stderr)
        self.assertEqual(len(model.requests), 2)
        targets = {tuple(q["target_document_ids"]) for q in self.result()["questions"]}
        self.assertIn(("doc-en", "doc-en-copy"), targets)
        self.assertEqual(len(targets), 2)
        self.assertTrue({("doc-pt",), ("doc-pt-txt",)} & targets)

    def test_the_request_and_the_output_have_their_fields(self):
        model = FakeModel()
        self.assertEqual(self.run_tool(model), 0, self.stderr)
        brief = load_brief(REPO_ROOT / "docs" / "benchmarks" / "desk-question-drafting-brief.md")
        self.assertEqual(model.requests[0][0], {"role": "system", "content": brief.text})
        for payload in model.payloads():
            self.assertEqual(set(payload), {"kind", "language", "count", "file"})
            self.assertEqual(set(payload["file"]), {"format", "language", "passages"})
            self.assertEqual({key for p in payload["file"]["passages"] for key in p}, {"id", "text"})
        result = self.result()
        self.assertEqual(
            {key: value for key, value in result.items() if key != "questions"},
            {"schema_version": 1, "kind": "desk_questions", "corpus_id": "sdc-test", "corpus_hash": HASH,
             "seed": "s1", "per_kind": None, "drafted_by": DRAFTER, "llm_prompt_sha256": brief.sha256,
             "without_answer": []},
        )
        for question in result["questions"]:
            self.assertEqual(
                set(question), {"kind", "text", "language", "answer", "target_document_ids", "evidence"}
            )
            self.assertEqual(question["answer"], "family")
            self.assertIn(question["evidence"]["document_id"], question["target_document_ids"])

    def test_the_language_of_the_searches_follows_the_kind(self):
        model = FakeModel()
        self.assertEqual(self.run_tool(model), 0, self.stderr)
        for payload in model.payloads():
            file_language = payload["file"]["language"][:2]
            if payload["kind"] == "conceptual":
                self.assertEqual(payload["language"], file_language)
            elif payload["kind"] == "two_languages":
                self.assertEqual({payload["language"], file_language}, {"pt", "en"})
        code = [p["language"] for p in model.payloads() if p["kind"] == "code"]
        self.assertEqual(code, ["pt", "en"])

    def check_correction(self, kind: str, bad: dict, expected: str, *, passage: str | None = None):
        """The first reply for one file breaks one rule; the correction names it."""

        def script(payload, messages):
            if len(messages) > 2:
                return None
            searches = good_searches(payload)
            searches[0] = {**searches[0], **bad}
            if passage is not None:
                searches[0]["passage_id"] = payload["file"]["passages"][0]["id"]
            return reply(searches)

        model = FakeModel(script)
        output = self.tmp / f"{len(list(self.tmp.iterdir()))}.json"
        self.assertEqual(self.run_tool(model, "--limit", "1", kinds=kind, output=output), 0, self.stderr)
        self.assertEqual(len(model.requests), 2, bad)
        correction = model.requests[1][-1]
        self.assertEqual(correction["role"], "user")
        self.assertIn(expected, correction["content"])
        self.assertEqual(model.requests[1][-2]["role"], "assistant")
        self.assertNotIn(bad.get("text", "no text"), [q["text"] for q in self.result(output)["questions"]])

    def test_a_passage_must_be_of_the_file_and_no_heading(self):
        self.check_correction("conceptual", {"passage_id": "doc-real:p:2"}, "not a passage of this file")
        self.check_correction("conceptual", {}, "heading", passage="first")

    def test_a_search_is_two_to_seven_words_in_one_line(self):
        self.check_correction("conceptual", {"text": "zqalone"}, "two to seven words")
        self.check_correction("conceptual", {"text": " ".join(["zqzz"] * 8)}, "two to seven words")
        self.check_correction("conceptual", {"text": "zqone\nzqtwo"}, "one line")
        seven = " ".join(f"zq{number}" for number in ("one", "two", "three", "four", "five", "six", "seven"))

        def script(payload, messages):
            searches = good_searches(payload)
            searches[0] = {**searches[0], "text": seven}
            return reply(searches)

        model = FakeModel(script)
        self.assertEqual(self.run_tool(model, "--limit", "1", kinds="conceptual"), 0, self.stderr)
        self.assertEqual(len(model.requests), 1)

    def test_a_search_has_no_question_mark_and_no_quotes(self):
        self.check_correction("conceptual", {"text": "zqone zqtwo?"}, "question mark")
        self.check_correction("conceptual", {"text": '"zqone zqtwo"'}, "quotes")
        self.check_correction("conceptual", {"text": "“zqone” zqtwo"}, "quotes")

    def test_a_search_has_nothing_that_the_search_reads_as_a_filter_or_a_minus(self):
        for text in ("zqone ext:pdf", "zqone in:docs", "zqone -zqtwo", "zqone ontem", "zqone last week",
                     "zqone semana passada", "zqone 2024-01-05"):
            with self.subTest(text=text):
                self.check_correction("two_languages", {"text": text}, "filter")

    def test_a_conceptual_search_has_no_number_and_few_words_of_the_file(self):
        self.check_correction("conceptual", {"text": "zqone 42"}, "number")
        # Both files have "chain" or "pao em pano de algodao"; four letters or
        # more count, without case and accents, with the first five letters equal.
        def script(payload, messages):
            if len(messages) > 2:
                return None
            searches = good_searches(payload)
            searches[0]["text"] = "CHAINS lubricante zqone" if payload["language"] == "en" else "ALGODÃO envolvam zqone"
            return reply(searches)

        model = FakeModel(script)
        self.assertEqual(self.run_tool(model, kinds="conceptual"), 0, self.stderr)
        corrections = [request[-1]["content"] for request in model.requests if len(request) > 2]
        self.assertEqual(len(corrections), 2)
        for correction in corrections:
            self.assertIn("words of the file", correction)

    def test_a_two_languages_search_has_few_words_of_the_file_and_may_have_a_number(self):
        def script(payload, messages):
            if len(messages) > 2:
                return None
            searches = good_searches(payload)
            searches[0]["text"] = "chain lubricant" if payload["file"]["language"] == "en-US" else "pano algodao"
            return reply(searches)

        model = FakeModel(script)
        self.assertEqual(self.run_tool(model, kinds="two_languages"), 0, self.stderr)
        self.assertEqual(len(model.requests), 4)
        model = FakeModel(lambda payload, messages: reply(
            [{**s, "text": s["text"] + f" {n + 1}"} for n, s in enumerate(good_searches(payload))]
        ))
        self.assertEqual(self.run_tool(model, kinds="two_languages", output=self.tmp / "numbers.json"), 0, self.stderr)
        self.assertEqual(len(model.requests), 2)

    def test_a_code_search_has_no_identifier_of_the_file(self):
        for name in ("sumPrices", "list_of_items", "hashmap", "picture_path"):
            with self.subTest(name=name):
                def script(payload, messages, name=name):
                    if len(messages) > 2:
                        return None
                    if not any(name.casefold() in p["text"].casefold() for p in payload["file"]["passages"]):
                        return None
                    searches = good_searches(payload)
                    searches[0]["text"] = f"zqone {name}"
                    return reply(searches)

                model = FakeModel(script)
                output = self.tmp / f"{name}.json"
                self.assertEqual(self.run_tool(model, kinds="code", output=output), 0, self.stderr)
                self.assertEqual(len(model.requests), 3)
                self.assertIn("identifier", [r for r in model.requests if len(r) > 2][0][-1]["content"])
        # A word of the file that is no identifier stays, also in capitals in the file.
        model = FakeModel(lambda payload, messages: reply(
            [{**s, "text": "sql " + s["text"]} for s in good_searches(payload)]
        ))
        self.assertEqual(self.run_tool(model, kinds="code", output=self.tmp / "sql.json"), 0, self.stderr)
        self.assertEqual(len(model.requests), 2)

    def test_the_count_of_searches_is_checked(self):
        def script(payload, messages):
            return None if len(messages) > 2 else reply(good_searches(payload)[:1])

        model = FakeModel(script)
        self.assertEqual(self.run_tool(model, "--limit", "1", kinds="code"), 0, self.stderr)
        self.assertIn("2 searches", model.requests[1][-1]["content"])

    def test_two_searches_of_one_reply_are_not_equal(self):
        def script(payload, messages):
            if len(messages) > 2:
                return None
            searches = good_searches(payload)
            searches[1]["text"] = searches[0]["text"].upper().replace(" ", "  ")
            return reply(searches)

        model = FakeModel(script)
        self.assertEqual(self.run_tool(model, "--limit", "1", kinds="code"), 0, self.stderr)
        self.assertIn("twice", model.requests[1][-1]["content"])

    def test_a_search_of_another_file_is_asked_again_from_the_later_file(self):
        def script(payload, messages):
            if len(messages) > 2:
                return None
            searches = good_searches(payload)
            searches[0]["text"] = "zqsame zqwords" if payload["language"] == "pt" else "ZQSAME  zqwórds"
            return reply(searches)

        model = FakeModel(script)
        self.assertEqual(self.run_tool(model, kinds="code"), 0, self.stderr)
        self.assertEqual(len(model.requests), 3)
        self.assertEqual(model.requests[2][1], model.requests[1][1])  # the second file, in the order of the seed
        self.assertIn("another file", model.requests[2][-1]["content"])
        texts = [q["text"] for q in self.result()["questions"]]
        self.assertEqual(texts[0], "zqsame zqwords")
        self.assertEqual(len(texts), 4)
        self.assertNotIn("ZQSAME  zqwórds", texts)

    def test_a_file_that_never_passes_is_left_out_and_the_run_is_incomplete(self):
        def script(payload, messages):
            return "not json" if payload["language"] == "pt" else None

        model = FakeModel(script)
        self.assertEqual(self.run_tool(model, kinds="code"), 3, self.stderr)
        self.assertEqual(len(model.requests), 4)
        self.assertEqual([q["language"] for q in self.result()["questions"]], ["en", "en"])
        summary = json.loads(self.stdout)
        self.assertEqual((summary["failed_files"], summary["complete"]), (1, False))
        self.assertNotIn("zq", self.stdout + self.stderr)

    def test_the_output_has_every_first_search_before_the_second_ones(self):
        self.assertEqual(self.run_tool(FakeModel()), 0, self.stderr)
        first = self.output.read_bytes()
        again = self.tmp / "again.json"
        self.assertEqual(self.run_tool(FakeModel(), "--workers", "8", output=again), 0, self.stderr)
        self.assertEqual(again.read_bytes(), first)
        questions = self.result()["questions"]
        self.assertEqual([q["kind"] for q in questions], ["conceptual"] * 4 + ["two_languages"] * 4 + ["code"] * 4)
        for start in (0, 4, 8):
            targets = [q["evidence"]["document_id"] for q in questions[start:start + 4]]
            self.assertEqual(targets[:2], targets[2:])
            self.assertNotEqual(targets[0], targets[1])

    def test_the_seed_orders_the_files_and_the_limit_takes_the_first(self):
        orders = set()
        for number in range(8):
            output = self.tmp / f"seed{number}.json"
            self.assertEqual(self.run_tool(FakeModel(), "--limit", "1", kinds="code", output=output, seed=str(number)), 0)
            targets = {q["evidence"]["document_id"] for q in self.result(output)["questions"]}
            self.assertEqual(len(targets), 1)
            orders |= targets
        self.assertEqual(orders, {"doc-js", "doc-py"})

    def test_a_run_that_stops_goes_on_from_its_cache(self):
        clean = self.tmp / "clean.json"
        self.assertEqual(self.run_tool(FakeModel(), output=clean), 0, self.stderr)
        stopped = FakeModel(fail_after=3)
        self.assertEqual(self.run_tool(stopped), 2)
        self.assertFalse(self.output.exists())
        resumed = FakeModel()
        self.assertEqual(self.run_tool(resumed), 0, self.stderr)
        self.assertEqual(len(resumed.requests), 3)
        self.assertEqual(self.output.read_bytes(), clean.read_bytes())

    def test_a_cache_given_by_name_is_used(self):
        cache = self.tmp / "replies.jsonl"
        self.assertEqual(self.run_tool(FakeModel(), "--cache", str(cache)), 0, self.stderr)
        second = FakeModel()
        self.assertEqual(self.run_tool(second, "--cache", str(cache), output=self.tmp / "b.json"), 0, self.stderr)
        self.assertEqual(second.requests, [])

    def test_the_drafter_is_pinned_and_the_kinds_are_those_with_a_pool(self):
        model = FakeModel()
        self.assertEqual(self.run_tool(model, drafted_by="llm:test-model@alias"), 2)
        with self.assertRaises(SystemExit):
            self.run_tool(model, kinds="name")
        self.assertEqual(model.requests, [])


if __name__ == "__main__":
    unittest.main()
