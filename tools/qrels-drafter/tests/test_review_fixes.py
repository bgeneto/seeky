"""WP-1.4 review fixes: duplicates, literals, ambiguity, needles, evidence.

Each test is a property of the drafted fixture, so a regression in any category
fails without hard-coding one query.
"""

from __future__ import annotations

import unittest

import support
from qrels_drafter.corpus import Corpus, tokenize
from qrels_drafter.jsonio import read_jsonl


class ReviewFixes(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = support.draft_fixture()
        cls.corpus = Corpus.load(support.CORPUS)
        cls.queries = read_jsonl(cls.directory / "queries.draft.jsonl")
        cls.documents = read_jsonl(cls.directory / "qrels.draft.documents.jsonl")
        cls.passages = read_jsonl(cls.directory / "qrels.draft.passages.jsonl")
        cls.by_query: dict[str, list[dict]] = {}
        for row in cls.documents:
            cls.by_query.setdefault(row["query_id"], []).append(row)
        cls.pass_by_query: dict[str, list[dict]] = {}
        for row in cls.passages:
            cls.pass_by_query.setdefault(row["query_id"], []).append(row)

    def test_duplicate_siblings_carry_the_same_grade(self):
        for query in self.queries:
            judged = {row["document_id"]: row["grade"] for row in self.by_query[query["_id"]]}
            for document_id, grade in judged.items():
                if grade <= 0:
                    continue
                for cluster_id in self.corpus.documents[document_id].duplicate_cluster_ids:
                    for member in self.corpus.clusters[cluster_id].member_document_ids:
                        if member in judged:
                            self.assertEqual(judged[member], grade, f"{query['_id']} {member}")

    def test_grade_zero_never_contains_the_query_literal(self):
        for query in self.queries:
            text = query["text"].casefold()
            for row in self.by_query[query["_id"]]:
                if row["grade"] != 0:
                    continue
                document = self.corpus.documents[row["document_id"]]
                if query["category"] == "code_search":
                    between = text.split(" ", 2)
                    literal = between[2] if len(between) == 3 else ""
                elif query["category"] == "needle_in_haystack":
                    literal = text.removeprefix("find ").strip()
                elif query["category"] == "exact_identifier":
                    literal = query["text"].split()[-1]
                else:
                    literal = ""
                if literal and literal in document.text.casefold():
                    self.fail(f"{query['_id']}: grade-0 {document.id} contains {literal!r}")

    def test_filename_and_head_targets_are_unambiguous(self):
        for query in self.queries:
            if query["category"] == "filename_partial":
                fragment = query["text"].rsplit(".", 1)[0].casefold()
                target = next(row["document_id"] for row in self.by_query[query["_id"]] if row["grade"] == 3)
                allowed = {target, *(member for member, _ in self.corpus.related(target))}
                for document in self.corpus.documents.values():
                    if document.id in allowed:
                        continue
                    self.assertNotIn(fragment, document.basename.casefold(), query["_id"])

    def test_every_document_holding_the_needle_or_code_phrase_is_a_target(self):
        # The SDC long reports share one sentence pool, so a needle can recur in
        # another report; every holder is then a grade-3 target (SPEC-0004 5.4).
        checked = 0
        for query in self.queries:
            if query["category"] == "needle_in_haystack":
                literal = query["text"].removeprefix("find ").strip()
            elif query["category"] == "code_search":
                # The code phrase is the query's last four word tokens.
                literal = " ".join(tokenize(query["text"])[-4:])
            else:
                continue
            hits = set(self.corpus.documents_with_phrase(literal))
            targets = {row["document_id"] for row in self.by_query[query["_id"]] if row["grade"] == 3}
            self.assertTrue(hits, f"{query['_id']}: no document holds {literal!r}")
            self.assertTrue(hits <= targets, f"{query['_id']}: {sorted(hits - targets)}")
            checked += 1
        self.assertGreater(checked, 0)

    def test_llm_evidence_is_content_not_a_heading(self):
        for query in self.queries:
            if not query["provenance"]["drafted_by"].startswith("llm:"):
                continue
            for row in self.pass_by_query.get(query["_id"], []):
                if row["grade"] <= 0:
                    continue
                passage = next(
                    item
                    for item in self.corpus.passages(row["document_id"])
                    if item.id == row["passage_id"]
                )
                self.assertNotEqual(passage.kind, "heading", query["_id"])
                self.assertIsNone(passage.boilerplate_family_id, query["_id"])


    @staticmethod
    def _passes(document, filters: dict) -> bool:
        return (
            document.fmt in filters.get("extensions", [document.fmt])
            and filters.get("modified_after", "") <= document.modified_at
            and document.modified_at < filters.get("modified_before", "￿")
            and document.path.startswith(filters.get("folder_prefix", ""))
        )

    def test_mixed_metadata_grades_respect_every_filter(self):
        # C1 (first sdc-v1 H6 review): grade-1 distractors were checked only
        # against the extension filter, and filter-passing documents whose
        # title matches the query head were left unjudged.
        checked = 0
        for query in self.queries:
            if query["category"] != "mixed_semantic_metadata":
                continue
            filters = query["filters"]
            judged = {row["document_id"]: row["grade"] for row in self.by_query[query["_id"]]}
            targets = [doc for doc, grade in judged.items() if grade == 3]
            self.assertTrue(targets, query["_id"])
            anchor = self.corpus.documents[min(targets)]
            head = query["text"].casefold()
            for document_id, grade in judged.items():
                document = self.corpus.documents[document_id]
                if grade >= 1:
                    self.assertTrue(self._passes(document, filters), f"{query['_id']} {document_id}")
            for document in self.corpus.documents.values():
                if document.file_class != "document" or not self._passes(document, filters):
                    continue
                title_head = document.title.split(" — ")[0].casefold()
                if title_head and head.startswith(title_head) and title_head == anchor.title.split(" — ")[0].casefold():
                    self.assertEqual(judged.get(document.id), 3, f"{query['_id']} {document.id}")
            checked += 1
        self.assertGreater(checked, 0)

    def test_known_item_targets_exactly_one_document_family(self):
        # C2: a known-item query must single out one document (and its
        # duplicates); a title shared by other documents is disambiguated with
        # the anchor's unique in-text reference.
        checked = 0
        for query in self.queries:
            if query["category"] != "known_item":
                continue
            targets = {row["document_id"] for row in self.by_query[query["_id"]] if row["grade"] == 3}
            self.assertTrue(targets, query["_id"])
            anchor = min(targets, key=lambda doc: (len(doc), doc))
            family = {anchor, *(member for member, _ in self.corpus.related(anchor))}
            self.assertTrue(targets <= family, f"{query['_id']}: {sorted(targets - family)}")
            text = query["text"].casefold()
            for document in self.corpus.documents.values():
                if document.id in family or document.file_class != "document":
                    continue
                if document.title.casefold() in text:
                    ref = [part.strip("()") for part in query["text"].split() if part.strip("()").count("-") == 2]
                    self.assertTrue(ref, f"{query['_id']}: shared title without a reference")
                    self.assertNotIn(ref[-1], document.text, f"{query['_id']} {document.id}")
            checked += 1
        self.assertGreater(checked, 0)


    def test_unique_needles_never_fall_back_to_a_shared_phrase(self):
        # C3: the smoke corpus repeats one needle across its long reports, so
        # with unique_needles a needle is either held by one report family or
        # not drafted at all; the default keeps the shared-phrase fallback.
        from qrels_drafter.templates import TemplateDrafter

        strict = TemplateDrafter(self.corpus, unique_needles=True)
        lenient = TemplateDrafter(self.corpus)
        reports = strict._docs("needle_in_haystack", "en")
        self.assertTrue(reports)
        shared_fallbacks = 0
        for doc in reports:
            for slot in range(3):
                draft = strict._make("needle_in_haystack", doc, "en", "en", 0, slot)
                if draft is not None:
                    holders = set(self.corpus.documents_with_phrase(draft.literal))
                    family = {doc.id, *(member for member, _ in self.corpus.related(doc.id))}
                    self.assertTrue(holders <= family, draft.literal)
                fallback = lenient._make("needle_in_haystack", doc, "en", "en", 0, slot)
                if fallback is not None and draft is None:
                    shared_fallbacks += 1
        self.assertGreater(shared_fallbacks, 0)


if __name__ == "__main__":
    unittest.main()
