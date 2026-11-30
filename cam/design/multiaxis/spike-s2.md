# S2 adaptive clearing kernel

## Recommendation (decides WP-22)

Reviewed 2026-11-30 against the brief, the committed results and a cloud rerun of the tests and of one row (pocket 45°, Raster32: same residue and radius figures as below).

**WP-22 builds its adaptive kernel as incremental stepping on a periodic cleared-material raster in chart coordinates (kernel B).** camlib's DiskFront is not ported. It stays as the planar reference that WP-22 and WP-25 compare against on the coupon and the mold.

Why B:

- **Generality, the hard requirement.** B runs planes at any orientation, full bands around the cylinder and patches that straddle the seam with one periodic raster and no special cases, and it takes a varying shell footprint. camlib needs two artificial walls to cut a full band, and its affine metric adapter cut outside the allowed envelope by 0.47 mm (square bar) and 0.53 mm (lobe). Porting DiskFront to periodic charts is estimated at 3 to 5 engineer-weeks before local anisotropy (2 to 4 more).
- **Engagement control.** B's main clearing holds the target: p95 within 0.75° of the aim in every case (2.75° when recovery is included), mean absolute error 1.8° to 7.6°. DiskFront could not reach aims above about 54° p95 at any searched cap and could not enter the deepest mold level.
- **Coverage and cycle.** B leaves 0.2 to 1.1 mm² of reachable stock per case against 25 to 1,842 mm² for DiskFront, and its modelled cycle is 20 to 75 percent shorter (338 against 540 s on the only load-matched row, the 45° coupon).

B is the design, not finished code. The spike found six defects, and each becomes a WP-22 acceptance gate:

1. **Recovery overloads.** Residue clean-up currently cuts full slots (180°) and is most of the air time. Recovery must use the same steering at a reduced target, or trochoids, and the combined engagement after entry must stay at or below target plus 10 percent.
2. **Steering peaks.** Main clearing alone peaks above the gate (mold 78.5° at a 60° aim). Add look-ahead or step shortening where engagement rises.
3. **Tight joins.** Pass joins and recovery fall below the R/2 minimum cutting radius over 30 to 180 mm per case. Joins must be blended by the linker, and the radius gate is zero length below R/2.
4. **Too many lifts.** 563 on the 45° coupon and 919 on the mold, against 2 to 60 on DiskFront's mold rows. Lifts are cheap in the cycle model but not on a rotary or a slow Z. WP-22 must route stay-down links through cleared stock (the periodic A* here is the starting point) and report lift count and lift time as metrics with thresholds.
5. **Grid phase.** Shifting a seam patch by a fraction of a cell moved p95 by 9.25° (gate 5°). Store a signed distance or coverage per cell so engagement does not depend on raster phase.
6. **Excursions.** B's cuts outside the allowed area are micrometre-scale (at most 0.0019 mm at R/16), but the gate is zero. Test tool-centre legality against the exact centre domain, not the raster.

Performance: B's kernel took 4.7 s wall (4.3 s CPU) on the three mold levels on a shared Apple M4 Max, against 0.05 s for DiskFront. That leaves room under the plan's 30 s gate for complete adaptive 3D planning, but the gate must be measured on the complete pipeline (sections, kernel, entry, linking, clearance), which this spike did not have.

From camlib, port the helical entry fitting and the planar region construction (D7). Use its navigation graph only as a reference for the deterministic link router. The interface WP-22 should freeze is in "WP-22 contract" below, and the acceptance tests to take from the spike are at the end of this document.

The rest of this document is the spike's method, measurements and analysis as written during the run.

## Decision and scope

WP-22 needs one constant-engagement kernel for oriented planes and radial cylinder levels. Future floor-offset levels should supply a new level family. This spike compares native camlib fronts against incremental steering on a periodic chart raster. Each kernel sees the same allowance-adjusted level, tool, initial stock and evaluator aim.

## Methods that affect the comparison

**Native cap.** DiskFront uses half of `max_engagement_deg` in its disk-intersection equation. StockFront bounds the entire circumference and separately checks cutting side. Both use native `2 acos(1 − a/r)` on a straight wall, compared with `acos(1 − a/r)` on the evaluator's leading semicircle. The main runs issue twice the target, capped at 170°. At an evaluator aim of 90°, the straight-wall equivalent stops at 85°. The coupon's 45°, 70° and 90° aims correspond to 1.172, 2.632 and 4.000 mm stepovers. Unconverted rows reproduce the earlier cap wiring. A bounded search samples native caps around the converted value and up to 170°. It independently screens them and verifies the two closest candidates at full replay resolution. The selected row reports actual p95 and any incomplete levels. [Native code and port assessment](../../spikes/s2-adaptive/FRONT-PORT.md)

**Native roughing.** Chipwise requests empty-cut omission. The paired public `RoughingPlan` rows toggle that switch on the same planar input. The adapter uses actual depth for each synthetic layer and a retained marker outside the protected chart containment limit. Both rows include the extra 0.02002 mm inward containment guard and the native stock-derived guide domain. The direct pocket rows use a 1 mm synthetic stock layer. The replay charges actual depth to entries in both paths.

**Raster steering and recovery.** Entry search subdivides any tile that can contain a legal centre, including thin regions missed by the coarse sample. Main clearing uses the steering rule and rejects a candidate whose physical three-point radius would be below the required R/2. Recovery replays sweeps on a finer planner grid, projects residue toward eligible centres and emits cutting moves. Main pass starts and recovery runs have explicit tags. The headline includes both phases, and the phase tables expose the load and distance of each. The evaluator measures three-point radius in the planning metric. A below-limit vertex charges half of each incident cut chord, assigned to recovery if either chord is recovery, otherwise to a declared pass join or steering. A sharp pass meeting is visible as a corner without a zero-distance lift.

**Link choice.** The local connection comparison uses the same acceleration, feeds and junction blend rule as replay, with both endpoints priced at rest. B evaluates a certified direct chord, bounded exact retrace and geometric A* on a cleared R/5 centre lattice. The latter uses eight neighbours and a 2,048-node budget, with proven approach chords and a distance bound derived from lift time. It takes an eligible route only when its modeled time is no greater than a lift. This searches for a short certified route within the budget and then prices its turns. Full cycle replay can blend a chosen route into adjacent cutting. Two labelled always-stay-down rows retain the prior B policy.

**A† link post-pass.** For each native stay-down run, the same local model compares its path time with the direct lift. The post-pass replaces a slower run only when original replay finds zero stock removal at every applicable footprint. It preserves endpoints and cutting geometry and replays the result. This is a comparison at replay resolution. The benchmark-side audit and rewrite are outside the kernel-only A timing. B's search is inside its measured planner time.

**Independent replay.** The evaluator uses packed chart cells at tool radius / 128. It resolves the most recent tool-radius / 4 of travel with exact affine capsules before committing to the raster and samples the leading arc in 0.25° bins. A full-slot sample measures at least 179°. Separately rasterizing legal tool centres and dilating by the cutter footprint partitions initial stock and residual into reachable and unreachable. Counts use four-connectivity with periodic wrap. The boundary result is resolved at the replay pitch, so a small numerical residual can include cells at the discretized reachability edge.

**Time and entry.** Both kernels use 3000 mm/min for cuts and links, 12000 mm/min for rapids, 2000 mm/s² linear acceleration, 0.02 mm corner tolerance and 2 mm lift clearance. Helix and ramp time uses a 3° minimum projected travel for the depth at 600 mm/min. Plunge and stock-edge descent use 300 mm/min. Entry stock removal is from the projected sweep and stays separate from cutting engagement. That makes entry-heavy rows visible, with no claim of an axial contact simulation.

**Sections.** The common mold uses a bundled 0.04 mm STEP tessellation and 0.3 mm allowance with the construction reserve at Z = 31, 27 and 23.3 mm. Depths per level are 4, 4 and 3.7 mm. The coupon uses a 4 mm stepdown for timing, and the radial shells use 1, 2, 2 and 2 mm. The rotary experiment insets nominal angular boundaries by 0.3 mm in chart space. A physical 0.3 mm part offset would close the requested R17 band because the nominal square-bar corners lie only 0.029 mm below that radius. The lobe rises smoothly from 11 mm to 17 mm. The rotary tests isolate topology and metric with a fixed section per shell.

## Measured comparison

The table compares calibrated A† and the economical R/32 raster. Rotary rows use shell-top replay and the metric-corrected raster. The 45° coupon provides the closest p95 match.

| Case | Native cap A† | P95 A† / B | Reachable residue A† / B (mm²) | Estimated cycle A† / B (s) |
|---|---:|---:|---:|---:|
| Pocket 45° | 90° | 44.00° / 45.50° | 24.960 / 0.215 | 540 / 338 |
| Pocket 70° | 124° | 53.50° / 71.00° | 24.983 / 0.182 | 402 / 323 |
| Pocket 90° | 154° | 53.50° / 89.75° | 24.983 / 0.263 | 402 / 298 |
| Mold 60° | 104° | 46.75° / 62.75° | 1297.873 / 0.656 | 835 / 520 |
| Square bar 60° | 112° | 54.00° / 60.25° | 1841.953 / 0.894 | 1376 / 437 |
| Lobe 60° | 112° | 53.75° / 60.00° | 150.046 / 1.135 | 1622 / 405 |

At 45°, economical B is faster in the cycle model at similar p95 and clears more reachable stock. A† remains much faster to plan, makes fewer lifts and keeps its 49° peak below the 49.5° angular gate. The raster still fails that gate. The 70° and 90° coupon results saturate near 53.5° p95 for A† at the searched caps. Cycle comparisons at those loads and on the mold or rotary parts remain descriptive.

The public roughing keep/omit pairs still omit zero of the 10,306 inspected full orbits across the coupon and mold. Corresponding pairs have identical replay metrics after the same link treatment. The deepest native mold level still fails to activate because the cutter-plus-orbit guides are absent. Economical Raster32 still leaves zero reachable stock at that depth by the replay oracle. Its overall mold residual is concentrated at the two shallower levels.

### Effect of pricing links

| Raster32 case | Policy | Lifts / stay-downs | Lift / link distance (m) | Cycle (s) | Planner wall / CPU (s) |
|---|---|---:|---:|---:|---:|
| Pocket 45° | Always stay down | 220 / 424 | 10.011 / 18.870 | 635.5 | 1.322 / 1.322 |
| Pocket 45° | Economical | 563 / 81 | 16.930 / 0.576 | 338.2 | 1.268 / 1.266 |
| Mold | Always stay down | 188 / 836 | 9.333 / 184.324 | 4300.2 | 6.452 / 5.453 |
| Mold | Economical | 919 / 105 | 30.507 / 0.499 | 519.7 | 4.675 / 4.263 |

Both paired B baselines reproduce the previous cut, travel, residue and modeled cycle. A* supplied 19 routes in 180 attempts on the 45° coupon and 29 in 268 on the mold. Both economical B replays measure zero stock removal from links and retain the same reachable residue as their baselines. The final matrix finds zero link removal across every B replay, including the R/64 shell-top cases that had reported contact. A† replaced 35 eligible stay-down runs on the 45° comparator and 60 on the mold comparator. Its modeled cycles moved from 582 to 540 s on the coupon and from 866 to 835 s on the mold. The improvement on B uses many more lifts. The cycle model has chart travel and imposed lift clearance. It has no rotary-axis rate, acceleration or full swept-assembly checks.

### Steering and recovery

| Raster32 | Phase | Cut (mm) | Max / P95 / MAE (°) | Above 110% | Air |
|---|---|---:|---:|---:|---:|
| Pocket 45° | Combined | 3408.4 | 180.00 / 45.50 / 10.00 | 2.34% | 9.62% |
| Pocket 45° | Main clearing | 2787.3 | 57.75 / 45.25 / 1.81 | 0.53% | 0.00% |
| Pocket 45° | Recovery | 621.1 | 180.00 / 174.25 / 46.76 | 10.49% | 52.77% |
| Pocket 70° | Combined | 1946.7 | 180.00 / 71.00 / 21.91 | 2.18% | 14.44% |
| Pocket 70° | Main clearing | 1389.5 | 95.00 / 70.75 / 4.68 | 0.64% | 0.13% |
| Pocket 70° | Recovery | 557.2 | 180.00 / 121.75 / 64.87 | 6.04% | 50.14% |
| Pocket 90° | Combined | 1347.0 | 108.50 / 89.75 / 24.10 | 0.28% | 6.35% |
| Pocket 90° | Main clearing | 1037.1 | 108.50 / 90.00 / 7.62 | 0.36% | 0.13% |
| Pocket 90° | Recovery | 309.9 | 85.50 / 36.50 / 79.27 | 0.00% | 27.18% |
| Mold 60° | Combined | 3846.9 | 180.00 / 62.75 / 18.89 | 4.20% | 12.73% |
| Mold 60° | Main clearing | 2747.8 | 78.50 / 60.25 / 3.43 | 0.58% | 0.12% |
| Mold 60° | Recovery | 1099.1 | 180.00 / 180.00 / 57.53 | 13.23% | 44.25% |
| Square bar 60° | Combined | 8923.1 | 180.00 / 60.25 / 8.64 | 2.76% | 0.77% |
| Square bar 60° | Main clearing | 7799.3 | 74.50 / 60.00 / 1.98 | 0.41% | 0.03% |
| Square bar 60° | Recovery | 1123.8 | 180.00 / 180.00 / 54.87 | 19.04% | 5.95% |
| Lobe 60° | Combined | 9454.2 | 180.00 / 60.00 / 4.02 | 0.97% | 0.23% |
| Lobe 60° | Main clearing | 9018.3 | 74.50 / 60.00 / 1.84 | 0.44% | 0.01% |
| Lobe 60° | Recovery | 435.9 | 180.00 / 128.50 / 49.12 | 11.93% | 4.80% |

The main passes stay near the requested p95. Recovery contributes much of the zero-load travel and most of the severe overload, including full-slot cuts. Main clearing can still exceed the peak load gate, so attributing the fallback leaves a separate steering-load problem visible.

### Radius and outside-cutting gates

| Raster32 case | Min radius (mm) | Below R/2, steering / joins / recovery (mm) | Total violating cut length (mm) |
|---|---:|---:|---:|
| Pocket 45° | 0.04 | 0.00 / 44.76 / 19.49 | 64.25 |
| Pocket 70° | 0.00 | 0.00 / 27.77 / 6.52 | 34.29 |
| Pocket 90° | 0.00 | 0.00 / 22.03 / 8.53 | 30.56 |
| Mold 60° | 0.00 | 0.00 / 86.58 / 92.83 | 179.41 |
| Square bar 60° | 0.00 | 0.00 / 94.39 / 65.17 | 159.56 |
| Lobe 60° | 0.06 | 0.00 / 58.61 / 20.30 | 78.91 |

The economical steering clamp leaves zero measured steering-radius violation across the matrix. Pass joins and off-target recovery still violate the required radius. The level failure table reports them explicitly.

| Case | Rows with an outside cut | Outside length (mm) | Max excursion (mm) | Zero-cut gate |
|---|---|---:|---:|---|
| cylinder-band | front-metric | 1546.074379 | 0.470438235 | FAIL |
| cylinder-lobe | front-metric | 852.817987 | 0.533186000 | FAIL |
| mold-levels | raster16 | 6.839129 | 0.001903138 | FAIL |
| mold-levels | raster32, raster32-always-stay-down | 0.696673 | 0.000338845 | FAIL |
| mold-levels | raster64 | 0.259291 | 0.000112007 | FAIL |
| pocket-coupon | front-45, front-70, front-90, front-calibrated-45, front-calibrated-70, front-calibrated-90, front-unconverted-90 | 10.239594 | 0.000365471 | FAIL |
| pocket-coupon | front-unconverted-70 | 8.062046 | 0.000793229 | FAIL |
| pocket-coupon | raster16-45 | 0.122178 | 0.000493690 | FAIL |
| pocket-coupon | raster16-90 | 0.121232 | 0.000159281 | FAIL |
| pocket-coupon | raster32-45, raster32-always-stay-down-45 | 0.093704 | 0.000038632 | FAIL |
| pocket-coupon | raster32-70 | 0.062474 | 0.000047644 | FAIL |
| pocket-coupon | raster32-90 | 0.093634 | 0.000331478 | FAIL |
| pocket-coupon | raster64-70 | 0.031232 | 0.000006686 | FAIL |
| pocket-coupon | raster64-90 | 0.062484 | 0.000070629 | FAIL |
| pocket-coupon | stock-front-70 | 0.869277 | 0.001205693 | FAIL |
| pocket-coupon-tilted | front-45, front-70, front-90, front-calibrated-70 | 10.239594 | 0.000365471 | FAIL |
| pocket-coupon-tilted | raster32-45 | 0.093704 | 0.000038632 | FAIL |
| pocket-coupon-tilted | raster32-70 | 0.062474 | 0.000047644 | FAIL |
| pocket-coupon-tilted | raster32-90 | 0.093634 | 0.000331478 | FAIL |

The replay suppresses excursions at or below 0.000002 mm as numerical noise. Every value above that floor is a real excursion in the benchmark chart and chord representation and fails the strict zero-cut gate. The direct coupon DiskFront excursion is submicron and the raster mold excursions are micrometre-scale or smaller. They are consistent with small clearance, chord or construction approximations, with no assertion of physical gouge at that scale. The affine front-metric excursions are substantive. The native transformed erosion lets the path reach places outside the agreed, wider base-tool envelope. They need a different envelope constraint.

[Complete load, coverage, phase, motion, failure and calibration tables](../../spikes/s2-adaptive/results/summary.md)

## Periodicity and shell metric

A contained patch can cross the display seam under camlib after moving the cut meridian into empty space. A full band has no empty meridian. The developed-strip adapter creates two artificial walls, which constrain the cutter centre and separate opposite-side sweep history. Tiling would still require periodic sweep authority and certified winding across copies. The raster indexes one periodic stock field and retains continuous lifts in its output.

A full band has rotational symmetry. The fixed-origin test translates an external entry anchor and the patch geometry while leaving the lattice fixed. Integer-cell moves also cross from a seam-straddling to a non-straddling patch. The original chart-origin translation test remains in the suite. **The previous fractional patch check failed the 5° P95 gate** with 9.25° spread. The separately reported 9.97° grazing diagnostic comes from `acos(1 − δ/r) + 1.25°` for a residual phase of 0.04625 mm and the replay oracle allowance. It explains the scale of a local grazing effect and does not override the gate. The final rerun measures 9.25° p95 and 1.20° MAE spread at the same fractional patch shift. Its 5° gate result is **FAIL**.

At shell top the circumferential stretch is `k = (R + d) / R`. The tool footprint semiaxes are `r` and `r/k` in chart coordinates. For axial feed at nominal 60° with chart stepover 2 mm, uncorrected top engagement is `acos(1 − k/2)`. Circumferential feed has zero ideal straight-wall effect. At oblique feed the physical stepover multiplier is `1 / ||diag(1, 1/k) n||`, with `n` the chart cross-feed unit normal.

| Level R (mm) | Shell top (mm) | Uncorrected axial angle | Error |
|---:|---:|---:|---:|
| 19 | 20 | 61.73° | +1.73° |
| 17 | 19 | 63.82° | +3.82° |
| 15 | 17 | 64.32° | +4.32° |
| 13 | 15 | 64.97° | +4.97° |

The comparison supplies the same centre envelope to the evaluator, intersecting base and active clearance. The raster checks that intersection while steering on the selected footprint. The camlib affine adapter can map a constant anisotropy to a circular tool, but its native erosion then follows the affine tool and can miss the wider base restriction. B accepts varying local anisotropy over short segments. Its variable-metric approximation still needs an error bound.

## WP-22 contract

The level family owns the retained-part geometry, how to query the stock, the definition of the chart and how the tool tip is lifted. WP-22 consumes a prepared level and returns chart passes. One possible shape follows. `ChartRegion` needs polygons with islands and components that can wind or have no boundary in a periodic direction.

```rust
trait LevelFamily {
    fn levels(&self, input: &RoughingInput) -> Result<Vec<Level>, PlanError>;
    fn section(&self, level: &Level, env: &PlanEnv) -> Result<AdaptiveSection, PlanError>;
    fn lift(&self, level: &Level, at: LiftedChartPoint) -> Result<ChartPoint, PlanError>;
}

struct AdaptiveSection {
    domain: ChartDomain,
    removable: ChartRegion,
    centre_domain: ChartRegion,
    initial_material: ChartStockSection,
    shell_metric: FootprintField,
    tolerance: Tolerance,
}

fn adaptive_passes(
    section: &AdaptiveSection,
    parameters: &AdaptiveParameters,
    control: &PlanControl,
) -> Result<AdaptivePasses, PlanError>;
```

`StockView::section` and `cylinder_section` supply current material, including holes and rest islands. The level family intersects that stock with extent and part allowance. The centre domain must constrain the complete cutter and respect allowance at every protected shell depth. The footprint query needs heading-independent cutter geometry in chart coordinates and a documented variation/tolerance bound. A planar rotation only changes chart lift. A future floor-offset family can provide a more general metric and its own section and lift without changing how the kernel traverses chart stock.

Emit ordered chart passes with continuous lifts or explicit signed winding, pass roles and endpoint tangents. Report uncovered stock and stop reasons. Entry and stay-down candidates can accompany the passes as hints. The shared linker owns validated entry and linking motion, and passes use verified stock updates to decide further clearance. Use one sequential stock-commit order per level. Parallel candidate evaluation must reduce in a fixed order before committing a move. A failed candidate or rejected link leaves the stock state as it was. If the linker changes an entry or a stock-removing lead, replan the dependent suffix against the accepted sweep.

| Concern | WP-22 boundary |
|---|---|
| Correctness | Admit moves with permitted continuous cutter position and load. Preserve winding and allowance, and use actual committed clearance before calling a stay-down link safe. Report reachable residue that the algorithm cannot clear. |
| Availability | Bound planning work, return typed errors and stop reasons, and keep progress and cancellation at pass and level boundaries. |
| Operational improvement | Tile stock, cache the local footprint and batch search where profiling shows a bound. Preserve deterministic output and provide diagnostics. |
| Safeguards | Independently replay the planned and finally posted paths. Reject out-of-envelope links and entries at the shared clearance stage. |

Port camlib's helical pitch and entry fit over shared stock/clearance queries and keep its useful planar region construction in geometry and level preparation. Evaluate navigation graph code as a deterministic candidate router, with periodic edge lifts and independent clearance. Keep the Z-up native stock receipts and shape-specific completion recipes with the planar reference. The code-read estimate is 3–5 engineer-weeks for periodic DiskFront at constant metric, 6–10 for StockFront with a subset of recipes, and another 2–4 for local anisotropy and all recipe families. [Source dependencies and estimate assumptions](../../spikes/s2-adaptive/FRONT-PORT.md)

## Acceptance and performance

The 69-row rerun started on a quiet host and completed three trials per row with byte-identical kernel outputs and zero timeouts. The Apple M4 Max one-minute load at trial starts ranged from 4.44 to 57.81. All 20 release tests passed. Shared mold section construction took 0.224 s. Median mold planner wall/CPU was 4.675/4.263 s for economical Raster32 and 0.047/0.047 s for calibrated DiskFront. The 30 s gate is for complete planning. Neither path qualifies its combined coverage, curvature and engagement requirements.

Keep B as the chart-native development candidate. Its native periodic winding and changing footprint remain the architectural reasons. Time-based links remove the earlier mold cycle penalty and make B faster on the near-matched 45° coupon in this model. B still fails combined load, join/recovery radius, and strict coverage gates. A offers low planner CPU, smooth direct front cuts and a stronger peak-load result on the 45° coupon. Its artificial seam and the affine envelope excursions remain barriers to using A as the shared kernel.

Revisit the choice if a periodic A prototype achieves native winding and local-footprint coverage, holds comparable p95 and the peak gate on the same stock and leaves comparable reachable residue. Its fast, smooth planar paths would then justify comparing actual cycle and port cost. Revisit B if continuous clearance, load-bounded recovery and shorter links cannot meet the mold and rotary gates together. A 30 s kernel timing on an incomplete path is insufficient evidence for either choice.

- Add the forward-arc half-plane and full-slot oracle and the analytic stretched-shell replay. Cover both feed directions and oblique feed. Include a mutation that disables stretch.
- Run the pocket coupon at 45°, 70° and 90°, its rotated fixed-axis copy, an arbitrary non-grid re-origining of a band, a seam-straddling patch, and a local metric variation. Compare path winding, allowance and the replay metrics. Move the display seam in one wrapped patch to detect artificial wall effects.
- Cover a pre-cleared entry, thin reachable residue, an inaccessible corner, and a false-clear link with material less than one planner cell wide. Check both over-engagement and residue so an early stop cannot improve the verdict.
- Keep zero allowance excursions at the base and the top of a rotary shell. Run the rotary coupon through the `xyza-table` simulator and independently replay the posted program. Include travel/rate limits and retract clearance.
- Time mold region construction, kernel, shared entry and link validation, and complete planning separately. Capture CPU and wall time, worker memory, cutoff and leftover on the same fixture. The plan's 30 s gate applies to complete adaptive 3D planning.
