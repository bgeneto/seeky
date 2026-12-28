# ADR-0131 — An OCR pack that is in use is replaced by itself

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation);
  decision 7 superseded in part by [ADR-0133](0133-a-text-pack-with-the-same-model-is-renewed-by-itself.md) for a text pack with the same model
- **Date:** 2026-12-27
- **Supersedes in part:** [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md) (decision 2, only the words "provisioned
  automatically … without a user action" for a first installation, which the app never did)
- **Related:** [ADR-0129](0129-a-new-ocr-model-does-not-read-pages-again.md), [ADR-0130](0130-cpu-ocr-default-sumoocr-tiny.md),
  [ADR-0061](0061-speed-test-methodology-and-auto-tie-rule.md), SPEC-0009-R14, SPEC-0012-R4, R57, SPEC-0013, SPEC-0014; plan
  `2026-12-27-sumoocr-default`

## Context

The app embeds the list of its packs. When an update of the app names another OCR pack, the installed one goes on working: the
engine finds the pack by its class and not by its id. But the app downloads a pack only when the user clicks, so a user who has
OCR on would stay on the old model, perhaps for ever, and would see a card that offers "semantic search". The maintainer decided
on 2026-12-27 that whoever used OCR before an update gets the new model without a click, and that OCR must not be off after it.

This user has already asked for OCR and downloaded a pack for it. The replacement serves the same request. It comes from the same
address, and its hash is in the app.

## Decision

1. **When OCR is on and the installed OCR pack is not the one that the manifest names, the app downloads the new one by itself**, in
   the background, once after each start, until it succeeds. The same happens when the user turns OCR on later. It downloads only
   this pack.
2. **OCR never stops for it.** The old pack stays installed and reads until the new one has proved itself on this computer: every file
   has the right hash, and the model has loaded on the processor and has read the page of the speed test. Only then does the record
   name the new pack, and only then does the old one go. A pass that runs ends with the old model; the next one loads the new one.
   This proof guards each change from one OCR pack to another, also one that the user starts together with other packs; when it fails,
   the other packs are installed all the same. A pack whose hashes are right and which does not load or read, while the runtime works,
   is deleted, and this version of the app does not download it again by itself. Too little memory is no such failure. The button in
   Settings tries it again.
3. **When the download fails, the old pack stays in use** and nothing is retried before the next start: no timer, no polling. Settings says that
   an update waits, and has a button for it. A failure is no error message and no card.
4. **It does not happen** when OCR is off, when no OCR pack was ever installed, or when the ONNX Runtime that the manifest names is not
   installed. Then the user decides as before. All switches of the user, also that for text in pictures, stay as they are.
5. **The choice between processor and graphics card is measured again for OCR alone, once**, right after the replacement, if this
   computer has a measurement for the old model. It is the OCR part of the speed test with its limits and its guard (ADR-0061).
   Without it `Auto` would leave the card, because it does not use a card without a measurement (SPEC-0012-R4).
6. **It is never in the way of the user.** The app installs one thing at a time. The update waits until nothing else is being installed
   or repaired, and what the user starts in the meantime waits for it and is not refused.
7. **This is a rule for the OCR pack only.** Another embedding model needs all vectors again, and the packs for graphics cards and for
   reranking have their own rules.

## Consequences

- An update of the app leads to one download of a few megabytes from the release page of Seeky, without a question. The user guide says
  so. Nothing about the user or the files is sent.
- A company that blocks the address keeps the old model, and it works.
- A build whose pack is not published yet does no harm to an installation that has a pack: the download fails and the old one stays.
- The speed test of OCR takes a few seconds of the processor and the card once, and indexing waits for it.
- When another installed pack is damaged, the update fails too, because every activation checks all packs. OCR stays on the old model
  until Repair has run.
- Forbidden: to remove or to stop the old pack before the new one has read a page.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| A card with a button | The user has asked for OCR already; many would never click, and two models would have to be supported for ever |
| The new pack inside the installer | It would need no download, but two ways to install a pack; the runtime for it is downloaded too |
| Remove the old pack at the update and offer the new one | OCR would be off until the user acts, which is what this decision prevents |
| Check only the hashes, as for other packs | A model that does not load on some computer would leave it without OCR |
| Try again every few minutes | An idle app does nothing; a start is often enough |
| Replace every pack by itself | Another embedding model costs hours of work on the user's files |

## Evidence

- The maintainer's decision of 2026-12-27 (plan `2026-12-27-sumoocr-default`, D5).
- `InstalledAssets::ocr_pack_dir` and `capability.rs` in `seeky-provision` look for the class of the pack.
