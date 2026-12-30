# What limits Adaptive in narrow passages?

**Keep the current controls.** The Ø6 mm cutter missed a straight 6.4 mm connection before any minimum radius was requested. Restricting local turns increased withdrawals or lost coverage. Refining the stock front recovered the cut at a steep cost in short moves and planning time. Small climb loops crossed the passage with few lifts, but they missed a fringe and required more than 16,000 short cuts. The Ø4 mm cutter covered the middle in less time.

29 December 2026 · [R2](stock-and-features.md#r2--control-turning-room-in-narrow-connections) · NixOS quick profile, two Rayon workers, fresh engines, single timings. Base 41b801bcd with the 78-file working overlay. The experimental changes were temporary. No production behavior changed.

## What stopped the cut

Adaptive applies no [minimum guide width](../../../crates/chipwise-roughing-adapter/src/level/plan.rs) to cutting. Continuous first [groups possible entries](../../../crates/chipwise-adaptive/src/continuous/mod.rs) with 1.5 mm of room for a round orbit, then reopens the guide domain for cutting. Both rooms got an entry at 6.4 mm. At the measured floor the center stopped at X20.449 and X32.494 from opposite directions. There was no cut chord in the central strip. Adaptive reported a 50.29 mm² residual near X26.5 Y12, with no missing arrival. That is a search outcome under a radial engagement constraint. It cannot establish that every legal path exceeds the bound.

The coverage changes sharply with width. With a 6.6 mm opening the independent sweep reached 23 of 3,300 middle samples. The replay stock reported 28 removed there. With 6.8 mm both reached all 3,400. This brackets a change for these particular aligned pockets and settings. It does not establish a minimum usable width.

Changing the stay-down cap from 30 to zero made 93 upward moves instead of 9 and took 366 versus 254 s. Final simulated volume was the same to 0.01 mm³. With radial bite 0.45, 0.9 and 1.5 mm the full baseline sampled peaks were 31.95°, 45.74° and 60.16°. All left the center untouched. The Ø4 mm cutter with 0.9 mm stepover reached the center on its **deep** pass and removed another 118.1 mm³ across the job in simulation. Its extra shallow pass had no cut there. Using that tool alone took 292 s. This does not measure a two-tool job.

## Why width and depth controls matter

On the 6.4 mm neck, removing the advance direction cutoff, removing the optional link and entry wall clearance, allowing arbitrarily short guides and reducing the guide standoff together with that last change all failed to reach the middle. Each was a separate trial with the final stock and wall checks active. Two 1 mm depth increments left the same 50.29 mm² gap at each occupied level and took 475 s. Increasing the minimum **guide width** to 1.2 mm made the 7 mm floor lose almost all middle coverage while admitting a decoded turn as small as 0.008 mm. Width cannot stand in for radius.

Refining the **stock front** recovered coverage. At the ordinary 0.0234375 mm cell pitch the guide grid is 0.09375 mm and standoff is 0.234375 mm. Guides approach the blocked mouths from both sides. Eventually the probes find zero newly swept material and [retire](../../../crates/chipwise-adaptive/src/continuous/mod.rs) those starts. Removing the short-guide filter alone still left the gap. Halving cell pitch also halves the guide spacing, standoff and several search margins. The study isolates this group of effects. It does not identify a single constant to tune.

With no radius floor and 0.01171875 mm cells the independent sweep covered the whole central strip on both 6.4 mm cases. Replay stock probes agreed for the centered layout and reported 95.3% swept on the offset layout. The change removed another 98.0 and 92.5 mm³ respectively in simulation. The centered job still used two entries, so joining the entry components was unnecessary. It took 442 s and 114 up moves. The offset job took 403 s and 44 up moves. Short commands climbed to 6,273 and 8,668. The tightest turns in the passages were 0.010 and 0.012 mm. Single-run planning rose from 1.65 and 1.61 s to 6.27 and 6.91 s with diagnostic logging. This is too costly as a global resolution change.

Putting the radius floor back on that finer grid erased the recovered coverage. For both layouts, all 3,200 central samples remained intact by either measure. At 0.15 mm there were 46 and 43 up moves. At 0.6 mm there were 345 and 366. The longest program took 493 s.

## Can a different stroke open the passage?

The ordinary advance is allowed to grow its bite by at most one station step at a time. It can run out of transverse room before it reaches new material. In the centered pocket the last failed open runs at the two mouths spanned about 0.21 and 0.17 mm after smoothing. The nominal guide standoff alone was 0.234 mm. A curved guide can change the step, and its actual distance to reachable stock varies. These lengths diagnose a difficult approach. They do not establish an impossibility.

First I retried stalled fronts closer to the material, allowing short guides. I searched for the last unloaded center along each station normal or along a common normal across the mouth. I kept the ordinary advance, joins and replay checks. Both trials left the centered and Y7.13 necks untouched in the middle. The centered jobs dropped to 221–222 s but left another 158–159 mm³. They reported 87–95 mm² of stock without a certified arrival. A start barely clear for a horizontal chord can fail on descent.

I also reduced the gap between the two islands from 6.8 to 6.4 mm. The ordinary plan swept 1,263 of 1,280 middle samples. The retries swept 1,172 and 1,160. Replay held the second for cutter contact on a non-cutting feed move. The first released but left more stock. Both are regressions.

A second trial kept the original guides and stock resolution. After a failed open stroke it looked for a narrow continuation between two opposing walls and proposed 16-chord climb loops from a previously cleared disc. Each new chord had to fit the walls and remove stock within the same directed width bound. The ordinary join, arrival and post checks still applied.

- With the faster pitch (about 0.034 mm per loop on the 6.4 mm neck), the centered, Y6, Y7.13 and 7° rotated 6.4 mm pockets all missed the middle. The centered trial found a 0.143 mm loop radius, but the next proposed bites at the mouths reached 1.018 and 0.950 mm against the 0.9 mm limit. Those chords were rejected. The rotated version also exceeded 1 mm. The 5.8 mm neck remained out of reach, the open recess stayed at 119 s and the 6.8 mm neck stayed fully swept. In this trial the paired islands gained 9 of 1,280 samples at the cost of 5 additional up moves and 10 s.
- With the slower pitch (about 0.019 mm per loop), the centered and Y7.13 trials crossed the neck and released with zero recorded collisions. They removed 97.6 and 92.5 mm³ more than their defaults. Both trials hit the 1,024-lap work cap, running past the opening into the next room. Restricting the loops to the actual bottleneck would remove some of that cost. Even in the middle 5 mm alone there were over 4,100 cut chords per job, all shorter than 0.1 mm.

| Slower loops | Middle swept, independent / replay | Sampled peak | Up moves | Short cuts | Travel outside cuts and ramps | Decoded s | Plan ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Centered | 96.9% / 100% | 45.43° | 6 | 16,392 | 449 mm | 468 | 3,621 |
| Y7.13 | 98.4% / 95.3% | 45.47° | 5 | 16,434 | 438 mm | 467 | 3,282 |

**Reject both retries.** The slower loops reduced lifts but still left a fringe and were slower than the finer grid on the centered job. Their tighter pitch was tested only on the two layouts in the table. A future cut generator would need to use the available transverse stroke efficiently, then hand back to the ordinary front as the walls widen. Judge it on total stock removed, short chords and elapsed time against the Ø4 mm option and the finer grid, including the rotated and curved cases.

## Native controls

A 61 × 32 × 7 mm blank contains two 21 × 24 mm pockets 2 mm deep. The 11 mm passage joins them at Y12 or Y6. Only the 6.4 mm centered version matches [neck64](../roughing-breadth/cases.py) exactly. The held-out circular pocket and boss have radii 19 and 7 mm with a 5 mm offset. A second holdout puts two 5 mm radius islands 16.8 mm apart in a 48 × 26 mm pocket. The open-end control cuts a 32 × 14 mm recess from the side of 40 × 30 mm stock. The round control is an unobstructed Ø28 mm pocket. The unrotated pockets have a 4 mm stock border.

I planned new single-operation documents on the generic mill with em6, 12,000 rpm, 600 mm/min cutting, 150 mm/min entry, 3° ramp, 1,200 mm/min no-engagement feed, 30 mm maximum stay down, 0.9 mm radial bite, 2 mm stepdown and zero programmed allowances. Roughing leaves its normal 0.005 mm floor guard. The Ø6 mm baseline jobs cut at Z−1.995. The nominal Z−2 section contributes no passes. The Ø4 mm control adds a shallow cleanup at Z−0.9975 after its deep pass.

| Floor | Middle stock samples left | Tightest turn in middle, mm | Short / all middle cut chords | Peak sampled cut, ° | Ramps / up moves | Cut / other travel¹, mm | Decoded s | Plan ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 6.4 | 3,200 / 3,200 | — | 0 / 0 | 45.74 | 2 / 9 | 1,294 / 442 | 254 | 1,722 |
| 7.0 | 100 / 3,500 | 0.121 | 729 / 1,122 | 46.25 | 1 / 4 | 1,600 / 508 | 294 | 2,386 |
| 8.0 | 100 / 4,000 | 0.152 | 463 / 704 | 45.74 | 1 / 4 | 1,549 / 565 | 281 | 2,311 |
| Offset 6.4 | 3,200 / 3,200 | — | 0 / 0 | 45.66 | 2 / 9 | 1,297 / 451 | 255 | 1,688 |
| Offset 7.0 | 50 / 3,500 | 0.095 | 840 / 1,138 | 46.09 | 1 / 2 | 1,603 / 577 | 295 | 2,290 |
| Eccentric 7.0 | 4 / 1,400 | 0.116 | 298 / 469 | 46.33 | 1 / 3 | 1,507 / 561 | 292 | 2,639 |
| Paired islands 6.8 | 18 / 1,360 | 0.064 | 385 / 485 | 45.94 | 1 / 3 | 1,810 / 649 | 365 | 3,957 |

¹ Other travel sums links, retracts and remaining moves outside Cut and Ramp. An up move rises over 0.1 mm from below Z−0.1 and includes final withdrawal. Short means under 0.1 mm. Turn is the circumradius through three consecutive positions on directed Cut commands. This is sensitive to local chords and post rounding. It does not measure machine blending.

I sampled final stock at Z−1.8 on 0.1 mm centers in the middle 5 mm of each straight connector, the narrow 2 mm band beside the eccentric boss, or the 6.8 × 2 mm strip between islands. The stock grid is coarser than the probes. ReplayEngagement sampled each linear cut at intervals up to 0.5 mm with 144 angular sectors and 0.45 mm axial spacing. Ramps are excluded. The larger experimental matrix took every 32nd interval and kept the full planner checks on every chord. Its peaks are less densely sampled. Each successful base plan produced one eligible file with zero recorded collisions, zero sampled gouge and intact stock at Z−2.2. The isolated 42 × 6.4 mm slot refused for lack of an opening or first cut. Across the 46 planned matrix and interaction trials, analytic wall clearance sampled at 0.01 mm intervals or finer stayed above 0.024 mm. There were no recorded collisions, gouges or missing samples below the floor at Z−2.2. Sampling does not certify the complete sweep. No physical machining was performed.

## Changing the turn limit

I tried a lower bound on the circumradius of successive directed Cut chords. The private probe stopped a [front](../../../crates/chipwise-adaptive/src/continuous/advance.rs) at an offending turn, undid an offending rolled exit, and replaced a tight [join](../../../crates/chipwise-adaptive/src/continuous/join.rs) with the original stroke and a proposed lift. It rechecked joins with the preceding cut and left all stock, width, link and release checks active. This measures the cost of restricting the existing choices. A generator that constructs tangent arcs and new stock fronts might give different results.

| Floor | Requested → decoded minimum, mm | Independent middle covered | Whole pocket extra stock¹, mm³ | Short cuts | Up moves | Decoded s | Plan ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 6.4 | 0.15 → 0.152 | 0% | +1.2 | 279 | 32 | 261 | 1,515 |
| 6.4 | 0.20 → 0.201 | 0% | +2.5 | 250 | 43 | 267 | 1,456 |
| 6.4 | 0.60 → 0.601 | 0% | +32.0 | 43 | 145 | 323 | 1,502 |
| 7.0 | 0.15 → 0.149 | 100% | +0.2 | 2,941 | 75 | 345 | 2,501 |
| 7.0 | 0.20 → 0.199 | 99.1% | +0.6 | 2,260 | 106 | 352 | 2,203 |
| 7.0 | 0.60 → 0.601 | 0% | +127.9 | 82 | 143 | 326 | 1,442 |
| Offset 7.0 | 0.15 → 0.149 | 99.9% | +0.2 | 2,946 | 81 | 354 | 2,426 |
| Offset 7.0 | 0.60 → 0.602 | 0% | +125.8 | 70 | 138 | 326 | 1,439 |
| Eccentric | 0.15 → 0.148 | 98.6% | −0.1 | 3,183 | 52 | 327 | 2,685 |
| Eccentric | 0.60 → 0.600 | 0% | +216.1 | 351 | 252 | 433 | 2,058 |
| Paired islands | 0.15 → 0.150 | 100% | +0.3 | 4,031 | 55 | 405 | 3,969 |
| Paired islands | 0.60 → 0.597 | 0% | +1,377.9 | 356 | 152 | 229 | 1,206 |

¹ Difference in total remaining simulated volume at equal stock and replay grid, relative to each unrestricted job. Small changes near the grid resolution carry little weight. Independent coverage rasterizes decoded cutting and ramp sweeps at Z−1.8, bounding arc chords by 0.05 mm. This count resolves a limitation of the stock query. For example the original centered 7 mm case swept all 3,500 center samples in this check while the coarser replay still reported 100 live. Eccentric gave 98.6% and the island pair 100% in this independent check before any turn restriction.

- A smoother-looking **partial path** on the island pair saved 136 seconds at 0.6 but left another 1,378 mm³. The largest reported gap was 706 mm² near the passage. The 20 mm extreme on neck64 emitted two ramps, zero Cut chords and a reported 855 mm² gap. Both jobs still produced files. Release cannot stand in for completing a pocket.
- The round control was unchanged at 0.15. The open recess went from one upward move to two and 118.9 to 119.4 s. At 0.6 it needed 123 upward moves and 221 s. On eccentric, even at 0.15, travel outside cutting and ramps rose from 561 to 859 mm.
- A planning bound alone misses some decoded corners. On 7.0 the kernel minimum was 0.150033 mm and the decoded minimum 0.14857 mm. Checking only the pre-post trajectory would overpromise precision. A stricter future contract would need a readback check and a definition for curved cuts, ramps and junctions.

## What Fusion controls tell us

The archived [2D Adaptive traces](../roughing-breadth/fusion/) match the floor geometry, stock, flat Ø6 mm three-flute cutter, RPM, feed requests, ramp angle, 30 mm stay-down distance and zero stock allowance on neck64, eccentric, openend and round. Fusion recorded 16 mm of flute with no holder. [Chipwise em6](../../../cam/tools/default-library.json) has 22 mm of flute and a holder. Only the bottom 2 mm cuts. Automatic entry and return policies, protected floor guard, chord sampling and clocks differ. The offset and tailored two-island cases are independent challenges.

Rechecking the uncompressed trace hashes and applying the same 0.1 mm stock sampling grid to swept discs at Z−1.8 gave 3,200/3,200 missed on neck64 and 726/1,400 on the eccentric throat with Fusion's 0.6 mm blend setting. [Fusion's separate 0.15 mm trial](../roughing-breadth/extended.csv) reported 99.99% neck coverage with 339 cutting runs versus 72 at 0.6. Its 220 versus 207 s are Fusion estimates. That trial's figure is the archived area calculation. Raw 0.15 chord data were unavailable for the independent grid.

The tightest directed **chord** radii at Fusion's 0.6 setting were 0.028 mm on neck64, 0.234 mm on eccentric, 0.012 mm on openend and 1.028 mm on round. This diagnostic sees the exported polyline, including tiny chords. An operator's blend parameter is distinct from a universal lower bound on this measure. No conclusion about the actual machine path follows.
