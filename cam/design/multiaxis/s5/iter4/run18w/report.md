# S5 run 18w stopped at b-convex-band

The amended tangent endings work on [a-straight-band](a-straight-band-amended.png). The next coupon, b-convex-band, produces a closed first wavefront with no preceding tool pose. A half-turn fixes the input geometry and exchanges every possible first cutting station. The planner records a gap before cutting. [Coupon results](coupons.md) · [Frozen b fixture](../../../../../spikes/s5-front/coupons/run16/b-convex-band/level-0.json)

![The traced closed Poisson front on coupon b. A half-turn exchanges the two marked stations. Its fixed point lies inside protected material.](b-convex-band-closed-start.svg)

## Why the first pass is blocked

Coupon b has an exterior air collar, one centred keep, and an empty source path. The half-turn around the keep centre maps the legal centre domain, stock, and removable material onto themselves. In the frozen dump, the opposite vertices of those three geometries agree exactly in the symmetry check. The keep and wall-offset vertices agree within 1.5 × 10⁻¹⁴ mm. The first gradient prediction and both lower trial levels trace a single closed front. The wall remains more than one stepover away across much of the active annulus.

Let F select the first station of a chronological toolpath from the input, and let H be the half-turn. Rotation invariance of the ordered path requires F(H(input)) = H(F(input)). Since H(input) = input, the station must be fixed by H. The sole fixed point is inside the protected keep and outside the legal centre domain. The same argument applies if the first move is a lead from cleared space, or if the planner tries to start with an open segment. The half-turn preserves climb direction. Making a finer field grid, changing the selected level, or searching more lead shapes cannot provide a legal fixed point.

The correctness conditions are legal centres, climb and the engagement certificate. The obstruction is the additional requirement to choose an ordered start from geometry alone, for a single cutter with no initial pose. A supplied machine pose would give the ordering rule an independent geometric reference. Treating a lap as cyclic geometry would also permit the field to return the closed contour, with seam selection deferred until a pose becomes available. The prototype currently records a gap for any closed first front with no predecessor. The symmetry witness proves the restriction for this coupon.

## Replay

One 1.5 mm Poisson solve took 0.387 ms in the traced run. The full plan took 1.132 s including attribution of the reachable gap. There were zero accepted passes and 1277.736 mm² of reachable stock remained. The unchanged harmonic comparison took 0.404 s and left 1.195 mm². The harmonic path can choose a seam under its existing rules. [Harmonic machinist view](b-convex-band-harmonic.png)

The run reached the stop before enclosed-entry integration, closed-lap blending, and the channel rule. Coupons c and later, twins, and real levels were outside the proof after this stop. The previous tangent-at-wall obstruction is preserved in the [initial field figure](a-straight-band-wavefront.svg).

## Reproduce

Run from the worktree root. The final Python command reproduces the b figure and reports the half-turn discrepancies. For the passing checkpoint, set `case_name=a-straight-band` and omit that command.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
unset S5_POST_MODEL
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  report=cam/design/multiaxis/s5/iter4/run18w
  cargo build -j 8 --offline --release --manifest-path "$spike/Cargo.toml"
  s5="$spike/target/release/s5"
  case_name=b-convex-band
  input="$spike/coupons/run16/$case_name"
  out=$(mktemp -d /tmp/s5-run18w.XXXXXX)
  mkdir "$out/wavefront"
  S5_TRACE_SOLVED_FIELD=1 "$s5" plan "$input" "$out/wavefront" --fronts wavefront 2>"$out/trace.log"
  "$s5" plan "$input" "$out/harmonic" --fronts harmonic-trial
  for mode in wavefront harmonic; do
    "$s5" compare "$input" "$out/$mode" --levels 0
    "$s5" coupons reach "$input" "$out/$mode"
  done
  python "$report/closed_start_picture.py" "$input/level-0.json" "$out/trace.log" \
    "$out/b-closed-start.svg"
'
```
