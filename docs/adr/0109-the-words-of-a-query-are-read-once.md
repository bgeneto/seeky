# ADR-0109 — The words of a query are read once

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation;
  plan `2026-12-25-search-ranking`, step S3.1; corrected after two readings)
- **Date:** 2026-12-26
- **Amends / Supersedes:** changes
  [ADR-0046](0046-bm25-parameters-with-the-query.md) (`k1` and `b` still travel with the query; one scorer reads them, in
  place of SQLite's for the usual pair and one in Rust for others),
  [ADR-0055](0055-strict-boolean-and-phrase-search.md) decision 3 (words without an operator beside a strict term: whole words and
  their forms, not starts of words),
  [ADR-0070](0070-query-time-high-df-lexical-pruning.md) decisions 2, 6, and 7 (the limits act on words, not on the text of an
  expression; no BM25 in Rust any more; singular and plural are joined when the query runs),
  [ADR-0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md) decisions 2 and 3 (names match whole words
  and their forms; what a code is and how it is asked),
  [ADR-0084](0084-preview-rendering-boundary.md) decision 3 (the words that a preview marks),
  [ADR-0086](0086-filename-digit-terms-and-navigational-rerun.md) decision 1 (single letters), and
  [ADR-0104](0104-function-words-leave-the-full-text-query.md) decisions 1 to 3 (where the list lives; function words are whole
  words; the rule for short starts of words). The other decisions of these ADRs stay in force, and so does
  [ADR-0030](0030-lexical-engine-and-analyzer.md): nothing changes in the index
- **Related:** [ADR-0105](0105-a-measurement-names-what-it-measured-and-expires.md),
  [ADR-0106](0106-every-file-can-be-found.md);
  SPEC-0001, SPEC-0002, SPEC-0006, SPEC-0010, SPEC-0011, SPEC-0014; plan
  [`2026-12-25-search-ranking`](../plans/2026-12-25-search-ranking/plan.md), Wave 3

## Context

Seven parts of the search read the words of a query, each in its own way: the full text, the names, the rule for the type
of the query, the choice of the snippet, the marks in the snippet, the marks in the previews of PDF and HTML, and the marks in
the previews of Markdown and Office (in TypeScript). They disagree, and the person sees it:

- `contrato` and `contratos` are different words in the text and in the names. When singular and plural are swapped in a query
  of the history, 49 % of the first ten files stay ([evidence](../plans/2026-12-25-search-ranking/evidence.md), section 2).
- Every word is searched as the start of a word, so `ata` finds `atacado`, and the preview marks `ata` inside `data`.
- One more `de` changes the type of the query: of the same three-word searches, 66.7 % have the right document in the first
  ten without it, and 30.0 % with it.
- `java`, `json`, `ext:pdf`, or `GitHub` in a query turns it into a search for names.
- `NotaFiscal123` in a name matches by its first word only; `covid-19` and `covid19`, `1º` and `1o` are different; the last
  character of `vitamina c` and `aula 5` is lost.
- `aula10`, `e/ou`, and `covid-19` are taken for codes, and a file has to have them exactly.
- The preview marks at most eight spellings, and `sobre` and `como` are marked although the search ignores them.

ADR-0070 left singular and plural for later, "benchmark-gated". The measurement is in section 8 of the evidence. Its main
result decides how it has to be built: the forms of a word help only when they count as **one** word. As separate words
of an FTS5 expression, each form brings its own credit, and the same rule *loses* 4.7 points on the questions of a desk.

Vision: P5 (Portuguese and English first, no other language gets worse silently), P4 (no cost on the search), P7.

## Decision

1. **One reading.** The analyzer turns the query into a list of **concepts**. A concept is one word of the person with every
   form in which a text or a name may say it. The full text, the names, the type of the query, the snippet, its marks, and all
   previews use this list, and none of them splits the query by itself. Apart from the list there are only the function
   words, for the full text (decision 4).

2. **Singular and plural, in Portuguese and English.** A table of endings and a list of exceptions give the forms:
   `contrato` = `contratos`, `animal` = `animais`, `reunião` = `reuniões`, `mão` = `mãos`, `mês` = `meses`, `child` = `children`. A
   form matches a word that is equal to it, never the start of a word. Spanish gets one form more (`animal` → `animales`).
   They are joined when the query runs, so the index stays as it is. The words of a quote and of a strict query (`+`, `-`, `AND`,
   `OR`) have no other forms. Verbs, gender, and families of words are not joined: that was a tie.

3. **Pieces.** A word is split where a small letter meets a capital, and where letters meet digits. `NotaFiscal123` is
   three concepts, and each of them also has the whole word `notafiscal123` as a form, because the text index holds
   it as one word. Typed with or without a hyphen, `covid-19` and `covid19` find `covid-19`, `covid19`, and `covid 19`. A word of
   two pieces of which one is a single character stays one concept, joined or in a row: `mp3`, `a4`, `utf-8`, `e-mail`.
   `1º`, `1ª`, and `1°` are also `1o` and `1a`. A single character that the person types alone counts (`vitamina c`,
   `aula 5`), unless it is a function word. A joined form belongs to all pieces of its word and does not make them one concept.

4. **Function words count for nothing** in names, folders, type, snippet, and marks. The list of ADR-0104 moves to
   `seeky-core`, so that there is one. The full text still searches them, as whole words only, with the limits of ADR-0104,
   until Wave 4 compares both. A query of function words only keeps them all. A function word in capitals is a word
   (`OS 1234`, `IT budget`, `Vitamina A`), except a single letter at the beginning of the query, and except in a query that is
   all in capitals and has a word of more than four letters. The limits of the full text do not see capitals: there, `OS` is `os`.

5. **Whole words.** The full text and the names search the words and their forms. The start of a word is searched in three
   cases: for the last word while the person is typing (the request says so), for a word that the index does not have, and
   for a word without another form in the index. The last two need no guess about the language. A number, a single
   character, and a function word are never the start of a word, and a code only while it is typed. The full text and
   the names each decide by their own words.

6. **A word counts once, whatever its form.** SQLite's full text is scored by a function inside FTS5. It reads the places of all
   forms in one pass and counts one place once for one concept. The formula is the BM25 of today (`k1` 1.2, `b` 0.75),
   and the rarity of a concept is that of the passages that have any of its forms. The function needs one audited
   module with `unsafe` (SPEC-0001 §5.3), because `rusqlite` has no safe way to register it. It takes the place of
   FTS5's `bm25()` and of the second scorer in Rust that served other values of `k1` and `b`. Wave 4 needs the same
   function for its score; it comes here because the forms lose without it.

7. **The limits for common words act on concepts.** A function word leaves the full text when it is in at least 10 % of the
   passages; any other word leaves it, with its forms, when it is in at least half of them; the start of a word of two or
   three Latin letters that reaches 30 % of the passages is searched as a whole word, as in ADR-0104. A query never
   loses all its words.

8. **What a code is.** Letters together with at least three digits, joined by nothing, `-`, or `_`, in capitals or not
   (`xt-6578`, `XT6578`); a UUID; a hash; a version; an e-mail address; a path that ends in the name of a file. The digits of a year
   do not count (`relatorio2024`), and a word with a small letter before a capital is a glued name and no code
   (`NotaFiscal123`). A code matches in a row, cut like it is typed, joined, or cut between letters and digits, so both
   `XT-6578` and `xt6578` find `XT-6578`, `xt6578`, and `XT 6578`. In names, a path matches in the whole path below the root. A code
   is still required in the text, as today, until Wave 4 puts the files that have it first. Every
   other mixture (`aula10`, `e/ou`, `covid-19`) is made of ordinary words.

9. **What makes a query a search for names**: the name of a file with its extension (`report.pdf`), a path that ends in one, or
   `snake_case`. An extension typed as a word (`java`, `pdf`), `ext:`, and a capital inside a word do not. An extension
   typed as a word is a word like the others, and the extension of a file is a word of its name, so the word is evidence
   for the files of that type. Until the weights by type go away (Wave 4 of the plan), a word followed by an extension of the index
   still makes the type `navigational`; measured on 2026-12-26: without it the exact questions lose 5.1 points.

10. **What is found in a text is what is marked.** The updates of a search carry the words to mark: folded text, whether its last
    word is the start of a word, and words in a row, at most 64, as the full text searched them. The snippet and all
    previews mark whole words; in scripts without spaces (Chinese, Japanese, Thai) they mark inside the text, as today. There are
    two matchers, one in `seeky-core` for the snippet, PDF, and HTML, and one in TypeScript for Markdown and Office, and both are
    held to the same file of examples.

## Consequences

- The order changes for most queries, and again in Wave 4, which weighs the evidence in a new way. The version of
  the order rises, the golden files are captured again, and the gates Q2 (every language), Q3, and S1 are measured at the
  end of the wave.
- **Two kinds of questions lose in the text alone**: a name with a detail of the content (66.5 → 63.9) and scans (59.8 → 57.5).
  Names and meaning are not in these numbers. Gate Q2 looks at both kinds in the whole search.
- After Enter, the start of a word that the index knows, with another form of it, no longer finds longer words: `foto` finds
  `foto` and `fotos`, and not `fotografia`. The search by meaning still can. While the person types, it finds all three.
- A function word is a whole word also while it is typed: `com` does not find `compras` until the next letter.
- In a language without rules, a word keeps the start of a word, and with it most plurals. When the table of decision 2 makes a
  form for it by accident, and the index has that form, its other forms are lost in the full text (`Vertrag`, `Vertrags`, but
  not `Verträge`). The gate for each language decides. In the old sets French lost 1.9 points in 8 questions of one set,
  too few to tell; every other language stayed or won.
- A name or text that is written glued is still one word in the text index: `nota fiscal` does not find `NotaFiscal123` in
  the *text* of a file. In names it does.
- `1°` in a text is the word `1` for the index. A search for `1º` finds `1º` and `1o`, not `1°`.
- For each word the full text asks the index once whether it has the word and its forms. This is one more short read for each
  form, on the connection of the search (ADR-0104 needed none).
- One more audited `unsafe` module. Two scorers leave the code, and so does the code that read the text of an FTS5 expression
  to drop words from it.
- Nothing is read, embedded, or indexed again. Settings and database stay as they are.

## Alternatives considered

Numbers: full text only, `dev` questions, nDCG@10; "desk" is `sdc-desk-v1` before its last checks (1,519 questions).

| Alternative | Why not |
|---|---|
| Leave it: every word as the start of a word | Desk 61.8; Portuguese 55.2. It finds the plurals in `-s` by accident, never `animais` or `reuniões`, and brings `atacado` for `ata` |
| Each form as its own word in the FTS5 expression | Desk 57.1: every form gets its own credit, and a text that says `contrato` and `contratos` beats one that says all words of the query |
| Start of a word for everything, plus the forms, counted as one word | Desk 61.7. The old sets are equal to the chosen rule within 0.2 |
| Start of a word only for unknown words | Desk 62.2, but 0.6 to 0.8 lower in the three old sets: words without another form lose the plurals of other languages |
| Stemming in the index | A new index for everybody, wrong unions (`casa` and `caso`), and quotes stop being exact (ADR-0030) |
| Full lemmas with a dictionary (verbs, families) | A tie (87.6 against 86.6), at the price of a dictionary for each language |
| A list of common words for each language, in place of the forms | It says nothing about singular and plural |
| Keep SQLite's `bm25()` and correct its result afterwards | The credit of each form is already summed; the parts are only known inside the function |

## Evidence / Revert

- Evidence: [`evidence.md`](../plans/2026-12-25-search-ranking/evidence.md), sections 6 to 8. The report of the wave comes with
  its gates. The rules were tried on 27,744 words of real text against a dictionary: 99.9 % of the plurals find their singular.
- Revert: the decisions are one list and its readers. The rules for singular and plural are one table: an empty table
  gives words without forms, and those are searched by their start as today.
