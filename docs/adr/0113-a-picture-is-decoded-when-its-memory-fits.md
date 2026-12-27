# ADR-0113 — A picture is decoded for recognition when its memory fits

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029;
  same-model-family limitation; plan `2026-12-25-search-ranking`, the gate O2 of Wave 2)
- **Date:** 2026-12-26
- **Amends / Supersedes:** changes [ADR-0107](0107-a-page-that-is-too-large-is-made-smaller.md) decision 2 (when a
  picture is `ImageTooLarge`)
- **Related:** [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md), SPEC-0009-R17 and R24, limit O2

## Context

ADR-0107 lets recognition read pictures of up to 40 million pixels and asks the gate O2 (recognition adds at most 1,000 MB
of memory) to measure them. The tool of that gate did not count the memory of decoding. It does now, and the kind of file
decides more than the number of pixels. Added memory, processor only, one page at a time, pictures of 40 million pixels
unless another size is named:

| Picture | Before | After |
|---|---|---|
| A4 page at 300 dots per inch | 802 MB | 802 MB |
| RGB PNG, 16.7 million pixels | 904 MB | 904 MB |
| RGB PNG | 956 MB | 953 MB |
| Baseline JPEG | 954 MB | not changed |
| WebP, lossy and lossless | not measured | 957 and 986 MB |
| PNG with transparency | 1,067 MB | 954 MB |
| Progressive JPEG, 4:2:0 and 4:4:4 | 1,021 and 1,140 MB | refused |

## Decision

1. Recognition also refuses as `ImageTooLarge`, from the header and before a pixel is decoded, a picture above
   `ocr.max_pixels_per_page` (16.8 million pixels) whose decoding holds more than **200 MB** at one time.
2. Transparency is taken out in the buffer of the decoder, so that such a picture is not held twice. The result is the same.
3. The filter before recognition and the preview keep their limit of 40 million pixels. A picture within
   `ocr.max_pixels_per_page` is decoded whatever its kind.

## Consequences

- Progressive JPEG files above about 22 million pixels (4:4:4) or 33 million (4:2:0), and colour pictures with 16 bits for
  each channel above about 22 million (18 million with transparency), are refused. ADR-0107 would have read them; before it
  they were refused too.
- A picture refused this way counts as a failed page and is still found by its name. It is tried again when the file
  changes, or after an update that raises the recipe version of pictures (SPEC-0009-R33). Who raises the 200 MB raises that
  version too.
- The estimate knows the buffers of today's decoders. The gate O2 measures it again when a decoder changes.

## Alternatives considered

| Alternative | Why not |
|---|---|
| A lower number of pixels for every picture | Refuses the RGB scans that fit, which are the common ones |
| Let O2 pass for the rare large picture | The limit protects computers with little memory, where it matters most |
| Decode a JPEG at half its size | The decoder in use cannot; another decoder is a new dependency for rare files |

## Evidence / Revert

`seeky-bench ocr` on synthetic pictures, 2026-12-26; tests `the_memory_to_decode_a_picture_follows_its_header` and
`a_picture_that_needs_too_much_memory_is_refused_from_its_header`. Revert: remove the limit; no stored data changes.
