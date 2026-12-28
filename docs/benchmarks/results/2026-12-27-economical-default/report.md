# 2026-12-27 — indexing: the economical default in the whole engine

| Field | Value |
|---|---|
| Work package / spec | Plan [2026-12-27-economical-and-full-speed-modes](../../../plans/2026-12-27-economical-and-full-speed-modes/plan.md), end of Wave 3; SPEC-0007 R2, R77, R78 |
| Hypothesis | With the thread plan of [ADR-0125](../../../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), the default mode needs at most 40 % of the power of before, no more energy for each file, and leaves the dedicated card alone |
| Gate(s) | S5 (reported) |
| Decision | Keep the plan of ADR-0125. Energy, card, and cores meet their targets. **The target for the power is missed: 54 % instead of 40 %.** S5 is better in the default mode and still missed |
| Commit | Now: `989c6439`. Before: `65f9e71e`, from the [report of Wave 2](../2026-12-27-indexing-modes/report.md) |
| Config hash | none; the models that ship (text `bekko-a8m`) |
| Hardware tier | T2 workstation: Intel Core Ultra 7 270K Plus (8 performance and 16 efficient cores, 24 logical processors), RTX 3090, Windows 11 |

## 1. Setup

- `seeky-bench modes --work engine`: a new index of the same 901 files as in the report of Wave 2 (corpus `sdc-s`, without PDF files and pictures), 4 cases in 5 rounds in
  a random order, 3 accepted runs each. 4 runs were rejected, because the power at rest moved by more than 8 W. The section 1 of that report explains the terms.
- The numbers of before are those of Wave 2, measured on the same day on the same computer. The two programs did not take turns in one session.
- Values are the median, with the range of the 3 runs in brackets. All runs: [`runs.json`](runs.json); the table of the script: [`summary.md`](summary.md).

## 2. Results

### The whole engine

| Mode, choice of the processor | | Files/s | Processor, above rest | Card, above rest | Processor, 1,000 files | Card, 1,000 files | On efficient cores |
|---|---|---:|---:|---:|---:|---:|---:|
| Default, CPU | before | 82.7 | 69 (68 to 70) W | 1 W | 824 (810 to 841) J | not used | 36 % |
| | **now** | 57.9 | **38** (37 to 38) W | 1 W | **649** (647 to 649) J | not used | **98 %** |
| Default, WebGPU | before | 84.0 | 19 (18 to 19) W | 86 (85 to 86) W | 221 (211 to 223) J | 1,019 (1,001 to 1,027) J | not of interest |
| | **now** | 57.9 | 36 (32 to 36) W | **3** (1 to 4) W | 614 (553 to 629) J | **49** (22 to 65) J | 97 % |
| Full speed, CPU | before | 83.2 | 72 (71 to 74) W | 0 W | 863 (850 to 900) J | not used | 59 % |
| | now | 82.7 | 73 (71 to 74) W | 0 W | 877 (863 to 902) J | not used | 56 % |
| Full speed, WebGPU | before | 84.9 | 20 (18 to 20) W | 85 (78 to 90) W | 233 (208 to 235) J | 1,018 (919 to 1,037) J | not of interest |
| | now | 84.6 | 19 (15 to 21) W | 86 (65 to 87) W | 229 (179 to 249) J | 1,014 (757 to 1,054) J | not of interest |

### A search while Seeky indexes (S5)

The same 12 runs as in Wave 2: `seeky-bench perf`, hybrid stage, 1,200 searches in each run.

| Mode | Search | p95 while indexing, before | now | Ratio before | Ratio now (budget 1.5) |
|---|---|---:|---:|---:|---:|
| Default | known | 15.8 (15.6 to 15.9) ms | 14.1 (13.9 to 14.2) ms | 2.6 (2.6 to 2.7) | **2.3** (2.3 to 2.3) |
| Default | new | 16.7 (15.8 to 17.3) ms | 13.2 (13.1 to 13.5) ms | 2.5 (2.4 to 2.6) | **2.0** (2.0 to 2.1) |
| Full speed | known | 15.2 (15.0 to 15.9) ms | 16.2 (15.2 to 16.4) ms | 2.5 (2.4 to 2.8) | 2.6 (2.5 to 2.7) |
| Full speed | new | 18.4 (17.7 to 18.7) ms | 18.4 (18.2 to 19.0) ms | 2.8 (2.7 to 2.9) | 2.8 (2.8 to 2.9) |

All values: [`search-while-indexing.json`](search-while-indexing.json).

## 3. Analysis

- **The two modes differ now.** The default mode has about half the power of full speed and needs 26 % less energy for the same files. It takes 1.4 times as
  long.
- **The power misses its target** because the old default was already waiting much of the time. In the engine it kept 4.1 cores busy with 12 threads, and the text
  model alone 8.1. So the engine drew 69 W and the model alone 119 W. The new default keeps 3.7 of its 4 cores busy. Against the model alone the
  same 4 threads need 28 %.
- **With WebGPU the default mode needs about half the energy** (663 against 1,239 J for 1,000 files, processor and card together), because the card is not woken for a
  load that keeps it waiting. The energy of the card was measured too small in both reports
  ([correction](../2026-12-27-indexing-modes/report.md#the-graphics-card-and-the-whole-engine-as-it-is-today)); with the power before each run as the only rest it is
  682 against 1,295 J.
- **The default saves power, heat, and noise more than energy.** The table leaves out what the computer needs at rest. With it, 1,000 files on the CPU need 1,017
  instead of 1,102 J of the processor (8 % less), and with the idle card added 1,486 instead of 1,417 J, because the work takes longer. So the energy is
  saved in full only on a computer that is on anyway. With WebGPU it is 1,500 instead of 1,877 J, all counted.
- **Full speed is not faster yet.** The threads are there, but the engine gives the model one window at a time. That is the work of Wave 4.
- Windows followed the request for efficient cores: 94 to 99 % of the work ran there.

Threats to validity: one computer, one corpus, and no laptop on battery. The numbers of before come from an earlier session of the same day.
The repairs of the code review that followed `989c6439` change what happens when the mode, the power source, or a setting changes, and nothing within a mode.

## 4. Decision and follow-ups

- ADR-0125 stays as it is. By proportion, the target for the power would need about 3 threads, and a first index would then take about twice as long as before.
  Nobody measured that.
- Wave 4 has to make full speed fast, and S5.1 measures everything again, with both programs in turns.

## 5. Reproduction

As in section 5 of the [report of Wave 2](../2026-12-27-indexing-modes/report.md), with a release build of `989c6439`. The cases are in `runs.json`.
