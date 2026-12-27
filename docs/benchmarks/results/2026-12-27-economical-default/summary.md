| case | accepted runs | served by | units/s | package W above rest | card W above rest | package J per 1,000 units | card J per 1,000 units | busy cores | busy P above rest | busy E above rest |
|---|---|---|---|---|---|---|---|---|---|---|
| engine cpu default | 3 | cpu | 57.9 (57.6 to 58.1) | 37.6 (37.3 to 37.7) | 1.35 (0.12 to 2.01) | 649.0 (647.1 to 649.4) | 23.2 (2.10 to 35.0) | 3.67 (3.65 to 3.72) | 0.08 (0.05 to 0.26) | 3.80 (3.75 to 3.90) |
| engine cpu full | 3 | cpu | 82.7 (82.3 to 83.4) | 73.2 (71.4 to 74.3) | 0.34 (-0.09 to 1.29) | 877.2 (863.2 to 902.3) | 4.04 (-1.04 to 15.6) | 4.45 (4.24 to 4.46) | 2.06 (1.99 to 2.10) | 2.68 (2.50 to 2.72) |
| engine webgpu default | 3 | cpu | 57.9 (57.9 to 58.1) | 35.7 (32.1 to 36.4) | 2.83 (1.28 to 3.76) | 614.0 (553.3 to 629.3) | 48.7 (22.1 to 64.9) | 3.71 (3.63 to 3.71) | 0.10 (0.03 to 0.14) | 3.55 (3.39 to 3.64) |
| engine webgpu full | 3 | cpu+webgpu | 84.6 (82.7 to 85.2) | 19.4 (15.3 to 20.6) | 85.8 (64.5 to 87.2) | 228.8 (179.1 to 249.3) | 1013.5 (756.9 to 1054.2) | 0.84 (0.83 to 0.85) | 0.74 (0.72 to 0.75) | 0.45 (0.11 to 0.50) |

Values are the median and the range of the accepted runs.

- Date: 2026-12-27
- Rejected runs: 4
- Settings: rounds 3, max_minutes 15.0, quiet_watts 60, drift_watts 8, seed 20261227
- Case engine cpu default: `--work engine --backend cpu --mode default --folder folder`
- Case engine cpu full: `--work engine --backend cpu --mode full --folder folder`
- Case engine webgpu default: `--work engine --backend webgpu --mode default --folder folder`
- Case engine webgpu full: `--work engine --backend webgpu --mode full --folder folder`
