# S5 run 22L11

## Guard redo

`settings.rs` is byte-identical to the parent of `9de31dd1`. The recording planner reads the existing roughing strategy options through the registry and registers both planners with `targets::ROUGHING`. The `origin/main` guard at `f11dd8a9` scanned 50 operation kind strings and counted zero matches in `section_dump.rs`. Both local release guard tests and Bracket's release recording-versus-stock span equality check passed. Commit `40844093`.

## Slivers, residue and wall excess

| Sample | Tracker | Wavefront fallback | Default wall finisher | Regional seam | Total slivers |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mold | 67 | 11 | 258 | 0 | 336 |
| Manifold | 80 | 0 | 448 | 0 | 528 |

The default wall-finisher input masks contain the plurality of sliver cells for 77% of Mold slivers and 85% of Manifold slivers. The two-pitch seam test also assigns zero sliver components to the tracker-to-wavefront seam. The primary seam does contain 0.193 mm² of Manifold sliver cells from components assigned to another scope by plurality. Even counting any sliver cell within two pitches of any regional handoff edge gives 22 of 336 in Mold and 96 of 528 in Manifold. The measured regional seam therefore accounts for a minority of slivers under the broader test. [Per-level assignment](slivers-by-source.csv) · [Attribution method and sensitivity](slivers.md)

Reachable residue on Mold is 342.545 mm² in tracker scope, 469.274 mm² in regional wavefront scope and 92.522 mm² in wall-finisher scope. On Manifold, the wall-finisher portion contains 969.223 of 1,042.453 mm² of reachable residue and 288.267 of 323.201 mm of wall above tolerance. These figures assign spatial responsibility using captured handoff stock. A scope can cover stock that an earlier planner also attempted.

The diagnostic plans reproduced the frozen 22L10 paths, tags, gaps, inter-level transfers, and fallback notices on all 30 measured levels. The independent replay matched the archived sliver counts, areas, residue and wall lengths for every level. Bracket's seven levels had no fallback calls in 22L10, so their seven slivers, 38.153 mm² of residue and 1.042 mm of wall above tolerance all fall in tracker scope. [Joint geometry and counting method](replay_measurement.sh) · [Measurement patch](measurement.patch)

## Fallback causes

| Terminal tracker evidence | Events | Summed live handoff mm² | Unique live mm² within cause and level |
| --- | ---: | ---: | ---: |
| No seed | 27 | 7,875.721 | 7,702.330 |
| Coverage floor | 1 | 2.294 | 2.294 |
| Selector undefined | 1 | 24.645 | 24.645 |
| Converging gap | 0 | 0.000 | 0.000 |
| Other | 27 | 8,078.203 | 7,751.751 |

All 56 archived events matched in order, kind, notice and location. There were 39 regional switches and 17 wall-finisher calls. All 56 measured below the 90% coverage floor. The coverage-floor cause entry is the single event with that trigger and no specific refusal. The no-seed bucket includes 15 failed regional starts and 12 failed wall approaches. Mold L3 supplied the terminal attempt whose tracker selector could not bracket a level. The other bucket contains 14 centre-domain or protected-clearance refusals, nine scheduled left-side-load refusals and four wall candidates without sustained right-side cutting.

The area is live planning-raster stock at each handoff. Same-level events can overlap. The unique column unions footprints for each cause and level, and causes can still overlap. Manifold L1 had the most unique handoff stock at 1,443.876 mm² across three regional switches. One failed scheduled cut direction and two failed geometric clearance. [All event records](fallback-events.csv) · [Per-cause areas](fallback-causes.csv) · [Manifold L1 map](manifold-l1-fallbacks.png)

## External check on the default wall finisher

The 17 calls passed a separate level-wide gate after the tracker exhausted its component and wall offers. The gate selects reachable stock within one tool radius of the legal centre domain, excluding exact-fit cavities, and calls the finisher if coverage is below 90%. The resulting masks contain 347 edge-connected pieces. The ledger records each call's refusal, mask size, bounds, component shapes and overlap with previous regional wavefront handoffs. [Wall routing and results](wallfin.md) · [17 call records](wallfin-regions.csv) · [347 connected pieces](wallfin-pieces.csv)

For each measured level, both offline arms start with a common stock model rebuilt from earlier frozen 22L10 cut and entry paths. The variant from one level never becomes the input to a later level. Both arms retain their own roughing moves and disable the dedicated default wall finisher. The tracker arm also disables regional and empty-section replacements. Every comparison clips the evaluator measurements to the original wall handoff mask. All 34 offline levels replayed with zero planner cut or entry omissions and zero evaluator gaps.

Manifold L2 and L3 are worst by reachable residue after the original wall-finisher run. At L2, the frozen baseline, tracker-only and wavefront-only arms leave 229.008, 269.895 and 268.260 mm² in the mask. At L3 they leave 226.503, 269.077 and 267.495 mm². Both alternatives leave fewer slivers in those two masks because more stock remains in larger connected deposits. These runs compare planner arms from a shared prefix for the observed levels, with shape and area evaluated at each level. [Manifold L2](manifold-l2-wallfin.png) · [Manifold L3](manifold-l3-wallfin.png) · [Offline replay driver](replay_wall_finisher.sh) · [Offline patch applied after the measurement patch](wallfin-measurement.patch)

## Isolated operation timing

| Operation | Repeat 1 s | Repeat 2 s | Repeat 3 s | Min plan s | Min CLI s | Host 1-minute load range |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | 43.615 | 45.706 | 45.886 | **43.615** | 43.878 | 11.85–20.33 |
| Mold | 127.574 | 115.095 | 124.261 | **115.095** | 115.579 | 18.50–37.34 |
| Manifold | 799.383 | 872.477 | 897.130 | **799.383** | 799.788 | 8.63–50.49 |

Each release run planned a complete operation with the tracker and link choice enabled. The operation timer sums the level timers, including stock preparation, link certification and inter-level transfers. Each minimum comes from three whole-operation sums. The CLI wall time also includes input, process startup and output.

The harness ran the nine operations serially and recorded the shared host’s one-, five- and fifteen-minute load averages at process start, every five seconds during execution and at exit. It set build and test thread limits to eight and `RAYON_NUM_THREADS=4`. The planner reported one planning thread for every level. All 111 repeated level results matched the frozen geometry and fallback notices. [Per-run timing](plan-runs.csv) · [Per-level timing](plan-levels.csv) · [Operation minima](plan-operations.csv) · [Host load samples](plan-host-load.csv) · [Timing harness](measure_plan_time.py)

### Manifold CPU profile

| Five leading named costs | Samples | Sampled CPU s | Share |
| --- | ---: | ---: | ---: |
| Euclidean distance | 199,032 | 398.064 | 50.62% |
| Residual-stock enumeration within a box | 82,282 | 164.564 | 20.93% |
| Residual-stock cell enumeration | 20,576 | 41.152 | 5.23% |
| Planar segment intersections | 18,363 | 36.726 | 4.67% |
| Wavefront pass clipping | 11,248 | 22.496 | 2.86% |

The separate full-operation perf run recorded 393,159 userspace task-clock samples at a 2 ms period, covering 786.318 sampled CPU seconds. The profiled planner took 787.140 s and matched all 12 frozen levels. The capture recorded zero lost events and resolved every sampled instruction pointer to a leaf symbol. The shares use all sampled periods as their denominator and identify exclusive leaf costs. [Grouped costs](manifold-perf-costs.csv) · [Leaf symbols](manifold-perf-symbols.csv) · [Capture metrics](manifold-perf.json)
