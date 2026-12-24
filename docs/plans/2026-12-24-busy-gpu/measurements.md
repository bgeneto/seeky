# Runs on an integrated Intel card (S6.1, 2026-12-24)

One desktop (Windows 11, an Intel CPU with integrated graphics), release build, ONNX
Runtime 1.32 with the WebGPU plugin, the installed text model, reranker, and OCR pack. The
integrated card was chosen by name; the RTX 3090 of the same machine was not used. This
card is an example of an accelerator that is slower than its CPU. No other program filled
a card, so this does not show a full one. Batches of 8 passages, about 1,830 tokens.

## The CPU takes over

Three runs before the review of the branch, each with the query session on the card (A) and on the CPU (B, R69).

| Run | Card, tokens/s | CPU, tokens/s | Change after | Batch before | Batch after |
|---|---:|---:|---:|---:|---:|
| 1 A | 10,481 | 19,513 | 11.6 s | 174 ms | 124 ms |
| 1 B | 10,190 | 40,667 | 12.5 s | 181 ms | 61 ms |
| 2 A | 11,638 | 42,895 | 11.2 s | 157 ms | 42 ms |
| 2 B | 11,598 | 42,133 | 11.7 s | 158 ms | 45 ms |
| 3 A | 11,660 | 41,002 | 11.3 s | 157 ms | 44 ms |
| 3 B | 11,610 | **6,313** | **none in 120 s** | 159 ms | — |

In run 3 B something else used the CPU during the comparison. The CPU looked slow, that
speed was kept, and Seeky would have stayed on the slower card until the next start. So
the first win of an accelerator is now confirmed once (decision D4). These runs are from
before that change; the tests `a_busy_moment_of_the_cpu_does_not_decide_for_good` and
`a_fast_accelerator_is_compared_twice` cover it, no run on hardware does.

One more run of A and B with the final code changed after 11.3 s and 11.9 s: 11,666 and
11,675 tokens/s on the card, 40,801 and 40,450 on the CPU, 157 ms and then 44 ms a batch.

The slowest batch, which waits for the session of the card or of the CPU, took 0.3 to
1.6 s.

## Memory

| Moment | Memory of the card, A | Memory of the card, B | Private memory of the process |
|---|---:|---:|---|
| After the first batch | 553 MB | 373 to 376 MB | |
| After the idle release | 553 MB | 9 to 12 MB | |
| After the change to the CPU | 695 MB | 9 to 12 MB | 280 to 450 MB more than before |
| After the engine dropped the model | 9 to 12 MB | 9 to 12 MB | |

- With the query on the CPU, the idle release of the indexing session alone gives the
  memory of the card back.
- In A the query session stays on the card until the engine drops the model, which it
  does right after the change (`release_lost_accelerator`).

## The speed test, for all models

Nine rounds, median in ms. The first round of run 1 ran on a busy CPU.

| Model | CPU | Card | Verdicts |
|---|---|---:|---|
| Text | 249 to 377 (646) | 777 to 804 (970) | CPU 9 |
| Reranker | 171 to 257 (191) | 472 to 477 (558) | CPU 9 |
| OCR | 269 to 662 (1,227) | 429 to 435 (437) | tie 5, card 3, CPU 1 |

OCR loses much less on this card than the text model. So on a card on which the text model
is only a little slower than on the CPU, OCR can be faster on the card, and the change
takes it away until the next start (decision D5).
