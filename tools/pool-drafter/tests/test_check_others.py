"""The pairs of files that are not synthetic: a rule drafts them, a model on this computer checks it.

``check-others`` and ``draft --others-checked`` (SPEC-0004 R24, 5.6). Fake models only; no network.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import re
import unittest
import urllib.request
from unittest import mock

# The modules, not their classes: an imported TestCase would run a second time.
import test_lists
import test_source_gate
from pool_drafter import __version__, cli, others
from pool_drafter.client import ClientError, Completion, FatalClientError

LOCAL = "http://127.0.0.1:8099/v1"
CHECKER = "llm:local-model@rev1"
KEY = "key-of-the-hosted-model"
CODE, CONCEPT = test_lists.QUERIES["q-code"][4], test_lists.QUERIES["q-concept"][4]


def cut(grade: int) -> str:
    """A reply that stops in the list of passages, as ``max_tokens`` cuts it."""

    return f'{{"grade": {grade}, "passages": [{{"passage_id": "x", "grade": 3'


class Checker:
    """The model on this computer: a grade for each (question, file), else 0."""

    def __init__(self, grades: dict | None = None, replies: list | None = None):
        self.grades = grades or {}
        self.replies = list(replies or [])  # texts or errors, before the grades
        self.messages: list[list[dict]] = []
        self.requests: list[dict] = []

    def complete(self, messages):
        self.messages.append(messages)
        payload = json.loads(messages[1]["content"])
        self.requests.append(payload)
        if self.replies:
            reply = self.replies.pop(0)
            if isinstance(reply, Exception):
                raise reply
        else:
            reply = cut(self.grades.get((payload["query"]["text"], payload["document"]["title"]), 0))
        return Completion(reply, None, {})

    def asked(self) -> list[tuple[str, str]]:
        return sorted((r["query"]["text"], r["document"]["title"]) for r in self.requests)


class CheckCase(test_lists.ListsCase):
    ANSWERS = {"q-code": ["doc-c", "doc-a"], "q-concept": ["doc-a", "doc-b"]}
    # doc-a and doc-b are not synthetic; doc-c is.
    OTHERS = [(CODE, "doc-a"), (CONCEPT, "doc-a"), (CONCEPT, "doc-b")]

    def setUp(self):
        super().setUp()
        self.answers = dict(self.ANSWERS)
        test_source_gate.set_source(self.corpus, "doc-a", "desk-public-v1")
        test_source_gate.set_source(self.corpus, "doc-b", "desk-repository-v1")
        self.checks = self.tmp / "checks"

    def lists(self) -> list[str]:
        return ["--lists", f"app={test_lists.lists_file(self.tmp, 'app.json', self.answers)}"]

    def check(self, model=None, *extra, url: str | None = LOCAL, judgment_set=None) -> int:
        """``check-others``; without a model the real client is used."""

        argv = ["check-others", "--judgment-set", str(judgment_set or self.set), "--corpus", str(self.corpus),
                "--output", str(self.checks), "--model", "local-alias", "--checked-by", CHECKER,
                *self.lists(), *extra]
        if url is not None:
            argv += ["--base-url", url]
        self.clients: list[tuple] = []

        def make(*args, **kwargs):
            self.clients.append((args, kwargs))
            return model

        environment = {"SEEKY_DRAFT_API_KEY": KEY, "SEEKY_DRAFT_BASE_URL": "http://hosted.invalid/v1"}
        client = mock.patch.object(cli, "OpenAICompatibleClient", make) if model else contextlib.nullcontext()
        stdout, stderr = io.StringIO(), io.StringIO()
        with mock.patch.dict(os.environ, environment), client, contextlib.redirect_stdout(stdout):
            with contextlib.redirect_stderr(stderr):
                code = cli.main(argv)
        self.stdout, self.stderr = stdout.getvalue(), stderr.getvalue()
        return code

    def draft(self, model, command: str = "draft", output=None) -> int:
        return self.tool(command, *self.lists(), "--others-checked", str(self.checks), model=model, output=output)

    def answered(self) -> int:
        path = self.checks / "checks.jsonl"
        return len(test_lists.read_jsonl(path)) if path.exists() else 0

    def assert_no_results(self) -> None:
        self.assertFalse((self.checks / "rejects.jsonl").exists())
        self.assertFalse((self.checks / "check-summary.json").exists())


class CheckOthersTests(CheckCase):
    def test_check_others_asks_only_about_files_of_other_sources(self):
        model = Checker()
        self.assertEqual(self.check(model), 0, self.stderr)
        self.assertEqual(model.asked(), self.OTHERS)
        brief = cli.load_brief(cli.DEFAULT_BRIEF).text
        self.assertEqual({messages[0]["content"] for messages in model.messages}, {brief})
        [(_, options)] = self.clients
        self.assertEqual((options["max_tokens"], options["disable_reasoning"]), (16, True))
        self.assertEqual((self.checks / "rejects.jsonl").read_bytes(), b"")
        for text in (CODE, CONCEPT, "pano de algodao"):
            self.assertNotIn(text, self.stdout + self.stderr)

    def test_check_others_refuses_an_address_that_is_not_this_computer(self):
        model = Checker()
        for url in (
            "http://192.168.1.20:8099/v1",
            "https://models.example.com/v1",
            "http://localhost.example.com/v1",
            "http://127.0.0.1.example.com:8099/v1",
            "http://[::1]example.com/v1",
            None,  # SEEKY_DRAFT_BASE_URL names a hosted model
        ):
            with self.subTest(url=url):
                self.assertEqual(self.check(model, url=url), 2, self.stderr)
                self.assertEqual((self.clients, model.requests), ([], []))
                self.assertIn("this computer", self.stderr)
                self.assertNotRegex(self.stderr, "example|192|hosted.invalid")
                self.assertFalse(self.checks.exists())
        for url in ("http://localhost:8099/v1", "http://[::1]:8099/v1", "http://127.8.9.1/v1"):
            with self.subTest(url=url):
                self.assertEqual(self.check(Checker(), url=url), 0, self.stderr)

    def test_check_others_asks_a_hosted_model_only_with_all_sources(self):
        model = Checker()
        self.assertEqual(self.check(model, url=None), 2)
        self.assertEqual(model.requests, [])
        self.assertEqual(self.check(model, "--all-sources", url=None), 0, self.stderr)
        self.assertEqual(model.asked(), self.OTHERS)
        [(arguments, options)] = self.clients
        self.assertEqual(arguments, ("http://hosted.invalid/v1", "local-alias", KEY))
        self.assertFalse(options.get("disable_reasoning") or options.get("direct"))
        self.assertGreater(options["max_tokens"], 1000)
        self.assertIn("--all-sources", self.stderr)
        self.assertNotIn(KEY, self.stdout + self.stderr)

    def test_the_grade_of_the_file_is_read_and_not_that_of_a_passage(self):
        passage = {"passage_id": "x", "grade": 3}
        for reply, grade in (
            (cut(2), 2),
            (json.dumps({"passages": [passage], "grade": 0}), 0),
            (json.dumps({"passages": [passage]}), None),
            (json.dumps({"grade": True}), None),
            ("[]", None),
        ):
            with self.subTest(reply=reply):
                self.assertEqual(others.grade_of(reply), grade)

    def test_check_others_never_sends_the_key(self):
        sent = []

        def capture(_opener, request, data=None, timeout=None):
            sent.append(request)
            reply = {"choices": [{"message": {"content": cut(0)}}]}
            return io.BytesIO(json.dumps(reply).encode())

        with mock.patch.object(urllib.request.OpenerDirector, "open", capture):
            self.assertEqual(self.check(), 0, self.stderr)
        self.assertEqual(len(sent), 3)
        for request in sent:
            self.assertEqual(request.get_header("Authorization"), "Bearer local")
            self.assertNotIn(KEY, repr(request.header_items()) + request.data.decode())
        written = "".join(path.read_text(encoding="utf-8") for path in self.checks.iterdir())
        self.assertNotIn(KEY, written + self.stdout + self.stderr)

    def test_check_others_does_not_go_through_a_proxy(self):
        addresses = []

        def connect(address, *args, **kwargs):
            addresses.append(address)
            raise OSError("no network in a test")

        proxy = {"http_proxy": "http://192.0.2.1:3128", "no_proxy": ""}
        with mock.patch.dict(os.environ, proxy), mock.patch("socket.create_connection", connect):
            with mock.patch("time.sleep"):
                self.assertEqual(self.check(), 3, self.stderr)
        self.assertEqual(set(addresses), {("127.0.0.1", 8099)})

    def test_check_others_refuses_a_question_about_a_file_of_another_source(self):
        path = self.set / "qrels.draft.documents.jsonl"
        test_lists.write_jsonl(path, [test_lists.qrel("q-code", "doc-c"), test_lists.qrel("q-concept", "doc-b")])
        model = Checker()
        self.assertEqual(self.check(model), 2, self.stderr)
        self.assertEqual(model.requests, [])
        self.assertIn("q-concept", self.stderr)
        self.assertNotRegex(self.stderr, "q-code|doc-b|chain")
        self.assertFalse(self.checks.exists())
        # A grade 0 makes no target, and a synthetic target is fine.
        zero = test_lists.qrel("q-concept", "doc-b") | {"grade": 0}
        test_lists.write_jsonl(path, [test_lists.qrel("q-code", "doc-c"), zero])
        self.assertEqual(self.check(model), 0, self.stderr)

    def test_a_reply_that_is_cut_after_the_grade_is_enough(self):
        model = Checker(replies=[cut(1), cut(1), cut(1)])
        self.assertEqual(self.check(model), 0, self.stderr)
        self.assertEqual(len(model.requests), 3)
        self.assertEqual({row["grade"] for row in test_lists.read_jsonl(self.checks / "checks.jsonl")}, {1})

        # No grade, or a number that is none: asked once more, with the correction.
        self.checks = self.tmp / "again"
        model = Checker(replies=['{"gra', cut(0), '{"grade": 10', cut(0), "", cut(0)])
        self.assertEqual(self.check(model), 0, self.stderr)
        self.assertEqual(len(model.requests), 6)
        self.assertEqual([len(messages) for messages in model.messages[:2]], [2, 4])
        self.assertIn("Invalid reply", model.messages[1][3]["content"])

    def test_a_check_that_misses_replies_writes_no_rejects(self):
        for name, replies in (("no grade", ['{"gra', "{}"]), ("no answer", [ClientError("HTTP 500")])):
            with self.subTest(name):
                self.checks = self.tmp / name
                model = Checker({(CONCEPT, "doc-b"): 3}, replies=replies)
                self.assertEqual(self.check(model), 3, self.stderr)
                self.assert_no_results()
                self.assertEqual(self.answered(), 2)

    def test_a_check_goes_on_where_it_stopped(self):
        model = Checker(replies=[cut(0), FatalClientError("HTTP 401")])
        self.assertEqual(self.check(model), 2, self.stderr)
        self.assert_no_results()
        self.assertEqual(self.answered(), 1)
        model = Checker()
        self.assertEqual(self.check(model), 0, self.stderr)
        self.assertEqual(len(model.requests), 2)

        # The answers hold when the set gets another ID, renames a question, and loses one.
        other = test_lists.make_set(self.tmp, "other")
        manifest = json.loads((other / "judgment-set.json").read_text(encoding="utf-8"))
        manifest["judgment_set_id"] = "sdc-desk-v2"
        (other / "judgment-set.json").write_text(json.dumps(manifest), encoding="utf-8")
        rows = test_lists.read_jsonl(other / "queries.draft.jsonl")
        rows = [row | {"_id": "q-v2"} if row["_id"] == "q-concept" else row for row in rows if row["_id"] != "q-code"]
        test_lists.write_jsonl(other / "queries.draft.jsonl", rows)
        self.answers = {"q-v2": self.ANSWERS["q-concept"]}
        model = Checker()
        with mock.patch.dict(test_lists.QUERIES, {"q-v2": test_lists.QUERIES["q-concept"]}):
            self.assertEqual(self.check(model, judgment_set=other), 0, self.stderr)
        self.assertEqual(model.requests, [])

    def test_check_others_takes_the_first_questions_of_each_kind_and_split(self):
        path = self.set / "queries.draft.jsonl"
        rows = test_lists.read_jsonl(path)
        second = test_lists.query_row("q-code") | {"_id": "q-code-2", "text": "unknown"}
        test_lists.write_jsonl(path, [*rows, second])
        self.answers["q-code-2"] = ["doc-a"]
        model = Checker()
        self.assertEqual(self.check(model, "--questions", "1"), 0, self.stderr)
        self.assertEqual(model.asked(), self.OTHERS)
        model = Checker()
        self.assertEqual(self.check(model), 0, self.stderr)
        self.assertEqual(model.asked(), [("unknown", "doc-a")])


class DraftWithCheckedZerosTests(CheckCase):
    make_family_set = test_source_gate.DraftKeepsJudgmentsTests.make_family_set
    VERIFIED = {"drafted_by": "human:a", "state": "verified", "verified_by": ["human:a"], "adjudicated_by": None}

    def add_copy(self) -> None:
        """``doc-a2``, a copy of ``doc-a``, found for ``q-concept``."""

        for name, key in (("corpus.jsonl", "_id"), ("passages.jsonl", "document_id")):
            rows = test_lists.read_jsonl(self.corpus / name)
            [row] = [dict(row) for row in rows if row[key] == "doc-a"]
            if key == "_id":
                row |= {"_id": "doc-a2", "title": "doc-a2"}
                row["metadata"] = row["metadata"] | {"relative_path": "files/documents/copy.txt"}
            else:
                row |= {"_id": "doc-a2:p:00001", "document_id": "doc-a2"}
            test_lists.write_jsonl(self.corpus / name, [*rows, row])
        copy = test_lists.listed("doc-a") | {"folder": "C:\\bench\\corpus\\files\\documents", "path": "copy.txt"}
        self.answers["q-concept"] = [*self.answers["q-concept"], copy]

    def test_draft_writes_the_zeros_that_were_checked(self):
        self.add_copy()
        self.make_family_set(self.VERIFIED)
        checker = Checker()
        self.assertEqual(self.check(checker), 0, self.stderr)
        # One request for the two copies.
        self.assertEqual(checker.asked(), self.OTHERS)

        hosted = test_lists.FakeModel()
        self.assertEqual(self.draft(hosted), 0, self.stderr)
        self.assertEqual([r["document"]["title"] for r in hosted.requests], ["doc-c"])
        rows = test_lists.read_jsonl(self.tmp / "out" / "qrels.draft.documents.jsonl")
        ruled = {(row["query_id"], row["document_id"]): row for row in rows if row["document_id"] != "doc-c"}
        self.assertEqual(
            sorted(ruled),
            [("q-code", "doc-a"), ("q-concept", "doc-a"), ("q-concept", "doc-a2"), ("q-concept", "doc-b")],
        )
        config = {row["provenance"].pop("tool_config_sha256") for row in ruled.values()}
        self.assertEqual(len(config), 1)
        self.assertRegex(config.pop(), "^[0-9a-f]{64}$")
        for row in ruled.values():
            self.assertEqual((row["grade"], row["evidence_passage_ids"], row["subtopic_labels"]), (0, [], []))
            self.assertEqual(
                row["provenance"],
                {"adjudicated_by": None, "drafted_by": f"tool:pool-drafter@{__version__}", "state": "verified",
                 "verified_by": [CHECKER]},
            )
        passages = test_lists.read_jsonl(self.tmp / "out" / "qrels.draft.passages.jsonl")
        self.assertEqual([row for row in passages if row["document_id"] != "doc-c"], [])
        summary = json.loads((self.tmp / "out" / "draft-summary.json").read_text(encoding="utf-8"))
        self.assertEqual((summary["rule_judged_pairs"], summary["checked_by"]), (4, [CHECKER]))
        self.assertEqual((summary["drafted_pairs"], summary["complete"]), (5, True))

    def assert_refused(self, *words: str) -> None:
        for command in ("draft", "emit"):
            with self.subTest(command=command):
                hosted = test_lists.FakeModel()
                self.assertEqual(self.draft(hosted, command), 2, self.stderr)
                self.assertEqual(hosted.requests, [])
                for word in words:
                    self.assertIn(word, self.stderr)
                self.assertFalse((self.tmp / "out").exists())

    def test_draft_refuses_pairs_that_were_not_checked(self):
        self.assert_refused("3 pair(s)", "q-code, q-concept", "run check-others")
        self.assertEqual(self.check(Checker()), 0, self.stderr)
        # An answer is one question text and one file text.
        path = self.set / "queries.draft.jsonl"
        rows = test_lists.read_jsonl(path)
        test_lists.write_jsonl(path, [row | {"text": "new"} if row["_id"] == "q-code" else row for row in rows])
        lists = test_lists.lists_file(self.tmp, "app.json", self.answers)
        data = json.loads(lists.read_text(encoding="utf-8"))
        data["queries"][0]["text"] = "new"
        lists.write_text(json.dumps(data), encoding="utf-8")
        with mock.patch.object(self, "lists", lambda: ["--lists", f"app={lists}"]):
            self.assert_refused("1 pair(s)", "q-code", "run check-others")

    def test_draft_refuses_pairs_with_a_grade_that_breaks_the_rule(self):
        for grade in (1, 2, 3):
            with self.subTest(grade=grade):
                self.checks = self.tmp / f"checks-{grade}"
                self.assertEqual(self.check(Checker({(CONCEPT, "doc-b"): grade})), 0, self.stderr)
                self.assert_refused("1 pair(s)", "q-concept", "leave the set")
                self.assertNotIn("q-code", self.stderr)

    def test_a_second_draft_run_keeps_the_checked_zeros(self):
        self.make_family_set(self.VERIFIED)
        self.assertEqual(self.check(Checker()), 0, self.stderr)
        self.assertEqual(self.draft(test_lists.FakeModel()), 0, self.stderr)
        out = self.tmp / "out"
        before = test_source_gate.contents(out)
        hosted = test_lists.FakeModel()
        self.assertEqual(self.draft(hosted), 0, self.stderr)
        self.assertEqual(hosted.requests, [])
        self.assertEqual(test_source_gate.contents(out), before)

        # A mark of a reviewer on such a row is a review, which a run must not undo.
        path = out / "qrels.draft.documents.jsonl"
        rows = test_lists.read_jsonl(path)
        row = next(row for row in rows if row["document_id"] == "doc-a")
        row["provenance"]["disputed_by"] = ["human:b"]
        test_lists.write_jsonl(path, rows)
        self.assertEqual(self.draft(hosted), 2, self.stderr)
        self.assertIn("another --output", self.stderr)

    def test_a_hosted_review_reads_no_file_of_another_source(self):
        self.assertEqual(self.check(Checker()), 0, self.stderr)
        self.assertEqual(self.draft(test_lists.FakeModel()), 0, self.stderr)
        hosted = test_lists.FakeModel()
        code = self.tool(
            "review", *self.lists(), "--pool", str(self.tmp / "out"), "--reviewed-by", test_lists.REVIEWER,
            "--model", "alias", model=hosted, output=self.tmp / "log.jsonl",
        )
        self.assertEqual(code, 0, self.stderr)
        sent = [d["document_id"] for request in hosted.requests for d in request["documents"]]
        self.assertEqual(sent, ["doc-c"])
        self.assertIsNone(re.search("pano de algodao|lubricant", "".join(hosted.raw)))


if __name__ == "__main__":
    unittest.main()
