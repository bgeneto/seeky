"""One whole pass of a pool over a desk draft, with fake replies and no network.

lists -> pool -> judge -> emit -> review -> apply-review -> add-pool -> publish
"""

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
TOOLS = TOOL_ROOT.parent
for folder in (TOOL_ROOT, TOOLS / "qrels-drafter", TOOLS / "sdc-generator", TOOLS / "sdc-generator" / "tests"):
    sys.path.insert(0, str(folder))

# The draft of a whole set and its corpus, as the generator's tests make them.
import test_desk_judgments as desk  # noqa: E402
from pool_drafter import cli  # noqa: E402
from pool_drafter.client import Completion  # noqa: E402
from pool_drafter.review import load_review_prompt  # noqa: E402
from qrels_drafter.cli import main as qrels_main  # noqa: E402
from sdc_generator.add_pool import add_pool  # noqa: E402
from sdc_generator.judgments import freeze_split, publish, validate_judgment_set  # noqa: E402

SYSTEMS = ("app", "app-meaning", "app-text")
JUDGE = "llm:test-judge@rev1"
CHECKER = "llm:local-model@rev1"
FIRST = "llm:test-reviewer@2026-12-26"
SECOND = "llm:third-checker@2026-12-26"
MARKER = "Troque a anilha da bomba."
# Two copies of one long file, and a file without text.
LONG_A, LONG_B, PICTURE = "zz-long-a", "zz-long-b", "zz-picture"
MARKED = 201  # the number of the passage with the marker


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def set_source(root: Path, document_id: str, source_set: str) -> None:
    """Put a file in another source set, and say so in the manifest of the corpus."""

    documents = desk._rows(root / "corpus.jsonl")
    for row in documents:
        if row["_id"] == document_id:
            row["metadata"]["source_set_id"] = source_set
    desk._jsonl(root / "corpus.jsonl", documents)
    manifest = desk._json(root / "manifest.json")
    manifest["sidecars"]["corpus.jsonl"] = digest((root / "corpus.jsonl").read_bytes())
    desk._write_json(root / "manifest.json", manifest)


def add_files(root: Path) -> None:
    """Add the three files to a generated corpus, and say so in its manifest."""

    documents = desk._rows(root / "corpus.jsonl")
    passages = desk._rows(root / "passages.jsonl")
    long = [f"Registro {number} da caldeira: pressao estavel e valvula fechada." for number in range(300)]
    long[MARKED - 1] = MARKER
    for document_id, content, format_, texts in (
        (LONG_A, "long", "txt", long),
        (LONG_B, "long", "txt", long),
        (PICTURE, "picture", "picture", []),
    ):
        text = "\n\n".join(texts)
        metadata = documents[0]["metadata"] | {
            "content_sha256": digest(content.encode()),
            "text_sha256": digest(text.encode()),
            "format": format_,
            "relative_path": f"files/documents/zz/{document_id}.{'png' if format_ == 'picture' else 'txt'}",
            "duplicate_cluster_ids": [],
            "version_group_id": None,
            "version_number": None,
        }
        documents.append({"_id": document_id, "title": document_id, "text": text, "metadata": metadata})
        offset = 0
        for number, body in enumerate(texts, 1):
            passages.append(
                passages[0]
                | {"_id": f"{document_id}:p:{number:05d}", "document_id": document_id, "start_utf8": offset,
                   "text": body, "text_sha256": digest(body.encode())}
            )
            offset += len(body.encode()) + 2
    manifest = desk._json(root / "manifest.json")
    for name, rows in (("corpus.jsonl", documents), ("passages.jsonl", passages)):
        desk._jsonl(root / name, rows)
        manifest["sidecars"][name] = digest((root / name).read_bytes())
    desk._write_json(root / "manifest.json", manifest)


class Model:
    """The judge grades the marked passage; a reviewer answers per question."""

    def __init__(self, fix: str | None = None):
        self.fix = fix  # the question whose long file it raises to grade 3
        self.requests: list[dict] = []
        self.systems: list[str] = []

    def complete(self, messages):
        payload = json.loads(messages[1]["content"])
        self.systems.append(messages[0]["content"])
        self.requests.append(payload)
        if "documents" not in payload:
            found = [p["id"] for p in payload["document"]["passages"] if MARKER in p["text"]]
            reply = {"grade": 2 if found else 0, "subtopic_labels": [], "reason": "r",
                     "passages": [{"passage_id": pid, "grade": 2} for pid in found]}
        else:
            query_id = payload["query"]["query_id"]
            checks = dict.fromkeys(("plausible", "category_fit", "language_fit", "answerable", "unique_target"), True)
            reply = {"query_id": query_id, "verdict": "accept", "query_checks": checks | {"near_duplicate_of": None},
                     "document_grades": [], "passage_grades": [], "missing_documents": [], "proposed_query": None,
                     "notes": "read all"}
            if query_id == self.fix:
                passage = f"{LONG_A}:p:{MARKED:05d}"
                reply["verdict"] = "fix_grades"
                reply["document_grades"] = [
                    {"document_id": LONG_A, "draft_grade": 2, "grade": 3, "evidence_passage_ids": [passage],
                     "subtopic_labels": [], "reason": "r"}
                ]
                reply["passage_grades"] = [{"passage_id": passage, "draft_grade": 2, "grade": 3, "reason": "r"}]
        return Completion(json.dumps(reply), "fp", {})


class Checker:
    """The model on this computer: a grade for each question, and a reply that is cut."""

    def __init__(self, grades: dict[str, int] | None = None):
        self.grades = grades or {}
        self.titles: list[str] = []

    def complete(self, messages):
        payload = json.loads(messages[1]["content"])
        self.titles.append(payload["document"]["title"])
        return Completion(f'{{"grade": {self.grades.get(payload["query"]["text"], 0)}, "passages": [', None, {})


class ChainTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tmp = Path(directory.name)
        self.corpus_root = self.tmp / "corpus"
        desk.build_mini(self.corpus_root)
        add_files(self.corpus_root)
        self.corpus = desk._Corpus(self.corpus_root)
        # The known targets of the draft are files of the generator.
        for document_id in (LONG_A, LONG_B):
            del self.corpus.passages[document_id]
        self.draft = desk._Draft(self.corpus)
        self.set = self.draft.write(self.tmp / "set")
        freeze_split(self.set, self.corpus_root)
        self.pool = self.tmp / "pool"

    def run_tool(self, main, argv: list[str], model=None, expected: int = 0) -> None:
        stdout, stderr = io.StringIO(), io.StringIO()
        environment = {"SEEKY_DRAFT_API_KEY": "test-key", "SEEKY_DRAFT_BASE_URL": "http://unused.invalid/v1"}
        with mock.patch.dict(os.environ, environment), mock.patch.object(
            cli, "OpenAICompatibleClient", lambda *a, **k: model
        ), contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = main(argv)
        self.assertEqual(code, expected, stderr.getvalue())

    def listed(self, document_id: str, *hits: tuple[int, str]) -> dict:
        root, below = self.corpus.documents[document_id]["metadata"]["relative_path"].split("/", 1)
        return {"folder": f"C:/index/{root}", "path": below, "title": document_id, "extension": "txt",
                "hits": [{"start": start, "end": start + 1, "page": None, "snippet": text} for start, text in hits]}

    def lists(self, answers: dict[str, list[list[dict]]]) -> list[str]:
        """``--lists`` for the three systems; ``answers`` has one list per system."""

        queries = {row["_id"]: row for row in self.draft.queries}
        arguments = []
        for number, system in enumerate(SYSTEMS):
            value = {"schema_version": 1, "kind": "blind_lists", "depth": 20,
                     "queries": [{"id": query_id, "kind": queries[query_id]["kind"], "text": queries[query_id]["text"],
                                  "files": per_system[number]} for query_id, per_system in answers.items()]}
            path = self.tmp / f"{system}.json"
            path.write_text(json.dumps(value), encoding="utf-8")
            arguments += ["--lists", f"{system}={path}"]
        return arguments

    def known_target(self, query: dict) -> str:
        return next(row["document_id"] for row in self.draft.documents if row["query_id"] == query["_id"])

    def pool_rows(self, document_id: str) -> dict[str, dict]:
        return {row["query_id"]: row for row in desk._rows(self.pool / "qrels.draft.documents.jsonl")
                if row["document_id"] == document_id}

    def choose(self) -> tuple[dict, dict, list[str]]:
        """A question of each split, and the arguments that pool them from three lists."""

        dev = self.draft.query("conceptual", "dev")
        test = self.draft.query("code", "test")
        marker_start = sum(len(p.encode()) + 2 for p in (
            f"Registro {n} da caldeira: pressao estavel e valvula fechada." for n in range(MARKED - 1)))
        # The first copy has no hit of its own: the hit is in the second.
        arguments = self.lists({
            dev["_id"]: [
                [self.listed(self.known_target(dev)), self.listed(LONG_B, (marker_start, MARKER))],
                [self.listed(LONG_A)],
                [self.listed(PICTURE)],
            ],
            test["_id"]: [
                [self.listed(self.known_target(test)), self.listed(LONG_A)],
                [self.listed(self.known_target(test))],
                [self.listed(PICTURE)],
            ],
        })
        return dev, test, ["--judgment-set", str(self.set), "--split", "all", "--corpus", str(self.corpus_root), *arguments]

    def test_a_pool_goes_from_the_lists_to_the_published_set(self):
        # SPEC-0004-R24, R31; ADR-0026.
        dev, test, chosen = self.choose()
        judge = Model()
        self.run_tool(cli.main, self.draft_argv(chosen, self.pool), judge)
        # One request for the two copies of each question, one for the picture.
        self.assertEqual(sorted(request["document"]["title"] for request in judge.requests),
                         [LONG_A, LONG_A, PICTURE, PICTURE])
        self.assertEqual({r["document"].get("excerpt") for r in judge.requests if r["document"]["title"] == LONG_A},
                         {True})
        self.assertEqual(self.pool_rows(LONG_B)[dev["_id"]]["grade"], 2)
        manifest = desk._json(self.pool / "judgment-set.json")
        self.assertEqual((manifest["judgment_set_id"], manifest["state"]), ("sdc-desk-v1", "draft"))
        self.assertNotIn("split_by", manifest)
        self.assertEqual([row["_id"] for row in desk._rows(self.pool / "queries.draft.jsonl")],
                         sorted([dev["_id"], test["_id"]]))

        prompt = load_review_prompt(cli.DEFAULT_REVIEW_PROMPT)
        # A second model checks what the first reviewer changed.
        for reviewer, model in ((FIRST, Model(fix=dev["_id"])), (SECOND, Model())):
            log = self.tmp / f"{reviewer.split(':')[1].split('@')[0]}.jsonl"
            self.run_tool(cli.main, ["review", *chosen, "--pool", str(self.pool), "--output", str(log),
                                     "--reviewed-by", reviewer, "--model", "alias"], model)
            sent = [d["document_id"] for request in model.requests for d in request["documents"]]
            self.assertNotIn(LONG_B, sent)
            self.assertEqual({request["prompt_version"] for request in model.requests}, {"v2"})
            self.assertEqual(set(model.systems), {prompt.text})
            self.run_tool(qrels_main, ["apply-review", "--corpus", str(self.corpus_root), "--set", str(self.pool),
                                       "--review", str(log), "--reviewer", reviewer])
            if reviewer == FIRST:
                changed = self.pool_rows(LONG_B)[dev["_id"]]
                self.assertEqual((changed["grade"], changed["provenance"]["drafted_by"]), (3, FIRST))
                self.assertEqual(changed["provenance"]["llm_prompt_sha256"], prompt.sha256)
                self.assertEqual(changed["provenance"], self.pool_rows(LONG_A)[dev["_id"]]["provenance"])

        summary = add_pool(self.set, self.pool, self.corpus_root)
        self.assertEqual(summary["document_judgments_added"], 5)
        published = self.tmp / "published"
        publish(self.set, published, self.corpus_root)
        validate_judgment_set(published, self.corpus_root)

        rows = {(row["query_id"], row["document_id"]): row
                for split in desk.SPLITS for row in desk._rows(published / f"qrels.{split}.documents.jsonl")}
        first, second = rows[dev["_id"], LONG_A], rows[dev["_id"], LONG_B]
        self.assertEqual((first["grade"], second["grade"]), (3, 3))
        self.assertEqual(first["provenance"], second["provenance"])
        self.assertEqual(first["provenance"]["verified_by"], [SECOND])
        self.assertEqual(first["evidence_passage_ids"], [f"{LONG_A}:p:{MARKED:05d}"])
        self.assertEqual(second["evidence_passage_ids"], [f"{LONG_B}:p:{MARKED:05d}"])
        for query in (dev, test):
            picture = rows[query["_id"], PICTURE]
            self.assertEqual((picture["grade"], picture["evidence_passage_ids"]), (0, []))
        self.assertNotIn((test["_id"], LONG_B), rows)
        grades = {row["passage_id"]: row["grade"] for row in desk._rows(published / "qrels.dev.passages.jsonl")
                  if row["query_id"] == dev["_id"] and row["document_id"] in (LONG_A, LONG_B)}
        self.assertEqual(grades, {f"{LONG_A}:p:{MARKED:05d}": 3, f"{LONG_B}:p:{MARKED:05d}": 3})

    def draft_argv(self, chosen: list[str], output: Path) -> list[str]:
        return ["draft", *chosen, "--output", str(output), "--new-set-id", "sdc-desk-v1", "--drafted-by", JUDGE,
                "--model", "alias", "--workers", "1"]

    def check_others(self, chosen: list[str], model: Checker) -> Path:
        checks = self.tmp / "checks"
        self.run_tool(cli.main, ["check-others", *chosen, "--output", str(checks), "--model", "local-alias",
                                 "--checked-by", CHECKER, "--base-url", "http://127.0.0.1:1/v1"], model)
        return checks

    def test_a_pool_with_checked_zeros_is_published(self):
        # SPEC-0004-R20, R24.
        set_source(self.corpus_root, PICTURE, "desk-public-v1")
        dev, test, chosen = self.choose()
        checker = Checker()
        checks = self.check_others(chosen, checker)
        self.assertEqual(checker.titles, [PICTURE, PICTURE])
        judge = Model()
        self.run_tool(cli.main, [*self.draft_argv(chosen, self.pool), "--others-checked", str(checks)], judge)
        self.assertEqual(sorted(request["document"]["title"] for request in judge.requests), [LONG_A, LONG_A])

        reviewer = Model()
        log = self.tmp / "log.jsonl"
        self.run_tool(cli.main, ["review", *chosen, "--pool", str(self.pool), "--output", str(log),
                                 "--reviewed-by", FIRST, "--model", "alias"], reviewer)
        self.assertNotIn(PICTURE, [d["document_id"] for request in reviewer.requests for d in request["documents"]])
        self.run_tool(qrels_main, ["apply-review", "--corpus", str(self.corpus_root), "--set", str(self.pool),
                                   "--review", str(log), "--reviewer", FIRST])
        summary = add_pool(self.set, self.pool, self.corpus_root)
        self.assertEqual(summary["document_judgments_added"], 5)
        published = self.tmp / "published"
        publish(self.set, published, self.corpus_root)
        validate_judgment_set(published, self.corpus_root)
        for query in (dev, test):
            [row] = [row for row in desk._rows(published / f"qrels.{query['split']}.documents.jsonl")
                     if (row["query_id"], row["document_id"]) == (query["_id"], PICTURE)]
            self.assertEqual((row["grade"], row["provenance"]["verified_by"]), (0, [CHECKER]))
            self.assertTrue(row["provenance"]["drafted_by"].startswith("tool:pool-drafter@"))

    def test_a_question_that_a_file_of_another_source_satisfies_leaves_the_set(self):
        # SPEC-0004-R24, 5.6: grade 2 takes the question out, grade 1 agrees with the rule.
        set_source(self.corpus_root, PICTURE, "desk-public-v1")
        dev, test, chosen = self.choose()
        checks = self.check_others(chosen, Checker({dev["text"]: 2, test["text"]: 1}))
        [row] = desk._rows(checks / "rejects.jsonl")
        self.assertEqual((row["query_id"], row["verdict"]), (dev["_id"], "reject"))
        self.assertEqual(row["notes"], "a file of another source satisfies it")
        summary = desk._json(checks / "check-summary.json")
        self.assertEqual(summary["pairs"], 2)
        self.assertEqual(summary["grade_counts"], {
            "code": {"0": 0, "1": 1, "2": 0, "3": 0}, "conceptual": {"0": 0, "1": 0, "2": 1, "3": 0}})
        self.assertEqual(summary["questions_checked"], {"code": {"test": 1}, "conceptual": {"dev": 1}})
        self.assertEqual(summary["questions_rejected"], {"conceptual": {"dev": 1}})
        self.assertEqual((summary["checked_by"], summary["model"]), (CHECKER, "local-alias"))
        self.assertEqual(summary["brief"]["llm_prompt_sha256"], cli.load_brief(cli.DEFAULT_BRIEF).sha256)

        # A question of the draft is verified already: the rejection is a disagreement (SPEC-0004 5.5).
        unsplit = self.draft.write(self.tmp / "open")
        self.run_tool(qrels_main, ["apply-review", "--corpus", str(self.corpus_root), "--set", str(unsplit),
                                   "--review", str(checks / "rejects.jsonl"), "--reviewer", CHECKER])
        marked = {row["_id"]: row["provenance"] for row in desk._rows(unsplit / "queries.draft.jsonl")}
        self.assertEqual(marked[dev["_id"]]["disputed_by"], [CHECKER])
        self.assertNotIn("disputed_by", marked[test["_id"]])

    def test_only_a_desk_draft_set_judges_one_copy_for_all(self):
        _, _, chosen = self.choose()
        manifest = self.set / "judgment-set.json"
        # The pool must not be written over the set that it is a pool of.
        before = manifest.read_bytes()
        self.run_tool(cli.main, self.draft_argv(chosen, self.set), Model(), expected=2)
        self.assertEqual(manifest.read_bytes(), before)

        value = desk._json(manifest)
        del value["split_by"]
        desk._write_json(manifest, value)
        judge = Model()
        self.run_tool(cli.main, self.draft_argv(chosen, self.pool), judge)
        self.assertIn(LONG_B, [request["document"]["title"] for request in judge.requests])
        self.assertFalse((self.pool / "judgment-set.json").exists())
        self.assertFalse((self.pool / "queries.draft.jsonl").exists())


if __name__ == "__main__":
    unittest.main()
