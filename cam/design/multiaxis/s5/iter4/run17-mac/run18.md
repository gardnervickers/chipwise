# S5 run 18 evaluator orientation

The evaluator gave identical geometric metrics and geometric gate results on a fixed path and its four twins. A second check transformed each of the 13 emitted coupon paths in place and matched all 52 fixed-path comparisons. The independently replanned coupons also gave matching measured verdicts across all five variants in run 18. Two coupons pass the run 16 measured gates across all five variants. Including all additional compare orderliness gates gives **0/13**. The posted three-sample schedules still reproduce the 17d motions and posted receipts.

## Load and crossing gates

The evaluator projects stock, section boundaries and motion into a common stock-attached frame. The seam and its incident geometry supply the origin and axis. Ordered geometric landmarks choose the normal sign. The frame expresses distances at a reference cutter radius and snaps projection roundoff below both the grid pitch and the geometric verification tolerance. Replayed witnesses map back to the input frame. Lengths return in mm and areas in mm². The section transform carries the supplied ring seam, including when a mirror restores winding. Reserializing a ring with a new seam can change the finite raster phase.

At each along-chord station, the cutter's heading and its normal define a forward semicircle. The replay probes stock at radius R and at an inset of R/64. Recent sweeps are analytic discs over the committed stock mask. A cut chord is loaded when any station has an occupied arc longer than **R/8**, about 7.16°. The previous cutoff was 5°. The margin suppresses grazing cells and isolated occupied angular bins without tying the decision to a raster pitch.

For clear-transit crossings, stations cover the previously unswept travel capsule, including its end caps. Midpoint samples measure occupied width along each chord normal. The diagnostic requires occupied width greater than **R/16** at a station to classify contact. The cell-centre capsule check remains the clearance verifier, with a margin of R/120. Its thin contacts can therefore fail the clearance gate while the crossing diagnostic classifies the chord as clear. Cut and travel crossing counts use proper interior intersections. Coordinate bounds only prune candidate pairs.

**Gate X requires zero proper crossings between distinct passes in the same classified family.** The tagged replay at 087773b4 already used that gate. Run 18 also removes the loaded-crossing gate from the untagged kernel comparison. Loaded, clear-transit, between-family and lead crossings are diagnostics.

## Metric audit

| Metric | Status | Geometry and limits |
| --- | --- | --- |
| Loaded and clear-transit crossing pairs | Fixed | Chord-frame arc and width measures over stock in an equivariant frame. Relative load thresholds reject thin contacts. |
| Same-family gate, between-family and lead pairs | Invariant | Pass ownership follows chord and pass tags. Intersection uses cross products and interior parameters. The bounding-box sweep can change witness order. |
| Reversals | Fixed | Arc-length history, dot products and a mixed-turn or cusp test use cutter units. Ignore turn signs within the endpoint rounding bound. The bound removes four false reversals observed in an intermediate Mold replay. |
| Neighbour angle p95 | Fixed | Exact segment distances select the neighbour. On an equal distance the smaller unsigned turn wins, independent of the index traversal. Both directed and folded angles are recorded. |
| Spacing CV | Invariant in the evaluator frame | Length-based stations and Euclidean nearest-segment distances feed the coefficient of variation. Spacing divided by radial width also uses the corrected stock samples. |
| Adjacency and region order | Invariant in the evaluator frame | Compares consecutive passes within the same section component using a stepover-relative distance. Canonical winding, containment and local arithmetic keep reflected region ownership consistent. |
| Heading jumps and smoothness | Invariant | The absolute angle uses the cross and dot products of consecutive headings. Degrees per mm have inverse-length units. |
| Tiny moves, short passes and station returns | Invariant in the evaluator frame | Uses grouped chord length, radius-relative distances, heading boundaries and chord-index exceptions. Counts and normalised lengths match on the fixed paths. |
| Fed air and below-5° share | Fixed | Uses the existing 5° load criterion and groups fed motion by heading. The stock coverage and positions now come from the same moving raster. |
| Lateral engagement p95, entry load and load bands | Fixed | The forward arc is already chord-relative. The canonical stock raster and cutter-relative longitudinal pitch keep angular bins and length weights comparable. The refined ceiling check uses the same stock. |
| Reach and residue in `coupon_reach.rs` | Fixed | The independent oracle still subtracts swept capsules from reachable removable stock. Its R/64 lattice moves with the section. A 2× twin has 4× the area. The finite lattice approximates continuum area. |
| `grid.rs` rasterisation and travel contact | Fixed for equivalent serialized input | Scanlines and cell centres use the evaluator frame. Their finite boundary error remains in physical area and contact estimates. The shared capsule primitive used by the planner retains its existing behaviour. |
| Protected overlap, legal centres, lead tangency and finishing records | Invariant in the evaluator frame | The vector checks use normalized coordinates and tolerances. The finishing witnesses and residue quads are emitted in physical coordinates. |
| Signed climb and counter-flow | Physical exception | A literal reflected cut swaps the loaded side about its heading. With a fixed spindle sense this can change the climb result. Reflect spindle sense as well for an equivalent directed cutting operation. Replanned coupon mirrors use the physical one-spindle convention. |
| Seconds and machine-axis cost | Physical exception | A larger operation takes a different time at the same feeds and accelerations. Physical axis limits can make a rotated posted path take a different time. The posted controller model and physical replay stay in their machine frame. |

## Coupon and twin replay

The corpus used `run16.py coupon-twins` and `s5 coupons twins`, with one process at a time. All 65 plan and tagged replay commands completed on each tree. All 65 serialized paths, tags and associated motion metadata match 17d byte for byte at their corresponding variant. The separate fixed-path comparison used the original emitted base motion for every transformation, including matching transforms on the part, stock and finishing records. All 52 comparisons agreed on integer counts and geometric verdicts and within **1e-9 absolute** on scalar metrics in base units. It checked the separately rasterized reach receipt. The Rust regression also exercises a loaded crossing and a clear-transit crossing, and changes one pass family to demonstrate that the same pair then fails X. Its mirror explicitly checks the side change under a fixed spindle. Time at 2× and world-coordinate witnesses use their physical units. [Fixed-path receipts](run18/fixed) · [Fixed-path comparisons](run18/fixed.log)

The gate columns list failures for base, rotation, shift, reflection and 2×, in that order. P means all measured run 16 gates pass. E is engagement, D is climb, C is at-depth clearance, **X is same-family crossings**, V is reversals, T is unexcepted tiny moves, R is reachable residue, and G is legal centres and protected overlap. O needs a posted schedule and M is visual review. The 2/13 count uses the measured gates and the run 16 relative twin test for family histogram, cut length and residue. b and c pass that count. b retains a fed-air orderliness miss, and c retains pattern, spacing and short-family orderliness misses. Including the automated orderliness gates gives 0/13 on both trees. [17d gate results](run18/baseline/coupon-gates.json) · [Run 18 gate results](run18/final/coupon-gates.json)

| Coupon | 17d gate failures on base / rot / shift / mirror / 2× | Run 18 gate failures across all five | Loaded crossing diagnostic per variant, 17d → 18 | Base lateral p95 °, 17d → 18 | Base reachable residue mm², 17d → 18 |
| --- | --- | --- | ---: | ---: | ---: |
| a straight band | CTR / CTR / CTR / CTR / TR | CTR | 5 → 4 | 46.0 | 61.594 |
| b convex band | P / P / P / P / P | P | 0 | 40.0 | 1.195 |
| c round pocket | P / P / P / P / P | P | 0 | 43.0 | 2.531 |
| d off-centre rectangle | VT / EDCVTR / VT / VT / VT | VT | 0 | 36.0 | 0.984 |
| e one boss | VTR / ECVTR / VTR / VTR / VTR | VTR | 0 | 41.0 | 820.222 |
| f two bosses | VTR / ECVTR / VTR / VTR / VTR | VTR | 0 | 42.5 | 77.607 |
| g narrow channel | R / R / R / R / R | R | 0 | 15.0 | 30.902 |
| h bottleneck | VTR / ECVTR / VTR / VTR / VTR | VTR | 0 | 39.5 | 822.340 |
| i funnel | VTR / ECVTR / VTR / VTR / VTR | VTR | 0 | 40.5 | 186.539 |
| j reserved bore | VTR / ECVTR / VTR / VTR / VTR | VTR | 0 | 40.5 | 208.459 |
| k one-pass skin | R / CR / R / R / R | R | 0 | 28.5 | 2.268 |
| l asymmetric skin | CTR / CTR / CTR / CTR / TR | CTR | 7 → 4 | 37.0 → 37.5 | 2.294 → 2.312 |
| m tool diameter | T / T / T / T / T | T | 0 | 0.0 | 0.000 |

X passes on all 65 variants in both runs. The isolated rotated d loses 11,022 uncleared travel counts, including 9,474 rapid failures. Its false non-climb length goes from 1.229 mm to zero and its independent reachable residue from 7.664 to 0.984 mm². Fed-air share falls from 30.67% to 7.87% there. The rotated g p95 goes from 17.5° to 15.0°. Across e, f, h, i and j, the rotated contacts and unrecorded engagement excursions disappear. The doubled a and l now fail C like their base paths because the clearance margin doubles with R. The replan mirror of d, e, f, h, i and j still differs in family histogram or in the length and residue comparison, which uses a 3% tolerance with a 1 mm² residue floor. These paths differ from the reflected base motions.

The shared frame changes raster phase and the cutter-relative depth tolerance changes the active taper of a ramp on the doubled inputs. Counts and values that moved include clear-transit crossings, engagement bands, short cutting runs, fed-air runs, tiny-move length, angular quantiles, spacing and independent/evaluator residue. The largest changed rotation clear-transit count is i, from 56 to 116. The largest change in base neighbour p95 is l, from 12.666° to 11.321° due to the nearest-heading tie rule. The full comparison records every changed field above 1e-9 and every changed integer count, including individual event witnesses. [Coupon deltas](run18/coupon-deltas.json) · [Coupon delta summary](run18/coupon-deltas.txt)

## Whole-sample posted replay

The first baseline is a fresh release build of merged 17d `087773b4`. The scheduled path, tags, transfers and gaps match the archived 17d output across all 37 levels. Run 18 reproduced those same schedule bytes. The focused STEP-to-post replay verified the output on the physical machine chart. Posted zero gates cover fed-link stock contacts, wrong direction, rapid collisions, omitted source cut and entry chords, entry violations and missing levels. Non-cutting time includes fed links and rapids. The reachable residue is the sum of evaluator reachable residue over all scheduled levels. The reference kernel totals round to 46, 954 and 350 mm².

| Sample | Posted zero gates 17d / 18 | Cycle 17d → 18 / kernel s | Non-cutting 17d → 18 / kernel s | Measured plan 17d → 18 / budget s | Reachable residue 17d / kernel mm² | Reachable residue 18 / kernel mm² | Coupons 17d / 13 | Coupons 18 / 13 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Bracket | All zero / all zero | 472.057 → 472.057 / 1342.299 | 95.855 → 95.855 / 622.617 | 2.331 → 2.853 / 3 | 33.425 / 46.195 | 33.425 / 46.195 | 0 strict, 2 run 16 | 0 strict, 2 run 16 |
| Manifold | All zero / all zero | 1984.544 → 1984.544 / 2601.596 | 140.283 → 140.283 / 844.841 | 2.674 → 3.325 / 3 | 5641.910 / 954.448 | 5641.910 / 954.448 | 0 strict, 2 run 16 | 0 strict, 2 run 16 |
| Mold | All zero / all zero | 1407.018 → 1407.018 / 1720.449 | 223.539 → 223.539 / 542.651 | 3.624 → 4.359 / 5 | 1327.069 / 350.271 | 1327.069 / 350.271 | 0 strict, 2 run 16 | 0 strict, 2 run 16 |

The posted cycle and non-cutting estimates match exactly. Plan time is wall clock. The first candidate replay timed Bracket, Manifold and Mold at 2.428, 2.752 and 3.726 s. A later run with the final executable produced the higher values in the table. Two serial, alternating-order measurements gave 17d → 18 ranges of 2.690–2.790 → 2.647–3.187 s for Bracket, 2.953–3.189 → 2.995–3.060 s for Manifold, and 3.824–4.056 → 3.994–4.066 s for Mold. Some runs exceeded the 3 s budgets. The repeated measurements show variability, and the planner source and schedule bytes match. [Paired wall-clock measurements](run18/paired-times.log)

The scheduled planar diagnostic p95 is 45.5°, 43.5° and 43.5° on both builds. The reversal totals also match at 0, 13 and 9. Bracket's loaded and clear-transit crossing counts stay at 0 and 57. Manifold's go from 39 to 31 and 123 to 245. Mold's go from 39 to 35 and 92 to 116. The thresholds reduce grazing-cut assignments and classify more diagnostic transits as clear. Same-family counts stay at 0, 0 and 10. The 10 pairs still fail Mold's planar X gate. They are separate from the zero posted contact and omission checks.

Bracket, Manifold and Mold have maximum per-level neighbour p95 changes of 0.166°, 0.272° and 0.138° from the equal-distance heading rule. Raster phase and station rounding cause the remaining small changes in under-load time, engaged and low-load length, fed-air measures, load error and smoothness. Mold's over-finishing-limit planar witness drops from 0.093750 to 0.046875 mm. 17d and run 18 posted receipts (190 MB / 152 MB, kept local on the Mac, not committed) · [Sample evaluator deltas by level](run18/evaluator-level-deltas.txt) · [Kernel and spike metric deltas](run18/sample-deltas.json)

## Checks and scope

The focused Nix release evaluator run passed **24 tests** with the existing fixture-dependent prototype test ignored. Cargo used eight build jobs and offline mode. Evaluation, corpus runs and posted replay used one thread. Invalid cutter and pass-tag inputs generated gaps with level, whole-section region, reason and scoped removable area. The next valid level still evaluated. A chord beyond the sampling budget also generated a gap. These cases establish recovery for the evaluated inputs. Arbitrary resource exhaustion and I/O failure remain unverified. [Focused test log](run18/focused.log) · [Gap receipts](run18/gaps)

The added-source scan against `087773b4` included the untracked evaluator frame. It found zero hits for `114`, `84`, `104`, `74`, `8.4` or `16.8`, zero sample names, and zero hard-coded level/depth comparisons. The coordinate hits are synthetic test points, the prescribed test transforms, the unit axis fallback and the depth-zero coordinate origin. `git diff --check` passed. [Scanned source](run18/added-source.txt)

Changes are under the spike in `README.md`, `run16.py`, `src/{compare,coupons,eval,main,render}.rs` and `src/eval/{coupon_reach,frame,leads,motion,orderliness,run14c,tests,verify}.rs`. The evaluator frame is new. This report is the requested documentation. The planner, wavefront, traversal and production crates retain their original source. No commit was created.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
manifest=cam/spikes/s5-front/Cargo.toml
nix develop --offline -c cargo test -j 8 --offline --release --manifest-path "$manifest" eval:: -- --test-threads=1
nix develop --offline -c cargo build -j 8 --offline --release --manifest-path "$manifest"
python3 cam/spikes/s5-front/run16.py coupon-twins --out /private/tmp/s5-run18-example
```
