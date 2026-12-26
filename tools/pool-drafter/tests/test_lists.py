"""Hermetic tests: lists of ``seeky-bench blind`` as runs, and a draft as the set."""

from __future__ import annotations

import contextlib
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
sys.path.insert(0, str(REPO_ROOT / "tools" / "sdc-generator"))

from pool_drafter import cli, draft  # noqa: E402
from pool_drafter.client import Completion  # noqa: E402
from pool_drafter.review import (  # noqa: E402
    DraftDocument,
    DraftPassage,
    DraftQuery,
    ReviewDocument,
    ReviewLimits,
    build_evidence,
)
from sdc_generator import judgments as generator  # noqa: E402

HASH = "d" * 64
DRAFTER = "llm:test-model@rev1"
REVIEWER = "llm:other-model@2026-12-26"
LONG = "doc-long"
LONG_PASSAGES = 6700

# id: (path below files/, format, passage texts)
FILES = {
    "doc-a": ("documents/notas/a.txt", "txt", ["Envolva o pao em pano de algodao."]),
    "doc-b": ("documents/b.md", "md", ["Wipe the chain before adding lubricant."]),
    "doc-c": ("code/tool/c.py", "code", ["def shrink(photo): pass"]),
    "doc-pic": ("documents/fotos/d.png", "picture", []),
    LONG: (
        "documents/longo.txt",
        "txt",
        [f"Registro {number} da caldeira: pressao estavel e valvula fechada." for number in range(LONG_PASSAGES)],
    ),
}

# id: (kind, category, language slice, split, text)
QUERIES = {
    "q-code": ("code", "code_search", "en", "dev", "make photos smaller"),
    "q-concept": ("conceptual", "conceptual", "pt", "dev", "manter a comida fresca"),
    "q-name": ("name", "filename_partial", "en", "dev", "longo"),
    "q-two": ("two_languages", "cross_language", "cross_lingual", "test", "grease a bike"),
}


def sha(text: str) -> str:
    return draft.hashlib.sha256(text.encode("utf-8")).hexdigest()


def write_jsonl(path: Path, rows: list[dict]) -> None:
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


def read_jsonl(path: Path) -> list[dict]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def make_corpus(root: Path) -> Path:
    corpus = root / "corpus"
    corpus.mkdir()
    (corpus / "manifest.json").write_text(json.dumps({"corpus_id": "sdc-test", "corpus_hash": HASH}), encoding="utf-8")
    documents, passages = [], []
    for document_id, (path, format_, texts) in FILES.items():
        full = "\n\n".join(texts)
        documents.append(
            {"_id": document_id, "title": document_id, "text": full,
             "metadata": {"text_sha256": sha(full), "format": format_, "languages": ["pt-BR"],
                          "relative_path": f"files/{path}", "source_set_id": "synthetic-office-v1"}}
        )
        offset = 0
        for index, text in enumerate(texts, 1):
            passages.append(
                {"_id": f"{document_id}:p:{index:05d}", "document_id": document_id, "start_utf8": offset,
                 "text": text, "text_sha256": sha(text)}
            )
            offset += len(text.encode("utf-8")) + 2
    write_jsonl(corpus / "corpus.jsonl", documents)
    write_jsonl(corpus / "passages.jsonl", passages)
    return corpus


def query_row(query_id: str) -> dict:
    kind, category, language_slice, split, text = QUERIES[query_id]
    return {"_id": query_id, "text": text, "kind": kind, "category": category, "language": "en",
            "language_slice": language_slice, "target_languages": ["pt-BR"], "filters": None, "split": split}


def qrel(query_id: str, document_id: str) -> dict:
    return {"query_id": query_id, "document_id": document_id, "grade": 3,
            "provenance": {"state": "verified", "drafted_by": "llm:x@1"}}


def make_set(root: Path, name: str = "set", state: str = "draft", judged=()) -> Path:
    directory = root / name
    directory.mkdir()
    manifest = {"judgment_set_id": "sdc-desk-v1", "state": state, "compatible_corpus_hashes": [HASH],
                "test_pool_system_ids": ["app", "text"]}
    (directory / "judgment-set.json").write_text(json.dumps(manifest), encoding="utf-8")
    write_jsonl(directory / "queries.draft.jsonl", [query_row(query_id) for query_id in QUERIES])
    write_jsonl(directory / "qrels.draft.documents.jsonl", [qrel(*pair) for pair in judged])
    return directory


def listed(document_id: str, *hits: tuple[int, str]) -> dict:
    path = FILES[document_id][0]
    root, below = path.split("/", 1)
    hits = hits or ((0, (FILES[document_id][2] or [""])[0]),)
    return {"folder": f"C:\\bench\\corpus\\files\\{root}", "path": below, "title": "t", "extension": "txt",
            "hits": [{"start": start, "end": start + len(snippet), "page": None, "snippet": snippet}
                     for start, snippet in hits]}


def lists_file(root: Path, name: str, answers: dict[str, list], depth: int = 20, **changes) -> Path:
    document = {
        "schema_version": 1, "kind": "blind_lists", "depth": depth,
        "queries": [
            {"id": query_id, "kind": QUERIES.get(query_id, ("code",))[0],
             "text": QUERIES[query_id][4] if query_id in QUERIES else "unknown",
             "files": [listed(item) if isinstance(item, str) else item for item in files]}
            for query_id, files in answers.items()
        ],
    }
    document.update(changes)
    path = root / name
    path.write_text(json.dumps(document), encoding="utf-8")
    return path


class FakeModel:
    """Grades 2 on the passage that has ``needle``, else 0; accepts every review."""

    def __init__(self, needle: str | None = None):
        self.needle = needle
        self.requests: list[dict] = []
        self.raw: list[str] = []

    def complete(self, messages):
        payload = json.loads(messages[1]["content"])
        self.requests.append(payload)
        self.raw.append(messages[1]["content"])
        if "draft_document_grades" in payload:
            checks = dict.fromkeys(("plausible", "category_fit", "language_fit", "answerable", "unique_target"), True)
            content = {"query_id": payload["query"]["query_id"], "verdict": "accept",
                       "query_checks": checks | {"near_duplicate_of": None}, "document_grades": [],
                       "passage_grades": [], "missing_documents": [], "proposed_query": None, "notes": "read all"}
        else:
            found = [p["id"] for p in payload["document"]["passages"] if self.needle and self.needle in p["text"]]
            content = {"grade": 2 if found else 0, "subtopic_labels": [], "reason": "r",
                       "passages": [{"passage_id": pid, "grade": 2} for pid in found[:1]]}
        return Completion(json.dumps(content), "fp", {})


class ListsCase(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tmp = Path(directory.name)
        self.corpus = make_corpus(self.tmp)
        self.set = make_set(self.tmp)

    def tool(self, command: str, *extra, model=None, judgment_set=None, output=None) -> int:
        argv = [command, "--judgment-set", str(judgment_set or self.set), "--corpus", str(self.corpus),
                "--output", str(output or self.tmp / "out"), *extra]
        if command in ("draft", "emit"):
            argv += ["--new-set-id", "sdc-desk-v1", "--drafted-by", DRAFTER, "--model", "alias"]
        stdout, stderr = io.StringIO(), io.StringIO()
        environment = {"SEEKY_DRAFT_API_KEY": "test-key", "SEEKY_DRAFT_BASE_URL": "http://unused.invalid/v1"}
        with mock.patch.dict(os.environ, environment), mock.patch.object(
            cli, "OpenAICompatibleClient", lambda *a, **k: model
        ), contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = cli.main(argv)
        self.stdout, self.stderr = stdout.getvalue(), stderr.getvalue()
        return code

    def pooled(self, output: Path) -> list[tuple[str, str]]:
        return [(row["query_id"], row["document_id"]) for row in read_jsonl(output / "pools.draft.jsonl")]


class PoolFromListsTests(ListsCase):
    ANSWERS = {
        "app": {"q-code": ["doc-c", "doc-a"], "q-concept": ["doc-a", "doc-pic", "doc-b"]},
        "text": {"q-code": ["doc-a"], "q-concept": ["doc-b", "doc-a"]},
    }

    def arguments(self) -> list[str]:
        out = []
        for system, answers in self.ANSWERS.items():
            out += ["--lists", f"{system}={lists_file(self.tmp, system + '.json', answers)}"]
        return out

    def test_lists_give_the_pool_rows_that_equal_runs_give(self):
        runs = []
        for system, answers in self.ANSWERS.items():
            path = self.tmp / f"{system}.trec"
            path.write_text(
                "".join(f"{query} Q0 {document} {rank} 1.0 {system}\n"
                        for query, files in answers.items() for rank, document in enumerate(files, 1)),
                encoding="utf-8",
            )
            runs += ["--run", f"{system}={path}"]
        self.assertEqual(self.tool("emit", "--partial", "--depth", "2", *runs, output=self.tmp / "runs"), 3, self.stderr)
        self.assertEqual(self.tool("emit", "--partial", "--depth", "2", *self.arguments(), output=self.tmp / "lists"), 3, self.stderr)
        rows = read_jsonl(self.tmp / "lists" / "pools.draft.jsonl")
        self.assertEqual(rows, read_jsonl(self.tmp / "runs" / "pools.draft.jsonl"))
        self.assertEqual(len(rows), 7)  # doc-b is third for q-concept in "app"
        for row in rows:
            self.assertEqual(set(row), generator.POOL_KEYS)

    def test_a_run_id_names_the_lists_and_lists_stand_beside_runs(self):
        lists = lists_file(self.tmp, "l.json", {"q-code": ["doc-c"]})
        run = self.tmp / "r.trec"
        run.write_text("q-code Q0 doc-a 1 1.0 tag\n", encoding="utf-8")
        self.assertEqual(self.tool("emit", "--partial", "--lists", f"app:first={lists}", "--run", f"text={run}"), 3, self.stderr)
        rows = read_jsonl(self.tmp / "out" / "pools.draft.jsonl")
        self.assertEqual({(row["system_id"], row["run_id"]) for row in rows}, {("app", "first"), ("text", "tag")})

    def test_an_unknown_file_query_or_text_is_refused(self):
        stranger = listed("doc-a")
        stranger["path"] = "secret-name.txt"
        cases = {
            "a file the corpus does not have": {"q-code": [stranger]},
            "the set does not have": {"q-other": ["doc-a"]},
            "twice": {"q-code": ["doc-a", "doc-a"]},
        }
        for expected, answers in cases.items():
            with self.subTest(expected):
                path = lists_file(self.tmp, "bad.json", answers)
                self.assertEqual(self.tool("plan", "--lists", f"app={path}"), 2)
                self.assertIn(expected, self.stderr)
                self.assertNotIn("secret-name", self.stderr)
        for expected, changes in {
            "another text": {"queries": [{"id": "q-code", "kind": "code", "text": "changed", "files": []}]},
            "not a file of lists": {"kind": "blind_key"},
            "malformed": {"queries": [{"id": "q-code"}]},
        }.items():
            with self.subTest(expected):
                path = lists_file(self.tmp, "bad.json", {}, **changes)
                self.assertEqual(self.tool("plan", "--lists", f"app={path}"), 2)
                self.assertIn(expected, self.stderr)
        for content in ("{", "[]", '{"schema_version": 1, "kind": "blind_lists", "depth": 20, "queries": [1]}'):
            with self.subTest(content=content):
                (self.tmp / "bad.json").write_text(content, encoding="utf-8")
                self.assertEqual(self.tool("plan", "--lists", f"app={self.tmp / 'bad.json'}"), 2)

    def test_lists_shorter_than_the_pool_are_refused(self):
        path = lists_file(self.tmp, "short.json", {"q-code": ["doc-a"]}, depth=10)
        self.assertEqual(self.tool("plan", "--lists", f"app={path}"), 2)
        self.assertIn("10 files", self.stderr)
        self.assertEqual(self.tool("plan", "--lists", f"app={path}", "--depth", "10"), 0, self.stderr)


class DraftSetTests(ListsCase):
    ANSWERS = {
        "q-code": ["doc-c"], "q-concept": ["doc-a", "doc-b"], "q-name": [LONG], "q-two": ["doc-b"],
    }

    def lists(self, system: str = "app") -> list[str]:
        return ["--lists", f"{system}={lists_file(self.tmp, system + '.json', self.ANSWERS)}"]

    def queries(self, *extra) -> list[str]:
        self.assertEqual(self.tool("emit", "--partial", *self.lists(), *extra), 3, self.stderr)
        return sorted({query for query, _ in self.pooled(self.tmp / "out")})

    def test_a_draft_set_and_a_frozen_split_work_as_the_set(self):
        self.assertEqual(self.queries(), ["q-code", "q-concept", "q-name"])
        self.assertEqual(self.queries("--split", "test"), ["q-two"])
        self.set = make_set(self.tmp, "frozen-split", state="split_frozen")
        self.assertEqual(self.queries("--split", "all"), ["q-code", "q-concept", "q-name", "q-two"])

    def test_only_the_kinds_with_a_pool_enter_it(self):
        self.assertEqual(
            self.queries("--split", "all", "--kinds", "conceptual,two_languages,code"),
            ["q-code", "q-concept", "q-two"],
        )

    def test_a_judged_pair_of_the_draft_is_not_drafted(self):
        self.set = make_set(self.tmp, "judged", judged=[("q-concept", "doc-a")])
        self.assertEqual(self.tool("plan", *self.lists()), 0, self.stderr)
        summary = json.loads(self.stdout)
        self.assertEqual((summary["already_judged_pairs"], summary["pairs_to_draft"]), (1, 3))

    def test_the_test_split_takes_only_the_declared_systems(self):
        for split in ("test", "all"):
            with self.subTest(split):
                self.assertEqual(self.tool("plan", "--split", split, *self.lists("other")), 2)
                self.assertIn("predeclared panel", self.stderr)

    def test_a_published_set_reads_the_split_and_accepts_lists_of_both(self):
        published = self.tmp / "published"
        published.mkdir()
        (published / "judgment-set.json").write_text(
            json.dumps({"judgment_set_id": "s", "state": "frozen", "compatible_corpus_hashes": [HASH],
                        "test_pool_system_ids": []}),
            encoding="utf-8",
        )
        for split in ("dev", "test"):
            rows = [query_row(q) for q in QUERIES if QUERIES[q][3] == split]
            write_jsonl(published / f"queries.{split}.jsonl", rows)
            write_jsonl(published / f"qrels.{split}.documents.jsonl", [])
        self.assertEqual(self.tool("plan", *self.lists(), judgment_set=published), 0, self.stderr)
        self.assertEqual(json.loads(self.stdout)["queries_with_targets"], 3)


class LongAndEmptyFileTests(ListsCase):
    HIT = "Registro 4000 da caldeira: pressao estavel"

    def long_lists(self, *hits: str, name: str = "long.json") -> list[str]:
        entry = listed(LONG, *[(0, hit) for hit in hits])
        return ["--lists", f"app={lists_file(self.tmp, name, {'q-concept': [entry]})}"]

    def test_a_long_file_is_sent_as_the_passages_of_its_hits(self):
        model = FakeModel(needle="Registro 4000 ")
        self.assertEqual(self.tool("draft", *self.long_lists(self.HIT), model=model), 0, self.stderr)
        passages = model.requests[0]["document"]["passages"]
        self.assertEqual([p["id"] for p in passages], [f"{LONG}:p:{n:05d}" for n in (4000, 4001, 4002)])
        self.assertLess(len(model.raw[0]), 5000)
        [row] = read_jsonl(self.tmp / "out" / "qrels.draft.documents.jsonl")
        self.assertEqual(row["evidence_passage_ids"], [f"{LONG}:p:04001"])
        [passage] = read_jsonl(self.tmp / "out" / "qrels.draft.passages.jsonl")
        self.assertEqual(passage["passage_text_sha256"], sha(FILES[LONG][2][4000]))

    def test_many_hits_and_a_long_file_without_hits_stay_below_the_limit_of_a_file(self):
        hits = [f"Registro {n} da caldeira" for n in range(0, LONG_PASSAGES, 30)]
        model = FakeModel()
        self.assertEqual(self.tool("draft", *self.long_lists(*hits), model=model), 0, self.stderr)
        sent = model.requests[0]["document"]["passages"]
        self.assertLessEqual(sum(len(p["text"]) for p in sent), 8000)
        self.assertGreater(sum(len(p["text"]) for p in sent), 7900)
        run = self.tmp / "r.trec"
        run.write_text(f"q-code Q0 {LONG} 1 1.0 tag\n", encoding="utf-8")
        model = FakeModel()
        arguments = ["--run", f"text={run}", *self.long_lists(self.HIT, name="other.json")]
        self.assertEqual(self.tool("draft", *arguments, model=model, output=self.tmp / "b"), 0, self.stderr)
        code = next(r for r in model.requests if r["query"]["category"] == "code_search")
        sent = code["document"]["passages"]
        self.assertEqual(sent[0]["id"], f"{LONG}:p:00001")
        self.assertLessEqual(sum(len(p["text"]) for p in sent), 8000)

    def test_the_limit_of_a_file_can_be_set(self):
        model = FakeModel()
        self.assertEqual(self.tool("draft", *self.long_lists(self.HIT), "--file-chars", "20", model=model), 0)
        sent = model.requests[0]["document"]["passages"]
        self.assertEqual(sent, [{"id": f"{LONG}:p:04001", "text": "Registro 4000 da cal"}])
        with self.assertRaises(SystemExit) as refused:
            self.tool("plan", *self.long_lists(self.HIT), "--file-chars", "0")
        self.assertEqual(refused.exception.code, 2)

    def test_only_a_file_that_is_sent_in_part_is_marked_as_an_excerpt(self):
        model = FakeModel()
        entries = [listed(LONG, (0, self.HIT)), "doc-a"]
        lists = ["--lists", f"app={lists_file(self.tmp, 'e.json', {'q-concept': entries})}"]
        self.assertEqual(self.tool("draft", *lists, model=model), 0, self.stderr)
        sent = {r["document"]["id"]: r["document"] for r in model.requests}
        self.assertIs(sent[LONG]["excerpt"], True)
        self.assertNotIn("excerpt", sent["doc-a"])

    def test_another_excerpt_is_asked_again(self):
        model = FakeModel()
        self.assertEqual(self.tool("draft", *self.long_lists(self.HIT), model=model), 0, self.stderr)
        self.assertEqual(self.tool("draft", *self.long_lists(self.HIT), model=model), 0, self.stderr)
        self.assertEqual(len(model.requests), 1)
        self.assertEqual(self.tool("draft", *self.long_lists("Registro 9 da caldeira: pressao"), model=model), 0)
        self.assertEqual(len(model.requests), 2)

    def test_a_file_without_text_goes_to_the_model_and_takes_grade_0_only(self):
        lists = ["--lists", f"app={lists_file(self.tmp, 'p.json', {'q-code': ['doc-pic']})}"]
        replies = [2, 0]
        requests = []

        class Stubborn:
            def complete(self, messages):
                requests.append(messages)
                content = {"grade": replies.pop(0), "passages": [], "subtopic_labels": [], "reason": "r"}
                return Completion(json.dumps(content), "fp", {})

        self.assertEqual(self.tool("draft", *lists, model=Stubborn()), 0, self.stderr)
        self.assertEqual(json.loads(requests[0][1]["content"])["document"]["passages"], [])
        self.assertIn("the document has no text: the grade is 0", requests[1][-1]["content"])
        [row] = read_jsonl(self.tmp / "out" / "qrels.draft.documents.jsonl")
        self.assertEqual((row["grade"], row["evidence_passage_ids"]), (0, []))
        self.assertEqual(row["provenance"]["drafted_by"], DRAFTER)
        self.assertEqual(read_jsonl(self.tmp / "out" / "qrels.draft.passages.jsonl"), [])


class ReviewLimitTests(unittest.TestCase):
    FILES = 60

    def evidence(self, hits, limits=ReviewLimits(), passage_count=100, passage_size=100):
        documents, drafted, cited = {}, [], []
        for number in range(self.FILES):
            document_id = f"doc-{number:02d}"
            passages = tuple(
                (f"{document_id}:p:{index:02d}", f"{index:02d} " + "x" * (passage_size - 3))
                for index in range(passage_count)
            )
            text = "\n\n".join(body for _, body in passages)
            documents[document_id] = ReviewDocument(document_id, "title", text, {}, passages)
            drafted.append(DraftDocument("q", document_id, 2, (passages[7][0],), (), DRAFTER))
            cited.append(DraftPassage("q", document_id, passages[7][0], 2))
        return build_evidence(
            query={"_id": "q", "text": "t", "filters": None},
            draft=DraftQuery("q", tuple(drafted), tuple(cited)),
            documents=documents,
            corpus_ids=frozenset(documents),
            set_id="s",
            base_set_id="s",
            split="dev",
            limits=limits,
            hits=hits,
        )

    def test_no_file_of_a_pool_is_left_out_and_each_takes_its_share(self):
        # Two passages fit the share as text, but not with the rest of the entry.
        evidence = self.evidence({}, passage_count=10, passage_size=1300)
        payload = json.loads(evidence.message)
        self.assertEqual(payload["documents_omitted_by_size"], [])
        self.assertEqual(len(payload["documents"]), self.FILES)
        sizes = [len(json.dumps(entry, ensure_ascii=False)) for entry in payload["documents"]]
        self.assertLessEqual(max(sizes), 160_000 // self.FILES)
        self.assertGreater(min(sizes), 1200)
        for entry in payload["documents"]:
            self.assertIn(f"{entry['document_id']}:p:07", [p["passage_id"] for p in entry["passages"]])
        self.assertFalse(evidence.truncated)

    def test_over_the_share_the_start_of_the_text_goes_before_a_passage(self):
        payload = json.loads(self.evidence({}, passage_count=12).message)
        for entry in payload["documents"]:
            self.assertEqual((entry["text"], entry["text_truncated"]), ("", True))
            self.assertEqual(len(entry["passages"]), 12)

    def test_without_lists_the_files_that_do_not_fit_are_named(self):
        payload = json.loads(self.evidence(None).message)
        self.assertTrue(payload["documents_omitted_by_size"])

    def test_a_request_far_too_small_still_has_every_file_and_its_cited_passage(self):
        payload = json.loads(self.evidence({}, ReviewLimits(evidence_chars=100)).message)
        self.assertEqual(len(payload["documents"]), self.FILES)
        for entry in payload["documents"]:
            self.assertEqual([p["passage_id"] for p in entry["passages"]], [f"{entry['document_id']}:p:07"])


class ReviewDraftSetTests(ListsCase):
    def test_review_takes_the_draft_set_the_kinds_and_the_lists(self):
        hit = "Registro 4000 da caldeira: pressao estavel"
        answers = {"q-code": ["doc-pic"], "q-concept": [listed(LONG, (0, hit))], "q-name": ["doc-a"],
                   "q-two": ["doc-b"]}
        lists = ["--split", "all", "--lists", f"app={lists_file(self.tmp, 'r.json', answers)}"]
        self.assertEqual(self.tool("draft", *lists, model=FakeModel(needle="Registro 4000 ")), 0, self.stderr)

        def review(model, *extra):
            argv = ["review", "--judgment-set", str(self.set), "--pool", str(self.tmp / "out"), "--corpus",
                    str(self.corpus), "--output", str(self.tmp / "log.jsonl"), "--model", "alias",
                    "--reviewed-by", REVIEWER, "--cache", str(self.tmp / f"cache{len(extra)}.jsonl"), *extra]
            stderr = io.StringIO()
            environment = {"SEEKY_DRAFT_API_KEY": "test-key", "SEEKY_DRAFT_BASE_URL": "http://unused.invalid/v1"}
            with mock.patch.dict(os.environ, environment), mock.patch.object(
                cli, "OpenAICompatibleClient", lambda *a, **k: model
            ), contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(stderr):
                code = cli.main(argv)
            self.assertEqual(code, 0, stderr.getvalue())
            return {r["query"]["query_id"]: r for r in model.requests}

        seen = review(FakeModel(), *lists, "--kinds", "conceptual,two_languages,code")
        self.assertEqual(sorted(seen), ["q-code", "q-concept", "q-two"])
        [document] = seen["q-concept"]["documents"]
        self.assertEqual([p["passage_id"] for p in document["passages"]], [f"{LONG}:p:{n:05d}" for n in (4000, 4001, 4002)])
        self.assertEqual(seen["q-concept"]["documents_omitted_by_size"], [])
        self.assertEqual(seen["q-code"]["documents"][0]["passages"], [])
        self.assertEqual(sorted(review(FakeModel(), "--split", "dev")), ["q-code", "q-concept", "q-name"])


if __name__ == "__main__":
    unittest.main()
