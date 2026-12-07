PACIFIC INSTITUTE OF TECHNOLOGY - DEPARTMENT OF ELECTRICAL ENGINEERING
MASTER OF SCIENCE DISSERTATION
Author: Claire Bennett   Advisor: Prof. Arthur Lin   Date: 06/2024
Title: Predictive Battery Dispatch and Degradation-Aware Control in Islanded Solar Microgrids

1. Problem Statement
Remote islanded microgrids rely heavily on photovoltaic arrays paired with lithium-iron-phosphate (LFP) battery banks. Naive greedy charging accelerates calendar and cyclic cell degradation during high-irradiance summer afternoons. This work formulates a rolling-horizon mixed-integer convex controller that balances diesel backup avoidance against state-of-health preservation.

2. Cell Aging Model
Capacity fade is modeled as a separable function of depth-of-discharge, average state-of-charge, and cell temperature measured at the rack manifold. Operating above 85% state-of-charge at 38 degrees Celsius doubles the yearly SEI layer growth rate compared to a 20% to 75% cycling window.

3. Irradiance Forecasting Pipeline
Short-term cloud transients are predicted 15 to 120 minutes ahead using sky-imager optical flow vectors combined with local pyranometer telemetry. Quantile regression outputs P10, P50, and P90 solar generation envelopes that feed directly into the chance-constrained optimizer.

4. Field Trial Results
Over a 9-month deployment on a 250 kWh community microgrid, the degradation-aware controller cut diesel generator runtime by 31% while reducing estimated annual capacity loss from 4.8% to 2.9%. Inverter round-trip efficiency averaged 91.4% across 180 full-equivalent cycles.

5. Discussion
The controller requires less than 40 milliseconds per 5-minute dispatch step on a fanless industrial gateway, making it practical for off-grid deployments without cloud connectivity.
