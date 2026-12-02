# S5 front-following spike

## Run 4

Run from the workspace root. The Bracket dump from run 3 is reused. This run
regenerated the default top roughing dumps for Manifold and Mold.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
for sample in manifold mold; do
  S5_SAMPLE="$sample" RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1 \
    nix develop -c cargo test --release -j 6 -p chipwise-cam --lib s5_section_dump -- --ignored --nocapture
done
nix develop -c cargo build --release --offline -j 6 --manifest-path cam/spikes/s5-front/Cargo.toml
nix develop -c cargo test --release --offline -j 6 --manifest-path cam/spikes/s5-front/Cargo.toml plan::
nix develop -c cargo test --release --offline -j 6 --manifest-path cam/spikes/s5-front/Cargo.toml eval::
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run4
for sample in bracket manifold mold; do
  "$s5" plan "target/s5/$sample" "$out/$sample"
  "$s5" compare "target/s5/$sample" "$out/$sample"
done
```

[Run 4 report](out/run4/report.md) gives the per-level metrics, totals and gap
locations. Each `metrics.json` includes the independent after replay. Each
`level-*-after.json` includes the emitted path, stage timings, allowances and
planner diagnostics. Paired PNGs rank the later levels by baseline reversals,
then baseline station returns, then ascending level index. The number of
omitted early levels is the schedule length divided by three, rounded up,
for schedules of at least three levels.

The planner requires at least half aim over 90% of a spiral revolution.
Rectangular exterior blanks use equal divisions of each band's width.
When the bands lose their full wrap, the passes run one way with checked
tangent arcs. The shortest clear route among the tested return lanes holds
depth between passes. The planner checks the inflated cutter capsule
against remaining stock and rejects crossings with earlier transition
chords. Short local wall approaches reduce corner bites before the checked
continuous contour. The contour is tagged separately from its approach.
`low_load_cut_mm` counts cutting below one quarter of aim, with the tagged
wall contour reported as `wall_contour_mm`. The baseline path carries no
final wall tag. After-path `Lead` moves are checked as clear travel.

The section replay independently checks centre-domain containment, protected
overlap, swept clearance with a 0.05 mm margin, planar climb and the normal
and finishing engagement ceilings. The replay checks the entire finishing
record against the strict 1% cut-length limit. The same parameters apply
across all three samples. The limits apply at the dumped cutting plane.
A reused helical entry uses the source descent wherever it passes the
section geometry checks. If its floor orbit saturates engagement, the
planner can replace the final at-most-0.05 mm of descent with stationary
axial motion at the last verified XY and leave the rest of the pocket as a
gap. Linear ramps that fail the floor check are recorded as blocked.

- **Bracket.** Five loaded revolutions and 63 strip passes, including 57
  consecutive down returns. Every level has one continuous wall contour,
  zero reversals and zero crossing leads. Total cut is about 12,100 mm
  against 10,920 mm of baseline engaged cut. Estimated cycle falls from
  828 to 411 s and every level is faster. Reachable and total residue hold
  or improve on every level. The remaining 13.39 mm² notch lobe on each of
  levels 0–2 is near chart (4.55, 41.95). The narrow enclosed slot on level 0
  lies outside the cutter's reachable footprint. Level 6 median is 20.5°
  including its low-load final contour, against 43° across the operation.
- **Manifold.** Twelve shortened helices and five committed corner arcs.
  The floor orbit fails near chart (37.36, 37.00) on level 0, where the largest
  uncut patch is 2,029 mm² near (43.27, 37.36). The level 5 and 6 images show
  two seed footprints beside the island and a large uncut pocket. Level 4
  emits no floor motion and level 7 has entries without planar clearing.
  The cycle estimate falls as reachable residue rises from 954 to
  12,597 mm².
- **Mold.** Twelve shortened helices and three loaded revolutions. Level 6
  clears the isolated round region fully. The generic exterior passes
  repeatedly lift and leave broad patches beside the left island on levels
  7–12. Level 11 leaves 1,201 mm² near chart (47.39, 40.08) and an uncut
  strip in the oblong pocket. Level 12 leaves two flank patches near
  (49.36, 24.14) and (49.55, 60.80). The cycle estimate rises from 878 to
  1,301 s as the after path clears more stock in several thin baseline
  levels. Reachable residue falls from 47,823 to 13,489 mm² overall.
- **Both enclosed samples.** No trochoid passed the clearance and load
  checks. Mold corner proposals stayed blocked. The after paths have zero
  independent verification violations across the 36 section levels.
  The section replays and cycle model cover the dumped top roughing ops.

## Run 3

Run from the workspace root.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
S5_SAMPLE=bracket RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1 \
  nix develop -c cargo test --release -j 6 -p chipwise-cam --lib s5_section_dump -- --ignored --nocapture
RUST_TEST_THREADS=6 nix develop -c cargo build --release --offline -j 6 \
  --manifest-path cam/spikes/s5-front/Cargo.toml
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run3
"$s5" plan target/s5/bracket "$out"
"$s5" compare target/s5/bracket "$out"
```

The dump defaults to Bracket and also accepts `S5_SAMPLE=manifold` and
`S5_SAMPLE=mold`. All three release dumps passed span equivalence against the
stock planner and produced the independent posted replay. The dump writes
`target/s5/<sample>/`, or the equivalent under `CARGO_TARGET_DIR`. The spike
owns its planner stock rasters. The evaluator rebuilds stock for each path.
The after JSON contains incoming chords, fallback notices, per-gap area and
reason, finishing stretches, and stage timings. The comparison writes per-level
metrics, before and after views in the same viewport, and paired images for
the three later baseline levels with the most reversals and station returns.

## Why the contour split

The first level 0 distance trace was closed and had stock on the right on
every chord. Clipping threw out 117 of its 589 chords. A 1.8 mm nominal
radial cut overshot the legal wall on faces with about 1.66 mm of stock.
Clipping also split later traces where a face had already cleared. On the
surviving pieces the open-stock minimum-radius guard rejected the tight
corners from tracing the raster at roughly `R - stepover`. The open-edge
rails and roll arcs operated on the resulting fragments. They left separate
entries and exits at the corners and broke up the thin faces further.

## Planner changes

- For a rectangular blank with four classified open edges and an exterior
  wall, build a clockwise spiral of nested rounded envelopes. The four faces
  move independently toward the wall. Each revolution blends with matching
  seam tangents and can pass through an empty side. The open-stock arcs use
  radius `1.025 R` before blending, and the chord guards verify the blended
  path. The generic distance-front path remains available for other geometry.
- Continue onto the centre-domain boundary shared with the wall offset.
  The flattened route has 0.012 mm of nominal chord clearance. Smoothing
  preserves the offset on the straight faces. Reentrant joins use a tangent
  fillet of `0.53 R`. Guarded smaller steps approach the wall when a direct
  transition fails. A full wall contour runs at the final offset.
- At the Bracket notch, the wall offset has a cusp near chart
  `(-0.05, 42.00)`. The 11.32 mm opening is narrower than the 12 mm cutter.
  A through-fillet leaves stock at the mouth. A terminal cut and two short
  locally re-entered cuts remove more of the reachable lobe. The remaining
  lobe trips the normal engagement ceiling, and no tested finishing arc
  completes it within the 1.25× ceiling and strict 1% length budget.
- Guard lead arcs as clear sweeps before emitting them as Lead. Approach
  segments that remove stock go through the climb and engagement checks as
  Cut. The planner drops roll-outs that would continue cutting. Planar links
  also check clearance, crossings and the departure and arrival headings.
  The evaluator counts each distinct planar Lead or Link chord that crosses
  a transition chord of a different pass. Proper intersections get magenta
  rings. Shared endpoints and collinear overlap are excluded.
- Distance updates start from tiles that lost stock. The planner writes only
  cells whose previous nearest site was removed, within `R + 2 × stepover`
  of the new sweep. Each local transform reads a halo of the same width to
  find replacement sites. Exact polygon checks use edge bins, chord groups
  bound the intersection checks, and a bitset broad phase skips engagement
  probes whose forward arc cannot see stock. Terminal trials reuse a verified
  prefix and count swept fine cells in the vicinity of the notch.

The planner reports connected fine-raster patches with a sampled location
and area. It distinguishes reachable uncut stock, residue below the planning
raster resolution, and stock outside the cutter footprint of any legal centre.
Planner gaps and evaluator reachable residue use independent rasters and can
differ by a few cells at a tangent.

## Timing method

The production adaptive kernel queues level traversal in Rayon and requests
supplemental floors in a batch. A single Rayon worker still interleaves section
requests and traversal. The dump keeps the raw timestamp windows in
`summary.json`. `kernel_level_ms` comes from a separate production-chain run
for each cutting level, timed from its section request through linking. The
run preserves the operation’s stock top and uses the production floor
generator with one selected floor when needed. Shared full-schedule work and
inter-level transitions fall outside these estimates. `kernel_total_ms`
comes from the full operation. The spike times the independent plan for each
level, including field setup and gap reporting. Timings play no part in
candidate selection.

## Bracket observations

Levels 2 and 5 are supplemental floors. Their centre domain still wraps the
part, but their removable stock is concentrated on the right, with a second
patch at the left notch on level 2. The full wraps traverse long stretches of
air at those floors. Levels 0 and 1 repeat light passes on the three thin sides
while the wide right side closes. The repeated laps and the notch cleanup
raise the cycle estimate on levels 0 and 1. The enclosed slot on level 0 and
the stock beyond the cutter-reachable notch mouth remain white in the views.

The main wrap and wall contour run continuously on every Bracket level.
The two notch cleanup cuts enter after that wrap on levels 0–2. Level 2
therefore has three air entries in total. The remaining reachable lobe is
visible left of centre at the notch, and small scallops remain near the
rounded walls. There are no inter-side lifts in the wrap.

### Release profile on levels 0 and 1

All figures are single-threaded wall milliseconds. Run 2 was replayed with
the same stage timers. The intermediate profile includes the notch cleanup
before chord bounds, shortlisting and local residue queries.

| Level | Planner | Fields | Tracing | Engagement control | Checks | Links | Total |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | Run 2 | 16.47 | 122.43 | 783.68 | 986.49 | 35.65 | 1998.75 |
| 1 | Run 2 | 14.49 | 113.54 | 651.97 | 963.62 | 33.85 | 1829.97 |
| 0 | Run 3 intermediate | 61.15 | 0.33 | 0.00 | 532.34 | 0.01 | 624.90 |
| 1 | Run 3 intermediate | 47.24 | 0.32 | 0.00 | 515.93 | 0.01 | 591.31 |
| 0 | Run 3 final | 39.37 | 0.23 | 0.00 | 364.65 | 0.01 | 407.19 |
| 1 | Run 3 final | 36.25 | 0.23 | 0.00 | 350.26 | 0.01 | 389.55 |

Run 2 spent most of its time adjusting width along repeated distance traces
and replaying candidates. The rectangular wrap bypasses that width feedback.
It selects the stepover with the guarded trials in Checks. Fields includes
initial raster construction, sweep updates and final gap reporting. Totals
also include candidate bookkeeping outside these timers.

The whole kernel operation took about 3277 ms and the sum of the seven spike
plans was about 1455 ms. The comparison found zero reversals, station returns,
short passes, crossing lead chords, left-side cutting samples, and gouge
samples on the new path. Peak engagement was 50.0° against a 45.57° aim.
No accepted chord used the finishing allowance. The measured reachable area
fell from 46.20 to 41.26 mm² across the seven levels and improved or held
on every level. The remaining notch patches on levels 0–2 measure about
13.75 mm² each near chart (4.45, 41.95). The estimated cycle fell from
828.0 to 786.1 s, about 5.1%, short of the earlier spike's 20% threshold.
Level 6 p95 is 40.0°, around 5.6° below aim.

The focused `plan::` and `eval::` tests passed. A second Bracket plan reproduced
all seven paths and gap reports exactly after excluding the timing fields.
