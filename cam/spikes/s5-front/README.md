# S5 front-following spike

## Run 18 evaluator

Gate X is the number of proper crossings between different passes with
the same classified family. It requires zero pairs. Loaded-cut,
clear-transit and between-family crossings are diagnostics. The planar
evaluator moves its lattice with the stock and measures in cutter-relative
units. Posted replay uses the physical machine axes and spindle sense.

Use `python3 cam/spikes/s5-front/run16.py coupon-twins --out <receipt-dir>`
to plan and evaluate all eight variants of the 18 coupons in series.
The runner checks that the exact-fit slot records a measured refusal and
emits no path. Use `--fronts default` and `--fronts wavefront` to check both planners.
[Run 18 audit and replay](../../design/multiaxis/s5/iter4/run17-mac/run18.md)

## Run 12

The solved field uses vector wall masks and finite-volume weights on an
otherwise R/8 grid. It inserts axes through the closest narrow
wall neck and limits the local cell diagonal to half the gap. The guide
uses a Dirichlet wall at gaps below R/32. The recorded vector domain
and live-stock certificate guard the emitted path.

An exterior front can start with a tangent continuation from its actual
predecessor. Enclosed blends match radial stations from the source entry
and clamp them to the vector wall. The terminal wall contour drops
nearly coincident vertices within 0.02 mm of the replacement chord,
which is checked again with the rest of the pass. The exterior coverage
check excludes enclosed pockets and a one-cell uncertainty band near
the limit of cutter reach. Incomplete solved regions roll back before
the fallback. Each path dump records the
selected region method, the discarded solve's progress, and the
link types. Comparison replay checks certified stay-down rapids at the
0.05 mm stock margin.

The [run 12 report](out/run12/report.md) compares all 37 levels with the
kernel and run 11, including the posted camcheck and Manifold L5 bridge
measurements.

Run from the workspace root with the existing release section dumps.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
manifest=cam/spikes/s5-front/Cargo.toml
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" plan::
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" eval::
nix develop --offline -c cargo build --release --offline -j 6 --manifest-path "$manifest"
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run12
for run in 1 2 3; do
  destination="$out"
  if [ "$run" != 1 ]; then destination="$out/timing/$run"; fi
  for sample in bracket manifold mold; do
    "$s5" plan "target/s5/$sample" "$destination/$sample"
  done
done
for sample in bracket manifold mold; do
  "$s5" compare "target/s5/$sample" "$out/$sample"
  S5_SAMPLE="$sample" S5_AFTER_DIR="$out/$sample" nix develop --offline -c \
    cargo test --release --offline -j 6 -p chipwise-cam --lib s5_after_camcheck -- --ignored
done
nix develop --offline -c python cam/spikes/s5-front/bridge_reach.py \
  target/s5/manifold/level-5.json cam/spikes/s5-front/out/run11/manifold/level-5-after.json \
  --candidate "$out/manifold/level-5-after.json" > "$out/bridge-evidence.json"
nix develop --offline -c python cam/spikes/s5-front/report_run12.py "$out" > "$out/report.md"
```

## Run 11

The default planner places a coarse Dirichlet grid over each legal cutter-centre
region. Stock-edge and entry clearance supply the zero boundary and protected
walls supply the unit boundary. An IC(0)-preconditioned conjugate-gradient solve
uses a fixed row order, a relative residual of 10⁻⁶, and caps of 192 iterations
and 65,536 nodes. A narrow gap between wall components can anchor the origin of
the same R/8 lattice. Marching squares traces the solved potential with its
bilinear saddle decider. The planner checks for changes in the discrete gradient
around vertices and within bilinear cells. Critical levels limit the next
search bracket so the following contours can follow the separated branches.

Each cutting rung uses bounded bisection against the existing live-stock chord
certificate. A failed rung rolls its stock changes back. A single-wall exterior
can test the terminal wall directly before inserting intermediate passes. The
planner can trim the original contour around rejected stations and certify the
remaining loaded pieces. These cuts retain the same pass family. Closed blends
match normalized arc-length stations and enforce the existing 90% load
threshold. The same certificate guards a 0.02 mm final fit, the cutting arcs,
and clear links. The exact wall geometry uses the existing 0.025 mm centre
margin. An incomplete solved region rolls back before the existing fallback
starts from the pre-trial stock. The channel probe uses live-stock bisection
to space circular end arcs in the already slotted ridge.

`plan --fronts harmonic` is the explicit default. `poisson` tests the same
region mask with a positive source and zero Dirichlet values on both boundary
classes. `harmonic-trial` and `poisson-trial` preserve incomplete-region
geometry for the controlled probe comparisons. `run9` replays the previous
distance planner. `distance`, `field`, `run8-poisson` and `run8-harmonic`
select the archived run 8 paths.
`S5_TRACE_LEGACY_FIELD=1` records their guard samples and raw loop counts.
`S5_TRACE_SOLVED_FIELD=1` records the run 11 scalar brackets and rejected
contours. Neither trace selects a path.

The [run 11 report](out/run11/report.md) compares all 37 levels to the kernel
and run 9. Bracket retains the vector-offset fallback because the solved fronts
lost gates in the full-level comparison.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
manifest=cam/spikes/s5-front/Cargo.toml
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" plan::
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" eval::
nix develop --offline -c cargo build --release --offline -j 6 --manifest-path "$manifest"
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run11
"$s5" plan target/s5/bracket "$out/bracket" --fronts run9
"$s5" plan target/s5/manifold "$out/manifold"
"$s5" plan target/s5/mold "$out/mold"
"$s5" compare target/s5/bracket "$out/bracket"
"$s5" compare target/s5/manifold "$out/manifold" --levels 5
"$s5" compare target/s5/mold "$out/mold" --levels 11
"$s5" plan target/s5/bracket "$out/probes/bracket-full-harmonic" --fronts harmonic-trial
"$s5" compare target/s5/bracket "$out/probes/bracket-full-harmonic"
probe_inputs=$(mktemp -d)
for sample in bracket manifold mold; do
  case "$sample" in bracket) level=4 ;; manifold) level=5 ;; mold) level=11 ;; esac
  input="$probe_inputs/$sample"
  mkdir -p "$input"
  ln -s "$PWD/target/s5/$sample/level-$level.json" "$PWD/target/s5/$sample/summary.json" "$input/"
  for field in harmonic poisson; do
    trial="$out/probes/$sample-l$level-$field"
    "$s5" plan "$input" "$trial" --fronts "$field-trial"
    "$s5" compare "$input" "$trial" --levels "$level"
  done
done
nix develop --offline -c python "$out/report.py" "$out" bracket manifold mold --probes \
  --notes "$out/diagnosis.md" --notes "$out/channels.md" --notes "$out/bracket-review.md" \
  --notes "$out/manifold-review.md" --notes "$out/mold-review.md" \
  --notes "$out/mold-discarded.md" > "$out/report.md"
```

## Run 9

The default traces successive distances from the protected-side cutter-centre
boundary. The field uses nearest wall segments at the planner pitch of
`min(R / 16, stepover / 3)`. An interior nearest-wall segment stays inside
the component because the entire pocket boundary faces protected geometry.
The exterior cases use a convex stock envelope, which clips the emitted
paths but supplies no distance seeds. The vector evaluator handles offsets
below a raster cell. The established vector parallel sets handle a single
exterior wall when their geometry and chord checks admit it, including the
documented Bracket notch cleanup.

A region divides its measured reach into equal nominal steps no greater
than 0.85 times the configured stepover. Fronts run in descending distance.
Live stock clips cutting to loaded intervals. The planner rounds the
concave junctions of the traced fronts at 0.55 tool radii and records the
fillet locations. When a full exterior rung fails a load check, up to three
levels of checked bisection insert intermediate contours of the same field.
The pending rung's cuts and stock updates roll back before its intermediate
rung. Run 9 keeps the ordinary and finishing engagement guards and
independent replay. Tangent rolls and any route within the cut plane are
checked before emission.

The pocket core tries to blend the reused entry to the first full contour
that can contain its entry orbit. A blocked handoff or a resolved pocket
patch can invoke the existing checked pocket cleanup. A large resolved
exterior patch can invoke the bounded residual-stock fallback. The failed
Mold L11 combined-wall trial and the remaining gate misses are documented
in the [run 9 report](out/run9/report.md). Explicit `--fronts distance`,
`poisson`, `harmonic` and `field` retain the run 8 replay modes.

Run from the workspace root with the existing release section dumps.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
manifest=cam/spikes/s5-front/Cargo.toml
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" plan::
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" eval::
nix develop --offline -c cargo build --release --offline -j 6 --manifest-path "$manifest"
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run9
for sample in bracket manifold mold; do
  "$s5" plan "target/s5/$sample" "$out/$sample"
done
"$s5" compare target/s5/bracket "$out/bracket"
"$s5" compare target/s5/manifold "$out/manifold" --levels 5
"$s5" compare target/s5/mold "$out/mold" --levels 11
nix develop --offline -c python "$out/report.py" "$out" bracket manifold mold \
  --notes "$out/diagnosis.md" > "$out/report.md"
```

## Run 8

The release planner retains the run 7 distance fronts and tests the solved
guides with `plan --fronts poisson`, `harmonic`, or `field` (both). Both
guides solve a five-point Dirichlet stencil at `R / 8`. Incomplete-Cholesky
PCG visits cells in row order, stops at a relative residual of `10⁻⁶`, and
caps work at 192 iterations and 65,536 grid points. The Poisson guide uses
both the legal wall and the swept entry projected to cutter-centre clearance
as zero boundaries. The harmonic guide counts the protected holes belonging
to each positive centre-domain ring. When there are several bosses, a
bisection on contour connectivity finds the highest sampled one-boss branch
below its first merge. A branch needs a swept-clear start to become a pass.
The planner matches loop stations by normalised arc length, bisects on
engagement replay against the live stock, and fits candidate vertices within
0.02 mm before running the chord checks. The independent evaluator replays
the emitted chords at its original resolution and limits.

The Poisson boundary conditions produce an inner and an outer contour in
an annular band even when the workpiece has no boss. The inner branch from
the entry ends at an isotherm ridge. A pass can continue to the wall only
when the fitted transition passes the geometry and engagement checks.
Manifold L5 has two enclosed legal lobes. Its material region surrounds a
boss, but a cutter-centre wrap through either bridge is outside the legal
domain. Drawing a single smooth loop on the stock silhouette cannot make
that route legal.

Mold refinement uses the exact centre components selected by the production
refinement stage. Residue for both paths counts stock within one cutter
radius of those components. Stock used for engagement, protected material,
and clear links still represents the full section. The dump owns source
ramps by their floor depth, which recovers the round L11 entry and exposes
the ramp-only oblong refinement at L15. Levels 16 and 17 are the former L15
and L16. Feed returns try a certified direct chord, retraced cuts and a
bounded raster search before lifting. Region ordering uses directed
motion-time estimates with Held–Karp for up to twelve regions and
deterministic greedy ordering plus 2-opt above twelve. Return moves are
checked against the stock that exists at commit.

Field methods draw on [Leroy, Lavernhe and Rivière-Lorphèvre (2024)](https://www.mdpi.com/2076-3417/14/17/7492)
and [Bieterman and Sandström (2003)](https://doi.org/10.1115/1.1596579).
The channel trial uses the engagement-bisected placement approach of
[Held and Pfeiffer (2025)](https://www.cad-journal.net/files/vol_22/CAD_22%285%29_2025_731-747.pdf).

### Solved fields versus distance fronts

The two variants used the same dump, stock model, links, fitting limits,
and independent evaluation. Each cell shows distance → solved field for
the whole level. The two variants emitted identical paths, pass tags, and
residue patches on both levels. Planning time is a wall-clock measurement.

| Sample and level | Accepted field laps | Reachable mm² | Plan ms | Lifts | Reversals / short passes | Neighbour p95 / spacing CV | Tiny / short family / fed air | Crossings |
| --- | ---: | --- | --- | --- | --- | --- | --- | --- |
| Manifold L5 | 0 | 216.76 → 216.76 | 1915 → 2107 | 121 → 121 | 101 / 110 → 101 / 110 | 18.2° / 2.562 → 18.2° / 2.562 | 130 / 6 / 0.70% → 130 / 6 / 0.70% | 0 → 0 |
| Mold L11 | 0 | 408.40 → 408.40 | 26540 → 26565 | 120 → 120 | 0 / 38 → 0 / 38 | 22.3° / 1.574 → 22.3° / 1.574 | 115 / 26 / 16.00% → 115 / 26 / 16.00% | 0 → 0 |

Both variants pass replay and miss residue, timing and orderliness on both
levels. The kernel leaves 154.79 mm² in 568 ms on Manifold L5 and 170.89 mm²
in 988 ms on Mold L11. The [probe replays](out/run8/probes) retain all the
legacy and orderliness results.

| Region | Retained strategy | Decision |
| --- | --- | --- |
| Open edge bands | Distance and wall-guided climb offsets | Bracket retains its open geometry. On Mold L11 the trial offsets of the combined walls, cross-section peels, and a 12-start search left 4,220.82, 967.52 and 2,379.11 mm² of reachable stock. |
| Enclosed pockets | Existing entry blend and certified fronts. Measured wall-guided spirals on near-circular refinement | Neither Manifold lobe sustained a first Poisson lap. The new direct wall guide for small round refinement reduced residue on eight of nine scoped round levels in the focused comparison. |
| One boss | Existing distance fallback | Manifold L5 has no closed boss wrap at the two bridges. The exterior branch also lacked a swept-clear start. The harmonic solver traced a single clockwise loop at three levels in the annulus regression fixture. |
| Several bosses | Existing distance fallback | Mold L11 has a centre gap of about 0.30 mm between its bosses. The 0.75 mm grid joined their zero boundaries and exposed no one-boss branch. |
| Narrow channels | Reused ridge-sweeping entry and certified side rails | Trial trochoid radii of 0.27–0.52 mm fit the 1.29 mm Manifold slot. No arcs passed the engagement check. The trial raised reachable residue from 30.39 to 30.99 mm². The retained width-based rails reduced it to 27.65 mm². |

Run from the workspace root. Refresh the Mold dump to obtain its local
refinement domains and standalone source entries.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
manifest=cam/spikes/s5-front/Cargo.toml
S5_SAMPLE=mold nix develop --offline -c cargo test --release --offline -j 6 \
  -p chipwise-cam --lib s5_section_dump -- --ignored --nocapture
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" plan::
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" eval::
nix develop --offline -c cargo build --release --offline -j 6 --manifest-path "$manifest"
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run8
for sample in bracket manifold mold; do
  "$s5" plan "target/s5/$sample" "$out/$sample"
done
"$s5" compare target/s5/bracket "$out/bracket"
"$s5" compare target/s5/manifold "$out/manifold" --levels 5
"$s5" compare target/s5/mold "$out/mold" --levels 11
python3 "$out/report.py" "$out" bracket manifold mold > "$out/report.md"
```

[Run 8 report](out/run8/report.md) contains the legacy, orderliness and
tiny-motion tables and the gate misses. It links the paired images and
every machinist view.

### Remaining geometric defects

- **Bracket L2.** The isolated notch peels converge at the mouth. Their
  spacing CV is 0.694 across 73 samples. The straight right band is at
  0.0013. The best trial arc family lowered notch CV to 0.054 and raised
  reachable residue to 19.07 mm² against the kernel's 13.97 mm². The
  retained peels leave 12.14 mm².
- **Manifold L2–3 and L5–7.** The wall-facing paths bunch at the ends of the
  two lobes. They make repeated short feeds and lifts along the flanks. The
  two L5 bridge patches remain. L4 has opposing climb rails on its narrow
  slot and still leaves end crescents. The single outside lap on L8–11
  has a shallow blended entry whose radius fails the lead check. Trial
  tool-radius rolls failed to replace that approach.
- **Mold L11.** The recovered entry clears the round pocket. The side
  peels hit the other protected component near (118.18, 83.36),
  (112.60, −4.22), and (55.88, 88.19). The full wall rung stops on
  minimum radius near (29.76, 89.79). The generic distance fallback
  exhausts admissible continuations in the wedge near (50.30, 46.17),
  leaving a 349.53 mm² patch. Lead run-up deduplication cut the checked
  chords from 5.94 million to 3.02 million in a controlled replay with
  identical output geometry.
- **Mold L12.** The wall rung reaches the engagement ceiling near
  (52.29, −2.24). Concave connections at (50.67, 50.58) and
  (50.67, 33.38) concentrate the fallback passes. The constrained replay
  refuses crossings and leaves the two visible flanks. The upper patch is
  near (51.33, 50.67). The larger lower patch extends from the cusp toward
  (49.27, 23.95). About 70.82 mm² between the tips is outside cutter reach.
  The acute-tip trial found no certified stay-down entrance into either tip.
- **Mold L13.** The rails now reach farther from the reused racetrack.
  The end checks still find stock on the left or above the normal load
  limit near (94.04, 19.87) and (80.06, 20.13). There is 5.64 mm² of
  reachable residue against 5.33 mm² for the kernel.

## Run 7

The exterior-band planner divides the measured width into equal nominal
stepovers and generates one set of rounded offsets from the cutter-centre
wall. It walks the offsets from outside to inside, trimming them to the
legal centre domain and current stock. A partial offset uses the same
guide as a loaded lap. The planner tries to merge short corner stock into
the next offset before cutting it separately. The roll-in and roll-out
arcs use one tool radius. Verified clearance allows stay-down traverses
between loaded intervals. Successive full laps can blend through a shared
seam. At a tight reentrant mouth, the exterior guide spans the opening and
nested climb peels approach the local wall within the engagement limit.

An enclosed source entry starts from its verified floor sweep. Circular
pocket growth blends a growing circle into successive insets of the legal
wall, with matched arclength stations and a fixed seam. If the next lap
fails the load, legal-centre, or committed-cut check, the planner follows
the remaining stock front within that lobe and checks short advances from
its flanks. Each centre-domain lobe is worked before moving to the next.
The Manifold boss splits the cutter-centre domain at the bridges, so the
two lobe paths can wrap the flanks but cannot stay down across those gaps.
Regions narrower than one stepover use the swept source racetrack and
its two side rails with checked terminal advances.

Run from the workspace root using the existing single-threaded release
section dumps. Compare writes the reports and images before returning an
error for a gate miss when invoked with `--gate`.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
manifest=cam/spikes/s5-front/Cargo.toml
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" eval::
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" plan::
nix develop --offline -c cargo build --release --offline -j 6 --manifest-path "$manifest"
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run7
"$s5" plan target/s5/bracket "$out/bracket"
"$s5" plan target/s5/manifold "$out/manifold"
"$s5" compare target/s5/bracket "$out/bracket"
"$s5" compare target/s5/manifold "$out/manifold" --levels 5
python3 "$out/report.py" "$out" bracket manifold > "$out/report.md"
```

[Run 7 report](out/run7/report.md) includes the legacy, orderliness and
short-motion tables, gate misses, run 6 comparison and coordinate-based
offender lists. The two worst baseline levels and Manifold level 5 have
paired images. Every level has a 1600 px machinist view with pass colors
in execution order. The paired images mark tiny moves, short family
passes and fed-air stretches.

Bracket passes the legacy gates on all seven levels. Its L2 notch CV
is 0.694, while the isolated right band is 0.0013. The other six
levels pass orderliness and the short-motion gates. Manifold retains
zero cut crossings and improves reachable residue over run 6 on six
levels. Its legacy and orderliness gates still fail on multiple levels.

The spike records pass families, optional entry and exit arc ranges,
and scoped exceptions against the emitted chord indices. An uninterrupted
tagged offset can include swept-clear travel along its contour between
loaded intervals. Family length and heading comparisons use its cut
chords. Spacing can reference the actual traversed contour. The kernel
dump carries move kinds, so baseline families are inferred from cut
geometry and ambiguous passes are reported as unclassified. Regions follow
connected islands of the dumped legal centre domain and separate original
removable stock islands within each centre component.

Neighbour heading compares the midpoint of each cutting chord with the
nearest cutting chord on the immediately preceding or following pass within
1.5 nominal stepovers. The report gives directed and 180°-folded p95 and
retains the matched chord count. Spacing uses regular arclength samples
at one sixteenth of the tool radius, with first-pass stock distances and
recorded trimmed ends excluded from the per-region CV. Adjacent pairs
share a distance of at most 1.5 stepovers. A return to a region counts its
earlier departure as a switch before that region finished. Smoothness
weights heading change per millimetre by cut length and checks every
contiguous cut junction for jumps over 30°. Loaded chord crossings require
a proper intersection between distinct passes. The lead radius rule is
one tool radius and the replay allows a 5% fit tolerance for tessellation.
Tangency uses the 15° cut-junction limit.
The JSON and report also include intersections between all cut-tagged
chords from distinct passes, including air.

At level, feed stretches include Cut, WallContour, Lead, Ramp and Link.
A lift, plunge, feed interruption or turn over 30° separates the stretches.
The tangent part of a lead shares a stretch with its cut. A stretch under
three diameters is tiny at any load. A stretch with more than half its
length below 5° counts as fed air for its full length. The diagnostic also
reports the sample-weighted length below 5°, including low-load subspans
of longer cuts. A pass below 25% of its region's median cutting length is
a short family pass. The numeric thresholds requested for this run are
unchanged.

## Run 6

The pocket entry grows through complete counterclockwise laps. When the
next lap would hit the wall, the planner bisects the radial advance to the
last legal full lap and still requires at least half aim over 90% of its
length. Remaining stock is traced at `R − a` in the pocket bounds, with
bisection at the legal centre wall and short wall approaches at open ends.
The planner checks every emitted chord for load and geometry. It allows a
committed cut to be crossed only by a link whose swept disc clears by
0.05 mm. The evaluator counts loaded crossing chord pairs as
`cut_crossings`. The report also retains the all-chord intersection count.

On Manifold level 5 the cutter-centre domain is already disconnected at
both sides of the island. The upper tips of the two lobes are 8.701 mm
apart and the lower tips are 8.708 mm apart. Both bridge patches are
reachable by the cutter from those lobes. A single contour through either
bridge would put the centre outside the dumped legal domain. The planner
tries short one-way cuts from the swept pocket into each tapered end.
The report records the failed checks and remaining stock at the tips.

The stay-down search tests the straight segment, a retrace of recent cut
stations, and an eight-neighbour A* search with `R / 2` pitch and a level
budget of 20,000 expansions. The path timing model chooses between a
verified route and retracting. Trial stock shares its bitset until a
sample changes it. The planner looks up nearby cuts by tile and skips
forward probes where the stock bitset proves they are empty. The
material distance field keeps its localized tile updates.

Run from the workspace root with the existing section dumps.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1 RUST_TEST_THREADS=1
manifest=cam/spikes/s5-front/Cargo.toml
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" plan::
nix develop --offline -c cargo test --release --offline -j 6 --manifest-path "$manifest" eval::
nix develop --offline -c cargo build --release --offline -j 6 --manifest-path "$manifest"
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run6
"$s5" plan target/s5/manifold "$out/manifold"
"$s5" compare target/s5/manifold "$out/manifold" --levels 5
"$s5" plan target/s5/bracket "$out/bracket"
"$s5" compare target/s5/bracket "$out/bracket"
python3 "$out/report.py" "$out" bracket manifold > "$out/report.md"
```

[Run 6 report](out/run6/report.md) lists the per-level gates, geometry
replay, timing breakdown, work counters and level 5 bridge diagnostics.
All Manifold levels record zero loaded cut crossings. Level 5 still has
two large reachable bridge patches, tight turns and repeated lifts. The
planner remains above the kernel time on the large pocket levels. Bracket
reproduced its run-5 paths and original gates. The new crossing metric
counts 39 on those existing Bracket paths.

## Run 5

The connected front follows the boundary of the cleared-side distance
offset intersected with the legal centre domain. On an interior stretch
the contour is at `R − a`. At a thin band the centre clearance field caps
the advance at the wall. A rectangular ring still uses exact rounded
envelopes for its loaded revolutions. When one straight loaded interval
remains, the strip routine supplies its tangent approach and down-return.
Multiple remaining intervals go through the distance tracer.

The reused source descent includes its terminal floor sweep. That sweep
establishes the helix disc or racetrack capsule on the dumped plane.
From a circular seed the cutter widens counterclockwise, which puts
remaining stock on its right. Trials use the same stepover choices at
every level. A completed lap must carry at least half aim for 90% of its
length. A blocked lap can contribute a verified partial arc before the
wall-clamped fronts. The narrow racetrack already slots its ridge and
the planner approaches its remaining side and end stock from that sweep.
The centre-clearance ridge provides the start and orbit size for the
trochoid fallback when a circular seed cannot complete an outward lap.

The evaluator reports lateral engagement independently of the Ramp and
Plunge entry motions. Entry length includes their 3D travel. Entry
engagement measures their forward arc where they meet the dumped floor.
The independent replay checks the legal centre and protected stock during
entry and verifies climb and the engagement ceilings on lateral cuts.
The planner uses junction-deviation estimates to choose between a swept
contour link and a lift. Clearance checks use the planning raster and
the finer stock replay. Rendered orange cells identify reachable residue.
The legacy reversal measure includes smooth turns over 148° within one
tool diameter, so it can flag a loaded tight wrap.

Run from the workspace root with the existing section dumps.

```sh
export XDG_CACHE_HOME=/private/tmp/chipwise-s5-nix-cache
export RAYON_NUM_THREADS=1
manifest=cam/spikes/s5-front/Cargo.toml
nix develop -c cargo build --release --offline -j 6 --manifest-path "$manifest"
nix develop -c cargo test --release --offline -j 6 --manifest-path "$manifest" plan::
nix develop -c cargo test --release --offline -j 6 --manifest-path "$manifest" eval::
s5=cam/spikes/s5-front/target/release/s5
out=cam/spikes/s5-front/out/run5
"$s5" plan target/s5/bracket "$out/bracket"
"$s5" plan target/s5/manifold "$out/manifold"
"$s5" compare target/s5/bracket "$out/bracket"
"$s5" compare target/s5/manifold "$out/manifold" --levels 5
python3 "$out/report.py" "$out" bracket manifold
```

Bracket passed the gate. It has zero reversals and crossing lead chords,
and every level holds or improves reachable residue. The estimated cycle
fell from 828 to 415 s.

Manifold reused all 16 source entries and completed 32 outward laps.
The level 5 pocket dropped from about 1,673 mm² of run 4 reachable
residue across the level to 275 mm² in run 5. The production path leaves
155 mm² on that level, so the pocket target still fails. The largest
remaining patches are above and below the boss. The narrow slot retains
end crescents. A corner search ranked by the largest remaining patch
reproduced the level 5 cut path and residue, so those search changes
were discarded. The original reversal gauge still flags tightly curved
starts and flank passes. The independent after replay found zero lateral
climb, lateral engagement, gouge, or swept link margin violations on
either sample. Clear links are checked on the sampled masks. Leading
and single-chord clear spans can remain cut-tagged. Distinct passes can
cross each other even when the lead and link crossings metric is zero.

[Run 5 report](out/run5/report.md) includes the detailed metrics, planner
paths, cut-centreline intersections, and gap reasons and locations.

## Run 5 diagnosis of run 4

I added read-only logging to a scratch copy of run 4 at `7f94cdb4`, built it
in release, and replayed the existing Manifold dumps. The scratch replay
reproduced all 12 paths, fallback notices, and gaps exactly. The rows below
describe the original decisions. Locations are chart millimetres.

### Enclosed entries

In every case the first floor-active chord failed the normal lateral load
check at 50.13°. The depth gate began the material sweep at floor +0.001 mm.
The prior descent established the entry in 3D but had not cleared material
at that cutting plane, so the first 0.019–0.022 mm of XY motion was an entry
into floor stock. The subsequent constant-depth `Ramp` cleanup chords are
part of the same entry and would establish the floor footprint. Run 4 stopped
before those chords. All 16 sequences end at the requested depth within
floating-point error. The two-sided load at first contact is real for that
floor slice. It is an entry load and was checked using the lateral ceiling.
The 0.09375 mm material pitch exceeds the length of that first interval, but
neither the floor height nor raster spacing explains the discarded cleanup.

The 12 helices have a 3.0 mm centre orbit and could sweep a 9.0 mm footprint
radius at floor depth. The axial substitution reached the floor with a single
6 mm tool disc, then `continue_entry` saw no planar heading and returned.
Level 1 had sparse rest material around that disc, which reduced the first
probe to 66.5°. The four racetrack ramps each have 16.105 mm long legs and a
0.105 mm transverse centre offset. Their prior point was 0.729–0.807 mm above
the floor and their straight legs failed the axial substitute's helical
geometry test. Their complete cleanup would have swept a long capsule.

| Level | First failed probe | Entry | Incoming chord | Prior Z above floor (mm) | Floor XY (mm) | Engagement (excess) | Left bins | Run 4 result |
|---:|---|---|---:|---:|---:|---:|---:|---|
| 0 | (37.356, 37.000) | Helix | 200/245 | 0.0230 | 0.0205 | 180.0° (+129.9°) | 180 | Axial seed |
| 0 | (84.447, 28.948) | Racetrack ramp | 12/16 | 0.7617 | 0.0211 | 180.0° (+129.9°) | 180 | Rejected |
| 1 | (37.356, 37.000) | Helix | 320/365 | 0.0225 | 0.0209 | 66.5° (+16.4°) | 21 | Axial seed |
| 2 | (27.928, 28.965) | Helix | 360/405 | 0.0244 | 0.0193 | 180.0° (+129.9°) | 180 | Axial seed |
| 2 | (62.080, 45.035) | Helix | 360/405 | 0.0244 | 0.0193 | 180.0° (+129.9°) | 180 | Axial seed |
| 2 | (84.447, 28.947) | Racetrack ramp | 24/28 | 0.7286 | 0.0221 | 180.0° (+129.9°) | 180 | Rejected |
| 3 | (27.928, 28.965) | Helix | 560/605 | 0.0232 | 0.0203 | 180.0° (+129.9°) | 180 | Axial seed |
| 3 | (62.080, 45.035) | Helix | 560/605 | 0.0232 | 0.0203 | 180.0° (+129.9°) | 180 | Axial seed |
| 3 | (84.447, 28.947) | Racetrack ramp | 32/36 | 0.8072 | 0.0200 | 180.0° (+129.9°) | 180 | Rejected |
| 4 | (84.447, 28.947) | Racetrack ramp | 40/44 | 0.8047 | 0.0200 | 180.0° (+129.9°) | 180 | Rejected |
| 5 | (27.926, 28.965) | Helix | 720/765 | 0.0239 | 0.0197 | 180.0° (+129.9°) | 180 | Axial seed |
| 5 | (62.080, 45.035) | Helix | 720/765 | 0.0239 | 0.0197 | 180.0° (+129.9°) | 180 | Axial seed |
| 6 | (27.924, 28.965) | Helix | 880/925 | 0.0243 | 0.0194 | 180.0° (+129.9°) | 180 | Axial seed |
| 6 | (62.080, 45.035) | Helix | 880/925 | 0.0243 | 0.0194 | 180.0° (+129.9°) | 180 | Axial seed |
| 7 | (27.925, 28.965) | Helix | 960/1005 | 0.0242 | 0.0195 | 180.0° (+129.9°) | 180 | Axial seed |
| 7 | (62.081, 45.035) | Helix | 960/1005 | 0.0242 | 0.0195 | 180.0° (+129.9°) | 180 | Axial seed |

### Trochoids

Run 4 used each failed contour point as a search origin. It tried the front
tangent and four chart-axis headings at four advances. The smallest orbit
required 2.898 mm of sampled centre clearance including its 0.281 mm raster
allowance. These checks stopped all 320 candidates before a load-checked
trochoid cut.

- **Pocket flank.** The broad-pocket attempt on level 0 originated next to
  a wall while its rest-stock gradient was flat. Its four tangent proposals
  had zero headings and its 16 axis proposals lacked first-section clearance.
- **Narrow slot.** The slot's entire legal centre domain is 1.318 mm wide, with
  only 0.659 mm ridge clearance even at its midpoint. The search also began
  at the corner, away from the midpoint, and stamped no swept capsule because
  the ramp had failed. Four proposals had zero headings and 16 failed first
  ridge clearance on each attempt.
- **Exterior bottom.** This is an exterior lip. A 2.401 mm sampled transverse
  peak fits the exterior centre band but fails all 20 drifting-circle ridge
  proposals. The thin open band can use its front or a wall approach.
- **Exterior top.** Fifteen proposals fit but put every right-hand probe
  outside the target stock cells. The 2.25 mm metric below is distance between
  the nearest quantized right-hand probe and the nearest occupied target
  cell centre. Four candidates failed second-section clearance by at least
  0.160 mm, and one axis direction missed the 0.75 heading-dot limit by 0.0205
  (1.74°). The ridge search fit loops to the centre domain without locating
  the residual exterior stock.
- **Pocket approach.** Seven proposals had legal loops with target on their
  right, but their loop starts and every legal tangent lead still met stock
  at a sampled distance of zero. Across those seven proposals, 49 tested
  run-ups/lead variants were legal and zero were swept-clear at R + 0.05 mm.
  Eight proposals lacked a first ridge, one crossed the domain on one chord,
  and four had zero headings. The search attempted to enter stock directly
  at the flank, while the incomplete helical seed was elsewhere.

| Level | Attempt origin | First blocking check and margin | Local cause |
|---:|---|---|---|
| 0 | (63.627, 48.762) | First ridge 1.826 / 2.898 mm, short 1.072 mm | Pocket flank |
| 0 | (90.097, 74.700) | Right-hand target check, all misses, best 2.250 mm | Exterior top |
| 0 | (85.127, 28.600) | First ridge 0.137 / 2.898 mm, short 2.761 mm | Narrow slot at south end |
| 1 | (89.788, 74.700) | Right-hand target check, all misses, best 2.250 mm | Exterior top |
| 2 | (20.373, 40.597) | 0 / 6.050 mm stock clearance at best legal lead | Pocket approach |
| 2 | (85.127, 28.600) | First ridge 0.137 / 2.898 mm, short 2.761 mm | Narrow slot at south end |
| 2 | (90.187, -4.386) | First ridge 2.401 / 2.898 mm, short 0.497 mm | Exterior bottom |
| 3 | (20.373, 40.595) | 0 / 6.050 mm stock clearance at best legal lead | Pocket approach |
| 3 | (85.127, 28.600) | First ridge 0.137 / 2.898 mm, short 2.761 mm | Narrow slot at south end |
| 3 | (90.187, -4.386) | First ridge 2.401 / 2.898 mm, short 0.497 mm | Exterior bottom |
| 4 | (85.127, 45.627) | First ridge 0.086 / 2.898 mm, short 2.812 mm | Narrow slot at north end |
| 5 | (20.373, 40.583) | 0 / 6.050 mm stock clearance at best legal lead | Pocket approach |
| 5 | (90.187, -4.386) | First ridge 2.401 / 2.898 mm, short 0.497 mm | Exterior bottom |
| 6 | (20.373, 40.577) | 0 / 6.050 mm stock clearance at best legal lead | Pocket approach |
| 6 | (90.187, -4.386) | First ridge 2.401 / 2.898 mm, short 0.497 mm | Exterior bottom |
| 7 | (20.373, 40.576) | 0 / 6.050 mm stock clearance at best legal lead | Pocket approach |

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
