# Planar roughing comparison

Evaluate each driver's actual ordered XY motions against the same incoming material and center domain. [The replay](replay.rs) is independent of the adaptive planner. [The command wrapper](evaluate.py) generates six synthetic inputs, runs either driver or replays saved JSON, and emits one CSV row per case and driver.

## Continuous Roughing trial

The question is whether choosing the exit, travel and next bite together
can lower contact without trading away coverage or time. See the
[design](../../../crates/chipwise-adaptive/DESIGN.md#continuous-roughing)
and [earlier slot study](../roughing-cycle/README.md).

The return plate used the same six operations, Ø6 flat cutter, 600 mm/min
cut feed, 0.9 mm width and 3 mm maximum stepdown. Only the roughing method
and its display name changed. On each cutting level, the two native plans
had byte-identical input sections. Replay used the actual constant-height
centerlines, starting at the final flat helix turn. It counted the turn as
entry, projected retract and return travel as lifted motion, and compared
level cuts separately from entry. The measurements below use 0.045 mm
maximum sample spacing, 0.04 mm stock pitch and 288 bins on the leading
semicircle. Contact angles are sampled, with 0.625° bins.

| Setup Z (mm) | Method | Cut p99 | Cut peak | Remaining (mm²) | In-plane link (mm) | Mid-level lifts |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| −3.922 | Wavefront | 59.38° | 71.88° | 9.58 | 3,042 | 0 |
| −3.922 | Continuous | 46.25° | 46.88° | 10.33 | 2,746 | 0 |
| −6.861 | Wavefront | 59.38° | 71.88° | 9.57 | 3,042 | 0 |
| −6.861 | Continuous | 46.25° | 46.88° | 10.30 | 2,743 | 0 |
| −9.800 | Wavefront | 59.38° | 72.50° | 9.56 | 3,025 | 0 |
| −9.800 | Continuous | 46.25° | 46.88° | 10.26 | 2,750 | 2 |

The first level has about 3,991 mm² of material. At Wavefront's largest
contact on that level (part X16.693 Y44.699), the nearest loaded Continuous
sample was 0.003 mm away, with the feed direction within 0.1°. The sampled
rim contact there fell from 71.88° to 32.50°. This position was selected
for its high Wavefront exposure. The all-level figures above cover the
rest of the paths. The Continuous grid constraint and the independent rim
estimate differ near the boundary. The largest projected width in the
first section was 0.949 mm for a nominal 0.9 mm request.

Repeating the first native section with a 0.0225 mm sample step, 0.02 mm
coverage pitch and 576 bins gave 72.81° and 47.50° peaks. Both p99 values
held. Remaining material measured 9.80 and 10.47 mm². Of the latter,
1.065 mm² was cleared only by Wavefront, and 0.388 mm² elsewhere was
cleared only by Continuous. The peak projected width on Continuous rose
to 0.973 mm. Treat the width as a bound on sampled stock cell centers.
It does not establish a maximum on the continuous surface.

### Native costs

Same-machine macOS quick build, two Rayon workers, one invocation per job
for planning. Wall times include the complete native plan and are sensitive
to other work on the host. Workbench estimates include changes in speed.
All four plans produced checked program files in software. No physical cut
was made.

| Job | Method | Modeled roughing | Native plan wall | Rough cut chords | Retracts |
| --- | --- | ---: | ---: | ---: | ---: |
| Return plate, six operations | Wavefront | 43:48 | 43 s | 45,502 | 3 |
| Return plate, six operations | Continuous | 43:47 | 76 s | 142,338 | 5 |
| Bracket, whole-part roughing only | Wavefront | 57:52 | 17 s | 17,234 | 33 |
| Bracket, whole-part roughing only | Continuous | 60:27 | 21 s | 47,245 | 52 |

The return plate saved about 37 s in travel and spent about 36 s more
in cutting moves. Including retracts, the net saving was only 0.40 s.
The bracket still had unreachable material with either method. Continuous
also reported a small region with no certified arrival. Both cases favor
keeping this an explicit experiment. Program size, the number of short
moves, material left and exposure all matter when choosing a path.

The earlier return-plate study used a clock that could create gaps below
a picosecond when offsetting consecutive moves by an earlier operation's
duration. Each positive gap split a continuous run in the timing model.
[Joining the clocks](../../../crates/chipwise-kinematics/src/lower_operation.rs)
now carries the local gap and the prior absolute end. The original return
plate plans had 2,137 and 5,137 such gaps. Both now have zero. Deliberate
dwells remain in the timeline.

### Independent geometries

On the three rotated or rescaled U-bends, peak level-cut contact in the
driver dropped from 69.38–73.75° to 46.25–46.88°. Continuous needed one
lift on the second and three on the third. On the open shoulder the default
driver settings produced seven lifts against zero. On separated patches
the residual fell from 1.35 to 0.93 mm². These are planar driver results.
The driver uses simplified transfer costs and its output can differ from
the native chain. Its XY time omits acceleration and vertical motion.

## Run it

From the repository root in the development shell, use a single build to compare the two algorithms.

```sh
cargo build --profile quick -p chipwise-adaptive --bin adaptive-drv
driver=$PWD/target/quick/adaptive-drv
d=docs/research/continuous-eval
out=$(mktemp -d)
rustc --edition 2024 -O "$d/replay.rs" -o "$out/replay"
python3 "$d/test_replay.py" "$out/replay"
python3 "$d/evaluate.py" --make-coupons "$out/coupons"

python3 "$d/evaluate.py" --replay "$out/replay" \
  --sample-step 0.045 --coverage-step 0.04 --angles 288 \
  --archive "$out/coupon-json" \
  --driver "wavefront=$driver {level}" \
  --driver "continuous=$driver {level} --continuous" \
  "$out"/coupons/*.txt > "$out/coupons.csv"
```

The synthetic set includes one axis-aligned and two rotated U-bends at three cutter sizes, stock beside an open shoulder, an island with an even-odd hole, and three partial stock patches in a narrow domain. The coupon results below use the adaptive-drv default environment.

Use the cutting levels from the [return-plate level-dump instructions](../2026-12-15-roughing-front.md). Set `level_dir` to the dump directory. The six-operation job on the [return plate](../../../cam/acceptance/trials/parts/return-plate.step) has stock at indices 0, 2 and 4. Use the three matching files for that job.

```sh
ADAPTIVE_LINK_CLEARANCE=0.3625 ADAPTIVE_TROCHOID_WIDTH=3.75 ADAPTIVE_MIN_WIDTH=2.25 \
  python3 "$d/evaluate.py" --replay "$out/replay" \
  --sample-step 0.045 --coverage-step 0.04 --angles 288 \
  --archive "$out/return-json" \
  --driver "wavefront=$driver {level}" \
  --driver "continuous=$driver {level} --continuous" \
  "$level_dir"/kernel.0.-3.922.txt \
  "$level_dir"/kernel.2.-6.861.txt \
  "$level_dir"/kernel.4.-9.800.txt > "$out/return.csv"
```

For replay without a driver, pass `--saved LABEL LEVEL JSON` once per path. A nonzero driver exit yields a `driver_error` row with its reason. The wrapper completes the other cases and exits nonzero. Compare timing with repeated alternating driver order on a quiet host. The CSV's `driver_ms` comes from the driver's internal timer.

## What the measurements cover

- Each cut and helix chord contributes its disk or capsule to the cleared material in chronological order. Contact uses exact distance to prior chords and even-odd incoming material, evaluated at midpoint stations spaced at most R/32. Rim bins span the leading semicircle at 1.25° per bin. The right half is the climb side for a clockwise spindle. `*_wrong_mm` is sampled path length with any left exposure, including mixed contact. Effective width integrates forward projection of the exposed rim. Percentiles use engaged distance only.
- `cut_air_mm` identifies air within cut moves, including folded returns. Explicit links, lifted moves and helix entry each have their own length. Links add zero stock removal. The link columns report sampled rim contact and a second screen, `link_stock_touched_mm2`, which measures unique initially stocked cells in any link capsule before a cutting motion cleared them.
- Hard-turn counts use neighboring chords of at least 0.001 mm, including cut-to-link and link-to-cut junctions. The loaded/air split uses the samples nearest each junction and treats explicit links as travel. Lifts, helix transitions and gaps larger than 0.001 mm break the turn sequence. The model assigns no deceleration to turns.
- `xy_seconds` uses 600 mm/min for cuts and helix XY and 1,200 mm/min for links and lift XY by default. An optional fixed charge per lift represents vertical travel. Helix depth, Z acceleration, machine limits, host relinking, controllers and tool load are outside this screen.
- Coverage samples a common world-anchored, stratified lattice at R/40 pitch and measures residual across the full supplied material. Per-cell offsets prevent thin straight remnants from aligning coherently with the lattice. `newly_left_mm2` and `newly_removed_mm2` compare locations against the first successful driver on the same level, even when total residue stays equal. `*_outside_mm` samples the center domain on each chord. Boundary points use the even-odd convention with zero padding. This can flag chord departures between inside vertices. Review any new departures in geometry and the host verification.
- Repeat close decisions using finer distances and rim bins. For the refinement below use `--sample-step 0.045 --coverage-step 0.04 --angles 288`. Small changes in exposure, peak angle and sampled remnant depend on resolution. Compare complete cut, link and lift trajectories and verify meaningful differences through production replay.

## Wavefront baseline

One run of the local archived Wavefront executable on macOS, SHA-256 `c412ff90187c58e0b8b952e119875f76863a352211ba353958197af0cd69a3bd`. No lifts or discontinuities occurred. Each cut level took about 0.6 s to evaluate with the default replay sampling. No candidate samples were used for this table.

| Case | Modeled XY s | Cut mm | Cut air mm | Link mm | Remaining mm² | Cut p99 / peak | Link stock mm² |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Return 0 | 801.07 | 6,482 | 1,044 | 3,042 | 9.81 | 58.75° / 70.00° | 0 |
| Return 2 | 801.78 | 6,500 | 1,069 | 3,020 | 9.74 | 58.75° / 70.00° | 0 |
| Return 4 | 801.21 | 6,492 | 1,068 | 3,025 | 9.73 | 58.75° / 71.25° | 0 |
| U0 | 243.12 | 1,967 | 348 | 909 | 3.26 | 58.75° / 68.75° | 0 |
| U1 | 240.98 | 1,901 | 284 | 991 | 3.95 | 56.25° / 66.25° | 0 |
| U2 | 278.50 | 2,172 | 265 | 1,205 | 3.39 | 61.25° / 72.50° | 0.058 |
| Open shoulder | 148.53 | 1,006 | 43 | 958 | 0 | 47.50° / 50.00° | 0 |
| Island | 282.73 | 2,167 | 316 | 1,288 | 0.78 | 53.75° / 68.75° | 0 |
| Partial | 77.45 | 614 | 116 | 322 | 1.39 | 57.50° / 67.50° | 0 |

At higher resolution, return-plate residuals fell 0.16–0.22 mm² and cut air fell 59–63 mm. The three cut p99 values rose 0.625° and peaks rose 1.25–1.875°. The synthetic cases' remaining material changed by at most 0.12 mm². The U2 link intersection persisted at 0.062 mm². This is a planar stock screen on the emitted four-decimal XY coordinates. The baseline's outside-domain chords and U2 link contact still warrant paired checks when changing the planner.
