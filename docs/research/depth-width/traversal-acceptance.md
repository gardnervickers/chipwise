# Posted acceptance for Adaptive traversal modes

## Measurement

This series used the production source in `378d55736` on NixOS, Ryzen 9
5950X, the `quick` profile and two Rayon workers per run. The verification
and posting runs share the host with other checks.

The driver creates one top setup with suggestions off, no workholding, and
blank growth of 2 mm per XY side and 1 mm per Z side. All cases use EM6.
`mold-em6-sd6` explicitly sets a 6 mm stepdown. The tracked wide and pinched
draft coupons use the calculated stepdown. The STEP data, operation, tool,
and stock settings are held fixed across `levelFirst`, `depthFirst`, and
`compare`.

Planning-only runs time `Engine::plan` with a fresh engine and no retained
stock observer. They exclude import, verification, posting, and the stock
diagnostics. Acceptance runs independently verify and evaluate post, and
capture decoded duration, controller-model estimate, released program hash,
the stock-chain and safety status, and the per-class adaptive gaps. Reported
engagement is sampled along removing decoded cuts using replay's
pre-contact stock. The sample resolution and unresolved durations limit
what its maxima can establish. No claim about physical machining or
controller corner blending follows from the replay.

The stock comparison registers excess voxel centres in part coordinates.
It counts additions and removals and checks the distance from each added
centre to the baseline excess voxel envelopes. The cone check independently
uses the STEP wall and floor dimensions to identify unsupported excess
beyond the specified leave and job tolerance. The native replay cells give
evidence at their recorded pitch. A dense local slice can inspect the
original swept ray votes where a voxel comparison leaves a question.

## Wide circular draft

| Measure | Level first | Depth first | Compare |
|---|---:|---:|---:|
| Cold planning median, s | 11.606 | 11.425 | 20.105 |
| Decoded motion, s | 1739.975 | 1167.048 | 1415.377 |
| Controller-model estimate, s | 772.581 | 528.570 | 636.201 |
| Released lines | 38,191 | 25,788 | 31,208 |
| Verification, s | 5.713 | 4.716 | 5.205 |
| Post evaluation, s | 0.024 | 0.016 | 0.020 |
| Crop excess, mm³ | 261.312 | 257.968 | 259.152 |
| Maximum crop excess, mm | 0.477083 | 0.461614 | 0.477083 |
| Whole-setup excess, mm³ | 5340.976 | 5337.632 | 5338.816 |
| Maximum whole-setup excess, mm | 2.833725 | 2.833725 | 2.833725 |
| Engagement-limited regions | 49 | 88 | 80 |
| Engagement-limited area, mm² | 43.508 | 33.811 | 36.715 |

Depth first accepted the slab starting at level 22 and took 32.9% less
decoded time than level first. Compare accepted its independently evaluated
midpoint schedule, which took 18.7% less decoded time and matched the
previous Compare program hash. All three released with zero omissions,
gouges, collisions and holds. Replay still reports unchecked controller
corner blending.

Each traversal occupied each timing position twice across six orders.
Depth first was faster than level first in every round, with a median
paired reduction of 0.209 s (1.82%). Compare added a median paired 8.577 s
(74.89%). The last two rounds were slower across arms on the shared host.
The planning runs had no operation omissions.

| Round | Level first, s | Depth first, s | Compare, s |
|---|---:|---:|---:|
| 1 | 11.297 | 10.919 | 19.750 |
| 2 | 11.609 | 11.451 | 20.310 |
| 3 | 11.392 | 11.177 | 19.808 |
| 4 | 11.603 | 11.400 | 19.899 |
| 5 | 12.555 | 12.432 | 22.213 |
| 6 | 12.673 | 12.417 | 23.804 |

The crop covers part X/Y ±14 mm and Z5 to 16 mm. At 0.2 mm replay pitch,
depth first added 31 excess voxels (0.248 mm³) and removed 449 (3.592 mm³).
The same cells account for the entire change in whole-setup excess. Every
added centre lies within 0.1 mm of the baseline excess cell envelope. No
unsupported point exceeds the analytic cone and floor leave. The baseline
cell-distance test resolves redistribution at the replay sampling pitch.

### Two local stock witnesses near the floor

A separate Compare experiment tried the deeper scoped proposal before its
midpoint proposal. The existing relative guard rejected 0.000166 mm² beyond
the 0.1 mm grown canonical reference in two pieces at chart Z−11.448810
(part Z5.551190). The midpoint result then matched the frozen Compare
release. The experiment added planning time and stayed outside the candidate.

We sampled both final planning stock and decoded posted stock on the frozen
level-first and depth-first arms at part Z5.551190. The 0.005 mm grid spans
X −8.95 to −7.75 and Y −3.66 to −1.06 mm. The two witness boxes in that
plane are X [−8.648457127, −8.627129002] and Y [−1.384101658, −1.367187595],
and X [−8.084043064, −8.066113377] and Y [−3.362890720, −3.347656345]. All
planning and posted axis votes in each box agreed across modes (20 and 12
sample centres). The first box was planning air and posted stock, with Y
and Z ray votes. The second was air in both representations.

| Local window, padded 0.29 mm around the witness | First | Second |
|---|---:|---:|
| Added planning occupancy, mm² | 0.015150 | 0.014250 |
| Farthest added planning centre within 0.1 mm of baseline stock, mm | 0.085 | 0.085 |
| Added posted majority occupancy, mm² | 0.003325 | 0.002775 |
| Farthest added posted centre within 0.1 mm of baseline stock, mm | 0.030 | 0.035 |
| Interior additions without support within 0.1 mm | 0 | 0 |

Z ray votes stayed identical in both windows. These are final-stock point
observations after the rest of the path, at 0.141 mm planning and 0.2 mm
posted ray pitch. The intermediate Compare contour guard measured a
different stock state. Keeping the final planning snapshot left both
released programs, final posted stock and replay findings identical to
their corresponding acceptance runs.

| Resolved sampled cut engagement | Level first | Depth first | Compare |
|---|---:|---:|---:|
| Angular p95, ° | 34.063 | 34.063 | 34.063 |
| Angular peak, ° | 47.813 | 41.406 | 42.969 |
| Axial p95, mm | 1.180 | 5.605 | 2.950 |
| Axial peak, mm | 6.000 | 6.000 | 6.000 |
| Immersion integral p95, mm·rad | 0.663 | 2.965 | 1.641 |
| Immersion integral peak, mm·rad | 3.620 | 3.989 | 3.620 |
| Unresolved cutting time, s | 22.024 | 22.117 | 22.160 |
| Removal-attributed cutting time, s | 1570.037 | 1042.252 | 1269.043 |

The recipe was 10.5 mm DOC and 0.4763 mm WOC, with a 15% radial limit
(45.573°). Depth first sustained longer axial contact. Its largest
resolved immersion integral occurred near part (5.219, −2.428, 5.495) mm
on line 21867. Ramp axial peaks were 0.873, 0.874 and 0.873 mm respectively.
No lead was attributed with removal. The samples were spaced at most 1 mm
along the nominal feed path, with 36 angles and 0.25 mm axial spacing.

## Pinched draft control

The floor radius is 2 mm. All three modes released the same 2,875 lines,
with 146.800 decoded seconds, identical native ray runs and registered crop
excess, and zero holds, gouges, collisions or omissions. The 561.408 mm³
of crop excess reaches 4.1 mm. The identical typed gaps include an
unreachable floor and a feature narrower than the minimum clearing width.

## Mold with 6 mm stepdown

Both trial modes declined slabs 18 and 41 and kept the canonical release.
Depth first encountered an uncertified arrival in slab 18 and an unresolved
local target proof in slab 41. Compare also logged an uncertified arrival.
All three modes released identical code (104,057 lines, 5470.511 decoded
seconds), native ray stock, registered excess and typed gaps. None produced
a hold, omission, simulated gouge or collision. The largest recorded gap
was 11.508 mm² of material outside tool reach. Crop excess was 592.459 mm³
with a 0.930025 mm maximum. Grid pitch was 0.445 × 0.444 × 0.440 mm.

| Instrumented, single run | Level first | Depth first | Compare |
|---|---:|---:|---:|
| Planning, s | 94.561 | 104.401 | 117.157 |
| Verification, s | 10.537 | 10.414 | 10.572 |
| Post evaluation, s | 0.065 | 0.064 | 0.065 |

The shared-host observation shows the cost of abandoned trials. The
unchanged replay was sampled once with 2 mm longitudinal, 0.445 mm axial
and 36-angle spacing. Its crop cut samples yielded 69.063° peak angle and
1.320 mm peak axial contact, with 2286.3 of 2362.2 sampled crop seconds
unresolved. Whole-setup axial peak was 6.160 mm, outside the crop. These
readings characterize resolved samples of the common release.

## Legacy driver cross-check

At `955fd066a`, before the new modes, the tracked wide coupon reproduced the
historical 1739.975 vs 1415.377 decoded seconds and 261.312 vs 259.152 mm³
crop excess under the boolean override. All six added crop excess centres
were within 0.1 mm of the canonical excess cell envelopes. The tracked
pinched coupon released the same 146.800-second program and left the same
561.408 mm³ of crop excess under either setting. The original generated
coupon reproduction is in [posted acceptance](posted-acceptance.md).

## Reproduction

Copy [the driver](roughing_depth_order.rs) into `crates/chipwise/tests/` in a
disposable checkout of the revision under study. Run the planning series on
one NixOS build slot. The shared wrapper can run the whole Bash block in one
slot with `../bin/chipwise-build bash -s`. Use two Rayon threads and leave
`CHIPWISE_CAM_TIMINGS` and `CW_ROUGHING_DEPTH_FIRST` unset for the timing run.

```sh
export RAYON_NUM_THREADS=2
export CW_ROUGHING_CASES=wide-tracked
export CW_ROUGHING_PLAN_ONLY=1
for modes in \
    'levelFirst depthFirst compare' 'compare depthFirst levelFirst' \
    'depthFirst compare levelFirst' 'levelFirst compare depthFirst' \
    'compare levelFirst depthFirst' 'depthFirst levelFirst compare'
do
    for mode in $modes; do
        CW_ROUGHING_TRAVERSAL=$mode cargo test --profile quick -p chipwise \
            --test roughing_depth_order -- --ignored --nocapture
    done
done
```

For each acceptance arm, unset `CW_ROUGHING_PLAN_ONLY` and set
`CW_ROUGHING_TRAVERSAL` to the desired mode. Set `CW_ROUGHING_CASES` to
`wide-tracked,pinched-tracked,mold-em6-sd6` and point
`CW_ROUGHING_VOXELS_DIR` at an existing mode-specific directory. For
whole-setup excess, point `CW_ROUGHING_GLOBAL_VOXELS_DIR` at an existing
directory. Set `CHIPWISE_CAM_TIMINGS=1` to record branch outcomes and
`CW_ROUGHING_ENGAGEMENT_MM` to probe engagement. Use 1 mm for the wide
coupon and 2 mm for the mold.

Compare the registered wide crop using the pitch from `AUDIT` and the
9 mm floor radius. For the mold, omit the analytic cone check.

```sh
python3 docs/research/depth-width/traversal_stock_delta.py \
    "$scratch/levelFirst/wide-tracked.csv" "$scratch/depthFirst/wide-tracked.csv" \
    --pitch 0.2 0.2 0.2 --floor-radius 9
```

For direct point occupancy around a witness, set `CW_ROUGHING_SLICE_MM` to
the JSON array `[x0,x1,y0,y1,z,max_pitch]` in part coordinates, rerun both
arms, and compare their slice CSVs with [excess_delta.py](excess_delta.py).
The two-witness check used `[-8.95,-7.75,-3.66,-1.06,5.55119,0.005]`.
For each witness window, retain the same regular-grid rows in both CSVs
inside the corresponding box expanded by 0.29 mm in X and Y.
