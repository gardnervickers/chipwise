# S5 round 4 run 12

Level tables show kernel → run 11 → run 12. Values use the same stock-planner levels and the independent S5 evaluator except where the posted camcheck section says otherwise. An em dash indicates a missing measurement or an empty gate-miss list.

Legacy gates require zero reversals, at least 50% fewer short passes and at least 20% lower estimated cycle time. Reachable, enclosed and total residue must each match or improve on the kernel, with lateral p95 within 5° of aim and isolated release plan time at or below the one-thread kernel. The existing evaluator also limits Mold lifts to the kernel count.

Orderliness gates require directed neighbour p95 at most 10°, spacing CV at most 0.15, adjacency at least 90%, one family per region subject to recorded exceptions, no early switches, no non-tangent leads or inconsistent lead radii, no heading jumps above 30°, and zero crossings. Tiny-motion gates require zero unexcepted tiny moves and short-family passes, with fed air below 5%.


| Sample | All planar gates passed by level, run 11 → run 12 | Geometric crossings, run 11 → run 12 |
| ---: | --- | --- |
| Bracket | 6/7 → 6/7 | 0 → 0 |
| Manifold | 0/12 → 0/12 | 0 → 0 |
| Mold | 0/18 → 0/18 | 0 → 0 |

## Mold L11 crossing and neck

The recorded run 11 phase-0.431664991 cut attempted the chord from (53.402574, −5.154172) to (53.066201, −5.019214). It hit destination chord 9331 of the preceding \(u=0.416460342\) offset ring, whose tagged range was 9178–10100. Chord 9331 runs from (53.521146, −5.162555) to (53.119283, −5.071055). The strict intersection is (53.295305, −5.111134). The rejected chord is 0.362436334 mm long, matching the chord length of the primary 6 mm, 45° rolling lead with 13 segments. The guard accepted the chord against the exact centre domain and protected stock before testing the committed intersection.

At the intersection X, the two raw marching-square contours have Y coordinates −5.114527 and −5.058229 mm. Their separation is 0.05630 mm. The committed chord also matches the prepared older contour vertex for vertex. The lead approached from outside the older contour and crossed it on a chord that did not clear the full inflated capsule. That explains the stop despite increasing \(u\) and legal centres. A probe with exterior closed-lap blending disabled reproduced the same crossing and pass range.

The field now classifies the exact vector wall rings before assigning the cleared-stock nodes. It starts at \(R/8\). The nearest pair of exterior walls is considered for refinement when its gap is below \(2\sqrt{2}(R/8)\). For gaps at least \(R/32\), the mesh inserts each axis through the neck midpoint and locally keeps cell diagonals at most half the measured gap. Smaller necks are assigned to the Dirichlet wall in the guide. Every emitted chord still uses the recorded vector centre domain and material certificate. This round exercised one close exterior pair per field, with a bounded 65,536-node, 192-iteration solve.

The L11 neck at (50.519780, 42.075439) measures 0.299502 mm. The two X spacings immediately next to it are 0.101978 and 0.102518 mm. The left, centre and right stations fit between the two walls. The resulting 200 × 160 grid took 13.34–18.94 ms across the three final repeats, against a 988.08 ms kernel level budget. Its displayed values at the neck and the four direct neighbours all round to 1.000000000000. The improved resolution resolves the geometric corridor, while the scalar saddle remains indistinguishable from the wall at that numerical resolution.

A tangent continuation from the actual preceding cut avoids the reproduced 0.41646 stop. The refined-field trial reached \(u=0.842112\) after 24 accepted rungs. Its retained-geometry replay left 989.26 mm² and took 2,874.43 ms. The first final obstruction was again an arrival that crossed earlier centre cuts near (54.30, −3.94), while a larger advance exceeded the normal engagement limit near (44.35, 12.95). The unfinished trunk rolled back. The exact two-wall terminal boundary exists, but neither branch was reached through certified Laplace rungs. The attempted ladder establishes a planning failure. A different continuation or ordering remains unproven.

Mold L12 reached \(u\approx0.8409\) in the exterior trial and also rolled back before the wall. The independent final tables give each level's retained residue and planner time.

## Manifold L5 pocket and tip trials

The source floor-entry circles have 3 mm radii. The Dirichlet clear boundary combines that disk with the already cleared stock. The first radial blend uses a common seam and fixed angular stations. It clamps every advance between the preceding radius and the protected-side vector boundary. This addresses the raster escape around chart X=20.33 in the left lobe, beyond the centre wall at X=20.341094 mm. The two L5 lobe probes reached \(u=0.855017\) and \(0.908201\), with 11 and 20 accepted rungs. A retained-incomplete comparison left 204.47 mm² of independently reachable residue, took 9,596.02 ms, and produced 106 reversals. The kernel leaves 154.79 mm² in 568.48 ms. Both lobe trials rolled back before their wall passes.

The final checked tip sweeps still leave stock reachable by both cutter tips. A separate prototype aimed cubic tangent arrivals from the swept entry-side flanks at the exact inset tip or at half a stepover back. It emitted the same L5 path and residue. Three tip searches ended on committed-cut crossings at around (33.410, 50.225), (50.925, 48.257), and (51.415, 23.760). The remaining search reached 50.5° at (33.435, 24.223), above the 50.1303° normal ceiling. The bridge comparison gives stock set differences and legal kernel chords that reached them. The rejected routes and the disconnected domain rule out a continuous wrap. Separate legal cutter-centre passes can reach bridge material.

The reversal oracle flags an accumulated heading change above 148° inside 12 mm of fed cutting. The continuous threshold for a fully loaded circular lap is \(12/(148\pi/180)=4.646\) mm. An orbit at the measured 3 mm entry radius reaches a 148° heading change in 7.75 mm, well inside the 12 mm window. This constrains the design of the first continuous orbit around the 3 mm entry. Noncircular paths and separate flank passes remain possible.

## Seam and inspection notes

The seam tail came from a nearly coincident pair of offset-polygon vertices. The two Manifold L8 coordinates (105.96701, −2.97219) and (105.96482, −2.97394) are 0.002803 mm apart. The clear chord split the loaded wrap from its 4.28 mm tail. The wall fit now removes a short adjacent vertex only when the replacement chord's deviation at that vertex is at most 0.02 mm. The whole fitted route is certified again. The focused probes reduced the Manifold L8 and Mold L17 paths to one loaded wall wrap, with zero short passes and no orderliness or tiny-motion misses. The legacy cycle gate still applies.

The wp22-links engagement and station-return definition files referenced by the coordinator are absent from this checkout. The checked-in WP22 implementation brief is a different file. The report uses the spike evaluator and actual posted CuttingQuality and CycleSplit results together.

A final exterior selection probe checks reachable stock in the actual outer centre component, with a one-material-cell margin at the reach boundary. An intermediate Run 12 plan accepted the terminal wall on Manifold L2 and L3 but left an extra 17.1123 mm² patch near (102.516, 48.891). The exterior rollback now triggers when stock inside that conservative reach exceeds \(R\,a_{\max}\), which is 10.80 mm² here. L2 returns from 277.82 to 260.71 mm² and L3 from 239.36 to 222.25 mm². The single-wrap probe retains the Manifold L8 and Mold L17 geometry. The Bracket L6 geometry also matches its retained run 11 path.

## Bracket L2 notch and Mold L16 empty floor

Bracket L2 retains six corner peels with mean predecessor spacing 0.267 mm and CV 0.694 over 73 samples. The 12 passes in the right-side family measure 1.769 mm and CV 0.0013 over 2,742 samples. A uniform-target trial emitted eight corner peels. It reduced reachable residue from 12.14 to 10.69 mm², with a 13.97 mm² kernel reference, while reducing the measured spacing mean to 0.180 mm and raising the CV to 0.771 over 90 samples. The retained baseline notch preserves the other Bracket gates. The measured CV remains a gate miss. [Bracket L2 machinist view](bracket/machinist-level-2.png).

Mold L16 has a recorded floor at chart Z −13.800 mm below a top at −12.600 mm. The section has one removable ring, zero legal centre rings at cutter radius 6.000 mm, and zero kernel path points. A lateral move at that depth would leave the empty legal domain. The unchanged evaluator reports p95 as 0° with zero lateral cut length, against a 45.573° aim. The isolated kernel timing is unavailable. These two gate misses follow from the empty scope and missing comparator. [Mold L16 metrics](mold/metrics.json).

## Machinist views reviewed

I inspected all 37 run 12 machinist views. The path colors show the order of cutting passes.

| Sample and levels | Visible path |
| --- | --- |
| Bracket L0–L1 | Even right-side lanes and steady perimeter wraps. The small left notch peels occupy the same local pocket in both levels. |
| Bracket L2 | The right lanes are still uniform. The left notch peels converge at the mouth, consistent with the measured spacing miss. |
| Bracket L3–L4 | Regular exterior offsets continue around the blank with a shallow approach on the top edge. |
| Bracket L5–L6 | L5 keeps the narrow right-side band. L6 has perimeter lanes with a short top approach. |
| Manifold L0 | Rounded rectangular pocket passes surround a circular entry. The front density tightens on the pocket's left and upper recessed edge. The narrow slot uses two rails. |
| Manifold L1 | Parallel north-edge bands and clustered pocket crescents beside the entry. |
| Manifold L2–L3 | Both lobe fronts bunch at their inner ends and leave the two bridges between the lobes. There is a separate narrow slot to the right and a rounded outer wrap. |
| Manifold L4 | Two opposed climb rails in the narrow slot and short terminal advances. |
| Manifold L5–L7 | Crowded approaches and starts recur around the two lobe tips. L5 and L6 have an exterior wrap. L7 has only the two lobe families. |
| Manifold L8–L11 | One continuous wrap at each depth with a short tangent approach at the southwest corner. The previous southeast cutting tail is gone. |
| Mold L0–L2, L4–L5, L7–L10 | Concentric pocket rings shrink on the deeper levels. The small seam transitions cluster at the common approach. |
| Mold L3 | Parallel left-side lanes join the right perimeter. The oblong recess shows the reused entry only. |
| Mold L6 | Parallel short lanes span the isolated rest patch at the left. Their fed transitions still miss the tiny-motion and fed-air gates. |
| Mold L11–L12 | Dense fallback bands run around the boss and crowd the joins above and below the block. On L11 the right perimeter and the lower pocket entry are also visible. The two wall branches remain unresolved. |
| Mold L13 | One main perimeter and a narrow slot family. A separate short extension remains at the southeast corner. |
| Mold L14–L15 | The retained slot entries are the only visible paths. |
| Mold L16–L17 | L16 has an empty centre domain. L17 has one perimeter wrap, with a southwest tangent approach and no short cutting extension. |

## Manifold L5 bridge reach

The reported centre separations are polygon vertex-to-segment minima on the two halves of the dump. Each lobe is a separate component. A continuous cutter-centre wrap would have to leave the legal domain. The 6 mm cutter discs at the opposing tips overlap and can sweep stock from both lobes. The patch table uses connected Run 11 reachable residue components on the 0.09375 mm independent replay grid.

| Bridge | Left tip | Right tip | Centre gap mm | Axial disc overlap mm | Run 11 patch mm² | Either tip mm² | Both tips mm² | Kernel-only clearance mm² | Kernel patch mm² | Run 12 patch mm² |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| South | (37.656, 23.341) | (46.364, 23.341) | 8.707559 | 3.292441 | 91.230 | 87.680 | 18.668 | 17.376 | 73.854 | 91.230 |
| North | (37.661, 50.659) | (46.362, 50.659) | 8.701377 | 3.298623 | 92.109 | 87.970 | 18.721 | 26.209 | 65.900 | 92.109 |

The bridge slab is clipped to the pocket and spans chart X 37.66096680 through 46.36234375 mm between the lobe extremes. The split Y is 37.000 mm. Reachable columns use the union or intersection of each entire lobe dilated by the cutter radius.

| Bridge | Initial mm² | Left reach mm² | Right reach mm² | Either reach mm² | Both reach mm² | Kernel residue mm² | Run 11 residue mm² | Run 12 residue mm² | Kernel-only clearance mm² |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| South | 100.872 | 56.347 | 57.146 | 94.825 | 18.668 | 66.138 | 78.592 | 78.592 | 13.034 |
| North | 101.452 | 56.417 | 57.287 | 94.983 | 18.721 | 60.908 | 78.407 | 78.407 | 17.499 |

The exact replay reproduces whole-level reachable residue 154.792969 mm² for the kernel and 216.755859 mm² for Run 11. The kernel alone removes 62.964844 mm² and Run 11 alone removes 1.001953 mm² in this common reach mask. The witnesses identify the kernel Cut chords that first remove the most cells in each Run 11 patch. These are chord destination indices in the stock-planner dump. [Full bridge evidence](bridge-evidence.json).

| Bridge | Left-lobe cuts mm² | Right-lobe cuts mm² | Other cuts mm² | Cuts within either exact tip disc mm² |
| ---: | --- | --- | --- | --- |
| South | 0.237 | 17.139 | 0.000 | 15.706 |
| North | 5.247 | 20.962 | 0.000 | 23.493 |


| Bridge | Centre lobe | Move | Chord | Chart start | Chart end | Depth mm | First removed mm² |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| South | right | Cut | 8066 | (51.201, 24.998) | (51.099, 24.574) | -16.800 | 0.421875 |
| South | right | Cut | 8065 | (51.363, 25.403) | (51.201, 24.998) | -16.800 | 0.404297 |
| South | right | Cut | 8172 | (50.740, 24.535) | (50.708, 24.253) | -16.800 | 0.386719 |
| North | left | Cut | 4224 | (33.542, 49.697) | (33.396, 50.108) | -16.800 | 0.465820 |
| North | right | Cut | 6117 | (51.155, 49.573) | (50.894, 49.223) | -16.800 | 0.457031 |
| North | right | Cut | 6132 | (51.056, 49.726) | (50.751, 49.414) | -16.800 | 0.448242 |

## Operation plan-time budgets

The comparison uses release with one thread. The run 12 value is the lowest sum of isolated level-plan times from any complete repeat. The budget specifies minimum of three at four workers. The spike runs serially, and its timer covers the planner on precomputed level sections. The kernel operation timing is the recorded single-thread dump timing.

| Sample | Budget s | Kernel operation s | Run 11 sum s | Run 12 repeat sums s | Run 12 min s | Min vs budget |
| ---: | --- | --- | --- | --- | --- | --- |
| Bracket | 3.00 | 3.277 | 1.308 | 1.481, 2.038, 4.707 | 1.481 | Pass |
| Manifold | 3.00 | 4.372 | 13.291 | 31.996, 53.805, 48.228 | 31.996 | Miss |
| Mold | 5.00 | 6.943 | 4.337 | 11.963, 24.159, 16.476 | 11.963 | Miss |
| Coupon | 1.00 | — | — | — | — | Not exercised |

## Posted camcheck

CycleSplit and CuttingQuality are independent reference metrics. The spike's per-level entry estimate uses the same normalized feed model as its legacy cycle estimate. Posted sample entry times account for the selected post and operation feeds. Production direction and link gates allow at most 0.05 mm each. Failure landmarks with level numbers are in chart millimetres. The replay JSON also includes part-frame coordinates and move origins.
Replay JSON [Bracket](bracket/after-camcheck.json) · [Manifold](manifold/after-camcheck.json) · [Mold](mold/after-camcheck.json).


| Sample | Path | Total s | Entry s | Cutting s | Fed links s | Rapids s | Other s | Wrong-direction moves | Wrong-direction mm | Direction gate | First wrong direction | Engaged-link mm | Link gate | First link contact |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | Kernel | 1342.30 | 1.21 | 718.47 | 478.32 | 144.29 | 0.00 | 0 | 0.000 | — | — | 0.000 | — | — |
| Bracket | Run 12 | 1074.67 | 27.34 | 964.90 | 6.09 | 76.34 | 0.00 | 0 | 0.000 | Pass | — | 18.700 | Miss | L0 (-4.350, 37.390, -4.200) chart |
| Manifold | Kernel | 2601.60 | 417.40 | 1339.35 | 748.09 | 96.75 | 0.00 | 0 | 0.000 | — | — | 0.000 | — | — |
| Manifold | Run 12 | 3794.61 | 1551.36 | 1662.29 | 76.00 | 504.95 | 0.00 | 28 | 15.870 | Miss | L1 (34.582, 44.381, -6.800) chart | 286.454 | Miss | L0 (11.481, 80.000, -4.200) chart |
| Mold | Kernel | 1720.45 | 255.09 | 922.71 | 424.04 | 118.61 | 0.00 | 0 | 0.000 | — | — | 0.000 | — | — |
| Mold | Run 12 | 3557.77 | 393.83 | 2550.28 | 163.78 | 449.89 | 0.00 | 0 | 0.000 | Pass | — | 661.634 | Miss | L0 (75.929, 52.463, -2.400) chart |

Posted Ramp and Plunge timing by recorded level.


| Sample | L | Kernel entry s | Run 12 entry s |
| ---: | --- | --- | --- |
| Bracket | 0 | 1.21 | 4.85 |
| Bracket | 1 | 0.00 | 3.48 |
| Bracket | 2 | 0.00 | 0.93 |
| Bracket | 3 | 0.00 | 5.38 |
| Bracket | 4 | 0.00 | 7.15 |
| Bracket | 5 | 0.00 | 3.03 |
| Bracket | 6 | 0.00 | 2.52 |
| Manifold | 0 | 22.54 | 91.61 |
| Manifold | 1 | 15.13 | 20.50 |
| Manifold | 2 | 52.94 | 171.38 |
| Manifold | 3 | 74.82 | 254.45 |
| Manifold | 4 | 30.52 | 45.18 |
| Manifold | 5 | 62.93 | 261.70 |
| Manifold | 6 | 76.00 | 342.87 |
| Manifold | 7 | 82.53 | 352.48 |
| Manifold | 8 | 0.00 | 2.13 |
| Manifold | 9 | 0.00 | 2.48 |
| Manifold | 10 | 0.00 | 2.83 |
| Manifold | 11 | 0.00 | 3.76 |
| Mold | 0 | 7.79 | 8.93 |
| Mold | 1 | 8.60 | 10.39 |
| Mold | 2 | 10.23 | 12.36 |
| Mold | 3 | 22.72 | 33.40 |
| Mold | 4 | 11.86 | 14.27 |
| Mold | 5 | 11.86 | 14.24 |
| Mold | 6 | 0.00 | 0.65 |
| Mold | 7 | 13.02 | 15.62 |
| Mold | 8 | 14.59 | 18.04 |
| Mold | 9 | 14.50 | 18.40 |
| Mold | 10 | 15.50 | 20.44 |
| Mold | 11 | 50.18 | 112.66 |
| Mold | 12 | 0.00 | 34.32 |
| Mold | 13 | 24.02 | 27.68 |
| Mold | 14 | 23.97 | 24.06 |
| Mold | 15 | 26.25 | 26.35 |
| Mold | 16 | 0.00 | 0.00 |
| Mold | 17 | 0.00 | 2.02 |

Replay assembles the isolated levels using these explicit clearance rapids. Their time is included in the posted rapid column.

| Sample | Inter-level rapid chords | Distance mm | Clearance chart Z mm |
| ---: | --- | --- | --- |
| Bracket | 16 | 782.71 | 10.100 |
| Manifold | 31 | 722.17 | 10.100 |
| Mold | 46 | 798.96 | 10.100 |

## Carry-over requirements


| # | Requirement | Status | Evidence |
| ---: | --- | --- | --- |
| 1 | Climb only | Direction gate misses in Manifold | The posted table records the leading-contact stock probes from CuttingQuality. |
| 2 | Ordinary and recorded finishing engagement | Meets in planar replay | Independent replay records 0.000 mm of overload and 0 level finish budget or tag failures. Largest recorded finishing share is 0.180%. |
| 3 | Floor-anchored levels | Meets | The report verifies the top, depth and refinement scope against the run 11 stock-planner schedule and checks every lateral cut stays at its recorded floor. |
| 4 | Bore reservation and explicit bore picks | Meets for dumped sections. Explicit picks not exercised | Protected/removable sections retain production reservations. Explicit zero-boss bore picks and exact-fit refusal are outside these inputs. |
| 5 | Picked regions and air-only refusal | Not exercised | The three section dumps come from whole-setup operations. |
| 6 | Shared linker, stay-down and lifts | Shared linker integration deferred to Stage B | Incoming motion tag counts are tangent lead 262, stay down fed 808, stay down rapid 367, lift 885. Independent planar replay found 0 failures in 9726 rapid chords using a 0.05 mm stock margin and the recorded centre and protected geometry. The posted table records 3D engaged links. Clearance override was not exercised. |
| 7 | CuttingQuality and CycleSplit | Meets | The referenced wp22-links engagement and station-return definition files were unavailable on this machine. The report gives posted reference results and the spike estimates. |
| 8 | Entry, short runs and station returns | Meets reporting requirement | Posted sample entries and spike level entries are separate. The short-run and station-return costs appear per level and per sample in the cycle-cost tables. The owner's Manifold reference is about 4.8 minutes for entries and 100–220 seconds for sub-diameter runs. The posted kernel fixture in this checkout provides the measured comparison. |
| 9 | Operation and release single-thread plan-time budgets | Measured against stated budgets | The plan-time tables show the operation budgets and the isolated kernel timing comparison. Coupon is outside this run. |
| Extra | Trochoid arcs and smoothing | Production smoothing deferred to Stage B | The channel trial emits loaded working arcs. Smoothing needs a separate final certificate re-check. |

## Bracket

Lateral aim 45.57°. Kernel release, 1 thread. Spike release, 1 thread.
Machinist views [L0](bracket/machinist-level-0.png) · [L1](bracket/machinist-level-1.png) · [L2](bracket/machinist-level-2.png) · [L3](bracket/machinist-level-3.png) · [L4](bracket/machinist-level-4.png) · [L5](bracket/machinist-level-5.png) · [L6](bracket/machinist-level-6.png).

Before and after pairs [L2](bracket/bracket-level-2-before-after.png) · [L3](bracket/bracket-level-3-before-after.png) · [L4](bracket/bracket-level-4-before-after.png). [Full replay metrics](bracket/metrics.json).

### Legacy metrics

Entry seconds sum the incoming Ramp and Plunge chords under the same three-dimensional junction-deviation model as the spike cycle estimate. CycleSplit totals below use the posted speeds.

| L | Reversals | Short passes | Cycle s | Entry s | Reachable mm² | Enclosed mm² | Total mm² | Lateral p95 ° | Reported plan ms | Lifts |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 10 → 0 → 0 | 455 → 6 → 6 | 128.77 → 62.13 → 62.13 | 0.31 → 1.23 → 1.23 | 17.26 → 12.14 → 12.14 | 0.00 → 0.00 → 0.00 | 539.29 → 528.72 → 528.72 | 45.0 → 45.5 → 45.5 | 417.75 → 259.99 → 295.47 | 107 → 3 → 3 |
| 1 | 13 → 0 → 0 | 468 → 6 → 6 | 146.58 → 61.69 → 61.69 | 0.00 → 0.90 → 0.90 | 14.96 → 12.14 → 12.14 | 0.00 → 0.00 → 0.00 | 332.97 → 324.70 → 324.70 | 45.0 → 45.5 → 45.5 | 467.56 → 241.20 → 277.69 | 87 → 3 → 3 |
| 2 | 6 → 0 → 0 | 322 → 6 → 6 | 140.00 → 34.76 → 34.76 | 0.00 → 0.24 → 0.24 | 13.97 → 12.14 → 12.14 | 0.00 → 0.00 → 0.00 | 326.14 → 324.31 → 324.31 | 44.0 → 45.5 → 45.5 | 535.37 → 179.24 → 187.70 | 62 → 0 → 0 |
| 3 | 12 → 0 → 0 | 357 → 0 → 0 | 116.58 → 30.23 → 30.23 | 0.00 → 1.37 → 1.37 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 11.49 → 0.30 → 0.30 | 45.0 → 44.5 → 44.5 | 446.82 → 149.60 → 131.35 | 58 → 4 → 4 |
| 4 | 8 → 0 → 0 | 397 → 0 → 0 | 135.28 → 30.77 → 30.77 | 0.00 → 1.79 → 1.79 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 10.87 → 0.30 → 0.30 | 44.5 → 44.5 → 44.5 | 548.94 → 174.75 → 267.29 | 56 → 4 → 4 |
| 5 | 3 → 0 → 0 | 213 → 0 → 0 | 103.12 → 15.60 → 15.60 | 0.00 → 0.76 → 0.76 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 2.01 → 0.00 → 0.00 | 44.5 → 43.5 → 43.5 | 515.89 → 104.95 → 97.83 | 39 → 1 → 1 |
| 6 | 5 → 0 → 0 | 205 → 0 → 0 | 57.66 → 22.13 → 22.13 | 0.00 → 0.62 → 0.62 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 18.91 → 0.62 → 0.62 | 43.5 → 41.5 → 41.5 | 329.74 → 198.10 → 223.77 | 15 → 0 → 0 |
| **Total** | 57 → 0 → 0 | 2417 → 18 → 18 | 827.98 → 257.32 → 257.32 | 0.31 → 6.90 → 6.90 | 46.20 → 36.41 → 36.41 | 0.00 → 0.00 → 0.00 | 1241.68 → 1178.96 → 1178.96 | 44.5 → 45.5 → 45.5 | 3277.25 → 1307.84 → 1481.09 | 424 → 15 → 15 |

### Orderliness

Event cells show unexcepted/total. Family cells show family count/region count. Crossing cells show loaded/geometric crossings.

| L | Neighbour p95 directed/axial ° | Spacing CV | Adjacency | Early switches | Families/regions | Non-tangent leads | Lead radius misses | Heading jumps >30° | Crossings |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 60.0/59.1 → 2.9/2.9 → 2.9/2.9 | 1.886 → 0.142 → 0.142 | 80.08% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 2/1 → 2/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 12/12 → 0/0 → 0/0 | 156/214 → 0/0 → 0/0 |
| 1 | 50.6/50.1 → 2.9/2.9 → 2.9/2.9 | 1.905 → 0.142 → 0.142 | 80.64% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 2/1 → 2/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 14/14 → 0/0 → 0/0 | 152/204 → 0/0 → 0/0 |
| 2 | 67.5/67.1 → 2.0/2.0 → 2.0/2.0 | 1.833 → 0.694 → 0.694 | 71.87% → 100.00% → 100.00% | 17/17 → 0/0 → 0/0 | 4/2 → 2/2 → 2/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 8/8 → 0/0 → 0/0 | 40/87 → 0/0 → 0/0 |
| 3 | 45.0/45.0 → 3.5/3.5 → 3.5/3.5 | 1.146 → 0.027 → 0.027 | 70.63% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 8/8 → 0/0 → 0/0 | 121/144 → 0/0 → 0/0 |
| 4 | 71.6/66.7 → 3.5/3.5 → 3.5/3.5 | 1.411 → 0.027 → 0.027 | 72.92% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 9/9 → 0/0 → 0/0 | 142/167 → 0/0 → 0/0 |
| 5 | 61.3/61.3 → 1.3/1.3 → 1.3/1.3 | 1.092 → 0.002 → 0.002 | 56.09% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 34/57 → 0/0 → 0/0 |
| 6 | 15.0/15.0 → 3.2/3.2 → 3.2/3.2 | 1.211 → 0.134 → 0.134 | 75.00% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 44/45 → 0/0 → 0/0 |

### Tiny moves and cycle costs

Tiny and short-family cells show unexcepted/total. Short runs and station returns use the spike definitions. Fed air uses the share of fed motion in stretches with more than half their length below 5°.

| L | Tiny | Tiny mm | Short family | Fed air | Short-run s | Station-return s |
| ---: | --- | --- | --- | --- | --- | --- |
| 0 | 889/889 → 0/9 → 0/9 | 1294.77 → 118.28 → 118.28 | 134/134 → 0/6 → 0/6 | 24.97% → 1.40% → 1.40% | 13.12 → 0.93 → 0.93 | 10.47 → 0.00 → 0.00 |
| 1 | 940/940 → 0/9 → 0/9 | 1569.93 → 118.28 → 118.28 | 136/136 → 0/6 → 0/6 | 30.99% → 1.40% → 1.40% | 12.76 → 0.93 → 0.93 | 12.57 → 0.00 → 0.00 |
| 2 | 701/701 → 0/6 → 0/6 | 1959.47 → 54.72 → 54.72 | 84/84 → 0/0 → 0/0 | 67.81% → 3.75% → 3.75% | 15.03 → 0.66 → 0.66 | 5.87 → 0.00 → 0.00 |
| 3 | 696/696 → 0/3 → 0/3 | 1604.00 → 54.74 → 54.74 | 37/37 → 0/0 → 0/0 | 49.10% → 0.00% → 0.00% | 8.83 → 0.00 → 0.00 | 6.64 → 0.00 → 0.00 |
| 4 | 803/803 → 0/3 → 0/3 | 2066.34 → 54.74 → 54.74 | 62/62 → 0/0 → 0/0 | 53.53% → 0.00% → 0.00% | 10.75 → 0.00 → 0.00 | 9.07 → 0.00 → 0.00 |
| 5 | 430/430 → 0/0 → 0/0 | 1604.07 → 0.00 → 0.00 | 30/30 → 0/0 → 0/0 | 74.74% → 0.00% → 0.00% | 8.55 → 0.00 → 0.00 | 4.30 → 0.00 → 0.00 |
| 6 | 413/413 → 0/4 → 0/4 | 869.82 → 66.61 → 66.61 | 26/26 → 0/1 → 0/1 | 43.24% → 0.00% → 0.00% | 7.10 → 0.00 → 0.00 | 7.80 → 0.00 → 0.00 |
| **Total** | — | — | — | — | 76.15 → 2.53 → 2.53 | 56.73 → 0.00 → 0.00 |

### Gate misses by level

Legacy lists show run 11 → run 12 against the kernel. Orderliness and tiny lists include the kernel. The verification column checks the run 12 path. The separate timing table exposes repeat-sensitive results.

| L | Legacy | Orderliness | Tiny moves and fed air | Spike chord verification |
| ---: | --- | --- | --- | --- |
| 0 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 1 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 2 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, early region switches, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 3 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 4 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 5 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 6 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |

The shortest unexcepted motion witness and the longest fed-air witness per diagnostic locate the affected chords in the path JSON.

| L | Diagnostic | Length mm | Chart point | Chords |
| ---: | --- | --- | --- | --- |
| 0 | Fed air | 10.8385 | (-1.822, 42.017) | 6020–6046 |
| 1 | Fed air | 10.8385 | (-1.822, 42.017) | 6020–6046 |
| 2 | Fed air | 10.5168 | (-2.160, 42.017) | 3239–3265 |

### Plan-time repeats and solver work

Repeats 1, 2, 3. Candidate-level legacy timing uses the run that yielded the reported path. The min column diagnoses repeat sensitivity. The planner stage time and chord-check count show run 11 → run 12.

| L | Kernel ms | Run 12 readings ms | Min ms | Min vs kernel | Fields ms | Chord checks |
| ---: | --- | --- | --- | --- | --- | --- |
| 0 | 417.75 | 295.47, 322.52, 808.12 | 295.47 | Pass | 44.12 → 49.32 | 6674 → 6674 |
| 1 | 467.56 | 277.69, 365.37, 1291.65 | 277.69 | Pass | 37.01 → 37.97 | 6674 → 6674 |
| 2 | 535.37 | 187.70, 366.93, 709.05 | 187.70 | Pass | 31.64 → 36.97 | 3634 → 3634 |
| 3 | 446.82 | 131.35, 275.22, 457.29 | 131.35 | Pass | 25.05 → 16.47 | 3220 → 3220 |
| 4 | 548.94 | 267.29, 236.20, 681.08 | 236.20 | Pass | 35.11 → 23.81 | 3220 → 3220 |
| 5 | 515.89 | 97.83, 179.98, 259.14 | 97.83 | Pass | 17.68 → 17.96 | 1470 → 1470 |
| 6 | 329.74 | 223.77, 292.01, 501.13 | 223.77 | Pass | 16.19 → 20.41 | 5013 → 5083 |

### Planner regions and field trials

Region numbers index positive rings in the dumped legal centre domain. A form that reaches the wall may still roll back when the planner's pocket residue check fails. Failed trials show their last admissible phase and work before rollback. Direct wall contours skip the grid.

| L | Region | First chart vertex | Retained method | Boundary | Field nodes | Solve ms | Sub-pitch neck mm and chart point | Last phase | Rungs/passes/wall branches | Complete |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0 | (-9.000, 0.000) | vector wall offsets | — | — | — | — | — | — | — |
| 1 | 0 | (-9.000, 0.000) | vector wall offsets | — | — | — | — | — | — | — |
| 2 | 0 | (-9.000, 0.000) | vector wall offsets | — | — | — | — | — | — | — |
| 3 | 0 | (-9.000, 0.000) | vector wall offsets | — | — | — | — | — | — | — |
| 4 | 0 | (-9.000, 0.000) | vector wall offsets | — | — | — | — | — | — | — |
| 5 | 0 | (-9.000, 0.000) | vector wall offsets | — | — | — | — | — | — | — |
| 6 | 0 | (-9.000, 0.000) | vector wall offsets | — | — | — | — | — | — | — |

Selected planner notices give the geometric location and reasons for choosing a fallback.

| L | Chart point | Decision | Reason |
| ---: | --- | --- | --- |
| 0 | (126.944, 92.437) | wall distance exact band | vector parallel sets evaluate the single exterior wall-distance family |
| 1 | (126.944, 92.437) | wall distance exact band | vector parallel sets evaluate the single exterior wall-distance family |
| 2 | (115.690, 92.658) | wall distance exact band | vector parallel sets evaluate the single exterior wall-distance family |
| 3 | (124.772, 92.725) | wall distance exact band | vector parallel sets evaluate the single exterior wall-distance family |
| 4 | (124.772, 92.724) | wall distance exact band | vector parallel sets evaluate the single exterior wall-distance family |
| 5 | (132.079, 84.115) | wall distance exact band | vector parallel sets evaluate the single exterior wall-distance family |
| 6 | (119.272, 90.608) | wall distance exact band | vector parallel sets evaluate the single exterior wall-distance family |

### Largest planner residue patch per level

These patch estimates use the planning grid. The legacy table uses the independent replay grid.

| L | Patches | Largest mm² | Chart point | Reason |
| ---: | --- | --- | --- | --- |
| 0 | 3 | 12.14 | (4.641, 41.953) | the checked passes did not sweep this reachable stock |
| 1 | 3 | 12.14 | (4.641, 41.953) | the checked passes did not sweep this reachable stock |
| 2 | 1 | 12.14 | (4.641, 41.953) | the checked passes did not sweep this reachable stock |
| 3 | 2 | 0.01 | (4.547, 80.297) | the checked passes did not sweep this reachable stock |
| 4 | 2 | 0.01 | (4.547, 80.297) | the checked passes did not sweep this reachable stock |
| 6 | 4 | 0.01 | (119.672, 80.109) | the checked passes did not sweep this reachable stock |

## Manifold

Lateral aim 45.57°. Kernel release, 1 thread. Spike release, 1 thread.
Machinist views [L0](manifold/machinist-level-0.png) · [L1](manifold/machinist-level-1.png) · [L2](manifold/machinist-level-2.png) · [L3](manifold/machinist-level-3.png) · [L4](manifold/machinist-level-4.png) · [L5](manifold/machinist-level-5.png) · [L6](manifold/machinist-level-6.png) · [L7](manifold/machinist-level-7.png) · [L8](manifold/machinist-level-8.png) · [L9](manifold/machinist-level-9.png) · [L10](manifold/machinist-level-10.png) · [L11](manifold/machinist-level-11.png).

Before and after pairs [L2](manifold/manifold-level-2-before-after.png) · [L3](manifold/manifold-level-3-before-after.png) · [L5](manifold/manifold-level-5-before-after.png) · [L6](manifold/manifold-level-6-before-after.png) · [L8](manifold/manifold-level-8-before-after.png). [Full replay metrics](manifold/metrics.json).

### Legacy metrics

Entry seconds sum the incoming Ramp and Plunge chords under the same three-dimensional junction-deviation model as the spike cycle estimate. CycleSplit totals below use the posted speeds.

| L | Reversals | Short passes | Cycle s | Entry s | Reachable mm² | Enclosed mm² | Total mm² | Lateral p95 ° | Reported plan ms | Lifts |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 49 → 6 → 6 | 865 → 46 → 46 | 191.36 → 145.71 → 145.71 | 5.36 → 22.33 → 22.33 | 40.29 → 277.88 → 277.88 | 36.36 → 57.59 → 57.59 | 118.21 → 357.52 → 357.52 | 43.5 → 43.5 → 43.5 | 507.95 → 1752.74 → 4102.28 | 91 → 56 → 56 |
| 1 | 20 → 1 → 1 | 428 → 18 → 18 | 127.74 → 61.22 → 61.22 | 3.41 → 4.04 → 4.04 | 2.55 → 5.92 → 5.92 | 0.00 → 0.00 → 0.00 | 18.41 → 27.62 → 27.62 | 44.5 → 31.5 → 31.5 | 615.22 → 353.55 → 762.03 | 52 → 3 → 3 |
| 2 | 112 → 101 → 101 | 950 → 121 → 121 | 188.64 → 134.50 → 134.50 | 12.42 → 41.30 → 41.30 | 184.54 → 260.71 → 260.71 | 184.54 → 260.71 → 260.71 | 265.27 → 347.41 → 347.41 | 43.5 → 39.0 → 39.0 | 613.84 → 2295.58 → 5625.31 | 58 → 130 → 130 |
| 3 | 116 → 107 → 107 | 888 → 136 → 136 | 194.09 → 162.39 → 162.39 | 17.58 → 60.37 → 60.37 | 190.70 → 222.25 → 222.25 | 190.70 → 222.25 → 222.25 | 271.49 → 308.94 → 308.94 | 43.5 → 39.5 → 39.5 | 624.42 → 2374.75 → 4590.98 | 46 → 144 → 144 |
| 4 | 13 → 0 → 0 | 39 → 8 → 8 | 14.81 → 14.81 → 14.81 | 7.63 → 11.31 → 11.31 | 22.93 → 26.45 → 26.45 | 22.93 → 26.45 → 26.45 | 49.27 → 52.21 → 52.21 | 38.0 → 38.5 → 38.5 | 94.61 → 22.15 → 50.91 | 0 → 10 → 10 |
| 5 | 105 → 101 → 101 | 869 → 115 → 115 | 192.60 → 158.06 → 158.06 | 14.35 → 60.57 → 60.57 | 154.79 → 216.76 → 216.76 | 154.79 → 216.76 → 216.76 | 209.24 → 277.44 → 277.44 | 43.5 → 39.0 → 39.0 | 568.48 → 2116.19 → 4674.77 | 44 → 121 → 121 |
| 6 | 91 → 99 → 99 | 887 → 127 → 122 | 190.53 → 185.44 → 175.16 | 17.37 → 79.29 → 79.29 | 188.29 → 190.03 → 190.03 | 188.29 → 190.03 → 190.03 | 242.89 → 250.71 → 250.71 | 43.5 → 39.0 → 43.5 | 552.07 → 2281.70 → 6256.75 | 32 → 133 → 133 |
| 7 | 83 → 97 → 97 | 733 → 115 → 115 | 150.98 → 164.80 → 164.80 | 18.88 → 81.01 → 81.01 | 170.37 → 217.41 → 217.41 | 170.37 → 217.41 → 217.41 | 211.15 → 262.10 → 262.10 | 40.5 → 40.5 → 40.5 | 632.80 → 2010.40 → 5764.67 | 17 → 124 → 124 |
| 8 | 0 → 0 → 0 | 0 → 1 → 0 | 9.75 → 9.39 → 8.39 | 0.00 → 0.52 → 0.52 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 15.96 → 15.91 → 15.93 | 43.5 → 43.5 → 43.5 | 29.33 → 21.60 → 66.38 | 0 → 0 → 0 |
| 9 | 0 → 0 → 0 | 0 → 1 → 0 | 8.68 → 9.49 → 8.50 | 0.00 → 0.61 → 0.61 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 15.96 → 15.91 → 15.93 | 43.5 → 43.5 → 43.5 | 28.66 → 20.28 → 54.89 | 0 → 0 → 0 |
| 10 | 0 → 0 → 0 | 0 → 1 → 0 | 8.79 → 9.60 → 8.60 | 0.00 → 0.69 → 0.69 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 15.96 → 15.91 → 15.93 | 43.5 → 43.5 → 43.5 | 31.08 → 22.09 → 27.02 | 0 → 0 → 0 |
| 11 | 0 → 0 → 0 | 0 → 1 → 0 | 9.73 → 9.87 → 8.88 | 0.00 → 0.91 → 0.91 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 15.96 → 15.91 → 15.93 | 43.5 → 43.5 → 43.5 | 31.12 → 20.33 → 20.01 | 0 → 0 → 0 |
| **Total** | 589 → 512 → 512 | 5659 → 690 → 681 | 1287.69 → 1065.29 → 1051.04 | 96.99 → 362.96 → 362.96 | 954.45 → 1417.40 → 1417.40 | 947.97 → 1191.19 → 1191.19 | 1449.78 → 1947.58 → 1947.65 | 43.5 → 43.5 → 43.5 | 4372.34 → 13291.37 → 31996.00 | 340 → 721 → 721 |

### Orderliness

Event cells show unexcepted/total. Family cells show family count/region count. Crossing cells show loaded/geometric crossings.

| L | Neighbour p95 directed/axial ° | Spacing CV | Adjacency | Early switches | Families/regions | Non-tangent leads | Lead radius misses | Heading jumps >30° | Crossings |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 58.4/53.8 → 11.3/9.4 → 11.3/9.4 | 1.220 → 2.759 → 2.759 | 81.92% → 55.75% → 55.75% | 0/0 → 0/0 → 0/0 | 7/3 → 7/3 → 7/3 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 27/27 → 1/1 → 1/1 | 260/351 → 0/0 → 0/0 |
| 1 | 60.0/60.0 → 1.0/1.0 → 1.0/1.0 | 1.404 → 1.361 → 1.361 | 75.89% → 45.00% → 45.00% | 11/11 → 0/0 → 0/0 | 7/3 → 2/2 → 2/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 8/8 → 0/0 → 0/0 | 80/127 → 0/0 → 0/0 |
| 2 | 61.2/59.9 → 16.6/14.2 → 16.6/14.2 | 1.450 → 2.714 → 2.714 | 87.74% → 81.44% → 81.44% | 0/0 → 0/0 → 0/0 | 11/4 → 9/4 → 9/4 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 53/53 → 4/4 → 4/4 | 478/568 → 0/0 → 0/0 |
| 3 | 59.1/56.9 → 17.7/14.6 → 17.7/14.6 | 1.450 → 2.568 → 2.568 | 87.73% → 80.00% → 80.00% | 0/0 → 0/0 → 0/0 | 11/4 → 10/4 → 10/4 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 63/63 → 10/10 → 10/10 | 535/584 → 0/0 → 0/0 |
| 4 | 180.0/82.9 → 180.0/20.1 → 180.0/20.1 | 1.219 → 1.717 → 1.717 | 72.50% → 88.89% → 88.89% | 0/0 → 0/0 → 0/0 | 2/1 → 3/1 → 3/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 17/18 → 0/0 → 0/0 |
| 5 | 52.3/50.9 → 14.4/14.4 → 14.4/14.4 | 1.542 → 2.562 → 2.562 | 88.58% → 81.25% → 81.25% | 0/0 → 0/0 → 0/0 | 8/3 → 7/3 → 7/3 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 44/44 → 11/11 → 11/11 | 458/533 → 0/0 → 0/0 |
| 6 | 52.5/52.1 → 13.9/13.9 → 17.8/17.8 | 1.450 → 2.601 → 2.601 | 87.86% → 75.58% → 76.51% | 0/0 → 0/0 → 0/0 | 8/3 → 7/3 → 7/3 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 41/41 → 15/15 → 15/15 | 366/408 → 0/0 → 0/0 |
| 7 | 58.3/58.2 → 19.3/19.3 → 19.3/19.3 | 1.338 → 2.752 → 2.752 | 92.92% → 81.88% → 81.88% | 0/0 → 0/0 → 0/0 | 6/2 → 6/2 → 6/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 34/34 → 8/8 → 8/8 | 469/514 → 0/0 → 0/0 |
| 8 | —/— → 58.6/58.6 → —/— | — → 0.733 → — | — → 100.00% → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 9 | —/— → 58.6/58.6 → —/— | — → 0.733 → — | — → 100.00% → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 10 | —/— → 58.6/58.6 → —/— | — → 0.733 → — | — → 100.00% → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 11 | —/— → 58.6/58.6 → —/— | — → 0.733 → — | — → 100.00% → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |

### Tiny moves and cycle costs

Tiny and short-family cells show unexcepted/total. Short runs and station returns use the spike definitions. Fed air uses the share of fed motion in stretches with more than half their length below 5°.

| L | Tiny | Tiny mm | Short family | Fed air | Short-run s | Station-return s |
| ---: | --- | --- | --- | --- | --- | --- |
| 0 | 1783/1783 → 51/66 → 51/66 | 3920.11 → 798.77 → 798.77 | 238/238 → 26/26 → 26/26 | 45.38% → 0.96% → 0.96% | 32.33 → 4.44 → 4.44 | 28.94 → 0.00 → 0.00 |
| 1 | 864/864 → 11/11 → 11/11 | 1796.72 → 113.42 → 113.42 | 90/90 → 14/14 → 14/14 | 83.90% → 2.45% → 2.45% | 13.93 → 2.65 → 2.65 | 13.27 → 0.00 → 0.00 |
| 2 | 2008/2008 → 119/140 → 119/140 | 4774.93 → 1119.80 → 1119.80 | 145/145 → 1/9 → 1/9 | 55.13% → 0.82% → 0.82% | 48.43 → 5.47 → 5.47 | 28.34 → 0.00 → 0.00 |
| 3 | 1898/1898 → 135/160 → 135/160 | 4856.10 → 1175.57 → 1175.57 | 125/125 → 1/11 → 1/11 | 56.25% → 1.15% → 1.15% | 46.84 → 7.16 → 7.16 | 28.69 → 0.00 → 0.00 |
| 4 | 87/87 → 0/15 → 0/15 | 291.12 → 68.21 → 68.21 | 14/14 → 0/0 → 0/0 | 76.03% → 3.44% → 3.44% | 1.08 → 0.23 → 0.23 | 2.11 → 0.00 → 0.00 |
| 5 | 1845/1845 → 132/134 → 132/134 | 4613.44 → 1081.50 → 1081.50 | 111/111 → 1/7 → 1/7 | 54.27% → 1.25% → 1.25% | 48.58 → 5.89 → 5.89 | 28.83 → 0.00 → 0.00 |
| 6 | 1888/1888 → 145/151 → 141/147 | 4558.21 → 1130.93 → 1111.23 | 109/109 → 1/7 → 0/6 | 55.36% → 1.15% → 0.53% | 47.75 → 7.22 → 6.90 | 30.03 → 0.00 → 0.00 |
| 7 | 1578/1578 → 121/133 → 121/133 | 4081.39 → 1057.68 → 1057.68 | 84/84 → 1/13 → 1/13 | 57.29% → 0.66% → 0.66% | 43.44 → 18.32 → 18.32 | 24.25 → 0.00 → 0.00 |
| 8 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 1/1 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.18 → 0.00 | 0.00 → 0.00 → 0.00 |
| 9 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 1/1 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.18 → 0.00 | 0.00 → 0.00 → 0.00 |
| 10 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 1/1 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.18 → 0.00 | 0.00 → 0.00 → 0.00 |
| 11 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 1/1 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.18 → 0.00 | 0.00 → 0.00 → 0.00 |
| **Total** | — | — | — | — | 282.36 → 52.09 → 51.04 | 184.44 → 0.00 → 0.00 |

### Gate misses by level

Legacy lists show run 11 → run 12 against the kernel. Orderliness and tiny lists include the kernel. The verification column checks the run 12 path. The separate timing table exposes repeat-sensitive results.

| L | Legacy | Orderliness | Tiny moves and fed air | Spike chord verification |
| ---: | --- | --- | --- | --- |
| 0 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 1 | reversals, reachable residue, total residue, lateral p95 → reversals, reachable residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, early region switches, cut heading jumps, cut crossings → spacing uniformity, order monotonicity → spacing uniformity, order monotonicity | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 2 | reversals, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 3 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 4 | cycle, reachable residue, pocket residue, total residue, lateral p95 → cycle, reachable residue, pocket residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut crossings → neighbour parallelism, spacing uniformity, order monotonicity → neighbour parallelism, spacing uniformity, order monotonicity | tiny moves, short family passes, fed air → — → — | Pass |
| 5 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 6 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves | Pass |
| 7 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 8 | short passes, cycle → cycle, plan time | — → neighbour parallelism, spacing uniformity → — | — → short family passes → — | Pass |
| 9 | short passes, cycle → cycle, plan time | — → neighbour parallelism, spacing uniformity → — | — → short family passes → — | Pass |
| 10 | short passes, cycle → cycle | — → neighbour parallelism, spacing uniformity → — | — → short family passes → — | Pass |
| 11 | short passes, cycle → cycle | — → neighbour parallelism, spacing uniformity → — | — → short family passes → — | Pass |

The shortest unexcepted motion witness and the longest fed-air witness per diagnostic locate the affected chords in the path JSON.

| L | Diagnostic | Length mm | Chart point | Chords |
| ---: | --- | --- | --- | --- |
| 0 | Tiny move | 0.6777 | (23.994, 50.590) | 5022–5023 |
| 0 | Short family pass | 1.5147 | (-4.355, 62.366) | 10498–10499 |
| 0 | Fed air | 9.7363 | (-4.818, 75.747) | 6654–6679 |
| 0 | Heading jump | 0.4225 | (23.494, 50.656) | 5024–5024 |
| 1 | Tiny move | 3.0931 | (40.724, 33.279) | 671–675 |
| 1 | Short family pass | 2.2473 | (104.408, 77.544) | 2183–2188 |
| 1 | Fed air | 18.8552 | (31.392, 37.416) | 321–366 |
| 2 | Tiny move | 0.1476 | (50.503, 48.618) | 5178–5178 |
| 2 | Short family pass | 0.3746 | (107.916, -4.329) | 5388–5388 |
| 2 | Fed air | 6.5846 | (110.090, -2.090) | 5371–5388 |
| 2 | Heading jump | 0.1250 | (51.654, 47.658) | 5018–5018 |
| 3 | Tiny move | 0.1241 | (33.337, 25.507) | 2684–2684 |
| 3 | Short family pass | 0.3746 | (107.916, -4.329) | 6009–6009 |
| 3 | Fed air | 6.5846 | (110.090, -2.090) | 5992–6009 |
| 3 | Heading jump | 0.1254 | (32.107, 26.575) | 2565–2565 |
| 4 | Fed air | 1.0226 | (84.904, 44.643) | 161–165 |
| 5 | Tiny move | 0.1239 | (33.161, 25.641) | 2769–2769 |
| 5 | Short family pass | 0.3746 | (107.916, -4.329) | 6747–6747 |
| 5 | Fed air | 7.3337 | (-2.313, -5.805) | 5981–6000 |
| 5 | Heading jump | 0.0666 | (51.812, 47.484) | 5822–5822 |
| 6 | Tiny move | 0.0967 | (50.184, 48.825) | 6463–6463 |
| 6 | Fed air | 3.2167 | (31.423, 26.738) | 2976–2995 |
| 6 | Heading jump | 0.0947 | (50.139, 48.843) | 6463–6463 |
| 7 | Tiny move | 0.6471 | (27.568, 38.682) | 2187–2188 |
| 7 | Short family pass | 2.2559 | (61.648, 23.351) | 6521–6525 |
| 7 | Fed air | 3.2325 | (30.573, 27.669) | 2905–2928 |
| 7 | Heading jump | 0.1335 | (32.544, 26.153) | 3000–3000 |

### Plan-time repeats and solver work

Repeats 1, 2, 3. Candidate-level legacy timing uses the run that yielded the reported path. The min column diagnoses repeat sensitivity. The planner stage time and chord-check count show run 11 → run 12.

| L | Kernel ms | Run 12 readings ms | Min ms | Min vs kernel | Fields ms | Chord checks |
| ---: | --- | --- | --- | --- | --- | --- |
| 0 | 507.95 | 4102.28, 8324.65, 9619.94 | 4102.28 | Miss | 99.78 → 212.75 | 208111 → 241824 |
| 1 | 615.22 | 762.03, 1026.40, 1239.14 | 762.03 | Miss | 67.43 → 103.60 | 24268 → 21212 |
| 2 | 613.84 | 5625.31, 16155.14, 8146.29 | 5625.31 | Miss | 107.60 → 357.92 | 438874 → 450189 |
| 3 | 624.42 | 4590.98, 11059.09, 8970.52 | 4590.98 | Miss | 103.46 → 263.39 | 456465 → 467789 |
| 4 | 94.61 | 50.91, 37.48, 77.98 | 37.48 | Pass | 3.57 → 4.55 | 2402 → 2402 |
| 5 | 568.48 | 4674.77, 4350.45, 7359.69 | 4350.45 | Miss | 99.37 → 322.97 | 394102 → 405103 |
| 6 | 552.07 | 6256.75, 5611.69, 6090.84 | 5611.69 | Miss | 101.81 → 177.33 | 434428 → 440305 |
| 7 | 632.80 | 5764.67, 6896.14, 6523.60 | 5764.67 | Miss | 67.23 → 175.91 | 425680 → 437818 |
| 8 | 29.33 | 66.38, 98.30, 75.71 | 66.38 | Miss | 10.16 → 5.98 | 153 → 85 |
| 9 | 28.66 | 54.89, 65.35, 43.20 | 43.20 | Miss | 8.83 → 10.01 | 153 → 85 |
| 10 | 31.08 | 27.02, 100.35, 54.44 | 27.02 | Pass | 10.56 → 8.63 | 153 → 85 |
| 11 | 31.12 | 20.01, 79.49, 26.51 | 20.01 | Pass | 9.15 → 6.07 | 153 → 85 |

### Planner regions and field trials

Region numbers index positive rings in the dumped legal centre domain. A form that reaches the wall may still roll back when the planner's pocket residue check fails. Failed trials show their last admissible phase and work before rollback. Direct wall contours skip the grid.

| L | Region | First chart vertex | Retained method | Boundary | Field nodes | Solve ms | Sub-pitch neck mm and chart point | Last phase | Rungs/passes/wall branches | Complete |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 168 × 128 | 2.676 | — | 0.86676331 | 9/20/0 | No |
| 0 | 2 | (20.341, 23.341) | wall distance with entry or residue fallback if recorded | Closed | 63 × 42 | 1.374 | — | 0.96817819 | 30/32/0 | No |
| 0 | 3 | (83.841, 28.341) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 1 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 168 × 128 | 1.420 | — | 0.80264160 | 8/12/0 | No |
| 1 | 2 | (20.341, 23.341) | wall distance with entry or residue fallback if recorded | Closed | 63 × 42 | 0.496 | — | 0.00000000 | 0/0/0 | No |
| 2 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 168 × 128 | 0.927 | — | 1.00000000 | 3/6/1 | No |
| 2 | 2 | (20.341, 23.341) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.150 | — | 0.83976791 | 11/13/0 | No |
| 2 | 3 | (46.362, 50.659) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.159 | — | 0.90820079 | 20/24/0 | No |
| 2 | 4 | (83.841, 28.341) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 3 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 168 × 128 | 0.842 | — | 1.00000000 | 3/6/1 | No |
| 3 | 2 | (20.341, 23.341) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.143 | — | 0.83976791 | 11/13/0 | No |
| 3 | 3 | (46.362, 50.659) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.144 | — | 0.90820079 | 20/24/0 | No |
| 3 | 4 | (83.841, 28.341) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 4 | 0 | (83.841, 28.341) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 5 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 168 × 128 | 0.879 | — | 1.00000000 | 3/6/1 | No |
| 5 | 2 | (20.341, 23.341) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.158 | — | 0.85501694 | 11/14/0 | No |
| 5 | 3 | (46.362, 50.659) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.154 | — | 0.90820079 | 20/24/0 | No |
| 6 | 0 | (-9.000, 0.000) | laplace | Open | 168 × 128 | 0.862 | — | 1.00000000 | 1/1/1 | Yes |
| 6 | 2 | (20.341, 23.341) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.149 | — | 0.85501694 | 11/14/0 | No |
| 6 | 3 | (46.362, 50.659) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.150 | — | 0.90820079 | 20/24/0 | No |
| 7 | 0 | (20.341, 23.341) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.156 | — | 0.85501694 | 11/14/0 | No |
| 7 | 1 | (46.364, 23.341) | wall distance with entry or residue fallback if recorded | Closed | 29 × 42 | 0.458 | — | 0.90820079 | 20/24/0 | No |
| 8 | 0 | (-9.000, 0.000) | laplace | Open | Direct wall | 0.000 | — | 1.00000000 | 1/1/1 | Yes |
| 9 | 0 | (-9.000, 0.000) | laplace | Open | Direct wall | 0.000 | — | 1.00000000 | 1/1/1 | Yes |
| 10 | 0 | (-9.000, 0.000) | laplace | Open | Direct wall | 0.000 | — | 1.00000000 | 1/1/1 | Yes |
| 11 | 0 | (-9.000, 0.000) | laplace | Open | Direct wall | 0.000 | — | 1.00000000 | 1/1/1 | Yes |

Selected planner notices give the geometric location and reasons for choosing a fallback.

| L | Chart point | Decision | Reason |
| ---: | --- | --- | --- |
| 0 | (60.400, 37.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 0 | (38.309, 37.000) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 0 | (84.447, 28.948) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 0 | (108.326, 0.540) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 0 | (109.716, 70.902) | wall distance residue fallback | a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder |
| 1 | (37.356, 37.000) | solved field blocked | no admissible cutting rung in the deterministic level-selection bracket |
| 1 | (38.915, 37.000) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 1 | (106.126, 69.459) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 2 | (29.867, 28.965) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 2 | (28.031, 28.965) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 2 | (63.634, 45.035) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 2 | (62.167, 45.035) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 2 | (84.447, 28.947) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 2 | (107.967, 74.220) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 3 | (29.867, 28.965) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 3 | (28.031, 28.965) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 3 | (63.634, 45.035) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 3 | (62.167, 45.035) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 3 | (84.447, 28.947) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 3 | (107.967, 74.220) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 4 | (84.447, 28.947) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 5 | (29.918, 28.965) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 5 | (28.029, 28.965) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 5 | (63.634, 45.035) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 5 | (62.167, 45.035) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 5 | (103.304, -4.231) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 6 | (29.918, 28.965) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 6 | (28.028, 28.965) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 6 | (63.634, 45.035) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 6 | (62.167, 45.035) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 6 | (1.999, 78.366) | solved field wall | fitted contour passed live-stock chord replay |
| 7 | (29.918, 28.965) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 7 | (28.034, 28.965) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 7 | (63.634, 45.035) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 7 | (62.167, 45.035) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 8 | (1.998, -4.361) | solved field wall | the terminal Laplace contour needed no intermediate field rungs |
| 9 | (1.998, -4.361) | solved field wall | the terminal Laplace contour needed no intermediate field rungs |
| 10 | (1.998, -4.361) | solved field wall | the terminal Laplace contour needed no intermediate field rungs |
| 11 | (1.998, -4.361) | solved field wall | the terminal Laplace contour needed no intermediate field rungs |

### Largest planner residue patch per level

These patch estimates use the planning grid. The legacy table uses the independent replay grid.

| L | Patches | Largest mm² | Chart point | Reason |
| ---: | --- | --- | --- | --- |
| 0 | 13 | 222.28 | (51.797, 66.047) | candidate crosses a committed cut outside a swept-clear link |
| 1 | 9 | 11.58 | (52.078, 64.359) | the checked passes did not sweep this reachable stock |
| 2 | 25 | 108.64 | (41.016, 22.453) | candidate crosses a committed cut outside a swept-clear link |
| 3 | 34 | 90.02 | (42.141, 22.359) | candidate crosses a committed cut outside a swept-clear link |
| 4 | 2 | 14.77 | (84.984, 22.922) | the checked passes did not sweep this reachable stock |
| 5 | 27 | 93.64 | (42.234, 22.359) | engagement above normal ceiling |
| 6 | 27 | 86.89 | (41.766, 22.359) | candidate crosses a committed cut outside a swept-clear link |
| 7 | 28 | 101.50 | (42.234, 51.609) | candidate crosses a committed cut outside a swept-clear link |
| 8 | 2 | 9.36 | (51.891, 1.641) | the checked passes did not sweep this reachable stock |
| 9 | 2 | 9.36 | (51.891, 1.641) | the checked passes did not sweep this reachable stock |
| 10 | 2 | 9.36 | (51.891, 1.641) | the checked passes did not sweep this reachable stock |
| 11 | 2 | 9.36 | (51.891, 1.641) | the checked passes did not sweep this reachable stock |

### Terminal pocket checks


| L | Centre tip | Reachable planning samples | Final rejected chord |
| ---: | --- | --- | --- |
| 2 | (37.657, 50.657) | 7822 | engagement deg at (31.792, 47.868) with 50.5000 against 50.1303 |
| 2 | (37.651, 23.343) | 7575 | committed cut crossings at (32.113, 25.252) with 1.0000 against 0.0000 |
| 2 | (46.374, 50.657) | 5071 | engagement deg at (50.442, 50.199) with 50.5000 against 50.1303 |
| 2 | (46.376, 23.343) | 5979 | committed cut crossings at (50.864, 24.006) with 1.0000 against 0.0000 |
| 3 | (37.657, 50.657) | 5568 | committed cut crossings at (33.493, 49.995) with 1.0000 against 0.0000 |
| 3 | (37.645, 23.343) | 5483 | committed cut crossings at (33.742, 24.951) with 1.0000 against 0.0000 |
| 3 | (46.374, 50.657) | 4867 | engagement deg at (50.180, 50.072) with 50.5000 against 50.1303 |
| 3 | (46.376, 23.343) | 6269 | committed cut crossings at (51.484, 23.900) with 1.0000 against 0.0000 |
| 5 | (37.649, 50.657) | 5643 | committed cut crossings at (33.410, 50.225) with 1.0000 against 0.0000 |
| 5 | (37.644, 23.343) | 5519 | engagement deg at (33.435, 24.223) with 50.5000 against 50.1303 |
| 5 | (46.374, 50.657) | 6474 | committed cut crossings at (50.925, 48.257) with 1.0000 against 0.0000 |
| 5 | (46.376, 23.343) | 6583 | committed cut crossings at (51.415, 23.760) with 1.0000 against 0.0000 |
| 6 | (37.644, 23.343) | 5738 | committed cut crossings at (33.703, 25.213) with 1.0000 against 0.0000 |
| 6 | (37.644, 50.657) | 6066 | committed cut crossings at (32.956, 50.231) with 1.0000 against 0.0000 |
| 6 | (46.375, 23.343) | 5710 | engagement deg at (50.641, 25.139) with 50.5000 against 50.1303 |
| 6 | (46.374, 50.657) | 4789 | engagement deg at (50.130, 50.064) with 50.5000 against 50.1303 |
| 7 | (37.644, 23.343) | 6060 | engagement deg at (32.967, 24.252) with 50.5000 against 50.1303 |
| 7 | (37.645, 50.657) | 6421 | committed cut crossings at (32.773, 50.167) with 1.0000 against 0.0000 |
| 7 | (46.376, 23.343) | 6304 | committed cut crossings at (51.073, 24.337) with 1.0000 against 0.0000 |
| 7 | (46.376, 50.657) | 6558 | committed cut crossings at (50.842, 48.388) with 1.0000 against 0.0000 |

## Mold

Lateral aim 45.57°. Kernel release, 1 thread. Spike release, 1 thread.
Machinist views [L0](mold/machinist-level-0.png) · [L1](mold/machinist-level-1.png) · [L2](mold/machinist-level-2.png) · [L3](mold/machinist-level-3.png) · [L4](mold/machinist-level-4.png) · [L5](mold/machinist-level-5.png) · [L6](mold/machinist-level-6.png) · [L7](mold/machinist-level-7.png) · [L8](mold/machinist-level-8.png) · [L9](mold/machinist-level-9.png) · [L10](mold/machinist-level-10.png) · [L11](mold/machinist-level-11.png) · [L12](mold/machinist-level-12.png) · [L13](mold/machinist-level-13.png) · [L14](mold/machinist-level-14.png) · [L15](mold/machinist-level-15.png) · [L16](mold/machinist-level-16.png) · [L17](mold/machinist-level-17.png).

Before and after pairs [L11](mold/mold-level-11-before-after.png) · [L12](mold/mold-level-12-before-after.png) · [L17](mold/mold-level-17-before-after.png). [Full replay metrics](mold/metrics.json).

### Legacy metrics

Entry seconds sum the incoming Ramp and Plunge chords under the same three-dimensional junction-deviation model as the spike cycle estimate. CycleSplit totals below use the posted speeds.

| L | Reversals | Short passes | Cycle s | Entry s | Reachable mm² | Enclosed mm² | Total mm² | Lateral p95 ° | Reported plan ms | Lifts |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 17 → 6 → 6 | 31 → 3 → 3 | 11.63 → 5.61 → 5.61 | 1.73 → 1.73 → 1.73 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 1.18 → 0.37 → 0.37 | 41.5 → 43.5 → 43.5 | 32.27 → 52.31 → 88.01 | 2 → 0 → 0 |
| 1 | 15 → 6 → 6 | 25 → 0 → 0 | 10.17 → 5.75 → 5.75 | 1.90 → 1.98 → 1.98 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 1.21 → 0.34 → 0.34 | 42.0 → 43.0 → 43.0 | 33.32 → 52.17 → 73.62 | 0 → 0 → 0 |
| 2 | 17 → 8 → 8 | 29 → 11 → 11 | 9.81 → 5.52 → 5.52 | 2.27 → 2.34 → 2.34 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.94 → 0.02 → 0.02 | 42.0 → 43.5 → 43.5 | 53.61 → 30.24 → 71.00 | 0 → 0 → 0 |
| 3 | 34 → 8 → 8 | 339 → 8 → 8 | 173.72 → 124.49 → 124.49 | 5.42 → 7.70 → 7.70 | 47.29 → 147.21 → 147.21 | 47.29 → 107.60 → 107.60 | 76.79 → 185.97 → 185.97 | 44.5 → 42.0 → 42.0 | 503.21 → 832.11 → 2993.30 | 104 → 10 → 10 |
| 4 | 17 → 9 → 9 | 24 → 0 → 0 | 8.90 → 4.88 → 4.88 | 2.65 → 2.70 → 2.70 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 1.49 → 0.54 → 0.54 | 42.0 → 42.5 → 42.5 | 36.94 → 33.63 → 106.88 | 0 → 0 → 0 |
| 5 | 12 → 7 → 7 | 44 → 0 → 0 | 8.52 → 4.25 → 4.25 | 2.65 → 2.69 → 2.69 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.97 → 0.38 → 0.38 | 43.5 → 42.5 → 42.5 | 65.78 → 31.42 → 98.01 | 0 → 0 → 0 |
| 6 | 0 → 0 → 0 | 14 → 1 → 1 | 87.25 → 12.02 → 12.02 | 0.00 → 0.17 → 0.17 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 45.0 → 42.5 → 42.5 | 228.36 → 65.87 → 216.86 | 25 → 0 → 0 |
| 7 | 6 → 9 → 9 | 59 → 0 → 0 | 8.04 → 4.78 → 4.78 | 2.92 → 2.95 → 2.95 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 1.51 → 0.33 → 0.33 | 44.5 → 39.5 → 39.5 | 61.71 → 34.12 → 70.03 | 0 → 0 → 0 |
| 8 | 13 → 4 → 4 | 237 → 0 → 0 | 14.62 → 4.13 → 4.13 | 3.27 → 3.30 → 3.30 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.47 → 0.44 → 0.44 | 44.0 → 40.5 → 40.5 | 138.70 → 21.11 → 86.65 | 0 → 0 → 0 |
| 9 | 13 → 7 → 7 | 153 → 0 → 0 | 11.04 → 4.14 → 4.14 | 3.21 → 3.25 → 3.25 | 0.01 → 0.00 → 0.00 | 0.01 → 0.00 → 0.00 | 0.55 → 0.54 → 0.54 | 42.5 → 40.0 → 40.0 | 99.68 → 13.71 → 61.78 | 0 → 0 → 0 |
| 10 | 11 → 4 → 4 | 57 → 0 → 0 | 6.56 → 4.02 → 4.02 | 3.54 → 3.57 → 3.57 | 0.01 → 0.00 → 0.00 | 0.01 → 0.00 → 0.00 | 0.69 → 0.22 → 0.22 | 43.5 → 39.0 → 39.0 | 101.14 → 9.34 → 43.28 | 0 → 0 → 0 |
| 11 | 39 → 0 → 0 | 759 → 19 → 19 | 218.20 → 346.94 → 346.94 | 15.10 → 30.01 → 30.01 | 170.89 → 419.48 → 419.48 | 27.63 → 33.16 → 33.16 | 203.84 → 463.68 → 463.68 | 45.0 → 37.5 → 37.5 | 988.08 → 1697.13 → 4811.08 | 109 → 67 → 67 |
| 12 | 29 → 0 → 0 | 527 → 9 → 9 | 180.37 → 282.31 → 282.31 | 0.00 → 8.77 → 8.77 | 122.62 → 184.90 → 184.90 | 0.00 → 0.00 → 0.00 | 193.46 → 255.74 → 255.74 | 44.5 → 37.5 → 37.5 | 3557.39 → 1394.74 → 3133.94 | 75 → 33 → 33 |
| 13 | 22 → 0 → 0 | 312 → 1 → 1 | 95.77 → 18.88 → 17.19 | 6.10 → 7.04 → 7.04 | 5.33 → 5.64 → 5.64 | 5.33 → 5.64 → 5.64 | 40.61 → 68.04 → 68.04 | 43.5 → 43.5 → 43.5 | 504.89 → 36.58 → 63.89 | 54 → 3 → 3 |
| 14 | 19 → 0 → 0 | 38 → 0 → 0 | 14.74 → 6.31 → 6.31 | 6.10 → 6.14 → 6.14 | 3.32 → 5.11 → 5.11 | 3.32 → 5.11 → 5.11 | 3.99 → 6.68 → 6.68 | 11.5 → 0.0 → 0.0 | 87.42 → 1.22 → 2.30 | 7 → 0 → 0 |
| 15 | 0 → 0 → 0 | 0 → 0 → 0 | 7.12 → 6.91 → 6.91 | 6.71 → 6.74 → 6.74 | 0.79 → 0.79 → 0.79 | 0.79 → 0.79 → 0.79 | 2.29 → 2.29 → 2.29 | 0.0 → 0.0 → 0.0 | 77.40 → 0.78 → 1.78 | 0 → 0 → 0 |
| 16 | 0 → 0 → 0 | 0 → 0 → 0 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 209.57 → 209.57 → 209.57 | 0.0 → 0.0 → 0.0 | — → 5.20 → 6.67 | 0 → 0 → 0 |
| 17 | 0 → 0 → 0 | 0 → 1 → 0 | 11.22 → 10.16 → 9.16 | 0.00 → 0.50 → 0.50 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 41.76 → 41.69 → 41.70 | 43.5 → 43.5 → 43.5 | 195.88 → 24.97 → 34.07 | 0 → 0 → 0 |
| **Total** | 264 → 68 → 68 | 2648 → 53 → 52 | 877.67 → 851.11 → 848.42 | 63.56 → 91.58 → 91.58 | 350.27 → 763.14 → 763.14 | 84.39 → 152.31 → 152.31 | 781.34 → 1236.84 → 1236.86 | 44.5 → 42.0 → 42.0 | 6943.03 → 4336.66 → 11963.15 | 376 → 113 → 113 |

### Orderliness

Event cells show unexcepted/total. Family cells show family count/region count. Crossing cells show loaded/geometric crossings.

| L | Neighbour p95 directed/axial ° | Spacing CV | Adjacency | Early switches | Families/regions | Non-tangent leads | Lead radius misses | Heading jumps >30° | Crossings |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 96.1/80.9 → 6.7/6.7 → 6.7/6.7 | 0.496 → 1.400 → 1.400 | 75.00% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 3/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 22/22 → 0/0 → 0/0 |
| 1 | 50.8/50.8 → 2.9/2.9 → 2.9/2.9 | 0.481 → 1.366 → 1.366 | 88.00% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 3/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 3/3 → 0/0 → 0/0 | 20/20 → 0/0 → 0/0 |
| 2 | 81.7/77.0 → 10.2/10.2 → 10.2/10.2 | 0.507 → 0.573 → 0.573 | 86.21% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 3/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 18/19 → 0/0 → 0/0 |
| 3 | 60.0/58.9 → 0.4/0.4 → 0.4/0.4 | 1.421 → 2.206 → 2.206 | 72.46% → 92.00% → 92.00% | 0/0 → 0/0 → 0/0 | 7/3 → 4/2 → 4/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 7/7 → 0/0 → 0/0 | 71/134 → 0/0 → 0/0 |
| 4 | 84.4/77.8 → 3.0/3.0 → 3.0/3.0 | 0.636 → 0.633 → 0.633 | 80.00% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 3/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 6/6 → 0/0 → 0/0 | 49/49 → 0/0 → 0/0 |
| 5 | 45.0/42.5 → 4.1/4.1 → 4.1/4.1 | 0.659 → 0.773 → 0.773 | 84.09% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 3/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 3/3 → 0/0 → 0/0 | 17/17 → 0/0 → 0/0 |
| 6 | 18.3/18.3 → 0.0/0.0 → 0.0/0.0 | 1.221 → 0.065 → 0.065 | 100.00% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 0/19 → 0/0 → 0/0 |
| 7 | 58.3/58.3 → 2.6/2.6 → 2.6/2.6 | 1.166 → 1.524 → 1.524 | 94.83% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 3/3 → 0/0 → 0/0 | 10/10 → 0/0 → 0/0 |
| 8 | 49.1/49.1 → 5.8/5.8 → 5.8/5.8 | 1.790 → 1.551 → 1.551 | 97.03% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 88/90 → 0/0 → 0/0 |
| 9 | 60.0/60.0 → 3.3/3.3 → 3.3/3.3 | 1.420 → 1.429 → 1.429 | 97.37% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 82/83 → 0/0 → 0/0 |
| 10 | 71.6/71.1 → 7.0/7.0 → 7.0/7.0 | 0.858 → 1.515 → 1.515 | 100.00% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 27/27 → 0/0 → 0/0 |
| 11 | 63.0/60.0 → 5.4/5.4 → 5.4/5.4 | 1.468 → 1.436 → 1.436 | 83.04% → 33.57% → 33.57% | 0/0 → 0/0 → 0/0 | 4/2 → 4/2 → 4/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 19/19 → 0/0 → 0/0 | 148/213 → 0/0 → 0/0 |
| 12 | 67.4/65.0 → 5.4/5.4 → 5.4/5.4 | 1.786 → 1.176 → 1.176 | 79.41% → 37.40% → 37.40% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 18/18 → 0/0 → 0/0 | 61/158 → 0/0 → 0/0 |
| 13 | 180.0/45.0 → 180.0/50.9 → 180.0/50.9 | 1.093 → 0.681 → 0.681 | 64.38% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 4/2 → 2/2 → 2/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 5/5 → 0/0 → 0/0 | 95/135 → 0/0 → 0/0 |
| 14 | 180.0/35.1 → —/— → —/— | 1.031 → — → — | 87.18% → — → — | 0/0 → 0/0 → 0/0 | 2/1 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 20/37 → 0/0 → 0/0 |
| 15 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 16 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 17 | —/— → 58.6/58.6 → —/— | — → 0.731 → — | — → 100.00% → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |

### Tiny moves and cycle costs

Tiny and short-family cells show unexcepted/total. Short runs and station returns use the spike definitions. Fed air uses the share of fed motion in stretches with more than half their length below 5°.

| L | Tiny | Tiny mm | Short family | Fed air | Short-run s | Station-return s |
| ---: | --- | --- | --- | --- | --- | --- |
| 0 | 55/55 → 0/0 → 0/0 | 225.43 → 0.00 → 0.00 | 5/5 → 1/1 → 1/1 | 35.32% → 0.00% → 0.00% | 0.95 → 0.38 → 0.38 | 0.14 → 0.00 → 0.00 |
| 1 | 38/38 → 0/0 → 0/0 | 187.93 → 0.00 → 0.00 | 5/5 → 0/0 → 0/0 | 32.84% → 0.00% → 0.00% | 0.98 → 0.00 → 0.00 | 0.17 → 0.00 → 0.00 |
| 2 | 45/45 → 0/0 → 0/0 | 179.21 → 0.00 → 0.00 | 7/7 → 0/0 → 0/0 | 35.12% → 0.00% → 0.00% | 1.04 → 0.27 → 0.27 | 0.55 → 0.00 → 0.00 |
| 3 | 714/714 → 13/13 → 13/13 | 2176.28 → 154.71 → 154.71 | 129/129 → 7/7 → 7/7 | 25.63% → 2.68% → 2.68% | 9.91 → 0.99 → 0.99 | 2.63 → 0.00 → 0.00 |
| 4 | 50/50 → 0/0 → 0/0 | 182.66 → 0.00 → 0.00 | 1/1 → 0/0 → 0/0 | 41.46% → 0.00% → 0.00% | 1.06 → 0.00 → 0.00 | 0.36 → 0.00 → 0.00 |
| 5 | 80/80 → 0/0 → 0/0 | 166.62 → 0.00 → 0.00 | 9/9 → 0/0 → 0/0 | 57.57% → 0.00% → 0.00% | 1.00 → 0.00 → 0.00 | 0.30 → 0.00 → 0.00 |
| 6 | 73/73 → 14/14 → 14/14 | 877.18 → 395.69 → 395.69 | 4/4 → 0/0 → 0/0 | 93.89% → 5.39% → 5.39% | 2.55 → 0.19 → 0.19 | 0.86 → 0.00 → 0.00 |
| 7 | 122/122 → 0/0 → 0/0 | 138.42 → 0.00 → 0.00 | 14/14 → 0/0 → 0/0 | 62.50% → 0.00% → 0.00% | 1.73 → 0.00 → 0.00 | 0.33 → 0.00 → 0.00 |
| 8 | 473/473 → 0/0 → 0/0 | 255.14 → 0.00 → 0.00 | 16/16 → 0/0 → 0/0 | 85.08% → 0.00% → 0.00% | 3.28 → 0.00 → 0.00 | 1.85 → 0.00 → 0.00 |
| 9 | 305/305 → 0/0 → 0/0 | 171.86 → 0.00 → 0.00 | 29/29 → 0/0 → 0/0 | 80.97% → 0.00% → 0.00% | 2.64 → 0.00 → 0.00 | 2.46 → 0.00 → 0.00 |
| 10 | 107/107 → 1/1 → 1/1 | 67.42 → 20.67 → 20.67 | 9/9 → 0/0 → 0/0 | 73.85% → 0.00% → 0.00% | 0.99 → 0.00 → 0.00 | 0.16 → 0.00 → 0.00 |
| 11 | 1563/1563 → 23/34 → 23/34 | 3197.19 → 372.38 → 372.38 | 170/170 → 15/17 → 15/17 | 35.69% → 1.00% → 1.00% | 26.94 → 1.68 → 1.68 | 22.74 → 0.00 → 0.00 |
| 12 | 1142/1142 → 10/10 → 10/10 | 3027.62 → 208.59 → 208.59 | 89/89 → 9/9 → 9/9 | 49.20% → 3.86% → 3.86% | 23.99 → 0.78 → 0.78 | 15.64 → 0.00 → 0.00 |
| 13 | 600/600 → 0/7 → 0/7 | 1104.44 → 55.95 → 55.95 | 104/104 → 1/1 → 1/1 | 55.33% → 0.00% → 0.00% | 9.43 → 0.32 → 0.11 | 7.33 → 0.00 → 0.00 |
| 14 | 100/100 → 5/5 → 5/5 | 184.87 → 28.08 → 28.08 | 2/2 → 0/0 → 0/0 | 60.79% → 0.00% → 0.00% | 1.33 → 0.00 → 0.00 | 2.71 → 0.00 → 0.00 |
| 15 | 6/6 → 6/6 → 6/6 | 28.03 → 28.03 → 28.03 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| 16 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| 17 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 1/1 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.21 → 0.00 | 0.00 → 0.00 → 0.00 |
| **Total** | — | — | — | — | 87.81 → 4.82 → 4.40 | 58.22 → 0.00 → 0.00 |

### Gate misses by level

Legacy lists show run 11 → run 12 against the kernel. Orderliness and tiny lists include the kernel. The verification column checks the run 12 path. The separate timing table exposes repeat-sensitive results.

| L | Legacy | Orderliness | Tiny moves and fed air | Spike chord verification |
| ---: | --- | --- | --- | --- |
| 0 | reversals, plan time → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → short family passes → short family passes | Pass |
| 1 | reversals, plan time → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 2 | reversals → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → neighbour parallelism, spacing uniformity → neighbour parallelism, spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 3 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, spacing uniformity → pattern count, spacing uniformity | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 4 | reversals → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 5 | reversals → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 6 | — → — | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps → — → — | tiny moves, short family passes, fed air → tiny moves, fed air → tiny moves, fed air | Pass |
| 7 | reversals, lateral p95 → reversals, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 8 | reversals, lateral p95 → reversals, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 9 | reversals, lateral p95 → reversals, lateral p95 | neighbour parallelism, spacing uniformity, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 10 | reversals, lateral p95 → reversals, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → tiny moves → tiny moves | Pass |
| 11 | cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity, order monotonicity → spacing uniformity, order monotonicity | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 12 | cycle, reachable residue, total residue, lateral p95 → cycle, reachable residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity, order monotonicity → spacing uniformity, order monotonicity | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 13 | reachable residue, pocket residue, total residue → reachable residue, pocket residue, total residue | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → neighbour parallelism, spacing uniformity → neighbour parallelism, spacing uniformity | tiny moves, short family passes, fed air → short family passes → short family passes | Pass |
| 14 | reachable residue, pocket residue, total residue, lateral p95 → reachable residue, pocket residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → tiny moves → tiny moves | Pass |
| 15 | cycle, lateral p95 → cycle, lateral p95 | — → — → — | tiny moves → tiny moves → tiny moves | Pass |
| 16 | lateral p95, plan time → lateral p95, plan time | — → — → — | — → — → — | Pass |
| 17 | short passes, cycle → cycle | — → neighbour parallelism, spacing uniformity → — | — → short family passes → — | Pass |

The shortest unexcepted motion witness and the longest fed-air witness per diagnostic locate the affected chords in the path JSON.

| L | Diagnostic | Length mm | Chart point | Chords |
| ---: | --- | --- | --- | --- |
| 0 | Short family pass | 2.2289 | (75.917, 52.185) | 733–738 |
| 3 | Tiny move | 0.0251 | (79.892, 20.000) | 25–25 |
| 3 | Short family pass | 0.7488 | (4.492, 83.894) | 2667–2668 |
| 3 | Fed air | 89.0532 | (-5.985, 40.652) | 532–769 |
| 6 | Tiny move | 17.6159 | (13.979, 41.024) | 2–48 |
| 6 | Fed air | 21.3156 | (33.853, 40.835) | 1113–1169 |
| 10 | Tiny move | 20.6673 | (80.955, 51.450) | 573–663 |
| 11 | Tiny move | 0.5885 | (81.886, 52.012) | 2484–2508 |
| 11 | Short family pass | 1.8627 | (-2.385, -5.499) | 2519–2523 |
| 11 | Fed air | 17.4390 | (116.390, 88.674) | 33684–33730 |
| 12 | Tiny move | 12.2458 | (-1.499, 85.166) | 36–68 |
| 12 | Short family pass | 0.3744 | (42.184, 81.962) | 12893–12893 |
| 12 | Fed air | 180.3716 | (5.676, 40.855) | 28528–29016 |
| 13 | Short family pass | 5.0324 | (116.524, -2.471) | 317–339 |
| 14 | Tiny move | 0.0143 | (94.007, 20.002) | 40–40 |
| 15 | Tiny move | 0.0035 | (94.002, 19.998) | 43–43 |

### Plan-time repeats and solver work

Repeats 1, 2, 3. Candidate-level legacy timing uses the run that yielded the reported path. The min column diagnoses repeat sensitivity. The planner stage time and chord-check count show run 11 → run 12.

| L | Kernel ms | Run 12 readings ms | Min ms | Min vs kernel | Fields ms | Chord checks |
| ---: | --- | --- | --- | --- | --- | --- |
| 0 | 32.27 | 88.01, 218.97, 129.35 | 88.01 | Miss | 4.82 → 10.84 | 4459 → 4612 |
| 1 | 33.32 | 73.62, 437.61, 85.24 | 73.62 | Miss | 4.50 → 8.12 | 4470 → 4476 |
| 2 | 53.61 | 71.00, 507.37, 101.92 | 71.00 | Miss | 4.65 → 7.78 | 2354 → 2649 |
| 3 | 503.21 | 2993.30, 5814.43, 3195.32 | 2993.30 | Miss | 103.70 → 264.41 | 59262 → 90552 |
| 4 | 36.94 | 106.88, 92.46, 46.32 | 46.32 | Miss | 3.63 → 5.18 | 2668 → 2540 |
| 5 | 65.78 | 98.01, 70.88, 83.39 | 70.88 | Miss | 2.95 → 6.59 | 2797 → 2669 |
| 6 | 228.36 | 216.86, 108.99, 138.45 | 108.99 | Pass | 23.30 → 34.54 | 1057 → 1057 |
| 7 | 61.71 | 70.03, 118.59, 49.82 | 49.82 | Pass | 2.26 → 4.30 | 3377 → 3249 |
| 8 | 138.70 | 86.65, 74.81, 57.56 | 57.56 | Pass | 2.01 → 5.18 | 1825 → 1697 |
| 9 | 99.68 | 61.78, 37.58, 86.10 | 37.58 | Pass | 1.77 → 4.53 | 1040 → 1287 |
| 10 | 101.14 | 43.28, 19.39, 61.79 | 19.39 | Pass | 1.30 → 19.06 | 797 → 1127 |
| 11 | 988.08 | 4811.08, 7336.06, 7457.14 | 4811.08 | Miss | 246.63 → 607.41 | 114612 → 135304 |
| 12 | 3557.39 | 3133.94, 9028.07, 4761.05 | 3133.94 | Pass | 209.32 → 386.62 | 96656 → 101035 |
| 13 | 504.89 | 63.89, 146.13, 112.14 | 63.89 | Pass | 15.78 → 10.22 | 1066 → 886 |
| 14 | 87.42 | 2.30, 4.16, 1.74 | 1.74 | Pass | 0.48 → 0.84 | 0 → 0 |
| 15 | 77.40 | 1.78, 1.85, 1.14 | 1.14 | Pass | 0.32 → 1.04 | 0 → 0 |
| 16 | — | 6.67, 14.71, 13.04 | 6.67 | Unavailable | 5.20 → 6.66 | 0 → 0 |
| 17 | 195.88 | 34.07, 127.37, 94.04 | 34.07 | Pass | 12.12 → 17.07 | 153 → 85 |

### Planner regions and field trials

Region numbers index positive rings in the dumped legal centre domain. A form that reaches the wall may still roll back when the planner's pocket residue check fails. Failed trials show their last admissible phase and work before rollback. Direct wall contours skip the grid.

| L | Region | First chart vertex | Retained method | Boundary | Field nodes | Solve ms | Sub-pitch neck mm and chart point | Last phase | Rungs/passes/wall branches | Complete |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0 | (75.914, 52.434) | wall distance with entry or residue fallback if recorded | Closed | 22 × 22 | 0.083 | — | 1.00000000 | 8/8/1 | No |
| 1 | 0 | (76.225, 52.182) | wall distance with entry or residue fallback if recorded | Closed | 21 × 21 | 0.042 | — | 1.00000000 | 6/6/1 | No |
| 2 | 0 | (76.589, 51.829) | wall distance with entry or residue fallback if recorded | Closed | 20 × 20 | 0.067 | — | 1.00000000 | 6/6/1 | No |
| 3 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 181 × 141 | 40.764 | — | 0.82627106 | 36/82/0 | No |
| 3 | 2 | (77.004, 51.962) | wall distance with entry or residue fallback if recorded | Closed | 19 × 19 | 0.033 | — | 1.00000000 | 5/5/1 | No |
| 3 | 3 | (78.645, 18.645) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 4 | 0 | (77.465, 51.961) | wall distance with entry or residue fallback if recorded | Closed | 18 × 18 | 0.028 | — | 0.12000000 | 1/1/0 | No |
| 5 | 0 | (77.972, 52.046) | wall distance with entry or residue fallback if recorded | Closed | 16 × 16 | 0.029 | — | 1.00000000 | 5/5/1 | No |
| 6 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 181 × 141 | 2.420 | — | 0.00000000 | 0/0/0 | No |
| 7 | 0 | (78.557, 51.771) | wall distance with entry or residue fallback if recorded | Closed | 15 × 15 | 0.020 | — | 1.00000000 | 5/5/1 | No |
| 8 | 0 | (79.197, 51.948) | wall distance with entry or residue fallback if recorded | Closed | 13 × 13 | 0.024 | — | 1.00000000 | 5/5/1 | No |
| 9 | 0 | (79.971, 52.118) | wall distance with entry or residue fallback if recorded | Closed | 11 × 11 | 0.022 | — | 1.00000000 | 5/5/1 | No |
| 10 | 0 | (80.810, 52.074) | wall distance with entry or residue fallback if recorded | Closed | 9 × 9 | 0.012 | — | 0.77250000 | 4/4/0 | No |
| 11 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 200 × 160 | 18.938 | 0.299502 at (50.520, 42.075) | 0.84211152 | 24/52/0 | No |
| 11 | 3 | (79.235, 19.235) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 11 | 4 | (81.866, 51.969) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 12 | 0 | (-9.000, 0.000) | wall distance with entry or residue fallback if recorded | Open | 181 × 141 | 16.781 | — | 0.84093590 | 21/28/0 | No |
| 13 | 0 | (-9.000, 0.000) | laplace | Open | 181 × 141 | 0.987 | — | 1.00000000 | 1/2/1 | Yes |
| 13 | 2 | (79.856, 19.859) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 14 | 0 | (79.911, 20.087) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 15 | 0 | (79.978, 19.981) | wall distance with entry or residue fallback if recorded | — | — | — | — | — | — | — |
| 17 | 0 | (-9.000, 0.000) | laplace | Open | Direct wall | 0.000 | — | 1.00000000 | 1/1/1 | Yes |

Selected planner notices give the geometric location and reasons for choosing a fallback.

| L | Chart point | Decision | Reason |
| ---: | --- | --- | --- |
| 0 | (88.063, 52.001) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 0 | (85.996, 52.001) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 1 | (87.723, 52.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 1 | (86.340, 52.000) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 2 | (87.355, 52.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 2 | (86.148, 52.000) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 3 | (79.892, 19.892) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 3 | (86.950, 52.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 3 | (85.947, 52.000) | wall distance entry fallback | the entry could not complete enough wall-distance fronts to cover the pocket |
| 3 | (54.795, 88.183) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 3 | (57.949, 89.826) | wall distance residue fallback | a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder |
| 4 | (85.082, 52.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 4 | (85.720, 52.000) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 5 | (85.964, 52.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 5 | (80.916, 48.150) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 6 | (-9.000, 0.000) | solved field blocked | no admissible cutting rung in the deterministic level-selection bracket |
| 7 | (85.386, 51.999) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 7 | (85.395, 51.999) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 8 | (84.734, 52.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 8 | (84.736, 52.000) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 9 | (83.985, 52.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 9 | (83.984, 52.000) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 10 | (83.007, 52.000) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 10 | (83.106, 52.000) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 11 | (79.939, 19.939) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 11 | (82.066, 52.000) | wall distance entry fallback | the wall-distance pocket left a resolved patch after its reused entry |
| 11 | (52.809, 87.292) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 11 | (57.355, 89.817) | wall distance residue fallback | a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder |
| 12 | (52.865, 87.119) | solved field region fallback | the incomplete solved region rolled back before starting the existing distance ladder |
| 12 | (53.608, 87.376) | wall distance residue fallback | a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder |
| 13 | (79.988, 19.991) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 13 | (112.000, -4.360) | solved field wall | fitted contour passed live-stock chord replay |
| 14 | (79.993, 20.005) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 15 | (79.998, 20.001) | wall distance entry fallback | reachable stock remained after the wall-distance pocket passes |
| 17 | (1.999, -4.360) | solved field wall | the terminal Laplace contour needed no intermediate field rungs |

### Largest planner residue patch per level

These patch estimates use the planning grid. The legacy table uses the independent replay grid.

| L | Patches | Largest mm² | Chart point | Reason |
| ---: | --- | --- | --- | --- |
| 2 | 1 | 0.01 | (80.859, 40.641) | the checked passes did not sweep this reachable stock |
| 3 | 11 | 102.45 | (86.953, 26.109) | the checked passes did not sweep this reachable stock |
| 4 | 5 | 0.01 | (91.266, 47.016) | the checked passes did not sweep this reachable stock |
| 5 | 1 | 0.01 | (89.859, 58.172) | the checked passes did not sweep this reachable stock |
| 7 | 1 | 0.01 | (76.641, 59.766) | the checked passes did not sweep this reachable stock |
| 8 | 2 | 0.01 | (87.516, 45.141) | the checked passes did not sweep this reachable stock |
| 9 | 3 | 0.01 | (88.266, 47.016) | the checked passes did not sweep this reachable stock |
| 10 | 6 | 0.01 | (86.672, 46.547) | the checked passes did not sweep this reachable stock |
| 11 | 40 | 367.35 | (50.391, 43.828) | candidate crosses a committed cut outside a swept-clear link |
| 12 | 2 | 92.68 | (51.422, 49.922) | the checked passes did not sweep this reachable stock |
| 13 | 10 | 10.32 | (56.953, 1.641) | the checked passes did not sweep this reachable stock |
| 14 | 35 | 1.50 | (87.047, 26.016) | the checked passes did not sweep this reachable stock |
| 15 | 19 | 0.03 | (79.453, 14.016) | the checked passes did not sweep this reachable stock |
| 17 | 2 | 10.30 | (56.859, 1.641) | the checked passes did not sweep this reachable stock |

