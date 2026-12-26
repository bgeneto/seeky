"""Hermetic tests for ``review-questions``: no network, synthetic fixtures.

A desk draft has questions made from known files, and questions that no file
answers. A model checks each of them (SPEC-0004 R31, R32; ADR-0026).
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import shutil
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

TOOL_ROOT = Path(__file__).resolve().parents[1]
REPO_ROOT = TOOL_ROOT.parents[1]
sys.path.insert(0, str(TOOL_ROOT))
sys.path.insert(0, str(REPO_ROOT / "tools" / "qrels-drafter"))
sys.path.insert(0, str(REPO_ROOT / "tools" / "sdc-generator"))

from pool_drafter import cli, question_review  # noqa: E402
from pool_drafter.client import Completion, FatalClientError  # noqa: E402
from pool_drafter.review import ROW_KEYS, load_review_prompt  # noqa: E402
from qrels_drafter import cli as qrels_cli  # noqa: E402
from sdc_generator import judgments as generator  # noqa: E402

HASH = "a" * 64
PROMPT = REPO_ROOT / "docs" / "benchmarks" / "desk-question-review-prompt.md"
SPEC = REPO_ROOT / "docs" / "specs" / "SPEC-0004-sdc-corpus-and-judgments.md"
SMOKE = REPO_ROOT / "bench" / "corpora" / "sdc" / "sdc-smoke"
TOOL = "tool:desk-maker@1.0.0"
DRAFTER = "llm:example/hosted-drafter@2026-12-01"
REVIEWER = "llm:local-checker@2026-12-02"

SYNTHETIC = "desk-synthetic-v1"
DATASET = "desk-public-v1"
REPOSITORY = "desk-repository-v1"


def sha(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_bytes(
        "".join(json.dumps(row, sort_keys=True, ensure_ascii=False) + "\n" for row in rows).encode("utf-8")
    )


def read_jsonl(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def long_passages() -> list[str]:
    """Twelve passages of 500 characters each, with a marker of their own."""

    return [f"LONG-{number:02d} " + "x" * (500 - len("LONG-00 ")) for number in range(1, 13)]


# document id -> (path, source set, title, passages)
FILES = {
    "doc-lease": ("files/documents/Casa/aluguel contrato.txt", SYNTHETIC, "Contrato de aluguel",
                  ["LEASE-TEXT o aluguel vence no dia cinco."]),
    "doc-lease-copy": ("files/documents/Backup/aluguel contrato.txt", SYNTHETIC, "Contrato de aluguel",
                       ["LEASE-TEXT o aluguel vence no dia cinco."]),
    "doc-lease-other": ("files/documents/Antigo/aluguel contrato.txt", SYNTHETIC, "Outro contrato",
                        ["OTHER-LEASE-TEXT"]),
    "doc-long": ("files/documents/Livros/big book.txt", SYNTHETIC, "Big book", long_passages()),
    "doc-scan": ("files/documents/Fotos/IMG_0042.png", SYNTHETIC, "IMG_0042", []),
    "doc-public": ("files/documents/Wiki/Encyclopedia page.txt", DATASET, "Encyclopedia page",
                   ["PUBLIC-TEXT from a dataset."]),
    "doc-code": ("files/code/python/search_ranking.py", REPOSITORY, "search_ranking",
                 ["CODE-TEXT def rank(): pass"]),
    "doc-unseen": ("files/documents/Casa/unrelated.txt", SYNTHETIC, "UNSEEN-TITLE", ["UNSEEN-TEXT"]),
}


def passage_id(document_id: str, number: int = 1) -> str:
    return f"{document_id}:p:b-{number:04d}"


def make_corpus(root: Path, files: dict = FILES) -> Path:
    corpus = root / "corpus"
    corpus.mkdir()
    (corpus / "manifest.json").write_text(json.dumps({"corpus_hash": HASH}), encoding="utf-8")
    documents, passages = [], []
    for document_id, (path, source_set, title, texts) in files.items():
        text = "\n\n".join(texts)
        documents.append(
            {
                "_id": document_id,
                "title": title,
                "text": text,
                "metadata": {
                    "relative_path": path,
                    "format": path.rsplit(".", 1)[1],
                    "languages": ["pt"],
                    "source_set_id": source_set,
                    # Two files with one path name and one text are exact copies.
                    "content_sha256": sha(title + text),
                    "text_sha256": sha(text),
                },
            }
        )
        offset = 0
        for number, passage in enumerate(texts, 1):
            passages.append(
                {"_id": passage_id(document_id, number), "document_id": document_id,
                 "start_utf8": offset, "text": passage, "text_sha256": sha(passage)}
            )
            offset += len(passage.encode("utf-8")) + 2
    write_jsonl(corpus / "corpus.jsonl", documents)
    # The order of the file must not matter: the offsets give the order.
    write_jsonl(corpus / "passages.jsonl", passages[::-1])
    return corpus


def provenance(drafted_by: str = TOOL, state: str = "draft") -> dict:
    value = {"adjudicated_by": None, "drafted_by": drafted_by, "state": state,
             "verified_by": [REVIEWER] if state == "verified" else []}
    value["tool_config_sha256" if drafted_by.startswith("tool:") else "llm_prompt_sha256"] = HASH
    return value


# query id -> (kind, text, language, targets)
QUESTIONS = {
    "q-content": ("content", "vence dia cinco", "pt-BR", ["doc-long"]),
    "q-lease": ("name", "aluguel contrato", "pt-BR", ["doc-lease", "doc-lease-copy", "doc-lease-other"]),
    "q-public": ("title", "encyclopedia page", "en-US", ["doc-public"]),
    "q-scan": ("no_text", "img 0042", "en-US", ["doc-scan"]),
}
# For these kinds the words come from the name, the title, or a folder, so the
# judgment of the passage has grade 1 and the passage is no evidence.
NAMED_KINDS = ("name", "no_text", "title", "folder", "copies")
NEGATIVES = {
    "q-none-a": ("passaporte vencido", "subject_missing"),
    "q-none-b": ("aluguel 9999", "value_changed"),
}


def listed(path: str, snippet: str, title: str = "") -> dict:
    """A file of a list of ``seeky-bench blind``: an indexed folder and a path below it."""

    return {"folder": "/synthetic/desk/files", "path": path.removeprefix("files/"), "title": title or path,
            "extension": path.rsplit(".", 1)[1],
            "hits": [{"start": 0, "end": 4, "page": None, "snippet": snippet},
                     {"start": 4, "end": 8, "page": None, "snippet": "SECOND-HIT"}]}


def lists_of(entries: dict[str, list[dict]]) -> dict:
    return {
        "kind": "blind_lists",
        "queries": [
            {"id": query_id, "kind": "no_answer", "text": NEGATIVES[query_id][0], "files": files}
            for query_id, files in entries.items()
        ],
    }


DEFAULT_LISTS = {
    "q-none-a": [listed(FILES["doc-lease"][0], "SNIPPET-LEASE", "Contrato de aluguel"),
                 listed(FILES["doc-scan"][0], "", "IMG_0042")],
    "q-none-b": [listed(FILES["doc-lease"][0], "SNIPPET-LEASE", "Contrato de aluguel"),
                 listed(FILES["doc-public"][0], "SNIPPET-PUBLIC", "Encyclopedia page")],
}


def make_draft(root: Path, questions: dict = QUESTIONS, negatives: dict = NEGATIVES) -> Path:
    draft = root / "draft"
    draft.mkdir()
    manifest = {"judgment_set_id": "sdc-desk-v1", "state": "draft", "split_by": "family",
                "compatible_corpus_hashes": [HASH], "negative_query_counts": {"dev": 0, "test": 0}}
    (draft / "judgment-set.json").write_text(json.dumps(manifest), encoding="utf-8")
    queries, documents, passages = [], [], []
    for query_id, (kind, text, language, targets) in questions.items():
        queries.append({"_id": query_id, "kind": kind, "text": text, "language": language,
                        "provenance": provenance()})
        for document_id in targets:
            has_text = bool(FILES[document_id][3])
            common = {"query_id": query_id, "document_id": document_id, "grade": 3,
                      "judgment_set_id": "sdc-desk-v1", "provenance": provenance()}
            documents.append(common | {"evidence_passage_ids": [passage_id(document_id)] if has_text else []})
            if has_text:
                grade = 1 if kind in NAMED_KINDS else 3
                passages.append(common | {"passage_id": passage_id(document_id), "grade": grade})
    write_jsonl(draft / "queries.draft.jsonl", queries)
    write_jsonl(draft / "qrels.draft.documents.jsonl", documents)
    write_jsonl(draft / "qrels.draft.passages.jsonl", passages)
    write_jsonl(
        draft / "negative_queries.draft.jsonl",
        [{"_id": query_id, "kind": "no_answer", "text": text, "language": "pt-BR", "reason": reason,
          "provenance": provenance()} for query_id, (text, reason) in negatives.items()],
    )
    return draft


def reply(verdict: str = "accept", reason: str = "one short sentence", **checks) -> str:
    values = {key: verdict == "accept" for key in ("plausible", "kind", "target", "language")} | checks
    return json.dumps(values | {"verdict": verdict, "reason": reason})


class FakeClient:
    """Answers by the text of the question and never opens a socket."""

    def __init__(self, replies: dict[str, list[str]] | None = None, fail_after: int | None = None):
        self.replies = {key: list(value) for key, value in (replies or {}).items()}
        self.fail_after = fail_after
        self.messages: list[list[dict]] = []
        self._lock = threading.Lock()

    def complete(self, messages):
        text = json.loads(messages[1]["content"])["question"]["text"]
        with self._lock:
            if self.fail_after is not None and len(self.messages) >= self.fail_after:
                raise FatalClientError("the model endpoint answered HTTP 402; check the key and its credits")
            self.messages.append(list(messages))
            queue = self.replies.get(text) or []
            content = queue.pop(0) if queue else reply()
        return Completion(content, "fp-test", {})

    def sent(self) -> dict[str, dict]:
        """The user message of each question, by its text."""

        payloads = [json.loads(messages[1]["content"]) for messages in self.messages]
        return {payload["question"]["text"]: payload for payload in payloads}


class Run:
    def __init__(self, code: int, out: str, err: str, client: FakeClient):
        self.code, self.out, self.err, self.client = code, out, err, client

    @property
    def summary(self) -> dict:
        lines = self.out.strip().splitlines()
        assert len(lines) == 1, self.out
        return json.loads(lines[0])


class QuestionReviewCase(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="question-review-"))
        self.addCleanup(shutil.rmtree, self.root, True)
        self.corpus = make_corpus(self.root)
        self.draft = make_draft(self.root)
        self.output = self.root / "reviews" / "log.jsonl"
        self.lists = self.root / "lists.json"
        self.write_lists(DEFAULT_LISTS)

    def write_lists(self, entries: dict[str, list[dict]]) -> None:
        self.lists.write_text(json.dumps(lists_of(entries)), encoding="utf-8")

    def run_cli(self, *extra: str, client: FakeClient | None = None, lists: bool = True,
                reviewer: str = REVIEWER, key: str | None = "sk-test-SECRET") -> Run:
        client = client or FakeClient()
        arguments = [
            "review-questions", "--draft", str(self.draft), "--corpus", str(self.corpus),
            "--output", str(self.output), "--model", "endpoint-alias", "--reviewed-by", reviewer,
            "--base-url", "https://example.invalid/v1", *extra,
        ]
        if lists:
            arguments += ["--lists", str(self.lists)]
        out, err = io.StringIO(), io.StringIO()
        environment = {} if key is None else {"SEEKY_DRAFT_API_KEY": key}
        with mock.patch.dict(os.environ, environment), \
                mock.patch.object(cli, "OpenAICompatibleClient", lambda *a, **k: client), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            if key is None:
                os.environ.pop("SEEKY_DRAFT_API_KEY", None)
            code = cli.main(arguments)
        return Run(code, out.getvalue(), err.getvalue(), client)

    def change_rows(self, name: str, change) -> None:
        rows = read_jsonl(self.draft / name)
        for row in rows:
            change(row)
        write_jsonl(self.draft / name, rows)


class MessageTests(QuestionReviewCase):
    def test_all_sources_is_said_once(self):
        note = "--all-sources: files that are not synthetic"
        self.assertEqual(self.run_cli("--all-sources").err.count(note), 1)
        self.assertNotIn(note, self.run_cli().err)

    def test_the_system_message_is_the_committed_prompt(self):
        run = self.run_cli("--all-sources")
        self.assertEqual(run.code, 0, run.err)
        prompt = load_review_prompt(PROMPT)
        for messages in run.client.messages:
            self.assertEqual(messages[0], {"role": "system", "content": prompt.text})

    def test_a_message_holds_the_files_of_its_question_and_nothing_else(self):
        sent = self.run_cli("--all-sources").client.sent()
        lease = sent["aluguel contrato"]
        self.assertEqual(set(lease), {"question", "file", "same_name"})
        self.assertEqual(
            lease["question"],
            {"text": "aluguel contrato", "language": "pt-BR", "kind": "name",
             "kind_means": question_review.KIND_MEANS["name"]},
        )
        self.assertEqual(
            lease["file"],
            {"name": "aluguel contrato.txt", "folders": ["documents", "Casa"], "format": "txt",
             "title": "Contrato de aluguel", "languages": ["pt"], "copies": 1, "has_text": True,
             "text": "LEASE-TEXT o aluguel vence no dia cinco."},
        )
        # Three targets: the first, its copy, and one other file of that name.
        self.assertEqual(lease["same_name"], 1)
        text = json.dumps(lease)
        for other in ("UNSEEN", "OTHER-LEASE", "PUBLIC-TEXT", "CODE-TEXT", "LONG-01", "Antigo", "Backup", "q-lease"):
            self.assertNotIn(other, text)
        self.assertEqual(set(sent["encyclopedia page"]), {"question", "file"})
        self.assertEqual(set(sent["vence dia cinco"]), {"question", "file", "evidence"})
        self.assertEqual(sent["vence dia cinco"]["evidence"], long_passages()[0])

    def test_a_long_file_is_cut_and_its_later_passages_are_not_sent(self):
        payload = self.run_cli().client.sent()["vence dia cinco"]
        self.assertEqual(len(payload["file"]["text"]), 2000)
        self.assertEqual(payload["file"]["text"], "\n\n".join(long_passages())[:2000])
        self.assertNotIn("LONG-05", json.dumps(payload))

    def test_a_passage_with_a_lower_grade_is_not_evidence(self):
        for grade, sent in ((1, False), (2, True)):
            with self.subTest(grade=grade):
                shutil.rmtree(self.output.parent, ignore_errors=True)
                self.change_rows(
                    "qrels.draft.passages.jsonl",
                    lambda row: row.update(grade=grade) if row["query_id"] == "q-content" else None,
                )
                payload = self.run_cli().client.sent()["vence dia cinco"]
                self.assertEqual("evidence" in payload, sent)

    def test_the_evidence_is_the_first_cited_passage_that_answers(self):
        cited = [passage_id("doc-long", number) for number in (1, 2, 3)]
        self.change_rows(
            "qrels.draft.documents.jsonl",
            lambda row: row.update(evidence_passage_ids=cited) if row["query_id"] == "q-content" else None,
        )
        rows = read_jsonl(self.draft / "qrels.draft.passages.jsonl")
        first = next(row for row in rows if row["query_id"] == "q-content")
        first["grade"] = 1
        write_jsonl(
            self.draft / "qrels.draft.passages.jsonl",
            rows + [first | {"passage_id": cited[1], "grade": 3}, first | {"passage_id": cited[2], "grade": 2}],
        )
        payload = self.run_cli().client.sent()["vence dia cinco"]
        self.assertEqual(payload["evidence"], long_passages()[1])

    def test_long_evidence_is_cut(self):
        def later(row):
            if row["query_id"] == "q-content":
                row["passage_id"] = passage_id("doc-long", 12)

        def cited(row):
            if row["query_id"] == "q-content":
                row["evidence_passage_ids"] = [passage_id("doc-long", 12)]

        files = dict(FILES)
        path, source_set, title, texts = files["doc-long"]
        files["doc-long"] = (path, source_set, title, texts[:11] + ["LONG-12 " + "y" * 3000])
        shutil.rmtree(self.corpus)
        self.corpus = make_corpus(self.root, files)
        self.change_rows("qrels.draft.passages.jsonl", later)
        self.change_rows("qrels.draft.documents.jsonl", cited)
        evidence = self.run_cli().client.sent()["vence dia cinco"]["evidence"]
        self.assertEqual(len(evidence), 1500)
        self.assertTrue(evidence.startswith("LONG-12 yyy"))

    def test_a_file_without_text_is_sent_as_such(self):
        payload = self.run_cli().client.sent()["img 0042"]
        self.assertEqual(set(payload), {"question", "file", "same_name"})
        self.assertIs(payload["file"]["has_text"], False)
        self.assertEqual(payload["file"]["text"], "")
        self.assertEqual(payload["same_name"], 0)

    def test_a_question_without_an_answer_shows_its_list(self):
        payload = self.run_cli().client.sent()["passaporte vencido"]
        self.assertEqual(set(payload), {"question", "reason", "nearest"})
        self.assertEqual(payload["question"]["kind"], "no_answer")
        self.assertEqual(payload["reason"], question_review.REASON_MEANS["subject_missing"])
        self.assertEqual(
            payload["nearest"],
            [
                {"name": "aluguel contrato.txt", "folders": ["documents", "Casa"],
                 "title": "Contrato de aluguel", "text": "SNIPPET-LEASE"},
                {"name": "IMG_0042.png", "folders": ["documents", "Fotos"], "title": "IMG_0042", "text": ""},
            ],
        )

    def test_no_more_than_eight_nearest_files_are_shown(self):
        files = dict(FILES)
        for number in range(12):
            files[f"doc-many-{number:02d}"] = (
                f"files/documents/Muitos/many {number:02d}.txt", SYNTHETIC, f"many {number:02d}", ["x"])
        shutil.rmtree(self.corpus)
        self.corpus = make_corpus(self.root, files)
        self.write_lists({"q-none-a": [listed(files[f"doc-many-{n:02d}"][0], "s") for n in range(12)]})
        nearest = self.run_cli().client.sent()["passaporte vencido"]["nearest"]
        self.assertEqual([item["name"] for item in nearest], [f"many {n:02d}.txt" for n in range(8)])

    def test_a_list_of_windows_paths_is_read(self):
        entry = listed(FILES["doc-lease"][0], "SNIPPET-LEASE")
        entry["folder"] = "X:\\synthetic\\desk\\files\\documents"
        entry["path"] = "Casa/aluguel contrato.txt"
        self.write_lists({"q-none-a": [entry]})
        nearest = self.run_cli().client.sent()["passaporte vencido"]["nearest"]
        self.assertEqual(nearest[0]["folders"], ["documents", "Casa"])

    def test_a_list_with_a_file_outside_the_corpus_is_refused(self):
        # Such a list comes from another index, perhaps of private files.
        self.write_lists({"q-none-a": [listed("files/documents/Casa/private letter.txt", "PRIVATE-SNIPPET")]})
        run = self.run_cli("--all-sources")
        self.assertEqual(run.code, 2)
        self.assertEqual(run.client.messages, [])
        self.assertIn("q-none-a", run.err)
        self.assertNotIn("private letter", run.err)

    def test_the_sentences_of_the_kinds_are_those_of_the_specification(self):
        table = SPEC.read_text(encoding="utf-8").split("**Kinds (v0.10, R30).**", 1)[1].split("**Questions", 1)[0]
        sentences = {}
        previous = ""
        for line in table.splitlines():
            cells = [cell.strip() for cell in line.strip("|").split("|")]
            if len(cells) != 4 or not cells[0].startswith("`"):
                continue
            sentence = cells[1].replace("`", "")
            # A model sees one question, so "the same" is written out.
            if sentence.startswith("the same, "):
                sentence = previous.split(", ")[0] + sentence.removeprefix("the same")
            previous = sentences[cells[0].strip("`")] = sentence
        self.assertEqual(question_review.KIND_MEANS, sentences)
        self.assertEqual(set(sentences), set(generator.KINDS) | {generator.NO_ANSWER})
        self.assertEqual(set(question_review.REASON_MEANS), set(generator.NEGATIVE_REASONS))


class HostedModelTests(QuestionReviewCase):
    """A hosted model reads synthetic files only (ADR-0028, SPEC-0004 §5.5)."""

    def test_questions_about_other_files_are_left_out_and_never_sent(self):
        run = self.run_cli()
        self.assertEqual(run.code, 0, run.err)
        self.assertEqual(
            set(run.client.sent()), {"vence dia cinco", "aluguel contrato", "img 0042", "passaporte vencido"}
        )
        self.assertNotIn("PUBLIC", json.dumps(run.client.messages))
        self.assertEqual(run.summary["left_out"], {"not_synthetic": 2})
        self.assertEqual([row["query_id"] for row in read_jsonl(self.output)],
                         ["q-content", "q-lease", "q-none-a", "q-scan"])

    def test_all_sources_sends_every_question(self):
        run = self.run_cli("--all-sources")
        self.assertEqual(len(run.client.messages), 6)
        self.assertEqual(run.summary["left_out"], {})

    def test_a_file_of_this_repository_is_not_synthetic(self):
        shutil.rmtree(self.draft)
        self.draft = make_draft(self.root, {"q-code": ("code", "rank files", "en-US", ["doc-code"])}, {})
        run = self.run_cli()
        self.assertEqual(run.client.messages, [])
        self.assertEqual(run.summary["left_out"], {"not_synthetic": 1})

    def test_an_unknown_source_set_is_refused(self):
        for source_set in ("someones-own-v1", "../sources/desk-synthetic-v1"):
            with self.subTest(source_set=source_set):
                files = dict(FILES)
                files["doc-lease"] = (files["doc-lease"][0], source_set, *files["doc-lease"][2:])
                shutil.rmtree(self.corpus)
                self.corpus = make_corpus(self.root, files)
                run = self.run_cli()
                self.assertEqual(run.code, 2)
                self.assertIn("source set", run.err)
                self.assertEqual(run.client.messages, [])

    def test_without_lists_the_questions_without_an_answer_are_left_out(self):
        run = self.run_cli(lists=False)
        self.assertEqual(run.summary["left_out"], {"no_list": 2, "not_synthetic": 1})
        self.assertNotIn("passaporte vencido", run.client.sent())

    def test_a_list_of_another_text_is_not_the_list_of_the_question(self):
        self.change_rows("negative_queries.draft.jsonl", lambda row: row.update(text=row["text"] + " novo"))
        run = self.run_cli("--all-sources")
        self.assertEqual(run.summary["left_out"], {"no_list": 2})


class ReplyTests(QuestionReviewCase):
    def test_the_log_has_the_rows_that_apply_review_reads(self):
        client = FakeClient({"aluguel contrato": [reply("reject", "not a search", plausible=False)]})
        run = self.run_cli(client=client)
        rows = {row["query_id"]: row for row in read_jsonl(self.output)}
        self.assertEqual(list(rows["q-lease"]), list(ROW_KEYS))
        self.assertEqual(
            rows["q-lease"],
            {"query_id": "q-lease", "verdict": "reject",
             "query_checks": {"plausible": False, "kind": False, "target": False, "language": False},
             "document_grades": [], "passage_grades": [], "missing_documents": [], "proposed_query": None,
             "notes": "not a search"},
        )
        self.assertEqual(list(rows["q-content"]["query_checks"]), ["plausible", "kind", "target", "language"])
        self.assertEqual(
            run.summary["verdicts"],
            {"content": {"accept": 1, "reject": 0}, "name": {"accept": 0, "reject": 1},
             "no_answer": {"accept": 1, "reject": 0}, "no_text": {"accept": 1, "reject": 0}},
        )
        self.assertEqual((run.summary["missing"], run.summary["complete"]), (0, True))

    def test_a_reply_whose_verdict_does_not_fit_its_checks_is_asked_again(self):
        for wrong in (
            reply("accept", target=False),
            reply("reject", plausible=True, kind=True, target=True, language=True),
            reply("maybe"),
            reply("accept", reason=" "),
            reply("reject", plausible="false"),
            json.dumps({"verdict": "accept", "reason": "no checks"}),
            "not json",
        ):
            with self.subTest(wrong=wrong):
                shutil.rmtree(self.output.parent, ignore_errors=True)
                client = FakeClient({"aluguel contrato": [wrong, reply("reject", "asked again")]})
                run = self.run_cli(client=client)
                self.assertEqual(run.code, 0, run.err)
                self.assertEqual(len(client.messages), 5)
                rows = {row["query_id"]: row for row in read_jsonl(self.output)}
                self.assertEqual(rows["q-lease"]["notes"], "asked again")

    def test_three_invalid_replies_leave_the_question_missing(self):
        run = self.run_cli(client=FakeClient({"aluguel contrato": ["no"] * 3}))
        self.assertEqual(run.code, 3)
        self.assertEqual((run.summary["missing"], run.summary["complete"]), (1, False))
        self.assertNotIn("q-lease", [row["query_id"] for row in read_jsonl(self.output)])

    def test_a_run_that_stops_goes_on_from_its_cache(self):
        first = self.run_cli(client=FakeClient(fail_after=2))
        self.assertEqual(first.code, 2)
        self.assertNotIn("sk-test-SECRET", first.err)
        self.assertEqual(len(first.client.messages), 2)
        second = self.run_cli()
        self.assertEqual(second.code, 0, second.err)
        self.assertEqual(len(second.client.messages), 2)
        self.assertFalse(set(first.client.sent()) & set(second.client.sent()))
        self.assertEqual(len(read_jsonl(self.output)), 4)
        # The cache is beside the log: a draft takes no file of its own.
        self.assertEqual(len(list(self.draft.iterdir())), 5)

    def test_a_limit_checks_the_first_questions_only(self):
        run = self.run_cli("--limit", "1")
        self.assertEqual([row["query_id"] for row in read_jsonl(self.output)], ["q-content"])
        self.assertEqual(run.summary["left_out"], {"limit": 3, "not_synthetic": 2})


class DraftTests(QuestionReviewCase):
    def test_a_model_of_the_drafters_family_is_refused(self):
        self.change_rows("queries.draft.jsonl", lambda row: row.update(provenance=provenance(DRAFTER)))
        for reviewer in ("llm:example/hosted-drafter@2027-01-01", "llm:Hosted-Drafter@2027-01-01"):
            with self.subTest(reviewer=reviewer):
                run = self.run_cli(reviewer=reviewer)
                self.assertEqual(run.code, 2)
                self.assertIn("family", run.err)
                self.assertEqual(run.client.messages, [])

    def test_the_drafter_of_a_judgment_counts_too(self):
        self.change_rows("qrels.draft.passages.jsonl", lambda row: row.update(provenance=provenance(DRAFTER)))
        run = self.run_cli(reviewer="llm:hosted-drafter@2027-01-01")
        self.assertEqual(run.code, 2)
        self.assertEqual(run.client.messages, [])

    def test_decided_questions_are_counted_and_not_sent(self):
        def decide(row):
            if row["_id"] in ("q-lease", "q-none-a"):
                row["provenance"] = provenance(state="verified")
            if row["_id"] == "q-scan":
                row["provenance"] = provenance(state="rejected")

        self.change_rows("queries.draft.jsonl", decide)
        self.change_rows("negative_queries.draft.jsonl", decide)
        run = self.run_cli()
        self.assertEqual(run.summary["already_decided"], 3)
        self.assertEqual(set(run.client.sent()), {"vence dia cinco"})

    def test_a_question_with_a_disagreement_goes_to_a_third_reviewer_only(self):
        others = ["llm:first-reviewer@2027-01-01", "llm:second-reviewer@2027-01-01"]

        def dispute(row):
            row["provenance"] = provenance(state="verified") | {"verified_by": others[:1]}
            if row["_id"] == "q-lease":
                row["provenance"]["disputed_by"] = others[1:]

        self.change_rows("queries.draft.jsonl", dispute)
        self.change_rows("negative_queries.draft.jsonl", dispute)
        for reviewer in others:
            run = self.run_cli(reviewer=reviewer)
            self.assertEqual((run.code, run.client.messages), (0, []), run.err)
        run = self.run_cli()
        self.assertEqual(run.code, 0, run.err)
        self.assertEqual(len(run.client.sent()), 1)
        self.assertEqual([row["query_id"] for row in read_jsonl(self.output)], ["q-lease"])

    def test_a_decided_draft_needs_no_key(self):
        for name in ("queries.draft.jsonl", "negative_queries.draft.jsonl"):
            self.change_rows(name, lambda row: row.update(provenance=provenance(state="verified")))
        run = self.run_cli(key=None)
        self.assertEqual(run.code, 0, run.err)
        self.assertFalse(self.output.exists())

    def test_a_missing_key_is_refused(self):
        run = self.run_cli(key=None)
        self.assertEqual(run.code, 2)
        self.assertIn("SEEKY_DRAFT_API_KEY", run.err)

    def test_an_input_that_does_not_fit_is_refused_before_any_request(self):
        manifest_path = self.draft / "judgment-set.json"
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        cases = {
            "state": manifest | {"state": "frozen"},
            "split by family": {key: value for key, value in manifest.items() if key != "split_by"},
            "corpus hash": manifest | {"compatible_corpus_hashes": ["b" * 64]},
        }
        for words, changed in cases.items():
            with self.subTest(words):
                manifest_path.write_text(json.dumps(changed), encoding="utf-8")
                run = self.run_cli()
                self.assertEqual(run.code, 2)
                self.assertIn(words, run.err)
                self.assertEqual(run.client.messages, [])

    def test_malformed_input_is_one_line_and_no_crash(self):
        good = {path: path.read_bytes() for path in (self.draft / "queries.draft.jsonl",
                                                     self.draft / "qrels.draft.documents.jsonl",
                                                     self.corpus / "corpus.jsonl", self.lists)}
        for path, data in good.items():
            for broken in (b"{not json\n", b'{"_id": "q-x"}\n', b"[1]\n"):
                with self.subTest(path=path.name, broken=broken):
                    path.write_bytes(broken)
                    run = self.run_cli()
                    self.assertEqual(run.code, 2, run.err)
                    self.assertEqual(len(run.err.strip().splitlines()), 1, run.err)
                    self.assertEqual(run.client.messages, [])
            path.write_bytes(data)

    def test_a_question_without_a_target_is_refused(self):
        rows = [row for row in read_jsonl(self.draft / "qrels.draft.documents.jsonl")
                if row["query_id"] != "q-scan"]
        write_jsonl(self.draft / "qrels.draft.documents.jsonl", rows)
        run = self.run_cli()
        self.assertEqual(run.code, 2)
        self.assertIn("q-scan", run.err)


class BothToolsTests(unittest.TestCase):
    """Draft, log of the model, ``apply-review``, ``judgments validate --allow-draft``."""

    def test_the_log_is_applied_and_the_generator_takes_the_draft(self):
        root = Path(tempfile.mkdtemp(prefix="question-review-both-"))
        self.addCleanup(shutil.rmtree, root, True)
        corpus = read_jsonl(SMOKE / "corpus.jsonl")
        corpus_hash = json.loads((SMOKE / "manifest.json").read_text(encoding="utf-8"))["corpus_hash"]
        passages: dict[str, dict] = {}
        for row in read_jsonl(SMOKE / "passages.jsonl"):
            passages.setdefault(row["document_id"], row)
        targets = [row for row in corpus if row["metadata"]["file_class"] == "document"
                   and not row["metadata"]["duplicate_cluster_ids"]][:2]
        seed = "sdc-desk-v1-split-v1"
        draft = root / "bench" / "qrels" / "sdc" / "drafts" / "sdc-desk-v1"
        draft.mkdir(parents=True)
        manifest = {
            "schema_version": 1, "judgment_set_id": "sdc-desk-v1", "state": "draft", "split_seed": seed,
            "split_by": "family", "compatible_corpus_hashes": [corpus_hash],
            "query_counts": {"dev": 0, "test": 0}, "negative_query_counts": {"dev": 0, "test": 0},
            "query_file_sha256": {}, "file_sha256": {}, "test_pool_system_ids": [], "supersedes": None,
            "test_exposure": "unexposed",
        }
        (draft / "judgment-set.json").write_text(json.dumps(manifest), encoding="utf-8")
        queries, documents, judged = [], [], []
        for query_id, target, fields in (
            ("q-desk-1", targets[0], {"kind": "title", "category": "known_item", "text": "synthetic words",
                                      "language": "en-US", "language_slice": "en", "drafted_by": TOOL}),
            ("q-desk-2", targets[1], {"kind": "two_languages", "category": "cross_language",
                                      "text": "palavras sinteticas", "language": "pt-BR",
                                      "language_slice": "cross_lingual", "drafted_by": DRAFTER}),
        ):
            drafted_by = fields.pop("drafted_by")
            queries.append(fields | {"_id": query_id, "answer": "family", "target_languages": ["en"],
                                     "configuration": "default", "split": "dev", "filters": None,
                                     "provenance": provenance(drafted_by)})
            passage = passages[target["_id"]]
            common = {"judgment_set_id": "sdc-desk-v1", "query_id": query_id, "document_id": target["_id"],
                      "grade": 3}
            documents.append(common | {"document_text_sha256": target["metadata"]["text_sha256"],
                                       "evidence_passage_ids": [passage["_id"]], "subtopic_labels": [],
                                       "provenance": provenance(drafted_by)})
            judged.append(common | {"passage_id": passage["_id"], "passage_text_sha256": passage["text_sha256"],
                                    "grade": 1 if fields["kind"] in NAMED_KINDS else 3,
                                    "evidence_spans": [], "provenance": provenance(drafted_by)})
        negative = {"_id": "q-desk-none", "text": "passaporte vencido", "language": "pt-BR",
                    "kind": "no_answer", "reason": "subject_missing",
                    "split": generator.negative_split("q-desk-none", seed), "provenance": provenance()}
        write_jsonl(draft / "queries.draft.jsonl", queries)
        write_jsonl(draft / "qrels.draft.documents.jsonl", documents)
        write_jsonl(draft / "qrels.draft.passages.jsonl", judged)
        write_jsonl(draft / "negative_queries.draft.jsonl", [negative])
        write_jsonl(draft / "pools.draft.jsonl", [])
        lists = root / "lists.json"
        nearest = listed(targets[0]["metadata"]["relative_path"], "a part of its text")
        lists.write_text(json.dumps({"kind": "blind_lists", "queries": [
            {"id": "q-desk-none", "kind": "no_answer", "text": negative["text"], "files": [nearest]}]}),
            encoding="utf-8")
        log = root / "log.jsonl"
        client = FakeClient({"palavras sinteticas": [reply("reject", "another subject", target=False)]})
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"SEEKY_DRAFT_API_KEY": "sk-test"}), \
                mock.patch.object(cli, "OpenAICompatibleClient", lambda *a, **k: client), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            code = cli.main(["review-questions", "--draft", str(draft), "--corpus", str(SMOKE),
                             "--output", str(log), "--model", "endpoint-alias", "--reviewed-by", REVIEWER,
                             "--base-url", "https://example.invalid/v1", "--lists", str(lists)])
            self.assertEqual(code, 0, out.getvalue())
            applied = qrels_cli.main(["apply-review", "--corpus", str(SMOKE), "--set", str(draft),
                                      "--review", str(log), "--reviewer", REVIEWER])
        self.assertEqual(applied, 0)
        states = {row["_id"]: row["provenance"]["state"]
                  for name in ("queries.draft.jsonl", "negative_queries.draft.jsonl")
                  for row in read_jsonl(draft / name)}
        self.assertEqual(states, {"q-desk-1": "verified", "q-desk-2": "rejected", "q-desk-none": "verified"})
        summary = generator.validate_judgment_set(draft, SMOKE, allow_draft=True)
        self.assertEqual(summary["negative_queries"], 1)


if __name__ == "__main__":
    unittest.main()
