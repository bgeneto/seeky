# The text model names its usual difference of meaning

- **Status:** abandoned
- **Owner:** llm:claude-opus-5-6
- **Approved:** delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28 (ADR-0029; same-model-family limitation), on the condition
  that S1.1 holds its limits; the publication by the maintainer (D1)
- **Updated:** 2026-12-28
- **Branch:** `plan/2026-12-28-usual-meaning-range`
- **Records:** none on `main`. A draft for a later plan stays on the branch: an ADR with the number 0133 (it would supersede ADR-0131, decision 7,
  in part) and an amendment of SPEC-0013 (R48, R51, R52). Take new numbers when `main` has used these

## Current state

- **Next:** nothing. The maintainer leaves the value out (D2)
- **Work in progress:** none. The branch keeps code for a later plan that changes a text pack without changing its model: S2.1 and
  S2.2 (reviewed, the tests of `seeky-provision` pass, the workspace was not tested), and the recipe of S3.1. S2.3 was not begun
- **Verify before continuing:** `cargo test -p seeky-provision`, on the branch
- **Notes for the next agent:** never change the `revision` or the `space_id` of the model: every vector would be made again

## Context and goal

The search by meaning gives each candidate `meaning = 0.7 · (cosine − lowest) / the larger of (highest − lowest) and u`
(SPEC-0010 §5, [ADR-0110](../../adr/0110-one-relevance-score.md), decision 11). `u` is the usual difference between the
highest and the lowest cosine of a full list. It comes from the field `usual_cosine_range` of the manifest of the model, and is 0
without it. No published model has the field. So a list that a filter or a small index cuts short is stretched to the full
height: with three candidates of nearly the same meaning, the best gets 0.7 and the last 0.

The value for `bekko-a8m` is measured: 0.1357 (95 % interval 0.1314 to 0.1415, the median over 946 questions). Published files never
change, so the field needs a new version of the asset. The maintainer decided on 2026-12-28 that it is published now and goes
into 0.8.0 (D1).

Two things are not settled by that decision:

1. **What the value does to the search was never measured.** It is a median, so half of the *full* lists have a smaller
   difference, and for them meaning weighs less too. Every report was made without it.
   The value comes from the same `dev` questions, so S1.1 shows that it does no harm there; what it does for short lists needs lists that are short.
2. **An installation would not get it, or would pay for it.** The app installs a text pack only when the user clicks. With another
   pack in the manifest, an updated installation would show the card "Set up semantic search" and offer 164 MB again, although 3 KB
   are different.

**Done when** a report shows that search does not get worse with the value; a new installation has it; and an updated one gets it
without a click, with a download of a few kilobytes, with no file read and no vector made again, and with semantic search at work all the time.

## Scope and non-scope

- In scope: the measurement; the rule and the code for a text pack whose model is the same; the new asset version, its
  release, and the manifest; the proof in the real app; the changelog and the notes of 0.8.0.
- Not in scope: a new measurement of the value itself; another text model (it costs every vector and stays a decision of its
  own); a value for other models.

## Approach and rejected alternatives

**First the measurement.** One index of `sdc-desk` with pictures and code, two folders of the model that differ in the field
only, and three kinds of lists:

- **full lists:** the `dev` split of `sdc-desk-v1` (988 questions);
- **short lists by a filter:** the 532 of these questions whose answer is in a folder with 10 to 199 passages, searched in this folder only
  (for half of them it has 47 passages or fewer; `tools/seeky-bench/scripts/short_lists.py`). Its groups are those of the original questions;
- **short lists by a small index:** `sdc-context-dev-v1` (48 questions, 76 passages) and `code-semantic-distill-v1` (28 questions, 90 passages).

The limit holds for the first two, and was set before their runs: no group of at least 50 distinct questions loses more than 2.0 points of
nDCG@10 (Q2), and over all questions the lower end of the 95 % interval of the difference is above −1.0. When it does not hold, nothing is
published, and the maintainer gets the numbers. The changelog names an improvement only when the interval of the second kind is above 0.

**The pack.** `embed/bekko-a8m/c721113d-r2`, with a `model.json` that has the field and is the same in every other byte. The `id`, `revision`,
and `space_id` inside it stay (ADR-0110, decision 11), so the vectors, the speed tests, and the cached graph stay valid. The old entry
moves to `manifests/replaced.json`.

**The renewal (ADR-0133).** When the installed text pack is a replaced one and the pack of the manifest has the same graph and
tokenizer files, the app installs the new one by itself after a start:

- it downloads only the files that differ. The others are taken from the installed pack: a hard link, or a copy where the drive has
  none, and each passes the check of its hash like a download. They are taken first, under a scratch name that no download writes to, so a
  damaged one ends the renewal before its first request;
- the running app keeps the old folder and the loaded model until it ends. The next start finds the new pack in the record, uses it,
  and removes the old folder. So there is no moment without a model, and nothing is loaded twice. The clean-up runs on a thread of its own,
  so the engine tells it which folder it has opened, and this one stays;
- nothing is shown. When it fails, the old pack works, and the next start tries again.

What the user of an earlier version sees:

| Before the update | After it |
|---|---|
| Text pack installed, online | semantic search works all the time; 3 KB are downloaded; the value counts from the second start on |
| Text pack installed, offline or download blocked | as before, without the value; each start tries again |
| A large file of the text pack is damaged | Repair downloads this file, as today; the renewal waits until it is whole |
| A file of the text pack is missing | the card, as today; its installation takes the files that are whole from the old pack, and the new pack is used at once |
| The OCR pack is an old one too (0.7.9 with OCR) | no card; both are updated in the background, one after the other |
| No text pack | as today: the card for the first installation, which installs the new pack |

| Alternative | Why not |
|---|---|
| Leave installations with the old pack alone, and hide the card | Nobody who has Seeky today would ever get the value |
| Change `model.json` in the installed folder | Installed versions are immutable (SPEC-0013-R11): a crash between the file and the record leaves a pack that Repair calls damaged |
| Put the value into the asset manifest or the program | No download would be needed, but a value of a model outside its manifest is what P8 and ADR-0110 rule out |
| Load the new pack at once, in place of the old one | Seconds of processor time and twice the memory, for a value that can wait for the next start |
| Download the whole pack again | 164 MB for 3 KB |

## Waves

### Wave 1 — The evidence and the rule

- [x] S1.1 The effect of the value on search: a run with and one without it over one index, and a report
- [x] S1.2 ADR-0133 and the text of SPEC-0013 (R48, R51, R52), accepted by a reviewer who did not write them; R51 and R52 are `Open`
  until their tests exist

**Acceptance:** the limits above hold; the ADR and the spec are accepted.
**Report:** `docs/benchmarks/results/2026-12-28-usual-meaning-range/report.md`.

### Wave 2 — A text pack with the same model is renewed

- [ ] S2.1 `seeky-provision`: an apply takes a file that an installed pack of the same class already has, and downloads the rest; the
  planned bytes count only the rest
- [ ] S2.2 `seeky-provision`: a whole replaced text pack counts as installed for the card; the folder of a replaced text pack goes at a
  later start and not in the apply, and never the one that the engine names as opened; Repair fetches the damaged files of a replaced pack
  that the manifest names too; the question whether a renewal is due, and the renewal, which downloads no file that both packs have
- [ ] S2.3 `seeky-engine`: the renewal after the start, once, in its turn, with nothing shown; the pack that is installed is used at once when
  the opened one has lost a file

**Acceptance:** with an old text pack and a manifest that names a new one with the same graph and tokenizer: one start downloads
`model.json` and nothing else, the model of the session stays, no job is queued, and no vector is made; the next start loads the new
folder, has the value, and removes the old folder. With a download that fails the old pack works, and the next start tries again.
With another graph, a missing text pack, or a damaged file that both packs have, nothing is requested. No card appears, unless a file
of the old pack is missing.
**Tests:** `seeky-provision`: `an_unchanged_file_is_taken_from_the_installed_pack`, `a_damaged_unchanged_file_is_downloaded`,
`the_plan_counts_only_what_has_to_be_downloaded`, `the_shown_plan_counts_a_replaced_text_pack_as_installed`,
`two_replaced_packs_show_no_card`, `a_replaced_text_pack_with_a_missing_file_is_offered_again`,
`the_folder_of_a_replaced_text_pack_stays_until_the_next_start`, `a_late_sweep_keeps_the_text_folder_in_use`,
`repair_fetches_the_files_that_the_manifest_still_names`, `a_renewal_is_due_only_for_the_same_model`,
`a_damaged_text_pack_is_not_renewed`; engine, with a transport that counts requests:
`a_text_pack_with_the_same_model_is_renewed_after_the_start`, `a_renewal_makes_no_vector_again`,
`a_failed_renewal_keeps_the_text_pack_and_waits_for_the_next_start`, `another_text_model_is_never_installed_by_itself`,
`a_new_text_pack_is_used_at_once_when_the_opened_one_has_lost_a_file`.

### Wave 3 — The files

- [ ] S3.1 The recipe, the manifest `stable-2026.12.28.2`, the list of replaced packs, their tests, the golden notices, the user
  documents, and the changelog
- [ ] S3.2 The asset release `assets-stable-2026.12.28.2` is public and checked: every file downloaded without a login, every hash right
- [ ] S3.3 The proof in the real app, apart from the maintainer's own: an installation of 0.7.9 with an index and the old OCR pack is
  updated; and a new installation
- [ ] S3.4 The row in the maintainer queue goes, and the plan of 0.8.0 names the commit to test

**Acceptance:** S3.3 as described in the table above, with the requests, the queued jobs, and the rows of the vectors counted.
**Tests:** `committed_manifest.rs` (the new pack; the old one in the replaced list; the two differ in `model.json` only);
`test_bekko_a8m_recipe.py` (without the field, `model.json` has the bytes of the old one);
`the_shipped_text_model_names_its_usual_difference` (this build reads the file of the recipe).

## Affected files and modules

- `crates/seeky-provision/src/{provision,download,cache}.rs`, `manifests/{stable,replaced}.json`, and tests
- `crates/seeky-engine/src/{engine,capability}.rs`, `src/engine/text_renewal.rs` (new), and tests
- `tools/model-export/recipes/bekko-a8m/`, `tools/model-export/tests/test_bekko_a8m_recipe.py`
- `tools/seeky-bench/scripts/{short_lists,test_short_lists}.py`, `.gitignore`
- docs: ADR-0131 (status line), ADR-0133, SPEC-0013, the indexes, `docs/user/`, the report, the queue, the changelog

Public contracts (AGENTS.md §4.2):

| Contract | Change | What an existing installation sees |
|---|---|---|
| Asset manifest | another version of the text pack, new `manifest_id` | the old pack works until the new one is there |
| List of replaced packs | one more entry | nothing |
| `provisioned.json` | none | nothing |
| Provision events | none: the renewal sends nothing to the interface | nothing |
| Network | one download of a few kilobytes after an update of the app, without a click | described in the user guide |
| `model.json` of the text pack | one more field that SPEC-0005-R35 already has | an app before that field refuses the pack; its own manifest names the old one, so it offers that for download when it is installed over 0.8.0. Going back is not supported (ADR-0117) |
| Index and settings | none | no file read again, no vector made again |

Performance: a start reads the record and compares hashes that are already in memory. The renewal reads the 164 MB of the pack to check
its links, and then each installed pack once, as every installation does, in the background and once. Search does no more work than before.

## Risks and rollback

| Risk | How it shows | What then |
|---|---|---|
| The value makes the order worse | S1.1 | nothing is published; the maintainer decides |
| The drive has no hard links | the copy needs 164 MB, which the plan does not count | the unchanged files are copied; when that fails, the old pack stays |
| Windows holds a file of the old folder at the next start | the folder stays | the start after it tries again |
| The new pack is recorded but its folder is damaged later | Repair, as for any pack | the manifest names all its files |
| The asset release misses a file | the download fails, and the release tool refuses the tag | the pull request waits for the release |

Revert: a new manifest names the old entry again, which leaves the list of replaced packs, and the entry of `c721113d-r2` takes its place there.
An installation with the new pack then has a replaced one with the same model, and is renewed to the old one. The list must keep every pack
that was ever in a manifest and is not in the current one. Waves 1 and 2 are right without the new pack.

## Open questions

None.

## Decisions

### D1 — The value is published now (2026-12-28)

- By: maintainer (bgeneto)
- The question waited in the maintainer queue since `2026-12-25-search-ranking`. The maintainer: publish the text model with the
  value `usual_cosine_range`, for 0.8.0. This covers the asset release `assets-stable-2026.12.28.2`

### D2 — The value is left out (2026-12-28)

- By: maintainer (bgeneto)
- The limits of S1.1 hold, so the value does no harm. But the reason for D1 was that it improves the order of short lists, and the report
  does not show that: of 530 short lists 16 change their order, none its first result, and no question scores differently. Full lists are a
  tie (+0.06 points, −0.03 to +0.19). An asset release is public and stays, so the maintainer was asked again.
- The maintainer: leave it out. This takes the place of D1. Nothing was published, and `bekko-a8m` stays as it is. ADR-0110 needs no change:
  the field is optional, and a model without it is searched as before.

### D3 — Two small gaps of S2.1 stay (2026-12-28)

- By: llm:claude-opus-5-6
- `DownloadPlanned` is too low when a file that was counted as present turns out to be damaged, and `split_webgpu_companion` counts
  the whole companion pack when a part of it is taken from an installed one. Both only change a number that is shown.

## Log

- 2026-12-28 — llm:claude-opus-5-6 — plan written on the word of the maintainer.
- 2026-12-28 — llm:claude-opus-5-6 — S1.2 done. The first review found three gaps: the clean-up could remove the folder of the running
  model, a pack with two damaged files had no way out, and the way back was wrong. All are repaired, and the second review accepted the plan,
  ADR-0133, and SPEC-0013 0.14, on the condition that S1.1 holds its limits.
- 2026-12-28 — llm:claude-opus-5-6 — S1.1 done: the limits hold, and no gain is shown
  ([report](../../benchmarks/results/2026-12-28-usual-meaning-range/report.md)). D2 is asked. S2.1 and S2.2 are finished and wait as `wip`.
- 2026-12-28 — llm:claude-opus-5-6 — abandoned on the word of the maintainer (D2). `main` gets this plan, the report, and the script that makes
  questions with a short list; no code of the program, no ADR, no spec, and no manifest.
