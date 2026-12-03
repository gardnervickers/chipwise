# S5 run 15b

Links, arrival recovery, ordering prices and posted replay audit on the run 14b
front code. All samples used one parameter set and one planner thread.
CycleSplit and CuttingQuality are the production measurements. Lift counts
use the historical independent in-level definition so they can be compared
with the 14b report. They count a transfer between cuts once, including when
its ascent, transfer and descent have mixed feeds.

## Production results

Each arrow reads kernel → run 14b → run 15b. Link classes are tangent
continuation or lead / floor fed / floor rapid / elevated transfer groups.
Kernel class counts come from contiguous motion groups in the dumped kernel
paths. The dump has no kernel tangent tags. S5 classes come from the tagged
paths with adjacent spans of the same kind coalesced across certificate
boundaries after applying the emitted inter-level transfers. Class counts include
access and exits, so the elevated class
count differs from the in-level lift count. Omitted chords are measured
against the corresponding S5 input plan. The kernel supplies the reference.

| Sample | Cycle s | Cutting s | Fed links s | Rapid s | Entry s | Lifts | Link classes T/F/R/L | Fed contact mm / moves | Wrong direction mm | Rapid collisions | Omitted chords | Link-side planning s | Total planning s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 1342.30 → 449.80 → 472.29 | 718.47 → 367.68 → 375.62 | 478.32 → 0.00 → 39.71 | 144.29 → 82.12 → 56.96 | 1.21 → 0.00 → 0.00 | 424 → 44 → 17 | —/2169/0/431 → 180/0/52/58 → 180/46/92/25 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 → 0.000 → 0.000 | 0 → 0 → 0 | ref. → 201 → 2 | — → 0.091 → 0.472 | 3.277 → 1.528 → 6.736 |
| Manifold | 2601.60 → 2359.53 → 2140.16 | 1339.35 → 1380.08 → 1387.09 | 748.09 → 0.56 → 233.09 | 96.75 → 562.71 → 103.80 | 417.40 → 416.19 → 416.19 | 340 → 876 → 320 | —/5514/0/352 → 12/0/0/895 → 14/595/37/333 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 → 0.000 → 0.000 | 0 → 0 → 0 | ref. → 285 → 12 | — → 0.280 → 0.804 | 4.372 → 25.945 → 19.888 |
| Mold | 1720.45 → 2472.39 → 2789.33 | 922.71 → 1903.59 → 2160.20 | 424.04 → 2.02 → 260.67 | 118.61 → 312.52 → 114.19 | 255.09 → 254.26 → 254.26 | 376 → 374 → 235 | —/2490/0/393 → 18/4/6/392 → 41/252/145/253 | 0.000 / 0 → 0.000 / 0 → 0.000 / 0 | 0.000 → 0.000 → 0.000 | 0 → 0 → 0 | ref. → 50 → 1 | — → 0.306 → 2.541 | 6.943 → 16.333 → 13.682 |

The kernel plan time comes from the archived 14b comparison. No kernel
link-stage split was recorded there. Link-side time includes posting-model
preparation, front-stage link/entry/order work, and the final certifier
excluding its cut engagement replay. Total includes discarded front trials.
The table uses the run that generated the replay paths. A second sequential
run reproduced the path and tags byte for byte after canonical JSON
serialization. [Timing receipts](plan-times.json)

## Stay-down routing and retracts

The certifier commits only emitted cutting and entry sweeps to the same
cylindrical column history carried forward across levels. It tries tangent
continuation first, then deterministic any-angle A* over the available
radius-plus-0.05 mm raster. The lattice is radius/4 mm and bounded to 1,200
iterations per search and 40,000 expansions per level. Visibility
shortcutting removes stop blocks. The emitted chords are checked again.
The bounded raster search can miss narrow or long continuous-space routes.

A fed route can also reuse an exact cut, prove the strip between cleared
endpoint disks, or leave a blank face along its outward normal. The last
case only shrinks the part of the cutter disk intersecting the blank. These
boundary proofs do not grant rapid margin. Both route and lift candidates
are priced by the posted G61 linear-block timing at the operation feeds and
machine limits. A certified route can lose on time when extra blocks
outweigh the saved lift.

The adaptive kernel enables air links and uses zero configured stock margin.
The shared minimum lift uses one common Z, checks the complete lateral chord
against stock and fixed geometry, and separately certifies the release and
axial approach. Rapid promotion also needs the execution margin and must
respect the original stock bound unless its override is enabled. In-piece
boundary-touching legs stay fed. The spike follows those rules for new
routes with a one-millimetre minimum lift, the actual swept-column height,
and a 0.05 mm rapid allowance. It prices a detour on a lower cleared shelf
when the endpoints allow one. It retains source native entry clearances and
the final terminal exit. Inter-level transfers use the stock snapshot taken
before the destination level and replace the independent fragments' synthetic
park and initial air-only descent when the new transfer certifies. An explicit clearance choice takes
precedence over automatic clearance for a full retract. [Adaptive options](../../../../../crates/chipwise-ops-prismatic/src/adaptive.rs#L60) · [Minimum lift](../../../../../crates/chipwise-camcore/src/link/links.rs#L808) · [Rapid margin and bound](../../../../../crates/chipwise-camcore/src/link/check.rs#L498) · [Fed axial legs](../../../../../crates/chipwise-camcore/src/link/in_piece.rs#L337) · [Clearance override](../../../../../crates/chipwise-camcore/src/link/clearance.rs#L228)

The lift receipts give the original destination-chord indices, chart
locations, chosen transit height and failure points. A failed certificate
means the inflated cutter sweep did not pass its proof at the logged
location. A slower route includes both exact-stop time estimates. Axial access
changes Z to reach a native entry or the next level.

| Sample | Logged reasons for ascents | Lower shelf detours | Remaining-lift receipt |
| --- | --- | --- | --- |
| Bracket | route slower than lift 17, inter level axial access 6, terminal safe clearance 1 | 0 | [CSV](bracket/remaining-lifts.csv) |
| Manifold | certificate failed 198, route slower than lift 114, inter level axial access 11, axial access required 8, terminal safe clearance 1 | 2 | [CSV](manifold/remaining-lifts.csv) |
| Mold | route slower than lift 158, certificate failed 75, inter level axial access 16, axial access required 2, terminal safe clearance 1 | 1 | [CSV](mold/remaining-lifts.csv) |

## Ordering with posted motion costs

Held–Karp prices and orders up to 12 front-offered regions as an open directed
tour. Larger groups use deterministic greedy selection and directed 2-opt.
The order never reverses a climb pass or interleaves dependent rungs.
The price uses the committed prefix known when ordering chooses a region.
The actual exit can change as the region cuts. The control reruns this same
candidate with the run 14b order price. The final columns show the measured
posted result of that experiment.

| Sample | Exact | Greedy + 2-opt | Reordered | Price before → after s | Posted tagged link time before → after s | Posted fed + rapid before → after s |
| --- | --- | --- | --- | --- | --- | --- |
| Bracket | 0 | 0 | 0 | 0.000 → 0.000 | 116.305 → 116.305 | 96.666 → 96.666 |
| Manifold | 17 | 0 | 5 | 24.484 → 23.769 | 330.631 → 331.260 | 336.532 → 336.884 |
| Mold | 9 | 0 | 6 | 14.311 → 12.991 | 369.284 → 369.306 | 374.807 → 374.862 |

[Manifold ordering control](manifold/ordering-control-camcheck.json) · [Mold ordering control](mold/ordering-control-camcheck.json)

## Omitted chords

Run 14b dropped 536 input chords inside the final link certificate. Failed
arrivals disconnected 522 of those chords before the final engagement check,
which rejected the other 14. The front had already emitted them. Run 15b
tries arrivals at each disconnected chord and projects candidates onto
recent committed cutter sweeps. On Bracket L2 a shallow outside sweep opens
a certified station for a second climb lead. The final exact-chord retry
uses stock opened by later cuts at that same level.

The production audit follows each surviving exported cut through chart-to-part
mapping, canonical toolpath construction and decoded NC. It accounts for
collinear merges and zero-length inputs explicitly. The residual omission
CSV identifies every surviving failure by input chord and chart endpoints.

| Sample | Input cut chords | Exported incl. added leads | Merged | Canonical cuts | Canonical cuts missing from NC | Frame error mm | Posted endpoint error mm | Blocked arrival | Climb or load reject | Deferred recovered level/chord | Omissions |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Bracket | 26799 | 26815 | 19136 | 7679 | 0 | 7.9e-15 | 0.000070 | 2 | 0 | — | [CSV](bracket/omitted-chords.csv) |
| Manifold | 39116 | 39225 | 7363 | 31862 | 0 | 5.7e-15 | 0.000071 | 4 | 8 | L1/4969,L3/2440,L7/2829 | [CSV](manifold/omitted-chords.csv) |
| Mold | 78101 | 78282 | 23217 | 55065 | 0 | 6.2e-15 | 0.000071 | 1 | 0 | — | [CSV](mold/omitted-chords.csv) |

Bracket's residuals are L0 chord 6095 and L1 chord 6076 at the
same open notch near chart (-3.727, 38.924). Manifold's twelve residuals
are the leading racetrack-cap chords on L0, L2, L3 and L4 near
(84.694, 44.993). The first arrival and subsequent climb or immersion
checks failed there. Mold L14 chord 89 begins in the narrow slot at
(80.293, 19.998) and still lacks a certified approach. All of these
chords exist at input to link certification.

The existing arrival retry selected the original removable mask on
Manifold L1 and Mold L12 after arrival recovery reduced the losses.
Mold L12 accounts for nearly all of the higher cutting time. Its
posted cutting rose from 587.74 to 843.94 s and its sampled newly
removed area rose from 2,834.88 to 3,522.25 mm². [Mold L12 view](mold/machinist-level-12.png)


## Level-by-level link classes

### Bracket

| Level | Kernel T/F/R/L | 14b T/F/R/L | 15b T/F/R/L | Posted rapid s K → 14b → 15b | Omissions 14b → 15b | Link-side / total plan s |
| --- | --- | --- | --- | --- | --- | --- |
| [0](bracket/machinist-level-0.png) | —/380/0/107 | 43/0/13/16 | 43/14/22/9 | 30.81 → 19.58 → 12.04 | 61 → 1 | 0.111 / 0.333 |
| [1](bracket/machinist-level-1.png) | —/414/0/88 | 43/0/13/16 | 43/19/28/4 | 27.96 → 21.73 → 10.75 | 61 → 1 | 0.106 / 0.310 |
| [2](bracket/machinist-level-2.png) | —/298/0/63 | 24/0/4/9 | 24/13/11/7 | 24.65 → 11.12 → 5.92 | 79 → 0 | 0.192 / 0.310 |
| [3](bracket/machinist-level-3.png) | —/320/0/59 | 20/0/6/5 | 20/0/9/1 | 19.37 → 8.49 → 8.42 | 0 → 0 | 0.020 / 0.124 |
| [4](bracket/machinist-level-4.png) | —/365/0/57 | 20/0/6/5 | 20/0/9/1 | 19.23 → 8.85 → 8.27 | 0 → 0 | 0.020 / 0.128 |
| [5](bracket/machinist-level-5.png) | —/191/0/40 | 20/0/6/5 | 20/0/9/1 | 16.69 → 8.63 → 8.22 | 0 → 0 | 0.019 / 5.406 |
| [6](bracket/machinist-level-6.png) | —/201/0/17 | 10/0/4/2 | 10/0/4/2 | 5.58 → 3.71 → 3.34 | 0 → 0 | 0.003 / 0.126 |

### Manifold

| Level | Kernel T/F/R/L | 14b T/F/R/L | 15b T/F/R/L | Posted rapid s K → 14b → 15b | Omissions 14b → 15b | Link-side / total plan s |
| --- | --- | --- | --- | --- | --- | --- |
| [0](manifold/machinist-level-0.png) | —/819/0/91 | 2/0/0/95 | 2/60/22/55 | 25.70 → 55.04 → 28.26 | 3 → 3 | 0.091 / 5.376 |
| [1](manifold/machinist-level-1.png) | —/398/0/53 | 2/0/0/85 | 4/30/15/56 | 19.16 → 53.59 → 29.68 | 53 → 0 | 0.404 / 2.096 |
| [2](manifold/machinist-level-2.png) | —/925/0/59 | 1/0/0/140 | 1/99/0/41 | 13.90 → 69.75 → 7.56 | 11 → 3 | 0.054 / 2.518 |
| [3](manifold/machinist-level-3.png) | —/871/0/47 | 1/0/0/145 | 1/111/0/45 | 11.57 → 85.49 → 9.16 | 99 → 3 | 0.068 / 2.587 |
| [4](manifold/machinist-level-4.png) | —/41/0/1 | 0/0/0/9 | 0/5/0/3 | 0.31 → 5.51 → 0.82 | 3 → 3 | 0.011 / 0.032 |
| [5](manifold/machinist-level-5.png) | —/851/0/45 | 1/0/0/134 | 1/96/0/37 | 11.41 → 88.05 → 7.64 | 8 → 0 | 0.049 / 2.346 |
| [6](manifold/machinist-level-6.png) | —/876/0/33 | 1/0/0/147 | 1/99/0/47 | 9.12 → 106.01 → 9.42 | 28 → 0 | 0.065 / 2.520 |
| [7](manifold/machinist-level-7.png) | —/733/0/18 | 0/0/0/132 | 0/95/0/44 | 4.18 → 94.16 → 8.74 | 80 → 0 | 0.056 / 2.331 |
| [8](manifold/machinist-level-8.png) | —/0/0/1 | 1/0/0/2 | 1/0/0/1 | 0.32 → 1.50 → 0.67 | 0 → 0 | 0.001 / 0.022 |
| [9](manifold/machinist-level-9.png) | —/0/0/1 | 1/0/0/2 | 1/0/0/1 | 0.34 → 1.20 → 0.46 | 0 → 0 | 0.001 / 0.021 |
| [10](manifold/machinist-level-10.png) | —/0/0/1 | 1/0/0/2 | 1/0/0/1 | 0.37 → 1.25 → 0.48 | 0 → 0 | 0.001 / 0.020 |
| [11](manifold/machinist-level-11.png) | —/0/0/2 | 1/0/0/2 | 1/0/0/2 | 0.37 → 1.16 → 0.91 | 0 → 0 | 0.001 / 0.019 |

### Mold

| Level | Kernel T/F/R/L | 14b T/F/R/L | 15b T/F/R/L | Posted rapid s K → 14b → 15b | Omissions 14b → 15b | Link-side / total plan s |
| --- | --- | --- | --- | --- | --- | --- |
| [0](mold/machinist-level-0.png) | —/30/0/2 | 0/0/0/5 | 0/3/0/1 | 0.30 → 1.14 → 0.20 | 0 → 0 | 0.003 / 0.054 |
| [1](mold/machinist-level-1.png) | —/25/0/1 | 0/0/0/3 | 0/1/0/1 | 0.25 → 0.82 → 0.15 | 0 → 0 | 0.003 / 0.067 |
| [2](mold/machinist-level-2.png) | —/29/0/1 | 0/0/0/13 | 0/11/0/1 | 0.17 → 2.66 → 0.14 | 0 → 0 | 0.005 / 0.047 |
| [3](mold/machinist-level-3.png) | —/301/0/105 | 1/0/1/53 | 1/16/7/41 | 30.77 → 39.38 → 26.38 | 0 → 0 | 0.194 / 2.809 |
| [4](mold/machinist-level-4.png) | —/25/0/1 | 0/0/0/2 | 0/0/0/1 | 0.41 → 0.93 → 0.42 | 0 → 0 | 0.003 / 0.035 |
| [5](mold/machinist-level-5.png) | —/44/0/1 | 0/0/0/2 | 0/0/0/1 | 0.18 → 0.67 → 0.12 | 0 → 0 | 0.003 / 0.047 |
| [6](mold/machinist-level-6.png) | —/33/0/26 | 1/0/1/48 | 1/16/8/37 | 11.70 → 34.36 → 8.23 | 0 → 0 | 0.193 / 2.918 |
| [7](mold/machinist-level-7.png) | —/58/0/1 | 0/0/0/2 | 0/0/0/1 | 0.45 → 0.98 → 0.42 | 0 → 0 | 0.003 / 0.049 |
| [8](mold/machinist-level-8.png) | —/236/0/1 | 0/0/0/2 | 0/0/0/1 | 0.21 → 0.68 → 0.10 | 0 → 0 | 0.003 / 0.020 |
| [9](mold/machinist-level-9.png) | —/152/0/1 | 0/0/0/2 | 0/0/0/1 | 0.15 → 0.69 → 0.10 | 0 → 0 | 0.003 / 0.015 |
| [10](mold/machinist-level-10.png) | —/56/0/1 | 0/0/0/2 | 0/0/0/1 | 0.15 → 0.69 → 0.10 | 0 → 0 | 0.003 / 0.011 |
| [11](mold/machinist-level-11.png) | —/702/0/110 | 14/2/2/144 | 14/125/66/79 | 31.25 → 125.43 → 39.01 | 2 → 0 | 0.921 / 4.377 |
| [12](mold/machinist-level-12.png) | —/498/0/76 | 0/2/2/100 | 23/77/64/79 | 26.04 → 95.67 → 35.40 | 8 → 0 | 1.189 / 3.152 |
| [13](mold/machinist-level-13.png) | —/268/0/55 | 1/0/0/5 | 1/2/0/2 | 15.52 → 3.02 → 1.16 | 0 → 0 | 0.004 / 0.037 |
| [14](mold/machinist-level-14.png) | —/33/0/8 | 0/0/0/4 | 0/1/0/2 | 0.68 → 2.44 → 0.66 | 40 → 1 | 0.004 / 0.006 |
| [15](mold/machinist-level-15.png) | —/0/0/1 | 0/0/0/3 | 0/0/0/2 | 0.14 → 1.60 → 0.51 | 0 → 0 | 0.003 / 0.004 |
| [16](mold/machinist-level-16.png) | —/0/0/0 | 0/0/0/0 | 0/0/0/0 | 0.00 → 0.00 → 0.00 | 0 → 0 | 0.002 / 0.007 |
| [17](mold/machinist-level-17.png) | —/0/0/2 | 1/0/0/2 | 1/0/0/2 | 0.24 → 1.36 → 1.10 | 0 → 0 | 0.003 / 0.027 |

## Gates and machinist review

The production replay tests fail any remaining omissions and any rapid-time
regression against the kernel. The independent compare retains its geometry,
residue, orderliness and planning-budget checks. A shorter cycle has to be
read alongside remaining material and cut coverage.

- Bracket has 17 lifts against 424 and 56.96 rapid seconds against 144.29. It posts 21 certified handoff chords. The total plan took 6.736 s against 3 s. Replay recorded 2 omissions and 0 entry violations. [Posted replay](bracket/after-camcheck.json) · [Gate log](bracket/posted-replay.log) · [Geometry checks](bracket/metrics.json)
- Manifold has 320 lifts against 340 and 103.80 rapid seconds against 96.75. It posts 33 certified handoff chords. The total plan took 19.888 s against 3 s. Replay recorded 12 omissions and 0 entry violations. [Posted replay](manifold/after-camcheck.json) · [Gate log](manifold/posted-replay.log) · [Geometry checks](manifold/metrics.json)
- Mold has 235 lifts against 376 and 114.19 rapid seconds against 118.61. It posts 48 certified handoff chords. The total plan took 13.682 s against 5 s. Replay recorded 1 omissions and 0 entry violations. [Posted replay](mold/after-camcheck.json) · [Gate log](mold/posted-replay.log) · [Geometry checks](mold/metrics.json)

Bracket independent misses by level are cut omitted after blocked arrival (0/1), plan time (5). [Full geometry checks](bracket/metrics.json)

Manifold L1 and L7 account for the largest increases in rapid time, +10.53 and +4.56 s against the kernel. L2 and L5 offset part of the difference by -6.34 and -3.78 s. [Per-level CycleSplit](manifold/after-camcheck.json)

Manifold independent misses by level are reversals (0/1/2/3/4/5/6/7), posted cycle (0/1/4/7/8/9/10/11), reachable residue (0/1/2/3/4/5/6/7), pocket residue (0/2/3/4/5/6/7), total residue (0/1/2/3/4/5/6/7), plan time (0/1/2/3/5/6/7), independent replay (0/2/3/4/5/6/7), cut omitted after blocked arrival (0/2/3/4), lateral p95 (1/4/7). [Full geometry checks](manifold/metrics.json)

Mold independent misses by level are reversals (0/1/2/3/4/5/7/8/9/10/11/13/14), posted cycle (0/1/2/4/5/6/7/10/11/12/15/17), plan time (0/1/3/6/11), reachable residue (3/11/12/13/14), pocket residue (3/11/13/14), total residue (3/11/12/13/14), independent replay (3/11/13/14), lateral p95 (7/8/9/10/11/12/14/15), cut omitted after blocked arrival (14). [Full geometry checks](mold/metrics.json)

All 37 final machinist views were opened and inspected.

- Bracket L0–L2 shows the short notch-side fan on the left and the main pass stack on the right. L3–L6 wrap around the perimeter. L2 shows the restored notch-side lead and the right-hand cuts. [L0–L5](bracket/inspected-levels-1.png) · [L6](bracket/inspected-levels-2.png)
- Manifold L0 and L1 show the top open strip and the enclosed pocket. L2 and L3 show two lobes and the narrow right-hand slot. L4 shows only the slot, and L8–L11 are perimeter passes. [L0–L5](manifold/inspected-levels-1.png) · [L6–L11](manifold/inspected-levels-2.png)
- Mold L3 and L6 have the full exterior span. L11 and L12 show the dense C-shaped fronts around the boss and long returns across their opening. L14 and L15 have the short slot passes. L16 is empty and the certified handoff connects L15 directly to L17. [L0–L5](mold/inspected-levels-1.png) · [L6–L11](mold/inspected-levels-2.png) · [L12–L17](mold/inspected-levels-3.png)


### Reproduction

Use the Nix development shell with
`XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache`. Build Cargo release
with `-j 8 --offline` and set both `RAYON_NUM_THREADS=1` and
`RUST_TEST_THREADS=1`. For each sample set `S5_POST_MODEL` to
`out/run13b/<sample>/posted-model.json`, run the spike's `plan` command
against `target/s5/<sample>`, run the ignored `s5_after_camcheck` test,
then run `compare`. Set `S5_RUN14B_ORDER=1` for the controlled ordering
replay. Focused release tests passed 20 planner and 4 clearance checks.
The production harness used the cached Quiddity source via the local
temporary mirror used for the 14b replay.

