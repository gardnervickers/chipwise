# S5 run 41 · Standing positions at the Mold pinches

The frozen kernel generally starts on a frontier that its own preceding cuts have created. At **157 of 158** such starts on the L11 patch and **81 of 81** on L12, our snapshot still has stock inside the cutter disc. The median radial overlap there is **4.157 mm** and **6.000 mm**, respectively. Widening the list of our offered starts cannot supply those kernel conditions.

## 1 · Standing map

L11 uses the Run 39b reconstructed tracker retirement tape and its 45,777-cell component. L12 uses the planner's own pre-bite stock at source chord 15972, the first accepted bite in the isolated flags-on L12 plan. The run used the frozen L0–L11 chronological prefix, the incoming pose and the posted stock model. The L12 component has 31,802 cells. The two masks are independent snapshots.

I enumerated the whole legal centre domain at **R/64**, or **0.09375 mm**. A standing centre is clear when its complete true-radius disc intersects no live stock at this floor. I reconstructed remaining stock by clipping chronological cutter sweeps at the floor and subtracting their capsules from removable stock. Capsule polygonization used 64 subdivisions per quadrant, an inward bound with at most 0.000452 mm radial sagitta. I refined the cell-distance screen against that geometry near the cutter-radius threshold. Protected clearance is checked separately.

For the patch frontier, I used 72 headings at 5° spacing and endpoints at **R/32 and R/16** (0.1875 and 0.375 mm). The cheap measure uses the live grid, the forward half-circle in 2° bins, and probe radii R and R minus one cell. A candidate needs zero left-side engagement and right-side engagement from the bite aim of 30.382° through the normal ceiling of 50.130296°. Its legal chord has to touch the fixed leftover. The circle of possible contact extends R + R/16 from each centre. Area is counted once per target cell and attributed to the closest qualifying centre. I also report the smaller area contacted by at least one sampled aim chord.

Class A is reached from an earlier swept floor vertex by the native Run 38c chooser. The screen offers the 16 nearest eligible floor vertices and the nearest candidate in each of eight azimuth sectors, within the 4 D cap. It tests the ordinary direct fed certificate first, with the routed chooser as fallback. Every mapped frontier centre passed direct reach, so the source limit caused no negative classifications. This measures access from the existing floor history. Transfer cost from the planner's cursor is outside the census. Class B would be a clear raster island with no swept seed. Class C would be a frontier with a seeded component and no certified route or with a specific domain or protection failure. Neither B nor C occurred on these target frontiers.

| Snapshot | Legal grid centres | Clear grid centres | Clear within the target-neighbourhood screen | Leftover, mm² |
| --- | ---: | ---: | ---: | ---: |
| L11 | 654,179 | 622,255 | 2,104 | 402.337 |
| L12 | 622,314 | 600,556 | 393 | 279.510 |

| Snapshot | Frontier class | Centres | Faced area, mm² | Sampled aim-chord contact, mm² |
| --- | --- | ---: | ---: | ---: |
| L11 | A · Certified direct fed reach | 523 | 20.048 | 14.019 |
| L11 | B · Clear island | 0 | 0 | 0 |
| L11 | C · Domain, protected, stock or other reach refusal | 0 | 0 | 0 |
| L12 | A · Certified direct fed reach | 150 | 5.783 | 3.762 |
| L12 | B · Clear island | 0 | 0 | 0 |
| L12 | C · Domain, protected, stock or other reach refusal | 0 | 0 | 0 |

The exact continuous proof certified **12/12 L11** and **10/12 L12** deterministic spot-check chords. Both L12 exceptions returned unresolved. All successful proofs bound peak engagement at 45.0° and showed no left-side engagement. The cheap screen read 32–34° on L11 and 32–36° on L12. The proof peak is an upper bound. [L11 standings and proof receipts](/private/tmp/s5-run41/l11/map.json) · [L12 standings and proof receipts](/private/tmp/s5-run41/l12/map.json)

![L11 standing map](mold-l11-standing.png)

![L12 standing map](mold-l12-standing.png)

## 2 · Kernel stroke starts

A kernel stroke is a contiguous floor-cut run in the frozen kernel tape that first removes at least one fixed-mask cell on its own stock. I classified its actual start against our snapshot and against the kernel's chronological stock at that start. A run can start outside one-step reach and enter the patch later. The score counts target cells the entire run first removes. A centre already on a prior centreline has a cleared disc by exact containment, which avoids classifying the capsule polygonizer's sub-micron tangent fringe as live stock.

| Snapshot and reference stock | Certified frontier, starts / mm² | Already engaged, starts / mm² | Clear, no aim chord, starts / mm² | Clear beyond patch step, starts / mm² |
| --- | ---: | ---: | ---: | ---: |
| L11 · Our stock | 2 / 0.826 | 195 / 199.705 | 1 / 3.472 | 22 / 54.044 |
| L11 · Kernel stock | 158 / 168.565 | 0 / 0 | 40 / 35.438 | 22 / 54.044 |
| L12 · Our stock | 0 / 0 | 105 / 81.264 | 0 / 0 | 2 / 4.781 |
| L12 · Kernel stock | 81 / 60.592 | 0 / 0 | 13 / 10.160 | 13 / 15.293 |

All 220 L11 and 107 L12 starts have legal centres and protected clearance. No kernel frontier needed an island or failed-reach classification on either stock. The kernel sweeps **258.047 mm²** in the L11 mask and **86.045 mm²** in the L12 mask. On its own tape, the 158 L11 frontier starts account for 198.292 mm of contributing stroke length and the 81 L12 frontier starts for 79.907 mm. Against our tape, 157 of those 158 L11 starts are already engaged, and the remaining one is clear without an aim chord. All 81 L12 starts already engage our stock. The overlap at those mismatched starts is 4.157 mm median on L11 and the full 6.000 mm radius on L12.

The two L11 starts that do meet our frontier face only 0.826 mm² of the kernel's removal. The nearest offered stations are 0.342 and 0.064 mm away. Only the latter falls inside the half-cell-diagonal matching tolerance. L12 has no kernel start on our frontier. The stock mismatch accounts for almost all of the difference. [L11 start-level measurements](/private/tmp/s5-run41/l11/starts.json) · [L12 start-level measurements](/private/tmp/s5-run41/l12/starts.json)

## 3 · Our offered starts

The table uses `bordering_swept_starts`. At L12 this is an API census on the prebite tape. The current wavefront driver itself uses the at-commit border. Offers are at continuous XY positions. I matched an offer to its containing R/64 cell, with a maximum centre error of one half-cell diagonal (0.06629 mm), and counted unique matched grid centres. No offer coordinates coincide exactly with a mapped frontier grid centre.

| Snapshot | Offered vertices / unique XY | Class A centres offered | A faced area offered | A sampled chord area with offered centres |
| --- | ---: | ---: | ---: | ---: |
| L11 | 417 / 392 | 29 / 523 (5.5%) | 15.381 / 20.048 mm² (76.7%) | 9.598 / 14.019 mm² (68.5%) |
| L12 | 1,108 / 1,102 | 30 / 150 (20.0%) | 4.693 / 5.783 mm² (81.2%) | 3.560 / 3.762 mm² (94.6%) |

The current offers concentrate on overlapping parts of the frontier. I also measured every offered station at its actual XY with the same heading and chord screen. That check avoids discarding an aim chord because its nearest grid centre has a different load.

| Snapshot | Actual offered stations with an aim chord | Sampled contact from actual offers, mm² | Share of grid sampled contact covered by actual offers | Additional contact from adding the A grid centres, mm² |
| --- | ---: | ---: | ---: | ---: |
| L11 | 74 | 13.359 | 1,454 / 1,595 cells (91.2%) | 1.239 |
| L12 | 95 | 3.779 | 414 / 428 cells (96.7%) | 0.123 |

Actual offers cover 2,277 of 2,281 cells in the L11 grid faced envelope and 553 of 658 on L12. The missing faced envelope is 0.035 mm² on L11 and 0.923 mm² on L12. [L11 off-grid check](/private/tmp/s5-run41/l11/offers-raw-sensitivity.json) · [L12 off-grid check](/private/tmp/s5-run41/l12/offers-raw-sensitivity.json)

## 4 · Recommendation

Record the remaining bulk as a gap at these stock states. If another local experiment is needed, prioritize **a tangent arc-in** on the small measured strips with no straight frontier. Widening the start set offers less additional one-step contact and cannot reach the kernel's buried starts. The diagnostic arc used an R/2 radius, four R/16 chords, 10° tangent samples, and a legal, climb-only, roughly nondecreasing cheap load from clear to aim. It credits a start only after the Run 38c removal-free reach check. The arc numbers are a cheap engagement screen for a future test. Continuous certification and whole-stroke yield remain to be measured.

| Potential coverage on current stock | L11, mm² | L12, mm² |
| --- | ---: | ---: |
| Add all reachable frontier centres, additional sampled aim-chord contact over actual offers | 1.239 | 0.123 |
| Arc-in screen, contact outside both the A grid envelope and the actual offered envelope | 5.792 | 0.527 |
| Outside existing offered contact, added grid contact and the arc-only screen, record as gap | 381.946 | 275.080 |

The arc-only area using the grid alone is 6.434 and 0.615 mm². Extending credit to any arc contact missed by sampled grid chords gives 7.998 and 1.160 mm² before accounting for the actual offered stations. I used the smaller disjoint areas in the recommendation table. [L11 arc screen](/private/tmp/s5-run41/l11/arcs.json) · [L12 arc screen](/private/tmp/s5-run41/l12/arcs.json)

The measurements are for the supplied snapshots. Earlier stock removal could expose other standing places. The kernel comparison shows why transferring its positions directly cannot resolve the remaining gap.

## Scope

HEAD 736b1222. The capture, grid tools and chooser calls ran in scratch. No planner source, production source, default flag or checked-in test was changed. Targeted jobs were serial under `nice -n 15`, `CARGO_BUILD_JOBS=4`, `cargo -j 4`, `RUST_TEST_THREADS=4`, and one Rayon thread. No sample matrix, coupon matrix or parity suite ran.
