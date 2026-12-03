# S5 run 17 coupon audit

The starting revision is `a21c41dc`. The run 16 audit executes harmonic-trial planning, tagged planar compare and the independent reachable-stock raster. Double rows use nominal-scale areas and lengths. The residue gate is the larger of 1 mm² or 0.5% of ideal reachable area at nominal scale. Crossing columns and gate X use the same-family evaluator. Across-family crossings are diagnostic. Gate M is unassigned for this automated matrix, and posted omission gate O requires production replay. The other gate symbols, column definitions and relative twin tolerances follow run 16.

[Run 16 methods and frozen inputs](../run16/coupons.md)

## Untouched NixOS baseline

| Coupon | Result | Gates | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| e-one-boss | FAIL | P P P P — F F F — P | 39.0/44.5 | 0.000 / 0 | 0 / 2 | 1/1 | 0.0% | 1705.887/1873.406 | 8.15 | 0.469 | [View](baseline/e-one-boss/base.png) |
| f-two-bosses | FAIL | P P P F — F F F — P | 42.0/55.5 | 0.000 / 0 | 19 / 33 | 47/47 | 34.7% | 794.909/1904.766 | 1569.52 | 1.249 | [View](baseline/f-two-bosses/base.png) |
| h-bottleneck | FAIL | P P P P — F F F — P | 41.0/56.0 | 0.000 / 0 | 0 / 87 | 3/3 | 2.7% | 1040.150/1546.207 | 659.61 | 1.212 | [View](baseline/h-bottleneck/base.png) |
| i-funnel | FAIL | P P P F — F F F — P | 35.0/48.5 | 0.000 / 0 | 35 / 17 | 19/19 | 6.7% | 1232.095/1411.260 | 64.62 | 0.401 | [View](baseline/i-funnel/base.png) |

| Case / twin | Relative result | Gates | P95/max ° | Cross/rev/tiny · air | Cut mm · residue/ideal mm² | Passes · families | Differences | Views |
| --- | --- | --- | ---: | ---: | ---: | --- | --- | --- |
| e-one-boss / rotate | **FAIL** | P P P P — F F F — P | 37.5/47.0 | 0/5/5 · 11.7% | 23.55 · 1698.056/1871.982 | 4 · leftover 3 morph 2 | passes/families, cut +15.39 mm | [Base](baseline/e-one-boss/base.png) · [Twin](baseline/e-one-boss/rotate.png) |
| e-one-boss / shift | Match | P P P P — F F F — P | 39.0/44.5 | 0/2/1 · 0.0% | 8.15 · 1705.887/1873.406 | 1 · morph 1 | Within tolerance | [Base](baseline/e-one-boss/base.png) · [Twin](baseline/e-one-boss/shift.png) |
| e-one-boss / mirror | **FAIL** | P P P P — F F F — P | 38.5/48.5 | 0/6/9 · 36.5% | 29.90 · 1697.229/1873.406 | 7 · leftover 6 morph 1 | passes/families, cut +21.75 mm | [Base](baseline/e-one-boss/base.png) · [Twin](baseline/e-one-boss/mirror.png) |
| e-one-boss / double | **FAIL** | P P P F — F F F — P | 30.5/51.5 | 76/24/54 · 49.2% | 186.59 · 1679.845/1873.406 | 41 · leftover 41 morph 1 | passes/families, cut +178.43 mm, new X failure | [Base](baseline/e-one-boss/base.png) · [Twin](baseline/e-one-boss/double.png) |
| f-two-bosses / rotate | **FAIL** | P P P F — F F F — P | 40.0/55.5 | 7/16/25 · 22.5% | 76.43 · 1543.412/1902.744 | 13 · leftover 11 morph 3 | passes/families, cut -1493.09 mm, residue +748.50 mm² | [Base](baseline/f-two-bosses/base.png) · [Twin](baseline/f-two-bosses/rotate.png) |
| f-two-bosses / shift | Match | P P P F — F F F — P | 42.0/55.5 | 19/33/47 · 34.7% | 1569.52 · 794.909/1904.766 | 54 · wall 46 morph 22 leftover 10 | Within tolerance | [Base](baseline/f-two-bosses/base.png) · [Twin](baseline/f-two-bosses/shift.png) |
| f-two-bosses / mirror | **FAIL** | P P P F — F F F — P | 42.0/56.0 | 22/50/53 · 29.7% | 2887.09 · 46.063/1904.766 | 63 · wall 76 morph 43 | passes/families, cut +1317.57 mm, residue -748.85 mm² | [Base](baseline/f-two-bosses/base.png) · [Twin](baseline/f-two-bosses/mirror.png) |
| f-two-bosses / double | **FAIL** | P P P F — F F F — P | 41.0/57.0 | 344/76/167 · 35.1% | 2142.31 · 755.130/1904.766 | 151 · leftover 78 wall 76 morph 22 | passes/families, cut +572.79 mm, residue -39.78 mm² | [Base](baseline/f-two-bosses/base.png) · [Twin](baseline/f-two-bosses/double.png) |
| h-bottleneck / rotate | **FAIL** | P P P F — F F F — P | 42.5/50.0 | 4/63/10 · 7.4% | 1023.63 · 877.131/1550.048 | 33 · wall 46 morph 16 | passes/families, cut +364.03 mm, residue -163.02 mm², new X failure | [Base](baseline/h-bottleneck/base.png) · [Twin](baseline/h-bottleneck/rotate.png) |
| h-bottleneck / shift | Match | P P P P — F F F — P | 41.0/56.0 | 0/87/3 · 2.7% | 659.61 · 1040.150/1546.207 | 100 · wall 129 morph 1 | Within tolerance | [Base](baseline/h-bottleneck/base.png) · [Twin](baseline/h-bottleneck/shift.png) |
| h-bottleneck / mirror | **FAIL** | P P P P — F F F — P | 39.5/56.5 | 0/90/4 · 1.8% | 641.80 · 1063.564/1546.207 | 102 · wall 131 morph 1 | passes/families | [Base](baseline/h-bottleneck/base.png) · [Twin](baseline/h-bottleneck/mirror.png) |
| h-bottleneck / double | **FAIL** | P P P P — F F F — P | 40.0/56.5 | 0/94/2 · 0.8% | 601.05 · 1060.436/1546.207 | 236 · wall 257 morph 1 | passes/families, cut -58.56 mm | [Base](baseline/h-bottleneck/base.png) · [Twin](baseline/h-bottleneck/double.png) |
| i-funnel / rotate | **FAIL** | P P P P — F F F — P | 39.0/44.5 | 0/3/3 · 7.1% | 13.64 · 1242.817/1411.866 | 2 · morph 1 leftover 1 | passes/families, cut -50.97 mm | [Base](baseline/i-funnel/base.png) · [Twin](baseline/i-funnel/rotate.png) |
| i-funnel / shift | Match | P P P F — F F F — P | 35.0/48.5 | 35/17/19 · 6.7% | 64.62 · 1232.095/1411.260 | 10 · leftover 10 morph 1 | Within tolerance | [Base](baseline/i-funnel/base.png) · [Twin](baseline/i-funnel/shift.png) |
| i-funnel / mirror | **FAIL** | P P P P — F F F — P | 39.0/44.5 | 0/2/1 · 0.0% | 8.15 · 1243.819/1411.260 | 1 · morph 1 | passes/families, cut -56.47 mm | [Base](baseline/i-funnel/base.png) · [Twin](baseline/i-funnel/mirror.png) |
| i-funnel / double | **FAIL** | P P P F — F F F — P | 41.5/50.5 | 1081/57/378 · 55.1% | 950.76 · 676.907/1411.260 | 184 · leftover 181 morph 24 wall 1 | passes/families, cut +886.14 mm, residue -555.19 mm² | [Base](baseline/i-funnel/base.png) · [Twin](baseline/i-funnel/double.png) |

| Case | Across-family crossings | Short family passes | Fed-air runs | Plan s |
| --- | ---: | ---: | ---: | ---: |
| e-one-boss / base | 0 | 0 | 0 | 0.469 |
| e-one-boss / rotate | 2 | 0 | 2 | 0.490 |
| e-one-boss / shift | 0 | 0 | 0 | 0.422 |
| e-one-boss / mirror | 5 | 0 | 4 | 0.626 |
| e-one-boss / double | 38 | 4 | 31 | 0.941 |
| f-two-bosses / base | 15 | 6 | 34 | 1.249 |
| f-two-bosses / rotate | 14 | 3 | 15 | 0.877 |
| f-two-bosses / shift | 15 | 6 | 34 | 1.329 |
| f-two-bosses / mirror | 0 | 10 | 44 | 1.524 |
| f-two-bosses / double | 38 | 25 | 101 | 1.997 |
| h-bottleneck / base | 0 | 18 | 2 | 1.212 |
| h-bottleneck / rotate | 0 | 2 | 9 | 0.984 |
| h-bottleneck / shift | 0 | 18 | 2 | 1.223 |
| h-bottleneck / mirror | 0 | 12 | 3 | 1.234 |
| h-bottleneck / double | 0 | 15 | 1 | 1.405 |
| i-funnel / base | 19 | 2 | 6 | 0.401 |
| i-funnel / rotate | 4 | 0 | 1 | 0.197 |
| i-funnel / shift | 19 | 2 | 6 | 0.248 |
| i-funnel / mirror | 0 | 0 | 0 | 0.162 |
| i-funnel / double | 241 | 0 | 368 | 3.236 |
