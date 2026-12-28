# ADR-0125 — The default mode is economical, and full speed uses the whole computer

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation; the reviewer asked for twelve changes, which were made before)
- **Date:** 2026-12-27
- **Supersedes in part:** [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md) (item 4: the CPU-share cap and the larger batches), [ADR-0053](0053-webgpu-replaces-cuda.md) (decision 8, in part: the switch for background indexing is on once the pack is installed), [ADR-0103](0103-the-cpu-takes-over-from-a-busy-card.md) (decision 4, its sentence "Indexing stays where the user put it", for a dedicated card in the default mode)
- **Related:** [ADR-0012](0012-two-themes-minimal-ui-en-pt.md), [ADR-0016](0016-cpu-first-npu-ready-execution.md), [ADR-0061](0061-speed-test-methodology-and-auto-tie-rule.md), [ADR-0073](0073-first-run-webgpu-and-onboarding-calibration.md) (decision 9), [ADR-0126](0126-the-first-index-is-timed-at-full-speed.md), SPEC-0007 R2, R3, R32, R77 and R78, SPEC-0009 R22, SPEC-0012 R8, R9 and R71, SPEC-0014 R83, SPEC-0017 R18, plan `2026-12-27-economical-and-full-speed-modes`

## Context

The maintainer saw no difference between the default mode and full speed, and wants one that
counts: a default that needs much less energy, CPU, and GPU, and a full speed that makes real
use of them. The measurements agree with the observation. The whole engine indexes the same
number of files per second in both modes, on the processor and with the graphics card.

ADR-0025 asked for a cap on the CPU share and a background priority. Neither reached the
product: the cap has no caller, and no thread has a lower priority. A cap would also save the
wrong way, by working and resting at full clock.

Many processors have two kinds of cores. Windows says which core is which, and moves a thread
that asks for EcoQoS to the efficient ones. Others have one kind, and there EcoQoS lowers the
clock.

## Decision

1. **Each mode has a thread plan**: a number of threads, the cores they should use, and a
   quality of service. One pure function makes it from what the system reports about the
   processor. It never looks at the brand or the model.

   | Indexing on the processor | Default | Full speed |
   |---|---|---|
   | Two or more kinds of cores | At most 4 threads, one for each physical efficient core, with EcoQoS | One thread for each physical core, high quality of service, performance cores first |
   | One kind, or unknown | At most 4 threads and at most half of the physical cores, at least 1, with EcoQoS | One thread for each physical core, high quality of service |

   Work on an accelerator has one thread in each mode, with the quality of service of the mode.
   The number is that of the threads inside each indexing session of a model, which is what was
   measured; it is not a limit for the whole program.
2. **All indexing work takes the cores, the quality of service, and the priority of the plan**: the
   threads of the models, of the lanes, of the walk of the folders, and of the ingest. How many
   threads the walk has does not change (SPEC-0007 §4.7). In the default mode the priority is
   below normal, never the idle priority: an idle thread that holds a lock could stop a search.
   The threads of searches, of the store writer, and of the window never follow the plan.
3. **The engine asks, and then looks.** In the default mode on a processor with two or more
   kinds of cores it notes on which kind its lanes run. If fewer than 80 % of the first 64 samples
   since the mode began are on efficient cores, it names these cores with CPU Sets until the mode
   ends. The share is in the local log and in Diagnostics.
4. **The default mode leaves a dedicated graphics card alone**, for text and for OCR, also when
   the user chose WebGPU in Settings. The card serves searches, and indexing at full speed. The
   switch "Use the GPU for background indexing" allows more, on AC power as before. It is off
   unless the user turned it on; a stored value stays. An integrated card keeps the measured rule
   of `Auto`.
5. **There is no CPU-share cap and no larger batch at full speed.** Both leave the rules, the
   settings, and the status.
6. **For indexing, the speed test measures the processor with the plan of full speed**, because
   `Auto` asks whether a card is faster than the processor can be. For searches it measures the
   threads of a search, as before. Stored records stay valid; the comparison on real batches
   (ADR-0103) corrects one that is far off, and it uses the threads in force.

Both modes keep search first (S5), and the rules on memory, on battery, and on the end of full
speed do not change.

## Consequences

- **Measured with the models alone, above the power at rest**, the default needs 28 % (text) and 39 %
  (OCR) of the processor power of the default before, and 24 % (text) and 38 % (OCR) less energy for
  each passage or page. The engine as a whole is measured when it follows the plan.
- **The energy is saved only on a computer that is on anyway.** With the power at rest counted, text
  needs the same as before (612 and 603 J for 1,000 passages), and OCR 14 % less. What the default
  gives there is less heat, less noise, and free cores.
- It takes longer: 38 % of the passages and 63 % of the pages per second. The first index of a large
  folder is where people notice it, and the page of the folders offers full speed there.
- **Full speed misses one target of the plan for OCR**: 1.7 times the new default, and not 2. More
  threads do not help; the plan prepares the next page while one is recognized. For text it is 3.3
  times.
- Contracts: the stored switch stays valid. The status loses `cpu_share_percent`; an older payload with
  it still loads. `index.summary` only gains a field. The database and the index do not change.
- Whoever used the card for background indexing without touching the switch gets a slower and
  quieter default after the update. The changelog and the user guide say so.
- Full speed needs more power than before. That is what it is for, and it ends by itself.
- **When the card always has work, it needs less energy for a passage of text than 4 efficient
  cores** (341 against 411 J for 1,000). In the engine it mostly waits, and then it needs more (about 1,300
  against 824 J for 1,000 files, compared with the default before). The final report of the plan
  compares again. If the engine learns to keep the card at work, a new ADR may change decision 4
  for text.
- On Linux and macOS a thread cannot ask for its cores yet. They get the number of threads, the rule
  on the card, and nothing else.
- Forbidden: a list of processor models; an affinity mask; EcoQoS for the whole process; a work-and-rest
  cycle to hold a share; a dedicated card in the default mode without the switch.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Connect the CPU-share cap as it was specified | Work and rest at full clock is the expensive way to be slow |
| 6 or 8 efficient threads | The same energy for each passage. 6 threads need 40 % (text, on the limit) and 46 % (OCR) of the power of the default before, 8 need 49 % and 53 %. The goal is at most 40 % for both |
| The card in the default mode, with rests | At half the time at work, each passage costs about 1.9 times the energy (measured) |
| The card for OCR in the default mode | 18,100 to 18,800 J for 1,000 pages, and 9,700 J on 4 efficient cores |
| Full speed on performance cores only | Slower than the default before for text (222 against 238 passages/s). A processor with only 2 of them would have 2 threads |
| A slider for the threads | ADR-0012. Two modes that differ are enough |
| A record of the speed test for each number of threads | Each mode would need its own test, and the comparison on real batches answers the same question |

## Evidence

[Report of 2026-12-27](../benchmarks/results/2026-12-27-indexing-modes/report.md): 72 accepted runs on one
desktop with 8 performance and 16 efficient cores. The cost of rests on the card is in
[measurements.md](../plans/2026-12-27-economical-and-full-speed-modes/measurements.md), section 2. A
processor with one kind of core, a notebook, and Windows 10 were not measured. S5 is missed in both
modes today (2.4 to 2.9; budget 1.5), and this decision must not make it worse.

Correction, 2026-12-27: the energy of the card was measured too small at first (249 J for text, 12,900 to 13,900 J
for OCR, 1,239 J for the engine). The numbers above are the corrected ones of the report. They change no part of the decision: the card costs
more than was known, and the default mode leaves it alone.
