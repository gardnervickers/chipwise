# S5 run 20c · Conservative fed-travel band

The flag unlocked no posted fed transfer. It added two replay lifts on Bracket and one on Mold. Manifold’s 12 paths matched across both runs. Reachable residue stayed the same at every sample level. Both flag settings failed the strict replay criterion on existing engagement witnesses.

**The sole planner change is in the closed-region-owned [arrival.rs, lines 81–92](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L81).** Its flag and the margin it supplies are initialized on [lines 38–49](../../../../../spikes/s5-front/src/plan/wavefront/arrival.rs#L38). The flag defaults off. It selects the scheduled stock proof for the existing exterior-departure fed fallback at cut depth. The fallback is reached by the posted linker inside the floor-to-floor branch if the ordinary inflated column query fails and the connection allows fed fallback.

This is one of several distinct uses of inflated clearance. Ordinary front preparation, pass-end clearance, scheduled approach and the section replay of each proposed posted link still apply their own checks. The posted linker also retains its centre-domain and protected-geometry check, its exact strip/retrace/exterior requirement, and its section check. The closed-region and exterior-rim connection modes require the ordinary capsule and skip this fallback. Rapids, plunges, ramp and helix entries, and moves above the cut plane retain their existing tests. The independent replay gate and production camcheck ran with their original thresholds. The result measures this one site and the reach of the other checks.

## Stock and tolerance

The flag queries chronological `ClearedColumns`, including the committed sweeps from prior levels. A square column has pitch R/24. A stamp lowers the recorded surface only when an eroded sweep covers the whole cell through an axial slab that joins its previously cleared column. A partly covered cell keeps the prior surface. The query expands its capsule by half the cell diagonal and the existing 0.0001 mm post pad, so every cell touched by the requested disc or capsule participates. Any such column whose surface exceeds the cut plane refuses the transfer. This is a conservative sufficient proof in the nominal fixed-axis, posted blank and flute model.

At R = 6 mm the columns are 0.250 mm wide. The query may include a cell extending up to 0.353553 mm plus the post pad beyond the requested envelope. Whole-cell stamping can also keep stock at boundaries between sweeps and where the axial proof cannot establish continuous clearance. Those false refusals can extend beyond the query bound. The bound on stock missed because of the cell-centre query approximation is zero under this model. The flag-off planar raster samples cell centres at R/64, whose cell diagonal at R6 is 0.132583 mm.

`band(section)` accounts for protection and wall chord bounds and coordinate quantization, with an R/4096 fallback. It contains no tool diameter tolerance or runout. The experiment adds one named radial term, `TOOL_TOLERANCE_MM = 0.005`, to the live-stock query. This is an assumed combined budget for the run, with no machine measurement of tool size or runout. The stock stamps retain the model’s nominal tool radius. “Within the band” refers to clearance from live stock at the smaller requested envelope compared with the former inflation. A touched cell still needs a full clearance certificate. [Band definition](../../../../../spikes/s5-front/src/tolerance.rs#L5), [column query](../../../../../spikes/s5-front/src/plan/entry/clearance.rs#L162), [stamp](../../../../../spikes/s5-front/src/plan/entry/clearance.rs#L383)

## Sample schedules

Posted exact-stop seconds use production CycleSplit on decoded blocks, including between-level transfers. Replay blended seconds sum the independent per-level paths. The non-cut columns are fed-link plus rapid seconds. Replay lifts count rises between cuts on the replayed paths. The S5 plan wall times include scheduling, trace output and overlapping workload on this host. Kernel plan times use the operation totals from the frozen dumps. [All 37 levels and kernel comparisons](levels.csv)

| Sample | Path | Posted exact-stop total (s) | Replay blended total (s) | Posted exact-stop non-cut (s) | Replay blended non-cut (s) | Replay lifts | Reachable residue (mm²) | Plan wall (s) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | Kernel | 1342.537 | 828.349 | 622.367 | 526.470 | 424 | 46.195 | 10.820 |
| Bracket | Flag off | 974.073 | 443.921 | 141.264 | 143.216 | 129 | 26.314 | 103.343 |
| Bracket | Flag on | 974.374 | 444.063 | 141.565 | 143.359 | 131 | 26.314 | 108.704 |
| Manifold | Kernel | 2601.596 | 1287.692 | 844.841 | 765.271 | 340 | 954.448 | 14.011 |
| Manifold | Flag off | 2412.178 | 1465.039 | 984.667 | 1020.136 | 1709 | 1033.189 | 983.013 |
| Manifold | Flag on | 2412.178 | 1465.039 | 984.667 | 1020.136 | 1709 | 1033.189 | 994.351 |
| Mold | Kernel | 1712.605 | 872.584 | 537.110 | 492.492 | 377 | 350.271 | 21.684 |
| Mold | Flag off | 2120.238 | 795.855 | 258.706 | 256.499 | 365 | 782.323 | 201.232 |
| Mold | Flag on | 2120.400 | 795.972 | 258.868 | 256.611 | 366 | 782.323 | 246.455 |

Bracket L1 and L4 and Mold L6 changed posted travel. The incoming transfers changed on Bracket L5 and Mold L7. Bracket added 0.301 posted exact-stop seconds and 0.143 replay blended seconds. Mold added 0.162 posted exact-stop seconds and 0.116 replay blended seconds. Cutting seconds and all 37 residue masks matched across the two runs.

### Production and independent gates

All six production receipts had zero wrong-direction moves, engaged links, entry violations, rapid collisions, omitted cut or entry chords, and unposted reconstructed cuts. Bracket and Mold passed production camcheck in both settings. Manifold hit the existing non-cutting-time assertion in both settings after writing the receipts, at 984.667 s against the kernel’s 844.841 s. The independent replay had zero illegal-centre chords, protected overlap, failed rapid certificates, stock-contact chords and wrong-direction length on all six runs.

| Sample and level | Replay contact (mm), off / on | Replay wrong direction (mm), off / on | Over normal (mm), off / on | Over finishing (mm), off / on |
| --- | ---: | ---: | ---: | ---: |
| Bracket L6 | 0 / 0 | 0 / 0 | 0.072682 / 0.072682 | 0 / 0 |
| Manifold L2 | 0 / 0 | 0 / 0 | 0.158493 / 0.158493 | 0 / 0 |
| Manifold L3 | 0 / 0 | 0 / 0 | 0.180837 / 0.180837 | 0.087809 / 0.087809 |
| All other sample levels | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |

The first normal-load witnesses in section XY are Bracket L6 at (−3.243, 79.491) mm, Manifold L2 at (20.407, 38.958) mm and Manifold L3 at (20.407, 38.958) mm. The first L3 finishing-ceiling witness is at (32.895, 50.269) mm. Both flag settings fail the requested zero-length gate on these witnesses. [Replay witnesses with chart coordinates](replay-witnesses.jsonl)

The scratch replay evaluated the band, 0.010 mm and 0.020 mm as the radial margin at each reached flagged decision. All three choices returned the same result on all 171 queries. All 115 Bracket and 56 Mold queries accepted by the old centre-sampled site were refused by the conservative columns. The Manifold schedule never reached this exterior fallback. Because every alternate result was identical at each reached decision, both fixed margins preserve the enabled route decisions and all measured witnesses. The trace reproduced the enabled paths and checked annotations on all three schedules. [Query coordinates and decisions](band-queries.csv)

### Planner refusal labels

These counts include repeated or discarded attempts where the planner records them. The posted labels count the reason carried by each selected lift, and the fed count is the number of certified posted stay-down connections.

| Label | Bracket off → on | Manifold off → on | Mold off → on |
| --- | ---: | ---: | ---: |
| Front has no certified approach from cleared stock | 27 → 27 | 30 → 30 | 871 → 871 |
| Blocked planning link endpoints | 13 → 13 | 43 → 43 | 69 → 69 |
| Closed departure route rejected | 0 → 0 | 795 → 795 | 267 → 267 |
| Recorded open pass-ending lifts | 67 → 67 | 1,018 → 1,018 | 63 → 63 |
| Posted stay-down certificate failed | 116 → 133 | 1,703 → 1,703 | 354 → 361 |
| Posted stay-down slower than lift | 15 → 0 | 0 → 0 | 9 → 3 |
| Posted certified stay-down fed | 8 → 6 | 12 → 12 | 14 → 13 |
| Scheduled pass has no arrival | 15 → 15 | 290 → 290 | 223 → 223 |
| Scheduled wall run has no arrival | 12 → 12 | 90 → 90 | 251 → 251 |
| Scheduled wall run has no transfer | 0 → 0 | 2 → 2 | 71 → 71 |
| Posted blocked arrivals | 13 → 13 | 5 → 5 | 11 → 11 |

### Pass-end departures

The offline replay checks the terminal station of every exported pass tag against the same strict predicate used by the closed-region pass-end study. It reproduces that study’s Bracket and Manifold totals on the flag-off paths. This run’s Mold export has 434 pass tags. A blocked endpoint rules out a chord starting at that endpoint under the strict predicate. An endpoint that clears still needs a route certificate. [Per-end receipts](pass-ends.csv)

| Sample | Ends off → on | Strict blocked off → on | Centre / protected / live / section off → on | Immediate rises off → on | Previously live-blocked discs clearing band / 0.010 / 0.020 mm |
| --- | --- | --- | --- | --- | --- |
| Bracket | 172 → 172 | 171 → 171 | 0 / 11 / 160 / 0 → 0 / 11 / 160 / 0 | 111 → 111 | 0 / 0 / 0 |
| Manifold | 1,761 → 1,761 | 1,740 → 1,740 | 5 / 4 / 1,731 / 0 → 5 / 4 / 1,731 / 0 | 1,704 → 1,704 | 15 / 15 / 11 |
| Mold | 434 → 434 | 420 → 420 | 0 / 4 / 416 / 0 → 0 / 4 / 416 / 0 | 334 → 334 | 3 / 2 / 1 |

The three Mold discs that clear the band are L3 chord 4592, L11 chord 16882 and L12 chord 11804. They also clear the original independent section check. These are endpoint tests. An immediate rise here is the first nonzero move following a pass tag rising in chart Z. The separately reported replay lifts include other raises between cuts.

## Coupon matrix

All 168 cases planned and completed tagged replay in each setting. The eight exact-fit variants recorded their expected refusal. The generated bases and twins matched the frozen inputs byte for byte. All 168 pairs of paths and checked annotations also matched byte for byte. These synthetic paths use the unposted planner, so the edited posted fallback had no calls at any of the three margins. The corpus covers planner and replay behaviour in both settings. Production camcheck and posted exact-stop seconds require the real sample operations. [19 + 2 coupon fixtures × 8 variants, both modes](coupons.csv)

In each setting, the coupon replay had zero contact and wrong-direction length, illegal-centre chords and protected overlap. Ten variants exceeded the normal ceiling for 3.821256 mm total. These were convex-band dump, all eight asymmetric-skin variants and short-side-band dump. Island-funnel mirror exceeded the finishing ceiling for 0.181815 mm. These 11 failures appear at all tested margins because the coupons bypass the edited site. The coupon paths also had 1,535 same-family crossings in each setting. Across the matrix, replay blended time was 11,241.541 s in each mode and mean plan wall time was 30.692 s off and 30.959 s on. [Coupon load witnesses](replay-witnesses.jsonl)

## Mold L11 probes

The fixed pinch retains **9,473 cells / 83.259 mm²** in both modes. Total L11 residue is **344.962 mm²** in both, compared with the kernel’s **170.886 mm²**. The frozen pinch is the largest four-connected patch the kernel removed and the flag-off replay left at L11. [Per-level receipts](levels.csv)

The run 20b blend probe recorded 481 open-front refusals across L11. Of those, 114 touched the fixed pinch. Six produced a lead, four passed the lead-chord certificate, and none certified the proposed exact stay-down ingress or the full candidate. Ninety-nine failed the predecessor reach test and nine more failed the four-gap length check. The built candidates hit two centre/protected chord refusals and four over-normal body refusals. The refused footprints cover 71.780 mm² of remaining pinch. The chord-certified lead footprints cover 1.705 mm². The resulting counts match run 20b’s L11 pinch. The proposed approaches use the earlier scheduled checker, upstream of the flagged posted fallback. [Blend receipts](blend-refusals.csv), [Run 20b probe](../run20b/step1.md)

The run 20t classifier on flag-on L11 recorded 692 events across the open-front and whole-lap labels. Residue is the union of final replay cells touched by the refused bodies within each class. The same cell can appear in several rows.

| Class | Open | Closed | Residue under refused bodies (mm²) | Kernel cleared there (mm²) |
| --- | ---: | ---: | ---: | ---: |
| i. Stock at inflated start, nominal lead clear | 12 | 0 | 1.310 | 1.310 |
| ii. Nominal-clear start, loaded lead | 10 | 0 | 0.000 | 0.000 |
| iii. Centre-domain excursion | 372 | 199 | 266.730 | 128.188 |
| iv. No clear start at either end | 4 | 0 | 0.000 | 0.000 |
| v. Candidate or search limit | 0 | 12 | 242.569 | 111.533 |
| vi. Other preparation gate | 83 | 0 | 34.673 | 34.673 |
| Union | 481 | 211 | 269.930 | 131.388 |

Four component retirements were matched, all in class iii. The class-i results use the prior classifier’s centre-sampled planning raster. Its 1.310 mm² is a footprint under refused body geometry. An emitted transfer would still need the conservative scheduled check, and the body would need its load certificate. The run 20t published table used an earlier planner head. [Per-event classification](mold-l11-classification.csv), [20t method and classes](../run20t/table.md)

## Reproduction

The raw plan outputs and replay receipts are under `/tmp/s5-run20c`. The three posted runs use the frozen `target/s5/{bracket,manifold,mold}` dumps and each sample’s run 15d `after-camcheck.json` as `S5_POST_MODEL`. Build release under `nix develop ~/src/github.com/gardnervickers/chipwise -c` with `CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1` and `-j 8`. Run `s5 plan <dump> <out> --fronts wavefront` and `s5 compare <dump> <out> --levels <whole schedule> --residue-data`. Unset `S5_VARIABLE_FRONT` and `S5_WALL_LEADS`. Export `S5_FRONT_INVENTORY=1` and `S5_TRACE_WALL_LEAD_STARTS=1` for the refusal counts. Invoke the release production `s5_after_camcheck` with `S5_SAMPLE` and `S5_AFTER_DIR` set to the corresponding sample and export. The run used the existing production test binary from run 20u. Tracked engine source has no changes between that build’s recorded planner commit and this run.

For the coupons, generate the 21 fixtures and their twins using `s5 coupons generate` and `s5 coupons twins`, then use the plan, compare and reach calls in `run16.py` on each variant with the selected flag setting. Coupon replay uses the frozen synthetic sections without a posted model. These fixtures have no production operation or posted exact-stop receipt.

Use `run20b/probe.patch` in a scratch crate with `S5_TRAVEL_BAND=1` and `S5_MEASURE_BLEND_LEVELS=11`. Filter the start trace to L11 before passing it to `run20b/measure.py`. For the L11 classifier and pass-end replay, apply `run20t/trace.patch` to a scratch crate with `git apply -p4 --reject`. Five hunks in `passes.rs` are expected to reject. Apply [diagnostics.patch](diagnostics.patch) with `git apply --unidiff-zero` to the partially patched crate. The latter reconciles the rejected hunks with the current planner and adds read-only measurements. Run with `S5_TRACE_PREP_REFUSALS=11` for the Mold classifier. Use `s5 pass-ends <dump> <export> <post-model>` offline for both modes. Its first-refusal order is centre legality, protected geometry, inflated scheduled columns, then section clearance. It queries the alternate conservative margins as offline measurements.

The focused wavefront and clearance tests yielded 19 passes and one ignored frozen-dump test. The candidate executable with its flag unset reproduced the Bracket baseline across all checked motion fields on all seven levels. [Receipt collection script](measure.py)
