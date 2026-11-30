# Planner stock spacing and query cost

The ignored release tests use a four-thread Rayon pool. Run it in the
project development shell with the target directory inside the worktree.

```sh
CARGO_TARGET_DIR="$PWD/target" cargo test -p chipwise-stockview --release --locked \
  --test measurements -- --ignored --nocapture
CARGO_TARGET_DIR="$PWD/target" cargo test -p chipwise-stockview --release --locked --test engagement_review -- --ignored --nocapture
CARGO_TARGET_DIR="$PWD/target" cargo test -p chipwise-stockview --release --locked --lib fine_chord_sampling_only -- --ignored --nocapture
CARGO_TARGET_DIR="$PWD/target" cargo test -p chipwise-stockview --release --locked --lib mold_rest_paired_timing -- --ignored --nocapture
```

## Coupon method

The prismatic coupon cuts a rounded-corner pocket, a ball-nose slot and a
30° tilted step into a 26 × 16 × 8 mm block. The rotary coupon turns a groove
and cuts a flat in a 14 mm long, 5 mm radius blank. The printed errors are
absolute maxima for the specified probes. Pocket error is normal distance
to the analytic rounded rectangle, including the 0.25 mm raster path's
scallop. Ball width uses three plane heights and ball height uses seven
cross-feed positions. Tilt height is the centre of the tilted step. The
rotary numbers are the axial error of the groove edges on the 4.6 mm
shell and the height error of the flat in a perpendicular plane.

The engagement coupon uses a 2 mm cutter radius, a previous straight
cut defining a wall at 1.25 mm from the cutter centre, 144 angular
sectors and 0.05 mm axial bands. Its nominal angle is
`acos(1.25 / 2) = 51.318°` and its nominal axial extent is 1.03 mm.
The resolved-wall pass puts the previous floor 0.4 mm below the
probe tip. The grazing pass puts the previous floor at the probe tip.
The reported maxima prefer resolved bands. At 0.2 mm the earlier summary
selected a floor-grazing ring and erred by 128.64°. The revised grazing
result is 1.81° from the oracle.

## Measured errors

| Requested spacing (mm) | Pocket (mm) | Ball width (mm) | Ball height (mm) | Tilt height (mm) | Groove edge (mm) | Rotary flat (mm) | Resolved wall angle (°) | Grazing floor angle (°) | Axial extent (mm) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0.40 | 0.20000 | 0.19833 | 0.13091 | 0.00000 | 0.00000 | 0.00000 | 1.8072 | 1.8072 | 0.0200 |
| 0.20 | 0.08212 | 0.09630 | 0.15167 | 0.00000 | 0.00000 | 0.00000 | 1.8072 | 1.8072 | 0.0200 |
| 0.10 | 0.04312 | 0.09630 | 0.07084 | 0.00000 | 0.00000 | 0.00000 | 1.8647 | 1.8647 | 0.0200 |
| 0.05 | 0.02076 | 0.02614 | 0.03434 | 0.00000 | 0.00000 | 0.00000 | 0.0288 | 0.0288 | 0.0200 |

Zero denotes error below the printed precision on the selected probes.
The cross-feed height at 0.2 mm is less accurate than at 0.4 mm because of
lattice phase on the steep ball flank. On both grids, height can amplify
the error in the underlying spatial boundary.

## Fine-chord engagement

The independent slot oracle intersects the leading tool ring with prior
horizontal swept capsules. For this radius-6 mm arc, a radius-2 mm cutter
cuts 600 chords of approximately 0.04 mm. The release run used 144 angular
sectors, 1 mm axial bins, four Rayon workers, and three timings of each
replay. The signed error is measured minus oracle. Mean absolute and
worst absolute errors were both 0.039° at every pitch.

| Spacing (mm) | Signed mean (°) | Worst under-report (°) | Commit only (µs/pose) | Commit with engagement (µs/pose) |
|---:|---:|---:|---:|---:|
| 0.40 | −0.039 | 0.039 | 93.3 | 104.8 |
| 0.20 | −0.039 | 0.039 | 110.6 | 271.9 |
| 0.10 | −0.039 | 0.039 | 471.7 | 490.3 |
| 0.05 | −0.039 | 0.039 | 1502.0 | 1238.4 |

The replay and combined costs are independent medians. Host contention
makes their difference a poor estimate of sampling cost. The 1/5/15-minute
load averages went from 114.56 / 122.99 / 121.33 to 118.44 / 123.65 / 121.57.
A separate 0.2 mm benchmark timed only index construction and engagement
sampling on an already replayed candidate. Across seven trials it took
**54.860 µs/pose** median and 27.453–175.290 µs/pose, at load
179.99 / 150.26 / 133.32.
The regression suite also checks 1.2, 0.4 and 0.12 mm chords, wavy side cuts,
trochoids, a simultaneous axis wobble, parallel raster lanes, canonical
arcs, corners, reversals, and swept geometry across commits.

## Mold query and commit timings

The benchmark uses the mold fixture's outer bounds (110 × 80 × 35 mm),
native spacing 0.2 mm, and a 101-move 2.5D cut. The 20-move candidate
continues that state with a short finishing-height pass. The section
trials use five Z-up planes inside the cut at chart pitch 0.2 mm. The clip
is 32 × 16 mm across the machined boundary. Height and drop fields cover
the full footprint. The radius-18 mm shell runs parallel to X across the
full blank. The incremental batch repeats exactly the same 4,000 moves
on a prismatic-size lattice and compares final volume bit for bit.

M4 Max, 14 cores, four Rayon threads, release profile, 2026-11-30.
Load averages were 176.29 / 151.73 / 134.33 at the start,
176.75 / 152.23 / 134.61 before timing the mold, and
178.67 / 153.46 / 135.25 at the end.

| Workload | Time |
|---|---:|
| Mold-size blank initialization | 46.075 ms |
| Mold 2.5D commit, 101 moves | 93.260 ms |
| Mold 20-move continuation on the cut snapshot | 190.938 ms |
| Mold Z-up section, cold, five trials | 26.770, 76.803, 108.133, 78.569, 16.092 ms |
| Mold Z-up section, cold median | 76.803 ms |
| Mold Z-up section, cached | 0.002 ms |
| Mold Z-up section, cold with 32 × 16 mm clip, five trials | 1.203, 0.895, 0.895, 0.861, 0.882 ms |
| Mold Z-up section, with clip, median | 0.895 ms |
| Mold cylinder section, cold | 92.174 ms |
| Mold heightfield, cold | 21.188 ms |
| Mold cutter drop field, cold | 140.398 ms |
| Mold static engagement, mean of 1,000 poses at default density | 89.775 µs/pose |
| Mold replay and 101 chronological engagement poses | 121.685 ms |
| Coupon, one commit of 4,000 moves | 315.924 ms |
| Same coupon, 200 commits of 20 moves, final volume bit-identical | 4,147.256 ms |
| Complete four-spacing coupon sweep | 6.89 s |

The whole mold operation met the 1 s soft target. The full-section
median and mean static engagement exceeded their 50 ms and 50 µs
targets during this loaded run. Continuation still copies the native
ray arrays and removal history, so a short candidate incurs whole-grid
work. Use the clip for local section queries.

## Mold rest review

The paired test uses the same mold stock and operation as the query
benchmark, a 0.15 mm thickness threshold, and the exact same input
snapshot for both classifiers. The baseline walks every voxel centre
with the original part and stock predicates. Each pair compares the
serialized output bit for bit, including thicknesses, face IDs,
component order, bounds and representatives.

| Variant | Indexed (s) | Baseline (s) | Start load, 1/5/15 min | Between phases |
|---|---:|---:|---|---|
| Column pruning, oriented slabs and seeds | 29.504 | 48.107 | 125.56 / 125.09 / 122.24 | 127.58 / 125.57 / 122.51 |
| Tighter oriented boxes and cached triangle metrics | 25.308 | 51.475 | 179.71 / 143.97 / 130.09 | 183.62 / 147.90 / 131.92 |
| Final, bounded vertical-run candidate lists | 13.705 | 63.162 | 190.41 / 159.40 / 138.42 | 212.32 / 165.80 / 141.07 |

The final run passed the byte comparison and was 4.61× faster. The
indexed phase spent 0.704 s in preparation, 11.884 s in classification
and 1.098 s in component assembly. End load was 214.75 / 177.79 / 147.53.
The few-second target remains unmet under this load. The reference
classifier in the final pair shares the same final-occupancy vote query.

## Review rerun at lower load

The reviewer reran every ignored test on the same machine once the host
was quieter. The 1/5/15-minute load averages were 32.58 / 108.85 / 124.27
for the mold queries and 16.61 / 19.27 / 30.71 for the rest and fine-chord
tests, with four Rayon threads. All spacing errors reproduced exactly.

| Workload | Time |
|---|---:|
| Mold Z-up section, cold, five trials | 8.680, 7.616, 8.250, 8.291, 8.644 ms |
| Mold Z-up section, cold with clip, median | 0.579 ms |
| Mold cylinder section, cold | 7.745 ms |
| Mold heightfield / drop field, cold | 18.370 / 29.824 ms |
| Mold 2.5D commit, 101 moves | 22.539 ms |
| Mold 20-move continuation | 20.801 ms |
| Mold static engagement, default density | 9.958 µs/pose |
| Fine-chord chronological engagement, 0.2 mm, sampling only | 29.045 µs/pose |
| Fine-chord commit with engagement, 0.2 mm | 40.0 µs/pose |
| Coupon, one commit of 4,000 moves / 200 commits of 20 | 83.025 / 476.324 ms |
| Mold rest, indexed / baseline, byte-identical | 2.725 / 10.280 s |

Every soft target is met in this run.

## Recommendation

Use 0.2 mm planning stock for roughing with clearly resolved cuts and
allowances. Start with a 0.4 mm normal margin around resolved material
boundaries, plus any tool-profile and motion approximation. Include
query-grid sampling in the margin and express the resulting offset in
the query chart. Approaching tangency, the chart-plane normal projection
can amplify spatial error. Judge the margin in part space or refine the
grid in that case.

Use the verifier's spacing for tight stay-down links, small tools, thin
rest stock, and finish decisions. Chronological engagement uses the
commanded swept geometry, and its fine-chord error was unchanged from
0.4 to 0.05 mm. Choose planner spacing for the section, clearance and rest
information the operation needs. Carry the axial resolution flags to feed
selection and refine the native lattice or axial sampling when the
resolved scope matters. On a large blank, the finest spacings may exceed the
simulator grid budget. Use a verifier-supported lattice or restrict the
domain when that is valid for the operation. Keep independent final
verification at the required job tolerance.
