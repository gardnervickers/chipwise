# S1 distance and cusp results

Machine Darwin arm64. Apple M4 Max, 14 (10 Performance and 4 Efficiency), 36 GB. Timings are release planner wall time across fresh workers. RSS is the largest worker peak across the trials. Load averages and phase timings are in JSON.

Field p95 is absolute vertex error in units of nominal spacing. Crest % uses the full interior area with a measured in-band valley-to-valley crest on analytic scanlines. Rows without analytic scanlines use spaced-tile peaks. Residual % measures the entire cut profile, including the valleys on the passes. Cusp height is in µm.

## sphere

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](sphere/h0.json) | 0.062 | 96.7 | 97.0 | 14.7 / 10.3 | 10.02 / 9.08 | 56 / 59 | 0.070 / 0.057 | 0.227 | 91.7 |
| [h1](sphere/h1.json) | 0.199 | 96.6 | 97.0 | 15.3 / 11.2 | 10.05 / 9.15 | 56 / 58 | 0.438 / 0.038 | 0.580 | 101.6 |
| [h2](sphere/h2.json) | 0.036 | 96.6 | 96.9 | 14.9 / 9.7 | 9.99 / 9.09 | 56 / 59 | 0.130 / 0.117 | 0.350 | 116.1 |
| [f](sphere/f.json) | 3.477 | 95.4 | 51.1 | 8.0 / 3.3 | 8.51 / 7.71 | 59 / 62 | 0.126 / 0.023 | 0.253 | 76.2 |
| [mesh](sphere/mesh.json) | 0.023 | 96.5 | 97.1 | 13.2 / 9.6 | 10.31 / 9.09 | 56 / 59 | 0.023 / 0.023 | 0.147 | 97.8 |
| [f2](sphere/f2.json) | 0.919 | 96.5 | 96.8 | 13.1 / 8.8 | 9.55 / 8.67 | 57 / 60 | 0.130 / 0.025 | 0.259 | 82.1 |
| [parallel](sphere/parallel.json) | — | 77.5 | — | 12.4 / — | 10.83 / — | — / — | — / — | — | — |
| [strip-closed-raw-h0](sphere/strip-closed-raw-h0.json) | 0.021 | 96.5 | 97.0 | 15.0 / 9.5 | 9.94 / 9.10 | 56 / 59 | 0.091 / 0.071 | 0.274 | 153.8 |
| [strip-closed-raw-h1](sphere/strip-closed-raw-h1.json) | 0.207 | 96.6 | 96.9 | 13.3 / 10.8 | 10.37 / 9.09 | 56 / 59 | 0.349 / 0.027 | 0.488 | 116.5 |
| [strip-closed-raw-h2](sphere/strip-closed-raw-h2.json) | 0.102 | 96.5 | 96.9 | 14.9 / 11.3 | 10.00 / 9.04 | 56 / 59 | 0.166 / 0.145 | 0.421 | 136.9 |
| [strip-closed-raw-f](sphere/strip-closed-raw-f.json) | 3.631 | 95.0 | 51.6 | 7.9 / 3.3 | 8.49 / 7.71 | 59 / 62 | 0.148 / 0.023 | 0.283 | 76.2 |
| [strip-closed-raw-f2](sphere/strip-closed-raw-f2.json) | 0.977 | 96.5 | 96.8 | 13.1 / 8.8 | 9.52 / 8.68 | 57 / 60 | 0.150 / 0.024 | 0.286 | 73.3 |
| [strip-closed-raw-mesh](sphere/strip-closed-raw-mesh.json) | 0.004 | 96.5 | 96.9 | 12.3 / 10.2 | 10.43 / 9.08 | 56 / 59 | 0.038 / 0.037 | 0.182 | 97.1 |
| [strip-closed-work-h0](sphere/strip-closed-work-h0.json) | 0.069 | 96.6 | 96.9 | 13.9 / 10.5 | 10.18 / 9.06 | 56 / 59 | 0.290 / 0.225 | 0.789 | 285.5 |
| [strip-closed-work-h1](sphere/strip-closed-work-h1.json) | 0.865 | 95.0 | 96.9 | 15.8 / 11.8 | 10.22 / 9.30 | 55 / 58 | 0.829 / 0.029 | 1.141 | 231.2 |
| [strip-closed-work-h2](sphere/strip-closed-work-h2.json) | 0.062 | 96.6 | 96.9 | 14.4 / 10.7 | 10.09 / 9.08 | 56 / 59 | 0.569 / 0.503 | 1.351 | 293.9 |
| [strip-closed-work-f](sphere/strip-closed-work-f.json) | 3.630 | 94.7 | 51.2 | 7.8 / 3.3 | 8.48 / 7.71 | 59 / 62 | 0.296 / 0.031 | 0.614 | 143.9 |
| [strip-closed-work-f2](sphere/strip-closed-work-f2.json) | 0.976 | 96.5 | 96.8 | 13.0 / 8.7 | 9.52 / 8.68 | 57 / 60 | 0.357 / 0.092 | 0.729 | 138.3 |
| [strip-closed-work-mesh](sphere/strip-closed-work-mesh.json) | 0.004 | 96.5 | 96.9 | 12.3 / 10.2 | 10.43 / 9.08 | 56 / 59 | 0.110 / 0.111 | 0.498 | 209.2 |

[91 sweep receipts](sphere/), 0 numerical failures. Each failed row has an SVG with the same stem.

## sphere-apex

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](sphere-apex/h0.json) | 0.094 | 97.6 | 98.6 | 15.0 / 10.6 | 10.01 / 9.03 | 56 / 59 | 0.091 / 0.079 | 0.273 | 125.8 |
| [h1](sphere-apex/h1.json) | 0.354 | 98.4 | 96.7 | 15.3 / 11.0 | 9.99 / 9.12 | 56 / 59 | 0.453 / 0.046 | 0.601 | 130.5 |
| [h2](sphere-apex/h2.json) | 0.059 | 97.4 | 98.6 | 16.8 / 10.8 | 9.73 / 8.95 | 56 / 59 | 0.150 / 0.138 | 0.390 | 137.0 |
| [f](sphere-apex/f.json) | 4.018 | 95.1 | 47.5 | 8.1 / 2.8 | 8.57 / 7.66 | 60 / 63 | 0.144 / 0.040 | 0.290 | 81.5 |
| [mesh](sphere-apex/mesh.json) | 0.067 | 97.2 | 98.3 | 13.6 / 10.9 | 10.26 / 9.07 | 56 / 59 | 0.043 / 0.044 | 0.189 | 93.3 |
| [f2](sphere-apex/f2.json) | 0.970 | 97.9 | 97.9 | 13.0 / 8.7 | 9.53 / 8.66 | 57 / 60 | 0.148 / 0.043 | 0.294 | 91.2 |

[62 sweep receipts](sphere-apex/), 8 numerical failures. Each failed row has an SVG with the same stem.

## ramp

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](ramp/h0.json) | 0.016 | 86.8 | 99.0 | 10.8 / 11.4 | 8.89 / 9.29 | 205 / 205 | 0.019 / 0.014 | 0.064 | 72.8 |
| [h1](ramp/h1.json) | 0.136 | 86.9 | 98.6 | 10.1 / 10.6 | 9.37 / 9.10 | 205 / 205 | 0.424 / 0.065 | 0.524 | 109.7 |
| [h2](ramp/h2.json) | 0.249 | 87.0 | 98.5 | 10.5 / 10.6 | 9.22 / 9.11 | 205 / 206 | 0.072 / 0.067 | 0.170 | 67.8 |
| [f](ramp/f.json) | 6.837 | 76.6 | 81.3 | 7.4 / 7.2 | 9.31 / 8.81 | 212 / 212 | 0.106 / 0.023 | 0.160 | 78.2 |
| [mesh](ramp/mesh.json) | 0.001 | 86.8 | 97.9 | 11.0 / 10.0 | 9.07 / 9.49 | 205 / 207 | 0.015 / 0.015 | 0.061 | 55.5 |
| [f2](ramp/f2.json) | 0.598 | 88.5 | 98.8 | 10.6 / 10.7 | 9.18 / 8.96 | 206 / 206 | 0.105 / 0.025 | 0.161 | 76.6 |
| [parallel](ramp/parallel.json) | — | 61.3 | — | 12.1 / — | 14.64 / — | — / — | — / — | — | — |
| [strip-closed-raw-h0](ramp/strip-closed-raw-h0.json) | 3.792 | 86.5 | 60.5 | 10.8 / 8.9 | 9.34 / 9.38 | 206 / 211 | 0.000 / 0.000 | 0.005 | 42.4 |
| [strip-closed-raw-h1](ramp/strip-closed-raw-h1.json) | 0.005 | 86.8 | 60.8 | 11.4 / 8.4 | 8.99 / 8.99 | 205 / 209 | 0.624 / 0.054 | 0.687 | 137.8 |
| [strip-closed-raw-h2](ramp/strip-closed-raw-h2.json) | 3.792 | 86.5 | 60.5 | 10.8 / 8.9 | 9.34 / 9.38 | 206 / 211 | 0.000 / 0.000 | 0.006 | 42.4 |
| [strip-closed-raw-f](ramp/strip-closed-raw-f.json) | 6.897 | 75.5 | 40.6 | 7.5 / 7.0 | 9.12 / 8.83 | 212 / 216 | 0.052 / 0.019 | 0.077 | 79.2 |
| [strip-closed-raw-f2](ramp/strip-closed-raw-f2.json) | 0.630 | 88.5 | 53.4 | 10.2 / 7.9 | 9.17 / 9.02 | 206 / 209 | 0.053 / 0.026 | 0.084 | 72.3 |
| [strip-closed-raw-mesh](ramp/strip-closed-raw-mesh.json) | 0.001 | 86.8 | 66.3 | 11.0 / 8.7 | 9.07 / 9.00 | 205 / 209 | 0.000 / 0.000 | 0.005 | 42.2 |
| [strip-closed-work-h0](ramp/strip-closed-work-h0.json) | 1.997 | 86.8 | 99.2 | 11.7 / 12.0 | 9.44 / 9.27 | 202 / 202 | 0.860 / 0.732 | 2.136 | 560.8 |
| [strip-closed-work-h1](ramp/strip-closed-work-h1.json) | 2.616 | 86.8 | 98.9 | 11.8 / 12.2 | 9.48 / 9.36 | 205 / 205 | 1.771 / 0.052 | 2.392 | 420.8 |
| [strip-closed-work-h2](ramp/strip-closed-work-h2.json) | 1.997 | 86.8 | 99.2 | 11.7 / 12.0 | 9.44 / 9.27 | 202 / 202 | 1.399 / 1.247 | 3.191 | 547.2 |
| [strip-closed-work-f](ramp/strip-closed-work-f.json) | 6.890 | 74.4 | 80.3 | 7.3 / 7.1 | 9.31 / 9.18 | 212 / 212 | 0.501 / 0.049 | 1.087 | 246.1 |
| [strip-closed-work-f2](ramp/strip-closed-work-f2.json) | 0.625 | 88.5 | 99.4 | 10.6 / 10.0 | 9.18 / 9.11 | 206 / 205 | 0.617 / 0.169 | 1.320 | 257.4 |
| [strip-closed-work-mesh](ramp/strip-closed-work-mesh.json) | 0.001 | 86.8 | 99.3 | 11.0 / 9.8 | 9.07 / 9.32 | 205 / 205 | 0.233 / 0.240 | 1.016 | 340.7 |

[74 sweep receipts](ramp/), 16 numerical failures. Each failed row has an SVG with the same stem.

## ramp-point

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](ramp-point/h0.json) | 1.029 | 89.5 | 97.2 | 10.8 / 10.8 | 9.19 / 9.09 | 192 / 191 | 0.034 / 0.029 | 0.105 | 79.2 |
| [h1](ramp-point/h1.json) | 0.664 | 89.6 | 97.3 | 10.6 / 10.6 | 9.15 / 9.05 | 190 / 189 | 0.277 / 0.082 | 0.402 | 151.7 |
| [h2](ramp-point/h2.json) | 1.029 | 89.5 | 97.2 | 10.8 / 10.8 | 9.19 / 9.09 | 192 / 191 | 0.051 / 0.046 | 0.138 | 83.5 |
| [f](ramp-point/f.json) | 5.103 | 88.8 | 92.3 | 9.2 / 9.0 | 8.86 / 8.76 | 194 / 194 | 0.117 / 0.044 | 0.204 | 88.2 |
| [mesh](ramp-point/mesh.json) | 0.702 | 90.7 | 98.4 | 10.4 / 10.4 | 9.09 / 9.00 | 189 / 187 | 0.014 / 0.014 | 0.071 | 60.9 |
| [f2](ramp-point/f2.json) | 0.604 | 90.8 | 98.0 | 10.5 / 10.5 | 9.11 / 9.02 | 186 / 187 | 0.118 / 0.046 | 0.207 | 91.1 |

[42 sweep receipts](ramp-point/), 0 numerical failures. Each failed row has an SVG with the same stem.

## ramp-tilted

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](ramp-tilted/h0.json) | 0.029 | 4.5 | 0.1 | 5.3 / 0.0 | 5.05 / 2.81 | 370 / 414 | 0.018 / 0.014 | 0.069 | 95.5 |
| [h1](ramp-tilted/h1.json) | 0.040 | 4.3 | 0.0 | 5.2 / 0.0 | 5.19 / 2.84 | 370 / 414 | 3.080 / 0.429 | 3.570 | 452.7 |
| [h2](ramp-tilted/h2.json) | 0.447 | 4.5 | 3.0 | 5.8 / 0.2 | 4.93 / 2.84 | 371 / 414 | 0.071 / 0.067 | 0.174 | 89.9 |
| [f](ramp-tilted/f.json) | 16.568 | 33.3 | 0.0 | 4.5 / 0.0 | 3.88 / 2.24 | 386 / 436 | 0.415 / 0.113 | 0.565 | 243.4 |
| [mesh](ramp-tilted/mesh.json) | 0.002 | 4.9 | 0.5 | 6.1 / 0.0 | 4.82 / 2.83 | 370 / 415 | 0.015 / 0.015 | 0.067 | 81.9 |
| [f2](ramp-tilted/f2.json) | 5.215 | 20.4 | 0.0 | 6.0 / 0.0 | 4.53 / 2.58 | 375 / 421 | 0.415 / 0.144 | 0.597 | 242.0 |
| [h0-envelope](ramp-tilted/h0-envelope.json) | 0.029 | 4.5 | 98.7 | 5.3 / 10.7 | 5.05 / 4.54 | 370 / 278 | 0.018 / 0.014 | 0.067 | 83.3 |
| [h1-envelope](ramp-tilted/h1-envelope.json) | 0.040 | 4.3 | 98.7 | 5.2 / 10.7 | 5.19 / 4.53 | 370 / 278 | 2.994 / 0.415 | 3.465 | 425.2 |
| [h2-envelope](ramp-tilted/h2-envelope.json) | 0.447 | 4.5 | 98.5 | 5.8 / 11.1 | 4.93 / 4.58 | 371 / 278 | 0.070 / 0.066 | 0.172 | 77.6 |
| [f-envelope](ramp-tilted/f-envelope.json) | 16.568 | 33.3 | 65.1 | 4.5 / 7.0 | 3.88 / 4.28 | 386 / 297 | 0.427 / 0.111 | 0.573 | 229.8 |
| [f2-envelope](ramp-tilted/f2-envelope.json) | 5.215 | 20.4 | 98.0 | 6.0 / 9.7 | 4.53 / 4.41 | 375 / 284 | 0.497 / 0.199 | 0.730 | 229.9 |
| [mesh-envelope](ramp-tilted/mesh-envelope.json) | 0.002 | 4.9 | 96.4 | 6.1 / 10.6 | 4.82 / 4.61 | 370 / 278 | 0.015 / 0.015 | 0.064 | 76.2 |

[28 sweep receipts](ramp-tilted/), 8 numerical failures. Each failed row has an SVG with the same stem.

## lobe

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](lobe/h0.json) | 3.840 | 62.3 | 66.2 | 15.9 / 15.6 | 10.90 / 10.76 | 48 / 48 | 0.022 / 0.017 | 0.076 | 57.0 |
| [h1](lobe/h1.json) | 0.036 | 95.4 | 95.4 | 10.9 / 10.9 | 9.11 / 9.11 | 40 / 40 | 0.121 / 0.014 | 0.170 | 44.7 |
| [h2](lobe/h2.json) | 0.266 | 96.0 | 95.9 | 11.2 / 11.1 | 9.18 / 9.18 | 40 / 40 | 0.073 / 0.069 | 0.178 | 40.9 |
| [f](lobe/f.json) | 0.000 | 95.1 | 95.1 | 11.0 / 11.0 | 8.95 / 8.95 | 40 / 40 | 0.052 / 0.007 | 0.094 | 33.0 |
| [mesh](lobe/mesh.json) | 0.000 | 95.1 | 95.1 | 11.0 / 11.0 | 8.95 / 8.95 | 40 / 40 | 0.016 / 0.016 | 0.067 | 41.1 |
| [f2](lobe/f2.json) | 0.250 | 95.3 | 95.3 | 11.3 / 11.3 | 9.15 / 9.15 | 40 / 40 | 0.053 / 0.011 | 0.100 | 31.8 |
| [strip-closed-raw-h0](lobe/strip-closed-raw-h0.json) | 0.004 | 95.1 | 95.1 | 10.9 / 10.9 | 8.98 / 8.98 | 40 / 40 | 0.001 / 0.001 | 0.013 | 17.3 |
| [strip-closed-raw-h1](lobe/strip-closed-raw-h1.json) | 0.067 | 95.2 | 95.2 | 10.5 / 10.4 | 8.98 / 8.98 | 40 / 40 | 0.651 / 0.022 | 0.689 | 77.6 |
| [strip-closed-raw-h2](lobe/strip-closed-raw-h2.json) | 0.004 | 95.1 | 95.1 | 10.9 / 10.9 | 8.98 / 8.98 | 40 / 40 | 0.002 / 0.001 | 0.014 | 17.7 |
| [strip-closed-raw-f](lobe/strip-closed-raw-f.json) | 0.000 | 95.1 | 95.1 | 11.0 / 11.0 | 8.95 / 8.95 | 40 / 40 | 0.030 / 0.006 | 0.047 | 23.8 |
| [strip-closed-raw-f2](lobe/strip-closed-raw-f2.json) | 0.250 | 95.8 | 95.8 | 11.9 / 11.9 | 9.05 / 9.05 | 40 / 40 | 0.032 / 0.008 | 0.052 | 29.7 |
| [strip-closed-raw-mesh](lobe/strip-closed-raw-mesh.json) | 0.000 | 95.1 | 95.1 | 11.0 / 11.0 | 8.95 / 8.95 | 40 / 40 | 0.000 / 0.000 | 0.011 | 17.4 |
| [strip-closed-work-h0](lobe/strip-closed-work-h0.json) | 0.014 | 95.3 | 95.3 | 10.7 / 10.7 | 9.07 / 9.06 | 40 / 40 | 1.156 / 0.936 | 2.994 | 659.6 |
| [strip-closed-work-h1](lobe/strip-closed-work-h1.json) | 0.875 | 94.9 | 94.9 | 12.7 / 12.7 | 9.48 / 9.47 | 43 / 44 | 2.475 / 0.022 | 3.383 | 549.8 |
| [strip-closed-work-h2](lobe/strip-closed-work-h2.json) | 0.014 | 95.3 | 95.3 | 10.7 / 10.7 | 9.07 / 9.06 | 40 / 40 | 1.928 / 1.699 | 4.513 | 664.6 |
| [strip-closed-work-f](lobe/strip-closed-work-f.json) | 0.000 | 95.1 | 95.1 | 11.0 / 11.0 | 8.95 / 8.95 | 40 / 40 | 0.631 / 0.036 | 1.540 | 305.7 |
| [strip-closed-work-f2](lobe/strip-closed-work-f2.json) | 0.250 | 97.8 | 97.8 | 11.2 / 11.2 | 9.08 / 9.08 | 40 / 40 | 0.786 / 0.196 | 1.861 | 292.3 |
| [strip-closed-work-mesh](lobe/strip-closed-work-mesh.json) | 0.000 | 95.1 | 95.1 | 11.0 / 11.0 | 8.95 / 8.95 | 40 / 40 | 0.348 / 0.366 | 1.582 | 472.5 |

[40 sweep receipts](lobe/), 0 numerical failures. Each failed row has an SVG with the same stem.

## lobe-point

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](lobe-point/h0.json) | 0.802 | 37.4 | 82.8 | 16.9 / 10.8 | 11.37 / 9.14 | 98 / 114 | 0.017 / 0.015 | 0.049 | 28.5 |
| [h1](lobe-point/h1.json) | 0.674 | 34.3 | 82.5 | 16.9 / 10.9 | 11.43 / 9.17 | 98 / 113 | 0.068 / 0.019 | 0.104 | 36.1 |
| [h2](lobe-point/h2.json) | 0.802 | 37.4 | 82.8 | 16.9 / 10.8 | 11.37 / 9.14 | 98 / 114 | 0.025 / 0.023 | 0.065 | 33.8 |
| [f](lobe-point/f.json) | 3.389 | 65.9 | 76.1 | 14.9 / 6.6 | 10.40 / 8.39 | 103 / 120 | 0.040 / 0.013 | 0.070 | 32.3 |
| [mesh](lobe-point/mesh.json) | 0.564 | 31.4 | 85.9 | 16.7 / 10.8 | 11.38 / 9.15 | 97 / 114 | 0.006 / 0.006 | 0.029 | 30.7 |
| [f2](lobe-point/f2.json) | 0.795 | 36.2 | 83.6 | 16.7 / 10.1 | 11.23 / 9.01 | 98 / 114 | 0.041 / 0.014 | 0.071 | 31.8 |

[54 sweep receipts](lobe-point/), 0 numerical failures. Each failed row has an SVG with the same stem.

## mold

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](mold/h0.json) | — | 11.0 | 48.4 | 1.0 / 6.0 | — / — | 33 / 27 | 0.072 / 0.057 | 0.421 | 103.8 |
| [h1](mold/h1.json) | — | 14.5 | 46.8 | 1.1 / 6.4 | — / — | 17 / 16 | 0.227 / 0.010 | 0.525 | 69.9 |
| [h2](mold/h2.json) | — | 10.9 | 47.3 | 0.9 / 6.3 | — / — | 33 / 27 | 0.128 / 0.115 | 0.529 | 71.9 |
| [f](mold/f.json) | — | 13.6 | 25.1 | 0.8 / 2.6 | — / — | 15 / 14 | 0.073 / 0.013 | 0.370 | 51.0 |
| [mesh](mold/mesh.json) | — | 15.2 | 50.9 | 1.0 / 6.3 | — / — | 14 / 16 | 0.026 / 0.026 | 0.334 | 70.2 |
| [f2](mold/f2.json) | — | 16.5 | 49.8 | 1.3 / 6.1 | — / — | 14 / 18 | 0.074 / 0.013 | 0.369 | 51.0 |
| [parallel](mold/parallel.json) | — | 30.7 | — | 12.8 / — | 80.36 / — | — / — | — / — | — | — |
| [h0-source-zero](mold/h0-source-zero.json) | — | 15.9 | 44.5 | 1.2 / 6.3 | — / — | 15 / 15 | 0.068 / 0.055 | 0.407 | 88.5 |
| [h2-source-zero](mold/h2-source-zero.json) | — | 13.6 | 46.8 | 1.1 / 6.4 | — / — | 15 / 14 | 0.127 / 0.114 | 0.524 | 110.9 |
| [h1-half-edge](mold/h1-half-edge.json) | — | — | — | — / — | — / — | — / — | 0.681 / — | 0.923 | 108.2 |
| [refined](mold/refined.json) | — | — | — | — / — | — / — | — / — | 2.307 / — | 2.568 | 231.0 |
| [refined-mesh](mold/refined-mesh.json) | — | — | — | — / — | — / — | — / — | 2.005 / — | 2.264 | 226.2 |
| [work-h0](mold/work-h0.json) | — | 31.0 | 64.8 | 2.7 / 7.8 | 6.94 / 9.29 | 30 / 27 | 0.259 / 0.207 | 0.906 | 225.3 |
| [work-h1](mold/work-h1.json) | — | 34.2 | 58.3 | 3.5 / 8.8 | 7.94 / 9.65 | 36 / 27 | 0.615 / 0.011 | 1.067 | 179.7 |
| [work-h2](mold/work-h2.json) | — | 30.9 | 65.6 | 2.7 / 8.0 | 6.95 / 9.22 | 30 / 28 | 0.461 / 0.410 | 1.309 | 214.6 |
| [work-f](mold/work-f.json) | — | 28.0 | 41.4 | 2.7 / 4.6 | 7.23 / 8.42 | 29 / 33 | 0.179 / 0.019 | 0.638 | 123.0 |
| [work-f2](mold/work-f2.json) | — | 32.7 | 67.6 | 3.2 / 8.0 | 7.66 / 8.94 | 28 / 28 | 0.180 / 0.020 | 0.634 | 117.5 |
| [work-mesh](mold/work-mesh.json) | — | 29.8 | 68.0 | 2.7 / 8.1 | 7.50 / 9.03 | 28 / 29 | 0.091 / 0.096 | 0.622 | 152.1 |
| [work-refined](mold/work-refined.json) | — | — | — | — / — | — / — | 33 / — | 2.557 / — | 2.935 | 282.9 |
| [work-refined-mesh](mold/work-refined-mesh.json) | — | — | — | — / — | — / — | 28 / — | 2.260 / — | 2.631 | 259.1 |
| [true-h0](mold/true-h0.json) | — | 12.5 | 48.0 | 3.8 / 8.8 | 66.78 / 54.86 | 29 / 22 | 0.069 / 0.056 | 0.409 | 97.9 |
| [true-h1](mold/true-h1.json) | — | 14.7 | 48.2 | 1.1 / 6.3 | — / — | 29 / 15 | 0.224 / 0.010 | 0.519 | 77.5 |
| [true-h2](mold/true-h2.json) | — | 12.7 | 49.4 | 3.8 / 8.6 | 66.66 / 55.94 | 27 / 23 | 0.128 / 0.115 | 0.526 | 110.7 |
| [true-f](mold/true-f.json) | — | 14.8 | 27.3 | 0.8 / 2.8 | — / — | 20 / 16 | 0.073 / 0.012 | 0.370 | 61.3 |
| [true-f2](mold/true-f2.json) | — | 16.2 | 49.0 | 1.1 / 5.9 | — / — | 17 / 18 | 0.074 / 0.013 | 0.373 | 66.3 |
| [true-mesh](mold/true-mesh.json) | — | 13.0 | 49.9 | 0.9 / 6.1 | — / — | 18 / 16 | 0.026 / 0.026 | 0.334 | 85.4 |
| [work-true-h0](mold/work-true-h0.json) | — | 38.3 | 44.1 | 5.3 / 8.1 | 17.31 / 22.68 | 28 / 27 | 0.259 / 0.206 | 0.897 | 204.8 |
| [work-true-h1](mold/work-true-h1.json) | — | 31.4 | 57.9 | 3.2 / 8.9 | 7.88 / 9.58 | 31 / 30 | 0.609 / 0.011 | 1.055 | 196.2 |
| [work-true-h2](mold/work-true-h2.json) | — | 30.9 | 65.5 | 2.6 / 8.1 | 7.02 / 9.26 | 27 / 26 | 0.464 / 0.409 | 1.319 | 222.9 |
| [work-true-f](mold/work-true-f.json) | — | 27.4 | 42.2 | 2.7 / 4.6 | 7.36 / 8.22 | 29 / 26 | 0.179 / 0.019 | 0.640 | 119.1 |
| [work-true-f2](mold/work-true-f2.json) | — | 30.7 | 65.3 | 2.9 / 7.9 | 7.38 / 9.20 | 26 / 23 | 0.178 / 0.019 | 0.635 | 119.6 |
| [work-true-mesh](mold/work-true-mesh.json) | — | 25.8 | 66.7 | 2.4 / 8.1 | 7.03 / 9.06 | 27 / 24 | 0.092 / 0.099 | 0.627 | 194.9 |
| [bridged-h0](mold/bridged-h0.json) | — | 13.9 | 39.0 | 4.0 / 9.3 | 66.72 / 51.95 | 26 / 22 | 0.071 / 0.057 | 0.468 | 103.6 |
| [bridged-h1](mold/bridged-h1.json) | — | 14.4 | 47.4 | 1.1 / 6.1 | — / — | 19 / 14 | 0.225 / 0.010 | 0.574 | 82.1 |
| [bridged-h2](mold/bridged-h2.json) | — | 12.6 | 50.9 | 3.8 / 8.9 | 66.74 / 29.10 | 25 / 22 | 0.131 / 0.117 | 0.584 | 107.2 |
| [bridged-f](mold/bridged-f.json) | — | 14.8 | 27.3 | 0.8 / 2.8 | — / — | 20 / 16 | 0.074 / 0.012 | 0.422 | 70.1 |
| [bridged-f2](mold/bridged-f2.json) | — | 16.2 | 49.1 | 1.1 / 5.9 | — / — | 17 / 18 | 0.087 / 0.026 | 0.451 | 74.7 |
| [bridged-mesh](mold/bridged-mesh.json) | — | 13.0 | 49.8 | 0.9 / 6.2 | — / — | 16 / 14 | 0.026 / 0.026 | 0.386 | 83.6 |
| [work-bridged-h0](mold/work-bridged-h0.json) | — | 39.1 | 42.2 | 5.3 / 8.1 | 19.02 / 23.34 | 31 / 25 | 0.263 / 0.208 | 0.961 | 198.2 |
| [work-bridged-h1](mold/work-bridged-h1.json) | — | 31.6 | 57.8 | 3.3 / 9.0 | 7.93 / 9.60 | 27 / 25 | 0.598 / 0.011 | 1.107 | 176.0 |
| [work-bridged-h2](mold/work-bridged-h2.json) | — | 32.1 | 65.3 | 2.7 / 8.1 | 7.14 / 9.27 | 27 / 26 | 0.457 / 0.408 | 1.349 | 217.0 |
| [work-bridged-f](mold/work-bridged-f.json) | — | 27.4 | 42.2 | 2.7 / 4.6 | 7.36 / 8.22 | 29 / 26 | 0.177 / 0.019 | 0.681 | 117.8 |
| [work-bridged-f2](mold/work-bridged-f2.json) | — | 30.7 | 65.3 | 2.9 / 7.9 | 7.38 / 9.20 | 26 / 23 | 0.178 / 0.019 | 0.687 | 118.2 |
| [work-bridged-mesh](mold/work-bridged-mesh.json) | — | 26.2 | 65.4 | 2.4 / 8.1 | 7.07 / 9.27 | 25 / 24 | 0.092 / 0.094 | 0.674 | 195.6 |
| [work-bridged-refined](mold/work-bridged-refined.json) | — | — | — | — / — | — / — | 29 / — | 2.554 / — | 2.980 | 281.8 |
| [work-bridged-refined-mesh](mold/work-bridged-refined-mesh.json) | — | — | — | — / — | — / — | 26 / — | 2.248 / — | 2.677 | 258.1 |

[27 sweep receipts](mold/), 0 numerical failures. Each failed row has an SVG with the same stem.

## sliver

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](sliver/h0.json) | 0.073 | — | — | — / — | — / — | 24 / — | 0.001 / — | 0.001 | 4.4 |
| [h1](sliver/h1.json) | 0.068 | — | — | — / — | — / — | 24 / — | 0.004 / — | 0.005 | 5.4 |
| [h2](sliver/h2.json) | 0.073 | — | — | — / — | — / — | 24 / — | 0.001 / — | 0.001 | 4.4 |
| [f](sliver/f.json) | 0.000 | — | — | — / — | — / — | 24 / — | 0.002 / — | 0.002 | 4.6 |
| [mesh](sliver/mesh.json) | 0.000 | — | — | — / — | — / — | 24 / — | 0.000 / — | 0.001 | 4.1 |

## seam

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](seam/h0.json) | — | — | — | — / — | — / — | — / — | — / — | 0.001 | 3.4 |
| [h1](seam/h1.json) | — | — | — | — / — | — / — | — / — | — / — | 0.004 | 4.2 |
| [h2](seam/h2.json) | — | — | — | — / — | — / — | — / — | — / — | 0.001 | 3.4 |
| [f](seam/f.json) | 0.000 | — | — | — / — | — / — | 24 / — | 0.002 / — | 0.002 | 4.6 |
| [mesh](seam/mesh.json) | — | — | — | — / — | — / — | — / — | — / — | 0.001 | 3.5 |

- h0 failed at unweighted field. 1 of 2 mesh components have no heat source. [Figure](seam/h0.svg)

- h1 failed at unweighted field. 1 of 2 mesh components have no heat source. [Figure](seam/h1.svg)

- h2 failed at unweighted field. 1 of 2 mesh components have no heat source. [Figure](seam/h2.svg)

- mesh failed at unweighted field. 169 of 338 vertices have no finite arrival. [Figure](seam/mesh.svg)

## degenerate

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](degenerate/h0.json) | 0.072 | — | — | — / — | — / — | 24 / — | 0.001 / — | 0.001 | 4.3 |
| [h1](degenerate/h1.json) | 0.115 | — | — | — / — | — / — | 24 / — | 0.004 / — | 0.004 | 5.1 |
| [h2](degenerate/h2.json) | 0.072 | — | — | — / — | — / — | 24 / — | 0.001 / — | 0.002 | 4.3 |
| [f](degenerate/f.json) | 0.000 | — | — | — / — | — / — | 24 / — | 0.002 / — | 0.002 | 4.6 |
| [mesh](degenerate/mesh.json) | 0.000 | — | — | — / — | — / — | 24 / — | 0.000 / — | 0.001 | 4.0 |

## nonmanifold

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](nonmanifold/h0.json) | — | — | — | — / — | — / — | 36 / — | 0.001 / — | 0.002 | 4.9 |
| [h1](nonmanifold/h1.json) | — | — | — | — / — | — / — | 36 / — | 0.006 / — | 0.007 | 6.2 |
| [h2](nonmanifold/h2.json) | — | — | — | — / — | — / — | — / — | — / — | 0.001 | 3.7 |
| [f](nonmanifold/f.json) | — | — | — | — / — | — / — | 35 / — | 0.003 / — | 0.004 | 5.0 |
| [mesh](nonmanifold/mesh.json) | — | — | — | — / — | — / — | 36 / — | 0.000 / — | 0.001 | 4.6 |

- h2 failed at unweighted field. H2 needs manifold edges. Found 12 edges with more than two incident triangles.. [Figure](nonmanifold/h2.svg)

## crease

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](crease/h0.json) | 0.090 | — | — | — / — | — / — | 32 / — | 0.001 / — | 0.002 | 4.6 |
| [h1](crease/h1.json) | 0.091 | — | — | — / — | — / — | 32 / — | 0.006 / — | 0.006 | 5.8 |
| [h2](crease/h2.json) | 0.090 | — | — | — / — | — / — | 32 / — | 0.001 / — | 0.002 | 4.7 |
| [f](crease/f.json) | 0.446 | — | — | — / — | — / — | 33 / — | 0.003 / — | 0.003 | 5.0 |
| [mesh](crease/mesh.json) | 0.000 | — | — | — / — | — / — | 32 / — | 0.000 / — | 0.001 | 4.4 |

## fin

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](fin/h0.json) | 0.129 | — | — | — / — | — / — | 50 / — | 0.001 / — | 0.002 | 5.5 |
| [h1](fin/h1.json) | 0.237 | — | — | — / — | — / — | 50 / — | 0.008 / — | 0.009 | 7.1 |
| [h2](fin/h2.json) | 0.129 | — | — | — / — | — / — | 50 / — | 0.002 / — | 0.003 | 5.5 |
| [f](fin/f.json) | 46.513 | — | — | — / — | — / — | 47 / — | 0.020 / — | 0.022 | 10.3 |
| [mesh](fin/mesh.json) | 0.000 | — | — | — / — | — / — | 51 / — | 0.000 / — | 0.002 | 5.1 |

[8 sweep receipts](fin/), 0 numerical failures. Each failed row has an SVG with the same stem.

## hole

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](hole/h0.json) | 0.836 | — | — | — / — | — / — | 39 / — | 0.001 / — | 0.002 | 4.5 |
| [h1](hole/h1.json) | 0.780 | — | — | — / — | — / — | 39 / — | 0.006 / — | 0.007 | 6.0 |
| [h2](hole/h2.json) | 0.836 | — | — | — / — | — / — | 39 / — | 0.001 / — | 0.002 | 4.5 |
| [f](hole/f.json) | 0.103 | — | — | — / — | — / — | 36 / — | 0.003 / — | 0.004 | 4.8 |
| [mesh](hole/mesh.json) | 0.134 | — | — | — / — | — / — | 37 / — | 0.000 / — | 0.001 | 4.3 |

## disjoint

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](disjoint/h0.json) | 0.072 | — | — | — / — | — / — | 48 / — | 0.001 / — | 0.002 | 5.4 |
| [h1](disjoint/h1.json) | 0.115 | — | — | — / — | — / — | 48 / — | 0.007 / — | 0.009 | 7.1 |
| [h2](disjoint/h2.json) | 0.072 | — | — | — / — | — / — | 48 / — | 0.002 / — | 0.003 | 5.4 |
| [f](disjoint/f.json) | 0.000 | — | — | — / — | — / — | 48 / — | 0.004 / — | 0.005 | 6.0 |
| [mesh](disjoint/mesh.json) | 0.000 | — | — | — / — | — / — | 48 / — | 0.000 / — | 0.002 | 5.0 |

## unseeded

| Solver | Field p95 / s | Uniform crest % | Weighted crest % | Residual % U / W | Residual p95 µm U / W | Passes U / W | Field U / W s | Planner s | RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [h0](unseeded/h0.json) | — | — | — | — / — | — / — | — / — | — / — | 0.001 | 3.8 |
| [h1](unseeded/h1.json) | — | — | — | — / — | — / — | — / — | — / — | 0.007 | 5.1 |
| [h2](unseeded/h2.json) | — | — | — | — / — | — / — | — / — | — / — | 0.001 | 3.8 |
| [f](unseeded/f.json) | — | — | — | — / — | — / — | — / — | — / — | 0.004 | 4.9 |
| [mesh](unseeded/mesh.json) | — | — | — | — / — | — / — | — / — | — / — | 0.001 | 3.9 |

- h0 failed at unweighted field. 1 of 2 mesh components have no heat source. [Figure](unseeded/h0.svg)

- h1 failed at unweighted field. 1 of 2 mesh components have no heat source. [Figure](unseeded/h1.svg)

- h2 failed at unweighted field. 1 of 2 mesh components have no heat source. [Figure](unseeded/h2.svg)

- f failed at unweighted field. 325 of 650 vertices have no finite arrival. [Figure](unseeded/f.svg)

- mesh failed at unweighted field. 325 of 650 vertices have no finite arrival. [Figure](unseeded/mesh.svg)

### sphere · well-shaped mesh convergence

P95 is absolute vertex distance error in mm. Orders are empirical slopes for doubling analytic sampling density. The F grid stays fixed.

| Solver | 1× p95 | 2× p95 | 4× p95 | 1→2 order | 2→4 order | 4× Eikonal residual abs p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| h0 | 0.0071 | 0.0022 | 0.0007 | 1.6992 | 1.5773 | 0.0027 |
| h1 | 0.0723 | 0.2287 | 0.5979 | -1.6609 | -1.3865 | 0.0934 |
| h2 | 0.0073 | 0.0022 | 0.0007 | 1.7581 | 1.5385 | 0.0027 |
| f | 1.6886 | 1.6875 | 1.6910 | 0.0009 | -0.0030 | 0.1435 |
| f2 | 0.4436 | 0.4492 | 0.4510 | -0.0182 | -0.0056 | 0.0669 |
| mesh | 0.0795 | 0.0398 | 0.0202 | 0.9988 | 0.9752 | 0.0033 |

### sphere-apex · well-shaped mesh convergence

P95 is absolute vertex distance error in mm. Orders are empirical slopes for doubling analytic sampling density. The F grid stays fixed.

| Solver | 1× p95 | 2× p95 | 4× p95 | 1→2 order | 2→4 order | 4× Eikonal residual abs p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| h0 | 0.0487 | 0.0241 | 0.0124 | 1.0143 | 0.9611 | 0.0027 |
| h1 | 0.1249 | 0.3568 | 0.7427 | -1.5139 | -1.0575 | 0.0840 |
| h2 | 0.0478 | 0.0239 | 0.0123 | 1.0017 | 0.9588 | 0.0027 |
| f | 1.9640 | 1.9461 | 1.9414 | 0.0132 | 0.0036 | 0.1465 |
| f2 | 0.4720 | 0.4762 | 0.4742 | -0.0127 | 0.0059 | 0.0650 |
| mesh | 0.2149 | 0.1309 | 0.0775 | 0.7152 | 0.7566 | 0.0033 |

### ramp-point · well-shaped mesh convergence

P95 is absolute vertex distance error in mm. Orders are empirical slopes for doubling analytic sampling density. The F grid stays fixed.

| Solver | 1× p95 | 2× p95 | 4× p95 | 1→2 order | 2→4 order | 4× Eikonal residual abs p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| h0 | 0.5040 | 0.4997 | 0.5291 | 0.0125 | -0.0825 | 0.0972 |
| h1 | 0.3251 | 1.1509 | 1.3250 | -1.8238 | -0.2032 | 0.0683 |
| h2 | 0.5040 | 0.4997 | 0.5291 | 0.0125 | -0.0825 | 0.0972 |
| f | 2.4998 | 2.4998 | 2.4998 | 0.0000 | -0.0000 | 0.0976 |
| f2 | 0.2958 | 0.2960 | 0.2960 | -0.0009 | -0.0001 | 0.0365 |
| mesh | 0.3438 | 0.2080 | 0.1094 | 0.7251 | 0.9270 | 0.0027 |

### lobe-point · well-shaped mesh convergence

P95 is absolute vertex distance error in mm. Orders are empirical slopes for doubling analytic sampling density. The F grid stays fixed.

| Solver | 1× p95 | 2× p95 | 4× p95 | 1→2 order | 2→4 order | 4× Eikonal residual abs p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| h0 | 0.3928 | 0.2531 | 0.1838 | 0.6341 | 0.4617 | 0.0951 |
| h1 | 0.3301 | 0.6097 | 1.1423 | -0.8853 | -0.9057 | 0.0861 |
| h2 | 0.3928 | 0.2531 | 0.1838 | 0.6341 | 0.4617 | 0.0951 |
| f | 1.6601 | 1.6610 | 1.6600 | -0.0008 | 0.0009 | 0.1466 |
| f2 | 0.3895 | 0.3915 | 0.3905 | -0.0077 | 0.0039 | 0.0674 |
| mesh | 0.2762 | 0.1973 | 0.0860 | 0.4855 | 1.1980 | 0.0038 |

### Shared physical heat-time calibration

For each mesh the physical time is the multiplier times the squared mean working-edge length. The score is the arithmetic mean of area-weighted absolute gradient p95 over the 15 solver/case pairs. The selected default is m = 1.

| Multiplier | Successful pairs | Mean abs Eikonal residual p95 |
| --- | ---: | ---: |
| 0.25 | 15 | 0.0956 |
| 1 | 15 | 0.0658 |
| 4 | 15 | 0.0856 |
| 16 | 15 | 0.1166 |

### Mold · source and representation controls

| Row | Working triangles | All-source area mm² | Long low-variation area mm² | Abs gradient error p95 |
| --- | ---: | ---: | ---: | ---: |
| mesh | 46659 | 212.738 | 226.140 | 1.000 |
| refined-mesh | 46659 | 212.738 | 227.035 | 1.000 |
| work-mesh | 165174 | 0.855 | 0.000 | 0.040 |
| work-refined-mesh | 165174 | 0.855 | 0.000 | 0.068 |
| true-mesh | 46659 | 1.213 | 219.112 | 1.000 |
| work-true-mesh | 165174 | 0.811 | 0.000 | 0.016 |
| bridged-mesh | 46751 | 1.213 | 218.353 | 1.000 |
| work-bridged-mesh | 165273 | 0.811 | 0.000 | 0.015 |
| work-bridged-refined-mesh | 165273 | 0.811 | 0.000 | 0.039 |

### Eikonal residual and truth-based jitter

Area-weighted Eikonal residual compares `|∇u|` with one or the local conformal slowness. Direct marching enforces this equation in accepted two-neighbour updates, so the residual favours its own stencil and serves as an internal diagnostic. Truth-based jitter measures within-contour variation after centering the level's analytic distance. The JSON also preserves signed level offset. Independent cusp replay, truth-based offsets and jitter, robustness and resource cost drive solver comparison.

| Case / solver | Physical signed p50 / p95 | Weighted abs p50 / p95 | Jitter p95 mm | Weighted turns >30° |
| --- | ---: | ---: | ---: | ---: |
| sphere / h0 | -0.001 / 0.023 | 0.008 / 0.029 | 0.0097 | 8 |
| sphere / h1 | -0.005 / 0.007 | 0.006 / 0.016 | 0.0121 | 1 |
| sphere / h2 | -0.000 / 0.016 | 0.005 / 0.022 | 0.0062 | 0 |
| sphere / f | 0.092 / 0.125 | 0.092 / 0.125 | 0.1747 | 28 |
| sphere / mesh | -0.000 / 0.000 | 0.000 / 0.003 | 0.0024 | 0 |
| sphere / f2 | 0.020 / 0.041 | 0.021 / 0.042 | 0.1076 | 12 |
| sphere / strip-closed-raw-h0 | 0.000 / 0.010 | 0.003 / 0.016 | 0.0029 | 0 |
| sphere / strip-closed-raw-h1 | -0.000 / 0.009 | 0.002 / 0.019 | 0.0179 | 1 |
| sphere / strip-closed-raw-h2 | 0.005 / 0.023 | 0.011 / 0.054 | 0.0079 | 0 |
| sphere / strip-closed-raw-f | 0.091 / 0.127 | 0.091 / 0.127 | 0.1751 | 24 |
| sphere / strip-closed-raw-f2 | 0.020 / 0.044 | 0.021 / 0.048 | 0.1106 | 16 |
| sphere / strip-closed-raw-mesh | -0.000 / 0.000 | 0.000 / 0.000 | 0.0006 | 0 |
| sphere / strip-closed-work-h0 | -0.001 / 0.025 | 0.012 / 0.030 | 0.0045 | 0 |
| sphere / strip-closed-work-h1 | -0.011 / 0.026 | 0.017 / 0.058 | 0.0634 | 70 |
| sphere / strip-closed-work-h2 | 0.001 / 0.023 | 0.009 / 0.027 | 0.0046 | 0 |
| sphere / strip-closed-work-f | 0.090 / 0.131 | 0.090 / 0.131 | 0.1752 | 24 |
| sphere / strip-closed-work-f2 | 0.020 / 0.049 | 0.021 / 0.053 | 0.1105 | 16 |
| sphere / strip-closed-work-mesh | -0.000 / 0.000 | 0.000 / 0.000 | 0.0006 | 0 |
| sphere-apex / h0 | -0.000 / 0.024 | 0.008 / 0.032 | 0.0138 | 0 |
| sphere-apex / h1 | -0.004 / 0.008 | 0.006 / 0.019 | 0.0210 | 1 |
| sphere-apex / h2 | -0.001 / 0.019 | 0.006 / 0.021 | 0.0070 | 0 |
| sphere-apex / f | 0.097 / 0.128 | 0.097 / 0.128 | 0.1040 | 12 |
| sphere-apex / mesh | 0.000 / 0.002 | 0.000 / 0.002 | 0.0158 | 0 |
| sphere-apex / f2 | 0.020 / 0.043 | 0.020 / 0.043 | 0.1179 | 0 |
| ramp / h0 | -0.000 / 0.006 | 0.002 / 0.007 | 0.0024 | 0 |
| ramp / h1 | -0.001 / 0.005 | 0.002 / 0.012 | 0.0032 | 0 |
| ramp / h2 | 0.001 / 0.035 | 0.011 / 0.061 | 0.0370 | 0 |
| ramp / f | 0.000 / 0.109 | 0.001 / 0.114 | 0.0009 | 0 |
| ramp / mesh | 0.000 / 0.000 | 0.000 / 0.009 | 0.0000 | 30 |
| ramp / f2 | -0.000 / 0.035 | 0.001 / 0.043 | 0.0006 | 0 |
| ramp / strip-closed-raw-h0 | 0.001 / 0.056 | 0.046 / 0.084 | 1.2449 | 0 |
| ramp / strip-closed-raw-h1 | -0.000 / 0.000 | 0.027 / 0.041 | 0.0001 | 0 |
| ramp / strip-closed-raw-h2 | 0.001 / 0.056 | 0.046 / 0.084 | 1.2449 | 0 |
| ramp / strip-closed-raw-f | -0.000 / 0.092 | 0.040 / 0.122 | 0.0000 | 0 |
| ramp / strip-closed-raw-f2 | -0.001 / 0.014 | 0.027 / 0.042 | 0.0012 | 0 |
| ramp / strip-closed-raw-mesh | 0.000 / 0.000 | 0.026 / 0.041 | 0.0000 | 0 |
| ramp / strip-closed-work-h0 | -0.014 / 0.080 | 0.015 / 0.115 | 0.0309 | 0 |
| ramp / strip-closed-work-h1 | -0.016 / 0.014 | 0.018 / 0.053 | 0.1586 | 0 |
| ramp / strip-closed-work-h2 | -0.014 / 0.080 | 0.015 / 0.115 | 0.0309 | 0 |
| ramp / strip-closed-work-f | 0.000 / 0.115 | 0.001 / 0.115 | 0.0010 | 0 |
| ramp / strip-closed-work-f2 | -0.000 / 0.037 | 0.001 / 0.043 | 0.0013 | 0 |
| ramp / strip-closed-work-mesh | 0.000 / 0.000 | 0.000 / 0.001 | 0.0000 | 0 |
| ramp-point / h0 | -0.003 / 0.078 | 0.024 / 0.103 | 0.3613 | 23 |
| ramp-point / h1 | 0.003 / 0.021 | 0.009 / 0.058 | 0.2231 | 6 |
| ramp-point / h2 | -0.003 / 0.078 | 0.024 / 0.103 | 0.3613 | 23 |
| ramp-point / f | 0.002 / 0.091 | 0.004 / 0.093 | 1.5173 | 13 |
| ramp-point / mesh | 0.000 / 0.010 | 0.000 / 0.012 | 0.2074 | 25 |
| ramp-point / f2 | 0.000 / 0.020 | 0.003 / 0.024 | 0.1786 | 6 |
| ramp-tilted / h0 | -0.000 / 0.006 | 0.002 / 0.007 | 0.0026 | 0 |
| ramp-tilted / h1 | -0.000 / 0.001 | 0.001 / 0.004 | 0.0005 | 0 |
| ramp-tilted / h2 | 0.001 / 0.035 | 0.010 / 0.059 | 0.0369 | 0 |
| ramp-tilted / f | 0.000 / 0.136 | 0.000 / 0.136 | 0.0000 | 0 |
| ramp-tilted / mesh | 0.000 / 0.000 | 0.000 / 0.009 | 0.0000 | 12 |
| ramp-tilted / f2 | -0.000 / 0.048 | 0.001 / 0.048 | 0.0000 | 0 |
| ramp-tilted / h0-envelope | -0.000 / 0.006 | 0.002 / 0.009 | 0.0026 | 0 |
| ramp-tilted / h1-envelope | -0.000 / 0.001 | 0.001 / 0.009 | 0.0005 | 0 |
| ramp-tilted / h2-envelope | 0.001 / 0.035 | 0.010 / 0.068 | 0.0369 | 0 |
| ramp-tilted / f-envelope | 0.000 / 0.136 | 0.000 / 0.136 | 0.0000 | 0 |
| ramp-tilted / f2-envelope | -0.000 / 0.048 | 0.001 / 0.049 | 0.0000 | 0 |
| ramp-tilted / mesh-envelope | 0.000 / 0.000 | 0.000 / 0.024 | 0.0000 | 18 |
| lobe / h0 | -0.077 / 0.062 | 0.080 / 0.172 | 0.2237 | 2416 |
| lobe / h1 | -0.001 / 0.005 | 0.002 / 0.009 | 0.0054 | 6 |
| lobe / h2 | -0.002 / 0.031 | 0.013 / 0.040 | 0.0163 | 1368 |
| lobe / f | -0.000 / 0.000 | 0.000 / 0.000 | 0.0000 | 0 |
| lobe / mesh | 0.000 / 0.000 | 0.000 / 0.000 | 0.0000 | 0 |
| lobe / f2 | -0.000 / 0.000 | 0.000 / 0.009 | 0.0003 | 64 |
| lobe / strip-closed-raw-h0 | -0.000 / 0.000 | 0.000 / 0.000 | 0.0011 | 0 |
| lobe / strip-closed-raw-h1 | 0.001 / 0.020 | 0.002 / 0.019 | 0.0220 | 80 |
| lobe / strip-closed-raw-h2 | -0.000 / 0.000 | 0.000 / 0.000 | 0.0011 | 0 |
| lobe / strip-closed-raw-f | 0.000 / 0.000 | 0.000 / 0.000 | 0.0000 | 0 |
| lobe / strip-closed-raw-f2 | -0.006 / -0.006 | 0.006 / 0.006 | 0.0000 | 0 |
| lobe / strip-closed-raw-mesh | 0.000 / 0.000 | 0.000 / 0.000 | 0.0000 | 0 |
| lobe / strip-closed-work-h0 | -0.000 / 0.008 | 0.001 / 0.012 | 0.0020 | 0 |
| lobe / strip-closed-work-h1 | -0.021 / 0.020 | 0.024 / 0.070 | 0.0549 | 0 |
| lobe / strip-closed-work-h2 | -0.000 / 0.008 | 0.001 / 0.012 | 0.0020 | 0 |
| lobe / strip-closed-work-f | 0.000 / 0.000 | 0.000 / 0.000 | 0.0000 | 0 |
| lobe / strip-closed-work-f2 | -0.000 / 0.000 | 0.000 / 0.007 | 0.0023 | 0 |
| lobe / strip-closed-work-mesh | 0.000 / 0.000 | 0.000 / 0.000 | 0.0000 | 0 |
| lobe-point / h0 | -0.001 / 0.074 | 0.024 / 0.101 | 0.2127 | 23 |
| lobe-point / h1 | 0.004 / 0.025 | 0.009 / 0.076 | 0.1839 | 14 |
| lobe-point / h2 | -0.001 / 0.074 | 0.024 / 0.101 | 0.2127 | 23 |
| lobe-point / f | 0.045 / 0.124 | 0.052 / 0.128 | 0.4978 | 15 |
| lobe-point / mesh | 0.001 / 0.014 | 0.001 / 0.015 | 0.1263 | 28 |
| lobe-point / f2 | 0.010 / 0.042 | 0.016 / 0.045 | 0.1864 | 11 |
| mold / h0 | -0.006 / 0.223 | 0.025 / 1.000 | — | 723 |
| mold / h1 | -0.027 / 0.099 | 0.061 / 1.000 | — | 256 |
| mold / h2 | -0.005 / 0.219 | 0.035 / 1.000 | — | 802 |
| mold / f | 0.007 / 0.120 | 0.101 / 1.000 | — | 142 |
| mold / mesh | -0.000 / 0.000 | 0.003 / 1.000 | — | 217 |
| mold / f2 | -0.009 / 0.042 | 0.044 / 1.000 | — | 259 |
| mold / h0-source-zero | -0.037 / 0.081 | 0.065 / 1.000 | — | 112 |
| mold / h2-source-zero | -0.032 / 0.072 | 0.074 / 1.000 | — | 133 |
| mold / work-h0 | -0.000 / 0.044 | 0.010 / 0.145 | — | 259 |
| mold / work-h1 | -0.020 / 0.092 | 0.034 / 0.305 | — | 443 |
| mold / work-h2 | 0.001 / 0.046 | 0.010 / 0.126 | — | 257 |
| mold / work-f | 0.022 / 0.128 | 0.057 / 0.226 | — | 295 |
| mold / work-f2 | -0.004 / 0.051 | 0.023 / 0.233 | — | 364 |
| mold / work-mesh | -0.000 / 0.001 | 0.000 / 0.087 | — | 334 |
| mold / true-h0 | -0.005 / 0.181 | 0.042 / 0.273 | — | 388 |
| mold / true-h1 | -0.033 / 0.068 | 0.056 / 0.999 | — | 328 |
| mold / true-h2 | -0.005 / 0.176 | 0.040 / 0.273 | — | 424 |
| mold / true-f | 0.014 / 0.117 | 0.098 / 0.998 | — | 205 |
| mold / true-f2 | -0.007 / 0.040 | 0.038 / 0.999 | — | 283 |
| mold / true-mesh | -0.000 / 0.000 | 0.001 / 0.999 | — | 338 |
| mold / work-true-h0 | 0.000 / 0.080 | 0.031 / 0.542 | — | 388 |
| mold / work-true-h1 | -0.020 / 0.078 | 0.034 / 0.280 | — | 575 |
| mold / work-true-h2 | 0.001 / 0.045 | 0.010 / 0.112 | — | 262 |
| mold / work-true-f | 0.015 / 0.127 | 0.054 / 0.214 | — | 208 |
| mold / work-true-f2 | -0.005 / 0.050 | 0.023 / 0.216 | — | 241 |
| mold / work-true-mesh | -0.000 / 0.000 | 0.000 / 0.075 | — | 329 |
| mold / bridged-h0 | -0.007 / 0.195 | 0.081 / 0.568 | — | 384 |
| mold / bridged-h1 | -0.033 / 0.063 | 0.060 / 0.996 | — | 284 |
| mold / bridged-h2 | -0.004 / 0.175 | 0.040 / 0.268 | — | 449 |
| mold / bridged-f | 0.014 / 0.117 | 0.098 / 0.997 | — | 203 |
| mold / bridged-f2 | -0.007 / 0.040 | 0.038 / 0.999 | — | 281 |
| mold / bridged-mesh | -0.000 / 0.000 | 0.001 / 0.998 | — | 286 |
| mold / work-bridged-h0 | 0.000 / 0.083 | 0.032 / 0.579 | — | 362 |
| mold / work-bridged-h1 | -0.022 / 0.069 | 0.035 / 0.281 | — | 366 |
| mold / work-bridged-h2 | 0.000 / 0.044 | 0.010 / 0.113 | — | 223 |
| mold / work-bridged-f | 0.016 / 0.127 | 0.054 / 0.214 | — | 213 |
| mold / work-bridged-f2 | -0.005 / 0.050 | 0.023 / 0.216 | — | 242 |
| mold / work-bridged-mesh | -0.000 / 0.000 | 0.000 / 0.076 | — | 290 |

[Mold region](mold/region.svg) · [Boundary map](mold/boundary-map.svg) · [Boundary edge receipt](mold/boundary-map.json) · [Mold weld sweep](mold/weld-sweep.json) · [Raw fields](mold/field-comparisons.json) · [Refined fields](mold/work-field-comparisons.json).

## Solver sensitivity and cusp controls

### Heat diffusion multiplier and boundary condition

The sweep uses the same physical time for H0, H1 and H2 on each case. The time is t = m·h², with h the mean working-mesh edge length. Sphere, sphere-apex and lobe-point use the good meshes. Ramp uses the CAD-style mesh. Mold uses common subdivision with all region boundary seeds. The coupon columns are p95 absolute distance in mm. Mold has no analytic distance, so its rows show the area-weighted p95 absolute Eikonal residual as an internal heat diagnostic.

| Case | Solver | m = 0.25 | m = 1 | m = 4 | m = 16 |
| --- | --- | ---: | ---: | ---: | ---: |
| sphere | h0 | [0.0102](sphere/h0-cal-m025.json) | [0.0071](sphere/h0-cal-m1.json) | [0.0044](sphere/h0-cal-m4.json) | [0.0029](sphere/h0-cal-m16.json) |
| sphere | h1 | [0.2488](sphere/h1-cal-m025.json) | [0.0723](sphere/h1-cal-m1.json) | [0.0207](sphere/h1-cal-m4.json) | [0.0077](sphere/h1-cal-m16.json) |
| sphere | h2 | [0.0101](sphere/h2-cal-m025.json) | [0.0073](sphere/h2-cal-m1.json) | [0.0043](sphere/h2-cal-m4.json) | [0.0029](sphere/h2-cal-m16.json) |
| sphere-apex | h0 | [0.0582](sphere-apex/h0-cal-m025.json) | [0.0487](sphere-apex/h0-cal-m1.json) | [0.0463](sphere-apex/h0-cal-m4.json) | [0.0462](sphere-apex/h0-cal-m16.json) |
| sphere-apex | h1 | [0.3535](sphere-apex/h1-cal-m025.json) | [0.1249](sphere-apex/h1-cal-m1.json) | [0.0590](sphere-apex/h1-cal-m4.json) | [0.0429](sphere-apex/h1-cal-m16.json) |
| sphere-apex | h2 | [0.0571](sphere-apex/h2-cal-m025.json) | [0.0478](sphere-apex/h2-cal-m1.json) | [0.0454](sphere-apex/h2-cal-m4.json) | [0.0454](sphere-apex/h2-cal-m16.json) |
| ramp | h0 | [0.0217](ramp/h0-cal-m025.json) | [0.0078](ramp/h0-cal-m1.json) | [0.0029](ramp/h0-cal-m4.json) | [0.0015](ramp/h0-cal-m16.json) |
| ramp | h1 | [0.2545](ramp/h1-cal-m025.json) | [0.0667](ramp/h1-cal-m1.json) | [0.0183](ramp/h1-cal-m4.json) | [0.0065](ramp/h1-cal-m16.json) |
| ramp | h2 | [0.3910](ramp/h2-cal-m025.json) | [0.1218](ramp/h2-cal-m1.json) | [0.0342](ramp/h2-cal-m4.json) | [0.0100](ramp/h2-cal-m16.json) |
| lobe-point | h0 | [0.9669](lobe-point/h0-cal-m025.json) | [0.3928](lobe-point/h0-cal-m1.json) | [0.5210](lobe-point/h0-cal-m4.json) | [1.0548](lobe-point/h0-cal-m16.json) |
| lobe-point | h1 | [0.4423](lobe-point/h1-cal-m025.json) | [0.3301](lobe-point/h1-cal-m1.json) | [0.5150](lobe-point/h1-cal-m4.json) | [1.0597](lobe-point/h1-cal-m16.json) |
| lobe-point | h2 | [0.9669](lobe-point/h2-cal-m025.json) | [0.3928](lobe-point/h2-cal-m1.json) | [0.5210](lobe-point/h2-cal-m4.json) | [1.0548](lobe-point/h2-cal-m16.json) |
| mold | h0 | [0.3041](mold/h0-cal-m025.json) | [0.1258](mold/h0-cal-m1.json) | [0.2044](mold/h0-cal-m4.json) | [0.2766](mold/h0-cal-m16.json) |
| mold | h1 | [0.2923](mold/h1-cal-m025.json) | [0.2982](mold/h1-cal-m1.json) | [0.4001](mold/h1-cal-m4.json) | [0.5957](mold/h1-cal-m16.json) |
| mold | h2 | [0.1634](mold/h2-cal-m025.json) | [0.1229](mold/h2-cal-m1.json) | [0.2042](mold/h2-cal-m4.json) | [0.2797](mold/h2-cal-m16.json) |

The boundary sweep holds the primary diffusion multiplier fixed on the unsubdivided working meshes. Dirichlet absorbs heat on the nonsource boundary. Average combines the Neumann and Dirichlet heat solutions before normalizing their gradient. The sphere rim is itself the source, so its absorbing boundary is empty. The mold rows again show the absolute Eikonal residual.

| Case | Solver | Neumann | Dirichlet | Average |
| --- | --- | ---: | ---: | ---: |
| sphere | h0 | [0.0303](sphere/h0.json) | [0.0303](sphere/h0-dirichlet.json) | [0.0303](sphere/h0-average.json) |
| sphere | h2 | [0.0177](sphere/h2.json) | [0.0177](sphere/h2-dirichlet.json) | [0.0177](sphere/h2-average.json) |
| sphere-apex | h0 | [0.0458](sphere-apex/h0.json) | [0.0442](sphere-apex/h0-dirichlet.json) | [0.0446](sphere-apex/h0-average.json) |
| sphere-apex | h2 | [0.0288](sphere-apex/h2.json) | [0.0276](sphere-apex/h2-dirichlet.json) | [0.0279](sphere-apex/h2-average.json) |
| ramp | h0 | [0.0078](ramp/h0.json) | [7.1784](ramp/h0-dirichlet.json) | [0.5025](ramp/h0-average.json) |
| ramp | h2 | [0.1218](ramp/h2.json) | [7.2576](ramp/h2-dirichlet.json) | [0.5971](ramp/h2-average.json) |
| mold | h0 | [1.0000](mold/h0.json) | [1.0000](mold/h0-dirichlet.json) | [1.0000](mold/h0-average.json) |
| mold | h2 | [1.0000](mold/h2.json) | [1.0000](mold/h2-dirichlet.json) | [1.0000](mold/h2-average.json) |

### Narrow-band grid spacing, width and order

The distance columns are p95 absolute error in mm. The 1 mm fin control measures shortcutting between sheets. Mold has no analytic truth. Its active voxel count is for the unweighted band, RSS is the whole isolated process peak, and planner time is the median of three trials with no verification replay.

| Case | Grid row | Step h (mm) | Half-width w (mm) | Order | Distance p95 (mm) | Active voxels | Peak RSS (MiB) | Planner (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| sphere | [f](sphere/f.json) | 0.2449 | 0.3674 | 1 | 1.7033 | 115347 | 76.2 | 252.8 |
| sphere | [f2](sphere/f2.json) | 0.2449 | 0.3674 | 2 | 0.4500 | 115347 | 82.1 | 258.5 |
| sphere | [f-coarse](sphere/f-coarse.json) | 0.4899 | 0.7348 | 1 | 1.5946 | 29363 | 30.7 | 123.4 |
| sphere | [f-coarse-order2](sphere/f-coarse-order2.json) | 0.4899 | 0.7348 | 2 | 0.3951 | 29363 | 30.9 | 124.1 |
| sphere | [f-fine](sphere/f-fine.json) | 0.1225 | 0.1837 | 1 | 1.7502 | 456967 | 79.8 | 351.6 |
| sphere | [f-fine-order2](sphere/f-fine-order2.json) | 0.1225 | 0.1837 | 2 | 0.4740 | 456967 | 88.6 | 357.1 |
| sphere | [f-fine-fixed-width-order2](sphere/f-fine-fixed-width-order2.json) | 0.1225 | 0.3674 | 2 | 0.1354 | 921114 | 172.3 | 967.4 |
| sphere | [f-thin-band](sphere/f-thin-band.json) | 0.2449 | 0.2205 | 1 | 3.9889 | 68209 | 35.4 | 112.1 |
| sphere | [f-wide-band](sphere/f-wide-band.json) | 0.2449 | 0.6124 | 1 | 0.6939 | 194713 | 55.0 | 352.1 |
| sphere | [f-wide-band-order2](sphere/f-wide-band-order2.json) | 0.2449 | 0.6124 | 2 | 0.1461 | 194713 | 52.5 | 356.8 |
| ramp | [f](ramp/f.json) | 0.2449 | 0.3674 | 1 | 3.3494 | 216594 | 78.2 | 159.9 |
| ramp | [f2](ramp/f2.json) | 0.2449 | 0.3674 | 2 | 0.2929 | 216594 | 76.6 | 160.9 |
| ramp | [f-coarse](ramp/f-coarse.json) | 0.4899 | 0.7348 | 1 | 3.2532 | 55164 | 17.0 | 61.2 |
| ramp | [f-coarse-order2](ramp/f-coarse-order2.json) | 0.4899 | 0.7348 | 2 | 0.2699 | 55164 | 17.0 | 61.0 |
| ramp | [f-fine](ramp/f-fine.json) | 0.1225 | 0.1837 | 1 | 3.3928 | 856790 | 124.7 | 309.1 |
| ramp | [f-fine-order2](ramp/f-fine-order2.json) | 0.1225 | 0.1837 | 2 | 0.4049 | 856790 | 125.3 | 308.9 |
| ramp | [f-fine-fixed-width-order2](ramp/f-fine-fixed-width-order2.json) | 0.1225 | 0.3674 | 2 | 0.5062 | 1754559 | 200.7 | 862.6 |
| ramp | [f-thin-band](ramp/f-thin-band.json) | 0.2449 | 0.2205 | 1 | 7.8132 | 116800 | 26.5 | 61.8 |
| ramp | [f-wide-band](ramp/f-wide-band.json) | 0.2449 | 0.6124 | 1 | 1.7399 | 347086 | 64.0 | 227.7 |
| ramp | [f-wide-band-order2](ramp/f-wide-band-order2.json) | 0.2449 | 0.6124 | 2 | 0.6664 | 347086 | 63.6 | 229.4 |
| fin | [f](fin/f.json) | 0.2000 | 0.7000 | 1 | 22.7864 | 30372 | 10.3 | 21.6 |
| fin | [mesh](fin/mesh.json) | — | — | — | 0.0000 | — | 5.1 | 1.7 |
| fin | [f-coarse](fin/f-coarse.json) | 0.4899 | 0.7348 | 1 | 22.7278 | 2019 | 3.9 | 2.6 |
| fin | [f-coarse-order2](fin/f-coarse-order2.json) | 0.4899 | 0.7348 | 2 | 23.0563 | 2019 | 4.1 | 2.7 |
| fin | [f-fine](fin/f-fine.json) | 0.1225 | 0.1837 | 1 | 0.5019 | 32280 | 7.8 | 10.2 |
| fin | [f-fine-order2](fin/f-fine-order2.json) | 0.1225 | 0.1837 | 2 | 0.6245 | 32280 | 7.8 | 10.4 |
| fin | [f-fine-fixed-width-order2](fin/f-fine-fixed-width-order2.json) | 0.1225 | 0.3674 | 2 | 1.3548 | 66456 | 15.2 | 27.3 |
| fin | [f-thin-band](fin/f-thin-band.json) | 0.2449 | 0.2205 | 1 | 0.0152 | 2678 | 4.0 | 2.0 |
| fin | [f-wide-band](fin/f-wide-band.json) | 0.2449 | 0.6124 | 1 | 22.7760 | 13718 | 5.2 | 9.2 |
| fin | [f-wide-band-order2](fin/f-wide-band-order2.json) | 0.2449 | 0.6124 | 2 | 22.9859 | 13718 | 5.4 | 9.4 |
| mold | [f](mold/f.json) | 0.2449 | 0.3674 | 1 | — | 41111 | 51.0 | 370.4 |
| mold | [f2](mold/f2.json) | 0.2449 | 0.3674 | 2 | — | 41111 | 51.0 | 369.5 |
| mold | [f-coarse](mold/f-coarse.json) | 0.4899 | 0.7348 | 1 | — | 10571 | 55.5 | 281.7 |
| mold | [f-coarse-order2](mold/f-coarse-order2.json) | 0.4899 | 0.7348 | 2 | — | 10571 | 55.2 | 280.9 |
| mold | [f-fine](mold/f-fine.json) | 0.1225 | 0.1837 | 1 | — | 159181 | 71.5 | 369.8 |
| mold | [f-fine-order2](mold/f-fine-order2.json) | 0.1225 | 0.1837 | 2 | — | 159181 | 69.2 | 370.7 |
| mold | [f-fine-fixed-width-order2](mold/f-fine-fixed-width-order2.json) | 0.1225 | 0.3674 | 2 | — | 327003 | 96.2 | 688.6 |
| mold | [f-thin-band](mold/f-thin-band.json) | 0.2449 | 0.2205 | 1 | — | 24348 | 56.6 | 266.8 |
| mold | [f-wide-band](mold/f-wide-band.json) | 0.2449 | 0.6124 | 1 | — | 70822 | 59.0 | 418.2 |
| mold | [f-wide-band-order2](mold/f-wide-band-order2.json) | 0.2449 | 0.6124 | 2 | — | 70822 | 63.4 | 418.9 |
| mold | [work-f](mold/work-f.json) | 0.2449 | 0.3674 | 1 | — | 41111 | 123.0 | 637.7 |
| mold | [work-f2](mold/work-f2.json) | 0.2449 | 0.3674 | 2 | — | 41111 | 117.5 | 634.2 |
| mold | [work-bridged-f](mold/work-bridged-f.json) | 0.2449 | 0.3674 | 1 | — | 41111 | 117.8 | 680.8 |
| mold | [work-bridged-f2](mold/work-bridged-f2.json) | 0.2449 | 0.3674 | 2 | — | 41111 | 118.2 | 687.4 |

### Tilted bull on the ramp

Both variants replay the bull with the same fixed tool axis and differ in how the weighted field estimates cross-feed spacing. Crest is the area-weighted percentage within ±20% of the 5 µm target on measured interior crests. Residual p95 is measured over the interior area.

| Solver | Normal section crest (%) | Normal section residual p95 (µm) | Swept envelope crest (%) | Swept envelope residual p95 (µm) |
| --- | ---: | ---: | ---: | ---: |
| h0 | [0.1](ramp-tilted/h0.json) | 2.81 | [98.7](ramp-tilted/h0-envelope.json) | 4.54 |
| h1 | [0.0](ramp-tilted/h1.json) | 2.84 | [98.7](ramp-tilted/h1-envelope.json) | 4.53 |
| h2 | [3.0](ramp-tilted/h2.json) | 2.84 | [98.5](ramp-tilted/h2-envelope.json) | 4.58 |
| f | [0.0](ramp-tilted/f.json) | 2.24 | [65.1](ramp-tilted/f-envelope.json) | 4.28 |
| f2 | [0.0](ramp-tilted/f2.json) | 2.58 | [98.0](ramp-tilted/f2-envelope.json) | 4.41 |
| mesh | [0.5](ramp-tilted/mesh.json) | 2.83 | [96.4](ramp-tilted/mesh-envelope.json) | 4.61 |

### Uniform spacing, weighted spacing and parallel replay

Crest compliance uses the scanline ridge where available and spacing-scale patch maxima otherwise. The raw pointwise fraction and residual p95 are area-based. Parallel uses a fixed XY stepover on the sphere and ramp. The closed lobe has no XY raster control.

| Case | Solver | Uniform crest (%) | Weighted crest (%) | Uniform pointwise (%) | Weighted pointwise (%) | Uniform residual p95 (µm) | Weighted residual p95 (µm) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| sphere | [h0](sphere/h0.json) | 96.7 | 97.0 | 14.7 | 10.3 | 10.02 | 9.08 |
| sphere | [h1](sphere/h1.json) | 96.6 | 97.0 | 15.3 | 11.2 | 10.05 | 9.15 |
| sphere | [h2](sphere/h2.json) | 96.6 | 96.9 | 14.9 | 9.7 | 9.99 | 9.09 |
| sphere | [f](sphere/f.json) | 95.4 | 51.1 | 8.0 | 3.3 | 8.51 | 7.71 |
| sphere | [f2](sphere/f2.json) | 96.5 | 96.8 | 13.1 | 8.8 | 9.55 | 8.67 |
| sphere | [mesh](sphere/mesh.json) | 96.5 | 97.1 | 13.2 | 9.6 | 10.31 | 9.09 |
| sphere | [parallel](sphere/parallel.json) | 77.5 | — | 12.4 | — | 10.83 | — |
| ramp | [h0](ramp/h0.json) | 86.8 | 99.0 | 10.8 | 11.4 | 8.89 | 9.29 |
| ramp | [h1](ramp/h1.json) | 86.9 | 98.6 | 10.1 | 10.6 | 9.37 | 9.10 |
| ramp | [h2](ramp/h2.json) | 87.0 | 98.5 | 10.5 | 10.6 | 9.22 | 9.11 |
| ramp | [f](ramp/f.json) | 76.6 | 81.3 | 7.4 | 7.2 | 9.31 | 8.81 |
| ramp | [f2](ramp/f2.json) | 88.5 | 98.8 | 10.6 | 10.7 | 9.18 | 8.96 |
| ramp | [mesh](ramp/mesh.json) | 86.8 | 97.9 | 11.0 | 10.0 | 9.07 | 9.49 |
| ramp | [parallel](ramp/parallel.json) | 61.3 | — | 12.1 | — | 14.64 | — |
| lobe | [h0](lobe/h0.json) | 62.3 | 66.2 | 15.9 | 15.6 | 10.90 | 10.76 |
| lobe | [h1](lobe/h1.json) | 95.4 | 95.4 | 10.9 | 10.9 | 9.11 | 9.11 |
| lobe | [h2](lobe/h2.json) | 96.0 | 95.9 | 11.2 | 11.1 | 9.18 | 9.18 |
| lobe | [f](lobe/f.json) | 95.1 | 95.1 | 11.0 | 11.0 | 8.95 | 8.95 |
| lobe | [f2](lobe/f2.json) | 95.3 | 95.3 | 11.3 | 11.3 | 9.15 | 9.15 |
| lobe | [mesh](lobe/mesh.json) | 95.1 | 95.1 | 11.0 | 11.0 | 8.95 | 8.95 |

### Analytic distance and contour convergence

Errors are p95 absolute distance and within-level analytic jitter in mm. The level offset is the p95 absolute offset of a level's median analytic distance from its requested value, reported at 4×. Empirical orders use the corresponding error ratio log₂(Ecoarse/Efine) at each doubling of nominal resolution. Mesh marching has no diffusion time. The good sphere uses concentric rings with circumferential resolution scaled to the ring radius. The good ramp and lobe controls use structured meshes.

| Case | Tessellation | Solver | m | Distance p95 1× / 2× / 4× (mm) | Distance order 1→2 / 2→4 | Jitter p95 1× / 2× / 4× (mm) | Jitter order 1→2 / 2→4 | Level offset p95 4× (mm) |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| sphere | Good | h0 | 1 | [0.0071](sphere/h0-resolution-1x.json) / [0.0022](sphere/h0-resolution-2x.json) / [0.0007](sphere/h0-resolution-4x.json) | 1.70 / 1.58 | [0.0080](sphere/h0-resolution-1x.json) / [0.0026](sphere/h0-resolution-2x.json) / [0.0009](sphere/h0-resolution-4x.json) | 1.61 / 1.55 | 0.0001 |
| sphere | Good | h2 | 1 | [0.0073](sphere/h2-resolution-1x.json) / [0.0022](sphere/h2-resolution-2x.json) / [0.0007](sphere/h2-resolution-4x.json) | 1.76 / 1.54 | [0.0080](sphere/h2-resolution-1x.json) / [0.0027](sphere/h2-resolution-2x.json) / [0.0009](sphere/h2-resolution-4x.json) | 1.59 / 1.56 | 0.0001 |
| sphere | Good | mesh | — | [0.0795](sphere/mesh-resolution-1x.json) / [0.0398](sphere/mesh-resolution-2x.json) / [0.0202](sphere/mesh-resolution-4x.json) | 1.00 / 0.98 | [0.0259](sphere/mesh-resolution-1x.json) / [0.0138](sphere/mesh-resolution-2x.json) / [0.0071](sphere/mesh-resolution-4x.json) | 0.91 / 0.96 | 0.0224 |
| sphere-apex | Good | h0 | 1 | [0.0487](sphere-apex/h0-resolution-1x.json) / [0.0241](sphere-apex/h0-resolution-2x.json) / [0.0124](sphere-apex/h0-resolution-4x.json) | 1.01 / 0.96 | [0.0044](sphere-apex/h0-resolution-1x.json) / [0.0022](sphere-apex/h0-resolution-2x.json) / [0.0015](sphere-apex/h0-resolution-4x.json) | 0.99 / 0.56 | 0.0108 |
| sphere-apex | Good | h2 | 1 | [0.0478](sphere-apex/h2-resolution-1x.json) / [0.0239](sphere-apex/h2-resolution-2x.json) / [0.0123](sphere-apex/h2-resolution-4x.json) | 1.00 / 0.96 | [0.0050](sphere-apex/h2-resolution-1x.json) / [0.0028](sphere-apex/h2-resolution-2x.json) / [0.0018](sphere-apex/h2-resolution-4x.json) | 0.85 / 0.63 | 0.0104 |
| sphere-apex | Good | mesh | — | [0.2149](sphere-apex/mesh-resolution-1x.json) / [0.1309](sphere-apex/mesh-resolution-2x.json) / [0.0775](sphere-apex/mesh-resolution-4x.json) | 0.72 / 0.76 | [0.1537](sphere-apex/mesh-resolution-1x.json) / [0.0930](sphere-apex/mesh-resolution-2x.json) / [0.0549](sphere-apex/mesh-resolution-4x.json) | 0.72 / 0.76 | 0.0702 |
| ramp-point | Good | h0 | 1 | [0.5040](ramp-point/h0-resolution-1x.json) / [0.4997](ramp-point/h0-resolution-2x.json) / [0.5291](ramp-point/h0-resolution-4x.json) | 0.01 / -0.08 | [0.3613](ramp-point/h0-resolution-1x.json) / [0.2858](ramp-point/h0-resolution-2x.json) / [0.2589](ramp-point/h0-resolution-4x.json) | 0.34 / 0.14 | 0.4837 |
| ramp-point | Good | h2 | 1 | [0.5040](ramp-point/h2-resolution-1x.json) / [0.4997](ramp-point/h2-resolution-2x.json) / [0.5291](ramp-point/h2-resolution-4x.json) | 0.01 / -0.08 | [0.3613](ramp-point/h2-resolution-1x.json) / [0.2858](ramp-point/h2-resolution-2x.json) / [0.2589](ramp-point/h2-resolution-4x.json) | 0.34 / 0.14 | 0.4837 |
| ramp-point | Good | mesh | — | [0.3438](ramp-point/mesh-resolution-1x.json) / [0.2080](ramp-point/mesh-resolution-2x.json) / [0.1094](ramp-point/mesh-resolution-4x.json) | 0.73 / 0.93 | [0.2074](ramp-point/mesh-resolution-1x.json) / [0.1135](ramp-point/mesh-resolution-2x.json) / [0.0630](ramp-point/mesh-resolution-4x.json) | 0.87 / 0.85 | 0.0891 |
| lobe-point | Good | h0 | 1 | [0.3928](lobe-point/h0-resolution-1x.json) / [0.2531](lobe-point/h0-resolution-2x.json) / [0.1838](lobe-point/h0-resolution-4x.json) | 0.63 / 0.46 | [0.2127](lobe-point/h0-resolution-1x.json) / [0.1512](lobe-point/h0-resolution-2x.json) / [0.1216](lobe-point/h0-resolution-4x.json) | 0.49 / 0.31 | 0.1404 |
| lobe-point | Good | h2 | 1 | [0.3928](lobe-point/h2-resolution-1x.json) / [0.2531](lobe-point/h2-resolution-2x.json) / [0.1838](lobe-point/h2-resolution-4x.json) | 0.63 / 0.46 | [0.2127](lobe-point/h2-resolution-1x.json) / [0.1512](lobe-point/h2-resolution-2x.json) / [0.1216](lobe-point/h2-resolution-4x.json) | 0.49 / 0.31 | 0.1404 |
| lobe-point | Good | mesh | — | [0.2762](lobe-point/mesh-resolution-1x.json) / [0.1973](lobe-point/mesh-resolution-2x.json) / [0.0860](lobe-point/mesh-resolution-4x.json) | 0.49 / 1.20 | [0.1263](lobe-point/mesh-resolution-1x.json) / [0.0934](lobe-point/mesh-resolution-2x.json) / [0.0435](lobe-point/mesh-resolution-4x.json) | 0.44 / 1.10 | 0.0655 |
| ramp-point | Unstructured | h0 | 1 | [0.3189](ramp-point/h0-unstructured-1x-m1.json) / [0.3249](ramp-point/h0-unstructured-2x-m1.json) / [0.3444](ramp-point/h0-unstructured-4x-m1.json) | -0.03 / -0.08 | [0.2019](ramp-point/h0-unstructured-1x-m1.json) / [0.1191](ramp-point/h0-unstructured-2x-m1.json) / [0.0926](ramp-point/h0-unstructured-4x-m1.json) | 0.76 / 0.36 | 0.3302 |
| ramp-point | Unstructured | h0 | 4 | [0.6443](ramp-point/h0-unstructured-1x-m4.json) / [0.2889](ramp-point/h0-unstructured-2x-m4.json) / [0.1302](ramp-point/h0-unstructured-4x-m4.json) | 1.16 / 1.15 | [0.4426](ramp-point/h0-unstructured-1x-m4.json) / [0.2066](ramp-point/h0-unstructured-2x-m4.json) / [0.1031](ramp-point/h0-unstructured-4x-m4.json) | 1.10 / 1.00 | 0.0558 |
| ramp-point | Unstructured | h0 | 16 | [1.4872](ramp-point/h0-unstructured-1x-m16.json) / [0.7176](ramp-point/h0-unstructured-2x-m16.json) / [0.3693](ramp-point/h0-unstructured-4x-m16.json) | 1.05 / 0.96 | [0.9495](ramp-point/h0-unstructured-1x-m16.json) / [0.4418](ramp-point/h0-unstructured-2x-m16.json) / [0.2088](ramp-point/h0-unstructured-4x-m16.json) | 1.10 / 1.08 | 0.2962 |
| ramp-point | Unstructured | h2 | 1 | [0.3290](ramp-point/h2-unstructured-1x-m1.json) / [0.3249](ramp-point/h2-unstructured-2x-m1.json) / [0.3444](ramp-point/h2-unstructured-4x-m1.json) | 0.02 / -0.08 | [0.2109](ramp-point/h2-unstructured-1x-m1.json) / [0.1191](ramp-point/h2-unstructured-2x-m1.json) / [0.0926](ramp-point/h2-unstructured-4x-m1.json) | 0.82 / 0.36 | 0.3302 |
| ramp-point | Unstructured | h2 | 4 | [0.6436](ramp-point/h2-unstructured-1x-m4.json) / [0.2889](ramp-point/h2-unstructured-2x-m4.json) / [0.1302](ramp-point/h2-unstructured-4x-m4.json) | 1.16 / 1.15 | [0.4438](ramp-point/h2-unstructured-1x-m4.json) / [0.2066](ramp-point/h2-unstructured-2x-m4.json) / [0.1031](ramp-point/h2-unstructured-4x-m4.json) | 1.10 / 1.00 | 0.0559 |
| ramp-point | Unstructured | h2 | 16 | [1.4857](ramp-point/h2-unstructured-1x-m16.json) / [0.7176](ramp-point/h2-unstructured-2x-m16.json) / [0.3693](ramp-point/h2-unstructured-4x-m16.json) | 1.05 / 0.96 | [0.9496](ramp-point/h2-unstructured-1x-m16.json) / [0.4418](ramp-point/h2-unstructured-2x-m16.json) / [0.2088](ramp-point/h2-unstructured-4x-m16.json) | 1.10 / 1.08 | 0.2962 |
| ramp-point | Unstructured | mesh | — | [0.3546](ramp-point/mesh-unstructured-1x.json) / [0.2092](ramp-point/mesh-unstructured-2x.json) / [0.1126](ramp-point/mesh-unstructured-4x.json) | 0.76 / 0.89 | [0.1174](ramp-point/mesh-unstructured-1x.json) / [0.0802](ramp-point/mesh-unstructured-2x.json) / [0.0406](ramp-point/mesh-unstructured-4x.json) | 0.55 / 0.98 | 0.0994 |
| lobe-point | Unstructured | h0 | 1 | [0.3368](lobe-point/h0-unstructured-1x-m1.json) / [0.2003](lobe-point/h0-unstructured-2x-m1.json) / [0.1337](lobe-point/h0-unstructured-4x-m1.json) | 0.75 / 0.58 | [0.1767](lobe-point/h0-unstructured-1x-m1.json) / [0.1012](lobe-point/h0-unstructured-2x-m1.json) / [0.0667](lobe-point/h0-unstructured-4x-m1.json) | 0.80 / 0.60 | 0.0781 |
| lobe-point | Unstructured | h0 | 4 | [0.4679](lobe-point/h0-unstructured-1x-m4.json) / [0.2304](lobe-point/h0-unstructured-2x-m4.json) / [0.1122](lobe-point/h0-unstructured-4x-m4.json) | 1.02 / 1.04 | [0.3307](lobe-point/h0-unstructured-1x-m4.json) / [0.1510](lobe-point/h0-unstructured-2x-m4.json) / [0.0723](lobe-point/h0-unstructured-4x-m4.json) | 1.13 / 1.06 | 0.0657 |
| lobe-point | Unstructured | h0 | 16 | [0.9596](lobe-point/h0-unstructured-1x-m16.json) / [0.5051](lobe-point/h0-unstructured-2x-m16.json) / [0.2609](lobe-point/h0-unstructured-4x-m16.json) | 0.93 / 0.95 | [0.7365](lobe-point/h0-unstructured-1x-m16.json) / [0.3238](lobe-point/h0-unstructured-2x-m16.json) / [0.1436](lobe-point/h0-unstructured-4x-m16.json) | 1.19 / 1.17 | 0.2003 |
| lobe-point | Unstructured | h2 | 1 | [0.3370](lobe-point/h2-unstructured-1x-m1.json) / [0.2003](lobe-point/h2-unstructured-2x-m1.json) / [0.1337](lobe-point/h2-unstructured-4x-m1.json) | 0.75 / 0.58 | [0.1768](lobe-point/h2-unstructured-1x-m1.json) / [0.1012](lobe-point/h2-unstructured-2x-m1.json) / [0.0667](lobe-point/h2-unstructured-4x-m1.json) | 0.80 / 0.60 | 0.0781 |
| lobe-point | Unstructured | h2 | 4 | [0.4680](lobe-point/h2-unstructured-1x-m4.json) / [0.2304](lobe-point/h2-unstructured-2x-m4.json) / [0.1122](lobe-point/h2-unstructured-4x-m4.json) | 1.02 / 1.04 | [0.3307](lobe-point/h2-unstructured-1x-m4.json) / [0.1510](lobe-point/h2-unstructured-2x-m4.json) / [0.0723](lobe-point/h2-unstructured-4x-m4.json) | 1.13 / 1.06 | 0.0657 |
| lobe-point | Unstructured | h2 | 16 | [0.9604](lobe-point/h2-unstructured-1x-m16.json) / [0.5051](lobe-point/h2-unstructured-2x-m16.json) / [0.2609](lobe-point/h2-unstructured-4x-m16.json) | 0.93 / 0.95 | [0.7366](lobe-point/h2-unstructured-1x-m16.json) / [0.3238](lobe-point/h2-unstructured-2x-m16.json) / [0.1436](lobe-point/h2-unstructured-4x-m16.json) | 1.19 / 1.17 | 0.2003 |
| lobe-point | Unstructured | mesh | — | [0.3356](lobe-point/mesh-unstructured-1x.json) / [0.2080](lobe-point/mesh-unstructured-2x.json) / [0.1124](lobe-point/mesh-unstructured-4x.json) | 0.69 / 0.89 | [0.1089](lobe-point/mesh-unstructured-1x.json) / [0.0824](lobe-point/mesh-unstructured-2x.json) / [0.0462](lobe-point/mesh-unstructured-4x.json) | 0.40 / 0.83 | 0.1039 |

### H1 diffusion time on the good sphere

Both rows use the same H1 target remesh edge and working-mesh resolutions. Common time measures h on the working mesh to compare H0/H1/H2 at equal physical diffusion time. Native time measures h on the remesh to compare H1 across working resolutions while maintaining diffusion at its discretization scale.

| H1 time basis | Actual t 1× / 2× / 4× (mm²) | Distance p95 1× / 2× / 4× (mm) | Distance order 1→2 / 2→4 | Jitter p95 1× / 2× / 4× (mm) | Jitter order 1→2 / 2→4 | Level offset p95 4× (mm) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Common | 0.4377 / 0.1099 / 0.0275 | [0.0723](sphere/h1-resolution-1x.json) / [0.2287](sphere/h1-resolution-2x.json) / [0.5979](sphere/h1-resolution-4x.json) | -1.66 / -1.39 | [0.0106](sphere/h1-resolution-1x.json) / [0.1439](sphere/h1-resolution-2x.json) / [0.2241](sphere/h1-resolution-4x.json) | -3.76 / -0.64 | 0.5694 |
| Native | 0.2421 / 0.2530 / 0.2403 | [0.1240](sphere/h1-local-resolution-1x.json) / [0.0995](sphere/h1-local-resolution-2x.json) / [0.0969](sphere/h1-local-resolution-4x.json) | 0.32 / 0.04 | [0.0172](sphere/h1-local-resolution-1x.json) / [0.0690](sphere/h1-local-resolution-2x.json) / [0.0415](sphere/h1-local-resolution-4x.json) | -2.00 / 0.73 | 0.0902 |
