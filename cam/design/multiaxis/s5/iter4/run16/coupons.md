# S5 run 16 — coupon robustness

The front control is `6dbd1a73` with the fronts merged from `cd44b84b`. All 80 inputs used harmonic-trial with the run 15d settings. The 2× trials scale the dimensional inputs with the cutter. The coupon and isolated-twin audits use planar replay. The Mold slot change runs in final stock certification.

**1 of 13** coupon baselines passed the applicable measured gates. **26 of 64** twins departed from the baseline tolerance or introduced a gate failure, including 17/52 synthetic twins and 9/12 real-level twins. The matrix records absolute gate status and the relative comparison for each case.

## Gates and measurement

The nominal cutter radius is 6 mm, stepdown 4.2 mm and stepover 1.7999963565 mm. The engagement aim is 45.5730°. Coupon boundaries have a uniform 0.0004 mm construction clearance on offset keep boundaries. Coupon m uses an exact line centre domain at a physical width of 12 mm. The reserved bore in coupon j is represented as a protected plug assigned to a separate operation.

- **E** permits up to 110% of aim (50.1303°) for normal cutting and up to 125% (56.9662°) on recorded finishing under 1% of lateral cut length. The spike's refined verifier decides near-threshold samples. P95 and max are the 0.5° histogram measurements.
- **D** requires zero non-climb length. **C** requires zero uncleared at-depth travel chords on the independent planar check, which includes a 0.05 mm clearance margin. **X** requires zero loaded crossings across distinct passes. **O** is zero omitted source chords in posted final certification. **V** requires zero in-cut reversals.
- **T** uses the spike's existing tiny-move gate, which allows recorded exceptions. **R** uses the larger of 1 mm² at nominal scale or 0.5% of ideal reachable area. The ideal is the stock inside removable geometry, outside the protected geometry, and within a radius of a legal centre. The independent R/64 raster uses the continuum centre-domain dilation, including degenerate centre lines. It subtracts the swept capsules of cuts and entries active at the level and reports only the remaining reachable cells. Corner material beyond the cutter-disc reach is excluded.
- **M** records the visual review. **G** requires legal centres and zero protected overlap. The JSON also carries the spike orderliness checks, tiny-move and stock witnesses, lead crossings, exact cut and fed-air lengths, and the independent replay's geometry diagnostics.

The table uses `P` for pass, `F` for failure and `—` for an unmeasured gate. The final posted harness reconstructs stock, native entries, other levels and the operation plan from STEP. The supplied planar coupons and isolated transformed levels lack that full setup. The rows use the independent spike evaluator, so source-cut omissions and posted CuttingQuality and CycleSplit are unmeasured. Ramp-only rows also have no lateral engagement or direction samples. The spike's fed-air share and other orderliness checks are reported separately from the requested gate roll-up. *Pass indicates all measured gates passed.* [Machine-readable measurements and exact witnesses](measurements.json)

## Coupon baselines

Gate flags are ordered **E D C X O V T R M G**. Wrong-direction length is in mm and contact counts are chords. Tiny counts read unexcepted / total. The residue column reads remaining / ideal reachable area. Cut length is the lateral cutting length excluding entry ramps.

| Coupon | Result | Gates | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band | FAIL | — — P P — P P F F P | — | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 351.343/351.343 | 0.00 | 0.015 | [View](a-straight-band/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/a-straight-band/level-0.json) |
| b-convex-band | Pass* | P P P P — P P P P P | 40.0/46.5 | 0.000 / 0 | 0 / 0 | 0/14 | 6.1% | 1.195/1277.736 | 1256.02 | 0.121 | [View](b-convex-band/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/b-convex-band/level-0.json) |
| c-round-pocket | FAIL | P P P P — F F F F P | 39.0/42.0 | 0.000 / 0 | 0 / 2 | 1/1 | 0.0% | 740.092/907.453 | 8.14 | 0.031 | [View](c-round-pocket/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/c-round-pocket/level-0.json) |
| d-off-centre-rectangle | FAIL | P P P P — F F F F P | 37.5/45.5 | 0.000 / 0 | 0 / 2 | 1/1 | 0.0% | 1143.272/1310.695 | 8.15 | 0.040 | [View](d-off-centre-rectangle/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/d-off-centre-rectangle/level-0.json) |
| e-one-boss | FAIL | P P P P — F F F F P | 39.0/44.5 | 0.000 / 0 | 0 / 2 | 1/1 | 0.0% | 1705.887/1873.406 | 8.15 | 0.050 | [View](e-one-boss/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/e-one-boss/level-0.json) |
| f-two-bosses | FAIL | P P P P — F F F F P | 38.0/43.0 | 0.000 / 0 | 0 / 4 | 2/2 | 0.0% | 1570.017/1904.766 | 16.28 | 0.049 | [View](f-two-bosses/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/f-two-bosses/level-0.json) |
| g-narrow-channel | FAIL | P P P P — P P F P P | 15.0/49.5 | 0.000 / 0 | 0 / 0 | 0/8 | 0.3% | 30.902/694.336 | 84.72 | 0.020 | [View](g-narrow-channel/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/g-narrow-channel/level-0.json) |
| h-bottleneck | FAIL | P P P P — F F F F P | 40.5/42.5 | 0.000 / 0 | 0 / 2 | 1/1 | 0.0% | 1378.775/1546.207 | 8.15 | 0.032 | [View](h-bottleneck/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/h-bottleneck/level-0.json) |
| i-funnel | FAIL | P P P P — F F F F P | 39.5/42.5 | 0.000 / 0 | 0 / 2 | 1/1 | 0.0% | 1243.907/1411.260 | 8.15 | 0.026 | [View](i-funnel/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/i-funnel/level-0.json) |
| j-reserved-bore | FAIL | P P P P — F F F F P | 42.0/50.0 | 0.000 / 0 | 0 / 37 | 1/1 | 0.0% | 654.715/1074.437 | 352.32 | 0.040 | [View](j-reserved-bore/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/j-reserved-bore/level-0.json) |
| k-one-pass-skin | FAIL | P P P P — P P F F P | 28.0/42.0 | 0.000 / 0 | 0 / 0 | 0/0 | 0.0% | 7.093/202.219 | 369.05 | 0.865 | [View](k-one-pass-skin/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/k-one-pass-skin/level-0.json) |
| l-asymmetric-skin | FAIL | P P P P — P F F F P | 37.0/47.5 | 0.000 / 0 | 0 / 0 | 14/14 | 18.2% | 2.347/452.241 | 772.36 | 0.067 | [View](l-asymmetric-skin/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/l-asymmetric-skin/level-0.json) |
| m-tool-diameter | FAIL | — — P P — P F P P P | — | 0.000 / 0 | 0 / 0 | 1/1 | 50.0% | 0.000/641.250 | 0.00 | 0.003 | [View](m-tool-diameter/base.png) · [JSON](../../../../../spikes/s5-front/coupons/run16/m-tool-diameter/level-0.json) |

## Isolated real-level baselines

| Level | Result | Gates | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| bracket-l4 | Pass* | P P P P — P P P P P | 44.5/45.0 | 0.000 / 0 | 0 / 0 | 0/3 | 0.0% | 0.290/1528.620 | 1133.25 | 0.101 | [View](bracket-l4/base.png) · local dump |
| manifold-l5 | FAIL | P P P F — F F F F P | 35.5/56.5 | 0.000 / 0 | 70 / 46 | 107/107 | 12.9% | 1001.355/2483.543 | 2011.79 | 1.719 | [View](manifold-l5/base.png) · local dump |
| mold-l11 | FAIL | P P P F — F F F P P | 43.5/56.5 | 0.000 / 0 | 79 / 8 | 119/130 | 12.8% | 179.358/4804.611 | 5952.02 | 1.356 | [View](mold-l11/base.png) · local dump |

## Twins

Rotation is +37° and translation is (+0.37, −1.13) mm. Reflection flips X and restores polygon and closed entry-ramp winding. Double scales XY, depth, tool radius and stepover together. The planner replans climb after each transform. Double rows divide length by two and area by four. A twin matches if its emitted pass/family histogram is identical, lateral cut length differs by at most 3%, reachable residue differs by at most 3% with a 1 mm² floor, and no requested gate or tagged replay turns into a failure. Absolute baseline failures may persist in a matching twin. The histogram uses emitted tags and the JSON separately gives the evaluator's pass count.

For Mold L11 rotate, shift and double, the tagged evaluator rejects a lead range containing a rapid. Their numbers and pictures come from rerunning the evaluator after dropping only lead tags from a diagnostic copy. The original plan is retained and tagged replay fails. Rotated Manifold L5 panics before emitting a path and its image shows the input geometry.

| Case / twin | Relative result | Gates | P95/max ° | Cross/rev/tiny · air | Cut mm · residue/ideal mm² | Passes · families | Differences | Views |
| --- | --- | --- | ---: | ---: | ---: | --- | --- | --- |
| a-straight-band / rotate | Match | — — P P — P P F F P | — | 0/0/0 · 0.0% | 0.00 · 350.007/350.007 | 0 · — | Within tolerance | [Base](a-straight-band/base.png) · [Twin](a-straight-band/rotate.png) |
| a-straight-band / shift | Match | — — P P — P P F F P | — | 0/0/0 · 0.0% | 0.00 · 351.343/351.343 | 0 · — | Within tolerance | [Base](a-straight-band/base.png) · [Twin](a-straight-band/shift.png) |
| a-straight-band / mirror | Match | — — P P — P P F F P | — | 0/0/0 · 0.0% | 0.00 · 351.343/351.343 | 0 · — | Within tolerance | [Base](a-straight-band/base.png) · [Twin](a-straight-band/mirror.png) |
| a-straight-band / double | Match | — — P P — P P F F P | — | 0/0/0 · 0.0% | 0.00 · 351.343/351.343 | 0 · — | Within tolerance | [Base](a-straight-band/base.png) · [Twin](a-straight-band/double.png) |
| b-convex-band / rotate | **FAIL** | P P P P — P F F F P | 39.5/45.5 | 0/0/7 · 1.0% | 1878.30 · 38.417/1276.383 | 22 · ring 21 spiral 1 | passes/families, cut +622.28 mm, residue +37.22 mm², new view, residue, tiny | [Base](b-convex-band/base.png) · [Twin](b-convex-band/rotate.png) |
| b-convex-band / shift | Match | P P P P — P P P P P | 40.0/46.5 | 0/0/0 · 6.1% | 1256.02 · 1.195/1277.736 | 34 · ring 34 | Within tolerance | [Base](b-convex-band/base.png) · [Twin](b-convex-band/shift.png) |
| b-convex-band / mirror | Match | P P P P — P P P P P | 40.0/46.5 | 0/0/0 · 6.1% | 1256.02 · 1.195/1277.736 | 34 · ring 34 | Within tolerance | [Base](b-convex-band/base.png) · [Twin](b-convex-band/mirror.png) |
| b-convex-band / double | **FAIL** | P P P P — P P P P P | 40.0/46.5 | 0/0/0 · 6.1% | 1256.51 · 0.703/1277.736 | 33 · ring 33 | passes/families | [Base](b-convex-band/base.png) · [Twin](b-convex-band/double.png) |
| c-round-pocket / rotate | Match | P P P P — F F F F P | 37.0/41.0 | 0/2/1 · 0.0% | 8.14 · 740.145/907.541 | 1 · morph 1 | Within tolerance | [Base](c-round-pocket/base.png) · [Twin](c-round-pocket/rotate.png) |
| c-round-pocket / shift | Match | P P P P — F F F F P | 39.0/42.0 | 0/2/1 · 0.0% | 8.14 · 740.092/907.453 | 1 · morph 1 | Within tolerance | [Base](c-round-pocket/base.png) · [Twin](c-round-pocket/shift.png) |
| c-round-pocket / mirror | Match | P P P P — F F F F P | 37.5/39.5 | 0/2/1 · 0.0% | 8.15 · 739.960/907.453 | 1 · morph 1 | Within tolerance | [Base](c-round-pocket/base.png) · [Twin](c-round-pocket/mirror.png) |
| c-round-pocket / double | Match | P P P P — F F F F P | 39.5/42.0 | 0/2/1 · 0.0% | 8.14 · 740.092/907.453 | 1 · morph 1 | Within tolerance | [Base](c-round-pocket/base.png) · [Twin](c-round-pocket/double.png) |
| d-off-centre-rectangle / rotate | **FAIL** | P P P P — F P F F P | 42.0/48.5 | 0/31/0 · 0.0% | 595.72 · 717.188/1313.060 | 22 · morph 22 | passes/families, cut +587.57 mm, residue -426.08 mm² | [Base](d-off-centre-rectangle/base.png) · [Twin](d-off-centre-rectangle/rotate.png) |
| d-off-centre-rectangle / shift | Match | P P P P — F F F F P | 37.5/45.5 | 0/2/1 · 0.0% | 8.15 · 1143.272/1310.695 | 1 · morph 1 | Within tolerance | [Base](d-off-centre-rectangle/base.png) · [Twin](d-off-centre-rectangle/shift.png) |
| d-off-centre-rectangle / mirror | **FAIL** | P P P P — F F F F P | 38.0/42.0 | 0/4/1 · 0.0% | 16.82 · 1139.309/1310.695 | 2 · morph 2 | passes/families, cut +8.67 mm | [Base](d-off-centre-rectangle/base.png) · [Twin](d-off-centre-rectangle/mirror.png) |
| d-off-centre-rectangle / double | Match | P P P P — F F F F P | 38.0/45.5 | 0/2/1 · 0.0% | 8.15 · 1143.272/1310.695 | 1 · morph 1 | Within tolerance | [Base](d-off-centre-rectangle/base.png) · [Twin](d-off-centre-rectangle/double.png) |
| e-one-boss / rotate | **FAIL** | P P P P — F F F F P | 37.5/46.5 | 0/4/1 · 0.0% | 16.87 · 1700.314/1871.982 | 2 · morph 2 | passes/families, cut +8.72 mm | [Base](e-one-boss/base.png) · [Twin](e-one-boss/rotate.png) |
| e-one-boss / shift | Match | P P P P — F F F F P | 39.0/44.5 | 0/2/1 · 0.0% | 8.15 · 1705.887/1873.406 | 1 · morph 1 | Within tolerance | [Base](e-one-boss/base.png) · [Twin](e-one-boss/shift.png) |
| e-one-boss / mirror | Match | P P P P — F F F F P | 38.5/41.5 | 0/2/1 · 0.0% | 8.14 · 1706.010/1873.406 | 1 · morph 1 | Within tolerance | [Base](e-one-boss/base.png) · [Twin](e-one-boss/mirror.png) |
| e-one-boss / double | Match | P P P P — F F F F P | 39.0/44.5 | 0/2/1 · 0.0% | 8.15 · 1705.887/1873.406 | 1 · morph 1 | Within tolerance | [Base](e-one-boss/base.png) · [Twin](e-one-boss/double.png) |
| f-two-bosses / rotate | **FAIL** | P P P P — F F F F P | 40.0/47.5 | 0/6/2 · 0.0% | 25.30 · 1561.192/1902.744 | 3 · morph 3 | passes/families, cut +9.02 mm | [Base](f-two-bosses/base.png) · [Twin](f-two-bosses/rotate.png) |
| f-two-bosses / shift | Match | P P P P — F F F F P | 38.0/43.0 | 0/4/2 · 0.0% | 16.28 · 1570.017/1904.766 | 2 · morph 2 | Within tolerance | [Base](f-two-bosses/base.png) · [Twin](f-two-bosses/shift.png) |
| f-two-bosses / mirror | **FAIL** | P P P P — F F F F P | 43.0/57.0 | 0/49/11 · 0.9% | 1531.90 · 308.531/1904.766 | 51 · ring 6 morph 43 wall 2 | passes/families, cut +1515.61 mm, residue -1261.49 mm² | [Base](f-two-bosses/base.png) · [Twin](f-two-bosses/mirror.png) |
| f-two-bosses / double | **FAIL** | P P P P — F F F F P | 43.0/54.5 | 0/27/8 · 0.1% | 753.14 · 953.763/1904.766 | 27 · ring 4 morph 22 wall 1 | passes/families, cut +736.86 mm, residue -616.25 mm² | [Base](f-two-bosses/base.png) · [Twin](f-two-bosses/double.png) |
| g-narrow-channel / rotate | **FAIL** | F P P P — P P F P P | 18.0/50.0 | 0/0/0 · 0.8% | 85.32 · 31.614/697.025 | 9 · peel 5 rail 2 troch 2 | passes/families, new engagement | [Base](g-narrow-channel/base.png) · [Twin](g-narrow-channel/rotate.png) |
| g-narrow-channel / shift | Match | P P P P — P P F P P | 15.0/49.5 | 0/0/0 · 0.3% | 84.72 · 30.902/694.336 | 7 · peel 3 rail 2 troch 2 | Within tolerance | [Base](g-narrow-channel/base.png) · [Twin](g-narrow-channel/shift.png) |
| g-narrow-channel / mirror | Match | P P P P — P P F P P | 15.0/49.5 | 0/0/0 · 0.0% | 84.72 · 30.902/694.336 | 7 · peel 3 rail 2 troch 2 | Within tolerance | [Base](g-narrow-channel/base.png) · [Twin](g-narrow-channel/mirror.png) |
| g-narrow-channel / double | **FAIL** | P P P P — P P F P P | 16.0/49.5 | 0/0/0 · 0.3% | 84.95 · 30.410/694.336 | 8 · peel 4 rail 2 troch 2 | passes/families | [Base](g-narrow-channel/base.png) · [Twin](g-narrow-channel/double.png) |
| h-bottleneck / rotate | Match | P P P P — F F F F P | 37.5/43.0 | 0/2/1 · 0.0% | 8.16 · 1382.467/1550.048 | 1 · morph 1 | Within tolerance | [Base](h-bottleneck/base.png) · [Twin](h-bottleneck/rotate.png) |
| h-bottleneck / shift | Match | P P P P — F F F F P | 40.5/42.5 | 0/2/1 · 0.0% | 8.15 · 1378.775/1546.207 | 1 · morph 1 | Within tolerance | [Base](h-bottleneck/base.png) · [Twin](h-bottleneck/shift.png) |
| h-bottleneck / mirror | Match | P P P P — F F F F P | 38.5/39.5 | 0/2/1 · 0.0% | 8.15 · 1378.723/1546.207 | 1 · morph 1 | Within tolerance | [Base](h-bottleneck/base.png) · [Twin](h-bottleneck/mirror.png) |
| h-bottleneck / double | Match | P P P P — F F F F P | 40.0/43.0 | 0/2/1 · 0.0% | 8.15 · 1378.775/1546.207 | 1 · morph 1 | Within tolerance | [Base](h-bottleneck/base.png) · [Twin](h-bottleneck/double.png) |
| i-funnel / rotate | Match | P P P P — F F F F P | 39.0/43.0 | 0/2/1 · 0.0% | 8.15 · 1244.408/1411.866 | 1 · morph 1 | Within tolerance | [Base](i-funnel/base.png) · [Twin](i-funnel/rotate.png) |
| i-funnel / shift | Match | P P P P — F F F F P | 39.5/42.5 | 0/2/1 · 0.0% | 8.15 · 1243.907/1411.260 | 1 · morph 1 | Within tolerance | [Base](i-funnel/base.png) · [Twin](i-funnel/shift.png) |
| i-funnel / mirror | Match | P P P P — F F F F P | 39.0/44.5 | 0/2/1 · 0.0% | 8.15 · 1243.819/1411.260 | 1 · morph 1 | Within tolerance | [Base](i-funnel/base.png) · [Twin](i-funnel/mirror.png) |
| i-funnel / double | Match | P P P P — F F F F P | 39.0/42.5 | 0/2/1 · 0.0% | 8.15 · 1243.898/1411.260 | 1 · morph 1 | Within tolerance | [Base](i-funnel/base.png) · [Twin](i-funnel/double.png) |
| j-reserved-bore / rotate | **FAIL** | P P P P — F F F F P | 42.5/54.0 | 0/41/6 · 0.2% | 447.09 · 600.812/1074.999 | 23 · ring 5 morph 17 wall 1 | passes/families, cut +94.77 mm, residue -53.90 mm² | [Base](j-reserved-bore/base.png) · [Twin](j-reserved-bore/rotate.png) |
| j-reserved-bore / shift | Match | P P P P — F F F F P | 42.0/50.0 | 0/37/1 · 0.0% | 352.32 · 654.715/1074.437 | 17 · morph 17 | Within tolerance | [Base](j-reserved-bore/base.png) · [Twin](j-reserved-bore/shift.png) |
| j-reserved-bore / mirror | **FAIL** | P P P P — F F F F P | 41.5/49.5 | 0/41/1 · 0.0% | 435.86 · 626.045/1074.437 | 20 · ring 1 morph 19 | passes/families, cut +83.54 mm, residue -28.67 mm² | [Base](j-reserved-bore/base.png) · [Twin](j-reserved-bore/mirror.png) |
| j-reserved-bore / double | **FAIL** | P P P P — F F F F P | 42.5/50.0 | 0/37/2 · 0.0% | 369.46 · 644.080/1074.437 | 18 · ring 1 morph 17 | passes/families, cut +17.15 mm | [Base](j-reserved-bore/base.png) · [Twin](j-reserved-bore/double.png) |
| k-one-pass-skin / rotate | Match | P P P P — P P F F P | 28.0/42.0 | 0/0/0 · 0.0% | 368.69 · 6.469/202.148 | 4 · ring 2 rail 1 spiral 1 | Within tolerance | [Base](k-one-pass-skin/base.png) · [Twin](k-one-pass-skin/rotate.png) |
| k-one-pass-skin / shift | Match | P P P P — P P F F P | 28.0/42.0 | 0/0/0 · 0.0% | 369.05 · 7.093/202.219 | 4 · ring 2 rail 1 spiral 1 | Within tolerance | [Base](k-one-pass-skin/base.png) · [Twin](k-one-pass-skin/shift.png) |
| k-one-pass-skin / mirror | Match | P P P P — P P F F P | 28.0/42.0 | 0/0/0 · 0.0% | 369.05 · 7.093/202.219 | 4 · ring 2 rail 1 spiral 1 | Within tolerance | [Base](k-one-pass-skin/base.png) · [Twin](k-one-pass-skin/mirror.png) |
| k-one-pass-skin / double | **FAIL** | P P P P — P P F F P | 28.0/42.0 | 0/0/0 · 0.0% | 370.73 · 6.029/202.219 | 3 · ring 2 rail 1 | passes/families, residue -1.06 mm² | [Base](k-one-pass-skin/base.png) · [Twin](k-one-pass-skin/double.png) |
| l-asymmetric-skin / rotate | **FAIL** | P P P P — P F F F P | 38.0/44.0 | 0/0/23 · 22.5% | 671.02 · 5.748/452.215 | 30 · ring 18 wall 12 | passes/families, cut -101.34 mm, residue +3.40 mm² | [Base](l-asymmetric-skin/base.png) · [Twin](l-asymmetric-skin/rotate.png) |
| l-asymmetric-skin / shift | Match | P P P P — P F F F P | 37.0/47.5 | 0/0/14 · 18.2% | 772.36 · 2.347/452.241 | 25 · ring 21 wall 4 | Within tolerance | [Base](l-asymmetric-skin/base.png) · [Twin](l-asymmetric-skin/shift.png) |
| l-asymmetric-skin / mirror | **FAIL** | P P P P — P F F F P | 37.5/49.0 | 0/0/2 · 2.1% | 683.18 · 2.329/452.241 | 11 · ring 9 wall 2 | passes/families, cut -89.18 mm | [Base](l-asymmetric-skin/base.png) · [Twin](l-asymmetric-skin/mirror.png) |
| l-asymmetric-skin / double | **FAIL** | P P P P — P F F F P | 37.0/41.0 | 0/0/16 · 15.1% | 680.55 · 9.949/452.241 | 29 · ring 22 wall 7 | passes/families, cut -91.80 mm, residue +7.60 mm² | [Base](l-asymmetric-skin/base.png) · [Twin](l-asymmetric-skin/double.png) |
| m-tool-diameter / rotate | Match | — — P P — P F P P P | — | 0/0/1 · 50.0% | 0.00 · 0.000/641.153 | 0 · — | Within tolerance | [Base](m-tool-diameter/base.png) · [Twin](m-tool-diameter/rotate.png) |
| m-tool-diameter / shift | Match | — — P P — P F P P P | — | 0/0/1 · 50.0% | 0.00 · 0.000/641.250 | 0 · — | Within tolerance | [Base](m-tool-diameter/base.png) · [Twin](m-tool-diameter/shift.png) |
| m-tool-diameter / mirror | Match | — — P P — P F P P P | — | 0/0/1 · 50.0% | 0.00 · 0.000/641.250 | 0 · — | Within tolerance | [Base](m-tool-diameter/base.png) · [Twin](m-tool-diameter/mirror.png) |
| m-tool-diameter / double | Match | — — P P — P F P P P | — | 0/0/1 · 50.0% | 0.00 · 0.000/641.250 | 0 · — | Within tolerance | [Base](m-tool-diameter/base.png) · [Twin](m-tool-diameter/double.png) |
| bracket-l4 / rotate | **FAIL** | P P P P — P F F F P | 43.0/45.5 | 0/0/19 · 1.5% | 1685.82 · 9.431/1516.087 | 38 · ring 33 wall 5 | passes/families, cut +552.56 mm, residue +9.14 mm², new view, residue, tiny | [Base](bracket-l4/base.png) · [Twin](bracket-l4/rotate.png) |
| bracket-l4 / shift | Match | P P P P — P P P P P | 44.5/45.0 | 0/0/0 · 0.0% | 1133.25 · 0.290/1528.620 | 18 · ring 18 | Within tolerance | [Base](bracket-l4/base.png) · [Twin](bracket-l4/shift.png) |
| bracket-l4 / mirror | Match | P P P P — P P P P P | 44.5/45.0 | 0/0/0 · 0.0% | 1134.45 · 0.308/1521.580 | 18 · ring 18 | Within tolerance | [Base](bracket-l4/base.png) · [Twin](bracket-l4/mirror.png) |
| bracket-l4 / double | Match | P P P P — P P P P P | 43.5/45.5 | 0/0/0 · 0.0% | 1132.96 · 0.132/1528.620 | 18 · ring 18 | Within tolerance | [Base](bracket-l4/base.png) · [Twin](bracket-l4/double.png) |
| manifold-l5 / rotate | **FAIL** | — — — — — — — — F — | — | — | — | — | planner panic | [Base](manifold-l5/base.png) · [Input only](manifold-l5/rotate.png) |
| manifold-l5 / shift | **FAIL** | P P P P — F F F F P | 43.5/56.0 | 0/51/44 · 1.4% | 1097.64 · 1211.159/2483.543 | 63 · ring 37 morph 18 wall 8 | passes/families, cut -914.15 mm, residue +209.80 mm² | [Base](manifold-l5/base.png) · [Twin](manifold-l5/shift.png) |
| manifold-l5 / mirror | **FAIL** | P P P P — F F F F P | 43.5/56.5 | 0/47/23 · 2.4% | 932.98 · 1307.698/2483.587 | 46 · ring 19 morph 20 wall 7 | passes/families, cut -1078.81 mm, residue +306.34 mm² | [Base](manifold-l5/base.png) · [Twin](manifold-l5/mirror.png) |
| manifold-l5 / double | **FAIL** | P P P P — F F F F P | 43.5/56.5 | 0/52/43 · 1.0% | 1123.31 · 1192.052/2483.543 | 61 · ring 32 morph 21 wall 8 | passes/families, cut -888.48 mm, residue +190.70 mm² | [Base](manifold-l5/base.png) · [Twin](manifold-l5/double.png) |
| mold-l11 / rotate | **FAIL** | P P P P — P F F F P | 43.5/56.5 | 0/0/28 · 3.1% | 4248.41 · 998.631/4804.154 | 81 · peel 4 ring 73 rail 2 wall 2 | passes/families, cut -1703.62 mm, residue +819.27 mm², new tagged replay, view | [Base](mold-l11/base.png) · [Twin, lead tags omitted for rendering](mold-l11/rotate.png) |
| mold-l11 / shift | **FAIL** | P P P P — P F F F P | 43.5/56.0 | 0/0/23 · 1.9% | 4231.08 · 963.809/4804.611 | 64 · peel 4 ring 54 rail 2 wall 4 | passes/families, cut -1720.94 mm, residue +784.45 mm², new tagged replay, view | [Base](mold-l11/base.png) · [Twin, lead tags omitted for rendering](mold-l11/shift.png) |
| mold-l11 / mirror | **FAIL** | P P P P — P F F F P | 43.5/57.0 | 0/0/39 · 6.3% | 4860.33 · 569.646/4804.611 | 83 · peel 4 ring 73 rail 2 wall 4 | passes/families, cut -1091.69 mm, residue +390.29 mm², new view | [Base](mold-l11/base.png) · [Twin](mold-l11/mirror.png) |
| mold-l11 / double | **FAIL** | P P P P — P F F F P | 43.5/56.5 | 0/0/44 · 7.5% | 4885.92 · 490.755/4804.611 | 94 · peel 3 ring 79 rail 2 wall 10 | passes/families, cut -1066.10 mm, residue +311.40 mm², new tagged replay, view | [Base](mold-l11/base.png) · [Twin, lead tags omitted for rendering](mold-l11/double.png) |

## Machinist view review

- **a-straight-band**. No pass along the exposed edge. [Baseline view](a-straight-band/base.png)
- **b-convex-band**. Steady progression around the convex wall. The rotated plan substitutes a spiral and a cluster of short transitions. [Baseline view](b-convex-band/base.png)
- **c-round-pocket**. Helix and a short turn without progression to the wall. [Baseline view](c-round-pocket/base.png)
- **d-off-centre-rectangle**. A seed near the entry. The rotated path grows a local patch and stops well short of the rectangle. [Baseline view](d-off-centre-rectangle/base.png)
- **e-one-boss**. A seed near the entry without a pass around the boss. [Baseline view](e-one-boss/base.png)
- **f-two-bosses**. The base leaves both lobes near the seed. Mirror grows two sets of laps and 2× grows one, with stock left around them. [Baseline view](f-two-bosses/base.png)
- **g-narrow-channel**. Two steady rails follow the slot. The tip transitions leave reachable stock. [Baseline view](g-narrow-channel/base.png)
- **h-bottleneck**. The entry bay has a short turn. The throat and far bay stay uncut. [Baseline view](h-bottleneck/base.png)
- **i-funnel**. The entry has a short turn without a pass into the neck. [Baseline view](i-funnel/base.png)
- **j-reserved-bore**. Nested loops stay around the entry. The corner near the protected bore remains uncut. [Baseline view](j-reserved-bore/base.png)
- **k-one-pass-skin**. Multiple near-full laps cut a skin one nominal stepover thick. [Baseline view](k-one-pass-skin/base.png)
- **l-asymmetric-skin**. Main passes follow the thick side. Short cleanup chords break the arcs at each shoulder. [Baseline view](l-asymmetric-skin/base.png)
- **m-tool-diameter**. The straight entry rail sweeps the reachable width. [Baseline view](m-tool-diameter/base.png)
- **bracket-l4**. Steady perimeter passes. Rotation adds clusters of short corner cleanup. [Baseline view](bracket-l4/base.png)
- **manifold-l5**. The base and surviving twins cluster work around the two entries and leave the shoulder stock. [Baseline view](manifold-l5/base.png)
- **mold-l11**. The base groups the main bay and corners. The twins change the fan and leave more stock along the shoulders. [Baseline view](mold-l11/base.png)

## Failure witnesses

- **Fronts, straight band.** All five orientations emit zero chords. The baseline leaves 351.342773 mm² of 351.342773 mm² reachable. The solver reports “no exact wall contour” at (50.119997, −8.999200) mm, with the unswept strip centred near (24.984375, 3.515625) mm. [Fixture](../../../../../spikes/s5-front/coupons/run16/a-straight-band/level-0.json) · [View](a-straight-band/base.png)
- **Fronts, closed pockets.** The centre-helix handoff in c clears its floor entry and then reports “no clear tangent start on trimmed harmonic front” at (36.538400, 13.040430) mm. The short turn is 8.144 mm of lateral cut, with two reversals and 740.092 mm² reachable stock left. Baselines d, e, f, h and i likewise leave 82–91% of their reachable area. The mirrored two-bosses twin retains the ramp winding and grows 51 tagged passes against 2 baseline passes, with 308.531 versus 1570.017 mm² of reachable residue. [Round pocket](c-round-pocket/base.png) · [Two bosses base](f-two-bosses/base.png) · [Two bosses mirror](f-two-bosses/mirror.png)
- **Fronts, rotated exterior bands.** Convex b goes from 34 rings to 21 rings and a spiral, cutting 1878.299 versus 1256.020 mm and leaving 38.417 versus 1.195 mm² of reachable stock. Bracket L4 goes from 18 to 38 tagged passes and adds 19 unexcepted tiny moves. Both baselines use the exact-band route. The rotated blanks miss its chart-axis rectangular-blank recognition. [Convex base](b-convex-band/base.png) · [Convex rotated](b-convex-band/rotate.png) · [Bracket base](bracket-l4/base.png) · [Bracket rotated](bracket-l4/rotate.png)
- **Fronts, channel engagement.** Coupon g's 37° twin has 0.068145 mm of unrecorded over-ceiling cutting in the refined replay, first at (31.190666, 53.482541) mm. The histogram max is 50.0° and the normal limit is 50.1303°. The baseline and rotation leave 30.902 and 31.614 mm² reachable, respectively. [Base](g-narrow-channel/base.png) · [Rotated](g-narrow-channel/rotate.png)
- **Fronts, partial coverage and short motion.** The reserved-bore baseline protects the plug and leaves 654.715 mm² of reachable corner stock with 37 reversals. The one-pass skin uses three families and leaves 7.093 mm² reachable. The asymmetric skin leaves 2.347 mm² against a 2.261 mm² allowance and has 14 unexcepted tiny moves. The exact-diameter slot clears all 641.250 mm² reachable with its entry rail. Its 0.020976 mm depth-clipped ramp sample on chord 4 trips the evaluator's tiny-move gate. [Bore](j-reserved-bore/base.png) · [One-pass skin](k-one-pass-skin/base.png) · [Asymmetric skin](l-asymmetric-skin/base.png) · [Exact diameter](m-tool-diameter/base.png)
- **Fronts, rotated Manifold L5.** `cut_harmonic_interval` slices at 19 into a returned chain of length 15 and panics at `plan/harmonic_front.rs:909`. Separately, the transformed Manifold and Mold twins disable the fixture-specific test of absolute stock bounds and depth in `Level::is_structural_leftover_fixture`. This changes front selection and an orderliness classification. Manifold shift loses all 98 baseline leftover-arc tags and leaves 1211.159 versus 1001.355 mm² reachable. [Base](manifold-l5/base.png) · [Rotated input](manifold-l5/rotate.png) · [Shifted](manifold-l5/shift.png)
- **Front/link tagging, Mold L11.** The rotate, shift and double artifacts contain 7, 5 and 7 rapid chords inside lead tags, respectively. For example, rotated chord 12882 is a rapid from (35.112254, 36.157286) to (34.731019, 36.234181) mm at Z −8.4 mm, inside lead tag 12856–12883. The independent tagged replay aborts. The diagnostic replay of the same geometry reports zero uncleared at-depth travel chords. [Base](mold-l11/base.png) · [Rotate](mold-l11/rotate.png) · [Shift](mold-l11/shift.png) · [Double](mold-l11/double.png)

## Determinism

All 96 repeated isolated plans matched the original serialized path and tag bytes, covering thirteen coupons and the three real levels. All 18 repeated full-schedule plans also matched, covering 37 levels per repetition across the three operations. Each matrix runs three times with one harness worker and three with four harness workers, setting `RAYON_NUM_THREADS` and `RUST_TEST_THREADS` to the requested width. The spike reports one internal thread in every artifact and has no threaded planner mode. The four-worker checks exercise concurrent independent planner processes. Timing is excluded. [Isolated digests](determinism.json) · [Full-schedule digests](scheduled-determinism.json)

## Production entry checks

An at-depth Manifold transfer between the two central lobes would cross outside the frozen legal centre domain. Minimum boundary-to-boundary gaps are 8.693760 mm at L2 and L3, 8.701377 mm at L5, 8.706211 mm at L6 and 8.707422 mm at L7. The lobes retain separate entries.

The Mold entry code now recognizes exactly repeating four-leg slots with small chart skew. A larger bounded swept-capsule proof applies only at a proposed slot landing. It checks the full arrival disc against already committed sweeps before allowing a fed descent. The three shortened entries retained their original floors, and production replay reconstructed and posted identical cutting sequences for all levels. Bracket and Manifold full-schedule paths, tags and inter-level moves matched the run 15d control. Mold L17 gained a different certified incoming air transfer.

| Mold level | Stock-certified landing XYZ mm | Entry s, 15d → 16 | Floor area removed mm² |
| --- | --- | ---: | ---: |
| L13 | (79.988428, 19.990754, −8.266667) | 24.020761 → 9.606455 | 969.6875 |
| L14 | (79.992994, 20.004945, −9.827778) | 23.957945 → 7.187433 | 281.5000 |
| L15 | (79.998424, 20.000889, −10.240000) | 26.252949 → 7.157987 | 281.0000 |
| Total | | 74.231655 → 23.951876 | |

Full Mold CycleSplit is 1495.842770 → 1445.935682 s. Cutting is 1128.784105 s in both runs. Fed links are 131.336407 → 131.928221 s, rapid is 102.226165 → 102.007043 s, and entry is 133.496092 → 83.216313 s. Production reports zero wrong-direction moves, fed-link contacts, rapid or entry collisions, omitted cut or entry chords, entry violations and missing posted cut moves. The focused posted replay and six focused spike tests passed. [Production receipt](mold-posted-replay.json) · [Focused replay log](mold-posted-replay.log)

## Reproduction

From the worktree root, build the release spike and use the frozen JSON files linked from the coupon table. For any failed coupon or twin, choose its case and transform in the commands below. For a real-level case, use the corresponding sample and level from `target/s5` as shown for Manifold. A failed `plan` or `compare` is part of the repro.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
unset S5_POST_MODEL
spike=cam/spikes/s5-front
s5="$spike/target/release/s5"
nix develop --offline -c cargo build -j 8 --offline --release --manifest-path "$spike/Cargo.toml"

# Replace the name with any coupon in the table.
fixture="$spike/coupons/run16/a-straight-band"
out="$spike/out/run16/repro"
"$s5" plan "$fixture" "$out/base" --fronts harmonic-trial
"$s5" compare "$fixture" "$out/base" --levels 0
"$s5" coupons reach "$fixture" "$out/base"

# Substitute rotate, shift, mirror, or double.
"$s5" coupons twins "$fixture" "$out/twins"
"$s5" plan "$out/twins/rotate" "$out/rotated" --fronts harmonic-trial
"$s5" compare "$out/twins/rotate" "$out/rotated" --levels 0

# Manifold L5 panic. For Mold lead tags use mold/level-11.json and compare.
mkdir -p "$out/manifold-l5"
cp target/s5/manifold/level-5.json "$out/manifold-l5/"
"$s5" coupons twins "$out/manifold-l5" "$out/manifold-twins"
RUST_BACKTRACE=1 "$s5" plan "$out/manifold-twins/rotate" "$out/manifold-rotated" --fronts harmonic-trial
```

`s5 coupons generate "$spike/coupons/run16"` regenerates the corpus. The runner accepts `baseline`, `twins`, `determinism` and `scheduled-determinism` as phases. For the posted Mold check, point `S5_POST_MODEL` at `cam/design/multiaxis/s5/iter4/run15d/mold/after-camcheck.json`, plan the full `target/s5/mold` schedule, set `S5_SAMPLE=mold` and `S5_AFTER_DIR` to the absolute plan directory, then run the focused `s5_after_camcheck` release test in `chipwise-cam`. [Runner](../../../../../spikes/s5-front/run16.py)
