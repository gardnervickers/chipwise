# S5 run 18w wavefront proof

The straight and convex bands pass in base, rotate and mirror under the updated gate. Gate X uses the run 17 same-family crossing count, which is zero in all six replays. The run 16 loaded-crossing count remains a diagnostic. The independent replay counts one loaded crossing on the convex-band rotation and two on the reflection, against zero on the base. [Coupon measurements](coupons.md) · [Orientation audit](orientation.md)

![Mirrored convex band with six nested laps, two crescent cuts and the exact wall lap. Loaded crossings occur around the crescent and wall transitions.](b-convex-band-twin-gate-mirror.png)

## Convex-band diagnosis

The rotated path has the same 2,781 poses and motion kinds as the base. Applying the coupon’s 37° rotation to the base puts every pose within 1.9 × 10⁻¹⁴ mm of its rotated counterpart. Both have four geometric crossing pairs. The native evaluator samples stock on the input axes and assigns load to one of those pairs only in the rotated chart. This evaluator issue remains visible in the diagnostic count.

The reflected section also changes the second and later solves. At the first common level, the outer paths have the same shape with a transverse difference of about 0.022 mm at the starting side. The stock rasters are aligned to the same geometric axes but their boundary sample phases differ under the reflection. The subsequent mirrored crescent entrances and departures cross the last closed lap in a different place. The reflected convex band has five geometric crossing pairs.

After undoing the fixture reflection and applying the convex band’s own centreline symmetry, the maximum bidirectional nearest-segment distances by fed pass family are 0.185 mm for the offset rings, 0.323 mm for the one-way offsets and 0.599 mm for the wall offset. Sampling every 0.025 mm bounds the continuous distance by 0.612 mm, within the 1.5 mm field pitch. The reflected cut is 0.289% shorter, and all three variants leave zero reachable residue. The straight-band cuts match to rounding after undoing the fixture transforms and taking the mirror modulo the band’s own symmetry.

On the base, reflecting the two crescent paths about the blank centreline gives 0.30 mm median, 0.85 mm P95 and 1.40 mm maximum distance from a fed endpoint to the opposite polyline, over both directions. On the mirror it gives 0.27, 0.85 and 1.41 mm. These errors are within the 1.5 mm coarse field pitch. The exact wall is one fed lap in all three variants. Each variant has two tangent starts and two tangent ends, with no roll-offs or wall lifts.

The wavefront attaches the planner’s rasters to the geometry, samples tangent routes at half the stock pitch, and checks stay-down routes with an additional cell-diagonal clearance margin. The finishing lap retains its continuous exact wall contour. Balancing the stock raster padding made the straight-band clearance check fail and left loaded crossings on the convex-band base. Approaching the finishing lap from a separate cleared-space lead reduced the rotation's loaded count and introduced a loaded crossing on the base.

Five focused planner tests passed. A second replay reproduced the path and annotation bytes for all six base and twin plans using the run 16 determinism check.

## Reproduce the twin gate

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
unset S5_POST_MODEL
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  cargo build -j 8 --offline --release --manifest-path "$spike/Cargo.toml"
  s5="$spike/target/release/s5"
  out=$(mktemp -d /tmp/s5-run18w.XXXXXX)
  for coupon in a-straight-band b-convex-band; do
    input="$spike/coupons/run16/$coupon"
    "$s5" coupons twins "$input" "$out/$coupon/twins"
    for variant in base rotate mirror; do
      fixture="$input"
      if [[ "$variant" != base ]]; then fixture="$out/$coupon/twins/$variant"; fi
      dir="$out/$coupon/$variant"
      "$s5" plan "$fixture" "$dir" --fronts wavefront
      "$s5" compare "$fixture" "$dir" --levels 0
      "$s5" coupons reach "$fixture" "$dir"
    done
  done
  cargo test -j 8 --offline --release --manifest-path "$spike/Cargo.toml" plan::tests
  printf "%s\n" "$out"
'
```

## Earlier round-pocket checkpoint

The fixed-wall wavefront mode passes the straight and convex bands. The convex band has two open crescent cuts, zero loaded crossings and zero reachable residue. The reflected crescent centrelines differ by at most 1.40 mm on the 1.5 mm field. Each cut starts and ends with a certified tangent continuation. [Coupon measurements and pictures](coupons.md)

![Round pocket with the source helix and its swept area on the left, and the full uncut pocket after the wavefront stop on the right.](c-round-pocket-fixed-wall.png)

### Round-pocket stop

The circular centre domain has equal principal moments. The wavefront lattice now uses the actual operation start pose to orient the grid in that case. The lattice resolves the pocket and reports `active component has no cleared centre at its boundary`. The planner emits zero entry chords and takes zero Poisson solves. The independent reach raster measures 907.453 mm² of reachable residue. This is the full reachable area.

The input contains a 432-chord source helix. The harmonic comparison replays all 432 chords with the existing entry checks and begins its lateral clearing from the resulting floor footprint. The shared `reuse_entries` method also invokes legacy pocket clearing. The replay-and-stamp method `reuse_entry` and its path verifier `entry_sweeps` are private to `plan/entry.rs`. The wavefront needs an entry-only call to that verified path before classifying the live raster. Exposing that call requires a change to the Mac-owned entry module, outside the permitted edit scope for this run. [Existing entry wrapper and verifier](../../../../../spikes/s5-front/src/plan/entry.rs) · [Harmonic replay](c-round-pocket-harmonic.png)

The straight and convex bands produced byte-identical paths and tags after the lattice change. Five focused spike tests passed. The proof reached c. Later coupons, twins and real levels remain unverified.

### Reproduce the earlier checkpoint

Run from the worktree root. The independent reach command supplies the residue figures in the coupon table. The comparison image also shows the spike evaluator's own raster estimate.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
unset S5_POST_MODEL
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  cargo build -j 8 --offline --release --manifest-path "$spike/Cargo.toml"
  s5="$spike/target/release/s5"
  out=$(mktemp -d /tmp/s5-run18w.XXXXXX)
  for coupon in a-straight-band b-convex-band c-round-pocket; do
    input="$spike/coupons/run16/$coupon"
    for mode in wavefront harmonic-trial; do
      dir="$out/$coupon/$mode"
      S5_TRACE_SOLVED_FIELD=1 "$s5" plan "$input" "$dir" --fronts "$mode"
      "$s5" compare "$input" "$dir" --levels 0
      "$s5" coupons reach "$input" "$dir"
    done
  done
  cargo test -j 8 --offline --release --manifest-path "$spike/Cargo.toml" plan::tests
  printf "%s\n" "$out"
'
```
