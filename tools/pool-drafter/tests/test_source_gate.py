"""What may leave the machine: a hosted model reads synthetic files only (ADR-0028).

``draft``, ``review``, and ``adjudicate`` refuse other files before the first
request; ``emit`` never replaces a draft when a reply is missing. Fake models
only; no network.
"""

from __future__ import annotations

import json
import unittest

# The modules, not their classes: an imported TestCase would run a second time.
import test_adjudicate
import test_lists
import test_review
from pool_drafter import cli

FOREIGN = "desk-public-v1"  # a committed source set that is not synthetic
NOTE = "--all-sources: files that are not synthetic"


def set_source(corpus, document_id: str, source_set: str | None) -> None:
    path = corpus / "corpus.jsonl"
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
    for row in rows:
        if row["_id"] == document_id:
            if source_set is None:
                del row["metadata"]["source_set_id"]
            else:
                row["metadata"]["source_set_id"] = source_set
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


class DraftGateTests(test_lists.ListsCase):
    ANSWERS = {"q-code": ["doc-c"], "q-concept": ["doc-a", "doc-b"]}

    def lists(self) -> list[str]:
        return ["--lists", f"app={test_lists.lists_file(self.tmp, 'app.json', self.ANSWERS)}"]

    def assert_refused(self, *words: str) -> None:
        model = test_lists.FakeModel()
        self.assertEqual(self.tool("draft", *self.lists(), model=model), 2, self.stderr)
        self.assertEqual(model.requests, [])
        for word in words:
            self.assertIn(word, self.stderr)
        # No text, title, or path of a file.
        for secret in ("doc-a", "pano de algodao", "notas/a.txt"):
            self.assertNotIn(secret, self.stderr)
        self.assertFalse((self.tmp / "out").exists())

    def test_a_file_that_is_not_synthetic_stops_the_run_before_any_request(self):
        set_source(self.corpus, "doc-a", FOREIGN)
        set_source(self.corpus, "doc-c", "desk-repository-v1")
        self.assert_refused("2 of 3 documents", f"{FOREIGN}: 1", "desk-repository-v1: 1", "--all-sources")

    def test_an_unknown_or_missing_source_set_is_an_error(self):
        set_source(self.corpus, "doc-a", "no-such-set")
        self.assert_refused("unknown source set 'no-such-set'")
        set_source(self.corpus, "doc-a", None)
        self.assert_refused("unknown source set None")

    def test_all_sources_sends_them_and_says_so_once(self):
        set_source(self.corpus, "doc-a", FOREIGN)
        set_source(self.corpus, "doc-c", None)
        model = test_lists.FakeModel()
        self.assertEqual(self.tool("draft", *self.lists(), "--all-sources", model=model), 0, self.stderr)
        self.assertEqual(len(model.requests), 3)
        self.assertEqual(self.stderr.count(NOTE), 1)

    def test_synthetic_files_need_no_option_and_say_nothing(self):
        model = test_lists.FakeModel()
        self.assertEqual(self.tool("draft", *self.lists(), model=model), 0, self.stderr)
        self.assertNotIn(NOTE, self.stderr)

    def test_emit_refuses_to_replace_a_draft_when_replies_are_missing(self):
        brief = self.tmp / "brief.md"
        brief.write_text(cli_brief(), encoding="utf-8")
        chosen = [*self.lists(), "--brief", str(brief)]
        self.assertEqual(self.tool("draft", *chosen, model=test_lists.FakeModel()), 0, self.stderr)
        out = self.tmp / "out"
        before = {path.name: path.read_bytes() for path in out.iterdir()}

        # A new version of the brief is part of the key of every cached reply.
        brief.write_text(cli_brief().replace("You draft one", "You still draft one"), encoding="utf-8")
        self.assertNotEqual(brief.read_text(encoding="utf-8"), cli_brief())
        self.assertEqual(self.tool("emit", *chosen), 2, self.stderr)
        self.assertIn("3 of 3 replies are missing", self.stderr)
        self.assertEqual({path.name: path.read_bytes() for path in out.iterdir()}, before)
        # Nothing is created either.
        self.assertEqual(self.tool("emit", *chosen, output=self.tmp / "new"), 2, self.stderr)
        self.assertFalse((self.tmp / "new").exists())

        self.assertEqual(self.tool("emit", *chosen, "--partial"), 3, self.stderr)
        self.assertEqual((out / "qrels.draft.documents.jsonl").read_bytes(), b"")


def cli_brief() -> str:
    return cli.DEFAULT_BRIEF.read_text(encoding="utf-8")


class ReviewGateTests(test_review.ReviewFixture):
    args = test_review.CliTests.args
    run_cli = test_review.CliTests.run_cli
    output_path = test_review.CliTests.output_path

    def test_a_file_that_is_not_synthetic_stops_the_review_before_any_request(self):
        set_source(self.paths["corpus"], "doc-b", FOREIGN)
        client = test_review.FakeClient()
        code, out, err = self.run_cli(self.args(), client)
        self.assertEqual(code, 2, err)
        self.assertEqual(client.calls, [])
        self.assertIn(f"{FOREIGN}: 1", err)
        for secret in ("doc-b", "Invoice"):
            self.assertNotIn(secret, out + err)
        self.assertFalse(self.output_path().exists())

    def test_all_sources_reviews_them_and_says_so_once(self):
        set_source(self.paths["corpus"], "doc-b", FOREIGN)
        client = test_review.FakeClient()
        code, _, err = self.run_cli([*self.args(), "--all-sources"], client)
        self.assertEqual(code, 0, err)
        self.assertEqual(err.count(NOTE), 1)


class AdjudicationGateTests(test_adjudicate.AdjudicationFixture):
    args = test_adjudicate.CliTests.args
    run_cli = test_adjudicate.CliTests.run_cli
    output_path = test_adjudicate.CliTests.output_path

    def test_a_file_that_is_not_synthetic_stops_the_run_before_any_request(self):
        set_source(self.paths["corpus"], "doc-c", FOREIGN)
        client = test_adjudicate.FakeClient()
        code, _, err = self.run_cli(self.args(), client)
        self.assertEqual(code, 2, err)
        self.assertEqual(client.calls, [])
        self.assertIn(f"{FOREIGN}: 1", err)
        self.assertNotIn("doc-c", err)
        self.assertFalse(self.output_path().exists())

    def test_all_sources_adjudicates_them_and_says_so_once(self):
        set_source(self.paths["corpus"], "doc-c", FOREIGN)
        code, _, err = self.run_cli([*self.args(), "--all-sources"], test_adjudicate.FakeClient())
        self.assertEqual(code, 0, err)
        self.assertEqual(err.count(NOTE), 1)


if __name__ == "__main__":
    unittest.main()
