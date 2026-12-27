# Measurements behind the plan (2026-12-27)

Evidence for a plan, taken with a program that is not in the repository. **Not a benchmark report**: few runs, one machine, and other programs were
running. S2.4 and S2.5 replace it. No number here may be used to claim that something is faster.

## Setup

- Desktop with 24 cores and 24 logical processors, Windows 11, power plan "High performance", RTX 3090 (driver 32.0.16.1088). Windows reports 8 cores of
  class 1 (performance: 0, 1, 10 to 13, 22, 23) and 16 of class 0 (efficient).
- Product code of `f6633d09`, release build without link-time optimization, the deployed text model, ONNX Runtime 1.32.0, WebGPU pack 0.6.0-seeky.2.
- Files: parts of the generated corpus `sdc-s`, without PDF and pictures. OCR was measured only for section 4.
- Power of the processor: the counter `Energy Meter(RAPL_Package0_PKG)` of Windows. Card: the energy counter of NVML. "Above idle" subtracts the
  power just before (and, where it says so, after) the run.
- Text model alone: the same 128 passages of 900 to 1,400 characters again and again, for 4 to 7 s after a warm-up.

## 1. The two modes in the whole engine

Fresh index for each run, in the order default, full, full, default. The second default run with the GPU was cut off by a time limit and is missing.

| Processor | Files | Mode | Time | Processor time | Card | Processor package |
|---|---:|---|---:|---:|---:|---:|
| GPU | 2,703 | default | 39.1 s | 215 s | 101 W | 67 W |
| GPU | 2,703 | full | 38.2 s | 274 s | 98 W | 81 W |
| GPU | 2,703 | full | 37.7 s | 267 s | 98 W | 84 W |
| CPU | 901 | default | 13.1 s | 148 s | 26 W | 127 W |
| CPU | 901 | full | 21.5 s | 465 s | 29 W | 133 W |
| CPU | 901 | full | 32.1 s | 586 s | 26 W | 161 W |
| CPU | 901 | default | 13.8 s | 159 s | 25 W | 97 W |

The 901 files are every third one of the larger set. The time per file is about the same on the CPU and with the card.

## 2. The text model on the card

| Threads | Spinning | Share of the time at work | Passages/s | Cores busy | Card |
|---:|---|---:|---:|---:|---:|
| 12 (default today) | yes | 100 % | 185, 182, 188 | 10.4 to 10.8 | 225 to 232 W |
| 24 (full speed today) | yes | 100 % | 138 | 13.4 | 211 W |
| 4 | yes | 100 % | 190 | 3.2 | 229 W |
| 2 | yes | 100 % | 191 | 1.2 | 231 W |
| 1 | yes | 100 % | 193 | 0.2 | 233 W |
| 12 | no | 100 % | 193 | 0.2 | 231 W |
| 4 | no | 100 % | 193 | 0.2 | 230 W |
| 12 | yes | 50 % | 76 | 5.4 | 184 W |
| 12 | yes | 20 % | 35 | 2.2 | 149 W |
| 12 | yes | 5 % | 9 | 0.6 | 67 W |

Energy of the card above idle for 1,000 passages: about 1,100 J at 100 %, 2,060 J at 50 %, 3,550 J at 20 %. The card rests at 26 W and needs 3 to 6 s to
get there after the last batch. An application that indexed a real folder at the same time kept it at 107 W with 27 % use.

## 3. The text model on the CPU: threads, cores, spinning

"Before" is the power of the package just before the run. Where it is high, another program was busy, and the power of the run says nothing; those cells
are empty. Busy cores are the busy time of each logical processor minus the same just before, so a busy machine can give negative values.

Threads and spinning. EcoQoS was set for the whole process here, with idle priority:

| Threads | Spinning | EcoQoS | Passages/s | Before | Above idle | Energy per 1,000 |
|---:|---|---|---:|---:|---:|---:|
| 12 | yes | no | 64.6 | 69 W (mean) | 112 W | 1,737 J |
| 12 | yes | no | 66.9 | 69 W (mean) | 118 W | 1,769 J |
| 12 | yes | no | 68.4 | 61 W | 105 W | 1,541 J |
| 24 | yes | no | 58.4 | 69 W (mean) | 97 W | 1,668 J |
| 24 | yes | no | 60.6 | 69 W (mean) | 100 W | 1,647 J |
| 24 | yes | no | 67.4 | 55 W | 122 W | 1,808 J |
| 8 | yes | no | 59.6 | 69 W (mean) | 105 W | 1,766 J |
| 4 | yes | no | 42.2 | 69 W (mean) | 53 W | 1,260 J |
| 2 | yes | no | 24.3 | 69 W (mean) | 49 W | 2,011 J |
| 12 | no | no | 71.0 | 58 W | 88 W | 1,243 J |
| 12 | yes | yes | 58.4 | 69 W (mean) | 74 W | 1,274 J |
| 12 | yes | yes | 59.5 | 54 W | 80 W | 1,344 J |
| 12 | no | yes | 58.5 | 49 W | 75 W | 1,281 J |
| 6 | no | yes | 40.0 | 48 W | 49 W | 1,227 J |
| 4 | yes | yes | 29.4 | 69 W (mean) | 30 W | 1,036 J |
| 4 | yes | yes | 29.0 | 51 W | 65 W | 2,235 J |
| 4 | no | yes | 26.9 | 144 W | | |

"Mean" is the mean of one measurement before and one after the whole series (73 and 65 W). The second run with 4 spinning threads has the same speed at
twice the power of the first, so another program was probably busy; the plan does not use it.

Requests made for each thread, one run each. "CPU Sets" is a preference and not a limit:

| Threads | Spinning | Request | Passages/s | Performance | Efficient | Before | Above idle |
|---:|---|---|---:|---:|---:|---:|---:|
| 12 | yes | none (default today) | 69.7 | 6.4 | 5.1 | 59 W | 110 W |
| 24 | yes | none (full speed today) | 61.0 | 1.1 | 9.4 | 170 W | |
| 24 | no | none | 72.4 | 2.3 | 7.3 | 136 W | |
| 8 | no | none | 59.8 | 3.1 | -1.6 | 82 W | |
| 8 | no | CPU Sets: performance | 63.3 | 6.3 | 1.2 | 31 W | 113 W |
| 8 | no | CPU Sets: performance, high quality | 55.5 | 2.7 | 3.4 | 116 W | |
| 8 | no | EcoQoS | 44.9 | -0.5 | 6.1 | 123 W | |
| 8 | no | CPU Sets: efficient | 48.8 | -4.7 | 3.4 | 145 W | |
| 8 | no | both | 47.8 | 1.2 | 6.6 | 39 W | 66 W |
| 16 | no | CPU Sets: efficient | 58.8 | -3.2 | -3.3 | 220 W | |
| 4 | no | EcoQoS | 29.9 | 0.2 | 3.1 | 89 W | |
| 4 | no | CPU Sets: efficient | 31.6 | -0.5 | 3.5 | 49 W | 21 W |
| 4 | no | both | 29.6 | 0.0 | 3.5 | 94 W | |
| 4 | no | both (repeated later) | 29.7 | -0.1 | 3.7 | 72 W | 29 W |

Attempts to repeat the whole table with a quiet machine accepted almost no run, because other programs were building all the time. The placement of the
rows with a high "before" is an indication only.

## 4. Before and after S1.1 and S1.2

The same program built from `cc72052f` and from the change, alternating, 3 rounds of 3 s each, 12 threads asked for. Median and range. The OCR ran on 6
pages of printed text at 150 dots per inch, drawn from the public corpus. "Busy cores" is the processor time of the process per second.

| Work | Rate before | Rate after | Busy cores before | Busy cores after |
|---|---:|---:|---:|---:|
| Text model, card (passages/s) | 185 (185 to 188) | 188 (184 to 191) | 10.6 (10.5 to 10.7) | 0.2 (0.2 to 0.3) |
| Text model, CPU (passages/s) | 68 (66 to 69) | 70 (69 to 71) | 11.9 (11.9 to 11.9) | 8.8 (8.7 to 8.8) |
| OCR, card (pages/s) | 3.24 (3.23 to 3.26) | 3.25 (3.24 to 3.28) | 0.8 (0.8 to 0.8) | 0.8 (0.8 to 0.8) |
| OCR, CPU (pages/s) | 2.66 (2.54 to 2.72) | 2.66 (2.62 to 2.69) | 22.4 (22.0 to 22.6) | 4.1 (4.1 to 4.2) |

The speed is the same within the ranges. OCR has two models with a pool of threads each, so 24 threads were spinning for the work of 4: OCR may need far
fewer than 12 threads (for S2.5).

Mean power of the processor package during the runs, other programs included:

| Work | Before | After |
|---|---:|---:|
| Text model, card | 94 to 96 W | 52 to 90 W |
| Text model, CPU | 164 to 179 W | 147 to 163 W |
| OCR, card | 50 to 59 W | 50 to 87 W |
| OCR, CPU | 149 to 154 W | 105 to 122 W |

## 5. After S1.2: the whole engine, and more threads

The whole engine on the CPU, 901 files of `sdc-s` of all formats (729 have text to index; not the files of section 1), a fresh index for each run, in
this order. Other programs were running.

| Build | Mode | Time | Processor time | Busy cores |
|---|---|---:|---:|---:|
| before | default | 15.0 s | 165 s | 10.9 |
| after | default | 11.6 s | 47 s | 4.0 |
| after | full | 11.3 s | 46 s | 4.1 |
| before | full | 21.4 s | 458 s | 21.4 |
| after | full | 13.2 s | 48 s | 3.7 |
| after | default | 12.5 s | 47 s | 3.8 |

Threads without spinning, 3 rounds of 2.5 s, median and range. Builds of other programs ran at the same time, so the rates are lower than in section 4:

| Threads | Text model, passages/s | Busy cores | OCR, pages/s | Busy cores |
|---:|---:|---:|---:|---:|
| 4 | | | 1.82 (1.57 to 1.91) | 2.6 |
| 8 | 52.8 (47.7 to 57.8) | 6.2 | 2.20 (1.89 to 2.35) | 3.9 |
| 12 | 59.3 (57.3 to 63.8) | 8.5 | 2.18 (2.05 to 2.49) | 4.5 |
| 24 | 75.3 (73.6 to 75.4) | 14.5 | 2.43 (2.38 to 2.65) | 5.9 |

## Limits

- Runs of 4 to 7 s; the counter of the whole package includes all other programs.
- Placement was set for the threads of the runtime and for the calling thread, not for the other threads of the engine. The whole engine was not run
  with placement.
- No processor with one class, no notebook, no Windows 10, no Linux, no macOS.
