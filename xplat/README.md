# Adaptive roughing step diagnostic (cross-platform)

Side branch only, based on main d6c1cf39. It adds an env-gated dump to the
adaptive raster step search in
`crates/chipwise-ops-prismatic/src/adaptive/raster.rs` (module `xplat` at
the end of the file, plus print sites in `Raster::step` and its admissibility
closure). Without `CHIPWISE_XPLAT_NEAR` set, nothing is printed and planning is
unchanged.

## What it prints

With `CHIPWISE_XPLAT_NEAR="x,y,r"` (work-frame coordinates, the same frame as
the posted G-code X/Y), every step whose start lies within r of (x, y)
prints, as f64 bit patterns:
- for each length factor tried: the base heading, length, target, min and
  max load;
- each retained candidate: turn, load, score and end point;
- each admissibility test: end point, `legal`, the chord-load peak and the
  verdict;
- the chosen end.

## The differing move

bracket setup 1, OP2 "Rough stock", G-code line 11158. x86 gives
`G1 X-4.3462 Y65.7575 Z-10.8`, arm64 gives `G1 X-4.3441 Y65.6979 Z-10.8`.
It is a recovery step with no prior direction, starting at work
(-4.368750, 65.673196).

On x86, at length factor 0.2, two candidates survive at turn ±75°
(0x3ff4f1a6c638d040). The first, ending at (-4.346162, 65.757495), passes
admissibility: legal, with a chord-load peak in range. arm64's end,
(-4.3441, 65.6979), is about 45° and about 0.035 mm long, the factor-0.08
length. So on arm64 the factor-0.2 and 0.13 candidates were dropped or
refused.

x86 output: `x86/bracket-roughing-step.txt`.

## Mac recipe (arm64)

    git fetch origin claude/xplat-roughing-diag
    git checkout --detach origin/claude/xplat-roughing-diag    # d6c1cf39 + this diagnostic
    nix develop -c cargo build --locked --profile ci -p chipwise-cam-server --bin chipwise-cam
    CHIPWISE_XPLAT_NEAR="-4.36875,65.673196,0.0005" \
      target/ci/chipwise-cam plan cam/samples/bracket.step --out /tmp/bracket-plan.json \
      2> /tmp/xplat.err
    grep xplat /tmp/xplat.err > bracket-roughing-step-arm64.txt
    diff xplat/x86/bracket-roughing-step.txt bracket-roughing-step-arm64.txt

If arm64 never reaches this start point (its path diverged earlier), widen
r, e.g. `"-4.36,65.67,0.2"`. Or use `"0,0,1e9"` and keep only the
`xplat step` lines (about 24k) to find the first step whose output
differs.

## Reading the diff

- **Different candidate end bits for the same turn:** libm `sin_cos` in
  `Raster::candidate` (the candidate heading). glibc and Apple libm
  differ in last bits.
- **Same ends, different load or score:** the arc-load sampling, whose
  directions also come from `sin_cos` (`arc` in `Raster::new` and
  `arc_offsets`). The engagement is quantized: this step's peak is exactly
  π/64. A sample landing on the other side of a stock-cell boundary moves
  the load by a whole quantum, across the retain bounds or the
  `(minimum..=maximum)` admissibility range.
- **Same loads, different `legal`:** the end sits on the wall line
  X = -4.346162, a centre-domain boundary. `legal` compares a clearance
  against zero there.
- **Different min or max:** `acos` for the stepover angle (`preferred`,
  `limit`) in `Raster::new`.

Built and run on x86_64 with `rustc 1.98.1 (48a229cea 2026-09-01)`.

## Chord-load detail (second commit)

The arm64 dump at 72e8f8f3 matched x86 bit for bit up to the
factor-0.2 +75° candidate's chord-load peak: π/64 on x86, 0 on arm64.
`Raster::chord_load` now also prints, for steps traced by
`CHIPWISE_XPLAT_NEAR`, all as f64 bits:
- once per call: the chord end, heading, length and interval count, and
  each verify angle and offset;
- per position t: the sample point, then per offset the bilinear sample
  and sign, and, inside the refinement band, `material_present`,
  `exact_material` and the section's `stock_clearance`;
- the resulting arc load.

x86 output: `x86/bracket-roughing-chord.txt` (the same command, about
5,000 lines).

    git fetch origin claude/xplat-roughing-diag && git checkout --detach origin/claude/xplat-roughing-diag
    nix develop -c cargo build --locked --profile ci -p chipwise-cam-server --bin chipwise-cam
    CHIPWISE_XPLAT_NEAR="-4.36875,65.673196,0.0005" \
      target/ci/chipwise-cam plan cam/samples/bracket.step --out /tmp/b.json 2> /tmp/xplat.err
    grep xplat /tmp/xplat.err > arm64-chord.txt
    diff xplat/x86/bracket-roughing-chord.txt arm64-chord.txt | head -40

The first differing line names the value: a verify offset (trig in
`Raster::new`), a sample point (lerp), a bilinear sample (stock raster
contents), `present`/`exact` (swept-capsule distances), or `section`
(Region2 stock clearance, which may use libm for arcs).
