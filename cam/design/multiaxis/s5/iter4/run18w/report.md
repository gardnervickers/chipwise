# S5 run 18w stopped at c-round-pocket

The fixed-wall wavefront mode passes the straight and convex bands. The convex band has two open crescent cuts, zero loaded crossings and zero reachable residue. The reflected crescent centrelines differ by at most 1.40 mm on the 1.5 mm field. Each cut starts and ends with a certified tangent continuation. [Coupon measurements and pictures](coupons.md)

![Round pocket with the source helix and its swept area on the left, and the full uncut pocket after the wavefront stop on the right.](c-round-pocket-fixed-wall.png)

## Round-pocket stop

The circular centre domain has equal principal moments. The wavefront lattice now uses the actual operation start pose to orient the grid in that case. The lattice resolves the pocket and reports `active component has no cleared centre at its boundary`. The planner emits zero entry chords and takes zero Poisson solves. The independent reach raster measures 907.453 mm² of reachable residue. This is the full reachable area.

The input contains a 432-chord source helix. The harmonic comparison replays all 432 chords with the existing entry checks and begins its lateral clearing from the resulting floor footprint. The shared `reuse_entries` method also invokes legacy pocket clearing. The replay-and-stamp method `reuse_entry` and its path verifier `entry_sweeps` are private to `plan/entry.rs`. The wavefront needs an entry-only call to that verified path before classifying the live raster. Exposing that call requires a change to the Mac-owned entry module, outside the permitted edit scope for this run. [Existing entry wrapper and verifier](../../../../../spikes/s5-front/src/plan/entry.rs) · [Harmonic replay](c-round-pocket-harmonic.png)

The straight and convex bands produced byte-identical paths and tags after the lattice change. Five focused spike tests passed. The proof reached c. Later coupons, twins and real levels remain unverified.

## Reproduce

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
