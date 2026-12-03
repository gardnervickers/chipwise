# S5 run 22L6

Wall’s terminal offset finished Bracket L3–L6 at 100% reachable coverage with zero final slivers. Auto passed the full Bracket production camcheck and failed the coupon gate. On Mold L11 it removed more reachable stock than either pure tracker, while the current planner and kernel both covered more ground.

## Wall loss trace

Opposite-wall offsets meeting along the middle account for **10.20 mm² of 1,690.99 mm²** of Wall's reachable residue on Mold L11 and **zero traced area** on Bracket L3–L6. Converging gaps account for another 209.12 mm² on Mold. The largest losses came from the field visit budget and the remaining wall skins.

- **Bracket L3, L4 and L5.** Wall left a long, shallow skin with 0.352 mm peak excess. The 1.5 mm tracker lattice had no remaining site within cutter reach of approximately 21 mm² and 75–76 mm of over-tolerance wall per level. L3 and L5 had no live lattice sites anywhere at termination, and L4 retained a single retired site. The exact-wall offers also recorded three, four, and two scheduled-arrival refusals respectively, plus a separate uncertified wall approach on L5. The spatial trace links only the immediate start neighbourhood to those refusals. The long skin extended well beyond it.
- **Bracket L6.** Scheduled arrival and transfer refusals cluster around the corners. The arrival category accounts for 5.96 of 7.09 mm² and 27.05 of 36.95 mm of affected wall. Four exact-wall passes did run. The scheduled wall recovery returned the air-span arrival refusal 28 times before the schedule ended.
- **Mold L11.** The Wall tracker hit the 96-visit guard twice, retiring components with 392 and 192 sites, and retired an 11-site component without an adjoining clear face. Two large planner gap records cover 1,644.99 and 55.93 mm² on the planner raster, with a shared generic field-refusal message. The trace identifies the retirement stages behind that message. There were 73 tracked cleared-bank ends, but the independent residue close to those ends was 5.42 mm². The large remaining lobes span the retired components. The tables assign their narrower geometric subregions separately.

The trace adds diagnostics behind `S5_TRACE_LEVEL_GEOMETRY=1`. On all five levels, the tracked plans reproduced the previous Wall replay's motion, pass and lead tags, gaps, and fallbacks exactly. The independent replay supplied the final reachable raster and each over-tolerance wall sample with its length and peak normal excess. The reported wall length includes the retained buffer used by the reachability measure and is scored separately from the residue area.

The labels are spatial attributions. Competing offset normals must be within one field pitch of equal distance, with a remaining field site in cutter reach. Parallel opposing normals agree to one replay cell of lateral deviation over a cutter radius. Nonparallel opposing normals mark convergence. A corner has its ideal wall-normal cutter centre outside the dumped centre domain by more than the declared band plus one replay cell. Start and clip witnesses come from recorded refusals and cleared-bank ends within the cutter radius plus one field pitch. A retirement or missing-site label uses the final lattice within cutter reach, with one replay cell of raster allowance. The assignment tests corner geometry first, then competing offsets, starts, clips, retired sites and missing sites. This locates the loss mechanisms at raster resolution and leaves any remaining ambiguity visible as unresolved. The exact-wall refusals were counted from planner events independently of the spatial attribution.

[Cause ledger](causes.csv) · [Trace and replay script](trace.py)

![Bracket L3 reachable residue by cause](bracket-l3-causes.png)

![Mold L11 reachable residue by cause](mold-l11-causes.png)

### Bracket L3

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 0.000 | 0.000 | 0.000 |
| Converging gap | 0.000 | 0.000 | 0.000 |
| No legal normal centre | 0.000 | 0.094 | 0.352 |
| Clipped at cleared bank | 0.949 | 3.357 | 0.352 |
| Start or arrival refusal | 0.132 | 0.843 | 0.258 |
| No remaining field site | 21.182 | 75.665 | 0.352 |
| Field handoff retired | 0.000 | 0.000 | 0.000 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **22.263** | **79.960** | **0.352** |

### Bracket L4

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 0.000 | 0.000 | 0.000 |
| Converging gap | 0.000 | 0.000 | 0.000 |
| No legal normal centre | 0.000 | 0.000 | 0.000 |
| Clipped at cleared bank | 0.949 | 3.535 | 0.352 |
| Start or arrival refusal | 0.158 | 1.030 | 0.258 |
| No remaining field site | 21.146 | 75.316 | 0.352 |
| Field handoff retired | 0.000 | 0.000 | 0.000 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **22.254** | **79.882** | **0.352** |

### Bracket L5

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 0.000 | 0.000 | 0.000 |
| Converging gap | 0.000 | 0.000 | 0.000 |
| No legal normal centre | 0.000 | 0.000 | 0.000 |
| Clipped at cleared bank | 0.835 | 2.904 | 0.352 |
| Start or arrival refusal | 0.369 | 1.218 | 0.352 |
| No remaining field site | 21.313 | 75.878 | 0.352 |
| Field handoff retired | 0.000 | 0.000 | 0.000 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **22.518** | **80.000** | **0.352** |

### Bracket L6

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 0.000 | 0.000 | 0.000 |
| Converging gap | 0.000 | 0.000 | 0.000 |
| No legal normal centre | 0.220 | 4.009 | 0.445 |
| Clipped at cleared bank | 0.729 | 4.498 | 0.305 |
| Start or arrival refusal | 5.959 | 27.045 | 0.539 |
| No remaining field site | 0.185 | 1.395 | 0.211 |
| Field handoff retired | 0.000 | 0.000 | 0.000 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **7.093** | **36.947** | **0.539** |

### Mold L11

| Cause | Reachable residue mm² | Wall over tolerance mm | Peak excess mm |
| --- | ---: | ---: | ---: |
| Opposite-wall meeting | 10.195 | 0.468 | 32.367 |
| Converging gap | 209.118 | 48.097 | 38.648 |
| No legal normal centre | 31.579 | 11.952 | 1.008 |
| Clipped at cleared bank | 5.423 | 0.000 | 0.000 |
| Start or arrival refusal | 0.000 | 0.000 | 0.000 |
| No remaining field site | 120.006 | 52.960 | 1.664 |
| Field handoff retired | 1314.668 | 148.936 | 40.430 |
| Unresolved | 0.000 | 0.000 | 0.000 |
| **Total** | **1690.989** | **262.413** | **40.430** |

## Wall mechanics

The final Wall-only run used `671e8cbc`. The final offset offer uses the dumped stock-to-leave contour and the live replayed section stock. A capsule shrunk by the evaluator’s skin tolerance detects stock proud of that tolerance even when the last field site has cleared. The usual exact-wall geometry, climb, engagement, arrival and finish-budget checks still decide whether to commit the cut. Wall and Auto can make this terminal offer after the last active field component. It is an exact finish outside the scalar pass selection. The additional exact-wall passes on Bracket L3, L4 and L5 were one per level.

Tracked visits now continue when a certified pass removes replayed area. The cutoff is the failure of the available tracker and bite offers to reduce the stock. The bite handoff checks its finite clear-bank station set and retries in ordinary station order when a leftover-specific approach fails. Each repeat therefore removes a cell from the subtract-only stock raster or retires active cells. This bounds visits for a fixed section and scheduled prefix. A retirement receipt records the visit count and both the tracker refusal and the final handoff reason.

| Mold L11 retirement | Sites at the old visit guard | Visits through final refusal | Remaining active sites | Final cause |
| --- | ---: | ---: | ---: | --- |
| Upper lobe | 192 | 210 | 22 | No forward legal tracker chord and no certified removing bite |
| Lower lobe | 392 | 223 | 53 | No forward legal tracker chord and no certified removing bite |

The counts follow the remaining sites after components split. The final 22- and 53-site descendants lie within 0.415 and 0.228 mm of their respective old retired site sets. Wall L11 made 397 component visits in total and recorded 69 tracker-to-bite handoffs, of which 68 targeted leftover stretches. The causal trace logged 11 skipped stretches due to convergence for leftover routing. The original spatial trace measured 209.118 mm² in that category. The live coverage gate includes any reachable residue remaining after the bites. [Retirement ledger](mold-retirements.csv)

### Scheduled arrival refusals

| Bracket level | Axial arrival | Uncertified wall approach | No loaded wall run | Air-span transfer | Air bridge stock clearance | Air bridge scheduled load | Bridges committed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| L3 | 3 | 0 | 1 | 0 | 0 | 0 | 0 |
| L4 | 4 | 0 | 1 | 0 | 0 | 0 | 0 |
| L5 | 2 | 1 | 2 | 0 | 0 | 0 | 0 |
| L6 | 0 | 0 | 0 | 28 | 31 | 5 | 0 |

The first four counts are Wall-offer refusals from the pre-bridge trace. The last four are bridge outcomes from the final Wall-only replay. A bridge retry tests the straight connector first and the exact contour span second. It uses the same eight-radius cap and exact-stop feed-versus-lift cost as the tracker bridge. It replays cuts in order, checks the intrinsic section and scheduled stock, and stamps only the chords emitted as cuts. The 36 L6 bridge refusals include candidates that subsequently found a different certified wall recovery. The bridge rule did not resolve the L6 transfers on this replay. [Refusal ledger](wall-refusals.csv)

The focused wavefront tests passed, with 10 passed and one ignored fixture. The independent wall-skin tolerance test also passed.

## Three-arm sample comparison

Pure Wall fails the replacement gate. It left slivers on Bracket L1, L2 and Mold L11. On Mold, Auto improved coverage over Wall by 0.455 percentage points and reduced final slivers from 64 to 59. It added nine tagged passes over Wall and 423 over Poisson. Auto matched or improved the stock results of the higher-coverage pure arm at every sample level. Bracket L1 and L2 expose a separate tradeoff. Poisson left fewer slivers there and had lower coverage. The sample stock comparison ranks coverage first and uses slivers to break coverage ties. It retains both numbers so the tradeoff is visible.

Each arm planned its own chronological stock history. The tables use independent section replay and tagged planner passes. The Auto counts include all logged scalar decisions, including approaches that did not produce tracked cuts. Passes from exact-wall finishing and the bite handoff are included in the tagged totals. Auto recomputes the strict width test at each visit. The decision ledger records its seed, paired widths, advance, family and tracked-pass outcome. [Sample metrics](samples/comparison.csv) · [Every sample decision](samples/family-decisions.csv)

| Sample | Wall coverage % / slivers / passes | Poisson coverage % / slivers / passes | Auto coverage % / slivers / passes | Auto attempts Wall / Poisson | Auto removing tracked passes Wall / Poisson |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | 99.436 / 0 / 41 | 99.069 / 6 / 34 | 99.478 / 0 / 45 | 26 / 4 | 26 / 2 |
| Bracket L1 | 99.721 / 5 / 56 | 99.148 / 3 / 30 | 99.721 / 5 / 58 | 29 / 8 | 27 / 4 |
| Bracket L2 | 99.169 / 2 / 56 | 98.610 / 0 / 47 | 99.169 / 2 / 58 | 30 / 7 | 28 / 5 |
| Bracket L3 | 100.000 / 0 / 16 | 99.900 / 18 / 20 | 100.000 / 0 / 12 | 9 / 1 | 9 / 1 |
| Bracket L4 | 100.000 / 0 / 16 | 99.904 / 16 / 21 | 100.000 / 0 / 12 | 9 / 2 | 9 / 1 |
| Bracket L5 | 100.000 / 0 / 13 | 100.000 / 0 / 25 | 100.000 / 0 / 12 | 9 / 1 | 9 / 1 |
| Bracket L6 | 100.000 / 0 / 41 | 99.945 / 5 / 6 | 100.000 / 0 / 32 | 8 / 18 | 8 / 15 |
| Mold L11 | 89.916 / 64 / 508 | 87.592 / 68 / 94 | 90.372 / 59 / 517 | 372 / 34 | 307 / 3 |

## Coupon gate

Auto **failed** the held-out gate with **115 passes and 53 failures** across 21 coupons and eight variants each. The four original coupons a, b, l and n passed all 32 variants. The held-out subset had 83 passes and 53 failures.

The timed comparison completed 503 of 504 arm/variant rows. The remaining case was pure Wall on the dumped island funnel (p). Its first timing repeat reached the 300 s deadline. The 420 s diagnostic retry recorded 683 component visits and a maximum inherited count of 439 while repeatedly refusing wall engagement. The isolated recovery completed after **700 total visits**, with a maximum inherited count of 454. It measured 93.183% coverage, four slivers and 702 tagged passes. Auto reached 90.989% with four slivers and 468 passes, a 2.194 percentage-point coverage deficit. The recovered result completes the correctness gate. Pure Wall on this variant has no three-repeat plan timing. [Timeout and recovery trace](coupons/p-dump-wall-diagnostic.txt) · [Recovered comparison](coupons/p-dump-wall-recovered.csv)

For each case the reference is the pure arm with higher coverage, then fewer final slivers, then fewer tagged passes. Auto must stay within 0.1 percentage points and one pass of that same arm and add zero slivers. Coverage exceeded the allowed deficit on 48 cases, slivers increased on 16, and pass count exceeded the allowance on 16. These counts overlap.

| Worst measured miss | Variant | Auto penalty against the reference pure arm |
| --- | --- | ---: |
| Coverage | 30° wall wedge, wall-minus | 34.681 percentage points |
| Sliver count | 60° wall wedge, base | 38 additional slivers |
| Tagged passes | Two bosses, wall-plus | 230 additional passes |

Only 91 of the 168 coupon comparisons satisfied the separate pure-Wall replacement criterion. Bracket and Mold sample coverage supported continuing the matrix. The coupon failures leave Auto unqualified as a general selection rule with the requested safeguards.

[Coupon metrics](coupons/comparison.csv) · [Timed coupon gate results](coupons/comparison-gates.csv) · [Every coupon decision](coupons/family-decisions.csv) · [Timed failure](coupons/comparison-errors.csv)

## Production matrix

The full Auto Bracket operation passed production camcheck with horizontal cutting at every level. It had zero omitted cutting or entry chords, rapid collisions, wrong-direction contact, engaged fed links and entry violations. Across L0–L6, Auto used **327.04 s cutting and 192.50 s non-cutting** at exact stop. The current planner used 832.81 s and 139.84 s. The kernel used 718.96 s and 622.37 s. Auto and the current planner both cleared 100% of reachable stock at L3–L6. Auto left more reachable stock than the current planner at L0 and L2, and fewer slivers at both levels.

The Auto Mold L11 receipt also reported zero omitted cut and entry chords, rapid collisions, wrong-direction contact and engaged fed links at L11. The whole-operation fixture exited 101 on the prefix because L12–L17 were outside the candidate scope and it flagged missing source ramps and horizontal floor cuts. At L11, Auto covered **90.372%** versus **92.780%** for the current planner and **96.424%** for the kernel. It spent 205.16 s non-cutting at exact stop. The comparators spent 69.51 s and 143.60 s respectively.

The current planner is the frozen run 21p wavefront build at `401b85c8`. The kernel timing uses the four-worker production dumps, verified pose-for-pose against the frozen paths. Plan times take the minimum of three level measurements with `RAYON_NUM_THREADS=4`. Exact-stop timings use the production posted cutting, fed-link and rapid buckets. Blended timings use those buckets from the independent evaluator. Entry and other seconds are separate columns in the CSV. Light share is the fraction of cut length under half the aim. The wall pair is length over tolerance and peak excess, both in mm. [Matrix and camcheck fields](production-matrix.csv)

| Sample | Planner | Coverage % / slivers / cleanup | Wall length / peak mm | Light % | Exact cut / non-cut s | Blended cut / non-cut s | Plan s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket L0 | Auto | 99.478 / 0 / 0 | 0.48 / 0.398 | 11.4 | 56.69 / 34.37 | 42.40 / 27.47 | 5.002 |
| Bracket L0 | Current | 99.721 / 5 / 6 | 0.19 / 0.117 | 36.7 | 222.90 / 26.75 | 74.52 / 22.27 | 34.254 |
| Bracket L0 | Kernel | 99.451 / 0 / 27 | 0.48 / 0.305 | 18.2 | 141.77 / 91.53 | 60.06 / 68.70 | 0.530 |
| Bracket L1 | Auto | 99.721 / 5 / 6 | 0.19 / 0.117 | 13.4 | 60.76 / 46.77 | 43.47 / 46.09 | 3.804 |
| Bracket L1 | Current | 99.721 / 5 / 6 | 0.19 / 0.117 | 38.6 | 243.36 / 38.57 | 80.95 / 42.40 | 15.938 |
| Bracket L1 | Kernel | 99.524 / 0 / 26 | 0.38 / 0.211 | 18.5 | 143.11 / 105.90 | 60.38 / 86.20 | 0.553 |
| Bracket L2 | Auto | 99.169 / 2 / 2 | 0.37 / 0.680 | 56.0 | 61.46 / 46.72 | 44.31 / 46.14 | 6.062 |
| Bracket L2 | Current | 99.438 / 5 / 6 | 0.19 / 0.117 | 16.7 | 87.35 / 24.16 | 27.76 / 26.36 | 5.481 |
| Bracket L2 | Kernel | 99.104 / 0 / 0 | 0.37 / 0.211 | 53.9 | 150.14 / 97.91 | 57.79 / 82.23 | 0.585 |
| Bracket L3 | Auto | 100.000 / 0 / 0 | 0.00 / 0.000 | 33.8 | 43.32 / 13.71 | 28.41 / 13.27 | 4.565 |
| Bracket L3 | Current | 100.000 / 0 / 0 | 0.00 / 0.000 | 41.3 | 78.24 / 16.27 | 32.41 / 15.95 | 2.859 |
| Bracket L3 | Kernel | 100.000 / 0 / 34 | 0.00 / 0.070 | 28.5 | 74.63 / 92.83 | 33.93 / 83.03 | 0.594 |
| Bracket L4 | Auto | 100.000 / 0 / 0 | 0.00 / 0.000 | 33.7 | 43.21 / 15.25 | 28.30 / 14.25 | 4.541 |
| Bracket L4 | Current | 100.000 / 0 / 0 | 0.00 / 0.000 | 41.9 | 84.88 / 17.57 | 34.28 / 18.14 | 2.818 |
| Bracket L4 | Kernel | 100.000 / 0 / 17 | 0.00 / 0.070 | 30.1 | 84.35 / 109.56 | 36.32 / 98.94 | 0.607 |
| Bracket L5 | Auto | 100.000 / 0 / 0 | 0.00 / 0.000 | 61.1 | 31.71 / 13.18 | 22.55 / 11.44 | 1.031 |
| Bracket L5 | Current | 100.000 / 0 / 0 | 0.00 / 0.000 | 72.7 | 79.55 / 15.02 | 32.83 / 15.17 | 9.680 |
| Bracket L5 | Kernel | 100.000 / 0 / 3 | 0.00 / 0.070 | 65.1 | 78.56 / 81.17 | 31.31 / 71.81 | 0.602 |
| Bracket L6 | Auto | 100.000 / 0 / 13 | 0.00 / 0.070 | 31.8 | 29.89 / 22.51 | 13.66 / 16.68 | 1.706 |
| Bracket L6 | Current | 100.000 / 0 / 0 | 0.00 / 0.070 | 4.0 | 36.52 / 1.49 | 17.88 / 0.50 | 0.605 |
| Bracket L6 | Kernel | 100.000 / 0 / 43 | 0.00 / 0.070 | 45.8 | 46.41 / 43.47 | 22.09 / 35.57 | 0.485 |
| Mold L11 | Auto | 90.372 / 59 / 1 | 145.44 / 18.211 | 50.3 | 325.61 / 205.16 | 106.78 / 185.65 | 15.627 |
| Mold L11 | Current | 92.780 / 81 / 7 | 149.27 / 15.211 | 31.0 | 385.61 / 69.51 | 102.42 / 68.73 | 51.043 |
| Mold L11 | Kernel | 96.424 / 28 / 37 | 54.04 / 12.961 | 15.7 | 225.28 / 143.60 | 87.59 / 130.61 | 1.074 |

[Bracket L0 toolpath](bracket-l0.png) · [Bracket L3 toolpath](bracket-l3.png)

## Reproduction

Build the standalone S5 binary at `671e8cbc` in the project shell with eight build jobs. Run the comparison driver separately for `--suite samples` and `--suite coupons` so each has its own output directory. Both use `S5_LEVEL_TRACK=1`, `S5_LEVEL_BRIDGES=1` and the requested family flag. The timed arms use the run 20w frozen coupon archive and the chronological Bracket and Mold inputs under `target/s5`.

```sh
nix develop ~/src/github.com/gardnervickers/chipwise -c env \
  CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=4 \
  cargo build --release --offline -j 8 --manifest-path cam/spikes/s5-front/Cargo.toml
```

Run `compare_families.py` with a fresh `--scratch`, a frozen `--binary` and an `--output` directory for each suite. Run `production_matrix.py` against the sample comparison scratch as `--comparison`. Its options identify the frozen current-planner, production camcheck and kernel timing archives. Use the same Nix shell and a separate matrix scratch directory. [Comparison driver](compare_families.py) · [Production matrix driver](production_matrix.py)
