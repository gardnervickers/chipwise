# Experimental adaptive flow update

Base `66cd915909611ca8c6e859133d9d70d69aa0bdf7`. The `s6-land` candidate is `e18c5c339df98a9e62bd79a83d07439e3f671e0f`. The commits are `84cbca65` (polygon flow and stock-left regions) and `e18c5c33` (arrival recovery and skipped stock). In scratch worktrees, `git am` reproduced the candidate tree on the pinned base and applied cleanly to the newer main observed locally at `82253ce3`.

## Planner

The experimental option combines the day 3b closed-pocket rings from `2406cec5` with the pinched open-front continuation from `6f7bd605`. The frozen Manifold inputs measured 146 short removing passes with the day 3b rings and 518 with the day 3c rings. It interleaves the planar passes and pocket helices in the planner's order. The adapter expands each helix against chronological incoming stock, descends to the resolved level depth and uses the operation's programmed entry feed. Engagement-limited slots remain as stock. Typed region outcomes include the reason, area, resolved level depth and part-coordinate rings. The app publishes the same locations in `operationNotes` and draws the rings in simulation. Refusals on all-gap operations preserve those outcomes. The adapter tries a stock-checked ramp, then a fed descent in a cleared column, when direct links and lead recovery cannot reach a pass. A missed sweep becomes a stock-left region. Later passes in that level recheck engagement against actual stock after a skip.

The adapter removes tiny reversals where a smoothed open front folds across itself. A replacement chord must pass the centre-domain, climb and engagement checks.

The Mold front-stop A/B uses the same frozen 18-level input, day 3b ring policy and slots left in both arms. With the front-stop continuation, stock-removing passes below three diameters went from 130 to 356, reachable residue dropped from 1,334.479 to 1,070.736 mm², and slivers dropped from 109 to 84. The short-pass increase is confined to L11 (48 → 191) and L12 (66 → 149). Both arms retained every cut chord. [Isolated Mold comparison](/tmp/s6-mold-front-ab.6e10DZ/summary.json)

## Prepared-native app comparison

All paths use isolated top roughing, a 12 mm end mill, 4.2 mm stepdown and 1.8 mm stepover. The pinned experimental baseline on Mold refused its first level's pass 35 and on Manifold refused pass 11, both with “no certified arrival.” The baseline cells for those paths are unavailable. Main's working default Adaptive provides a same-build motion control for both parts. The frozen kernel rows give the removal and residue reference used by the exclusion observer.

Timing uses an exact stop at every canonical block and the generic XYZ profile. A lift is an up-and-down transfer between cutting or entry runs. Non-cut time sums fed links, retracts and rapids. Entry time is shown separately. Main’s default Adaptive uses analytic helices, so those rows omit entry time from the linear-block calculation. A removal pass counts only if the chronological floor observer found reclaimed stock and the path is shorter than 36 mm. Native lead arcs are analytic arc commands. Authored curved leads are separately counted where the planner's lead chords matched the canonical stream.

The residue observer compares the floors on a common raster. It subtracts only the residual cells first cleared by above-cap kernel strokes. The residue inside reported engagement-limited slot geometry and the area of the slot polygons are separate quantities. The frozen kernel rows use the updated planner’s slot polygons for the stock-cell partition.

| Part | App path | Removing passes <3D | Slivers | Cut (s) | Non-cut (s) | Entry (s) | Curved authored leads | Native lead arcs | Lifts | Rapids <10 mm | All rapids |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Main experimental | 98 | 15 | 591.455 | 130.233 | 0.000 | 238 | 0 | 69 | 9 | 137 |
| Bracket | Updated experimental | 43 | 3 | 539.085 | 128.699 | 0.000 | 224 | 0 | 80 | 12 | 145 |
| Bracket | Frozen kernel reference | 1,463 | 0 | — | — | — | — | — | — | — | — |
| Mold | Main experimental (refused) | — | — | — | — | — | — | — | — | — | — |
| Mold | Main default Adaptive | — | — | 916.617 | 562.126 | — | — | 0 | 343 | 100 | 351 |
| Mold | Updated experimental | 341 | 86 | 977.946 | 313.157 | 142.059 | 316 | 0 | 243 | 35 | 164 |
| Mold | Frozen kernel reference | 1,737 | 199 | — | — | — | — | — | — | — | — |
| Manifold | Main experimental (refused) | — | — | — | — | — | — | — | — | — | — |
| Manifold | Main default Adaptive | — | — | 1,332.307 | 868.536 | — | — | 0 | 319 | 108 | 344 |
| Manifold | Updated experimental | 146 | 444 | 2,763.452 | 203.761 | 227.526 | 78 | 0 | 37 | 16 | 73 |
| Manifold | Frozen kernel reference | 4,251 | 125 | — | — | — | — | — | — | — | — |

| Part | Path | Sliver area (mm²) | Raw reachable residue (mm²) | After kernel exclusion (mm²) | Inside slot gaps after exclusion (mm²) | Outside slot gaps after exclusion (mm²) | Recorded slot polygons (mm²) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Main experimental | 15.557 | 15.557 | 15.557 | 0.000 | 15.557 | 0.000 |
| Bracket | Updated experimental | 31.772 | 31.772 | 31.772 | 0.000 | 31.772 | 0.000 |
| Bracket | Frozen kernel reference | 0.000 | 46.195 | 46.195 | 0.000 | 46.195 | — |
| Mold | Main experimental (refused) | — | — | — | — | — | — |
| Mold | Updated experimental | 27.220 | 1,071.703 | 583.796 | 436.931 | 146.865 | 760.805 |
| Mold | Frozen kernel reference | 37.160 | 350.271 | 350.271 | 77.098 | 273.173 | — |
| Manifold | Main experimental (refused) | — | — | — | — | — | — |
| Manifold | Updated experimental | 25.901 | 1,212.003 | 841.175 | 502.242 | 338.933 | 877.196 |
| Manifold | Frozen kernel reference | 176.713 | 954.448 | 954.448 | 86.142 | 868.307 | — |

## Reported stock regions

Counts and areas sum the typed regions over the resolved level depths. The slot row includes the full polygons as reported to the app. The residue table above measures the reachable stock cells inside those polygons after the kernel exclusion.

| Gap reason | Bracket count / area (mm²) | Mold count / area (mm²) | Manifold count / area (mm²) |
| --- | ---: | ---: | ---: |
| `bounded_open_front_residue` | 7 / 45.479 | 6 / 34.213 | 10 / 28.792 |
| `bounded_pocket_front_stalled` | 0 / 0.000 | 5 / 1.314 | 11 / 439.410 |
| `centre_clearance_margin` | 7 / 83.384 | 23 / 385.796 | 25 / 180.496 |
| `engagement_limited_slot` | 0 / 0.000 | 4 / 760.805 | 4 / 877.196 |
| `no_certified_arrival` | 0 / 0.000 | 0 / 0.000 | 0 / 0.000 |
| `no_legal_helix_in_centre_domain` | 0 / 0.000 | 1 / 0.609 | 0 / 0.000 |
| `outside_tool_reach` | 4 / 1,146.634 | 17 / 361.809 | 68 / 343.125 |
| Total | 18 / 1,275.496 | 56 / 1,544.546 | 118 / 1,869.019 |

Mold’s operation notes include the slot location in part coordinates.

> stock left: slot too narrow for the engagement setting (220.68 mm²) near part X 30.00, Y -22.00, Z 32.80 mm

The Bracket short-pass count fell from 98 to 43, a 56% reduction. Cut time fell by 52.370 s and non-cut time fell by 1.533 s. It made 11 more lifts and eight more rapid blocks. All sub-10 mm rapids in both builds were axial. Mold and Manifold complete operations that the pinned experimental build refused. Manifold’s cut time remains 2.07 times the same-build default Adaptive control.

## Validation

Each app operation planned through the prepared-native audit. All three final-commit app captures matched the replay inputs byte-for-byte. The posted verifier covered every captured cut chord.

| Part | App and posted audit | Levels | Posted / captured cut chords | Wrong-direction moves | Wrong-direction distance (mm) | Raw verifier entry diagnostics | Reported gap regions | Missed-arrival gap regions |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Pass | 7 | 11,651 / 11,651 | 0 | 0.000 | 0 | 18 | 0 |
| Mold | Pass | 18 | 23,802 / 23,802 | 0 | 0.000 | 0 | 56 | 0 |
| Manifold | Pass | 12 | 65,625 / 65,625 | 0 | 0.000 | 0 | 118 | 0 |

- Mold and Manifold passed the unchanged S6 flow acceptance wrapper on the captured app paths. [Mold replay](/tmp/s6-land-evidence/release-checks/mold/accept/flow-acceptance.json) · [Manifold replay](/tmp/s6-land-evidence/release-checks/manifold/accept/flow-acceptance.json)
- Bracket Run 49 pin verified its executable digest and passed in 35.35 s. It reported zero wrong-direction distance, zero engaged link distance, zero unsafe entries and zero omitted submitted cut and entry chords. [Pinned replay](/tmp/s6-land-evidence/release-checks/bracket/accept/pin.log)
- The real LinuxCNC TCP post passed on the Bracket app capture with the preview export gate bypassed in the scratch test. It returned 12,029 readback segments, no clearance refusals, and 68 lateral rapids whose lowest point was Z10.0001 mm. Maximum readback tip error was 0.000071 mm. [Strict LinuxCNC receipt](/tmp/s6-land-evidence/release-checks/bracket/strict-post/strict-post-result.json)
- Crate-layer check passed and web-next passed 126 tests. The API test passed in the default and prepared-native builds. The prepared-native test asserts stock-left notes with an area and part position and a typed region overlay. Bracket reported stock-left regions but had no engagement-limited slot gap. [Web-next suite](/tmp/s6-land-evidence/report-checks/web-next.log)
- Operation schema and workbench fixture goldens were run with `UPDATE_GOLDEN=1` and the comparisons passed. [Golden checks](/tmp/s6-land-evidence/release/goldens.log)
- Two focused adapter checks passed. They covered a stock-checked ramp to a blocked station and preserving a skipped region while continuing at an independent pass. [Arrival checks](/tmp/s6-land-evidence/release/arrival-tests-current.log)

## App plan views

Cuts are coloured by pass. Authored leads and fed links use thin lines. Rapids are dashed.

- [Bracket](adaptive-flow-update-bracket.png)
- [Mold](adaptive-flow-update-mold.png)
- [Manifold](adaptive-flow-update-manifold.png)
