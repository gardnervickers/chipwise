# S5 run 19d · Wall coverage diagnosis

Bracket offered one closed wall lap per attempt and committed zero wall runs on L0, L3 and L6. L0's final lap exceeds the finishing ceiling at the left fillet, which also strands three thin strips elsewhere on the lap. L3 and L6 reject a 0.942 µm backstep at the southwest wall junction. Coupon d does commit wall spans, but the terminal pocket finisher cannot certify the remaining vertex arrivals. The mirror's northeast corner shares its patch with an east flank whose terminal span has no cleared arrival. [Run 19b measurements](../run18w/run19b/report.md)

## Independent residue

The table lists all 24 edge-connected patches of at least 1 mm² from the independent R/64 replay (0.09375 mm cells). Cells are connected across shared edges. Locations are area centroids in the original section coordinates. East and west refer to increasing and decreasing X in each section, including the mirror. The extent is included where a centroid alone would misidentify a long patch.

For each patch cell, I projected its centre onto the closest station of the dumped wall and measured the Euclidean distance from that station to the closest committed, cutting interior-front chord. The table gives the minimum, median and maximum of those samples in millimetres. The measure excludes wall cuts, tagged approaches, and air chords. It describes the local separation between paths, whereas the eligibility checks use live cutter engagement or a disc probe one stepover in from the wall. The stepover is 1.800 mm for all five cases. The normal and finishing ceilings are 50.13° and 56.97°.

| Patch | Location in section mm | Area mm² | Centre gap min / median / max mm | Controlling refusal |
| --- | --- | ---: | ---: | --- |
| B0.1 | L0 east notch and adjacent strip (92.74, 41.53), Y 1.83–82.17 | 46.415 | 0.360 / 0.752 / 0.799 | Full lap fails at the opposite fillet on finishing load. |
| B0.2 | L0 left fillet (3.98, 41.99) | 24.539 | 0.915 / 2.664 / 2.664 | Finishing load on the exact wall. Interior advances also fail approach, climb or sustained right-side cutting. |
| B0.3 | L0 south strip (43.70, 1.74), X 3.52–92.20 | 9.255 | 0.166 / 0.168 / 0.839 | Same full-lap finishing-load refusal at the left fillet. |
| B0.4 | L0 north strip (46.06, 82.41), X 5.77–91.83 | 8.648 | 0.163 / 0.165 / 0.493 | Same full-lap finishing-load refusal at the left fillet. |
| B3.1 | L3 west strip (0.95, 41.69), Y 12.89–73.73 | 71.473 | 0.172 / 1.451 / 1.452 | Full lap fails the southwest heading check. |
| B3.2 | L3 east-to-north strip (94.64, 55.02), X 5.77–112.64, Y 1.64–82.45 | 32.054 | 0.143 / 0.339 / 1.350 | Early laps fail finishing load at the northeast shoulder. Late laps fail the southwest heading check. |
| B3.3 | L3 south strip (60.84, 1.55), X 9.89–111.80 | 9.562 | 0.116 / 0.143 / 0.144 | Full lap fails the southwest heading check. |
| B3.4 | L3 southwest corner (4.74, 3.33) | 1.151 | 0.236 / 0.502 / 0.599 | Full lap fails the southwest heading check. |
| B6.1 | L6 east strip (122.90, 40.86), Y 7.73–73.83 | 59.994 | 0.334 / 1.059 / 1.096 | Full lap fails the southwest heading check. |
| B6.2 | L6 west strip (1.09, 40.91), Y 9.98–71.58 | 58.359 | 0.167 / 1.075 / 1.076 | Full lap fails the southwest heading check. |
| B6.3 | L6 south strip (62.61, 1.58), X 6.52–117.70 | 11.364 | 0.140 / 0.167 / 0.495 | Full lap fails the southwest heading check. |
| B6.4 | L6 north strip (62.35, 82.42), X 6.33–117.70 | 11.347 | 0.149 / 0.157 / 0.522 | Full lap fails the southwest heading check. |
| B6.5 | L6 northeast corner (120.73, 79.07) | 2.057 | 0.163 / 0.617 / 0.860 | Full lap fails the southwest heading check. |
| B6.6 | L6 northwest corner (3.83, 79.86) | 1.151 | 0.169 / 0.575 / 0.757 | Full lap fails the southwest heading check. |
| B6.7 | L6 southeast corner (120.26, 4.25) | 1.099 | 0.269 / 0.550 / 0.615 | Full lap fails the southwest heading check. |
| B6.8 | L6 southwest corner (3.70, 4.27) | 1.046 | 0.205 / 0.540 / 0.642 | The local field repeats a refused level. The full wall lap fails the southwest heading check. |
| D.1 | d base southwest corner (14.26, 12.20) | 4.131 | 0.732 / 0.883 / 0.883 | Wall span toward the vertex exceeds finishing load. The other face has zero cleared arrivals. Exact vertex leads hit finishing load or stock on the left. |
| D.2 | d base southeast corner (58.13, 12.46) | 2.900 | 0.616 / 0.750 / 0.750 | Wall span toward the vertex exceeds finishing load. The other face has zero cleared arrivals. Exact vertex leads hit finishing load or stock on the left. |
| D.3 | d base northeast corner (57.64, 36.06) | 2.804 | 0.665 / 0.665 / 0.665 | Wall span toward the vertex exceeds finishing load. The other face has zero cleared arrivals. Exact vertex leads hit finishing load or stock on the left. |
| D.4 | d base northwest corner (14.01, 35.69) | 1.986 | 0.625 / 0.687 / 0.687 | Wall span toward the vertex exceeds finishing load. The other face has zero cleared arrivals. Exact vertex leads hit finishing load or stock on the left. |
| M.1 | d mirror northeast corner and east flank (−13.55, 33.15), Y 20.30–37.92 | 7.198 | 0.336 / 0.885 / 2.719 | East wall span has zero cleared arrivals at all 11 starts. Exact vertex leads hit stock on the left. Off-vertex attempts also hit the loaded-crossing guard. |
| M.2 | d mirror southwest corner (−57.91, 12.32) | 3.964 | 0.598 / 0.745 / 0.745 | Wall span toward the vertex exceeds finishing load. The other face has zero cleared arrivals. Exact vertex leads hit finishing load or stock on the left. |
| M.3 | d mirror southeast corner (−13.87, 12.46) | 2.892 | 0.581 / 0.720 / 0.720 | Wall span toward the vertex exceeds finishing load. The east face has zero cleared arrivals. Exact vertex leads hit finishing load. |
| M.4 | d mirror northwest corner (−57.96, 35.75) | 1.951 | 0.617 / 0.617 / 0.617 | Wall span toward the vertex exceeds finishing load. The other face has zero cleared arrivals. Exact vertex leads hit finishing load or stock on the left. |

The listed patches account for 88.857 of 91.195 mm² on L0, 114.240 of 115.796 on L3, 146.417 of 147.120 on L6, 11.821 of 11.830 on d base and 16.005 of 16.049 on d mirror. The remaining cells form patches below 1 mm². Corner-touch connectivity would merge some Bracket rows. In particular, the L0 fillet would be 24.548 mm², matching the run 19b grouping.

## What stops each cut

### Bracket L0

The entire offset remains one candidate. `wall::loaded_spans` splits a loop at a cleared chord using a padded travel capsule. With no such chord, it returns the closed contour. `wavefront_wall` then requests full-lap certification with the finishing ceiling. All 49 L0 wall attempts are closed. Forty-seven return `engagement above finishing ceiling` and two intermediate attempts return `material intercepted on the left`. The last lap fails at the incoming fillet shoulder, centre (−2.409, 40.557), before reaching the tip. The interior front is still 2.664 mm off the wall at the tip. Smaller field candidates around the fillet fail the normal load ceiling, then `front has no certified approach from cleared stock`, `material intercepted on the left` and `candidate had no sustained right-side cutting` as the surviving components narrow. The trace shows no cut committed by the open wall prefix and retrace path. [Wall splitting](../../../../../spikes/s5-front/src/plan/wavefront/wall.rs#L214) · [Full-lap dispatch](../../../../../spikes/s5-front/src/plan/wavefront/mod.rs#L511)

Away from the fillet, the east notch strip stays within 0.799 mm of an interior front, and the south and north strips have median gaps near 0.17 mm. A refusal at the fillet discards the entire candidate, including those thin portions. The trace never reaches a separate approach or engagement decision for those portions on final stock. The thickness of the left tip cannot explain their local eligibility.

![Bracket L0 left fillet showing the rejected wall lap, the interior front and the live wedge](l0-wedge.png)

![Bracket L0 closeups of the right and top strips showing the refused lap passing beside the live stock](l0-remote-strip.png)

### Bracket L3 and L6

All 22 L3 attempts and all 30 L6 attempts are closed. Three early L3 attempts fail finishing load at (116.243, 86.712). The other 19 L3 attempts and every L6 attempt fail `minimum three-point cutting radius` near (8.497, −4.253). For a wavefront the controlling branch of that guard is the dot product of consecutive cutting headings falling below zero. The stored L6 points in climb order around the obstruction are (9.573359, −4.326709), (8.496641, −4.254053), and (8.496729, −4.253115). Their turn is 91.50° and the third point is only 0.942 µm from the second. L3 has the same 0.942 µm chord and a 91.50° turn. The short reversal is present in both supplied offsets. The run must pass the heading check before `coalesce_trial` can run. A reversal encountered far from a seam returns the error from the full-lap search, and no open run is offered for either level. [Heading guard](../../../../../spikes/s5-front/src/plan/motion.rs#L415) · [Lap refusal](../../../../../spikes/s5-front/src/plan/wavefront/passes.rs#L856) · [Coalescing](../../../../../spikes/s5-front/src/plan/wavefront/wall.rs#L157)

The rest of the field can still clear isolated sites. On the broad middle of the L3 west wall and both L6 side walls, the first committed ring remains the nearest interior front. The late field work is concentrated near the ends of those faces. At the L6 southwest corner, the solver retires the nearby remaining component after a repeated trial level. The wall search still sees the stock after the field stops. Splitting the diagnostic by these stages accounts for both the small corner patches and the long side bands without inferring a local load failure on the distant faces.

![Bracket L6 east residue and precisely magnified southwest wall backstep shared with L3](l3-l6-backtrack.png)

### Coupon d base and mirror

`closed::loaded_strips` requires a legal and stock-clear probe one stepover inward and a loaded capsule on the wall. The terminal face trials in the table pass that selection. At the four ordinary base vertices and the three smaller mirror vertices, one strip toward the vertex generally has a cleared arrival and then exceeds the finishing ceiling. The adjacent face tries to start from the loaded end and gets no cleared arrival. The following corner search sees `thin=true` at every vertex. It does remove some stock from off-vertex approaches, but its exact vertex trials still hit the load or climb guard. Its rounded trials at those seven vertices encounter engagement or the centre-domain/protected-stock chord limit. For example, on D.2 the finishing wall span fails at (54.000, 16.000). A direct vertex arrival from the south face exceeds the finishing ceiling at (53.625, 16.000). The reverse-side arrival hits stock on the left at (54.000, 17.125). The exported gap label compresses those failures into `wall vertex had no certified climb approach from cleared stock`. [Terminal span selection](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L584) · [Corner search](../../../../../spikes/s5-front/src/plan/wavefront/closed_corner.rs#L24)

On M.1, the final one-step test admits the full east wall at X −18.0004, from Y 16.0004 to 31.9996. `prepare_spans` finds zero tangent or roll-off arrivals at its 11 sampled starts, under both ceilings. The wide local path gap at roughly Y 27.42 lies between the two interior banks. The terminal one-step probe still clears there on the live raster. At the vertex, all three exact approaches intercept stock on the left at (−19.125, 32.000). Of 47 other checked corner approaches there, 44 are blocked by a loaded crossing of a committed cut and three intercept stock on the left. No rounded route reaches chord replay at that vertex. This connects the flank to the same unresolved vertex patch and explains why the final approach refusal alone understates its extent. [Cleared arrival sampling](../../../../../spikes/s5-front/src/plan/wavefront/closed.rs#L243)

![Coupon d base southeast vertex with the live stock, committed front and refused wall and rounded approaches](d-corner.png)

![Coupon d mirror east flank and northeast vertex with the refused wall span and vertex approach](d-mirror-flank.png)

## Smallest rule changes to try

- **L0 thin strips.** When a full wall lap fails, use the failing chord to separate the still-loaded stretches and retry them as independently certified open runs on the dumped contour. Test the approach, exit and local live load for each stretch. This removes the dependency on a cleared chord already existing somewhere on the loop and isolates the wedge from the distant strips.
- **L0 wedge.** Apply the agreed wedge ending to an eligible run from a cleared shoulder. Keep its climb direction, commit the certified prefix and exit through its own swept swath. Where the prefix still stops at excess load, keep the tip active for a smaller interior advance from the newly cleared flank, then reassess the exact wall.
- **L3 and L6 wall backstep.** End a candidate at the first nonforward chord and restart the next span from a separately certified cleared approach. Retain the two original wall spans on the dump and test the junction footprint after both. Existing coalescing is downstream of the failure, so a change limited to its current tolerance cannot reach this case.
- **Coupon d vertices and mirror flank.** Feed the specific terminal span and vertex back to the interior search when the finishing pass cannot find a cleared start or when the vertex load exceeds the ceiling. Start from the last certified incoming wall prefix or adjacent interior bank and peel toward the unresolved material in smaller certified advances. Retry the original wall span when the peel creates a swept-clear start. The mirror flank needs a cleared entry along the span before another corner-only attempt can address it.

Correctness for these proposals assumes serial commits on each section and fresh certificates against the resulting live stock. Loaded chords still require centre-domain and protected-stock clearance, climb, and the measured engagement ceiling and finishing budget. Keep the existing minimum-removal and iteration bounds for termination. Wider approach search or additional peel stations would improve coverage only if they produce certified motion under those same checks. These are diagnoses and proposed changes based on trace evidence. Coverage after those changes has yet to be measured.

## Replay evidence

The frozen Bracket dumps and run 15d posted replay model were used for L0, L3 and L6. For d, the checked-in base and the run 19b generated mirror were replayed with the coupon reach oracle. The Bracket replay spans match the run 19b archive exactly. The coupon reach totals match to the cell. Trace-only instrumentation recorded the candidate chains, committed interior chords and planner R/64 live-stock snapshots. All five instrumented paths, pass tags and recorded gaps match the uninstrumented replay. The figures overlay the independent final patch on the planner stock from immediately before the illustrated terminal search.

Run receipts on the NixOS host are in `/tmp/s5-run19d`. `bracket.log` lines 1081–1084, 1607–1610 and 2333–2336 contain the final wall attempts for L0, L3 and L6. `d-base.log` lines 1551–1559 and 1583–1607 show the D.2 wall and vertex trials. `d-mirror.log` lines 1670–1690 show the M.1 face and vertex trials. The raw planner coordinates are section-attached. Each `chart` event records the origin, axis and units for mapping them back to the table. The scratch trace patch and measurement scripts are next to those receipts.
