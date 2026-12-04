# S6 day 1 · Bracket

**Blocked at the pinned production check.** The linked schedule reached the post, which reported 162 wrong-direction moves covering 4.409 mm and 871 exported cut chords missing from posted motion.

The first Bracket L0 and L3 pictures were committed at `fc5418e7` before the posting build and checks. Colours show the estimated angle divided by the section aim of 45.6°. The yellow area is all stock left in the section model.

- [Bracket L0, first offsets](bracket-l0-first.svg)
- [Bracket L3, first offsets](bracket-l3-first.svg)

## Polygon model

The spike uses `clipper2-rust = 1.2.0`, the same pure-Rust port pinned by S5. Its sources and dependencies were cached and the standalone crate built offline under the Nix shell. The port uses the Boost Software License 1.0. Its integer booleans work on a 0.00001 mm grid and carry oriented outer and hole rings. Round joins and round-ended cutter sweeps use polygonal arc samples at a nominal 0.008 mm sag. Round transitions reach the post as tessellated arcs.

Each level starts from its S5 section dump. The stock state is a 2D removable polygon and the planner subtracts the swept cutter footprint after each pass. Protected solids constrain the centre paths. This model assumes the frozen section and a circular footprint at the selected depth. Axial entry, incoming stock from prior levels, and 3D cut direction are judged using the existing S5 linking and posted replay. The planner emits no chord certificates. It plans on one thread with a single parameter set and constant feed.

The first candidate clips offsets of the original stock envelope at the centre domain and follows the wall separately. A clipped run can start in stock and its far end can cut across a residual shoulder. Several L0 roughing runs start inside isolated band ends with sampled initial exposure above 100°. L0 and L3 respectively have about 30.4 and 3.3 mm of travel above 1.25× aim in the 2D dump. The first geometric residue totals are 539.94 mm² and 23.78 mm². L0 includes narrow recesses whose openings are smaller than the cutter, so its all-residue total uses a different definition from the S5 reachable-residue metric.

## Candidate sent to posting

[Bracket L0](bracket-l0.svg) and [Bracket L3](bracket-l3.svg) use the revised planner at `d3bfdfcb`. It offsets the union of the remaining removable stock and the protected solids, then joins that offset to a wall rail. The wall join is rounded on the cleared side. The closed loops address blocked approach points at the ends of clipped runs. A look-ahead estimates the remaining band width with polygon containment. It takes a whole final band at up to 1.25 stepovers and only schedules a split if each estimated strip is at least R/4. This is a whole-front estimate. Local overload-specific loops and minimum strip width at individual wall joins remain unfinished.

| Level | First passes | Revised passes | Revised section residue, mm² | Revised geometric reachable residue, mm² | Travel above 1.25× aim, first → revised |
|---|---:|---:|---:|---:|---:|
| L0 | 27 | 17 | 549.98 | 20.75 | 30.38 → 81.40 mm |
| L3 | 13 | 6 | 24.05 | 12.01 | 3.30 → 15.41 mm |

Reachability in this table is the 2D centre domain expanded by the cutter footprint. The revised candidate closes the runs at the cost of traversing the finished wall again on successive bands. Across all seven levels, the two candidates produced 9.50 and 27.04 metres of cut chords respectively. About 18.92 metres of the revised chords had zero sampled contact in the planner dump. Its length-weighted positive-contact p50/p95/max was 47.5° / 52.5° / 130.0°. Red in the pictures clusters at the wall joins and near the L0 recess entrance. The geometric change improved continuity and made engagement and air travel worse.

The S5 chooser linked all seven revised levels with 46 motion-time substitutions, two S5 staged leads and no omitted cut or entry chords. It reported zero intra-level lifts. It wrote ordinary `level-N-after.json` receipts, including the original cut samples, pass tags, lead tags and link tags. Both S5 tools read that format unchanged. The bridge is under `cam/spikes/s6-flow/posting/` and builds into a new scratch tree from S5 adapter `3c1a318a` and patched app `3433b29e`. The repository's existing files and the run 58 verification worktrees were read-only inputs. The standalone SVG renderer follows the S5 path plot layout and reads the engagement dump directly. The project Nix Python environment did not include Matplotlib.

## Bracket comparison

Archived kernel and 22L10 tracker baselines come from the [22L10 whole-operation report](../../s5/iter4/run22L10/report.md) and the corresponding S5 evaluator receipts. Exact-stop non-cutting time includes fed links and rapids. Entry is tracked separately. Blended times, reachability, slivers, cleanup, short removing passes and engagement use the S5 evaluator definitions. A short removing pass is shorter than three tool diameters.

| Metric | Kernel | 22L10 tracker, link choice on | Flow |
|---|---:|---:|---:|
| Exact-stop cutting, s | 718.956 | 307.420 | 2,995.958 |
| Exact-stop non-cutting, s | 622.367 | 135.125 | 20.885 |
| Blended cutting, s | 301.879 | 219.735 | 703.905 |
| Blended non-cutting, s | 526.470 | 112.019 | 15.997 |
| Reachable residue, mm² | 46.195 | 38.153 | 36.615 |
| Slivers | 0 | 7 | 231 |
| Cleanup passes | 150 | 4 | 1 |
| Removing passes under 3 diameters | 1,463 | 49 | 0 |
| Lifts | 424 | 84 | 0 |
| Engagement p50 / p95 / max, degrees | 38.5 / 44.5 / 49.5 | 43.5 / 47.5 / 56.0 | 1.0 / 47.0 / 122.5 |
| Plan wall time, s | 1.818 | 137.899 | 11.585 |

Baseline planning times are the archived minima. Flow planning is the sum of the seven measured geometry calls, with another 4.515 s in linking. The Flow column describes a rejected candidate. The evaluator succeeded and based its blended numbers and section metrics on the linked receipt. The exact-stop numbers describe the decoded program written by the production pin. The pin identifies 18.63 m and 2,094.78 s of air cutting. The low non-cutting time therefore comes with much more time classified as cutting. The zero short-pass count also reflects the choice to keep entire contour loops as passes.

## Production stop

The single Bracket run of the production pin from [run 49](../../s5/iter4/run49-verify/report.md) exited 101. It recorded zero engaged fed links, rapid stock collisions, entry violations, linker-omitted cuts and linker-omitted entries. The first wrong-direction witness is on the first L0 sweep, in chart coordinates (9.340775, −5.817000, −4.2) mm. Winding the closed contour with stock on the right was insufficient at the tangent approach and transitions. The first witness falls on the tangent lead as it first engages stock.

The pin matched 119,276 of 120,147 exported cut chords to actual posted moves. The 871 misses comprised 212 / 264 / 144 / 75 / 46 / 72 / 58 from L0 to L6. Of these, 851 were shorter than the 0.0001 mm post increment. The longest missing chord was 0.0001082 mm. This points to a separate resolution problem in the tessellated output. Near-constant load has also failed at the wall joins.

The revised source uses generic polygon offsets, round joins, wall-envelope closure and tangent approaches. Local overload-specific loops remain unfinished. The prepared-native bridge compiled and its input was staged separately. Following the stop-on-blocker rule, the day ended at the failed pin and the run 58 exact dexel audit remains unmeasured for S6. App integration and work on other samples remain gated on an acceptable Bracket result. The trait in the pinned branch is local to `cam/spikes/s5-front/src/native.rs` at `3c1a318a`.

## Reproduction

The planning CLI takes an output directory followed by section JSON paths. The raw receipts contain per-point angle and radial depth in the same order as the pass points. The figure script accepts a section, a raw receipt, a title and a destination. All jobs ran in the main project Nix shell with a four-job build cap. No full check ran.

The scratch receipts on this host are in `/tmp/s6-flow-day1-first` and `/tmp/s6-flow-day1-final`. The linked and evaluated candidate is in `/tmp/s6-flow-day1-after`, including `pinned.log`, `after-camcheck.json` and `metrics.json`. The bridge executable built by `cam/spikes/s6-flow/posting/build.py` is `/tmp/s6-flow-posting/target/release/s5`.

Run the bridge's `link-flow DUMPS RAW AFTER` with `S5_LINK_CHOICE=1`. Evaluate the same linked directory with `S5_SLIVER_GATES=1 /tmp/s5-run22L10/s5-final compare DUMPS AFTER --levels 0,3`. The production test is `s5_after_camcheck --ignored --nocapture --test-threads=1` in `/tmp/s5-run49v/receipts/production/release/deps/chipwise_cam`, with `S5_SAMPLE=bracket`, `S5_AFTER_DIR=AFTER` and `S5_AFTER_CAMCHECK=AFTER/after-camcheck.json`. The staged native command is `s5 post-flow STEP /tmp/s6-flow-day1-native` with the Bracket STEP from the scratch app. Replay processes use `RAYON_NUM_THREADS=1`.
