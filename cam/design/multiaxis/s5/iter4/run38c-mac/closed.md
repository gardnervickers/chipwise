# Run 38c — shared posted endpoints for fed links

The posted-geometry proof passed on all 37 levels and 1,949 chosen planar fed legs. Manifold passed production at **498.604 s** non-cutting versus the kernel’s **844.841 s**. Both original planar witness commands are gone. The same two stock points are still touched by the inherited vertical lift descents, so the broader any-motion witness requirement remains open.

## Cutting-motion measurement

The control is the frozen Run 38 schedule, covering all 37 levels and 92,053 decoded cutting G1 blocks. Both modes decode the same cutting geometry. Native ramp and helix motion belongs to the entry class. For cutting moves merged by the test post, the matching source certificate is the union of the consecutive source chords. Distances use exact rational arithmetic on raw NC decimals. The stock measurement is chronological at cutting depth. Every prior physical sweep is credited before attributing a fresh stock sliver to rounding.

The post specifies four linear decimals in metric mode. Its step is 0.0001 mm and its maximum XY endpoint displacement is √2 × 0.00005 mm, or 0.000070711 mm. The declared source wall band falls back to R/4096 = 0.00146484375 mm on these sections. Existing band use explains why the absolute cutting excursions can be larger than one posting step. The one added allowance for posted rounding, for both cuts and links, is `POSTED_TOLERANCE_MM = 0.0001`. Links keep the run 38 nominal geometry check at the existing 1e-6 mm source tolerance.

| Sample | Decoded CUTs | Planned source chords mapped | Merged commands | Split or native CUT commands | Outside exact centre domain | Max centre excursion (mm) | Below R at protection | Max protection deficit (mm) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 16,778 | 33,916 | 465 | 0 | 2,339 | 0.000953711 | 3,057 | 0.000996860 |
| Mold | 44,183 | 76,277 | 691 | 0 | 1,029 | 0.000074385 | 1,207 | 0.000987285 |
| Manifold | 31,092 | 41,146 | 735 | 0 | 2,297 | 0.000139845 | 2,850 | 0.000975979 |

| Sample | Outside-centre depth p50 / p95 (mm) | Outside chord length p50 / p95 / max (mm) | Protected deficit p50 / p95 (mm) | Both planned and decoded below R | Newly below R | Newly outside domain |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 0.000025867 / 0.000050780 | 0.096595 / 0.218089 / 1.079213 | 0.000624176 / 0.000937450 | 2,960 | 97 | 616 |
| Mold | 0.000024173 / 0.000051645 | 0.078373 / 0.380138 / 10.660700 | 0.000057893 / 0.000892392 | 1,087 | 120 | 495 |
| Manifold | 0.000025615 / 0.000054358 | 0.121707 / 0.218101 / 100.000800 | 0.000477611 / 0.000934380 | 2,779 | 71 | 428 |

The largest protected deficits originate on WallContour source spans. Bracket's raw NC line 17581 was already 0.000954340 mm inside R before rounding and reaches 0.000996860 mm. Mold line 45179 was already 0.000972601 mm inside and reaches 0.000987285 mm. Manifold line 1438 was already 0.000945352 mm inside and reaches 0.000975979 mm. The frozen wall-band function falls back to R/4096 = 0.00146484375 mm on all 37 inputs. These values describe the frozen roughing geometry.

The pinned LinuxCNC linear quantum is 0.0001 mm. Round-to-nearest moves either horizontal axis by at most 0.00005 mm and both together by at most 0.000070710678 mm. Actual maximum XY movements are 0.00007043452 / 0.00007055112 / 0.00007045835 mm. There is no measurable Z rounding displacement beyond binary64 representation. The maximum merge-centreline interpolation deviation is 1.58 × 10⁻⁸ mm even though the corresponding origin tolerance is 1 × 10⁻⁸ mm, because the NC segment uses the last source station rather than the direction of the first chord.

Mold has 61 G3 Ramp commands and 621 linear G1 Ramp commands. Manifold has 76 G3 Ramp commands and 744 G1 Ramps. The diagnostic origin trace subdivides the native ramps into 2,148 and 9,728 rows respectively. Bracket has no separate Ramp. Each G3 reaching the audited floor first reaches it at the terminal disc. None of the physical Cut records is a native curve.

### Stock outside the same certified cutter sweep

Each pinned origin supplies the first source chord. The rest of its source span is reconstructed with the production collinear merge criterion and checked against official counts. The emitted G1 capsule is compared with its own unrounded source capsule. For a merged command the source polyline's recorded centreline sag bounds the difference between the continuous source union and the reconstructed capsule.

| Sample | Summed fringe events (mm²) | Original merged-source bounds (mm²) | Per-command fringe p50 / p95 / max (mm²) | Live fringe, R/32 → R/64 (mm²) |
| --- | ---: | ---: | ---: | ---: |
| Bracket | 8.078916 | 8.078890–8.078943 | 0.000462650 / 0.000979964 / 0.004370363 | 0.757175 → 0.757522 |
| Mold | 20.781025 | 20.781009–20.781042 | 0.000447920 / 0.000972354 / 0.003557610 | 1.704490 → 1.699900 |
| Manifold | 14.541474 | 14.541465–14.541483 | 0.000446335 / 0.000956990 / 0.004776848 | 1.282293 → 1.283983 |

The geometric fringe counts repeat exposures of the same area when different cuts cover it. The live estimate intersects the frozen incoming stock and subtracts preceding physical sweep on that floor, including the floor-reaching portion of every real G0 and G1. Radial clipping is analytic. Tangential positions use midpoint quadrature. The R/64 part of the live fringe inside frozen protection is about 0.001734 / 0.001991 / 0.015217 mm², more sensitive to quadrature pitch than the whole-stock result. All quantities are per-section area events.

[Cut measurement and per-level provenance](/private/tmp/s5-run38c/geometry/measurement.md)

## Shared endpoint proof

The spike now predicts the same decimal point for a cut and the link that joins it. `tolerance::posted_coordinate` uses the pinned post's numeric formatting. The raw cut station and link endpoint stay the same shared path point in the export. The extra check runs at the existing `plan/link/choice.rs::Request::fed_air` admission point. It certifies the capsule at the predicted posted poses with no enlargement of the proposed cutter radius. Inflated whole-column clearance already covers coordinate rounding. Boundary retraces, exterior caps and swept strips receive a posted-geometry check as well as their nominal proof. Known retained cut vertices use their actual rounded coordinates. Potentially merged cuts and reconstructed entries contribute only conservative inner sweep evidence. The swept strip is checked between the same canonical endpoints as its end caps.

Both Run 38 witnesses were in terminal end caps. The cut and new link already shared a coordinate at their junction. The loss was in the certificate for the earlier sweep that cleared that coordinate. The Bracket staged station interpolated a point on an earlier long prepass and rounded 0.00001328 mm to the stock side of that posted line. The Manifold approach relied on the union of earlier caps whose rounded coverage no longer included its end disc. The new check can reject either route without moving its cut station.

## Decoded link versus cut

| Sample | Chosen fed legs | Max under R link / cut mm | Max outside centre link / cut mm | Raw under R count | Raw outside count | Live stock hits |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 79 | 0.000034497 / 0.000996860 | 0.000051389 / 0.000953711 | 2 | 26 | 0 |
| Mold | 434 | 0.000019889 / 0.000987285 | 0.000026533 / 0.000074385 | 2 | 2 | 0 |
| Manifold | 1436 | 0.000049213 / 0.000975979 | 0.000058252 / 0.000139845 | 6 | 22 | 0 |

Every selected floor-fed leg matched exact decimal NC endpoints on all 37 levels. No selected leg exceeds the common tolerance or its sample’s worst cut in either distance metric. No selected floor-fed leg removes stock, even with protected material included in the incoming-stock replay. Its live stock fringe is zero beside the cutting-fringe distribution above.

[Posted geometry and live-stock receipts](/private/tmp/s5-run38c/geometry/final/summary.json) · [Shared cut and link coordinates](/private/tmp/s5-run38c/geometry/posted-pose-parity.json)

### Both original witness points, all motions

| Sample | Level | Old planar NC line, absent | Final first contact NC line | Final chord | Actual first contact | Inside cutter disc mm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 2 | 9942 | 9943 | 7 | vertical descent | 0.000006640140 |
| Manifold | 5 | 24617 | 24640 | 4487 | vertical descent | 0.000005886395 |

The old planar contacts disappear from the chosen fed links. Both exact stock points are still first swept by a vertical G1 Link tagged as a lift, immediately before the adjoining cut. The cut-start pose is the same and that descent still uses the nominal axial arrival proof. The any-motion witness check therefore remains open. Reaching either unchanged endpoint without contact would require earlier posted removal covering its disc.

[Exact any-motion witness replay](/private/tmp/s5-run38c/geometry/old-witness-final.json)

## Production and coverage gates

| Sample | Camcheck off → on | Coverage each mode | Unchanged residue / kernel mm² | Exact non-cutting s off → on → kernel | Minimum lifts off → on → kernel | Extra seconds vs run 38 on |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 0 → 0 | 7/7 | 26.314/46.195 | 142.310 → 124.183 → 622.617 | 130 → 96 → 424 | +0.635 |
| Mold | 0 → 0 | 18/18 | 781.102/350.271 | 254.243 → 206.409 → 542.651 | 338 → 154 → 371 | +0.547 |
| Manifold | 101 → 0 | 12/12 | 1032.768/954.448 | 895.415 → 498.604 → 844.841 | 1253 → 167 → 326 | +26.077 |

Engaged link length, wrong-direction length, rapid contacts, entry violations, omitted cuts and omitted entries are zero in both modes on all samples. Bit-exact independent replay lengths and every occupied residue span agree on all 37 levels. Raw source cut geometry and ordered decoded cuts agree. Flag-off canonical motions are byte-identical on all 37 levels and 64 coupons. Coupon coverage stays 62/64 in both modes, with the existing t and u rotate omissions before NC.

[Schedule comparison](/private/tmp/s5-run38c/gates/sample-summary.json) · [Coupon comparison](/private/tmp/s5-run38c/gates/coupon-summary.json) · [Decoded coverage](/private/tmp/s5-run38c/timing/coverage)

## Fed-air lengths and lightly loaded cutting

| Sample | Chosen connectors | ≤0.25 D | 0.25–0.5 D | 0.5–1 D | 1–2 D | 2–4 D | Max D |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 38 | 5 | 19 | 6 | 8 | 0 | 1.7429 |
| Mold | 184 | 60 | 23 | 49 | 32 | 20 | 3.9851 |
| Manifold | 1087 | 248 | 260 | 467 | 33 | 79 | 3.7107 |

Lengths are summed over the decoded fed legs of each chosen connector. Exterior rapid legs are excluded. The 4 D cap and the retirement of the fed-air share gate both carry forward.

Lightly loaded cutting is the lateral roughing cut length below one quarter of aim. It is identical across both modes and both archived run 38 choices. Wall contours and fed travel are excluded.

| Sample | Wavefront light cut mm / share | Kernel light cut mm / share |
| --- | ---: | ---: |
| Bracket | 3040.580 / 24.843% | 3610.359 / 27.245% |
| Mold | 11087.288 / 43.704% | 4743.776 / 28.535% |
| Manifold | 5217.056 / 31.984% | 5032.337 / 24.452% |

## Non-cutting time by link kind

All triples show flag off → flag on → kernel. Pinned production uses the exact-stop G61 clock. The estimate credits eligible floor-fed junctions at 0.01 mm deviation. Fed entry descent is listed but excluded from the official non-cutting total.

### Bracket

| Link kind | Count | Exact-stop seconds | Blended estimate seconds |
| --- | ---: | ---: | ---: |
| Direct fed link | 4 → 7 → 316 | 0.300 → 0.548 → 17.478 | 0.300 → 0.548 → 17.478 |
| Stay-down route | 9 → 40 → 825 | 5.249 → 16.924 → 109.299 | 4.185 → 15.021 → 95.160 |
| Exact retrace | 1 → 1 → 1805 | 0.027 → 0.027 → 164.249 | 0.027 → 0.027 → 90.647 |
| Minimum lift | 130 → 96 → 424 | 129.812 → 99.761 → 321.746 | 125.092 → 95.634 → 321.746 |
| Full retract | 2 → 2 → 1 | 0.615 → 0.615 → 0.205 | 0.615 → 0.615 → 0.205 |
| Entry descent | 0 → 0 → 1 | 0.000 → 0.000 → 1.213 | 0.000 → 0.000 → 1.213 |
| Inter-level transfer | 6 → 6 → 6 | 6.307 → 6.307 → 9.640 | 6.307 → 6.307 → 9.640 |
| Non-cutting total | — | 142.310 → 124.183 → 622.617 | 136.527 → 118.153 → 534.876 |

### Mold

| Link kind | Count | Exact-stop seconds | Blended estimate seconds |
| --- | ---: | ---: | ---: |
| Direct fed link | 7 → 46 → 721 | 0.452 → 4.557 → 65.070 | 0.384 → 3.943 → 65.070 |
| Stay-down route | 55 → 197 → 751 | 17.727 → 66.582 → 89.118 | 14.120 → 52.291 → 75.483 |
| Exact retrace | 13 → 16 → 1655 | 0.561 → 0.720 → 130.579 | 0.561 → 0.720 → 71.965 |
| Minimum lift | 338 → 154 → 371 | 227.357 → 126.404 → 245.772 | 224.953 → 125.837 → 245.772 |
| Full retract | 2 → 2 → 6 | 0.667 → 0.667 → 2.390 | 0.667 → 0.667 → 2.390 |
| Entry descent | 16 → 16 → 16 | 84.782 → 84.782 → 255.405 | 84.782 → 84.782 → 255.405 |
| Inter-level transfer | 16 → 16 → 16 | 7.479 → 7.479 → 9.406 | 7.479 → 7.479 → 9.406 |
| Non-cutting total | — | 254.243 → 206.409 → 542.651 | 248.165 → 190.937 → 470.402 |

### Manifold

| Link kind | Count | Exact-stop seconds | Blended estimate seconds |
| --- | ---: | ---: | ---: |
| Direct fed link | 1 → 880 → 2241 | 0.243 → 118.702 → 220.984 | 0.243 → 117.165 → 220.984 |
| Stay-down route | 473 → 666 → 1288 | 106.509 → 185.398 → 184.719 | 77.699 → 144.710 → 152.319 |
| Exact retrace | 354 → 368 → 2868 | 57.474 → 58.037 → 198.276 | 10.914 → 11.477 → 104.019 |
| Minimum lift | 1253 → 167 → 326 | 720.529 → 125.808 → 223.501 | 720.418 → 125.795 → 223.501 |
| Full retract | 3 → 3 → 15 | 1.236 → 1.236 → 6.818 | 1.236 → 1.236 → 6.818 |
| Entry descent | 16 → 16 → 17 | 143.501 → 143.501 → 418.286 | 143.501 → 143.501 → 418.286 |
| Inter-level transfer | 11 → 11 → 11 | 9.349 → 9.349 → 9.658 | 9.349 → 9.349 → 9.658 |
| Non-cutting total | — | 895.415 → 498.604 → 844.841 | 819.934 → 409.806 → 718.183 |

[Timing ledger with vertical fed and rapid breakdowns](/private/tmp/s5-run38c/timing/link-clocks.md)

## Files and hooks

`src/tolerance.rs` defines the shared posted tolerance and the spike's canonical coordinate formatter. `src/plan/entry/clearance.rs` checks the posted retrace, strip and end caps against the committed sweeps and uses the same quantum for cut evidence. `src/plan/link/choice.rs` restores the run 38 nominal link check and adds the posted check at `Request::fed_air`. `src/eval/verify.rs` drops the retired hold-back predicate. `src/plan/motion.rs`, the commit adapter, and the cached production post have no run 38c diff.

The remaining `motion.rs` changes versus `12e8b97a` are from the earlier chooser integration.

| Lines | Purpose |
| --- | --- |
| 21–22 | Load the link commit adapter. |
| 1056–1058, 1382, 1845, 2707 | Serialize, retain and transfer chosen-link receipts. |
| 1441–1447 | Share checkpoint and restore with clear-run replacement. |
| 1460 | Delegate connection selection in one call. |

The literal scan found no fixture dimensions, coordinates, sample identities, or numeric level or depth selectors in the added code. `git diff --check` and targeted Rust formatting passed. The focused stock, evaluator and departure suites passed 6, 26 and 1 tests, with one archive-dependent evaluator test ignored. The spike was built with Nix and offline Cargo. Planner runs used `caffeinate` and one Rayon thread per process, with bites off. Production source scopes match `4605c8c2` and camcheck used the pinned `c99bad6e` binary. No commit was made.
