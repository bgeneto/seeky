# ADR-0105 — A measurement names what it measured, and expires

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-25, ADR-0029; same-model-family limitation;
  plan `2026-12-25-search-ranking`)
- **Date:** 2026-12-25
- **Related:** [ADR-0017](0017-spec-and-benchmark-driven-development.md),
  [ADR-0026](0026-model-verified-evaluation-judgments.md),
  [ADR-0047](0047-release-1-0-decides-on-dev.md) (its decision 6 asks for this ADR);
  ends the promise to keep a frozen search in [ADR-0051](0051-progressive-ranking-default.md),
  [ADR-0054](0054-query-class-weighted-fusion-default.md) (both: Consequences),
  [ADR-0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md) (decision 1), and
  [ADR-0086](0086-filename-digit-terms-and-navigational-rerun.md) (decision 1); keeps the limits of
  ADR-0026 and [ADR-0028](0028-hosted-drafting-for-synthetic-corpora.md); SPEC-0002, SPEC-0003,
  SPEC-0004, SPEC-0006, SPEC-0010

## Context

P7 says that benchmarks decide. On 2026-12-25 an audit found that many benchmarks of Seeky
had measured something other than what their reader believes:

- **Two searches.** The application runs the ranking of SPEC-0010. The engine also kept the
  search of the first prototype, "frozen", and `seeky-bench eval` used that one whenever a
  configuration had no `ranking` section. Nine configurations had none, and one of them is the
  quality gate of the CI. On the 40 questions of that gate the frozen search scores 41.9 nDCG@10 and
  the application 57.0: 17 questions are better and 6 are worse. Both records carry **the same
  configuration hash**, so `compare` would have paired them without a word.
- **The frozen search was not frozen.** It ran the code of the application with old weights. Each
  change of the application also moved it, and nobody uses it.
- **A third variant hid in the engine.** `search_ranked`, the entry point for evaluation, gave the
  model a typed folder (`in:reports`) and a typed date (`yesterday`) as part of the question. The
  application does not.
- **Sets repeat their questions.** The 360 questions of `sdc-v1` contain all 264 of `sdc-v2` and all
  206 of `sdc-v3`. Joined and counted three times, they give intervals that are too narrow.
- **Small groups decided.** Gate Q2 is read on categories with 13 to 37 questions. In a
  group of 20, one question that goes from the first place to nowhere is worth 5 points, and
  the gate allows 2.
- **The sets do not look like a desk.** In a real index of 39,768 files, about 34 % have an identical
  copy (corrected on 2026-12-26; the first text said 60 %), 26 % have no text, 79 % of the passages
  are in long files, and half of the searches have three words or less. In `sdc-s` the numbers are
  15 %, 0 %, 0 %, and seven words. Questions asked inside the real index score up to 21 points less
  than in the set alone.
- **Copies count as misses.** The application shows one copy of a file. A set that marks each copy as
  relevant gives a perfect answer with one of three copies 47 points of 100.
- **With code, only code was asked.** `eval --code-enabled` asked only the code questions and counted
  each of the others as zero. On `sdc-smoke` it reports 5.12 for all 45 questions; the five that it
  asked score 46.12.
- **Old derived data.** An index used for a test can carry a list of common words that another
  version of the rules computed.

So decisions rest on numbers of a search and a corpus that no longer exist, and nothing says which.

## Decision

1. **One search.** The engine has one way to order results: the pipeline of SPEC-0010 with the
   `RankingConfig` that the engine holds, as the application runs it. `Engine::search`,
   `search_with`, `search_ranked`, and the search session use it, with the same text for the query
   embedding, and so does every measurement (`eval`, `bakeoff`, `ocr`, `perf`, `idle`, the gate of
   the CI). The frozen search is removed. Asking for more results never reads deeper than the
   application does.
2. **The past is a build, not a code path.** To compare with an earlier version, build its commit.
3. **The pipeline has a version number, and the golden files hold its order.** They are captured
   again once with this ADR. After that, a commit that changes the order of the results for any index
   raises the number, captures the files again, and names the ADR or the spec that decided the
   change. A capture of another order under the same number is refused. The files have few questions:
   a change that they do not show raises the number all the same.
4. **A variant says only what it changes.** The `ranking` section of a configuration is laid over
   the configuration of the application. A knob that does not exist is refused. A knob that is
   not named has the value of the application, never an older one.
5. **A record names what it measured:** the pipeline (its name and version, whether the ranking
   configuration is the one that ships, the version and hash of that configuration, and the version of
   each set that the store derives from the index), the corpus (hash), the questions (set, hash, number
   of distinct ones by kind), and the commit. All of it enters the hash of the configuration, except the
   commit. Two rankings of one pipeline may be compared, since that is what a variant is for, and the
   comparison names each knob that differs, and both commits. `compare` refuses every other
   difference, and any record that does not name its pipeline, unless an ADR is named
   (`--allow-config-change ADR-NNNN`).
6. **A measurement expires** when one of three things is no longer what it was:
   - the **pipeline**: its version, the default `RankingConfig`, a derived set, the models, or the
     passages changed;
   - the **corpus**: the set was replaced as the picture of real use;
   - the **kinds of questions**: a kind that the decision is about was not asked.

   An expired measurement is no reason for a new decision, no baseline of a gate, and no
   statement about the quality of Seeky. The decision that rests on it **stays in force** until it is
   measured again. A measurement that does not run the ranking (vectors of a model, errors of
   recognized text, time of one stage) expires only with what it did run.
7. **One table says what expired.** [`docs/benchmarks/decisions.md`](../benchmarks/decisions.md)
   lists the decisions that rest on measurements, whether each one is not affected, expired, or replaced, and
   the step that measures it again or the reason why nobody has to. The commit that moves the golden
   files updates the table.
8. **A question counts once.** The unit of every average, interval, and gate is the distinct question. In a
   line of sets (`supersedes`) it is the query ID. When results of several sets are joined, a
   question has the value of the newest set that holds it, since that set corrected the judgments of the
   older ones, and the interval draws questions. **A file counts
   once, too.** The application shows one copy of a file, so where a question asks for a file and not
   for one of its places, an exact copy counts as the file that it copies.
9. **A small group does not decide alone.** Gate Q2 is read on groups with at least 50 distinct
   questions. A smaller group is reported with its size and joined with its parent, which decides: a
   kind with its category; a category with its family (*names*: `filename_partial`; *exact*:
   `exact_identifier` and `mixed_semantic_metadata`; *content*: the other five of the default
   configuration); a family, a language slice, or `code_search`, with the whole set. A small group that
   loses more than 2.0 points, with an interval that does not hold zero, is named in the decision all the
   same. In `sdc-desk-v1` every kind has 50, so each one is read by itself.
10. **`sdc-desk` is the deciding set of the ranking.** It is a corpus with the proportions of a real desk,
    built on demand and never committed, and the set of questions `sdc-desk-v1` with the same number of
    distinct questions of each kind, at least 50, in `dev` and in `test`, split by document. Its first
    number is the mean of all questions, where each kind weighs the same. `dev` is for choosing. `test`
    is read through the confirmation of SPEC-0003-R21, once for each decision. This is the new held-out
    set of ADR-0047 decision 6. The `test` splits of `sdc-v1`, `sdc-v2`, and `sdc-v3` stay sealed. The older
    sets and the public ones stay as cross-checks: a loss there is explained, not hidden. The corpus also
    holds public text that is not synthetic, so the limits of ADR-0026 and ADR-0028 apply to it: a hosted
    model reads the synthetic files only, and local models read the others.
11. **The index of a person is a check, not a gate.** `seeky-bench desk-check` and `blind` read a
    copy of an index. They search in a scratch copy of it, which they delete at the end, with indexing
    and watching off. They refuse the folder that the application uses, and every path inside a
    repository. `desk-check` writes numbers only. `blind` writes a page with the questions and the names
    of the files, for the person who owns the index and for nobody else: only its totals may leave that
    computer. A ranking change shows the totals of both in its report. They never decide alone, because
    nobody else can repeat them.

## Consequences

- Every quality number of before this ADR belongs to another pipeline. The baseline of the CI gate
  moves once, with the label and this ADR.
- The engine loses a search that was written twice, and the evaluator one of its two paths.
- `FilenameScoring::Substring`, `IdentifierContext::Required`, and equal weights stay as knobs for
  variants until the ranking that uses them goes away.
- A bake-off of one component (a model, a chunker, a way to search text) now runs the whole search, as
  the application does. To see a component alone, a variant sets the depths of the others to zero.
- Each change of the order now costs a capture of the golden files, a look at the table, and a run
  on `sdc-desk`. That is the price of numbers that mean something.
- The gate of the CI keeps its 40 questions. It is an alarm for a mistake, not a reason for a default.
- Forbidden: a second search kept "for comparison"; a record without its pipeline; reading gate Q2 on a
  group with fewer than 50 questions; joining sets without counting distinct questions.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the frozen search, and only stop using it by default | It shares the code of the application, so each change would have to keep it alive and test it twice. It has already moved |
| Copy the old code into the evaluator | Thousands of lines that nobody runs. A build of the old commit gives the same answer |
| Expire by age | Age is not the cause. A number of yesterday is worthless after a new order today, and one of last month can be good |
| Suspend every decision that rests on an expired number | It would leave no defaults. A default needs a reason to change, too |
| Add questions to the old sets | Their corpora have few copies, no files without text, no code beside the documents, and no long files. The questions are not the only problem |
| The mean of a question over the sets that hold it | 206 of the 264 questions of `sdc-v2` have other judgments than in `sdc-v1`, which was published without a pool. The mean would mix corrected judgments with the ones they corrected |
| Use a real index as the deciding set | It is private: nobody else can repeat it, and it cannot be committed |
| At least 30 questions for each group | From the frozen search to the application, the difference of one question spreads by 31 points. That gives an interval of ±11 points with 30 questions, ±9 with 50, and ±4 with 200. Fifty stops the worst; the families of 200 and more decide the rest |

## Evidence

- The gate of the CI on both searches, build of pull request 233, `sdc-smoke-v1` `dev`, 40 questions,
  configuration `ci-smoke-lexical`: nDCG@10 41.89 and 57.00, MRR@10 51.5 and 70.2, first place 45 and 65 %. Neither
  run read the text of a PDF file, which was found later (step S1.3 of the plan). With it, the
  application scores nDCG@10 69.77, MRR@10 78.8, and first place 72.5 %; its recall@100 goes from
  67.7 to 83.8 %.
- `eval --code-enabled` on `sdc-smoke-v1` `dev` with the same build and configuration: macro nDCG@10 5.12
  over 45 questions, and 46.12 over the five of `code_search`, the only ones in the run file.
- The proportions of a real index and the questions asked inside it:
  [`evidence.md`](../plans/2026-12-25-search-ranking/evidence.md) sections 1 and 3 (totals only).
- The reference numbers of the application on every set are the report of step S1.9 of the plan.
