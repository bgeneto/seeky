# ADR-0133 — A text pack with the same model is renewed by itself

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation; on the condition that step S1.1 of the plan holds its limits)
- **Date:** 2026-12-28
- **Supersedes in part:** [ADR-0131](0131-an-ocr-pack-in-use-is-replaced-by-itself.md) (decision 7, only for a text pack whose graph and
  tokenizer stay the same)
- **Related:** [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md), [ADR-0110](0110-one-relevance-score.md) (decision 11), SPEC-0005-R35,
  SPEC-0013-R9, R11, R12, R48 to R52; plan `2026-12-28-usual-meaning-range`

## Context

The app embeds the list of its packs, and a published file never changes. So one new value in the `model.json` of the text model is a new
version of the pack. ADR-0131 replaces only the OCR pack without a click, because "another embedding model needs all vectors again".
That reason does not hold when the model is the same: the graph and the tokenizer make the vectors, and `model.json` keeps its `revision`
and `space_id` (ADR-0110, decision 11).

Without a rule for this case, an updated installation keeps the old pack for ever, and the app shows the card for the first
installation, which offers to download 164 MB for a change of 3 KB. An update of Seeky must not cost the user anything: no work done again, no
feature off, no click.

## Decision

1. **The same model** means: the pack of the manifest and the installed one have the same class, provider, and platform, and the same files by role
   and SHA-256, except for the roles `model_json`, `parity`, `license`, `notice`, and `third_party_notice`. So the graph and the tokenizer are the same.
2. **When the installed text pack is replaced by one with the same model, the app installs the new one by itself**, in the background, once after
   each start, until it succeeds. It installs nothing else.
3. **Only what differs is downloaded.** Each other file is taken from the installed pack, as a hard link or, where the drive has none, as a
   copy, and passes the check of its hash like a downloaded one. This holds for every installation of a pack. When such a file cannot be taken
   or is damaged, an installation that the user asked for downloads it; the renewal ends instead, before its first request.
4. **The installed pack is used until the app ends.** Its folder stays that long, and the loaded model is not changed. The next start uses
   the new pack and removes the old folder. The clean-up of a start never removes the folder of the text model that this run of the engine has
   opened, whatever the record says by then: the engine names this folder to it, because the clean-up, the renewal, and an action of the user have
   no fixed order.
5. **No vector is made again**, no file is read again, and no setting or measurement changes.
6. **It shows nothing.** A replaced text pack with the same model counts as installed, also while the OCR pack is a replaced one too, so there is
   no card. A failure has a line in the log; the old pack works, and the next start tries again. When a file of the old pack is missing or has
   another size, the pack does not count as installed, and the card offers the new one: this is the way out when the pack does not work.
7. **It does not happen** when no text pack is installed, when the model is another one, or when a file that stays is damaged. Another text
   model stays a decision of its own, because it costs all vectors.
8. **Repair** fetches each damaged file of a replaced pack for which the manifest still names a file with the same role and hash. ADR-0131 and
   SPEC-0013-R48 refuse a download from the list of replaced packs, and that stays: the file comes from the entry of the manifest. A damaged file
   that only the old pack has is replaced by the next renewal.

## Consequences

- An update of the app can lead to one small download without a question. The user guide says so. Nothing about the user or the files is
  sent.
- A new value takes effect at the second start after the update.
- The next change of a value in `model.json` costs a new asset version and nothing else.
- For one session two folders of the pack exist. With hard links they need the space of one.
- An earlier version of Seeky, installed over this one, does not know the new pack and offers its own for download. Going back was never free
  (0.7.9 cannot open the index of 0.8.0 either), and this ADR does not change it.
- Whoever changes `revision` or `space_id` in such a pack makes every vector again. A test compares the new `model.json` with the old one.
- Forbidden: to remove the folder of the text pack that the running app may still open.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Leave installations with the old pack | Only new users would get an improvement of the search |
| Write into the installed folder | Installed versions are immutable (SPEC-0013-R11); a crash between the file and the record leaves a pack that looks damaged |
| Put such values into the asset manifest or the program | A value of a model outside its manifest is what P8 and ADR-0110 rule out |
| Change to the new pack at once | A second load of the model, for a value that can wait for the next start |
| A proof as for the OCR pack (ADR-0131, decision 2) | The graph is the same to the last byte and works already; a test of this build reads the new `model.json` |

## Evidence

- The effect of the value on search: [report](../benchmarks/results/2026-12-28-usual-meaning-range/report.md).
- `Provisioner::plan_to_show`, `remove_superseded`, and `text_model_dir` in the engine: what an updated installation would do without this
  rule (read on 2026-12-28).
