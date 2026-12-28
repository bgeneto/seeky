# All cases

Values are the median and the range of the accepted runs. W are above the power at rest before and after the run; kJ are for 1,000 files. Made by a script from `runs.json`.

| Case | Runs | Files/s | Processor W | Card W | Processor kJ | Card kJ | Both, kJ | Both with the power at rest, kJ | Busy cores | On efficient cores |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| text cpu default before | 2 | 84.6 (82.1 to 87.2) | 71.6 (69.8 to 73.3) | 0.061 (-0.094 to 0.217) | 0.846 (0.841 to 0.851) | 0.001 (-0.001 to 0.002) | 0.846 (0.843 to 0.849) | 1.43 (1.43 to 1.43) | 4.04 (4.01 to 4.06) | 34 % |
| text cpu default now | 5 | 59.9 (59.9 to 60.2) | 35.0 (32.2 to 40.0) | 0.572 (0.269 to 21.422) | 0.585 (0.535 to 0.665) | 0.009 (0.004 to 0.358) | 0.656 (0.545 to 0.942) | 1.50 (1.42 to 1.86) | 3.70 (3.64 to 3.75) | 97 % |
| text cpu full before | 2 | 82.9 (82.7 to 83.0) | 74.1 (73.2 to 75.1) | 0.657 (-0.005 to 1.319) | 0.894 (0.881 to 0.908) | 0.008 (-0.000 to 0.016) | 0.902 (0.881 to 0.924) | 1.50 (1.48 to 1.51) | 5.56 (5.08 to 6.03) | 61 % |
| text cpu full now | 2 | 179 (179 to 179) | 144 (141 to 146) | 0.703 (0.105 to 1.301) | 0.803 (0.788 to 0.818) | 0.004 (0.001 to 0.007) | 0.807 (0.795 to 0.819) | 1.08 (1.05 to 1.11) | 13.7 (13.5 to 14.0) | 63 % |
| text cpu full wave 3 | 2 | 83.5 (82.8 to 84.2) | 73.9 (72.0 to 75.7) | -0.772 (-1.399 to -0.146) | 0.885 (0.856 to 0.914) | -0.009 (-0.017 to -0.002) | 0.876 (0.839 to 0.912) | 1.47 (1.43 to 1.51) | 4.44 (4.28 to 4.61) | 57 % |
| text webgpu default before | 2 | 82.4 (81.9 to 83.0) | 30.6 (23.0 to 38.2) | 97.9 (90.5 to 105.2) | 0.371 (0.280 to 0.461) | 1.19 (1.10 to 1.27) | 1.56 (1.39 to 1.73) | 2.17 (2.00 to 2.34) | 0.986 (0.963 to 1.009) | 50 % |
| text webgpu default now | 2 | 60.0 (59.5 to 60.4) | 35.1 (34.6 to 35.7) | 1.08 (1.00 to 1.15) | 0.586 (0.582 to 0.590) | 0.018 (0.017 to 0.019) | 0.604 (0.599 to 0.609) | 1.50 (1.49 to 1.51) | 3.68 (3.68 to 3.69) | 97 % |
| text webgpu full before | 2 | 84.2 (84.0 to 84.4) | 19.9 (19.6 to 20.2) | 86.4 (85.3 to 87.6) | 0.237 (0.233 to 0.240) | 1.03 (1.01 to 1.04) | 1.26 (1.25 to 1.28) | 1.86 (1.82 to 1.89) | 0.903 (0.890 to 0.916) | 26 % |
| text webgpu full now | 2 | 261 (256 to 266) | 26.5 (25.0 to 28.0) | 127 (123 to 130) | 0.101 (0.098 to 0.105) | 0.485 (0.461 to 0.508) | 0.586 (0.567 to 0.605) | 0.781 (0.752 to 0.811) | 1.56 (1.55 to 1.58) | 19 % |
| text webgpu full wave 3 | 2 | 84.7 (83.6 to 85.9) | 21.0 (21.0 to 21.1) | 89.7 (86.3 to 93.1) | 0.248 (0.244 to 0.252) | 1.06 (1.03 to 1.08) | 1.31 (1.28 to 1.33) | 1.89 (1.84 to 1.94) | 0.899 (0.868 to 0.931) | 33 % |
| mixed cpu default before | 1 | 3.79 (one run) | 104 (one run) | -1.45 (one run) | 27.4 (one run) | -0.383 (one run) | 27.0 (one run) | 40.0 (one run) | 7.09 (one run) | 37 % |
| mixed cpu default now | 2 | 1.75 (1.75 to 1.75) | 35.9 (35.7 to 36.1) | 1.38 (1.27 to 1.49) | 20.5 (20.4 to 20.6) | 0.789 (0.727 to 0.851) | 21.3 (21.3 to 21.3) | 47.1 (46.8 to 47.3) | 3.53 (3.52 to 3.53) | 98 % |
| mixed cpu full before | 2 | 4.45 (4.33 to 4.56) | 124 (120 to 127) | -0.720 (-2.527 to 1.088) | 27.8 (27.7 to 27.9) | -0.152 (-0.554 to 0.251) | 27.7 (27.4 to 27.9) | 39.4 (38.8 to 40.0) | 11.9 (11.7 to 12.1) | 63 % |
| mixed cpu full now | 2 | 4.80 (4.80 to 4.80) | 135 (135 to 136) | -0.414 (-1.548 to 0.720) | 28.1 (28.0 to 28.3) | -0.086 (-0.323 to 0.150) | 28.1 (27.9 to 28.2) | 38.5 (38.4 to 38.5) | 12.7 (12.6 to 12.7) | 63 % |
| mixed cpu full wave 3 | 1 | 4.58 (one run) | 130 (one run) | 1.01 (one run) | 28.5 (one run) | 0.220 (one run) | 28.7 (one run) | 39.3 (one run) | 12.1 (one run) | 63 % |
| mixed webgpu default before | 1 | 9.03 (one run) | 19.2 (one run) | 195 (one run) | 2.13 (one run) | 21.6 (one run) | 23.7 (one run) | 29.5 (one run) | 0.495 (one run) | 14 % |
| mixed webgpu default now | 2 | 1.75 (1.75 to 1.75) | 32.7 (31.9 to 33.4) | 0.221 (-0.085 to 0.527) | 18.7 (18.2 to 19.1) | 0.126 (-0.048 to 0.301) | 18.8 (18.5 to 19.1) | 47.2 (46.7 to 47.6) | 3.53 (3.53 to 3.53) | 100 % |
| mixed webgpu full before | 2 | 9.04 (9.02 to 9.07) | 18.4 (16.8 to 20.0) | 195 (194 to 196) | 2.03 (1.85 to 2.22) | 21.5 (21.5 to 21.6) | 23.6 (23.4 to 23.7) | 29.4 (29.1 to 29.7) | 0.512 (0.507 to 0.517) | 18 % |
| mixed webgpu full now | 1 | 9.48 (one run) | 20.5 (one run) | 198 (one run) | 2.16 (one run) | 20.9 (one run) | 23.0 (one run) | 28.1 (one run) | 0.513 (one run) | 21 % |
| mixed webgpu full wave 3 | 2 | 9.10 (9.03 to 9.18) | 21.1 (20.3 to 21.9) | 195 (194 to 195) | 2.32 (2.21 to 2.42) | 21.4 (21.2 to 21.5) | 23.7 (23.4 to 23.9) | 29.8 (29.4 to 30.2) | 0.509 (0.506 to 0.512) | 35 % |
| scans cpu default before | 2 | 0.179 (0.179 to 0.179) | 58.1 (53.6 to 62.7) | 0.532 (-0.960 to 2.025) | 325 (300 to 350) | 2.97 (-5.38 to 11.31) | 328 (295 to 361) | 612 (608 to 616) | 3.84 (3.79 to 3.88) | 28 % |
| scans cpu default now | 2 | 0.123 (0.123 to 0.124) | 28.9 (28.7 to 29.2) | 1.41 (1.34 to 1.47) | 234 (234 to 235) | 11.4 (10.8 to 12.0) | 246 (246 to 246) | 629 (604 to 654) | 2.68 (2.67 to 2.69) | 95 % |
| scans cpu full before | 2 | 0.188 (0.187 to 0.189) | 69.3 (69.0 to 69.6) | 0.820 (0.338 to 1.302) | 368 (368 to 368) | 4.35 (1.80 to 6.89) | 372 (370 to 375) | 622 (612 to 632) | 5.44 (5.44 to 5.45) | 56 % |
| scans cpu full now | 2 | 0.214 (0.213 to 0.216) | 72.5 (72.1 to 72.9) | 0.694 (0.399 to 0.989) | 338 (338 to 339) | 3.23 (1.88 to 4.59) | 342 (341 to 343) | 588 (582 to 595) | 6.16 (6.11 to 6.21) | 52 % |
| scans webgpu default before | 1 | 0.199 (one run) | 21.7 (one run) | 72.4 (one run) | 109 (one run) | 364 (one run) | 473 (one run) | 723 (one run) | 0.789 (one run) | 22 % |
| scans webgpu default now | 2 | 0.125 (0.124 to 0.126) | 27.1 (26.3 to 27.9) | -1.12 (-2.21 to -0.03) | 217 (209 to 226) | -8.90 (-17.53 to -0.27) | 208 (191 to 225) | 606 (603 to 609) | 2.69 (2.67 to 2.71) | 99 % |
| scans webgpu full before | 2 | 0.200 (0.199 to 0.201) | 20.8 (20.6 to 21.0) | 74.4 (74.4 to 74.5) | 104 (103 to 106) | 373 (371 to 375) | 477 (473 to 481) | 744 (729 to 759) | 0.802 (0.796 to 0.809) | 18 % |
| scans webgpu full now | 2 | 0.225 (0.225 to 0.225) | 19.9 (18.2 to 21.7) | 74.5 (73.8 to 75.1) | 88.7 (80.9 to 96.5) | 331 (328 to 335) | 420 (416 to 424) | 654 (653 to 655) | 0.855 (0.850 to 0.861) | 8 % |

Rejected runs: 4 (mixed webgpu full now: the power at rest moved from 20.8 W to 29.8 W; mixed cpu default before: the card at rest moved from 33.8 W to 24.7 W; mixed webgpu default before: the power at rest moved from 31.2 W to 20.0 W; text cpu default now: the power at rest moved from 22.5 W to 35.5 W).
