# S6 polygon-flow day 3b

All 37 levels passed flow acceptance on planner commit `8489976e`. The review accounts for both slot gaps, cuts 79.646 mm² from the two Manifold L2 waist windows, and reduces crowded rail length in the Bracket and Mold fans.

Day 3a already delivered continuous closed-pocket rings, engagement-limited slot records, the flow-specific acceptance wrapper and the four-diameter floor-return policy. This review kept those mechanisms and audited the slot records through the independent evaluator. The 1.25× engagement limit, climb direction and constant cut feed still apply.

## Pictures

- [Bracket L0](bracket-l0.svg) and [Bracket L3](bracket-l3.svg) show the right-side fan and a shared-planner regression check.
- [Mold L11](mold-l11.svg) shows the two open neck fronts and the recorded slot stock.
- [Manifold L2](manifold-l2.svg) and [Manifold L5](manifold-l5.svg) show the closed rings and remaining stock. Yellow denotes section stock left, including unreachable wall skin. Purple marks axial entry.

## Slot stock and app handoff

The raw `Plan.gaps` records carry a machine-readable reason, area in mm² and wound XY polylines in the current level's chart. The linked receipt carries the same records with level depth and a representative XY vertex for readers of the S5 gap schema. The bridge forwarded 18 Bracket, 118 Manifold and 84 Mold records with their reason, area and full polygons intact. A cutter-clearance margin record accounts for final stock between nominal and inset reach, alongside the existing `engagement_limited_slot` and `outside_tool_reach` records.

The independent 22L10 evaluator was compared within each complete removable cavity, including the end caps. Its 0.09375 mm cell centres were assigned to gap polygons using their winding. The polygon totals include wall skin while the evaluator includes reachable stock. Cell-centre sampling and polygon offsets account for the small difference across the engagement-gap boundary.

| Section | Cavity bounds, chart mm | Engagement-limited, mm² | Outside reach, mm² | Clearance margin, mm² | All gap records / polygon stock left, mm² | Evaluator reachable residue, mm² |
|---|---|---:|---:|---:|---:|---:|
| Manifold L2 racetrack | X 77.841–91.159, Y 22.341–51.659 | 219.299 | 24.607 | 3.019 | 246.924 / 246.924 | 219.735 |
| Mold L11 slot | X 73.235–100.765, Y 13.235–26.765 | 196.964 | 24.188 | 2.918 | 224.071 / 224.071 | 197.139 |

Both chart depths are −8.400 mm. Manifold's reachable evaluator cells comprise 218.268 mm² in the engagement-limited region and 1.468 mm² on the clearance margin. Mold's split is 195.636 and 1.503 mm². Every reachable residue cell in either cavity lies in a reported polygon. Within the planner's polygon model the sum accounts for all remaining stock, including the four unreachable corners in each cavity. The slot cutters retained their ordered helix entries and stock left beyond the engagement limit.

The live slot's `PolygonFlow::plan` still adapts the older Bracket implementation. When the app takes this planner, extend its `Planned` with an optional typed gap sidecar while preserving `Planned::from_path` for other planners. `PolygonFlow` can forward `Plan.gaps` without reconstructing geometry. In `LivePattern::prepare`, collect the sidecar before `Planned::certify` consumes the plan and attach it to the level result when certification succeeds, including on levels that emitted no passes. Carry the chart frame and level depth or apply `OperationFrame.frame.apply_point` once to obtain part coordinates. Preserve ordered entries when adapting the newer closed-pocket planner.

A small builder on `PlannedOperation` can forward reason, area and location summaries to `execution.notes`, which the app already exposes as `operationNotes`. For a selectable verification overlay, attach a typed outcome field with the region rings and map it in `output/verification.rs::simulation_evidence`. Preserve the gap record on the all-gap failure path as well, so the generic no-cut error reports the stock left. These are app-side handoff changes. The spike bridge records geometry and reasons in its JSON.

## Manifold L2 waists

The upper and lower patches beside the centre boss contain reachable stock. The section has two legal centre components feeding the lobes. In the Day 3a replay, the evaluator found 71.121 mm² above the boss and 70.269 mm² below, using the boss's X extrema as the measurement window. Example residue cells at (39.328, 50.859) and (44.484, 23.109) mm lie within 1.672 and 1.894 mm of legal centres for the 6 mm radius cutter. The same windows contain separate wall skin that the cutter cannot reach.

When ordinary rounds stall, the planner now tries smaller corner blends and a smaller outward advance from the cleared footprint. Each accepted fallback stays a continuous contour and uses the existing climb and engagement guard.

The independent evaluator measured the following reachable stock in the two waist windows. The accepted plan adds 34 passes at L2, each 37.628–92.397 mm long for a 36 mm short-pass threshold. The added passes peak at 47.5° in the raw engagement samples.

| Waist | Day 3a reachable, mm² | Day 3b reachable, mm² | Removed, mm² |
|---|---:|---:|---:|
| Above the boss | 71.121 | 30.902 | 40.219 |
| Below the boss | 70.269 | 30.841 | 39.428 |
| Total | 141.390 | 61.743 | 79.646 |

The records assign 58.535 mm² of the remaining waist cells to stalled fronts and 3.208 mm² to the centre clearance margin. The legal-centre tips narrow below the combined 0.064 mm inward margin. A direct wall finish through the remaining stock probes at 150–152.5°, above the engagement limit, with 60–62.5° on the opposite side. A wider scratch search found four additional modeled runs that removed only 4.085 mm² over 275.34 mm. The accepted plan stops before those runs to limit the disproportionate travel for that stock. The measured gaps retain the reachable stock still left by the bounded front.

The L2 continuation adds 2,677.550 mm of travel, including 2,510.840 mm of air at cut feed to keep the passes continuous. Across Manifold it reduces reachable residue from 1,642.228 to 1,212.003 mm² and raises exact-stop cutting time from 2,086.046 to 2,763.558 s. More residual components meet the sliver criterion, mostly on L2/L3/L5/L6/L7. The sliver count rises from 242 to 444 while their summed area falls from 56.241 to 25.901 mm². The whole-part short-pass count falls from 149 to 146. At L2 the count stays at 17 and slivers rise from 13 to 66. At L5 the short-pass count goes from 23 to 24 and slivers from 11 to 65.

## Open fans and paired exits

The planner ends an open roughing pass where same-direction rails close within a quarter of the stepover. A short break between nearby chords stays in the same band. The sweep comparison bounds the stock left by trimming, and a changed arrival needs a bounded climb lead. Wall relief stops when the best short bend would contribute less than a radius-long strip one-eighth of a stepover wide. Remaining reachable stock is recorded in `bounded_open_front_residue`.

The spacing diagnostic samples the cut centreline in the plotted fan regions. It measures to earlier approximately parallel same-direction rails along the station normal. Crowd length uses spacing below 0.25× nominal stepover. The nominal band is 0.75–1.25×. The two measurements use the same chart windows for both days.

| Region | Rail length, mm, 3a → 3b | Crowded length, mm, 3a → 3b | Nominal band share, 3a → 3b |
|---|---:|---:|---:|
| Bracket L0 right bay | 1,018.376 → 944.593 | 163.882 → 67.575 | 47.9% → 51.5% |
| Mold L11 neck | 1,273.687 → 1,073.748 | 392.704 → 179.757 | 12.8% → 14.1% |

Bracket's measurement windows are chart X95–122 mm at Y−6–22 and Y62–90 mm. Mold uses X35–57 mm at Y0–36 and Y48–84 mm. Mold's neck still has closely spaced passes inside those windows.

Day 3a's 97 Bracket short removing passes included 62 wall-relief bends on the left, with 85 cuts in the left half overall. L0's three short right-half passes were at the top blank corner. The right bay was primarily a spacing problem. The <3D count fell to 43 on Bracket and to 130 from 187 on Mold. Bracket's slivers fell from 15 to 3. Mold's rose from 88 to 109, with 90 at L11. The tighter termination spends less time cutting and linking and leaves more stock under the bounded-open-front reason. Bracket residue rose from 15.267 to 31.772 mm², still below the kernel's 46.195. Mold rose from 1,271.391 to 1,334.479 mm². Bracket's sliver area grew from 15.267 to 31.772 mm² and Mold's from 1.389 to 2.804 mm².

For nearby open-boundary exits that lead into the next climb pass, the planner removes a departure suffix only after a swept-area comparison finds it carries no stock. The existing chooser selects the floor connection against committed stock. The selected fed-air links are dashed green where visible in the plots. All 11 substitutions on Bracket and all three on Mold joined at cutting depth. Three are visible at Bracket L0. Mold's substitutions were on L3, L6 and L12. Manifold and Mold L11 kept their existing departures. Bracket's whole posted program uses 219 rapid commands and 9,500.163 mm of rapid travel, down from 220 and 9,740.419 mm.

## Whole-sample comparison

Exact-stop timing comes from production replay. Blended timing, reachable residue, slivers and engagement use the frozen S5 evaluator. Non-cutting is fed links plus rapid motion, with axial entry reported separately. Short passes remove stock and measure less than three tool diameters. Flow plan time sums single-threaded per-level geometry calls. Kernel times come from the frozen dumps and tracker times are the archived 22L10 minima. [22L10 tracker results](../../s5/iter4/run22L10/whole.md)

## Bracket

| Metric | Kernel | 22L10 tracker, link choice on | Flow 3a | Flow 3b |
|---|---:|---:|---:|---:|
| Exact-stop cutting, s | 718.956 | 307.420 | 608.068 | 539.131 |
| Exact-stop non-cutting, s | 622.367 | 135.125 | 97.863 | 90.907 |
| Blended cutting, s | 301.879 | 219.735 | 283.919 | 268.004 |
| Blended non-cutting, s | 526.470 | 112.019 | 78.890 | 73.370 |
| Reachable residue, mm² | 46.195 | 38.153 | 15.267 | 31.772 |
| Slivers | 0 | 7 | 15 | 3 |
| Cleanup passes | 150 | 4 | 45 | 3 |
| Removing passes under 3 diameters | 1,463 | 49 | 97 | 43 |
| Lifts | 424 | 84 | 52 | 51 |
| Engagement p50 / p95 / max, degrees | 38.5 / 44.5 / 49.5 | 43.5 / 47.5 / 56.0 | 42.0 / 47.0 / 56.5 | 42.0 / 48.5 / 56.5 |
| Plan wall time, s | 10.820 | 137.899 | 59.684 | 30.746 |
| Exact-stop axial entry, s | 1.213 | 0.000 | 0.000 | 0.000 |

## Manifold

| Metric | Kernel | 22L10 tracker, link choice on | Flow 3a | Flow 3b |
|---|---:|---:|---:|---:|
| Exact-stop cutting, s | 1,339.354 | 1,330.964 | 2,086.046 | 2,763.558 |
| Exact-stop non-cutting, s | 844.841 | 415.429 | 162.342 | 191.907 |
| Blended cutting, s | 522.421 | 501.797 | 728.049 | 1,024.109 |
| Blended non-cutting, s | 765.271 | 405.314 | 193.726 | 222.464 |
| Reachable residue, mm² | 954.448 | 1,042.453 | 1,642.228 | 1,212.003 |
| Slivers | 125 | 528 | 242 | 444 |
| Cleanup passes | 461 | 46 | 2 | 1 |
| Removing passes under 3 diameters | 4,251 | 462 | 149 | 146 |
| Lifts | 340 | 143 | 22 | 24 |
| Engagement p50 / p95 / max, degrees | 28.5 / 43.5 / 51.0 | 26.5 / 43.5 / 56.5 | 20.0 / 45.5 / 57.0 | 11.5 / 44.5 / 58.0 |
| Plan wall time, s | 14.011 | 1,231.010 | 380.347 | 318.225 |
| Exact-stop axial entry, s | 417.401 | 143.426 | 227.524 | 227.524 |

## Mold

| Metric | Kernel | 22L10 tracker, link choice on | Flow 3a | Flow 3b |
|---|---:|---:|---:|---:|
| Exact-stop cutting, s | 920.406 | 1,045.402 | 1,045.197 | 918.313 |
| Exact-stop non-cutting, s | 537.110 | 237.201 | 167.154 | 153.983 |
| Blended cutting, s | 380.092 | 388.425 | 385.253 | 355.343 |
| Blended non-cutting, s | 492.492 | 221.346 | 166.438 | 158.217 |
| Reachable residue, mm² | 350.271 | 904.342 | 1,271.391 | 1,334.479 |
| Slivers | 199 | 336 | 88 | 109 |
| Cleanup passes | 225 | 21 | 1 | 2 |
| Removing passes under 3 diameters | 1,737 | 194 | 187 | 130 |
| Lifts | 377 | 126 | 134 | 125 |
| Engagement p50 / p95 / max, degrees | 38.5 / 44.5 / 50.0 | 31.5 / 46.0 / 54.5 | 41.5 / 48.5 / 59.5 | 42.0 / 49.0 / 57.5 |
| Plan wall time, s | 21.684 | 187.678 | 42.727 | 40.054 |
| Exact-stop axial entry, s | 255.089 | 82.145 | 142.075 | 142.075 |

## Production acceptance

The flow wrapper replays the Run 49 production post and requires complete cut coverage, zero gouge, holder or shank collision, rapid stock contact, engaged fed links, wrong-direction cutting, unsafe entries and linker omissions. It also requires posted non-cutting time at or below the kernel. The source observer supplies a receipt for the frozen safety gates. The wrapper accepts kernel ramp-endpoint and entry-budget diagnostics after safe replay. An absent floor or entry scope needs a matching recorded gap. [Flow acceptance wrapper](../../../../spikes/s6-flow/posting/flow_acceptance.py)

| Sample | Coverage | Gouge, mm | Collisions | Rapid stock contacts | Engaged fed links | Wrong-direction moves | Unsafe entries | Linker omissions, cuts / entries |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Bracket | 11,662 / 11,662 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Manifold | 65,629 / 65,629 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Mold | 21,558 / 21,558 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |

| Level | Bracket entry, s | Manifold entry, s | Mold entry, s |
|---|---:|---:|---:|
| 0 | 0.000 | 22.507 | 7.047 |
| 1 | 0.000 | 7.468 | 3.315 |
| 2 | 0.000 | 44.477 | 3.315 |
| 3 | 0.000 | 55.616 | 21.601 |
| 4 | 0.000 | 42.449 | 3.315 |
| 5 | 0.000 | 21.665 | 3.315 |
| 6 | 0.000 | 21.665 | 0.000 |
| 7 | — | 11.675 | 3.315 |
| 8 | — | 0.000 | 3.195 |
| 9 | — | 0.000 | 2.736 |
| 10 | — | 0.000 | 2.337 |
| 11 | — | 0.000 | 37.120 |
| 12 | — | — | 0.000 |
| 13 | — | — | 20.657 |
| 14 | — | — | 30.808 |
| 15 | — | — | 0.000 |
| 16 | — | — | 0.000 |
| 17 | — | — | 0.000 |
| Total | 0.000 | 227.524 | 142.075 |

Bracket passes the frozen comparison directly. The flow wrapper accepts the independent entry geometry on Manifold and Mold. Manifold's frozen report has 16 ramp-endpoint diagnostics, one entry-budget diagnostic and the absent L4 floor with a matching slot gap. Mold has 15 ramp-endpoint diagnostics, one entry-budget diagnostic and the absent L14 and L15 scopes with gaps.

With an aim of about 45.6°, the independent evaluator measures 0% of Bracket's cutting distance above 1.25× the aim, 0.0016% on Manifold, and 0.0040% on Mold. The peak evaluated angles for the three parts are in the whole-sample tables.

## Reproduction

Use the frozen section dumps and baselines listed in the [day 2 report](../day2/report.md#reproduction-and-slot-handoff). This run used the cached project Nix environment, up to eight Cargo build jobs and a single planner and replay thread. The raw and checked linked paths, evaluator and posted programs are under `/tmp/s6-flow-day3/review2`. The gap-carrying linked receipts and targeted residue comparisons are under `/tmp/s6-flow-day3/review-final`.

- Build the spike with `CARGO_BUILD_JOBS=8 cargo build --release --offline --locked -j 8 --manifest-path cam/spikes/s6-flow/Cargo.toml`. Run `s6-flow RAW DUMPS/level-*.json`.
- Build the [scratch bridge](../../../../spikes/s6-flow/posting/build.py) and run `S5_LINK_CHOICE=1 s5 link-flow DUMPS RAW AFTER`.
- Run `S5_SLIVER_GATES=1 s5 compare DUMPS AFTER --levels LEVELS` using the 22L10 evaluator. For a local reconciliation, compare a directory with the one level and its linked path using `--residue-data`. [Engagement renderer](../../../../spikes/s6-flow/render_engagement.py)
- Use the frozen Run 49 source and the [flow acceptance wrapper](../../../../spikes/s6-flow/posting/flow_acceptance.py) to build the safety-receipt observer and run `python flow_acceptance.py run PIN SAMPLE RAW AFTER RECEIPTS`.
