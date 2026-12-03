# S5 run 18w stopped at a-straight-band

The first Poisson front has no legal tangential runout. Its ends hit the straight legal-centre wall at right angles, while the cutter still touches stock. At each end the tangent extension leaves the legal centre domain immediately. This blocks the first pass before a stock update. [Frozen coupon](../../../../../spikes/s5-front/coupons/run16/a-straight-band/level-0.json)

![Poisson levels meet the legal centre wall normally. Arrows extend outside the domain.](a-straight-band-wavefront.svg)

## Geometry and boundary conditions

The cutter radius is 6 mm. At the first solve the removable strip is `[0, 50] × [0, 7]` mm, with no entry cut and no prior sweeps. The legal centre wall is at `y = 0.999600` mm across the active strip. The exterior travel pad extends 9 mm around the blank, so the radius-6 dilation of the strip meets only the horizontal wall of the legal centre domain. Each vertical slice of the active domain starts on the cleared boundary and ends at the wall. The centre travel through the middle is 6.999600 mm against a stepover of 1.799996 mm. The initial component therefore requires a front before the last wall pass. It has room to take arbitrarily shallow cuts next to the cleared boundary, so it does not meet the channel condition. [Coupon construction](../../../../../spikes/s5-front/src/coupons.rs)

For the continuous problem, reflect the active component and its field across the horizontal Neumann wall. The reflected Poisson problem has zero Dirichlet values on its whole exterior boundary. It is symmetric about the wall and the band's transverse centreline. The vertical derivative is harmonic below the wall. It vanishes on the wall and is nonnegative on the exterior there, since the solution increases inward from zero and the inward normals have nonnegative vertical components. The strong maximum principle makes this derivative positive in the interior below the wall. The same argument for the horizontal derivative on the left half of the reflected domain gives strict increase toward the centreline, with the opposite sign on the right. The maximum lies at the centre of the wall, and every nondegenerate positive level forms an open curve with two regular wall endpoints. A positive level cannot end at the cleared boundary, where the field is zero.

At a wall endpoint, the gradient is tangent to the wall by the Neumann condition. The level curve is perpendicular to the gradient, so a smooth continuation with its outgoing tangent crosses the wall. The same geometry blocks a tangent arrival from cleared stock at the other end. The contour has loaded stock up to the wall, so leaving it early would drop a loaded stretch. The obstruction holds before accounting for grid pitch, engagement correction, chord length or link routing. A rule that permits a stop and retract at the wall, or permits a separately certified departure before the level set reaches the wall, would change the required open-front motion. [Independent legal-chord check](../../../../../spikes/s5-front/src/eval/verify.rs)

## Evidence

The numerical probe illustrates levels at 24%, 46% and 69% of the field maximum. At the middle level the pictured endpoints are approximately `(-2.8492, 0.9996)` and `(52.8492, 0.9996)` mm. The unchanged evaluator replayed a 3.6 mm outward tangent from the left endpoint and reported one illegal-centre chord and one protected-overlap chord. The three levels illustrate the geometry without an engagement calibration. [Field probe](wall_probe.py) · [Full-size field figure](a-straight-band-wavefront.svg)

The unchanged `harmonic-trial` comparison was rerun at `ca89df1d`. Gate order and columns follow run 16, with the same-family crossing count as in run 17. The harmonic machinist view shows short fragments at both ends and repeated passes along the open edge. The wavefront row gives the consequence of rejecting the first front. Its engagement and other path replay gates are unmeasured. The remaining stock equals the harmonic comparison's independently measured initial reachable area because there was no cut. [Run 16 methods](../run16/coupons.md) · [Run 17 conventions](../run17/coupons.md)

| Coupon / mode | Result | Gates | P95/max ° | Wrong / contact | Cross / rev | Tiny | Fed air | Residue / ideal mm² | Cut mm | Plan s | Evidence |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| a-straight-band / wavefront rule | STOP | — — — — — — — F F — | — | — | — | — | — | 351.343/351.343 | 0.00 | — | [Field and blocked tangent](a-straight-band-wavefront.svg) |
| a-straight-band / harmonic-trial | FAIL | P P P F — P F F F P | 44.5/52.0 | 0.000 / 0 | 1 / 0 | 5/5 | 8.4% | 44.569/351.343 | 755.05 | 1.852 | [Machinist view](a-straight-band-harmonic.png) |

The obstruction takes one field solve to expose and leaves zero accepted passes. The standalone probe's 1.5 mm grid took 580 Jacobi iterations and a median 44.33 ms per solve over five cold runs. This times iteration only. The 0.375 mm field used in the picture took 8,440 iterations and 11.74 s. An end-to-end wavefront plan time is unavailable. The field probe is the only new code because the required first pass is infeasible. There is no `--fronts wavefront` mode or validation beyond this coupon.

## Reproduction

Run from the worktree root. Use the release spike built at `ca89df1d` or build it with the first command. The tangent replay is a single intentionally invalid diagnostic chord. Its `illegal_centre_chords` and `protected_overlap_chords` counts should both be 1 in `metrics.json`.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
unset S5_POST_MODEL
nix develop ~/src/github.com/gardnervickers/chipwise -c \
  cargo build -j 8 --offline --release --manifest-path cam/spikes/s5-front/Cargo.toml
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  s5="$spike/target/release/s5"
  input="$spike/coupons/run16/a-straight-band"
  out=$(mktemp -d /tmp/s5-run18w.XXXXXX)
  report=cam/design/multiaxis/s5/iter4/run18w
  python "$report/wall_probe.py" "$input/level-0.json" "$out/wavefront.svg" \
    --witness-dir "$out/witness"
  "$s5" compare "$input" "$out/witness" --levels 0
  "$s5" plan "$input" "$out/harmonic" --fronts harmonic-trial
  "$s5" compare "$input" "$out/harmonic" --levels 0
  "$s5" coupons reach "$input" "$out/harmonic"
'
```
