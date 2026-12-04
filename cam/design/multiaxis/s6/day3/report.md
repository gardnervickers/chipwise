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

## day 3c

The shallow-slot experiment is available with `S6_SLOT_STEPS=1`. The default remains off. After the kernel exclusion, Bracket and Manifold meet the reachable-residue gate in the default mode. Mold meets it with the flag on at 27.457 mm², compared with 350.271 mm² for the kernel. With the flag off, Mold retains 582.847 mm² after the exclusion, including the engagement-limited slot stock. Day 3b already located and reconciled the slot gaps, reduced both Manifold L2 waist patches, trimmed converging fan rails, and paired eligible exits through the link chooser. This review reused those changes.

### Geometry and posting

A closed slot first tries bounded climb side rails. If they leave reachable slot stock, the flag allows a climb rail around the legal centre boundary at a sequence of shallow depths. One helix clears the bore to the level floor. All the slot passes start at the same bore station. They use the ordinary cut feed and leave ordered depth and chord tags in the flow and linked receipts. For a cutter of diameter \(D\), section stepdown \(H\), stepover \(s\), radius \(R\) and aim \(a\), the maximum layer thickness is \(H \min(s, R(1-\cos a))/D\). Each layer is \(H/N\), where \(N\) rounds up the number needed to meet that budget. For the 12 mm tool at this aim the bound is about 0.15× the stepdown. Seven equal layers use about 0.143× each. Peak angular engagement on these tagged cuts reaches 180°. Slot rails keep a one-sag inward allowance. At Mold L15 that retains enough of the legal centre interval for a fitted bore and the slot rails.

The frozen fixture replay previously asserted that every lateral cut was on the level floor. The flow wrapper's scratch observer also admits tagged horizontal chords at their declared in-level depth. The replayer still checks the same posted moves for gouge, holder and shank collision, rapid stock contact, engaged fed links, climb direction, unsafe entries and coverage. The source pin and production CAM code are untouched. When a shallow bore can use a cleared column from an earlier level, the linker checks the full posted axial approach before selecting the closer start height.

Mold L11 and L12 reached the last candidate at one quarter stepover and stopped when trimming or the clearance lead rejected every remaining offer. At a neck, the viable front can advance less than a quarter stepover. The fallback now searches below that threshold down to four times the polygon sagittal tolerance, preserves the approach through the pinch, and applies the same climb guard before scoring and before commitment. Bracket keeps its paired exits and regular fan spacing.

The ring search starts from the radial equivalent of 1.12× the aim and backs off when the engagement and climb probes reject them. Where a continuous nominal ring overloads, it considers the bounded active runs of the same ring. It compares candidate sweeps by stock removed per unit of path including a cutter-diameter allowance for each approach. A bounded local shift widens underloaded flanks while preserving approach and departure points. The next ring tries to start at the last cutter pose via a blended climb lead. The swept area of a ring prefix bounds the stock left when removing its idle tail. Other arrivals use the existing motion-time chooser.

The canonical toolpath carries a feed on each move, and the post emits the feed for a `Link` move. The frozen roughing input and S5 posted model supply a common lateral feed for cuts and links, so certified fed air uses the configured 5,000 mm/min cut feed in these runs. The chooser can still prefer a rapid where its clearance rules allow. [Canonical motion](../../../../../crates/chipwise-toolpath/src/model.rs) · [Canonical cut and link feeds](../../../../../crates/chipwise-camcore/src/pipeline/env.rs) · [Post motion mapping](../../../../../crates/chipwise-post/src/tcp/emit.rs) · [S5 posted model](../../../../spikes/s5-front/src/plan/entry/clearance.rs)

### Measurement

The residue gate uses the original floor raster and its reachable-stock and wall-buffer rules. The exclusion observer assigns newly removed cells to the kernel stroke that first removed them at more than 1.25× the section aim. That includes sampled ramps at the floor. It reports the eligible kernel mask and subtracts only the cells where that mask intersects each candidate's residue. The original kernel residue has zero overlap by construction. Exact-stop times come from the posted replay. Blended timing uses the frozen evaluator's junction-deviation model, with tagged shallow lateral cuts charged as cutting. The sliver, short-pass and angular metrics remain floor measurements. The pair of Manifold runs reuses the same plan timings on levels with unchanged geometry. [Exclusion observer](../../../../spikes/s6-flow/posting/kernel_exclusion.py)

### Pictures

- Bracket shows the day 3b paired exits and the final shared-planner check. [Bracket L0](day3c-bracket-l0.svg) · [Bracket L3](day3c-bracket-l3.svg)
- Mold shows the continued neck fronts and the shallow passes in the closed slot. [Mold L11](day3c-mold-l11.svg)
- Manifold shows the widened rings and the shallow passes in the L2 racetrack. Yellow includes unreachable wall skin. Purple dashes mark the helix and magenta marks the slot passes. [Manifold L2](day3c-manifold-l2.svg) · [Manifold L5](day3c-manifold-l5.svg)

### Mold fronts and Manifold rings

The Mold continuation reduced the two open fronts' reachable remainder from the review's approximately 131 and 96 mm². At L11 the flag-off cavity still accounts for about 197 mm² of the level's residue. The flag-on cavity retains under 0.5 mm² and the remaining neck stock is less than 1 mm². Mold L12 retains 25.365 mm² of evaluated reachable stock compared with the kernel's 122.625 mm². The two fronts pass across the former stopping points. The additional close-range approach and relief runs increase the short-pass count through the neck.

The Manifold L2 waist windows retain 21.551 mm² above the boss and 21.735 mm² below it. Day 3b measured 30.902 and 30.841 mm² in the same windows. The combined 18.457 mm² reduction uses the widened ring policy. The leftover cells are still recorded under the bounded pocket and centre-clearance reasons.

| Manifold measure | Day 3b | Day 3c, slots on |
|---|---:|---:|
| L2 flow passes, regular lateral | 149 | 125 |
| L5 flow passes | 149 | 122 |
| L2 zero-engagement cut travel, mm | 3,761.472 | 1,769.111 |
| L5 zero-engagement cut travel, mm | 3,748.573 | 1,619.025 |
| L2 regular engagement median, ° | 10.0 | 20.5 |
| L5 regular engagement median, ° | 10.0 | 23.0 |
| Whole Manifold regular engagement median, ° | 11.5 | 29.0 |
| L2 removing passes shorter than 3D | 17 | 89 |
| L5 removing passes shorter than 3D | 24 | 90 |

The L2 and L5 raw paths have four and two same-pose departures into the next pass, respectively. All other joins remain eligible for the S5 chooser. Splitting overloaded flanks and removing idle tails reveal shorter stock-bearing pieces, while the pass count and air time decline. The independent length-weighted whole Manifold median is still below the 36.5° target even though the L2 planner's polygon probes reach 37.5°. The independent samples found 1.522 mm of regular Manifold lateral motion and 1.052 mm on Mold above 1.25× the aim with the flag on. Bracket measured zero length above that threshold.

The review leaves the Manifold engagement target and the short-pass and sliver targets open. The quality condition for plan-time profiling is unmet. The measured wall time is in the tables.

### Slot comparison

Reachable residue is measured inside each complete cavity, including its end caps. Entry and cutting times are exact-stop from the posted replay. The angular columns describe positive-contact distance on the tagged slot rails. The default plans have no lateral cuts in these cavities, so their comparable motion is the bore entry.

| Slot | Axial layers × depth, mm | Reachable residue off → on, mm² | Entry off → on, s | Slot cutting off → on, s | Angular p50 / p95 / max, ° |
|---|---:|---:|---:|---:|---:|
| Manifold L0 | 7 × 0.600 | 219.744 → 0.272 | 11.674 → 11.535 | 0.000 → 5.864 | 90.0 / 180.0 / 180.0 |
| Manifold L2 | 7 × 0.600 | 219.735 → 0.264 | 22.811 → 11.564 | 0.000 → 5.864 | 90.0 / 180.0 / 180.0 |
| Manifold L3 | 7 × 0.600 | 219.735 → 0.264 | 33.951 → 11.564 | 0.000 → 5.864 | 90.0 / 180.0 / 180.0 |
| Manifold L4 | 7 × 0.457 | 219.735 → 0.264 | 42.449 → 9.361 | 0.000 → 5.864 | 90.0 / 180.0 / 180.0 |
| Mold L3 | 7 × 0.600 | 221.827 → 0.229 | 10.768 → 10.731 | 0.000 → 6.127 | 100.0 / 180.0 / 180.0 |
| Mold L11 | 7 × 0.600 | 197.139 → 0.422 | 11.536 → 11.403 | 0.000 → 5.580 | 97.5 / 180.0 / 180.0 |
| Mold L13 | 7 × 0.600 | 173.531 → 0.369 | 20.657 → 18.639 | 0.000 → 4.864 | 102.5 / 180.0 / 180.0 |
| Mold L14 | 7 × 0.021 | 171.589 → 0.308 | 30.808 → 1.108 | 0.000 → 4.574 | 100.0 / 180.0 / 180.0 |
| Mold L15 | 7 × 0.021 | 280.397 → 0.255 | 0.000 → 2.114 | 0.000 → 4.525 | 95.0 / 180.0 / 180.0 |

The shallow steps retain one bore per cavity. The earlier slices open the vertical approach to later levels, which the linker uses after a posted-coordinate axial clearance check. This accounts for the shorter entry on the deeper slot floors.

### Kernel exclusion masks

| Sample | Above-cap kernel samples | Above-cap length, mm | Kernel cells assigned to the exclusion | Eligible exclusion area, mm² |
|---|---:|---:|---:|---:|
| Bracket | 0 | 0.000 | 0 | 0.000 |
| Manifold | 2,674 | 229.190 | 260,938 | 2,293.400 |
| Mold | 2,312 | 198.558 | 229,540 | 2,017.441 |

The tables below count only the overlap between the kernel mask and each arm's reachable residue. Flow planning time excludes linking and posting. The tracker times are the archived 22L10 minima. The short-pass count represents stock removal on the floor, so the shallower slot slices are represented in the separate slot table. [22L10 whole operations](../../s5/iter4/run22L10/whole.md)

### Whole-sample comparison

#### Bracket

| Metric | Kernel | 22L10 tracker | Flow slots off |
|---|---:|---:|---:|
| Exact-stop cutting, s | 718.956 | 307.420 | 539.131 |
| Exact-stop non-cutting, s | 622.367 | 135.125 | 90.907 |
| Blended cutting, s | 301.879 | 219.735 | 268.004 |
| Blended non-cutting, s | 526.470 | 112.019 | 73.370 |
| Reachable residue, mm² | 46.195 | 38.153 | 31.772 |
| Residue in the kernel exclusion, mm² | 0.000 | 0.000 | 0.000 |
| Reachable residue after exclusion, mm² | 46.195 | 38.153 | 31.772 |
| Slivers | 0 | 7 | 3 |
| Sliver area, mm² | 0.000 | 21.735 | 31.772 |
| Cleanup passes | 150 | 4 | 3 |
| Stock-removing passes shorter than 3D | 1,463 | 49 | 43 |
| Lifts | 424 | 84 | 51 |
| Engagement p50 / p95 / max, ° | 38.5 / 44.5 / 49.5 | 43.5 / 47.5 / 56.0 | 42.0 / 48.5 / 56.5 |
| Plan wall time, s | 10.820 | 137.899 | 36.080 |
| Exact-stop axial entry, s | 1.213 | 0.000 | 0.000 |

#### Manifold

| Metric | Kernel | 22L10 tracker | Flow slots off | Flow slots on |
|---|---:|---:|---:|---:|
| Exact-stop cutting, s | 1,339.354 | 1,330.964 | 1,430.298 | 1,453.755 |
| Exact-stop non-cutting, s | 844.841 | 415.429 | 243.866 | 255.393 |
| Blended cutting, s | 522.421 | 501.797 | 584.468 | 607.686 |
| Blended non-cutting, s | 765.271 | 405.314 | 277.785 | 276.639 |
| Reachable residue, mm² | 954.448 | 1,042.453 | 1,130.484 | 252.598 |
| Residue in the kernel exclusion, mm² | 0.000 | 0.000 | 370.828 | 0.000 |
| Reachable residue after exclusion, mm² | 954.448 | 1,042.453 | 759.656 | 252.598 |
| Slivers | 125 | 528 | 427 | 548 |
| Sliver area, mm² | 176.713 | 203.774 | 25.726 | 26.789 |
| Cleanup passes | 461 | 46 | 0 | 0 |
| Stock-removing passes shorter than 3D | 4,251 | 462 | 518 | 518 |
| Lifts | 340 | 143 | 32 | 60 |
| Engagement p50 / p95 / max, ° | 28.5 / 43.5 / 51.0 | 26.5 / 43.5 / 56.5 | 29.0 / 49.5 / 58.0 | 29.5 / 49.5 / 180.0 |
| Plan wall time, s | 14.011 | 1,231.010 | 452.135 | 577.714 |
| Exact-stop axial entry, s | 417.401 | 143.426 | 227.524 | 160.663 |

#### Mold

| Metric | Kernel | 22L10 tracker | Flow slots off | Flow slots on |
|---|---:|---:|---:|---:|
| Exact-stop cutting, s | 920.406 | 1,045.402 | 973.670 | 999.341 |
| Exact-stop non-cutting, s | 537.110 | 237.201 | 222.744 | 232.259 |
| Blended cutting, s | 380.092 | 388.425 | 368.581 | 393.474 |
| Blended non-cutting, s | 492.492 | 221.346 | 223.119 | 222.249 |
| Reachable residue, mm² | 350.271 | 904.342 | 1,070.754 | 27.853 |
| Residue in the kernel exclusion, mm² | 0.000 | 0.000 | 487.907 | 0.396 |
| Reachable residue after exclusion, mm² | 350.271 | 904.342 | 582.847 | 27.457 |
| Slivers | 199 | 336 | 86 | 266 |
| Sliver area, mm² | 37.160 | 265.122 | 26.271 | 27.853 |
| Cleanup passes | 225 | 21 | 49 | 49 |
| Stock-removing passes shorter than 3D | 1,737 | 194 | 356 | 360 |
| Lifts | 377 | 126 | 222 | 257 |
| Engagement p50 / p95 / max, ° | 38.5 / 44.5 / 50.0 | 31.5 / 46.0 / 54.5 | 42.0 / 49.5 / 59.5 | 42.0 / 49.5 / 180.0 |
| Plan wall time, s | 21.684 | 187.678 | 75.801 | 73.026 |
| Exact-stop axial entry, s | 255.089 | 82.145 | 142.075 | 112.300 |

### Posted production acceptance

| Sample and mode | Posted / exported chords | Gouge, mm | Collisions | Rapid stock contacts | Engaged fed links | Wrong-direction moves | Unsafe entries | Omitted cuts / entries |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Bracket off | 11,662 / 11,662 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Manifold off | 35,882 / 35,882 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Manifold on | 36,050 / 36,050 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Mold off | 23,887 / 23,887 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| Mold on | 24,097 / 24,097 | 0.000 | 0 | 0 | 0 | 0 | 0 | 0 / 0 |

### Posted axial entry by level

| Level | Bracket off, s | Manifold off, s | Manifold on, s | Mold off, s | Mold on, s |
|---|---:|---:|---:|---:|---:|
| 0 | 0.000 | 22.507 | 22.368 | 7.047 | 7.047 |
| 1 | 0.000 | 7.468 | 7.468 | 3.315 | 3.315 |
| 2 | 0.000 | 44.477 | 33.230 | 3.315 | 3.315 |
| 3 | 0.000 | 55.616 | 33.230 | 21.601 | 21.563 |
| 4 | 0.000 | 42.449 | 9.361 | 3.315 | 3.315 |
| 5 | 0.000 | 21.665 | 21.665 | 3.315 | 3.315 |
| 6 | 0.000 | 21.665 | 21.665 | 0.000 | 0.000 |
| 7 | — | 11.675 | 11.675 | 3.315 | 3.315 |
| 8 | — | 0.000 | 0.000 | 3.195 | 3.195 |
| 9 | — | 0.000 | 0.000 | 2.736 | 2.736 |
| 10 | — | 0.000 | 0.000 | 2.337 | 2.337 |
| 11 | — | 0.000 | 0.000 | 37.120 | 36.987 |
| 12 | — | — | — | 0.000 | 0.000 |
| 13 | — | — | — | 20.657 | 18.639 |
| 14 | — | — | — | 30.808 | 1.108 |
| 15 | — | — | — | 0.000 | 2.114 |
| 16 | — | — | — | 0.000 | 0.000 |
| 17 | — | — | — | 0.000 | 0.000 |
| Total | 0.000 | 227.524 | 160.663 | 142.075 | 112.300 |

### Reproduction

The plans, linked programs and receipts are under `/tmp/s6-flow-day3/final-off` and `/tmp/s6-flow-day3/final-on`.

- Build the S6 spike in the project Nix environment with `CARGO_BUILD_JOBS=8 cargo build --release --offline --locked -j 8 --manifest-path cam/spikes/s6-flow/Cargo.toml`. Plan each sample against the frozen section dumps with `s6-flow RAW DUMPS/level-*.json`. Repeat Mold and Manifold with `S6_SLOT_STEPS=1`.
- Link with the S5 scratch bridge and `S5_LINK_CHOICE=1 s5 link-flow DUMPS RAW AFTER`. Run the flow replay observer against the Run 49 source pin, then run `flow_acceptance.py run PIN SAMPLE RAW AFTER RECEIPTS`. The linked receipts carry the absolute slot depths. An app adapter needs to preserve those depths, the entry ordering and the slot tags when it forwards the plan.
- Archive the 22L10 S5 evaluator at `6cbc939c` to scratch and run `kernel_exclusion.py SCRATCH/cam/spikes/s5-front/src` before building it. Use `S5_SLIVER_GATES=1 S5_TRACE_LEVEL_GEOMETRY=1 s5 compare DUMPS AFTER --levels LEVELS --residue-data`. Each receipt contains the kernel exclusion spans and the candidate residue spans on a common grid. Intersect those spans before summing the exclusion across levels. [Scratch bridge](../../../../spikes/s6-flow/posting/build.py) · [Flow replay observer](../../../../spikes/s6-flow/posting/flow_acceptance.py)
