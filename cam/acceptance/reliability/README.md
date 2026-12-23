# Independent CAM reliability benchmark

This out-of-band benchmark operates one already built Chipwise server at a time on loopback. It uploads generated STEP, selects physical geometry, reads back the saved job, captures the native verification trace and scores the downloaded LinuxCNC program against analytic witnesses. It never constructs a path using the planner.

## Frozen requests and scoring limits

The public arm is five cases per family in [cases.py](cases.py). Each request names the cuts and the material that should stay. Compare matched cases within each family. Counts describe these inputs and do not estimate a shop-wide pass rate. The sealed arm is a separate 25-case manifest distributed through the benchmark coordinator. Keep its source models, answers and captures outside the checkout. Freeze both arms before measuring. The manifest fixes the drawing dimensions, request settings, expected control outcome, STEP bytes and measurement sources.

- Prismatic mixed jobs combine separate pockets, slots or drilled sites and retain unrelated features. Tight jobs vary the access width, island count, depth and cutter fit.
- Mold tests measure the selected inclined and curved surfaces. A finish request is scored on sampled surface witnesses, without a full mold roughing or scallop-height assessment.
- Indexed jobs specify the positive X table convention, exact model origin, blank and authorized tool orientations. Wrapped jobs pose a nominal XYZA test on known cylindrical sectors, including seam crossings, different floor radii and retained axial or angular separations.
- Tool-tip spacing is at most 0.10 mm of combined linear and outer-cylinder rotary travel. The three-axis interpreter replaces arcs with chords at 0.01 mm nominal chord error. Straight move witnesses use a 0.70 mm XY grid and surfaces with local exclusions. The planar floor band is 0.045 mm above the requested finish; the lateral radial slack is 0.08 mm. Historic wall and depth tolerances are 0.12 mm and 0.045 mm. Positive witnesses require every sampled point to be reached. Protected-material witnesses use a separate offset lattice plus location-specific floor and wall probes. Planned stock allowances are judged against explicit per-operation settings.
- A straight-sided modeled blind bore is scored for its cylindrical flank above the drill-point cone and for reaching the specified tip depth. Its flat modeled floor cannot be made by that drill. Through bores require full cut diameter at the representative near-exit witnesses. Surface and wrapped edge witnesses are inset so corner blends and stock allowances are outside the sampled claim.
- These are computational observations of the nominal flute cutting envelope, not a continuous coverage or collision certificate. Machines, tools and dimensions are test inputs. The checker has no measured work offsets or actual G28/M6 route, stock clamping, controller blending, shank or holder shape, cutting load, surface roughness or physical acceptance evidence. Native replay identities and eligibility are recorded separately.
- Expected refusal requires the chosen cutter, exact target and requested settings, an empty program, and the refusal identifying the specified cutter versus slot-width mismatch. An API error, missing file, unsupported decoder block, unknown frame and intentional refusal have separate outcomes.

## Run and repeat

You need Python, build123d 0.13.0 for STEP generation, NumPy and SciPy, and an existing compatible Chipwise CAM binary. The commands use the project convention of an isolated `uv` environment. Start from the repository root. Set `binary` to the verified build. Supplying `--expect-sha256` and `--revision` explicitly allows a different build.

```sh
export PYTHONDONTWRITEBYTECODE=1
out=$(mktemp -d)
binary=/path/to/chipwise-cam
bench() {
  uv run --no-project --python 3.14 --with 'build123d==0.13.0' \
    python cam/acceptance/reliability/benchmark.py "$@"
}
bench self-check
bench prepare --output "$out/input"
bench run --input "$out/input" --binary "$binary" --output "$out/first"
bench score --input "$out/input" --run "$out/first"
bench run --input "$out/input" --binary "$binary" --output "$out/repeat"
bench score --input "$out/input" --run "$out/repeat"
```

The default binary SHA256 is `6868a79ddec32d94a71fa324c6c11ddc3a660a6f522270986a127f6de282e34f`, the ARM64 Mac build of `46b5c39f7601609fac473c1681ea412e02377a3d`. Each case starts a fresh isolated server with two Rayon threads, two Tokio workers and a 256 MiB stock cache budget. Server startup and STEP generation are outside the reported import/plan clocks. HTTP polling can add up to 50 ms per timed stage. Use `--only oblique-slot too-wide-for-key` on `run` for a smaller real-kernel control. Keep run directories distinct. The runner has a per-stage deadline, closes the server it launched and preserves the workspaces and first-attempt evidence.

`prepare --cases PATH --sealed` freezes a coordinator-supplied JSON arm with five requests per family. Run and score against that input directory. Progress and the terminal summary give counts only. Its private run directory contains full per-case evidence. `run.json` pins the binary and the frozen manifest. `scores.json` reports each verdict, exact file and replay identities, saved-intent checks, first sampled miss or encroachment, verification and wall times. `summary.json` gives per-family counts, medians, maxima and observation counts. By default scoring exits successfully after recording all outcomes. Use `score --check` for a strict acceptance exit on any outcome other than a measured pass or a specific expected refusal.

A sampled positive measures only the documented witness scope. Other rows identify whether authoring, frame binding, decode, missing motion, geometry or release failed. The issued tool, feed, RPM, WCS and index are checked where the emitted motion provides evidence. The nominal feed-chain length includes fed links and entries and uses a conservative combined XYZA travel length for rotary. The optional 2D engagement proxy at model Z−0.4 mm reports the angular fraction of a flute circle that reaches previously uncut material on a 0.15 mm raster. It applies to flat-cutter rectangular three-axis cases and records the angular resolution and number of nonzero samples. It does not measure axial stock or actual cutter load. Multi-axis and curved cutter engagement remain unavailable with reasons.

`self-check` uses a literal positive program and a second program with a specific section of cutting travel lifted out. It verifies a localized miss, invariance when an irrelevant name changes, and rejection of a generic or delivered refusal. The full benchmark is deliberately outside the default test gate.
