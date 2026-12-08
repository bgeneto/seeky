"""Language and copy audit of the sdc-xlang-dev-v1 draft queries.

Development tooling for one plan; never shipped. `qrels-drafter audit` is
bound to `sdc-v1`, so this runs the same two checks through its library:

1. the query is in its declared language (`language.detect_language` with
   word sets built from the corpus; a city name alone carries no language);
2. the query copies no grade-3 document (`semantic.copies_a_judged_target`:
   no 8-token shingle and no 5-token verbatim span).

Exits nonzero if any query fails.

Usage, from the repository root:
    PYTHONPATH=tools/qrels-drafter python docs/plans/2026-12-08-sdc-xlang-dev-set/audit_draft.py \
        --set bench/qrels/sdc/drafts/sdc-xlang-dev-v1 --corpus bench/corpora/sdc/sdc-s
"""

from __future__ import annotations

import argparse
import collections
import json
import sys
from pathlib import Path

from qrels_drafter.corpus import Corpus
from qrels_drafter.language import build_lexicons, detect_language
from qrels_drafter.semantic import copies_a_judged_target

DECLARED = {"pt-BR": "pt", "en-US": "en"}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--set", type=Path, required=True)
    parser.add_argument("--corpus", type=Path, required=True)
    args = parser.parse_args(argv)

    corpus = Corpus.load(args.corpus)
    lexicons = build_lexicons(corpus)
    grades: dict[str, dict[str, int]] = collections.defaultdict(dict)
    with (args.set / "qrels.draft.documents.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            row = json.loads(line)
            grades[row["query_id"]][row["document_id"]] = row["grade"]

    failures = 0
    total = 0
    with (args.set / "queries.draft.jsonl").open(encoding="utf-8") as handle:
        for line in handle:
            query = json.loads(line)
            total += 1
            expected = DECLARED[query["language"]]
            detected = detect_language(query["text"], lexicons)
            copied = copies_a_judged_target(query["text"], grades[query["_id"]], corpus)
            if detected != expected or copied:
                failures += 1
                print(f"FAIL {query['_id']} expected={expected} detected={detected} "
                      f"copied={copied} text={query['text']!r}")
    print(json.dumps({"queries": total, "failures": failures}))
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
