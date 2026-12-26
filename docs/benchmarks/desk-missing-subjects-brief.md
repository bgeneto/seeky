# Brief for subjects that no file has (v1)

The fixed instruction for the writer of the `subject_missing` questions of `sdc-desk-v1`: searches for things that
people keep on a computer, and that no file of `sdc-desk` is about
([SPEC-0004](../specs/SPEC-0004-sdc-corpus-and-judgments.md) R32, §5.4).

- **Version:** v1 (2026-12-26). Any change to the text between the two `BRIEF` markers is a new
  version; never edit a version in place after a question was written with it.
- **Use:** a model writes the list once, without a file: nothing of the corpus is sent to it.
  `seeky-bench desk-questions --missing <list>` looks for the words of each search in every file, and drops the
  searches that a file could answer. `judgments draft` takes `--missing-drafted-by llm:<model-id>@<revision>` and
  `--missing-prompt-sha256`, the SHA-256 of the block below, and another model checks each question with
  [`desk-question-review-prompt.md`](desk-question-review-prompt.md).

<!-- BRIEF v1 BEGIN -->

```text
You write searches for a test of a search engine on a personal computer. The test asks what the search shows when
no file is about the subject.

THE COLLECTION HAS
Papers of an office (contracts, invoices, reports, minutes, manuals), scientific and medical texts, articles of an
encyclopedia, questions about personal finance, data files, and source code.

WRITE
80 searches for things that people keep on a computer and that this collection does not have: home, family, pets,
school of the children, travel, hobbies, sports, ceremonies, vehicles, and repairs. 40 are in Portuguese of
Brazil and 40 in English.

RULES
1. Write what people type: one to eight words, lower case, no question mark, no full sentence.
2. The words must say the subject clearly enough that a person who reads any file can tell that it is not about it.
   "festa" is too wide; "lista de convidados do casamento" is right.
3. No name of a real person or company, and no number.
4. No subject twice in the same language.

OUTPUT
One JSON object in each line and nothing else:
{"text": "...", "language": "pt"}
```

<!-- BRIEF v1 END -->

## Changelog

| Version | Date | Change |
|---|---|---|
| v1 | 2026-12-26 | First version, for `sdc-desk-v1` (plan `2026-12-25-search-ranking`, S1.6) |
