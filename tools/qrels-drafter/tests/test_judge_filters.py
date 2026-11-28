"""C1 (first sdc-v1 H6 review): mixed_semantic_metadata grades honor every filter.

The judge used to grade a distractor 1 when only its extension matched, so a
document outside the date range or folder could become relevant; and it left
unjudged other documents that pass every filter and share the query's title
head. Both cases are built on documents of the committed smoke corpus.
"""

from __future__ import annotations

import unittest

import support
from qrels_drafter.corpus import Corpus
from qrels_drafter.judge import DocJudgment, Judge, PassageJudgment, apply_metadata_filters, passes_filters
from qrels_drafter.templates import Draft


def _draft(corpus: Corpus, anchor_id: str, extension: str, year: int, head: str) -> Draft:
    anchor = corpus.documents[anchor_id]
    filters = {
        "extensions": [extension],
        "modified_after": f"{year:04d}-01-01T00:00:00Z",
        "modified_before": f"{year + 1:04d}-01-01T00:00:00Z",
        "folder_prefix": f"files/documents/{anchor.folder}/",
    }
    return Draft(
        category="mixed_semantic_metadata",
        language=anchor.language,
        target_languages=(anchor.language,),
        language_slice="pt" if anchor.lang == "pt" else "other",
        configuration="default",
        text=f"{head} {extension}",
        filters=filters,
        anchor_id=anchor_id,
        origin="tool",
        variant="metadata-0",
        literal=head,
    )


class JudgeFilters(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.corpus = Corpus.load(support.CORPUS)
        cls.judge = Judge(cls.corpus)

    def grades(self, draft: Draft) -> dict[str, int]:
        return {row.document_id: row.grade for row in self.judge.template(draft)}

    def test_document_outside_the_date_range_is_never_relevant(self):
        # doc-contracts-pt-00091 shares folder, format, and title head with the
        # 2021 anchor but was modified in 2019.
        # Force it in as a distractor: the extension matches, the date does not.
        draft = _draft(self.corpus, "doc-contracts-pt-00106", "html", 2021, "Aditivo ao Contrato de Manutenção")
        judge = Judge(self.corpus)
        out_of_range = self.corpus.documents["doc-contracts-pt-00091"]
        judge._distractors = lambda *args, **kwargs: [out_of_range]
        grades = {row.document_id: row.grade for row in judge.template(draft)}
        self.assertIn("doc-contracts-pt-00091", grades)
        self.assertEqual(grades["doc-contracts-pt-00106"], 3)
        for document_id, grade in grades.items():
            if grade >= 1:
                self.assertTrue(
                    passes_filters(self.corpus.documents[document_id], draft.filters), document_id
                )
        self.assertLess(grades.get("doc-contracts-pt-00091", 0), 1)

    def test_every_filter_passing_document_with_the_head_is_a_target(self):
        # Two distinct 2023 Markdown notes share the head "Τεχνικό Σημείωμα".
        draft = _draft(self.corpus, "doc-notes-el-00030", "md", 2023, "Τεχνικό Σημείωμα")
        grades = self.grades(draft)
        self.assertEqual(grades.get("doc-notes-el-00030"), 3)
        self.assertEqual(grades.get("doc-notes-el-00060"), 3)

    def test_targets_cite_body_evidence_not_a_heading(self):
        draft = _draft(self.corpus, "doc-notes-el-00030", "md", 2023, "Τεχνικό Σημείωμα")
        for row in self.judge.template(draft):
            if row.grade < 3:
                continue
            for passage_id in row.evidence_passage_ids:
                passage = next(p for p in self.corpus.passages(row.document_id) if p.id == passage_id)
                self.assertNotEqual(passage.kind, "heading", passage_id)

    def test_filter_violating_duplicate_and_superseded_version_are_downgraded(self):
        # doc-version-01-v1 is superseded by v2; both are 2021 .docx files in
        # contratos/. A .md filter makes both violate; a .docx filter keeps v2
        # at 3 and moves the superseded v1 to 2.
        def rows():
            return [
                DocJudgment(
                    document_id=doc,
                    grade=3,
                    evidence_passage_ids=[f"{doc}:p:x"],
                    passages=[PassageJudgment(passage_id=f"{doc}:p:x", grade=3)],
                )
                for doc in ("doc-version-01-v1", "doc-version-01-v2")
            ]

        docx = {"extensions": ["docx"], "folder_prefix": "files/documents/contratos/"}
        grades = {row.document_id: row for row in apply_metadata_filters(self.corpus, rows(), docx)}
        self.assertEqual(grades["doc-version-01-v2"].grade, 3)
        self.assertEqual(grades["doc-version-01-v1"].grade, 2)
        self.assertEqual(grades["doc-version-01-v1"].passages[0].grade, 2)
        markdown = {"extensions": ["md"]}
        for row in apply_metadata_filters(self.corpus, rows(), markdown):
            self.assertEqual(row.grade, 0, row.document_id)
            self.assertEqual(row.evidence_passage_ids, [], row.document_id)
            self.assertEqual(row.passages[0].grade, 0, row.document_id)


if __name__ == "__main__":
    unittest.main()
