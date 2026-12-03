# S5 run 11 comparison

Level tables show kernel → run 9 → run 11 in the same dumped sections. Reachable residue and load are from independent replay. Timings compare the isolated level plans. Kernel total planning time measures the shared full operation and spike total sums separate levels. An em dash marks an unavailable observation or an empty gate-miss list.

## Why run 8 emitted zero solved laps

The run 8 Manifold L5 probe has two legal centre-domain lobes. Their source entry radii are 3.000 mm. The Poisson solve used a 0.750 mm grid and set both the entry boundary and the protected walls to zero. The controller's **first** candidate in each lobe bypassed the grid and tried a full arc-length blend to the wall at phase 1. The ordinary per-chord engagement check stopped it before a lap could commit.

| Entry centre mm | First rejected chord end mm | Guard sample mm | Engagement | Over ceiling |
| --- | --- | --- | ---: | ---: |
| (24.92577, 28.96535) | (27.54922, 30.96384) | (27.57068, 30.87583) | 50.50° | 0.369704° |
| (59.08029, 45.03465) | (59.01698, 48.34917) | (59.01698, 48.34917) | 50.50° | 0.369704° |

The bisection skipped phases 0.5, 0.25, 0.125 and 0.0625 because it could find no closed inner loop containing the entry. The largest phases still containing one were 0.03125 of each solution's maximum. The left lobe then supplied two loops of signed areas +303.93 and −26.33 mm². The right lobe supplied +302.20 and −26.15 mm². The larger loop followed the wall and the smaller one surrounded the entry. At 0.0625, each lobe had one closed contour that excluded the entry. The low-phase structure therefore agrees with the two-loop hypothesis. Its inner branch ended before it could grow into a wall pass.

The first inner-loop blend in each lobe reached the sustained-load check. The check required 45% engaged length and 0.063 mm² of swept work per millimetre of path. At phase 0.03125 the results were 21.421% and 0.002376 on the left, and 11.012% and 0.000663 on the right. Shrinking to 0.0078125 reduced the engaged lengths to 9.808% and 9.845%. The exterior harmonic trial placed its first contour around the outer component at seed (52.000, 37.000). It found zero start stations with a legal and swept-clear disk at the cutter radius plus margin. [Per-attempt replay](probes/run8-manifold-l5.log)

Mold L11 reached a different failure before chord checking. Its two exterior protected centre rings have a minimum vector gap of 0.299502 mm, below the 0.750 mm pitch. Run 8 found no one-boss branch for either seed in ten connectivity bisections. Its last attempted interval was one part in 1,024 of the unit field. The centred raster could not expose the narrow gap. The earlier run 8 local pocket entries used the round and slot fallbacks.

## Laplace saddle and incomplete-trunk trial

Run 11 aligns a coarse lattice station inside the closest sub-pitch wall gap. It solves the complementary harmonic potential for numerical resolution near the wall. At Mold L11 chart (50.519780, 42.075439), the centre was 0.999999999929, the left and right nodes were 1.000000000000, and the below and above nodes were 0.999999999890 and 0.999999999827. Those opposite signs locate a discrete saddle. The shared branch must reach almost the wall potential before it separates. A synthetic two-boss test checks one contour immediately below its saddle and two above.

The incomplete-trunk variant certified 12 levels on Mold L11 and stopped at phase 0.416460. Trials reaching farther repeatedly crossed a committed cut near the stock edge. The lowest final trial failed near (53.0662, −5.0192). Keeping the partial trunk made subsequent distance cleanup leave 2,667.71 mm² reachable, against 419.48 mm² for run 9 and 170.89 mm² for the kernel. The final planner rolls back incomplete solved regions before it runs the original fallback. The phase traces, before–after pair and machinist image preserve the trial independently. [Trial metrics](probes/mold-l11-harmonic-trunk/metrics.json) · [Trace](probes/mold-l11-harmonic-trunk/trace.log) · [Machinist view](probes/mold-l11-harmonic-trunk/machinist-level-11.png)

The tables keep the geometric spacing CV. Bracket's only CV miss comes from its existing notch fallback, and the retained solved wall contours sample cutting tails at their seams. The incomplete trials mix trimmed field fronts with fallback cuts, so their spacing samples combine both kinds of motion.

Repeated release runs produced 50 after-path dumps. Only the measured planning and stage times changed. Paths, tags, notices, gaps and deterministic work counters matched in every dump.

## Channel trials

A swept source racetrack supplies the ridge. The existing climb rails open its sides. At each end, the trial moves the centre of a circular machining arc along the ridge, discards the pre-cleared portions, and bisects the axial advance against the live-material chord certificate. It scales the engagement aim by the measured bottleneck width divided by the tool diameter plus one stepover. The width in stock coordinates is the cutter diameter plus the legal-centre width. Arc tessellation has a 0.02 mm sagitta bound. The existing checked terminal passes still inspect the remaining end stock. [Held & Pfeiffer (2025), §§2.4, 3.1 and 3.2](https://doi.org/10.14733/cadaps.2025.731-747)

| Sample | Approx. legal-centre width | Accepted circular arcs | Terminal result |
| --- | ---: | ---: | --- |
| Manifold L4 | 1.318 mm | 2 | Both arcs cut 0.520 mm near the north tip. The centres advance by 0.269 mm. The next north arc has no sustained right-side cutting. The south arc crosses a committed cut outside swept clearance at (84.841, 30.058). |
| Mold L11 slot | 1.530 mm | 0 | The closest rejected arcs cross committed cuts near (92.845, 20.401) and (81.155, 19.598). Four checked terminal advances remain. |
| Mold L13 slot | 0.290 mm | 0 | Arc starts overlap earlier cuts outside swept clearance near (80.983, 19.871) and (92.952, 20.128). The source and side rails remain. |

The first trial held a 3.03 mm radius and started its spacing bracket at the source endpoint. It failed to find a cleared tangent approach at all six ends. A complete centred circle in these slots could have a radius of at most 0.765 mm, below the 1.05 mm floor used for ordinary turns in these enclosed corridors. The retained trial sizes the working arc by that corridor scale and starts the bracket inside the swept raceway.

On Manifold L4, reachable residue falls from 27.650 to 26.446 mm². Cycle time rises from 13.558 to 14.812 s and lifts increase from eight to ten. Lateral p95 stays at 38.5° and spacing CV changes from 1.725 to 1.717. The gate misses stay the same. Independent replay records zero illegal or protected-overlap chords, zero left-side cutting and zero cut crossings. Both tip crescents remain visible. The same two northern cap advances also appear on Manifold L0, L2 and L3 where the section reuses the slot geometry.

To reproduce, symlink `target/s5/<sample>/level-<n>.json` into a separate level input directory. Plan with `s5 plan <input> <output> --fronts harmonic` and replay with `s5 compare <input> <output>` using the release binary. The after JSON records every accepted arc as `channel_trochoid` and unresolved end as `channel_trochoid_fallback`.

## Bracket visual review and fallback

All seven Bracket machinist views were reviewed. The retained paths use regular right-side lanes on L0–L5 and steady perimeter wraps on L0–L1, L3–L4 and L6. L2 still has converging peels at the left notch mouth. Its spacing CV is 0.694 against 0.15, while the isolated straight right lanes are at 0.0013. Reachable residue is 12.14 mm² against the kernel's 13.97 mm². The other six levels clear all reported gates. The local notch variation is visible in the same vector fallback as run 9. It is unrelated to the harmonic field's non-uniform spacing. [L2 machinist view](bracket/machinist-level-2.png)

The full Bracket Laplace trial missed extra gates on every level. L0–L4 left 291.52–1,335.72 mm² reachable, including 395.38 mm² on L4. The ordinary cut replay stopped at committed-cut crossings near the left curve on L4. L5 and L6 left no independently reachable stock, but both had higher total residue and lost orderliness gates. The Poisson L4 result used only the same fallback. Its passing gate count does not establish that its field can machine the band. These results retain the existing vector offsets on all seven levels. [Full Laplace trial metrics](probes/bracket-full-harmonic/metrics.json) · [L4 trial view](probes/bracket-l4-harmonic/machinist-level-4.png)

## Manifold machinist review

Reviewed all twelve Run 11 machinist views and compared them with Run 9. Listed patch areas come from planner replay. Per-level reachable totals come from independent replay.

| Level | Observed path and remaining defect |
| ---: | --- |
| 0 | The entry grows into a rounded rectangular pocket family. The exterior reverts to the dense recessed-edge peels and leaves a 222.28 mm² patch at (51.80, 66.05) when the fallback reaches an uncleared committed cut. Two small circular advances remain at the north end of the narrow slot. Total reachable residue changes from 279.11 to 277.88 mm² and cycle from 144.60 to 145.70 s. |
| 1 | The final path exactly matches Run 9. The north bands are parallel and end at the two shoulders. Short crescents bunch beside the pocket entry. The solver detects a saddle at (44.34, 36.84) before the pocket reverts to the fallback. Independently reachable residue is 5.92 mm² against 2.55 mm² for the kernel. |
| 2 | Both lobe families have short, crowded approaches along their inside edges. The two pocket handoffs fail before a field lap. The bridge patches are 108.64 and 101.14 mm². Two circular cuts appear at the north end of the narrow slot. |
| 3 | The narrow slot and exterior use the same families as L2. The pocket flanks still bunch near the tips. A committed-cut stop and the normal engagement ceiling leave 90.02 and 76.09 mm² at the two bridges. |
| 4 | The two one-way slot rails remain. Two 0.520 mm circular cuts work the cap at the north end, with two additional lifts. Both end crescents remain. Reachable residue improves from 27.65 to 26.45 mm² and cycle rises from 13.56 to 14.81 s. |
| 5 | The final path exactly matches Run 9. The entry arcs give way to crowded lobe tips with repeated short feeds and lifts. The outer band has a shallow handoff near the south-east corner. The south and north bridge patches are 93.64 and 92.48 mm². |
| 6 | The final path exactly matches Run 9. The lobe flanks still bunch around the boss. The exterior band enters from the north-west and the two bridge patches measure 86.89 and 79.84 mm². |
| 7 | The emitted path exactly matches Run 9. Only the two pocket lobes cut, with crowded interior ends and uncut bridges of 101.50 and 96.13 mm². Both field handoffs stop before the first accepted lobe lap. |
| 8 | A single 379.98 mm wall wrap starts and ends near the south-east corner. A 4.28 mm loaded tail stays visible at the seam. The old shallow north-side lead is gone. Independent reachable residue stays at zero and cycle rises from 8.64 to 9.39 s. |
| 9 | The same continuous wall wrap and corner tail repeat. Reachable residue stays at zero and cycle rises from 8.75 to 9.49 s. |
| 10 | The same continuous wall wrap and corner tail repeat. Reachable residue stays at zero and cycle rises from 8.85 to 9.60 s. |
| 11 | The same continuous wall wrap and corner tail repeat. Reachable residue stays at zero and cycle rises from 9.13 to 9.87 s. |

The interim harmonic L5 trial left 315.62 mm² independently reachable and scattered short loaded pieces around both entry holes. Rolling back incomplete regions restored the earlier path and its 216.76 mm² of reachable residue. The kernel leaves 154.79 mm². In the exact centre domain the L5 lobe tips are separated by 8.70 mm at both bridges. A continuous centre path across them is illegal. Both bridge patch centres are within the 6 mm cutter radius of either lobe tip, so individually certified tip sweeps can still remove bridge stock. The existing end cuts stop on load and committed crossings before they complete that work.

On L8–11, the 4.28 mm tail starts near (105.96, −2.97) and produces the short-family miss, 58.60° neighbour p95 and 0.733 spacing CV. That variation occurs at the seam between two cutting intervals of the wall outline. The earlier four-corner split and its extra lift disappear after choosing the certified wall contour first.

Independent replay reports zero illegal or protected-overlap chords, uncleared links, left-side cutting and unrecorded normal-ceiling excess across the final levels. The visible defects in the table remain planning or orderliness gate misses.

## Mold machinist review

I inspected all 18 final Mold views against run 9 and compared the emitted paths and tags. L0–L12 and L14–L16 reproduce run 9 geometry. Rolling back the incomplete solved regions restores the circular pocket passes on L2 and L4 and the earlier exterior coverage on L3 and L12. L13 and L17 each take the checked wall contour directly and retain one short cutting extension.

- **L0–L2, L4–L5 and L7–L10.** The round pocket cuts follow concentric arcs with short seam transitions. Those levels have four to nine legacy reversals and spacing CV from 0.573 to 1.551. L7–L10 measure 39.0°–40.5° lateral p95 against a 45.57° aim. L2 also measures 10.18° neighbour p95 against 10°.
- **L3.** The fallback restores near-parallel exterior lanes and the perimeter wraps. The oblong pocket shows only its entry, with a 102.45 mm² planner patch near (86.95, 26.11). Independent reachable residue remains 147.21 mm² against the kernel's 47.29 mm². The solved-region trial adds planner work before the fallback, pushing planning time above the kernel's 503 ms.
- **L6.** The evenly spaced partial fronts clear the isolated rest patch with zero independently reachable residue. Replay records 14 tiny stretches and 5.39% fed air.
- **L11–L12.** The fallback retains dense bands that crowd the joins around the boss and beside the block. The L11 solve detects a saddle near (50.52, 42.08), then rolls back when it cannot finish the region. The seam gap between the walls remains, with a 367.35 mm² planner patch near (50.39, 43.83) after a committed-cut crossing refusal. L12 keeps two flank patches of 92.68 and 92.21 mm² near (51.42, 49.92) and (51.42, 34.08). Their independent reachable totals remain 419.48 and 184.90 mm² against the kernel's 170.89 and 122.62 mm². Both miss cycle, lateral p95, spacing, adjacency and short-motion gates. L11 also misses plan time.
- **L13.** The perimeter simplifies to one wrap and a 5.03 mm cutting extension near the lower-right corner at (116.52, −2.47). The two slot rails still run in opposite directions and leave the terminal stock. The directed/axial neighbour p95 is 180.0°/50.9°, exterior spacing CV is 0.681 from 13 comparisons, and the extension is one unexcepted short family pass. Cycle improves from 28.62 to 18.88 s and lateral p95 rises from 36.5° to 43.5°. Independently reachable residue stays at 5.64 mm² against the kernel's 5.33 mm².
- **L14–L16.** L14 and L15 show only the source racetrack, with five and six unexcepted tiny moves. L16 has no legal centre component or lateral cut. The unchanged rules still flag its 0° lateral p95 and unavailable kernel level time.
- **L17.** The wrap begins and ends at the lower-right corner. Its short 4.99 mm extension near (116.50, −2.50) creates the only legacy short pass and short family pass. The nearby leads and cut give 58.6° neighbour p95 and 0.731 spacing CV from 13 samples. The new entry clears the lead-radius gate, and independent reachable residue remains zero. Cycle is 10.16 s against the kernel's 11.22 s, a 9.4% reduction against the 20% gate.

## Discarded Mold trial with retained incomplete fronts

The first integrated Laplace trial committed certified rungs and then entered the fallback on the modified stock. That path shortened several levels by leaving material. The most visible failures were four levels where the fallback could no longer find its normal start or crossed a previously committed cut.

| Level | Reachable residue, run 9 → trial mm² | Cycle, run 9 → trial s | Machinist view and stopping evidence |
| ---: | ---: | ---: | --- |
| 2 | 0.00 → 148.13 | 5.52 → 3.17 | A small four-piece circle replaces the completed pocket rings. The fallback could find no clear tangent start for the 151.71 mm² planner patch near (79.17, 43.45). Fed air rose from 0% to 48.00%. |
| 3 | 147.21 → 2169.78 | 124.49 → 115.75 | The left fans bend smoothly and stop well short of the block. A 2037.38 mm² planner patch near (42.42, 41.95) lacked a cleared tangent entry or a swept-clear link. The oblong pocket still has only its source entry. |
| 4 | 0.00 → 66.95 | 4.88 → 3.25 | One small circle replaces the completed circular cut. The fallback could find no clear tangent start for the planner patch near (89.77, 56.67). |
| 12 | 184.90 → 924.25 | 282.31 → 82.63 | Wider-spaced western runs wrap the outside of the boss. The termini and links converge at the stock edges. The fallback stops at a committed crossing, leaving the gap near (47.48, 45.52). |

The next trial rolled back an incomplete solved region before starting its existing fallback. This keeps the fallback's entry and live stock consistent with each other.

## Probe comparison

Pass counts use the existing comparison gates. The same release, single-thread kernel section provides the reference for each mode. The replay metrics also count fallback motion.

| Probe | Run 9 passed | Laplace passed | Poisson passed |
| ---: | --- | --- | --- |
| Manifold L5 | 9/23 | 10/23 | 9/23 |
| Mold L11 | 14/24 | 17/24 | 14/24 |
| Bracket L4 | 23/23 | 16/23 | 23/23 |

### Manifold L5

Lateral aim 45.57°. Lead and motion counts show recorded exceptions in parentheses.
[Laplace replay metrics](probes/manifold-l5-harmonic/metrics.json). [Poisson replay metrics](probes/manifold-l5-poisson/metrics.json).

| Gate | Kernel reference | Run 9 | Laplace | Poisson |
| ---: | --- | --- | --- | --- |
| Reversals | 105 | 101 (fail) | 101 (fail) | 101 (fail) |
| Legacy short passes | 869 | 115 (pass) | 114 (pass) | 115 (pass) |
| Estimated cycle s | 192.60 | 158.06 (fail) | 158.91 (fail) | 158.06 (fail) |
| Reachable residue mm² | 154.79 | 216.76 (fail) | 216.76 (fail) | 216.76 (fail) |
| Enclosed reachable residue mm² | 154.79 | 216.76 (fail) | 216.76 (fail) | 216.76 (fail) |
| Total residue mm² | 209.24 | 277.44 (fail) | 277.44 (fail) | 277.44 (fail) |
| Lateral p95 ° | 43.5 | 39.0 (fail) | 39.5 (fail) | 39.0 (fail) |
| Plan ms | 568.48 | 1915.81 (fail) | 2062.45 (fail) | 2053.58 (fail) |
| Release and one thread | — | release, 1 (pass) | release, 1 (pass) | release, 1 (pass) |
| Independent chord verification | — | Pass (pass) | Pass (pass) | Pass (pass) |
| Families/regions | 8/3 inferred | 7/3 (fail) | 7/3 (fail) | 7/3 (fail) |
| Neighbour p95 directed/axial ° | 52.3/50.9 | 14.4/14.4 (fail) | 14.6/14.6 (fail) | 14.4/14.4 (fail) |
| Worst spacing CV | 1.542 | 2.562 (fail) | 2.562 (fail) | 2.562 (fail) |
| Adjacent pairs | 88.58% | 81.25% (fail) | 81.13% (fail) | 81.25% (fail) |
| Early region switches | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Untagged passes | 896 | 0 (pass) | 0 (pass) | 0 (pass) |
| Non-tangent leads | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Inconsistent lead radii | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Cut heading jumps over 30° | 44 | 11 (fail) | 11 (fail) | 11 (fail) |
| Crossings loaded/geometric | 458/533 | 0/0 (pass) | 0/0 (pass) | 0/0 (pass) |
| Tiny moves | 1845 | 134 (2 recorded) (fail) | 134 (2 recorded) (fail) | 134 (2 recorded) (fail) |
| Short family passes | 111 | 7 (6 recorded) (fail) | 6 (6 recorded) (pass) | 7 (6 recorded) (fail) |
| Fed-air share | 54.27% | 1.25% (pass) | 2.06% (pass) | 1.25% (pass) |
| Recorded finishing length share | 0.00% | 0.00% | 0.00% | 0.00% |
| Lateral cut below half aim | 34.17% | 31.97% | 26.57% | 31.97% |
| Wall contour mm | 0.00 | 379.99 | 379.99 | 379.99 |
| Solved rungs / final wall rungs / saddle detections | — | 0/0/0 | 2/0/0 | 0/0/13 |

### Mold L11

Lateral aim 45.57°. Lead and motion counts show recorded exceptions in parentheses.
[Laplace replay metrics](probes/mold-l11-harmonic/metrics.json). [Poisson replay metrics](probes/mold-l11-poisson/metrics.json).

| Gate | Kernel reference | Run 9 | Laplace | Poisson |
| ---: | --- | --- | --- | --- |
| Reversals | 39 | 0 (pass) | 0 (pass) | 0 (pass) |
| Legacy short passes | 759 | 19 (pass) | 9 (pass) | 19 (pass) |
| Estimated cycle s | 218.20 | 346.94 (fail) | 85.37 (pass) | 346.94 (fail) |
| Reachable residue mm² | 170.89 | 419.48 (fail) | 2667.71 (fail) | 419.48 (fail) |
| Enclosed reachable residue mm² | 27.63 | 33.16 (fail) | 33.16 (fail) | 33.16 (fail) |
| Total residue mm² | 203.84 | 463.68 (fail) | 2717.59 (fail) | 463.68 (fail) |
| Lateral p95 ° | 45.0 | 37.5 (fail) | 41.0 (pass) | 37.5 (fail) |
| Plan ms | 988.08 | 1295.65 (fail) | 458.20 (pass) | 1442.03 (fail) |
| Release and one thread | — | release, 1 (pass) | release, 1 (pass) | release, 1 (pass) |
| Independent chord verification | — | Pass (pass) | Pass (pass) | Pass (pass) |
| Lifts | 109 | 67 (pass) | 18 (pass) | 67 (pass) |
| Families/regions | 4/2 inferred | 4/2 (pass) | 3/2 (pass) | 4/2 (pass) |
| Neighbour p95 directed/axial ° | 63.0/60.0 | 5.4/5.4 (pass) | 3.5/3.2 (pass) | 5.4/5.4 (pass) |
| Worst spacing CV | 1.468 | 1.436 (fail) | 1.436 (fail) | 1.436 (fail) |
| Adjacent pairs | 83.04% | 33.57% (fail) | 45.83% (fail) | 33.57% (fail) |
| Early region switches | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Untagged passes | 810 | 0 (pass) | 0 (pass) | 0 (pass) |
| Non-tangent leads | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Inconsistent lead radii | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Cut heading jumps over 30° | 19 | 0 (pass) | 0 (pass) | 0 (pass) |
| Crossings loaded/geometric | 148/213 | 0/0 (pass) | 0/0 (pass) | 0/0 (pass) |
| Tiny moves | 1563 | 34 (11 recorded) (fail) | 18 (11 recorded) (fail) | 34 (11 recorded) (fail) |
| Short family passes | 170 | 17 (2 recorded) (fail) | 8 (2 recorded) (fail) | 17 (2 recorded) (fail) |
| Fed-air share | 35.69% | 1.00% (pass) | 1.47% (pass) | 1.00% (pass) |
| Recorded finishing length share | 0.00% | 0.00% | 0.00% | 0.00% |
| Lateral cut below half aim | 15.71% | 85.91% | 40.35% | 85.91% |
| Wall contour mm | 0.00 | 0.00 | 0.00 | 0.00 |
| Solved rungs / final wall rungs / saddle detections | — | 0/0/0 | 12/0/1 | 0/0/9 |

### Bracket L4

Lateral aim 45.57°. Lead and motion counts show recorded exceptions in parentheses.
[Laplace replay metrics](probes/bracket-l4-harmonic/metrics.json). [Poisson replay metrics](probes/bracket-l4-poisson/metrics.json).

| Gate | Kernel reference | Run 9 | Laplace | Poisson |
| ---: | --- | --- | --- | --- |
| Reversals | 8 | 0 (pass) | 0 (pass) | 0 (pass) |
| Legacy short passes | 397 | 0 (pass) | 3 (pass) | 0 (pass) |
| Estimated cycle s | 135.28 | 30.77 (pass) | 39.02 (pass) | 30.77 (pass) |
| Reachable residue mm² | 0.00 | 0.00 (pass) | 395.38 (fail) | 0.00 (pass) |
| Enclosed reachable residue mm² | 0.00 | 0.00 (pass) | 0.00 (pass) | 0.00 (pass) |
| Total residue mm² | 10.87 | 0.30 (pass) | 413.63 (fail) | 0.30 (pass) |
| Lateral p95 ° | 44.5 | 44.5 (pass) | 45.5 (pass) | 44.5 (pass) |
| Plan ms | 548.94 | 92.05 (pass) | 450.72 (pass) | 116.51 (pass) |
| Release and one thread | — | release, 1 (pass) | release, 1 (pass) | release, 1 (pass) |
| Independent chord verification | — | Pass (pass) | Pass (pass) | Pass (pass) |
| Families/regions | 2/1 inferred | 1/1 (pass) | 3/1 (pass) | 1/1 (pass) |
| Neighbour p95 directed/axial ° | 71.6/66.7 | 3.5/3.5 (pass) | 6.4/6.4 (pass) | 3.5/3.5 (pass) |
| Worst spacing CV | 1.411 | 0.027 (pass) | 0.963 (fail) | 0.027 (pass) |
| Adjacent pairs | 72.92% | 100.00% (pass) | 28.57% (fail) | 100.00% (pass) |
| Early region switches | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Untagged passes | 422 | 0 (pass) | 0 (pass) | 0 (pass) |
| Non-tangent leads | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Inconsistent lead radii | 0 | 0 (pass) | 0 (pass) | 0 (pass) |
| Cut heading jumps over 30° | 9 | 0 (pass) | 0 (pass) | 0 (pass) |
| Crossings loaded/geometric | 142/167 | 0/0 (pass) | 0/0 (pass) | 0/0 (pass) |
| Tiny moves | 803 | 3 (3 recorded) (pass) | 8 (fail) | 3 (3 recorded) (pass) |
| Short family passes | 62 | 0 (pass) | 1 (fail) | 0 (pass) |
| Fed-air share | 53.53% | 0.00% (pass) | 18.07% (fail) | 0.00% (pass) |
| Recorded finishing length share | 0.00% | 0.00% | 0.00% | 0.00% |
| Lateral cut below half aim | 30.11% | 15.25% | 48.09% | 15.25% |
| Wall contour mm | 0.00 | 416.17 | 0.00 | 416.17 |
| Solved rungs / final wall rungs / saddle detections | — | 0/0/0 | 3/0/0 | 0/0/2 |

## Bracket

Estimated cycle 827.98 → 257.32 → 257.32 s. Lateral aim 45.57°.
The kernel used release with 1 thread. The spike used release with 1 thread.
Legacy gates passed on every level. Orderliness and tiny-motion gates missed on L2. Independent verification passed on every level.
Run 11 recorded 0 solved interior rungs, 0 solved final wall rungs and 0 saddle detections.
Run 11 family occurrences across the level regions are corner peel (3), offset ring (7).

Machinist views [L0](bracket/machinist-level-0.png) · [L1](bracket/machinist-level-1.png) · [L2](bracket/machinist-level-2.png) · [L3](bracket/machinist-level-3.png) · [L4](bracket/machinist-level-4.png) · [L5](bracket/machinist-level-5.png) · [L6](bracket/machinist-level-6.png).

[L3 before and after](bracket/bracket-level-3-before-after.png), [L4 before and after](bracket/bracket-level-4-before-after.png), [Full metrics](bracket/metrics.json).

### Legacy gates

Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, and a passing independent replay. Mold additionally requires at most the kernel lift count. Timing uses release builds with one thread.

| Level | Reversals | Short passes | Cycle s | Reachable / enclosed / total residue mm² | Lateral p95 / peak ° | Plan ms | Lifts | Finishing |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 10 → 0 → 0 | 455 → 6 → 6 | 128.77 → 62.13 → 62.13 | 17.26/0.00/539.29 → 12.14/0.00/528.72 → 12.14/0.00/528.72 | 45.0/49.5 → 45.5/53.0 → 45.5/53.0 | 417.75 → 189.79 → 259.99 | 107 → 3 → 3 | 0.00% → 0.07% → 0.07% |
| 1 | 13 → 0 → 0 | 468 → 6 → 6 | 146.58 → 61.69 → 61.69 | 14.96/0.00/332.97 → 12.14/0.00/324.70 → 12.14/0.00/324.70 | 45.0/49.0 → 45.5/53.0 → 45.5/53.0 | 467.56 → 177.74 → 241.20 | 87 → 3 → 3 | 0.00% → 0.07% → 0.07% |
| 2 | 6 → 0 → 0 | 322 → 6 → 6 | 140.00 → 34.76 → 34.76 | 13.97/0.00/326.14 → 12.14/0.00/324.31 → 12.14/0.00/324.31 | 44.0/49.0 → 45.5/53.0 → 45.5/53.0 | 535.37 → 98.90 → 179.24 | 62 → 0 → 0 | 0.00% → 0.14% → 0.14% |
| 3 | 12 → 0 → 0 | 357 → 0 → 0 | 116.58 → 30.23 → 30.23 | 0.00/0.00/11.49 → 0.00/0.00/0.30 → 0.00/0.00/0.30 | 45.0/49.0 → 44.5/45.0 → 44.5/45.0 | 446.82 → 91.66 → 149.60 | 58 → 4 → 4 | 0.00% → 0.00% → 0.00% |
| 4 | 8 → 0 → 0 | 397 → 0 → 0 | 135.28 → 30.77 → 30.77 | 0.00/0.00/10.87 → 0.00/0.00/0.30 → 0.00/0.00/0.30 | 44.5/49.0 → 44.5/45.0 → 44.5/45.0 | 548.94 → 92.05 → 174.75 | 56 → 4 → 4 | 0.00% → 0.00% → 0.00% |
| 5 | 3 → 0 → 0 | 213 → 0 → 0 | 103.12 → 15.60 → 15.60 | 0.00/0.00/2.01 → 0.00/0.00/0.00 → 0.00/0.00/0.00 | 44.5/49.0 → 43.5/43.5 → 43.5/43.5 | 515.89 → 43.10 → 104.95 | 39 → 1 → 1 | 0.00% → 0.00% → 0.00% |
| 6 | 5 → 0 → 0 | 205 → 0 → 0 | 57.66 → 22.13 → 22.13 | 0.00/0.00/18.91 → 0.00/0.00/0.62 → 0.00/0.00/0.62 | 43.5/47.0 → 41.5/48.5 → 41.5/48.5 | 329.74 → 106.07 → 198.10 | 15 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| **Total** | 57 → 0 → 0 | 2417 → 18 → 18 | 827.98 → 257.32 → 257.32 | 46.20/0.00/1241.68 → 36.41/0.00/1178.96 → 36.41/0.00/1178.96 | 44.5/49.5 → 45.5/53.0 → 45.5/53.0 | 3277.25 → 799.31 → 1307.84 | 424 → 15 → 15 | 0.00% → 0.05% → 0.05% |

### Orderliness

Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the worst regional coefficient of variation. Per-region values and comparison sample counts are in the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed by the count of cutting jumps over 30°. The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks every cut-tagged chord across different passes, including chords in air.

| Level | Neighbour p95 directed/axial ° | Worst spacing CV | Adjacent pairs, early switches | Patterns/regions | Non-tangent/radius/total leads | Smoothness °/mm, jumps | Cut crossings loaded/geometric |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 60.0/59.1 → 2.9/2.9 → 2.9/2.9 | 1.886 → 0.142 → 0.142 | 390/487 (80.08%), 0 early → 23/23 (100.00%), 0 early → 23/23 (100.00%), 0 early | 2/1 inferred → 2/1 → 2/1 | 0/0/0 → 0/0/54 → 0/0/54 | 9.5/12 → 9.6/0 → 9.6/0 | 156/214 → 0/0 → 0/0 |
| 1 | 50.6/50.1 → 2.9/2.9 → 2.9/2.9 | 1.905 → 0.142 → 0.142 | 404/501 (80.64%), 0 early → 23/23 (100.00%), 0 early → 23/23 (100.00%), 0 early | 2/1 inferred → 2/1 → 2/1 | 0/0/0 → 0/0/54 → 0/0/54 | 9.5/14 → 9.6/0 → 9.6/0 | 152/204 → 0/0 → 0/0 |
| 2 | 67.5/67.1 → 2.0/2.0 → 2.0/2.0 | 1.833 → 0.694 → 0.694 | 258/359 (71.87%), 17 early → 16/16 (100.00%), 0 early → 16/16 (100.00%), 0 early | 4/2 inferred → 2/2 → 2/2 | 0/0/0 → 0/0/36 → 0/0/36 | 9.5/8 → 15.2/0 → 15.2/0 | 40/87 → 0/0 → 0/0 |
| 3 | 45.0/45.0 → 3.5/3.5 → 3.5/3.5 | 1.146 → 0.027 → 0.027 | 267/378 (70.63%), 0 early → 6/6 (100.00%), 0 early → 6/6 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/20 → 0/0/20 | 9.5/8 → 9.6/0 → 9.6/0 | 121/144 → 0/0 → 0/0 |
| 4 | 71.6/66.7 → 3.5/3.5 → 3.5/3.5 | 1.411 → 0.027 → 0.027 | 307/421 (72.92%), 0 early → 6/6 (100.00%), 0 early → 6/6 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/20 → 0/0/20 | 9.5/9 → 9.6/0 → 9.6/0 | 142/167 → 0/0 → 0/0 |
| 5 | 61.3/61.3 → 1.3/1.3 → 1.3/1.3 | 1.092 → 0.002 → 0.002 | 129/230 (56.09%), 0 early → 5/5 (100.00%), 0 early → 5/5 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/12 → 0/0/12 | 9.5/4 → 9.6/0 → 9.6/0 | 34/57 → 0/0 → 0/0 |
| 6 | 15.0/15.0 → 3.2/3.2 → 3.2/3.2 | 1.211 → 0.134 → 0.134 | 162/216 (75.00%), 0 early → 2/2 (100.00%), 0 early → 2/2 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/10 → 0/0/10 | 13.2/4 → 9.6/0 → 9.6/0 | 44/45 → 0/0 → 0/0 |

### Tiny moves, short family passes, and fed air

Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their cut stretches. Short family passes are below 25% of their region's median cutting length. The reported fed-air share sums entire feed stretches whose length is more than half below 5°. The final column gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and short family passes and less than 5% fed air.

| Level | Tiny moves / mm | Short family passes | Fed-air stretches / mm / share | Fed length below 5° |
| ---: | --- | --- | --- | --- |
| 0 | 889/1294.77 → 9 (9 recorded)/118.28 → 9 (9 recorded)/118.28 | 134 → 6 (6 recorded) → 6 (6 recorded) | 721/825.57/24.97% → 3/31.45/1.40% → 3/31.45/1.40% | 25.36% → 10.81% → 10.81% |
| 1 | 940/1569.93 → 9 (9 recorded)/118.28 → 9 (9 recorded)/118.28 | 136 → 6 (6 recorded) → 6 (6 recorded) | 770/1120.92/30.99% → 3/31.45/1.40% → 3/31.45/1.40% | 31.34% → 10.82% → 10.82% |
| 2 | 701/1959.47 → 6 (6 recorded)/54.72 → 6 (6 recorded)/54.72 | 84 → 0 → 0 | 583/2495.87/67.81% → 5/45.81/3.75% → 5/45.81/3.75% | 63.25% → 15.37% → 15.37% |
| 3 | 696/1604.00 → 3 (3 recorded)/54.74 → 3 (3 recorded)/54.74 | 37 → 0 → 0 | 582/1316.55/49.10% → 0/0.00/0.00% → 0/0.00/0.00% | 49.85% → 7.41% → 7.41% |
| 4 | 803/2066.34 → 3 (3 recorded)/54.74 → 3 (3 recorded)/54.74 | 62 → 0 → 0 | 687/1660.64/53.53% → 0/0.00/0.00% → 0/0.00/0.00% | 54.28% → 7.40% → 7.40% |
| 5 | 430/1604.07 → 0/0.00 → 0/0.00 | 30 → 0 → 0 | 376/1864.50/74.74% → 0/0.00/0.00% → 0/0.00/0.00% | 75.35% → 12.16% → 12.16% |
| 6 | 413/869.82 → 4 (4 recorded)/66.61 → 4 (4 recorded)/66.61 | 26 → 1 (1 recorded) → 1 (1 recorded) | 339/637.08/43.24% → 0/0.00/0.00% → 0/0.00/0.00% | 44.59% → 3.05% → 3.05% |

### Gate misses by level

Legacy lists show run 9 → run 11 against the kernel reference. Orderliness and tiny-motion lists show kernel → run 9 → run 11. Independent verification shows run 9 → run 11.

| Level | Legacy | Orderliness and tiny-motion | Independent verification |
| ---: | --- | --- | --- |
| 0 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → — → — | Pass → Pass |
| 1 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → — → — | Pass → Pass |
| 2 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, early region switches, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity → spacing uniformity | Pass → Pass |
| 3 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → — → — | Pass → Pass |
| 4 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → — → — | Pass → Pass |
| 5 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → — → — | Pass → Pass |
| 6 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → — → — | Pass → Pass |

### Largest fed-air and shortest feed offenders

Up to five entries per planner and diagnostic. Coordinates are in chart millimetres. Chord numbers index the destination point in the original path.

| Level | Planner | Diagnostic | Length mm | Chart coordinates | Chords | Recorded reason |
| ---: | --- | --- | --- | --- | --- | --- |
| 1 | Kernel | Tiny move | 0.0003 | (8.71, 88.28) | 3368–3368 | — |
| 3 | Kernel | Tiny move | 0.0005 | (-4.37, 10.00) | 1851–1851 | — |
| 2 | Kernel | Tiny move | 0.0014 | (89.57, 88.35) | 3152–3152 | — |
| 5 | Kernel | Tiny move | 0.0038 | (-4.35, 10.82) | 1602–1602 | — |
| 4 | Kernel | Tiny move | 0.0040 | (118.35, 73.79) | 2607–2607 | — |
| 1 | Kernel | Short family pass | 0.0077 | (-4.27, 75.63) | 1731–1731 | — |
| 4 | Kernel | Short family pass | 0.0105 | (-4.11, 76.64) | 977–977 | — |
| 4 | Kernel | Short family pass | 0.0116 | (7.95, -4.22) | 1285–1285 | — |
| 3 | Kernel | Short family pass | 0.0120 | (-4.11, 76.64) | 874–874 | — |
| 1 | Kernel | Short family pass | 0.0121 | (-4.11, 76.64) | 1753–1753 | — |
| 5 | Kernel | Fed-air stretch | 457.12 | (-4.45, 79.85) | 4–265 | — |
| 2 | Kernel | Fed-air stretch | 445.84 | (128.54, 32.20) | 4–227 | — |
| 2 | Kernel | Fed-air stretch | 117.32 | (125.82, 39.68) | 357–425 | — |
| 2 | Kernel | Fed-air stretch | 115.29 | (127.17, 35.91) | 287–353 | — |
| 2 | Kernel | Fed-air stretch | 110.85 | (120.92, 43.74) | 555–621 | — |
| 2 | Run 9 | Tiny move | 7.52 | (-1.59, 42.02) | 3293–3311 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Run 9 | Tiny move | 7.78 | (-1.36, 42.02) | 3313–3331 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Run 9 | Tiny move | 8.91 | (-3.37, 42.02) | 3185–3209 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Run 9 | Tiny move | 9.97 | (-1.82, 42.02) | 3267–3291 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Run 9 | Tiny move | 10.02 | (-2.76, 42.02) | 3211–3237 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Run 9 | Short family pass | 7.45 | (-3.77, 38.92) | 6025–6041 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Run 9 | Short family pass | 7.45 | (-3.77, 38.92) | 6025–6041 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Run 9 | Short family pass | 7.46 | (-4.32, 37.83) | 5962–5980 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Run 9 | Short family pass | 7.46 | (-4.32, 37.83) | 5962–5980 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Run 9 | Short family pass | 7.54 | (-4.21, 38.20) | 5994–6011 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Run 9 | Fed-air stretch | 10.84 | (-1.82, 42.02) | 6020–6046 | — |
| 0 | Run 9 | Fed-air stretch | 10.84 | (-1.82, 42.02) | 6020–6046 | — |
| 2 | Run 9 | Fed-air stretch | 10.52 | (-2.16, 42.02) | 3239–3265 | — |
| 0 | Run 9 | Fed-air stretch | 10.42 | (-1.36, 42.02) | 6074–6098 | — |
| 1 | Run 9 | Fed-air stretch | 10.42 | (-1.36, 42.02) | 6074–6098 | — |
| 2 | Run 11 | Tiny move | 7.52 | (-1.59, 42.02) | 3293–3311 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Run 11 | Tiny move | 7.78 | (-1.36, 42.02) | 3313–3331 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Run 11 | Tiny move | 8.91 | (-3.37, 42.02) | 3185–3209 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Run 11 | Tiny move | 9.97 | (-1.82, 42.02) | 3267–3291 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 2 | Run 11 | Tiny move | 10.02 | (-2.76, 42.02) | 3211–3237 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Run 11 | Short family pass | 7.45 | (-3.77, 38.92) | 6025–6041 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Run 11 | Short family pass | 7.45 | (-3.77, 38.92) | 6025–6041 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Run 11 | Short family pass | 7.46 | (-4.32, 37.83) | 5962–5980 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Run 11 | Short family pass | 7.46 | (-4.32, 37.83) | 5962–5980 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 0 | Run 11 | Short family pass | 7.54 | (-4.21, 38.20) | 5994–6011 | reentrant mouth is narrower than a full exterior offset; progressively nested relief follows its legal tapered sides |
| 1 | Run 11 | Fed-air stretch | 10.84 | (-1.82, 42.02) | 6020–6046 | — |
| 0 | Run 11 | Fed-air stretch | 10.84 | (-1.82, 42.02) | 6020–6046 | — |
| 2 | Run 11 | Fed-air stretch | 10.52 | (-2.16, 42.02) | 3239–3265 | — |
| 0 | Run 11 | Fed-air stretch | 10.42 | (-1.36, 42.02) | 6074–6098 | — |
| 1 | Run 11 | Fed-air stretch | 10.42 | (-1.36, 42.02) | 6074–6098 | — |

### Planner work, run 9 → run 11

Stage times are wall-clock measurements. Counters describe deterministic work.

| Level | Traces | Candidate trials | Chord checks | Fields ms | Tracing ms | Checks ms | Links ms |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0 → 0 | 85 → 85 | 6674 → 6674 | 32.82 → 44.12 | 1.13 → 1.76 | 67.30 → 91.63 | 0.42 → 0.52 |
| 1 | 0 → 0 | 85 → 85 | 6674 → 6674 | 27.21 → 37.01 | 1.17 → 1.67 | 66.42 → 83.58 | 0.37 → 0.50 |
| 2 | 0 → 0 | 61 → 61 | 3634 → 3634 | 19.35 → 31.64 | 1.43 → 2.17 | 33.53 → 51.62 | 0.42 → 0.60 |
| 3 | 0 → 0 | 25 → 25 | 3220 → 3220 | 11.36 → 25.05 | 2.29 → 3.34 | 32.44 → 41.72 | 0.04 → 0.06 |
| 4 | 0 → 0 | 25 → 25 | 3220 → 3220 | 11.78 → 35.11 | 2.45 → 3.48 | 32.15 → 52.74 | 0.04 → 0.06 |
| 5 | 0 → 0 | 6 → 6 | 1470 → 1470 | 7.81 → 17.68 | 1.29 → 1.87 | 14.11 → 48.00 | 0.04 → 0.16 |
| 6 | 0 → 0 | 14 → 14 | 5013 → 5013 | 10.69 → 16.19 | 2.63 → 4.15 | 48.28 → 83.24 | 0.02 → 0.03 |

### Reachable stock and terminal checks

- L0 leaves 3 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L1 leaves 3 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L2 leaves 1 reachable planner patches. The largest is 12.14 mm² near (4.64, 41.95). the checked passes did not sweep this reachable stock.
- L3 leaves 2 reachable planner patches. The largest is 0.01 mm² near (4.55, 80.30). the checked passes did not sweep this reachable stock.
- L4 leaves 2 reachable planner patches. The largest is 0.01 mm² near (4.55, 80.30). the checked passes did not sweep this reachable stock.
- L6 leaves 4 reachable planner patches. The largest is 0.01 mm² near (119.67, 80.11). the checked passes did not sweep this reachable stock.

## Manifold

Estimated cycle 1287.69 → 1057.98 → 1065.29 s. Lateral aim 45.57°.
The kernel used release with 1 thread. The spike used release with 1 thread.
Legacy gates missed on L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11. Orderliness and tiny-motion gates missed on L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11. Independent verification passed on every level.
Run 11 recorded 0 solved interior rungs, 4 solved final wall rungs and 1 saddle detections.
Run 11 family occurrences across the level regions are corner peel (13), offset ring (10), one way offset (5), spiral→offset (11), trochoid (4), wall offset (12).

Machinist views [L0](manifold/machinist-level-0.png) · [L1](manifold/machinist-level-1.png) · [L2](manifold/machinist-level-2.png) · [L3](manifold/machinist-level-3.png) · [L4](manifold/machinist-level-4.png) · [L5](manifold/machinist-level-5.png) · [L6](manifold/machinist-level-6.png) · [L7](manifold/machinist-level-7.png) · [L8](manifold/machinist-level-8.png) · [L9](manifold/machinist-level-9.png) · [L10](manifold/machinist-level-10.png) · [L11](manifold/machinist-level-11.png).

[L6 before and after](manifold/manifold-level-6-before-after.png), [L7 before and after](manifold/manifold-level-7-before-after.png), [L5 before and after](manifold/manifold-level-5-before-after.png), [Full metrics](manifold/metrics.json).

### Legacy gates

Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, and a passing independent replay. Mold additionally requires at most the kernel lift count. Timing uses release builds with one thread.

| Level | Reversals | Short passes | Cycle s | Reachable / enclosed / total residue mm² | Lateral p95 / peak ° | Plan ms | Lifts | Finishing |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 49 → 6 → 6 | 865 → 44 → 46 | 191.36 → 144.60 → 145.71 | 40.29/36.36/118.21 → 279.11/58.80/358.81 → 277.88/57.59/357.52 | 43.5/49.5 → 43.5/50.0 → 43.5/50.0 | 507.95 → 1522.53 → 1752.74 | 91 → 54 → 56 | 0.00% → 0.00% → 0.00% |
| 1 | 20 → 1 → 1 | 428 → 18 → 18 | 127.74 → 61.22 → 61.22 | 2.55/0.00/18.41 → 5.92/0.00/27.62 → 5.92/0.00/27.62 | 44.5/49.0 → 31.5/52.5 → 31.5/52.5 | 615.22 → 172.34 → 353.55 | 52 → 3 → 3 | 0.00% → 0.13% → 0.13% |
| 2 | 112 → 101 → 101 | 950 → 119 → 121 | 188.64 → 133.61 → 134.50 | 184.54/184.54/265.27 → 261.91/261.91/348.69 → 260.71/260.71/347.41 | 43.5/51.0 → 39.0/50.0 → 39.0/50.0 | 613.84 → 2076.65 → 2295.58 | 58 → 128 → 130 | 0.00% → 0.00% → 0.00% |
| 3 | 116 → 107 → 107 | 888 → 134 → 136 | 194.09 → 161.30 → 162.39 | 190.70/190.70/271.49 → 223.45/223.45/310.22 → 222.25/222.25/308.94 | 43.5/50.0 → 39.5/50.0 → 39.5/50.0 | 624.42 → 2154.67 → 2374.75 | 46 → 142 → 144 | 0.00% → 0.00% → 0.00% |
| 4 | 13 → 0 → 0 | 39 → 6 → 8 | 14.81 → 13.56 → 14.81 | 22.93/22.93/49.27 → 27.65/27.65/53.48 → 26.45/26.45/52.21 | 38.0/48.5 → 38.5/49.0 → 38.5/49.0 | 94.61 → 20.49 → 22.15 | 0 → 8 → 10 | 0.00% → 0.00% → 0.00% |
| 5 | 105 → 101 → 101 | 869 → 115 → 115 | 192.60 → 158.06 → 158.06 | 154.79/154.79/209.24 → 216.76/216.76/277.44 → 216.76/216.76/277.44 | 43.5/50.5 → 39.0/50.0 → 39.0/50.0 | 568.48 → 1915.81 → 2116.19 | 44 → 121 → 121 | 0.00% → 0.00% → 0.00% |
| 6 | 91 → 99 → 99 | 887 → 127 → 127 | 190.53 → 185.44 → 185.44 | 188.29/188.29/242.89 → 190.03/190.03/250.71 → 190.03/190.03/250.71 | 43.5/49.0 → 39.0/50.0 → 39.0/50.0 | 552.07 → 2057.70 → 2281.70 | 32 → 133 → 133 | 0.00% → 0.00% → 0.00% |
| 7 | 83 → 97 → 97 | 733 → 115 → 115 | 150.98 → 164.80 → 164.80 | 170.37/170.37/211.15 → 217.41/217.41/262.10 → 217.41/217.41/262.10 | 40.5/49.5 → 40.5/50.0 → 40.5/50.0 | 632.80 → 1863.12 → 2010.40 | 17 → 124 → 124 | 0.00% → 0.00% → 0.00% |
| 8 | 0 → 0 → 0 | 0 → 0 → 1 | 9.75 → 8.64 → 9.39 | 0.00/0.00/15.96 → 0.00/0.00/0.04 → 0.00/0.00/15.91 | 43.5/43.5 → 43.5/49.0 → 43.5/51.5 | 29.33 → 59.54 → 21.60 | 0 → 0 → 0 | 0.00% → 0.00% → 0.19% |
| 9 | 0 → 0 → 0 | 0 → 0 → 1 | 8.68 → 8.75 → 9.49 | 0.00/0.00/15.96 → 0.00/0.00/0.04 → 0.00/0.00/15.91 | 43.5/43.5 → 43.5/49.0 → 43.5/51.5 | 28.66 → 58.69 → 20.28 | 0 → 0 → 0 | 0.00% → 0.00% → 0.19% |
| 10 | 0 → 0 → 0 | 0 → 0 → 1 | 8.79 → 8.85 → 9.60 | 0.00/0.00/15.96 → 0.00/0.00/0.04 → 0.00/0.00/15.91 | 43.5/43.5 → 43.5/49.0 → 43.5/51.5 | 31.08 → 59.49 → 22.09 | 0 → 0 → 0 | 0.00% → 0.00% → 0.19% |
| 11 | 0 → 0 → 0 | 0 → 0 → 1 | 9.73 → 9.13 → 9.87 | 0.00/0.00/15.96 → 0.00/0.00/0.04 → 0.00/0.00/15.91 | 43.5/43.5 → 43.5/49.0 → 43.5/51.5 | 31.12 → 58.62 → 20.33 | 0 → 0 → 0 | 0.00% → 0.00% → 0.19% |
| **Total** | 589 → 512 → 512 | 5659 → 678 → 690 | 1287.69 → 1057.98 → 1065.29 | 954.45/947.97/1449.78 → 1422.24/1196.01/1889.20 → 1417.40/1191.19/1947.58 | 43.5/51.0 → 43.5/52.5 → 43.5/52.5 | 4372.34 → 12019.65 → 13291.37 | 340 → 713 → 721 | 0.00% → 0.01% → 0.03% |

### Orderliness

Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the worst regional coefficient of variation. Per-region values and comparison sample counts are in the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed by the count of cutting jumps over 30°. The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks every cut-tagged chord across different passes, including chords in air.

| Level | Neighbour p95 directed/axial ° | Worst spacing CV | Adjacent pairs, early switches | Patterns/regions | Non-tangent/radius/total leads | Smoothness °/mm, jumps | Cut crossings loaded/geometric |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 58.4/53.8 → 11.3/9.4 → 11.3/9.4 | 1.220 → 2.759 → 2.759 | 743/907 (81.92%), 0 early → 61/111 (54.95%), 0 early → 63/113 (55.75%), 0 early | 7/3 inferred → 6/3 → 7/3 | 0/0/0 → 0/0/1 → 0/0/1 | 19.1/27 → 30.2/1 → 30.9/1 | 260/351 → 0/0 → 0/0 |
| 1 | 60.0/60.0 → 1.0/1.0 → 1.0/1.0 | 1.404 → 1.361 → 1.361 | 340/448 (75.89%), 11 early → 18/40 (45.00%), 0 early → 18/40 (45.00%), 0 early | 7/3 inferred → 2/2 → 2/2 | 0/0/0 → 0/0/4 → 0/0/4 | 19.1/8 → 17.4/0 → 17.4/0 | 80/127 → 0/0 → 0/0 |
| 2 | 61.2/59.9 → 16.6/14.2 → 16.6/14.2 | 1.450 → 2.714 → 2.714 | 859/979 (87.74%), 0 early → 134/165 (81.21%), 0 early → 136/167 (81.44%), 0 early | 11/4 inferred → 8/4 → 9/4 | 0/0/0 → 0/0/2 → 0/0/2 | 19.1/53 → 51.9/4 → 52.3/4 | 478/568 → 0/0 → 0/0 |
| 3 | 59.1/56.9 → 17.7/14.6 → 17.7/14.6 | 1.450 → 2.568 → 2.568 | 801/913 (87.73%), 0 early → 142/178 (79.78%), 0 early → 144/180 (80.00%), 0 early | 11/4 inferred → 9/4 → 10/4 | 0/0/0 → 0/0/2 → 0/0/2 | 19.1/63 → 52.4/10 → 52.6/10 | 535/584 → 0/0 → 0/0 |
| 4 | 180.0/82.9 → 180.0/31.8 → 180.0/20.1 | 1.219 → 1.725 → 1.717 | 29/40 (72.50%), 0 early → 6/7 (85.71%), 0 early → 8/9 (88.89%), 0 early | 2/1 inferred → 2/1 → 3/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/0 → 22.0/0 → 54.1/0 | 17/18 → 0/0 → 0/0 |
| 5 | 52.3/50.9 → 14.4/14.4 → 14.4/14.4 | 1.542 → 2.562 → 2.562 | 791/893 (88.58%), 0 early → 130/160 (81.25%), 0 early → 130/160 (81.25%), 0 early | 8/3 inferred → 7/3 → 7/3 | 0/0/0 → 0/0/2 → 0/0/2 | 19.1/44 → 51.2/11 → 51.2/11 | 458/533 → 0/0 → 0/0 |
| 6 | 52.5/52.1 → 13.9/13.9 → 13.9/13.9 | 1.450 → 2.601 → 2.601 | 796/906 (87.86%), 0 early → 130/172 (75.58%), 0 early → 130/172 (75.58%), 0 early | 8/3 inferred → 7/3 → 7/3 | 0/0/0 → 0/0/2 → 0/0/2 | 19.1/41 → 53.4/15 → 53.4/15 | 366/408 → 0/0 → 0/0 |
| 7 | 58.3/58.2 → 19.3/19.3 → 19.3/19.3 | 1.338 → 2.752 → 2.752 | 696/749 (92.92%), 0 early → 131/160 (81.88%), 0 early → 131/160 (81.88%), 0 early | 6/2 inferred → 6/2 → 6/2 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/34 → 55.7/8 → 55.7/8 | 469/514 → 0/0 → 0/0 |
| 8 | —/— → —/— → 58.6/58.6 | — → — → 0.733 | 0/0 (—), 0 early → 0/0 (—), 0 early → 1/1 (100.00%), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/0/1 | 9.0/0 → 9.2/0 → 9.6/0 | 0/0 → 0/0 → 0/0 |
| 9 | —/— → —/— → 58.6/58.6 | — → — → 0.733 | 0/0 (—), 0 early → 0/0 (—), 0 early → 1/1 (100.00%), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/0/1 | 9.0/0 → 9.2/0 → 9.6/0 | 0/0 → 0/0 → 0/0 |
| 10 | —/— → —/— → 58.6/58.6 | — → — → 0.733 | 0/0 (—), 0 early → 0/0 (—), 0 early → 1/1 (100.00%), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/0/1 | 9.0/0 → 9.2/0 → 9.6/0 | 0/0 → 0/0 → 0/0 |
| 11 | —/— → —/— → 58.6/58.6 | — → — → 0.733 | 0/0 (—), 0 early → 0/0 (—), 0 early → 1/1 (100.00%), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/0/1 | 9.0/0 → 9.2/0 → 9.6/0 | 0/0 → 0/0 → 0/0 |

### Tiny moves, short family passes, and fed air

Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their cut stretches. Short family passes are below 25% of their region's median cutting length. The reported fed-air share sums entire feed stretches whose length is more than half below 5°. The final column gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and short family passes and less than 5% fed air.

| Level | Tiny moves / mm | Short family passes | Fed-air stretches / mm / share | Fed length below 5° |
| ---: | --- | --- | --- | --- |
| 0 | 1783/3920.11 → 64 (13 recorded)/797.55 → 66 (15 recorded)/798.77 | 238 → 26 → 26 | 1373/2626.65/45.38% → 8/42.37/0.96% → 8/42.37/0.96% | 45.78% → 7.29% → 7.30% |
| 1 | 864/1796.72 → 11/113.42 → 11/113.42 | 90 → 14 → 14 | 756/3150.82/83.90% → 6/50.99/2.45% → 6/50.99/2.45% | 80.44% → 10.68% → 10.68% |
| 2 | 2008/4774.93 → 138 (19 recorded)/1118.59 → 140 (21 recorded)/1119.80 | 145 → 9 (8 recorded) → 9 (8 recorded) | 1412/2952.58/55.13% → 8/23.00/0.82% → 8/23.00/0.82% | 54.71% → 9.05% → 9.06% |
| 3 | 1898/4856.10 → 158 (23 recorded)/1174.36 → 160 (25 recorded)/1175.57 | 125 → 11 (10 recorded) → 11 (10 recorded) | 1356/3058.12/56.25% → 14/32.86/1.15% → 14/32.86/1.15% | 55.51% → 9.55% → 9.56% |
| 4 | 87/291.12 → 13 (13 recorded)/66.99 → 15 (15 recorded)/68.21 | 14 → 0 → 0 | 70/221.33/76.03% → 3/2.35/3.51% → 3/2.35/3.44% | 73.17% → 4.29% → 4.72% |
| 5 | 1845/4613.44 → 134 (2 recorded)/1081.50 → 134 (2 recorded)/1081.50 | 111 → 7 (6 recorded) → 7 (6 recorded) | 1283/2819.08/54.27% → 11/34.50/1.25% → 11/34.50/1.25% | 54.16% → 9.31% → 9.31% |
| 6 | 1888/4558.21 → 151 (6 recorded)/1130.93 → 151 (6 recorded)/1130.93 | 109 → 7 (6 recorded) → 7 (6 recorded) | 1308/2844.91/55.36% → 9/32.39/1.15% → 9/32.39/1.15% | 55.14% → 9.94% → 9.94% |
| 7 | 1578/4081.39 → 133 (12 recorded)/1057.68 → 133 (12 recorded)/1057.68 | 84 → 13 (12 recorded) → 13 (12 recorded) | 1042/2434.93/57.29% → 4/12.84/0.66% → 4/12.84/0.66% | 57.25% → 12.07% → 12.07% |
| 8 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 1 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% → 3.31% |
| 9 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 1 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% → 3.31% |
| 10 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 1 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% → 3.31% |
| 11 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 1 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.72% → 0.78% → 3.31% |

### Gate misses by level

Legacy lists show run 9 → run 11 against the kernel reference. Orderliness and tiny-motion lists show kernel → run 9 → run 11. Independent verification shows run 9 → run 11.

| Level | Legacy | Orderliness and tiny-motion | Independent verification |
| ---: | --- | --- | --- |
| 0 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | Pass → Pass |
| 1 | reversals, reachable residue, total residue, lateral p95 → reversals, reachable residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, early region switches, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity, order monotonicity, tiny moves, short family passes → spacing uniformity, order monotonicity, tiny moves, short family passes | Pass → Pass |
| 2 | reversals, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | Pass → Pass |
| 3 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | Pass → Pass |
| 4 | cycle, reachable residue, pocket residue, total residue, lateral p95 → cycle, reachable residue, pocket residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut crossings, tiny moves, short family passes, fed air → neighbour parallelism, spacing uniformity, order monotonicity → neighbour parallelism, spacing uniformity, order monotonicity | Pass → Pass |
| 5 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | Pass → Pass |
| 6 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | Pass → Pass |
| 7 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, tiny moves, short family passes | Pass → Pass |
| 8 | cycle, plan time → short passes, cycle | — → inconsistent lead radius → neighbour parallelism, spacing uniformity, short family passes | Pass → Pass |
| 9 | cycle, plan time → short passes, cycle | — → inconsistent lead radius → neighbour parallelism, spacing uniformity, short family passes | Pass → Pass |
| 10 | cycle, plan time → short passes, cycle | — → inconsistent lead radius → neighbour parallelism, spacing uniformity, short family passes | Pass → Pass |
| 11 | cycle, plan time → short passes, cycle | — → inconsistent lead radius → neighbour parallelism, spacing uniformity, short family passes | Pass → Pass |

### Largest fed-air and shortest feed offenders

Up to five entries per planner and diagnostic. Coordinates are in chart millimetres. Chord numbers index the destination point in the original path.

| Level | Planner | Diagnostic | Length mm | Chart coordinates | Chords | Recorded reason |
| ---: | --- | --- | --- | --- | --- | --- |
| 1 | Kernel | Tiny move | 0.0038 | (22.82, -4.35) | 1648–1648 | — |
| 1 | Kernel | Tiny move | 0.0038 | (27.19, -4.35) | 1984–1984 | — |
| 1 | Kernel | Tiny move | 0.0048 | (64.36, 70.34) | 1892–1892 | — |
| 1 | Kernel | Tiny move | 0.0048 | (65.23, 70.34) | 1895–1895 | — |
| 1 | Kernel | Tiny move | 0.0048 | (68.72, 70.34) | 1904–1904 | — |
| 7 | Kernel | Short family pass | 0.0121 | (31.57, 46.88) | 3862–3862 | — |
| 7 | Kernel | Short family pass | 0.0125 | (28.53, 32.00) | 1278–1278 | — |
| 6 | Kernel | Short family pass | 0.0185 | (51.08, 25.87) | 8491–8491 | — |
| 7 | Kernel | Short family pass | 0.0204 | (31.38, 46.68) | 3840–3840 | — |
| 7 | Kernel | Short family pass | 0.0224 | (28.61, 31.79) | 1262–1262 | — |
| 1 | Kernel | Fed-air stretch | 890.89 | (35.74, 27.43) | 2766–3291 | — |
| 1 | Kernel | Fed-air stretch | 372.13 | (108.43, 27.99) | 4–190 | — |
| 1 | Kernel | Fed-air stretch | 70.14 | (54.34, 71.82) | 1759–1759 | — |
| 1 | Kernel | Fed-air stretch | 58.20 | (66.21, 74.53) | 1820–1820 | — |
| 0 | Kernel | Fed-air stretch | 52.82 | (108.42, 43.95) | 1095–1107 | — |
| 3 | Run 9 | Tiny move | 0.0200 | (84.45, 37.00) | 5847–5847 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 4 | Run 9 | Tiny move | 0.0200 | (84.45, 37.00) | 41–41 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 0 | Run 9 | Tiny move | 0.0212 | (84.45, 37.00) | 5220–5220 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 2 | Run 9 | Tiny move | 0.0221 | (84.45, 37.00) | 5226–5226 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 6 | Run 9 | Tiny move | 0.0967 | (50.18, 48.82) | 6463–6463 | — |
| 7 | Run 9 | Short family pass | 0.27 | (51.80, 49.63) | 6568–6568 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 2 | Run 9 | Short family pass | 0.27 | (31.15, 48.95) | 2319–2319 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 6 | Run 9 | Short family pass | 0.27 | (32.61, 49.29) | 3056–3056 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 2 | Run 9 | Short family pass | 0.27 | (31.26, 49.19) | 2325–2325 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 3 | Run 9 | Short family pass | 0.27 | (50.43, 50.00) | 5795–5795 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 1 | Run 9 | Fed-air stretch | 18.86 | (31.39, 37.42) | 321–366 | — |
| 1 | Run 9 | Fed-air stretch | 11.08 | (-3.42, 73.28) | 2555–2584 | — |
| 0 | Run 9 | Fed-air stretch | 9.74 | (-4.82, 75.75) | 6641–6666 | — |
| 0 | Run 9 | Fed-air stretch | 8.22 | (-5.16, 75.85) | 6283–6304 | — |
| 0 | Run 9 | Fed-air stretch | 7.86 | (-5.29, 76.23) | 5925–5945 | — |
| 3 | Run 11 | Tiny move | 0.0200 | (84.45, 37.00) | 5847–5847 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 4 | Run 11 | Tiny move | 0.0200 | (84.45, 37.00) | 41–41 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 0 | Run 11 | Tiny move | 0.0212 | (84.45, 37.00) | 5220–5220 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 2 | Run 11 | Tiny move | 0.0221 | (84.45, 37.00) | 5226–5226 | The verified floor entry follows the reused racetrack inside a slot narrower than one stepover. |
| 6 | Run 11 | Tiny move | 0.0967 | (50.18, 48.82) | 6463–6463 | — |
| 7 | Run 11 | Short family pass | 0.27 | (51.80, 49.63) | 6568–6568 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 2 | Run 11 | Short family pass | 0.27 | (31.15, 48.95) | 2319–2319 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 6 | Run 11 | Short family pass | 0.27 | (32.61, 49.29) | 3056–3056 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 2 | Run 11 | Short family pass | 0.27 | (31.26, 49.19) | 2325–2325 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 3 | Run 11 | Short family pass | 0.27 | (50.43, 50.00) | 5795–5795 | A pinched centre tip has stock reachable from its swept flank only in a short verified advance. |
| 1 | Run 11 | Fed-air stretch | 18.86 | (31.39, 37.42) | 321–366 | — |
| 1 | Run 11 | Fed-air stretch | 11.08 | (-3.42, 73.28) | 2555–2584 | — |
| 0 | Run 11 | Fed-air stretch | 9.74 | (-4.82, 75.75) | 6654–6679 | — |
| 0 | Run 11 | Fed-air stretch | 8.22 | (-5.16, 75.85) | 6296–6317 | — |
| 0 | Run 11 | Fed-air stretch | 7.86 | (-5.29, 76.23) | 5938–5958 | — |

### Planner work, run 9 → run 11

Stage times are wall-clock measurements. Counters describe deterministic work.

| Level | Traces | Candidate trials | Chord checks | Fields ms | Tracing ms | Checks ms | Links ms |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 289 → 315 | 22949 → 23186 | 199519 → 208111 | 74.45 → 99.78 | 58.08 → 68.78 | 1276.38 → 1438.22 | 9.46 → 10.62 |
| 1 | 50 → 120 | 82 → 762 | 10628 → 24268 | 41.83 → 67.43 | 11.35 → 18.07 | 75.76 → 182.08 | 9.73 → 17.07 |
| 2 | 609 → 634 | 63880 → 64100 | 434759 → 438874 | 80.73 → 107.60 | 30.93 → 43.50 | 1726.12 → 1862.46 | 0.01 → 0.24 |
| 3 | 654 → 679 | 68747 → 68967 | 452350 → 456465 | 78.70 → 103.46 | 33.00 → 44.68 | 1790.36 → 1928.58 | 0.01 → 0.24 |
| 4 | 2 → 2 | 685 → 708 | 2166 → 2402 | 3.23 → 3.57 | 0.01 → 0.01 | 15.06 → 15.97 | 0.00 → 0.15 |
| 5 | 620 → 645 | 63889 → 64086 | 390287 → 394102 | 75.79 → 99.37 | 29.72 → 44.55 | 1587.23 → 1706.55 | 0.01 → 0.02 |
| 6 | 664 → 689 | 69344 → 69541 | 430057 → 434428 | 77.84 → 101.81 | 33.30 → 48.05 | 1704.80 → 1847.13 | 0.01 → 0.03 |
| 7 | 612 → 626 | 62450 → 62464 | 424921 → 425680 | 56.16 → 67.23 | 33.77 → 41.62 | 1562.12 → 1662.13 | 0.13 → 0.16 |
| 8 | 3 → 1 | 5 → 2 | 4143 → 153 | 20.71 → 10.16 | 0.87 → 0.02 | 34.70 → 10.72 | 0.01 → 0.00 |
| 9 | 3 → 1 | 5 → 2 | 4143 → 153 | 20.00 → 8.83 | 0.83 → 0.02 | 34.68 → 10.73 | 0.00 → 0.00 |
| 10 | 3 → 1 | 5 → 2 | 4143 → 153 | 21.01 → 10.56 | 0.82 → 0.02 | 34.43 → 10.73 | 0.00 → 0.00 |
| 11 | 3 → 1 | 5 → 2 | 4143 → 153 | 19.94 → 9.15 | 0.80 → 0.01 | 34.78 → 10.49 | 0.00 → 0.00 |

### Reachable stock and terminal checks

- L0 leaves 13 reachable planner patches. The largest is 222.28 mm² near (51.80, 66.05). candidate crosses a committed cut outside a swept-clear link.
- L0 recorded 2 × channel trochoid. centreline arc spaced by local engagement against the remaining stock.
- L0 recorded 1 × channel trochoid fallback. candidate crosses a committed cut outside a swept-clear link.
- L0 recorded 1 × channel trochoid fallback. candidate had no sustained right-side cutting.
- L0 recorded 3 × corner arc blocked. no corner fillet passed the centre, entry, and load checks.
- L0 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L0 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L0 recorded 7 × wall distance blocked. engagement above normal ceiling.
- L0 recorded 3 × wall distance blocked. no clear tangent start on distance front.
- L0 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L0 recorded 1 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L0 recorded 28 × wall distance fillet. concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung.
- L0 recorded 1 × wall distance residue fallback. a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder.
- L1 leaves 9 reachable planner patches. The largest is 11.58 mm² near (52.08, 64.36). the checked passes did not sweep this reachable stock.
- L1 recorded 2 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L1 recorded 1 × solved field saddle. discrete or bilinear gradient changes sign across the saddle.
- L1 recorded 1 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L1 recorded 48 × wall distance fillet. concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung.
- L2 leaves 25 reachable planner patches. The largest is 108.64 mm² near (41.02, 22.45). candidate crosses a committed cut outside a swept-clear link.
- L2 recorded 2 × channel trochoid. centreline arc spaced by local engagement against the remaining stock.
- L2 recorded 1 × channel trochoid fallback. candidate crosses a committed cut outside a swept-clear link.
- L2 recorded 1 × channel trochoid fallback. candidate had no sustained right-side cutting.
- L2 recorded 1 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L2 recorded 1 × pocket terminal blocked. engagement above normal ceiling.
- L2 recorded 2 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L2 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L2 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L2 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L2 checked 4 terminal pocket tips.
  - Near (37.66, 50.66). 7822 reachable planning samples remain in the tip disc, engagement deg at (31.79, 47.87) (50.500 against 50.130).
  - Near (37.65, 23.34). 7575 reachable planning samples remain in the tip disc, committed cut crossings at (32.11, 25.25) (1.000 against 0.000).
  - Near (46.37, 50.66). 5071 reachable planning samples remain in the tip disc, engagement deg at (50.44, 50.20) (50.500 against 50.130).
  - Near (46.38, 23.34). 5979 reachable planning samples remain in the tip disc, committed cut crossings at (50.86, 24.01) (1.000 against 0.000).
- L3 leaves 34 reachable planner patches. The largest is 90.02 mm² near (42.14, 22.36). candidate crosses a committed cut outside a swept-clear link.
- L3 recorded 2 × channel trochoid. centreline arc spaced by local engagement against the remaining stock.
- L3 recorded 1 × channel trochoid fallback. candidate crosses a committed cut outside a swept-clear link.
- L3 recorded 1 × channel trochoid fallback. candidate had no sustained right-side cutting.
- L3 recorded 1 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L3 recorded 1 × pocket terminal blocked. engagement above normal ceiling.
- L3 recorded 2 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L3 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L3 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L3 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L3 checked 4 terminal pocket tips.
  - Near (37.66, 50.66). 5568 reachable planning samples remain in the tip disc, committed cut crossings at (33.49, 49.99) (1.000 against 0.000).
  - Near (37.64, 23.34). 5483 reachable planning samples remain in the tip disc, committed cut crossings at (33.74, 24.95) (1.000 against 0.000).
  - Near (46.37, 50.66). 4867 reachable planning samples remain in the tip disc, engagement deg at (50.18, 50.07) (50.500 against 50.130).
  - Near (46.38, 23.34). 6269 reachable planning samples remain in the tip disc, committed cut crossings at (51.48, 23.90) (1.000 against 0.000).
- L4 leaves 2 reachable planner patches. The largest is 14.77 mm² near (84.98, 22.92). the checked passes did not sweep this reachable stock.
- L4 recorded 2 × channel trochoid. centreline arc spaced by local engagement against the remaining stock.
- L4 recorded 1 × channel trochoid fallback. candidate crosses a committed cut outside a swept-clear link.
- L4 recorded 1 × channel trochoid fallback. candidate had no sustained right-side cutting.
- L4 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L5 leaves 27 reachable planner patches. The largest is 93.64 mm² near (42.23, 22.36). engagement above normal ceiling.
- L5 recorded 3 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L5 recorded 1 × pocket terminal blocked. engagement above normal ceiling.
- L5 recorded 2 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L5 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L5 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L5 checked 4 terminal pocket tips.
  - Near (37.65, 50.66). 5643 reachable planning samples remain in the tip disc, committed cut crossings at (33.41, 50.22) (1.000 against 0.000).
  - Near (37.64, 23.34). 5519 reachable planning samples remain in the tip disc, engagement deg at (33.43, 24.22) (50.500 against 50.130).
  - Near (46.37, 50.66). 6474 reachable planning samples remain in the tip disc, committed cut crossings at (50.92, 48.26) (1.000 against 0.000).
  - Near (46.38, 23.34). 6583 reachable planning samples remain in the tip disc, committed cut crossings at (51.42, 23.76) (1.000 against 0.000).
- L6 leaves 27 reachable planner patches. The largest is 86.89 mm² near (41.77, 22.36). candidate crosses a committed cut outside a swept-clear link.
- L6 recorded 2 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L6 recorded 2 × pocket terminal blocked. engagement above normal ceiling.
- L6 recorded 2 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L6 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L6 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L6 checked 4 terminal pocket tips.
  - Near (37.64, 23.34). 5738 reachable planning samples remain in the tip disc, committed cut crossings at (33.70, 25.21) (1.000 against 0.000).
  - Near (37.64, 50.66). 6066 reachable planning samples remain in the tip disc, committed cut crossings at (32.96, 50.23) (1.000 against 0.000).
  - Near (46.38, 23.34). 5710 reachable planning samples remain in the tip disc, engagement deg at (50.64, 25.14) (50.500 against 50.130).
  - Near (46.37, 50.66). 4789 reachable planning samples remain in the tip disc, engagement deg at (50.13, 50.06) (50.500 against 50.130).
- L7 leaves 28 reachable planner patches. The largest is 101.50 mm² near (42.23, 51.61). candidate crosses a committed cut outside a swept-clear link.
- L7 recorded 1 × pocket terminal blocked. candidate crosses a committed cut outside a swept-clear link.
- L7 recorded 1 × pocket terminal blocked. engagement above normal ceiling.
- L7 recorded 2 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L7 recorded 2 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L7 checked 4 terminal pocket tips.
  - Near (37.64, 23.34). 6060 reachable planning samples remain in the tip disc, engagement deg at (32.97, 24.25) (50.500 against 50.130).
  - Near (37.64, 50.66). 6421 reachable planning samples remain in the tip disc, committed cut crossings at (32.77, 50.17) (1.000 against 0.000).
  - Near (46.38, 23.34). 6304 reachable planning samples remain in the tip disc, committed cut crossings at (51.07, 24.34) (1.000 against 0.000).
  - Near (46.38, 50.66). 6558 reachable planning samples remain in the tip disc, committed cut crossings at (50.84, 48.39) (1.000 against 0.000).
- L8 leaves 2 reachable planner patches. The largest is 9.34 mm² near (51.98, 1.64). the checked passes did not sweep this reachable stock.
- L8 recorded 1 × solved field wall. fitted contour passed live-stock chord replay.
- L9 leaves 2 reachable planner patches. The largest is 9.34 mm² near (51.98, 1.64). the checked passes did not sweep this reachable stock.
- L9 recorded 1 × solved field wall. fitted contour passed live-stock chord replay.
- L10 leaves 2 reachable planner patches. The largest is 9.34 mm² near (51.98, 1.64). the checked passes did not sweep this reachable stock.
- L10 recorded 1 × solved field wall. fitted contour passed live-stock chord replay.
- L11 leaves 2 reachable planner patches. The largest is 9.34 mm² near (51.98, 1.64). the checked passes did not sweep this reachable stock.
- L11 recorded 1 × solved field wall. fitted contour passed live-stock chord replay.

## Mold

Estimated cycle 877.67 → 860.11 → 851.11 s. Lateral aim 45.57°.
The kernel used release with 1 thread. The spike used release with 1 thread.
Legacy gates missed on L0, L1, L2, L3, L4, L5, L7, L8, L9, L10, L11, L12, L13, L14, L15, L16, L17. Orderliness and tiny-motion gates missed on L0, L1, L2, L3, L4, L5, L6, L7, L8, L9, L10, L11, L12, L13, L14, L15, L17. Independent verification passed on every level.
Run 11 recorded 0 solved interior rungs, 2 solved final wall rungs and 2 saddle detections.
Run 11 family occurrences across the level regions are corner peel (1), offset ring (6), one way offset (4), spiral→offset (10), wall offset (1).
Refinement scope applies on L0, L1, L2, L4, L5, L7, L8, L9, L10, L14, L15.

Machinist views [L0](mold/machinist-level-0.png) · [L1](mold/machinist-level-1.png) · [L2](mold/machinist-level-2.png) · [L3](mold/machinist-level-3.png) · [L4](mold/machinist-level-4.png) · [L5](mold/machinist-level-5.png) · [L6](mold/machinist-level-6.png) · [L7](mold/machinist-level-7.png) · [L8](mold/machinist-level-8.png) · [L9](mold/machinist-level-9.png) · [L10](mold/machinist-level-10.png) · [L11](mold/machinist-level-11.png) · [L12](mold/machinist-level-12.png) · [L13](mold/machinist-level-13.png) · [L14](mold/machinist-level-14.png) · [L15](mold/machinist-level-15.png) · [L16](mold/machinist-level-16.png) · [L17](mold/machinist-level-17.png).

[L12 before and after](mold/mold-level-12-before-after.png), [L13 before and after](mold/mold-level-13-before-after.png), [L11 before and after](mold/mold-level-11-before-after.png), [Full metrics](mold/metrics.json).

### Legacy gates

Each level requires zero reversals, at least 50% fewer legacy short passes, at least 20% lower estimated cycle time, no higher residue or planning time, lateral engagement p95 within 5° of aim, and a passing independent replay. Mold additionally requires at most the kernel lift count. Timing uses release builds with one thread.

| Level | Reversals | Short passes | Cycle s | Reachable / enclosed / total residue mm² | Lateral p95 / peak ° | Plan ms | Lifts | Finishing |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 17 → 6 → 6 | 31 → 3 → 3 | 11.63 → 5.61 → 5.61 | 0.00/0.00/1.18 → 0.00/0.00/0.37 → 0.00/0.00/0.37 | 41.5/48.0 → 43.5/45.5 → 43.5/45.5 | 32.27 → 46.71 → 52.31 | 2 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 1 | 15 → 6 → 6 | 25 → 0 → 0 | 10.17 → 5.75 → 5.75 | 0.00/0.00/1.21 → 0.00/0.00/0.34 → 0.00/0.00/0.34 | 42.0/48.0 → 43.0/45.5 → 43.0/45.5 | 33.32 → 46.62 → 52.17 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 2 | 17 → 8 → 8 | 29 → 11 → 11 | 9.81 → 5.52 → 5.52 | 0.00/0.00/0.94 → 0.00/0.00/0.02 → 0.00/0.00/0.02 | 42.0/48.5 → 43.5/45.5 → 43.5/45.5 | 53.61 → 26.65 → 30.24 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 3 | 34 → 8 → 8 | 339 → 8 → 8 | 173.72 → 124.49 → 124.49 | 47.29/47.29/76.79 → 147.21/107.60/185.97 → 147.21/107.60/185.97 | 44.5/49.5 → 42.0/49.0 → 42.0/49.0 | 503.21 → 254.96 → 832.11 | 104 → 10 → 10 | 0.00% → 0.00% → 0.00% |
| 4 | 17 → 9 → 9 | 24 → 0 → 0 | 8.90 → 4.88 → 4.88 | 0.00/0.00/1.49 → 0.00/0.00/0.54 → 0.00/0.00/0.54 | 42.0/48.0 → 42.5/45.5 → 42.5/45.5 | 36.94 → 29.79 → 33.63 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 5 | 12 → 7 → 7 | 44 → 0 → 0 | 8.52 → 4.25 → 4.25 | 0.00/0.00/0.97 → 0.00/0.00/0.38 → 0.00/0.00/0.38 | 43.5/48.5 → 42.5/45.5 → 42.5/45.5 | 65.78 → 27.39 → 31.42 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 6 | 0 → 0 → 0 | 14 → 1 → 1 | 87.25 → 12.02 → 12.02 | 0.00/0.00/0.00 → 0.00/0.00/0.00 → 0.00/0.00/0.00 | 45.0/48.0 → 42.5/42.5 → 42.5/42.5 | 228.36 → 51.51 → 65.87 | 25 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 7 | 6 → 9 → 9 | 59 → 0 → 0 | 8.04 → 4.78 → 4.78 | 0.00/0.00/1.51 → 0.00/0.00/0.33 → 0.00/0.00/0.33 | 44.5/49.0 → 39.5/45.5 → 39.5/45.5 | 61.71 → 29.80 → 34.12 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 8 | 13 → 4 → 4 | 237 → 0 → 0 | 14.62 → 4.13 → 4.13 | 0.00/0.00/0.47 → 0.00/0.00/0.44 → 0.00/0.00/0.44 | 44.0/48.5 → 40.5/44.5 → 40.5/44.5 | 138.70 → 17.64 → 21.11 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 9 | 13 → 7 → 7 | 153 → 0 → 0 | 11.04 → 4.14 → 4.14 | 0.01/0.01/0.55 → 0.00/0.00/0.54 → 0.00/0.00/0.54 | 42.5/47.5 → 40.0/45.5 → 40.0/45.5 | 99.68 → 12.15 → 13.71 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 10 | 11 → 4 → 4 | 57 → 0 → 0 | 6.56 → 4.02 → 4.02 | 0.01/0.01/0.69 → 0.00/0.00/0.22 → 0.00/0.00/0.22 | 43.5/47.0 → 39.0/43.5 → 39.0/43.5 | 101.14 → 8.91 → 9.34 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 11 | 39 → 0 → 0 | 759 → 19 → 19 | 218.20 → 346.94 → 346.94 | 170.89/27.63/203.84 → 419.48/33.16/463.68 → 419.48/33.16/463.68 | 45.0/50.0 → 37.5/50.0 → 37.5/50.0 | 988.08 → 1295.65 → 1697.13 | 109 → 67 → 67 | 0.00% → 0.00% → 0.00% |
| 12 | 29 → 0 → 0 | 527 → 9 → 9 | 180.37 → 282.31 → 282.31 | 122.62/0.00/193.46 → 184.90/0.00/255.74 → 184.90/0.00/255.74 | 44.5/49.0 → 37.5/56.5 → 37.5/56.5 | 3557.39 → 1015.78 → 1394.74 | 75 → 33 → 33 | 0.00% → 0.08% → 0.08% |
| 13 | 22 → 0 → 0 | 312 → 4 → 1 | 95.77 → 28.62 → 18.88 | 5.33/5.33/40.61 → 5.64/5.64/67.97 → 5.64/5.64/68.04 | 43.5/47.0 → 36.5/56.5 → 43.5/56.5 | 504.89 → 68.07 → 36.58 | 54 → 3 → 3 | 0.00% → 0.01% → 0.18% |
| 14 | 19 → 0 → 0 | 38 → 0 → 0 | 14.74 → 6.31 → 6.31 | 3.32/3.32/3.99 → 5.11/5.11/6.68 → 5.11/5.11/6.68 | 11.5/44.5 → 0.0/0.0 → 0.0/0.0 | 87.42 → 1.08 → 1.22 | 7 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 15 | 0 → 0 → 0 | 0 → 0 → 0 | 7.12 → 6.91 → 6.91 | 0.79/0.79/2.29 → 0.79/0.79/2.29 → 0.79/0.79/2.29 | 0.0/0.0 → 0.0/0.0 → 0.0/0.0 | 77.40 → 0.74 → 0.78 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 16 | 0 → 0 → 0 | 0 → 0 → 0 | 0.00 → 0.00 → 0.00 | 0.00/0.00/209.57 → 0.00/0.00/209.57 → 0.00/0.00/209.57 | 0.0/0.0 → 0.0/0.0 → 0.0/0.0 | — → 4.74 → 5.20 | 0 → 0 → 0 | 0.00% → 0.00% → 0.00% |
| 17 | 0 → 0 → 0 | 0 → 0 → 1 | 11.22 → 9.41 → 10.16 | 0.00/0.00/41.76 → 0.00/0.00/6.18 → 0.00/0.00/41.69 | 43.5/43.5 → 43.5/49.5 → 43.5/51.5 | 195.88 → 64.87 → 24.97 | 0 → 0 → 0 | 0.00% → 0.00% → 0.17% |
| **Total** | 264 → 68 → 68 | 2648 → 55 → 53 | 877.67 → 860.11 → 851.11 | 350.27/84.39/781.34 → 763.14/152.31/1201.26 → 763.14/152.31/1236.84 | 44.5/50.0 → 41.5/56.5 → 42.0/56.5 | 6943.03 → 3003.05 → 4336.66 | 376 → 113 → 113 | 0.00% → 0.03% → 0.03% |

### Orderliness

Directed headings use the full circle. Axial headings fold into 180°. The spacing column is the worst regional coefficient of variation. Per-region values and comparison sample counts are in the full metrics. Adjacent pairs use a 1.5-stepover radius. Pattern counts sum distinct families within each region. Lead columns show the non-tangent, inconsistent-radius, and inspected totals. A heading jump above 15° fails lead tangency. Smoothness shows p99 heading change per mm followed by the count of cutting jumps over 30°. The gates allow directed p95 up to 10° and spacing CV up to 0.15. They require at least 90% adjacent pairs, one unexcepted family per region, zero run-6-style loaded cut crossings, and zero unexcepted early switches, lead violations, or cutting jumps. The supplemental geometric crossing count checks every cut-tagged chord across different passes, including chords in air.

| Level | Neighbour p95 directed/axial ° | Worst spacing CV | Adjacent pairs, early switches | Patterns/regions | Non-tangent/radius/total leads | Smoothness °/mm, jumps | Cut crossings loaded/geometric |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 96.1/80.9 → 6.7/6.7 → 6.7/6.7 | 0.496 → 1.400 → 1.400 | 24/32 (75.00%), 0 early → 8/8 (100.00%), 0 early → 8/8 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/4 → 23.1/0 → 23.1/0 | 22/22 → 0/0 → 0/0 |
| 1 | 50.8/50.8 → 2.9/2.9 → 2.9/2.9 | 0.481 → 1.366 → 1.366 | 22/25 (88.00%), 0 early → 6/6 (100.00%), 0 early → 6/6 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/3 → 21.4/0 → 21.4/0 | 20/20 → 0/0 → 0/0 |
| 2 | 81.7/77.0 → 10.2/10.2 → 10.2/10.2 | 0.507 → 0.573 → 0.573 | 25/29 (86.21%), 0 early → 15/15 (100.00%), 0 early → 15/15 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/4 → 22.2/0 → 22.2/0 | 18/19 → 0/0 → 0/0 |
| 3 | 60.0/58.9 → 0.4/0.4 → 0.4/0.4 | 1.421 → 2.206 → 2.206 | 292/403 (72.46%), 0 early → 46/50 (92.00%), 0 early → 46/50 (92.00%), 0 early | 7/3 inferred → 4/2 → 4/2 | 0/0/0 → 0/0/1 → 0/0/1 | 19.1/7 → 14.6/0 → 14.6/0 | 71/134 → 0/0 → 0/0 |
| 4 | 84.4/77.8 → 3.0/3.0 → 3.0/3.0 | 0.636 → 0.633 → 0.633 | 20/25 (80.00%), 0 early → 3/3 (100.00%), 0 early → 3/3 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/6 → 23.5/0 → 23.5/0 | 49/49 → 0/0 → 0/0 |
| 5 | 45.0/42.5 → 4.1/4.1 → 4.1/4.1 | 0.659 → 0.773 → 0.773 | 37/44 (84.09%), 0 early → 2/2 (100.00%), 0 early → 2/2 (100.00%), 0 early | 3/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/3 → 25.9/0 → 25.9/0 | 17/17 → 0/0 → 0/0 |
| 6 | 18.3/18.3 → 0.0/0.0 → 0.0/0.0 | 1.221 → 0.065 → 0.065 | 58/58 (100.00%), 0 early → 13/13 (100.00%), 0 early → 13/13 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 9.5/4 → 0.0/0 → 0.0/0 | 0/19 → 0/0 → 0/0 |
| 7 | 58.3/58.3 → 2.6/2.6 → 2.6/2.6 | 1.166 → 1.524 → 1.524 | 55/58 (94.83%), 0 early → 3/3 (100.00%), 0 early → 3/3 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.9/3 → 46.4/0 → 46.4/0 | 10/10 → 0/0 → 0/0 |
| 8 | 49.1/49.1 → 5.8/5.8 → 5.8/5.8 | 1.790 → 1.551 → 1.551 | 229/236 (97.03%), 0 early → 1/1 (100.00%), 0 early → 1/1 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/0 → 48.6/0 → 48.6/0 | 88/90 → 0/0 → 0/0 |
| 9 | 60.0/60.0 → 3.3/3.3 → 3.3/3.3 | 1.420 → 1.429 → 1.429 | 148/152 (97.37%), 0 early → 2/2 (100.00%), 0 early → 2/2 (100.00%), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/0 → 52.4/0 → 52.4/0 | 82/83 → 0/0 → 0/0 |
| 10 | 71.6/71.1 → 7.0/7.0 → 7.0/7.0 | 0.858 → 1.515 → 1.515 | 56/56 (100.00%), 0 early → 1/1 (100.00%), 0 early → 1/1 (100.00%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/0 → 0/0/0 | 19.1/0 → 95.1/0 → 95.1/0 | 27/27 → 0/0 → 0/0 |
| 11 | 63.0/60.0 → 5.4/5.4 → 5.4/5.4 | 1.468 → 1.436 → 1.436 | 671/808 (83.04%), 0 early → 48/143 (33.57%), 0 early → 48/143 (33.57%), 0 early | 4/2 inferred → 4/2 → 4/2 | 0/0/0 → 0/0/14 → 0/0/14 | 9.5/19 → 17.4/0 → 17.4/0 | 148/213 → 0/0 → 0/0 |
| 12 | 67.4/65.0 → 5.4/5.4 → 5.4/5.4 | 1.786 → 1.176 → 1.176 | 455/573 (79.41%), 0 early → 46/123 (37.40%), 0 early → 46/123 (37.40%), 0 early | 2/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/0/23 → 0/0/23 | 9.5/18 → 17.4/0 → 17.4/0 | 61/158 → 0/0 → 0/0 |
| 13 | 180.0/45.0 → 4.9/1.5 → 180.0/50.9 | 1.093 → 1.191 → 0.681 | 206/320 (64.38%), 0 early → 3/6 (50.00%), 0 early → 2/2 (100.00%), 0 early | 4/2 inferred → 2/2 → 2/2 | 0/0/0 → 0/0/2 → 0/0/1 | 18.0/5 → 9.6/0 → 11.8/0 | 95/135 → 0/0 → 0/0 |
| 14 | 180.0/35.1 → —/— → —/— | 1.031 → — → — | 34/39 (87.18%), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 2/1 inferred → 0/0 → 0/0 | 0/0/0 → 0/0/0 → 0/0/0 | 218.9/4 → —/0 → —/0 | 20/37 → 0/0 → 0/0 |
| 15 | —/— → —/— → —/— | — → — → — | 0/0 (—), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 0/0 → 0/0 → 0/0 | 0/0/0 → 0/0/0 → 0/0/0 | —/0 → —/0 → —/0 | 0/0 → 0/0 → 0/0 |
| 16 | —/— → —/— → —/— | — → — → — | 0/0 (—), 0 early → 0/0 (—), 0 early → 0/0 (—), 0 early | 0/0 → 0/0 → 0/0 | 0/0/0 → 0/0/0 → 0/0/0 | —/0 → —/0 → —/0 | 0/0 → 0/0 → 0/0 |
| 17 | —/— → —/— → 58.6/58.6 | — → — → 0.731 | 0/0 (—), 0 early → 0/0 (—), 0 early → 1/1 (100.00%), 0 early | 1/1 inferred → 1/1 → 1/1 | 0/0/0 → 0/1/1 → 0/0/1 | 9.0/0 → 9.2/0 → 9.4/0 | 0/0 → 0/0 → 0/0 |

### Tiny moves, short family passes, and fed air

Tiny moves measure uninterrupted feed stretches under three tool diameters. Tangent leads join their cut stretches. Short family passes are below 25% of their region's median cutting length. The reported fed-air share sums entire feed stretches whose length is more than half below 5°. The final column gives the share of all fed length measured below 5°. The gates require zero unexcepted tiny moves and short family passes and less than 5% fed air.

| Level | Tiny moves / mm | Short family passes | Fed-air stretches / mm / share | Fed length below 5° |
| ---: | --- | --- | --- | --- |
| 0 | 55/225.43 → 0/0.00 → 0/0.00 | 5 → 1 → 1 | 47/154.83/35.32% → 0/0.00/0.00% → 0/0.00/0.00% | 35.40% → 12.15% → 12.15% |
| 1 | 38/187.93 → 0/0.00 → 0/0.00 | 5 → 0 → 0 | 32/125.12/32.84% → 0/0.00/0.00% → 0/0.00/0.00% | 32.27% → 12.63% → 12.63% |
| 2 | 45/179.21 → 0/0.00 → 0/0.00 | 7 → 0 → 0 | 38/118.97/35.12% → 0/0.00/0.00% → 0/0.00/0.00% | 33.37% → 13.40% → 13.40% |
| 3 | 714/2176.28 → 13/154.71 → 13/154.71 | 129 → 7 → 7 | 573/1381.53/25.63% → 5/119.05/2.68% → 5/119.05/2.68% | 25.65% → 10.27% → 10.27% |
| 4 | 50/182.66 → 0/0.00 → 0/0.00 | 1 → 0 → 0 | 37/108.91/41.46% → 0/0.00/0.00% → 0/0.00/0.00% | 42.87% → 14.73% → 14.73% |
| 5 | 80/166.62 → 0/0.00 → 0/0.00 | 9 → 0 → 0 | 73/129.71/57.57% → 0/0.00/0.00% → 0/0.00/0.00% | 55.77% → 18.81% → 18.81% |
| 6 | 73/877.18 → 14/395.69 → 14/395.69 | 4 → 0 → 0 | 95/3099.05/93.89% → 1/21.32/5.39% → 1/21.32/5.39% | 91.33% → 31.62% → 31.62% |
| 7 | 122/138.42 → 0/0.00 → 0/0.00 | 14 → 0 → 0 | 90/86.51/62.50% → 0/0.00/0.00% → 0/0.00/0.00% | 60.43% → 36.69% → 36.69% |
| 8 | 473/255.14 → 0/0.00 → 0/0.00 | 16 → 0 → 0 | 399/217.07/85.08% → 0/0.00/0.00% → 0/0.00/0.00% | 82.78% → 23.16% → 23.16% |
| 9 | 305/171.86 → 0/0.00 → 0/0.00 | 29 → 0 → 0 | 234/139.15/80.97% → 0/0.00/0.00% → 0/0.00/0.00% | 78.60% → 19.13% → 19.13% |
| 10 | 107/67.42 → 1/20.67 → 1/20.67 | 9 → 0 → 0 | 84/49.79/73.85% → 0/0.00/0.00% → 0/0.00/0.00% | 69.93% → 23.83% → 23.83% |
| 11 | 1563/3197.19 → 34 (11 recorded)/372.38 → 34 (11 recorded)/372.38 | 170 → 17 (2 recorded) → 17 (2 recorded) | 1157/1935.50/35.69% → 13/116.07/1.00% → 13/116.07/1.00% | 36.58% → 7.62% → 7.62% |
| 12 | 1142/3027.62 → 10/208.59 → 10/208.59 | 89 → 9 → 9 | 864/2459.39/49.20% → 4/380.45/3.86% → 4/380.45/3.86% | 49.85% → 9.88% → 9.88% |
| 13 | 600/1104.44 → 11 (7 recorded)/76.76 → 7 (7 recorded)/55.95 | 104 → 0 → 1 | 539/1022.44/55.33% → 4/20.81/2.20% → 0/0.00/0.00% | 56.94% → 2.97% → 2.64% |
| 14 | 100/184.87 → 5/28.08 → 5/28.08 | 2 → 0 → 0 | 81/112.38/60.79% → 0/0.00/0.00% → 0/0.00/0.00% | 61.91% → 2.00% → 2.00% |
| 15 | 6/28.03 → 6/28.03 → 6/28.03 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.66% → 2.66% → 2.66% |
| 16 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 0 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 0.00% → 0.00% → 0.00% |
| 17 | 0/0.00 → 0/0.00 → 0/0.00 | 0 → 0 → 1 | 0/0.00/0.00% → 0/0.00/0.00% → 0/0.00/0.00% | 2.46% → 0.34% → 2.85% |

### Gate misses by level

Legacy lists show run 9 → run 11 against the kernel reference. Orderliness and tiny-motion lists show kernel → run 9 → run 11. Independent verification shows run 9 → run 11.

| Level | Legacy | Orderliness and tiny-motion | Independent verification |
| ---: | --- | --- | --- |
| 0 | reversals, plan time → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity, short family passes → spacing uniformity, short family passes | Pass → Pass |
| 1 | reversals, plan time → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity → spacing uniformity | Pass → Pass |
| 2 | reversals → reversals | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → neighbour parallelism, spacing uniformity → neighbour parallelism, spacing uniformity | Pass → Pass |
| 3 | reversals, reachable residue, pocket residue, total residue → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → pattern count, spacing uniformity, tiny moves, short family passes → pattern count, spacing uniformity, tiny moves, short family passes | Pass → Pass |
| 4 | reversals → reversals | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity → spacing uniformity | Pass → Pass |
| 5 | reversals → reversals | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity → spacing uniformity | Pass → Pass |
| 6 | — → — | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps, tiny moves, short family passes, fed air → tiny moves, fed air → tiny moves, fed air | Pass → Pass |
| 7 | reversals, lateral p95 → reversals, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity → spacing uniformity | Pass → Pass |
| 8 | reversals, lateral p95 → reversals, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, cut crossings, tiny moves, short family passes, fed air → spacing uniformity → spacing uniformity | Pass → Pass |
| 9 | reversals, lateral p95 → reversals, lateral p95 | neighbour parallelism, spacing uniformity, cut crossings, tiny moves, short family passes, fed air → spacing uniformity → spacing uniformity | Pass → Pass |
| 10 | reversals, lateral p95 → reversals, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, cut crossings, tiny moves, short family passes, fed air → spacing uniformity, tiny moves → spacing uniformity, tiny moves | Pass → Pass |
| 11 | cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity, order monotonicity, tiny moves, short family passes → spacing uniformity, order monotonicity, tiny moves, short family passes | Pass → Pass |
| 12 | cycle, reachable residue, total residue, lateral p95 → cycle, reachable residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity, order monotonicity, tiny moves, short family passes → spacing uniformity, order monotonicity, tiny moves, short family passes | Pass → Pass |
| 13 | reachable residue, pocket residue, total residue, lateral p95 → reachable residue, pocket residue, total residue | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → spacing uniformity, order monotonicity, tiny moves → neighbour parallelism, spacing uniformity, short family passes | Pass → Pass |
| 14 | reachable residue, pocket residue, total residue, lateral p95 → reachable residue, pocket residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings, tiny moves, short family passes, fed air → tiny moves → tiny moves | Pass → Pass |
| 15 | cycle, lateral p95 → cycle, lateral p95 | tiny moves → tiny moves → tiny moves | Pass → Pass |
| 16 | lateral p95, plan time → lateral p95, plan time | — → — → — | Pass → Pass |
| 17 | cycle → short passes, cycle | — → inconsistent lead radius → neighbour parallelism, spacing uniformity, short family passes | Pass → Pass |

### Largest fed-air and shortest feed offenders

Up to five entries per planner and diagnostic. Coordinates are in chart millimetres. Chord numbers index the destination point in the original path.

| Level | Planner | Diagnostic | Length mm | Chart coordinates | Chords | Recorded reason |
| ---: | --- | --- | --- | --- | --- | --- |
| 13 | Kernel | Tiny move | 0.0012 | (118.34, 7.68) | 1580–1580 | — |
| 15 | Kernel | Tiny move | 0.0035 | (94.00, 20.00) | 46–46 | — |
| 15 | Kernel | Tiny move | 0.0035 | (80.00, 20.00) | 48–48 | — |
| 15 | Kernel | Tiny move | 0.0035 | (80.00, 20.00) | 44–44 | — |
| 13 | Kernel | Tiny move | 0.0043 | (8.04, -4.34) | 1442–1442 | — |
| 8 | Kernel | Short family pass | 0.0079 | (81.99, 54.78) | 595–595 | — |
| 8 | Kernel | Short family pass | 0.0084 | (83.03, 54.58) | 559–559 | — |
| 10 | Kernel | Short family pass | 0.0085 | (81.70, 53.12) | 754–754 | — |
| 8 | Kernel | Short family pass | 0.0087 | (79.28, 51.46) | 738–738 | — |
| 7 | Kernel | Short family pass | 0.0090 | (82.66, 55.36) | 515–515 | — |
| 6 | Kernel | Fed-air stretch | 511.14 | (117.79, -0.65) | 4–319 | — |
| 12 | Kernel | Fed-air stretch | 413.96 | (64.18, 88.71) | 4–195 | — |
| 6 | Kernel | Fed-air stretch | 124.12 | (1.04, 53.93) | 587–658 | — |
| 6 | Kernel | Fed-air stretch | 120.25 | (3.64, 49.74) | 815–885 | — |
| 6 | Kernel | Fed-air stretch | 115.40 | (3.15, 56.32) | 673–739 | — |
| 15 | Run 9 | Tiny move | 0.0035 | (94.00, 20.00) | 43–43 | — |
| 15 | Run 9 | Tiny move | 0.0035 | (80.00, 20.00) | 45–45 | — |
| 15 | Run 9 | Tiny move | 0.0035 | (80.00, 20.00) | 41–41 | — |
| 14 | Run 9 | Tiny move | 0.0143 | (94.01, 20.00) | 40–40 | — |
| 14 | Run 9 | Tiny move | 0.0143 | (79.99, 20.00) | 38–38 | — |
| 11 | Run 9 | Short family pass | 0.21 | (94.00, 19.77) | 118–118 | The slotted racetrack is narrower than one stepover and its end stock requires a separate short climb advance. |
| 11 | Run 9 | Short family pass | 0.21 | (80.00, 20.23) | 129–129 | The slotted racetrack is narrower than one stepover and its end stock requires a separate short climb advance. |
| 12 | Run 9 | Short family pass | 0.37 | (42.18, 81.96) | 12893–12893 | — |
| 12 | Run 9 | Short family pass | 0.37 | (48.47, 82.07) | 23574–23574 | — |
| 3 | Run 9 | Short family pass | 0.75 | (4.49, 83.89) | 2667–2668 | — |
| 12 | Run 9 | Fed-air stretch | 180.37 | (5.68, 40.86) | 28528–29016 | — |
| 12 | Run 9 | Fed-air stretch | 175.58 | (5.37, 40.05) | 28022–28498 | — |
| 3 | Run 9 | Fed-air stretch | 89.05 | (-5.98, 40.65) | 532–769 | — |
| 6 | Run 9 | Fed-air stretch | 21.32 | (33.85, 40.83) | 1113–1169 | — |
| 11 | Run 9 | Fed-air stretch | 17.44 | (116.39, 88.67) | 33684–33730 | — |
| 15 | Run 11 | Tiny move | 0.0035 | (94.00, 20.00) | 43–43 | — |
| 15 | Run 11 | Tiny move | 0.0035 | (80.00, 20.00) | 45–45 | — |
| 15 | Run 11 | Tiny move | 0.0035 | (80.00, 20.00) | 41–41 | — |
| 14 | Run 11 | Tiny move | 0.0143 | (94.01, 20.00) | 40–40 | — |
| 14 | Run 11 | Tiny move | 0.0143 | (79.99, 20.00) | 38–38 | — |
| 11 | Run 11 | Short family pass | 0.21 | (94.00, 19.77) | 118–118 | The slotted racetrack is narrower than one stepover and its end stock requires a separate short climb advance. |
| 11 | Run 11 | Short family pass | 0.21 | (80.00, 20.23) | 129–129 | The slotted racetrack is narrower than one stepover and its end stock requires a separate short climb advance. |
| 12 | Run 11 | Short family pass | 0.37 | (42.18, 81.96) | 12893–12893 | — |
| 12 | Run 11 | Short family pass | 0.37 | (48.47, 82.07) | 23574–23574 | — |
| 3 | Run 11 | Short family pass | 0.75 | (4.49, 83.89) | 2667–2668 | — |
| 12 | Run 11 | Fed-air stretch | 180.37 | (5.68, 40.86) | 28528–29016 | — |
| 12 | Run 11 | Fed-air stretch | 175.58 | (5.37, 40.05) | 28022–28498 | — |
| 3 | Run 11 | Fed-air stretch | 89.05 | (-5.98, 40.65) | 532–769 | — |
| 6 | Run 11 | Fed-air stretch | 21.32 | (33.85, 40.83) | 1113–1169 | — |
| 11 | Run 11 | Fed-air stretch | 17.44 | (116.39, 88.67) | 33684–33730 | — |

### Planner work, run 9 → run 11

Stage times are wall-clock measurements. Counters describe deterministic work.

| Level | Traces | Candidate trials | Chord checks | Fields ms | Tracing ms | Checks ms | Links ms |
| ---: | --- | --- | --- | --- | --- | --- | --- |
| 0 | 4 → 11 | 56 → 63 | 4064 → 4459 | 4.14 → 4.82 | 0.08 → 0.14 | 41.33 → 45.70 | 0.00 → 0.00 |
| 1 | 3 → 10 | 55 → 62 | 4073 → 4470 | 4.01 → 4.50 | 0.05 → 0.08 | 41.58 → 46.06 | 0.00 → 0.00 |
| 2 | 3 → 11 | 29 → 32 | 2236 → 2354 | 3.70 → 4.65 | 0.10 → 0.13 | 21.83 → 23.79 | 0.00 → 0.00 |
| 3 | 80 → 135 | 343 → 693 | 13937 → 59262 | 50.70 → 103.70 | 28.68 → 38.29 | 136.22 → 620.06 | 15.87 → 17.04 |
| 4 | 3 → 13 | 40 → 43 | 2476 → 2668 | 2.83 → 3.63 | 0.04 → 0.22 | 25.86 → 28.00 | 0.00 → 0.00 |
| 5 | 2 → 9 | 32 → 39 | 2349 → 2797 | 2.46 → 2.95 | 0.11 → 0.16 | 23.89 → 26.88 | 0.00 → 0.00 |
| 6 | 26 → 33 | 14 → 14 | 1057 → 1057 | 16.29 → 23.30 | 10.08 → 13.13 | 9.05 → 9.15 | 1.49 → 1.54 |
| 7 | 2 → 9 | 41 → 48 | 2929 → 3377 | 1.85 → 2.26 | 0.06 → 0.09 | 26.92 → 30.10 | 0.00 → 0.00 |
| 8 | 2 → 9 | 24 → 31 | 1377 → 1825 | 1.85 → 2.01 | 0.15 → 0.19 | 14.44 → 16.98 | 0.00 → 0.00 |
| 9 | 2 → 9 | 31 → 33 | 967 → 1040 | 1.63 → 1.77 | 0.08 → 0.11 | 9.29 → 10.21 | 0.00 → 0.00 |
| 10 | 2 → 9 | 24 → 24 | 797 → 797 | 1.23 → 1.30 | 0.16 → 0.18 | 6.39 → 6.49 | 0.00 → 0.00 |
| 11 | 180 → 211 | 1375 → 1596 | 94767 → 114612 | 154.47 → 246.63 | 99.95 → 121.28 | 789.09 → 1021.87 | 108.94 → 117.59 |
| 12 | 142 → 199 | 486 → 958 | 79377 → 96656 | 127.15 → 209.32 | 65.20 → 83.55 | 621.24 → 833.22 | 89.19 → 107.50 |
| 13 | 5 → 3 | 232 → 240 | 3822 → 1066 | 32.33 → 15.78 | 0.93 → 0.04 | 30.10 → 18.25 | 0.01 → 0.06 |
| 14 | 2 → 2 | 0 → 0 | 0 → 0 | 0.43 → 0.48 | 0.01 → 0.01 | 0.00 → 0.00 | 0.00 → 0.00 |
| 15 | 2 → 2 | 0 → 0 | 0 → 0 | 0.33 → 0.32 | 0.01 → 0.01 | 0.00 → 0.00 | 0.00 → 0.00 |
| 16 | 0 → 0 | 0 → 0 | 0 → 0 | 4.74 → 5.20 | 0.00 → 0.00 | 0.00 → 0.00 | 0.00 → 0.00 |
| 17 | 3 → 1 | 5 → 2 | 4556 → 153 | 20.50 → 12.12 | 1.01 → 0.02 | 39.60 → 11.94 | 0.00 → 0.00 |

### Reachable stock and terminal checks

- L0 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L0 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L1 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L1 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L2 leaves 1 reachable planner patches. The largest is 0.01 mm² near (80.86, 40.64). the checked passes did not sweep this reachable stock.
- L2 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L2 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L3 leaves 11 reachable planner patches. The largest is 102.45 mm² near (86.95, 26.11). the checked passes did not sweep this reachable stock.
- L3 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L3 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L3 recorded 1 × wall distance blocked. no clear tangent start on distance front.
- L3 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L3 recorded 1 × wall distance entry fallback. the entry could not complete enough wall-distance fronts to cover the pocket.
- L3 recorded 1 × wall distance residue fallback. a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder.
- L4 leaves 5 reachable planner patches. The largest is 0.01 mm² near (91.27, 47.02). the checked passes did not sweep this reachable stock.
- L4 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L4 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L5 leaves 1 reachable planner patches. The largest is 0.01 mm² near (89.86, 58.17). the checked passes did not sweep this reachable stock.
- L5 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L5 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L6 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L6 recorded 1 × solved field saddle. discrete or bilinear gradient changes sign across the saddle.
- L7 leaves 1 reachable planner patches. The largest is 0.01 mm² near (76.64, 59.77). the checked passes did not sweep this reachable stock.
- L7 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L7 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L8 leaves 2 reachable planner patches. The largest is 0.01 mm² near (87.52, 45.14). the checked passes did not sweep this reachable stock.
- L8 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L8 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L9 leaves 3 reachable planner patches. The largest is 0.01 mm² near (88.27, 47.02). the checked passes did not sweep this reachable stock.
- L9 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L9 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L10 leaves 6 reachable planner patches. The largest is 0.01 mm² near (86.67, 46.55). the checked passes did not sweep this reachable stock.
- L10 recorded 1 × solved field blocked. no admissible cutting rung in the deterministic level-selection bracket.
- L10 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L11 leaves 40 reachable planner patches. The largest is 367.35 mm² near (50.39, 43.83). candidate crosses a committed cut outside a swept-clear link.
- L11 recorded 2 × channel trochoid fallback. candidate crosses a committed cut outside a swept-clear link.
- L11 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L11 recorded 1 × solved field saddle. discrete or bilinear gradient changes sign across the saddle.
- L11 recorded 4 × wall distance blocked. no clear tangent start on distance front.
- L11 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L11 recorded 1 × wall distance entry fallback. the wall-distance pocket left a resolved patch after its reused entry.
- L11 recorded 162 × wall distance fillet. concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung.
- L11 recorded 1 × wall distance residue fallback. a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder.
- L12 leaves 2 reachable planner patches. The largest is 92.68 mm² near (51.42, 49.92). the checked passes did not sweep this reachable stock.
- L12 recorded 3 × corner arc blocked. no corner fillet passed the centre, entry, and load checks.
- L12 recorded 1 × solved field region fallback. the incomplete solved region rolled back before starting the existing distance ladder.
- L12 recorded 152 × wall distance fillet. concave wall-distance kink rounded at 0.55 tool radii; remaining stock goes to the next rung.
- L12 recorded 1 × wall distance residue fallback. a reachable exterior patch larger than a square tool radius remained after the wall-distance ladder.
- L13 leaves 10 reachable planner patches. The largest is 10.32 mm² near (56.95, 1.64). the checked passes did not sweep this reachable stock.
- L13 recorded 2 × channel trochoid fallback. candidate crosses a committed cut outside a swept-clear link.
- L13 recorded 1 × solved field wall. fitted contour passed live-stock chord replay.
- L13 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L14 leaves 35 reachable planner patches. The largest is 1.50 mm² near (87.05, 26.02). the checked passes did not sweep this reachable stock.
- L14 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L15 leaves 19 reachable planner patches. The largest is 0.03 mm² near (79.45, 14.02). the checked passes did not sweep this reachable stock.
- L15 recorded 1 × wall distance entry fallback. reachable stock remained after the wall-distance pocket passes.
- L17 leaves 2 reachable planner patches. The largest is 10.28 mm² near (56.95, 1.64). the checked passes did not sweep this reachable stock.
- L17 recorded 1 × solved field wall. fitted contour passed live-stock chord replay.

