# S5 round 4 run 13a

All comparisons use commit 95008e1c as the run 12 source and the same stock-planner section dumps. Triplets are kernel → run 12 → run 13a. Operation cycle, direction and fed-link contact use the posted replay. Per-level spike estimates are included as legacy diagnostics. The posted JSON exposes per-level entry timing and operation-wide CycleSplit.

## Field trials and refusals

The grid is solved once for each attempted region. The coarse pitch stays at R/8. At narrow wall gaps the refinement preserves the vector corridor and relaxes its low-complement nodes for 64 ordered sweeps. The search keeps (1-u) in floating point and brackets small complements in log space. Contours are cached by scalar value and each region has a 100-trial budget. The planner tries tangent departures from the actual completed chord and rejects candidate run-ups that cross committed centre cuts. The exact wall pass and independent chord verification still determine which geometry can be kept.

| Level or region | Run 12 → run 13a last accepted trial u | Run 13a terminal or continuation refusal |
| --- | --- | --- |
| Mold L11 exterior | 0.842112 → 0.916247 | At u = 0.942254 an arrival chord ended at (50.615, −1.046) after crossing a committed cut outside the inflated clearance. A smaller trial at u = 0.917872 stopped at (51.872, 86.536). At u = 0.968262 the check measured 50.5° at (49.463, 7.918) against 50.1303°. |
| Mold L12 exterior | 0.840936 → 0.998094 | The terminal vector chord from (50.64447, 2.00016) to (50.64447, 33.25531) crosses old chords 18177 and 18179 at Y = 2.37954 and 3.21267 mm in the trial. The rise to u = 0.999047 also exceeded the normal limit near (46.607, 58.496). |
| Manifold L5 left lobe | 0.855017 → 0.981608 | The u = 0.989608 trial crossed a committed cut and ended its rejected chord at (27.650, 35.701). The sample at (25.898, 41.367) reached 50.5° against 50.1303° at u = 0.985608. The u = 0.981858 front had no clear tangent start near (31.561, 26.801). |
| Manifold L5 right lobe | 0.908201 → 0.978656 | At u = 0.986656 a crossing blocked an arrival ending at (56.345, 38.120). The u = 0.982656 trial reached 50.5° at (58.390, 32.909). The u = 0.979156 front had no clear tangent start near (58.338, 33.419). |

The run 11 L11 crossing documented in the run 12 report at u = 0.431665 intersected chord 9331 at (53.2953, −5.1111), where consecutive raw contours were only 0.05630 mm apart. The attempted roll chord was 0.36244 mm long. Run 13a moved through that phase range, then met the later arrivals in the table. An intermediate experiment advanced to u ≈ 0.985 with 213 trial passes and still failed the wall. It left a 525.76 mm² planner-grid patch near (49.359, 42.047). The final candidate retains the fallback on both Mold levels. The L12 subdivision probe also rejected the exact wall. The last trial rejected a subdivided segment ending at (50.64449, 67.17974), so the long initial chord did not explain all the crossings.

The L11 neck is 0.299502 mm wide at (50.519780, 42.075439). Its centre complement is 8.19456 × 10⁻²¹ on the 200 × 160 grid. The discrete saddle at (50.519780, 42.177194) has complement 5.49012 × 10⁻²¹. Marching squares traces one surrounding contour just below the saddle and two above it. The cutting trial stops before either branch can be machined. L12 has one joined exterior boss ring in the dumped centre domain.

The Manifold L5 terminal tip search reached the 57.0° bin against the 56.9662° finishing ceiling at all four tips. The final samples were (33.405, 49.034), (32.972, 23.694), (51.924, 50.224), and (51.261, 25.245). The kernel witnesses 4224 and 8066 lie in separate legal lobes. The 8.701–8.708 mm centre gap still leaves 3.292–3.299 mm of overlap between the tip discs. The retained run 13a path reproduces none of the kernel's 43.585 mm² clearance in these two patches. A follow-up trial that kept only the certified prefix of each tip run-up also left 216.76 mm² and cleared none of either bridge patch. Both Manifold lobes roll back on L2–L3 and L5–L7. The retained path still records 512 spike reversals across Manifold. Its first posted wrong-direction sample remains on L1 at (34.58184, 44.38125, −6.8), between the destination points of source chords 381 and 382 in the wall-offset pass.

[Full Mold L11 trace](diagnostics/mold-l11.log.gz) · [Mold L12 trace](diagnostics/mold-l12.log.gz) · [Manifold L5 trace](diagnostics/manifold.log.gz)

## Work and coverage

Manifold L5 plan time fell from 4,674.77 ms to 2,362.28–2,571.06 ms. The first run's field/check times fell from 322.97/3,788.33 ms to 100.84/1,933.74 ms, while contour traces and chord checks rose from 694/405,103 to 723/414,588. Its two lobe trials used 46 distinct values in 58 trials and 59 values in 68 trials. Manifold L0 remains the largest regression at 5,815–7,208 ms, up from 4,102 ms. The start-to-wall attempts leave substantial work in the same fallback regions. The seed orbit has a 3 mm radius. At that radius a 148° heading change takes 7.75 mm, inside the evaluator’s 12 mm reversal window.

Mold L11 used 65 contour values in 72 trials, with 9,215 active nodes, 54 PCG iterations and 16,960 local stencil updates. L12 used 78 values in 93 trials. Whole-level chord checks rose from 135,304 to 253,738 on L11 and from 101,035 to 144,636. These checks and engagement replay dominate the operation time. The improved timings do not meet the 3 s Manifold or 5 s Mold operation budgets.

| Level | Reachable residue mm², kernel → run 12 → run 13a | Plan ms, kernel → run 12 → run 13a minimum |
| --- | --- | --- |
| Mold L11 | 170.89 → 419.48 → 419.48 | 988.08 → 4,811.08 → 3,499.76 |
| Mold L12 | 122.62 → 184.90 → 184.90 | 3,557.39 → 3,133.94 → 1,877.75 |
| Manifold L5 | 154.79 → 216.76 → 216.76 | 568.48 → 4,674.77 → 2,362.28 |

All 37 retained plans passed the spike chord verification. The highest recorded finishing share was 0.381%, on Manifold L11. The posted replay still measures stock contact on fed links in all three samples and wrong-direction stock contact on Manifold. The focused spike tests passed. The 37 paths, tags and deterministic counters match across three single-thread release repeats after excluding timing fields.

## Bracket L2 notch spacing

| Family | Passes | Predecessor spacing mean mm | Raw spacing CV | CV of spacing divided by equivalent radial width | Samples used for raw / normalized CV |
| --- | --- | --- | --- | --- | --- |
| Left notch peel | 6 | 0.267 | 0.694 | 0.576 | 73 / 35 |
| Right offset ring | 12 | 1.769 | 0.0013 | 0.359 | 2,742 / 2,305 |

The normalization divides each predecessor distance by the chord-mean (R(1-cos 	heta)), inferred from independent replay engagement, and uses chord means at or above the equivalent width for half aim. The notch convergence is visible in the path and remains after normalization. This run leaves the raw spacing gate in place. [Bracket L2 machinist view](bracket/machinist-level-2.png).

## Machinist views

All 37 views were inspected. Bracket L0–L2 show straight, evenly spaced right lanes and short peels converging at the left notch. L3–L6 show the shallow perimeter approaches and the narrow right-side band at L5. Manifold L0–L1 still show tight pocket turns and consecutive north-edge bands. On L2–L3 and L5–L7, the pocket passes bunch at the inner tips and stop short of sweeping the bridge patches. L4 shows the slot rails. The later exterior levels show one perimeter wrap.

Mold L0–L2, L4–L5, and L7–L10 show the shrinking pocket rings. L3 has left-side lanes, an exterior pass, and the separate slot. L6 has short parallel lanes across the round rest patch. L11 and L12 still show dense fallback bands squeezed between the bosses. L13 has a complete outside wall pass and a slot. L14 and L15 show the slot entries. L16 has an empty centre domain and zero kernel points, so its lateral p95 and timing gates are vacuous. L17 shows the terminal perimeter.

The newly retained wall passes are the single exterior wraps on Manifold [L2](manifold/machinist-level-2.png), [L3](manifold/machinist-level-3.png), and [L5](manifold/machinist-level-5.png). Other retained terminal wall passes appear in Manifold [L6](manifold/machinist-level-6.png), [L8](manifold/machinist-level-8.png), [L9](manifold/machinist-level-9.png), [L10](manifold/machinist-level-10.png), [L11](manifold/machinist-level-11.png), and Mold [L13](mold/machinist-level-13.png), [L17](mold/machinist-level-17.png).

## Posted cycle and cutting quality

Contact cells report mm/moves. Chart coordinates are in mm.

| Sample | Cycle s | Entry s | Wrong direction | Fed-link contact | First wrong direction in 13a | First fed-link contact in 13a |
| ---: | --- | --- | --- | --- | --- | --- |
| Bracket | 1342.30 → 1074.67 → 1074.67 | 1.21 → 27.34 → 27.34 | 0.000/0 → 0.000/0 → 0.000/0 | 0.000/0 → 18.700/59 → 18.700/59 | — | L0 (-4.3499, 37.3900, -4.2000) |
| Manifold | 2601.60 → 3794.61 → 3486.99 | 417.40 → 1551.36 → 1551.36 | 0.000/0 → 15.870/28 → 15.870/28 | 0.000/0 → 286.454/725 → 281.498/717 | L1 (34.5818, 44.3812, -6.8000) | L0 (11.4808, 79.9998, -4.2000) |
| Mold | 1720.45 → 3557.77 → 3557.86 | 255.09 → 393.83 → 393.83 | 0.000/0 → 0.000/0 → 0.000/0 | 0.000/0 → 661.634/1848 → 661.196/1846 | — | L0 (75.9289, 52.4628, -2.4000) |

## Operation plan time

The spike timings are consecutive single-thread release runs. Each total sums isolated level plans.

| Sample | Budget s | Kernel operation s | Run 12 recorded sum s | Run 13a repeat sums s | Gate |
| ---: | --- | --- | --- | --- | --- |
| Bracket | 3.000 | 3.277 | 1.481 | 0.867, 0.859, 0.861 | Pass |
| Manifold | 3.000 | 4.372 | 31.996 | 18.809, 20.846, 20.208 | Miss |
| Mold | 5.000 | 6.943 | 11.963 | 9.513, 8.614, 8.935 | Miss |

## Manifold L5 bridge replay

The comparison uses the run 12 connected patches and the exact same witness chords at the recorded floor.

| Patch | Kernel residue mm² | Run 12 residue mm² | Run 13a residue mm² | Run 13a net clearance from run 12 mm² | Kernel-only clearance in run 12 mm² |
| ---: | --- | --- | --- | --- | --- |
| South | 73.854 | 91.230 | 91.230 | 0.000 | 17.376 |
| North | 65.900 | 92.109 | 92.109 | 0.000 | 26.209 |

[Bridge evidence and kernel chords](bridge-evidence.json).

## Bracket

[Spike replay metrics](bracket/metrics.json) and [posted replay](bracket/after-camcheck.json).

[L0](bracket/machinist-level-0.png) · [L1](bracket/machinist-level-1.png) · [L2](bracket/machinist-level-2.png) · [L3](bracket/machinist-level-3.png) · [L4](bracket/machinist-level-4.png) · [L5](bracket/machinist-level-5.png) · [L6](bracket/machinist-level-6.png)

### Legacy metrics

The cycle estimate is the original spike model. Entry time is from the posted replay.

| L | Reversals | Short passes | Spike est. cycle s | Posted entry s | Reachable residue mm² | Enclosed residue mm² | Total residue mm² | Lateral p95 ° | Planner ms | Lifts |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 10 → 0 → 0 | 455 → 6 → 6 | 128.77 → 62.13 → 62.13 | 1.21 → 4.85 → 4.85 | 17.26 → 12.14 → 12.14 | 0.00 → 0.00 → 0.00 | 539.29 → 528.72 → 528.72 | 45.0 → 45.5 → 45.5 | 417.75 → 295.47 → 201.16 | 107 → 3 → 3 |
| 1 | 13 → 0 → 0 | 468 → 6 → 6 | 146.58 → 61.69 → 61.69 | 0.00 → 3.48 → 3.48 | 14.96 → 12.14 → 12.14 | 0.00 → 0.00 → 0.00 | 332.97 → 324.70 → 324.70 | 45.0 → 45.5 → 45.5 | 467.56 → 277.69 → 196.02 | 87 → 3 → 3 |
| 2 | 6 → 0 → 0 | 322 → 6 → 6 | 140.00 → 34.76 → 34.76 | 0.00 → 0.93 → 0.93 | 13.97 → 12.14 → 12.14 | 0.00 → 0.00 → 0.00 | 326.14 → 324.31 → 324.31 | 44.0 → 45.5 → 45.5 | 535.37 → 187.70 → 106.74 | 62 → 0 → 0 |
| 3 | 12 → 0 → 0 | 357 → 0 → 0 | 116.58 → 30.23 → 30.23 | 0.00 → 5.38 → 5.38 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 11.49 → 0.30 → 0.30 | 45.0 → 44.5 → 44.5 | 446.82 → 131.35 → 99.01 | 58 → 4 → 4 |
| 4 | 8 → 0 → 0 | 397 → 0 → 0 | 135.28 → 30.77 → 30.77 | 0.00 → 7.15 → 7.15 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 10.87 → 0.30 → 0.30 | 44.5 → 44.5 → 44.5 | 548.94 → 267.29 → 100.70 | 56 → 4 → 4 |
| 5 | 3 → 0 → 0 | 213 → 0 → 0 | 103.12 → 15.60 → 15.60 | 0.00 → 3.03 → 3.03 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 2.01 → 0.00 → 0.00 | 44.5 → 43.5 → 43.5 | 515.89 → 97.83 → 47.97 | 39 → 1 → 1 |
| 6 | 5 → 0 → 0 | 205 → 0 → 0 | 57.66 → 22.13 → 22.13 | 0.00 → 2.52 → 2.52 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 18.91 → 0.62 → 0.62 | 43.5 → 41.5 → 41.5 | 329.74 → 223.77 → 115.35 | 15 → 0 → 0 |
| **Total** | 57 → 0 → 0 | 2417 → 18 → 18 | 827.98 → 257.32 → 257.32 | 1.21 → 27.34 → 27.34 | 46.20 → 36.41 → 36.41 | 0.00 → 0.00 → 0.00 | 1241.68 → 1178.96 → 1178.96 | 44.5 → 45.5 → 45.5 | 3277.25 → 1481.09 → 866.95 | 424 → 15 → 15 |

### Orderliness

Event counts report unexcepted/total. Crossings report loaded/geometric.

| L | Neighbour p95 directed/axial ° | Spacing CV | Adjacency | Early switches | Families/regions | Non-tangent leads | Lead radius misses | Heading jumps >30° | Crossings |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 60.0/59.1 → 2.9/2.9 → 2.9/2.9 | 1.886 → 0.142 → 0.142 | 80.08% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 2/1 → 2/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 12/12 → 0/0 → 0/0 | 156/214 → 0/0 → 0/0 |
| 1 | 50.6/50.1 → 2.9/2.9 → 2.9/2.9 | 1.905 → 0.142 → 0.142 | 80.64% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 2/1 → 2/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 14/14 → 0/0 → 0/0 | 152/204 → 0/0 → 0/0 |
| 2 | 67.5/67.1 → 2.0/2.0 → 2.0/2.0 | 1.833 → 0.694 → 0.694 | 71.87% → 100.00% → 100.00% | 17/17 → 0/0 → 0/0 | 4/2 → 2/2 → 2/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 8/8 → 0/0 → 0/0 | 40/87 → 0/0 → 0/0 |
| 3 | 45.0/45.0 → 3.5/3.5 → 3.5/3.5 | 1.146 → 0.027 → 0.027 | 70.63% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 8/8 → 0/0 → 0/0 | 121/144 → 0/0 → 0/0 |
| 4 | 71.6/66.7 → 3.5/3.5 → 3.5/3.5 | 1.411 → 0.027 → 0.027 | 72.92% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 9/9 → 0/0 → 0/0 | 142/167 → 0/0 → 0/0 |
| 5 | 61.3/61.3 → 1.3/1.3 → 1.3/1.3 | 1.092 → 0.002 → 0.002 | 56.09% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 34/57 → 0/0 → 0/0 |
| 6 | 15.0/15.0 → 3.2/3.2 → 3.2/3.2 | 1.211 → 0.134 → 0.134 | 75.00% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 2/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 44/45 → 0/0 → 0/0 |

### Tiny moves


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

### Gates

Legacy lists show run 12 → run 13a. On Mold L16 the lateral p95 and plan-time gates are vacuous. Operation posted cycle and direction gates are listed above.

| L | Legacy | Orderliness | Tiny moves and fed air | Spike chord verification |
| ---: | --- | --- | --- | --- |
| 0 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 1 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 2 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, early region switches, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 3 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 4 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 5 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |
| 6 | — → — | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → — → — | Pass |

### Planner work

Stage time and whole-level counter pairs show run 12 → run 13a.

| L | Run 13a repeats ms | Fields ms | Tracing ms | Checks ms | Contour traces | Candidate trials | Chord checks | Engagement samples | Distance updates |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 201.16, 199.01, 197.70 | 49.32 → 33.46 | 1.82 → 1.28 | 98.46 → 69.58 | 0 → 0 | 85 → 85 | 6674 → 6674 | 24546 → 24546 | 28 → 28 |
| 1 | 196.02, 191.20, 195.38 | 37.97 → 29.75 | 1.77 → 1.50 | 105.33 → 69.05 | 0 → 0 | 85 → 85 | 6674 → 6674 | 24546 → 24546 | 28 → 28 |
| 2 | 106.74, 108.16, 106.64 | 36.97 → 21.57 | 3.01 → 1.61 | 60.83 → 35.31 | 0 → 0 | 61 → 61 | 3634 → 3634 | 12439 → 12439 | 18 → 18 |
| 3 | 99.01, 100.00, 100.60 | 16.47 → 12.37 | 6.55 → 2.53 | 43.20 → 33.67 | 0 → 0 | 25 → 25 | 3220 → 3220 | 12160 → 12160 | 11 → 11 |
| 4 | 100.70, 99.75, 99.67 | 23.81 → 13.12 | 3.56 → 2.73 | 96.65 → 34.08 | 0 → 0 | 25 → 25 | 3220 → 3220 | 12168 → 12168 | 11 → 11 |
| 5 | 47.97, 45.65, 45.89 | 17.96 → 8.39 | 1.84 → 1.50 | 46.37 → 15.33 | 0 → 0 | 6 → 6 | 1470 → 1470 | 5451 → 5451 | 6 → 6 |
| 6 | 115.35, 115.68, 115.32 | 20.41 → 10.15 | 4.43 → 2.95 | 93.74 → 51.08 | 0 → 0 | 22 → 30 | 5083 → 5111 | 19874 → 19968 | 6 → 6 |

## Manifold

[Spike replay metrics](manifold/metrics.json) and [posted replay](manifold/after-camcheck.json).

[L0](manifold/machinist-level-0.png) · [L1](manifold/machinist-level-1.png) · [L2](manifold/machinist-level-2.png) · [L3](manifold/machinist-level-3.png) · [L4](manifold/machinist-level-4.png) · [L5](manifold/machinist-level-5.png) · [L6](manifold/machinist-level-6.png) · [L7](manifold/machinist-level-7.png) · [L8](manifold/machinist-level-8.png) · [L9](manifold/machinist-level-9.png) · [L10](manifold/machinist-level-10.png) · [L11](manifold/machinist-level-11.png)

### Legacy metrics

The cycle estimate is the original spike model. Entry time is from the posted replay.

| L | Reversals | Short passes | Spike est. cycle s | Posted entry s | Reachable residue mm² | Enclosed residue mm² | Total residue mm² | Lateral p95 ° | Planner ms | Lifts |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 49 → 6 → 6 | 865 → 46 → 46 | 191.36 → 145.71 → 145.71 | 22.54 → 91.61 → 91.61 | 40.29 → 277.88 → 277.88 | 36.36 → 57.59 → 57.59 | 118.21 → 357.52 → 357.52 | 43.5 → 43.5 → 43.5 | 507.95 → 4102.28 → 5815.24 | 91 → 56 → 56 |
| 1 | 20 → 1 → 1 | 428 → 18 → 18 | 127.74 → 61.22 → 61.22 | 15.13 → 20.50 → 20.50 | 2.55 → 5.92 → 5.92 | 0.00 → 0.00 → 0.00 | 18.41 → 27.62 → 27.62 | 44.5 → 31.5 → 31.5 | 615.22 → 762.03 → 568.81 | 52 → 3 → 3 |
| 2 | 112 → 101 → 101 | 950 → 121 → 117 | 188.64 → 134.50 → 124.05 | 52.94 → 171.38 → 171.38 | 184.54 → 260.71 → 260.71 | 184.54 → 260.71 → 260.71 | 265.27 → 347.41 → 347.41 | 43.5 → 39.0 → 43.5 | 613.84 → 5625.31 → 2475.88 | 58 → 130 → 130 |
| 3 | 116 → 107 → 107 | 888 → 136 → 132 | 194.09 → 162.39 → 151.94 | 74.82 → 254.45 → 254.45 | 190.70 → 222.25 → 222.25 | 190.70 → 222.25 → 222.25 | 271.49 → 308.94 → 308.94 | 43.5 → 39.5 → 43.5 | 624.42 → 4590.98 → 2587.21 | 46 → 144 → 144 |
| 4 | 13 → 0 → 0 | 39 → 8 → 8 | 14.81 → 14.81 → 14.81 | 30.52 → 45.18 → 45.18 | 22.93 → 26.45 → 26.45 | 22.93 → 26.45 → 26.45 | 49.27 → 52.21 → 52.21 | 38.0 → 38.5 → 38.5 | 94.61 → 50.91 → 21.81 | 0 → 10 → 10 |
| 5 | 105 → 101 → 101 | 869 → 115 → 110 | 192.60 → 158.06 → 147.75 | 62.93 → 261.70 → 261.70 | 154.79 → 216.76 → 216.76 | 154.79 → 216.76 → 216.76 | 209.24 → 277.44 → 277.44 | 43.5 → 39.0 → 43.5 | 568.48 → 4674.77 → 2362.28 | 44 → 121 → 121 |
| 6 | 91 → 99 → 99 | 887 → 122 → 122 | 190.53 → 175.16 → 175.11 | 76.00 → 342.87 → 342.87 | 188.29 → 190.03 → 190.03 | 188.29 → 190.03 → 190.03 | 242.89 → 250.71 → 250.71 | 43.5 → 43.5 → 43.5 | 552.07 → 6256.75 → 2535.73 | 32 → 133 → 133 |
| 7 | 83 → 97 → 97 | 733 → 115 → 115 | 150.98 → 164.80 → 164.80 | 82.53 → 352.48 → 352.48 | 170.37 → 217.41 → 217.41 | 170.37 → 217.41 → 217.41 | 211.15 → 262.10 → 262.10 | 40.5 → 40.5 → 40.5 | 632.80 → 5764.67 → 2375.38 | 17 → 124 → 124 |
| 8 | 0 → 0 → 0 | 0 → 0 → 0 | 9.75 → 8.39 → 8.46 | 0.00 → 2.13 → 2.13 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 15.96 → 15.93 → 15.91 | 43.5 → 43.5 → 43.5 | 29.33 → 66.38 → 17.43 | 0 → 0 → 0 |
| 9 | 0 → 0 → 0 | 0 → 0 → 0 | 8.68 → 8.50 → 8.56 | 0.00 → 2.48 → 2.48 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 15.96 → 15.93 → 15.91 | 43.5 → 43.5 → 43.5 | 28.66 → 54.89 → 16.12 | 0 → 0 → 0 |
| 10 | 0 → 0 → 0 | 0 → 0 → 0 | 8.79 → 8.60 → 8.67 | 0.00 → 2.83 → 2.83 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 15.96 → 15.93 → 15.91 | 43.5 → 43.5 → 43.5 | 31.08 → 27.02 → 16.40 | 0 → 0 → 0 |
| 11 | 0 → 0 → 0 | 0 → 0 → 0 | 9.73 → 8.88 → 8.94 | 0.00 → 3.76 → 3.76 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 15.96 → 15.93 → 15.91 | 43.5 → 43.5 → 43.5 | 31.12 → 20.01 → 16.75 | 0 → 0 → 0 |
| **Total** | 589 → 512 → 512 | 5659 → 681 → 668 | 1287.69 → 1051.04 → 1020.01 | 417.40 → 1551.36 → 1551.36 | 954.45 → 1417.40 → 1417.40 | 947.97 → 1191.19 → 1191.19 | 1449.78 → 1947.65 → 1947.58 | 43.5 → 43.5 → 43.5 | 4372.34 → 31996.00 → 18809.04 | 340 → 721 → 721 |

### Orderliness

Event counts report unexcepted/total. Crossings report loaded/geometric.

| L | Neighbour p95 directed/axial ° | Spacing CV | Adjacency | Early switches | Families/regions | Non-tangent leads | Lead radius misses | Heading jumps >30° | Crossings |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 58.4/53.8 → 11.3/9.4 → 11.3/9.4 | 1.220 → 2.759 → 2.759 | 81.92% → 55.75% → 55.75% | 0/0 → 0/0 → 0/0 | 7/3 → 7/3 → 7/3 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 27/27 → 1/1 → 1/1 | 260/351 → 0/0 → 0/0 |
| 1 | 60.0/60.0 → 1.0/1.0 → 1.0/1.0 | 1.404 → 1.361 → 1.361 | 75.89% → 45.00% → 45.00% | 11/11 → 0/0 → 0/0 | 7/3 → 2/2 → 2/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 8/8 → 0/0 → 0/0 | 80/127 → 0/0 → 0/0 |
| 2 | 61.2/59.9 → 16.6/14.2 → 23.2/18.9 | 1.450 → 2.714 → 2.714 | 87.74% → 81.44% → 82.72% | 0/0 → 0/0 → 0/0 | 11/4 → 9/4 → 9/4 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 53/53 → 4/4 → 4/4 | 478/568 → 0/0 → 0/0 |
| 3 | 59.1/56.9 → 17.7/14.6 → 24.1/19.2 | 1.450 → 2.568 → 2.568 | 87.73% → 80.00% → 81.14% | 0/0 → 0/0 → 0/0 | 11/4 → 10/4 → 10/4 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 63/63 → 10/10 → 10/10 | 535/584 → 0/0 → 0/0 |
| 4 | 180.0/82.9 → 180.0/20.1 → 180.0/20.1 | 1.219 → 1.717 → 1.717 | 72.50% → 88.89% → 88.89% | 0/0 → 0/0 → 0/0 | 2/1 → 3/1 → 3/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 17/18 → 0/0 → 0/0 |
| 5 | 52.3/50.9 → 14.4/14.4 → 18.2/18.2 | 1.542 → 2.562 → 2.562 | 88.58% → 81.25% → 82.47% | 0/0 → 0/0 → 0/0 | 8/3 → 7/3 → 7/3 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 44/44 → 11/11 → 11/11 | 458/533 → 0/0 → 0/0 |
| 6 | 52.5/52.1 → 17.8/17.8 → 17.8/17.8 | 1.450 → 2.601 → 2.601 | 87.86% → 76.51% → 76.51% | 0/0 → 0/0 → 0/0 | 8/3 → 7/3 → 7/3 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 41/41 → 15/15 → 15/15 | 366/408 → 0/0 → 0/0 |
| 7 | 58.3/58.2 → 19.3/19.3 → 19.3/19.3 | 1.338 → 2.752 → 2.752 | 92.92% → 81.88% → 81.88% | 0/0 → 0/0 → 0/0 | 6/2 → 6/2 → 6/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 34/34 → 8/8 → 8/8 | 469/514 → 0/0 → 0/0 |
| 8 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 9 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 10 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 11 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |

### Tiny moves


| L | Tiny | Tiny mm | Short family | Fed air | Short-run s | Station-return s |
| ---: | --- | --- | --- | --- | --- | --- |
| 0 | 1783/1783 → 51/66 → 51/66 | 3920.11 → 798.77 → 798.77 | 238/238 → 26/26 → 26/26 | 45.38% → 0.96% → 0.96% | 32.33 → 4.44 → 4.44 | 28.94 → 0.00 → 0.00 |
| 1 | 864/864 → 11/11 → 11/11 | 1796.72 → 113.42 → 113.42 | 90/90 → 14/14 → 14/14 | 83.90% → 2.45% → 2.45% | 13.93 → 2.65 → 2.65 | 13.27 → 0.00 → 0.00 |
| 2 | 2008/2008 → 119/140 → 115/136 | 4774.93 → 1119.80 → 1102.35 | 145/145 → 1/9 → 1/9 | 55.13% → 0.82% → 0.23% | 48.43 → 5.47 → 5.16 | 28.34 → 0.00 → 0.00 |
| 3 | 1898/1898 → 135/160 → 131/156 | 4856.10 → 1175.57 → 1158.12 | 125/125 → 1/11 → 1/11 | 56.25% → 1.15% → 0.63% | 46.84 → 7.16 → 6.85 | 28.69 → 0.00 → 0.00 |
| 4 | 87/87 → 0/15 → 0/15 | 291.12 → 68.21 → 68.21 | 14/14 → 0/0 → 0/0 | 76.03% → 3.44% → 3.44% | 1.08 → 0.23 → 0.23 | 2.11 → 0.00 → 0.00 |
| 5 | 1845/1845 → 132/134 → 128/130 | 4613.44 → 1081.50 → 1063.30 | 111/111 → 1/7 → 0/6 | 54.27% → 1.25% → 0.70% | 48.58 → 5.89 → 5.57 | 28.83 → 0.00 → 0.00 |
| 6 | 1888/1888 → 141/147 → 141/147 | 4558.21 → 1111.23 → 1111.23 | 109/109 → 0/6 → 0/6 | 55.36% → 0.53% → 0.53% | 47.75 → 6.90 → 6.90 | 30.03 → 0.00 → 0.00 |
| 7 | 1578/1578 → 121/133 → 121/133 | 4081.39 → 1057.68 → 1057.68 | 84/84 → 1/13 → 1/13 | 57.29% → 0.66% → 0.66% | 43.44 → 18.32 → 18.32 | 24.25 → 0.00 → 0.00 |
| 8 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| 9 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| 10 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| 11 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| **Total** | — | — | — | — | 282.36 → 51.04 → 50.12 | 184.44 → 0.00 → 0.00 |

### Gates

Legacy lists show run 12 → run 13a. On Mold L16 the lateral p95 and plan-time gates are vacuous. Operation posted cycle and direction gates are listed above.

| L | Legacy | Orderliness | Tiny moves and fed air | Spike chord verification |
| ---: | --- | --- | --- | --- |
| 0 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 1 | reversals, reachable residue, total residue, lateral p95, plan time → reversals, reachable residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, early region switches, cut heading jumps, cut crossings → spacing uniformity, order monotonicity → spacing uniformity, order monotonicity | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 2 | reversals, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 3 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 4 | cycle, reachable residue, pocket residue, total residue, lateral p95 → cycle, reachable residue, pocket residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut crossings → neighbour parallelism, spacing uniformity, order monotonicity → neighbour parallelism, spacing uniformity, order monotonicity | tiny moves, short family passes, fed air → — → — | Pass |
| 5 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves | Pass |
| 6 | reversals, cycle, reachable residue, pocket residue, total residue, plan time → reversals, cycle, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves → tiny moves | Pass |
| 7 | reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → reversals, cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps, cut crossings → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps → pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 8 | cycle, plan time → cycle | — → — → — | — → — → — | Pass |
| 9 | cycle, plan time → cycle | — → — → — | — → — → — | Pass |
| 10 | cycle → cycle | — → — → — | — → — → — | Pass |
| 11 | cycle → cycle | — → — → — | — → — → — | Pass |

### Planner work

Stage time and whole-level counter pairs show run 12 → run 13a.

| L | Run 13a repeats ms | Fields ms | Tracing ms | Checks ms | Contour traces | Candidate trials | Chord checks | Engagement samples | Distance updates |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 5815.24, 7207.50, 6458.29 | 212.75 → 153.61 | 115.69 → 75.15 | 3517.52 → 5384.72 | 394 → 397 | 23756 → 24683 | 241824 → 417015 | 417955 → 1831803 | 154 → 196 |
| 1 | 568.81, 727.15, 550.62 | 103.60 → 64.19 | 66.19 → 16.73 | 419.56 → 392.62 | 83 → 91 | 516 → 1034 | 21212 → 58960 | 54471 → 119662 | 35 → 82 |
| 2 | 2475.88, 2678.33, 2533.02 | 357.92 → 102.71 | 65.86 → 40.21 | 4596.21 → 2035.28 | 683 → 712 | 64200 → 65103 | 450189 → 459110 | 321510 → 354702 | 222 → 246 |
| 3 | 2587.21, 2572.76, 2931.68 | 263.39 → 102.69 | 105.97 → 41.16 | 3666.05 → 2129.93 | 728 → 757 | 69070 → 69957 | 467789 → 476668 | 326550 → 359767 | 234 → 259 |
| 4 | 21.81, 21.48, 36.23 | 4.55 → 3.66 | 0.02 → 0.01 | 40.72 → 15.75 | 2 → 2 | 708 → 708 | 2402 → 2402 | 5138 → 5138 | 11 → 11 |
| 5 | 2362.28, 2571.06, 2506.74 | 322.97 → 100.84 | 87.06 → 40.66 | 3788.33 → 1933.74 | 694 → 723 | 64178 → 65103 | 405103 → 414588 | 326490 → 361114 | 212 → 237 |
| 6 | 2535.73, 2707.42, 2794.37 | 177.33 → 111.26 | 217.32 → 40.96 | 4932.31 → 2067.98 | 731 → 767 | 69621 → 70540 | 440305 → 454230 | 322599 → 370181 | 219 → 249 |
| 7 | 2375.38, 2296.81, 2331.30 | 175.91 → 110.13 | 89.61 → 39.37 | 4748.28 → 1959.29 | 681 → 717 | 62727 → 63638 | 437818 → 451887 | 293337 → 341688 | 214 → 243 |
| 8 | 17.43, 15.93, 17.64 | 5.98 → 5.97 | 0.00 → 0.00 | 59.65 → 10.56 | 0 → 0 | 3 → 6 | 85 → 94 | 4115 → 4184 | 1 → 1 |
| 9 | 16.12, 15.78, 15.98 | 10.01 → 4.64 | 0.00 → 0.00 | 44.18 → 10.63 | 0 → 0 | 3 → 6 | 85 → 94 | 4115 → 4184 | 1 → 1 |
| 10 | 16.40, 15.95, 15.83 | 8.63 → 5.10 | 0.00 → 0.00 | 17.68 → 10.54 | 0 → 0 | 3 → 6 | 85 → 94 | 4115 → 4184 | 1 → 1 |
| 11 | 16.75, 15.57, 16.07 | 6.07 → 5.37 | 0.00 → 0.00 | 13.14 → 10.52 | 0 → 0 | 3 → 6 | 85 → 94 | 4115 → 4184 | 1 → 1 |

### Laplace attempts

A wall branch counts when a terminal pass committed in the trial. Only a complete attempt survived the coverage check in the default planner.

| L | Region | Domain | Grid | Solve ms | Active nodes | PCG iterations | Neck updates | Distinct scalar levels | Rung trials | u | Rungs | Passes | Wall branches | Complete |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 2 | Closed | 63 × 42 | 1.106 | 1944 | 34 | 0 | 71 | 88 | 0.998105557 | 41 | 53 | 0 | No |
| 0 | 0 | Open | 168 × 128 | 1.717 | 2544 | 23 | 0 | 37 | 47 | 0.997072870 | 17 | 96 | 0 | No |
| 1 | 2 | Closed | 63 × 42 | 0.362 | 932 | 27 | 0 | 7 | 7 | 0.000000000 | 0 | 0 | 0 | No |
| 1 | 0 | Open | 168 × 128 | 1.242 | 1295 | 20 | 0 | 34 | 45 | 0.999530558 | 19 | 60 | 0 | No |
| 2 | 2 | Closed | 29 × 42 | 0.117 | 361 | 16 | 0 | 46 | 58 | 0.981608246 | 25 | 49 | 0 | No |
| 2 | 3 | Closed | 29 × 42 | 0.121 | 365 | 16 | 0 | 59 | 68 | 0.978655603 | 31 | 71 | 0 | No |
| 2 | 0 | Open | 168 × 128 | 0.771 | 1097 | 8 | 0 | 1 | 1 | 1.000000000 | 1 | 2 | 1 | Yes |
| 3 | 2 | Closed | 29 × 42 | 0.113 | 361 | 16 | 0 | 46 | 58 | 0.981608246 | 25 | 49 | 0 | No |
| 3 | 3 | Closed | 29 × 42 | 0.116 | 365 | 16 | 0 | 59 | 68 | 0.978655603 | 31 | 71 | 0 | No |
| 3 | 0 | Open | 168 × 128 | 0.692 | 1097 | 8 | 0 | 1 | 1 | 1.000000000 | 1 | 2 | 1 | Yes |
| 5 | 2 | Closed | 29 × 42 | 0.107 | 361 | 16 | 0 | 46 | 58 | 0.981608246 | 25 | 49 | 0 | No |
| 5 | 3 | Closed | 29 × 42 | 0.117 | 365 | 16 | 0 | 59 | 68 | 0.978655603 | 31 | 70 | 0 | No |
| 5 | 0 | Open | 168 × 128 | 0.723 | 1097 | 8 | 0 | 1 | 1 | 1.000000000 | 1 | 1 | 1 | Yes |
| 6 | 2 | Closed | 29 × 42 | 0.114 | 361 | 16 | 0 | 46 | 58 | 0.981608246 | 25 | 49 | 0 | No |
| 6 | 3 | Closed | 29 × 42 | 0.115 | 365 | 16 | 0 | 59 | 68 | 0.978655603 | 31 | 70 | 0 | No |
| 6 | 0 | Open | 168 × 128 | 0.695 | 1097 | 8 | 0 | 1 | 1 | 1.000000000 | 1 | 1 | 1 | Yes |
| 7 | 0 | Closed | 29 × 42 | 0.121 | 361 | 16 | 0 | 46 | 58 | 0.981608246 | 25 | 49 | 0 | No |
| 7 | 1 | Closed | 29 × 42 | 0.112 | 365 | 16 | 0 | 59 | 68 | 0.978655603 | 31 | 69 | 0 | No |
| 8 | 0 | Open | Bypassed | 0.000 | 0 | 0 | 0 | 0 | 0 | 1.000000000 | 1 | 1 | 1 | Yes |
| 9 | 0 | Open | Bypassed | 0.000 | 0 | 0 | 0 | 0 | 0 | 1.000000000 | 1 | 1 | 1 | Yes |
| 10 | 0 | Open | Bypassed | 0.000 | 0 | 0 | 0 | 0 | 0 | 1.000000000 | 1 | 1 | 1 | Yes |
| 11 | 0 | Open | Bypassed | 0.000 | 0 | 0 | 0 | 0 | 0 | 1.000000000 | 1 | 1 | 1 | Yes |

## Mold

[Spike replay metrics](mold/metrics.json) and [posted replay](mold/after-camcheck.json).

[L0](mold/machinist-level-0.png) · [L1](mold/machinist-level-1.png) · [L2](mold/machinist-level-2.png) · [L3](mold/machinist-level-3.png) · [L4](mold/machinist-level-4.png) · [L5](mold/machinist-level-5.png) · [L6](mold/machinist-level-6.png) · [L7](mold/machinist-level-7.png) · [L8](mold/machinist-level-8.png) · [L9](mold/machinist-level-9.png) · [L10](mold/machinist-level-10.png) · [L11](mold/machinist-level-11.png) · [L12](mold/machinist-level-12.png) · [L13](mold/machinist-level-13.png) · [L14](mold/machinist-level-14.png) · [L15](mold/machinist-level-15.png) · [L16](mold/machinist-level-16.png) · [L17](mold/machinist-level-17.png)

### Legacy metrics

The cycle estimate is the original spike model. Entry time is from the posted replay.

| L | Reversals | Short passes | Spike est. cycle s | Posted entry s | Reachable residue mm² | Enclosed residue mm² | Total residue mm² | Lateral p95 ° | Planner ms | Lifts |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 17 → 6 → 6 | 31 → 3 → 3 | 11.63 → 5.61 → 5.61 | 7.79 → 8.93 → 8.93 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 1.18 → 0.37 → 0.37 | 41.5 → 43.5 → 43.5 | 32.27 → 88.01 → 50.82 | 2 → 0 → 0 |
| 1 | 15 → 6 → 6 | 25 → 0 → 0 | 10.17 → 5.75 → 5.75 | 8.60 → 10.39 → 10.39 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 1.21 → 0.34 → 0.34 | 42.0 → 43.0 → 43.0 | 33.32 → 73.62 → 62.92 | 0 → 0 → 0 |
| 2 | 17 → 8 → 8 | 29 → 11 → 11 | 9.81 → 5.52 → 5.52 | 10.23 → 12.36 → 12.36 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.94 → 0.02 → 0.02 | 42.0 → 43.5 → 43.5 | 53.61 → 71.00 → 42.25 | 0 → 0 → 0 |
| 3 | 34 → 8 → 8 | 339 → 8 → 8 | 173.72 → 124.49 → 124.49 | 22.72 → 33.40 → 33.40 | 47.29 → 147.21 → 147.21 | 47.29 → 107.60 → 107.60 | 76.79 → 185.97 → 185.97 | 44.5 → 42.0 → 42.0 | 503.21 → 2993.30 → 3276.77 | 104 → 10 → 10 |
| 4 | 17 → 9 → 9 | 24 → 0 → 0 | 8.90 → 4.88 → 4.88 | 11.86 → 14.27 → 14.27 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 1.49 → 0.54 → 0.54 | 42.0 → 42.5 → 42.5 | 36.94 → 106.88 → 32.09 | 0 → 0 → 0 |
| 5 | 12 → 7 → 7 | 44 → 0 → 0 | 8.52 → 4.25 → 4.25 | 11.86 → 14.24 → 14.24 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.97 → 0.38 → 0.38 | 43.5 → 42.5 → 42.5 | 65.78 → 98.01 → 78.16 | 0 → 0 → 0 |
| 6 | 0 → 0 → 0 | 14 → 1 → 1 | 87.25 → 12.02 → 12.02 | 0.00 → 0.65 → 0.65 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 45.0 → 42.5 → 42.5 | 228.36 → 216.86 → 57.90 | 25 → 0 → 0 |
| 7 | 6 → 9 → 9 | 59 → 0 → 0 | 8.04 → 4.78 → 4.78 | 13.02 → 15.62 → 15.62 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 1.51 → 0.33 → 0.33 | 44.5 → 39.5 → 39.5 | 61.71 → 70.03 → 46.68 | 0 → 0 → 0 |
| 8 | 13 → 4 → 4 | 237 → 0 → 0 | 14.62 → 4.13 → 4.13 | 14.59 → 18.04 → 18.04 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.47 → 0.44 → 0.44 | 44.0 → 40.5 → 40.5 | 138.70 → 86.65 → 18.74 | 0 → 0 → 0 |
| 9 | 13 → 7 → 7 | 153 → 0 → 0 | 11.04 → 4.14 → 4.14 | 14.50 → 18.40 → 18.40 | 0.01 → 0.00 → 0.00 | 0.01 → 0.00 → 0.00 | 0.55 → 0.54 → 0.54 | 42.5 → 40.0 → 40.0 | 99.68 → 61.78 → 12.77 | 0 → 0 → 0 |
| 10 | 11 → 4 → 4 | 57 → 0 → 0 | 6.56 → 4.02 → 4.02 | 15.50 → 20.44 → 20.44 | 0.01 → 0.00 → 0.00 | 0.01 → 0.00 → 0.00 | 0.69 → 0.22 → 0.22 | 43.5 → 39.0 → 39.0 | 101.14 → 43.28 → 9.23 | 0 → 0 → 0 |
| 11 | 39 → 0 → 0 | 759 → 19 → 19 | 218.20 → 346.94 → 346.94 | 50.18 → 112.66 → 112.66 | 170.89 → 419.48 → 419.48 | 27.63 → 33.16 → 33.16 | 203.84 → 463.68 → 463.68 | 45.0 → 37.5 → 37.5 | 988.08 → 4811.08 → 3807.17 | 109 → 67 → 67 |
| 12 | 29 → 0 → 0 | 527 → 9 → 9 | 180.37 → 282.31 → 282.31 | 0.00 → 34.32 → 34.32 | 122.62 → 184.90 → 184.90 | 0.00 → 0.00 → 0.00 | 193.46 → 255.74 → 255.74 | 44.5 → 37.5 → 37.5 | 3557.39 → 3133.94 → 1961.68 | 75 → 33 → 33 |
| 13 | 22 → 0 → 0 | 312 → 1 → 0 | 95.77 → 17.19 → 17.13 | 24.02 → 27.68 → 27.68 | 5.33 → 5.64 → 5.64 | 5.33 → 5.64 → 5.64 | 40.61 → 68.04 → 68.04 | 43.5 → 43.5 → 43.5 | 504.89 → 63.89 → 28.89 | 54 → 3 → 3 |
| 14 | 19 → 0 → 0 | 38 → 0 → 0 | 14.74 → 6.31 → 6.31 | 23.97 → 24.06 → 24.06 | 3.32 → 5.11 → 5.11 | 3.32 → 5.11 → 5.11 | 3.99 → 6.68 → 6.68 | 11.5 → 0.0 → 0.0 | 87.42 → 2.30 → 1.33 | 7 → 0 → 0 |
| 15 | 0 → 0 → 0 | 0 → 0 → 0 | 7.12 → 6.91 → 6.91 | 26.25 → 26.35 → 26.35 | 0.79 → 0.79 → 0.79 | 0.79 → 0.79 → 0.79 | 2.29 → 2.29 → 2.29 | 0.0 → 0.0 → 0.0 | 77.40 → 1.78 → 0.81 | 0 → 0 → 0 |
| 16 | 0 → 0 → 0 | 0 → 0 → 0 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 209.57 → 209.57 → 209.57 | N/A | N/A | 0 → 0 → 0 |
| 17 | 0 → 0 → 0 | 0 → 0 → 0 | 11.22 → 9.16 → 9.23 | 0.00 → 2.02 → 2.02 | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 | 41.76 → 41.70 → 41.69 | 43.5 → 43.5 → 43.5 | 195.88 → 34.07 → 19.30 | 0 → 0 → 0 |
| **Total** | 264 → 68 → 68 | 2648 → 52 → 51 | 877.67 → 848.42 → 848.43 | 255.09 → 393.83 → 393.83 | 350.27 → 763.14 → 763.14 | 84.39 → 152.31 → 152.31 | 781.34 → 1236.86 → 1236.84 | 44.5 → 42.0 → 42.0 | 6943.03 → 11963.15 → 9512.74 | 376 → 113 → 113 |

### Orderliness

Event counts report unexcepted/total. Crossings report loaded/geometric.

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
| 13 | 180.0/45.0 → 180.0/50.9 → 180.0/9.5 | 1.093 → 0.681 → 0.106 | 64.38% → 100.00% → 100.00% | 0/0 → 0/0 → 0/0 | 4/2 → 2/2 → 2/2 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 5/5 → 0/0 → 0/0 | 95/135 → 0/0 → 0/0 |
| 14 | 180.0/35.1 → —/— → —/— | 1.031 → — → — | 87.18% → — → — | 0/0 → 0/0 → 0/0 | 2/1 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 4/4 → 0/0 → 0/0 | 20/37 → 0/0 → 0/0 |
| 15 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 16 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |
| 17 | —/— → —/— → —/— | — → — → — | — → — → — | 0/0 → 0/0 → 0/0 | 1/1 → 1/1 → 1/1 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 | 0/0 → 0/0 → 0/0 |

### Tiny moves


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
| 13 | 600/600 → 0/7 → 0/7 | 1104.44 → 55.95 → 55.95 | 104/104 → 1/1 → 0/0 | 55.33% → 0.00% → 0.00% | 9.43 → 0.11 → 0.00 | 7.33 → 0.00 → 0.00 |
| 14 | 100/100 → 5/5 → 5/5 | 184.87 → 28.08 → 28.08 | 2/2 → 0/0 → 0/0 | 60.79% → 0.00% → 0.00% | 1.33 → 0.00 → 0.00 | 2.71 → 0.00 → 0.00 |
| 15 | 6/6 → 6/6 → 6/6 | 28.03 → 28.03 → 28.03 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| 16 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| 17 | 0/0 → 0/0 → 0/0 | 0.00 → 0.00 → 0.00 | 0/0 → 0/0 → 0/0 | 0.00% → 0.00% → 0.00% | 0.00 → 0.00 → 0.00 | 0.00 → 0.00 → 0.00 |
| **Total** | — | — | — | — | 87.81 → 4.40 → 4.29 | 58.22 → 0.00 → 0.00 |

### Gates

Legacy lists show run 12 → run 13a. On Mold L16 the lateral p95 and plan-time gates are vacuous. Operation posted cycle and direction gates are listed above.

| L | Legacy | Orderliness | Tiny moves and fed air | Spike chord verification |
| ---: | --- | --- | --- | --- |
| 0 | reversals, plan time → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → short family passes → short family passes | Pass |
| 1 | reversals, plan time → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 2 | reversals, plan time → reversals | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → neighbour parallelism, spacing uniformity → neighbour parallelism, spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 3 | reversals, reachable residue, pocket residue, total residue, plan time → reversals, reachable residue, pocket residue, total residue, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → pattern count, spacing uniformity → pattern count, spacing uniformity | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 4 | reversals, plan time → reversals | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 5 | reversals, plan time → reversals, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 6 | — → — | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps → — → — | tiny moves, short family passes, fed air → tiny moves, fed air → tiny moves, fed air | Pass |
| 7 | reversals, lateral p95, plan time → reversals, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, cut heading jumps, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 8 | reversals, lateral p95 → reversals, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 9 | reversals, lateral p95 → reversals, lateral p95 | neighbour parallelism, spacing uniformity, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → — → — | Pass |
| 10 | reversals, lateral p95 → reversals, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, cut crossings → spacing uniformity → spacing uniformity | tiny moves, short family passes, fed air → tiny moves → tiny moves | Pass |
| 11 | cycle, reachable residue, pocket residue, total residue, lateral p95, plan time → cycle, reachable residue, pocket residue, total residue, lateral p95, plan time | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity, order monotonicity → spacing uniformity, order monotonicity | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 12 | cycle, reachable residue, total residue, lateral p95 → cycle, reachable residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → spacing uniformity, order monotonicity → spacing uniformity, order monotonicity | tiny moves, short family passes, fed air → tiny moves, short family passes → tiny moves, short family passes | Pass |
| 13 | reachable residue, pocket residue, total residue → reachable residue, pocket residue, total residue | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → neighbour parallelism, spacing uniformity → neighbour parallelism | tiny moves, short family passes, fed air → short family passes → — | Pass |
| 14 | reachable residue, pocket residue, total residue, lateral p95 → reachable residue, pocket residue, total residue, lateral p95 | pattern count, neighbour parallelism, spacing uniformity, order monotonicity, cut heading jumps, cut crossings → — → — | tiny moves, short family passes, fed air → tiny moves → tiny moves | Pass |
| 15 | cycle, lateral p95 → cycle, lateral p95 | — → — → — | tiny moves → tiny moves → tiny moves | Pass |
| 16 | — → — | — → — → — | — → — → — | Pass |
| 17 | cycle → cycle | — → — → — | — → — → — | Pass |

### Planner work

Stage time and whole-level counter pairs show run 12 → run 13a.

| L | Run 13a repeats ms | Fields ms | Tracing ms | Checks ms | Contour traces | Candidate trials | Chord checks | Engagement samples | Distance updates |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 50.82, 50.45, 51.14 | 10.84 → 4.68 | 0.29 → 0.09 | 73.11 → 44.25 | 15 → 12 | 67 → 66 | 4612 → 4164 | 16951 → 14420 | 19 → 12 |
| 1 | 62.92, 61.61, 62.49 | 8.12 → 7.08 | 0.16 → 0.09 | 63.39 → 53.43 | 11 → 13 | 63 → 123 | 4476 → 4751 | 16364 → 17630 | 17 → 19 |
| 2 | 42.25, 41.18, 41.64 | 7.78 → 6.83 | 0.29 → 0.15 | 59.45 → 32.57 | 11 → 13 | 37 → 97 | 2649 → 2986 | 8982 → 10154 | 16 → 18 |
| 3 | 3276.77, 2812.94, 2631.89 | 264.41 → 169.36 | 98.62 → 37.37 | 2296.79 → 2983.38 | 199 → 173 | 1119 → 1524 | 90552 → 217294 | 317273 → 862321 | 101 → 105 |
| 4 | 32.09, 31.85, 31.35 | 5.18 → 3.19 | 0.34 → 0.06 | 93.52 → 27.39 | 11 → 11 | 41 → 41 | 2540 → 2540 | 9041 → 9041 | 10 → 10 |
| 5 | 78.16, 43.94, 44.36 | 6.59 → 5.79 | 0.30 → 0.20 | 89.45 → 68.64 | 7 → 25 | 37 → 110 | 2669 → 3266 | 9711 → 12054 | 13 → 23 |
| 6 | 57.90, 54.93, 57.72 | 34.54 → 19.46 | 52.04 → 9.95 | 38.03 → 9.15 | 33 → 31 | 14 → 14 | 1057 → 1057 | 3044 → 3044 | 14 → 14 |
| 7 | 46.68, 45.60, 45.44 | 4.30 → 4.33 | 0.14 → 0.11 | 64.02 → 38.93 | 7 → 17 | 46 → 67 | 3249 → 3935 | 11184 → 13876 | 12 → 23 |
| 8 | 18.74, 18.45, 18.24 | 5.18 → 2.06 | 9.79 → 0.19 | 65.09 → 15.26 | 7 → 2 | 29 → 24 | 1697 → 1377 | 5806 → 4846 | 11 → 6 |
| 9 | 12.77, 12.52, 12.45 | 4.53 → 1.79 | 0.20 → 0.09 | 47.05 → 9.77 | 7 → 2 | 36 → 31 | 1287 → 967 | 3694 → 2934 | 12 → 7 |
| 10 | 9.23, 8.96, 9.19 | 19.06 → 1.35 | 0.29 → 0.18 | 21.55 → 6.63 | 14 → 2 | 36 → 24 | 1127 → 797 | 2481 → 1821 | 10 → 6 |
| 11 | 3807.17, 3499.76, 3688.44 | 607.41 → 260.49 | 186.65 → 116.33 | 3148.96 → 3076.00 | 263 → 245 | 2193 → 2530 | 135304 → 253738 | 324332 → 878615 | 160 → 176 |
| 12 | 1961.68, 1877.75, 2183.99 | 386.62 → 220.28 | 130.46 → 77.80 | 2046.33 → 1321.16 | 199 → 220 | 1061 → 2262 | 101035 → 144636 | 191040 → 315436 | 124 → 164 |
| 13 | 28.89, 28.22, 30.78 | 10.22 → 7.65 | 0.07 → 0.02 | 49.57 → 18.10 | 3 → 3 | 240 → 242 | 886 → 879 | 6205 → 6203 | 4 → 4 |
| 14 | 1.33, 1.18, 1.21 | 0.84 → 0.62 | 0.02 → 0.02 | 0.00 → 0.00 | 2 → 2 | 0 → 0 | 0 → 0 | 0 → 0 | 1 → 1 |
| 15 | 0.81, 0.82, 0.80 | 1.04 → 0.31 | 0.02 → 0.01 | 0.00 → 0.00 | 2 → 2 | 0 → 0 | 0 → 0 | 0 → 0 | 1 → 1 |
| 16 | 5.23, 5.33, 5.29 (N/A gate) | 6.66 → 5.23 | 0.00 → 0.00 | 0.00 → 0.00 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 |
| 17 | 19.30, 18.67, 18.68 | 17.07 → 5.97 | 0.00 → 0.00 | 15.92 → 12.15 | 0 → 0 | 3 → 6 | 85 → 94 | 4543 → 4612 | 1 → 1 |

### Laplace attempts

A wall branch counts when a terminal pass committed in the trial. Only a complete attempt survived the coverage check in the default planner.

| L | Region | Domain | Grid | Solve ms | Active nodes | PCG iterations | Neck updates | Distinct scalar levels | Rung trials | u | Rungs | Passes | Wall branches | Complete |
| ---: | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 0 | Closed | 22 × 22 | 0.046 | 132 | 9 | 0 | 8 | 8 | 0.120000000 | 1 | 1 | 0 | No |
| 1 | 0 | Closed | 21 × 21 | 0.039 | 112 | 8 | 0 | 10 | 12 | 1.000000000 | 8 | 8 | 1 | No |
| 2 | 0 | Closed | 20 × 20 | 0.041 | 87 | 7 | 0 | 10 | 12 | 1.000000000 | 8 | 8 | 1 | No |
| 3 | 2 | Closed | 19 × 19 | 0.030 | 66 | 7 | 0 | 10 | 12 | 1.000000000 | 8 | 8 | 1 | No |
| 3 | 0 | Open | 181 × 141 | 24.147 | 10444 | 67 | 0 | 83 | 88 | 0.995604083 | 38 | 132 | 0 | No |
| 4 | 0 | Closed | 18 × 18 | 0.026 | 50 | 6 | 0 | 8 | 8 | 0.120000000 | 1 | 1 | 0 | No |
| 5 | 0 | Closed | 16 × 16 | 0.029 | 21 | 2 | 0 | 23 | 23 | 0.920241699 | 9 | 12 | 0 | No |
| 6 | 0 | Open | 181 × 141 | 1.383 | 1641 | 30 | 0 | 5 | 5 | 0.000000000 | 0 | 0 | 0 | No |
| 7 | 0 | Closed | 15 × 15 | 0.020 | 2 | 1 | 0 | 15 | 24 | 0.999555664 | 13 | 13 | 0 | No |
| 8 | 0 | Closed | Bypassed | 0.026 | 0 | 0 | 0 | 0 | 0 | 0.000000000 | 0 | 0 | 0 | No |
| 9 | 0 | Closed | Bypassed | 0.014 | 0 | 0 | 0 | 0 | 0 | 0.000000000 | 0 | 0 | 0 | No |
| 10 | 0 | Closed | Bypassed | 0.011 | 0 | 0 | 0 | 0 | 0 | 0.000000000 | 0 | 0 | 0 | No |
| 11 | 0 | Open | 200 × 160 | 9.858 | 9215 | 54 | 16960 | 65 | 72 | 0.916246523 | 27 | 119 | 0 | No |
| 12 | 0 | Open | 181 × 141 | 5.339 | 6138 | 46 | 0 | 78 | 93 | 0.998094158 | 40 | 99 | 0 | No |
| 13 | 0 | Open | 181 × 141 | 0.805 | 1202 | 8 | 0 | 1 | 1 | 1.000000000 | 1 | 1 | 1 | Yes |
| 17 | 0 | Open | Bypassed | 0.000 | 0 | 0 | 0 | 0 | 0 | 1.000000000 | 1 | 1 | 1 | Yes |

