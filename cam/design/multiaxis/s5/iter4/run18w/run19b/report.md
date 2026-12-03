# S5 run 19b · declared wall tolerance

The shared-band change is `d76ad272`. Bracket, Manifold and Mold passed all production `s5_after_camcheck` gates with the same 37 level paths, motion tags, transfers and non-timing link-certificate fields as `20a14451`. The first coupon stop is **b dump**, with 1.437 mm above the normal engagement ceiling outside a recorded allowance. All 64 requested and diagnostic coupon variants completed planning and replay with zero illegal-centre or protected-overlap chords. [Production receipts](production.csv) · [Coupon measurements](coupons.csv)

## Declared bounds and legality

The section dump writes native `Region2` approximation metadata. The band sums `section.protected.approximation.chord_error_mm`, `section.wall_offset.approximation.chord_error_mm`, and the largest `quantization_grid_mm` declared by those regions and `section.centre_domain`. The offset region can inherit a larger chord bound from its source. The frozen Bracket L0–L1 sum is 3.809 µm and L2–L6 is 3.340 µm. The generated dump variants now write the chord, offset and grid values they already use, which sum to 3.340 µm. Sections without a positive declaration use `R / 4096`, or 1.465 µm with this cutter. The planner and evaluator charts scale those declarations with the geometry. The exact-fit check divides the band by the cutter radius when evaluating the cavity.

Only a chord supported by a dumped wall edge can use the band to reconcile a difference between the wall and the centre-domain dump. A transition to or from a wall point must stay inside the centre domain. The whole transition must preserve the protected-stock clearance at that wall point. Interior fronts still use the existing inset and separation checks. The field’s moment tie uses the declared coordinate quantum and vertex coalescing uses the planner’s geometric spacing. The 1 µm axial replay tolerance and the 1 nm tangency allowance serve separate numerical checks.

## Production replay

The release `s5_after_camcheck` harness reported zero wrong-direction length, fed-link stock contacts, entry violations, rapid collisions, omitted entries and omitted cuts. The documented mode is `--fronts harmonic-trial` with the archived run 13b posted models. An exploratory replay using the CLI default on the pre-change binary reported 27 omitted cuts at Manifold L5. The production harness checks posted motion and stock interaction. Its assertions have no separate micrometre-scale protected-stock penetration check. [Documented planner mode](../../run15d/report.md#reproduction) · [Per-level production receipts](production.csv)

| Sample | Matching paths | Production replay | Candidate / kernel non-cutting s |
| --- | ---: | --- | ---: |
| Bracket | 7/7 | Pass | 95.855 / 622.367 |
| Manifold | 12/12 | Pass | 140.283 / 844.841 |
| Mold | 18/18 | Pass | 223.429 / 537.110 |

## Wavefront coupons

Areas and lengths use nominal scale. Each row includes base, rotate, shift, mirror, double, wall-plus, wall-minus and dump. The matrix uses zero same-family crossings and the run 16 absolute and twin limits. The path comparison matches each cut family after the inverse fixture transform and applicable fixture symmetry. The field pitch is 1.5 mm, or 0.6 mm for c. Posted-motion gates apply to the real schedules. [Run 16 gates](../../run16/coupons.md#gates-and-measurement) · [Full variant table](coupons.csv)

| Coupon | Passing variants | Historical harmonic base residue, mm² | Wavefront residue, mm² | Plan s | Solves / mean ms | Finding |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| a straight band | 8/8 | 61.594 | 0 | 0.690–0.941 | 3 / 0.046–0.065 | Three interior passes and one wall run. The −1 µm variant now passes geometry. [Wall-minus](a-wall-minus.png) |
| b convex band | 7/8 | 1.195 | 0 | 1.717–2.438 | 10 / 0.148–0.185 | Dump has 1.437 mm above the normal engagement ceiling without a finishing record. The first sample is at (48.911, 23.015) mm. [Dump](b-dump.png) |
| c round pocket | 8/8 | 2.531 | 0 | 0.312–0.541 | 5 / 0.193–0.323 | All eight retain the helix, continuous spiral and exact final lap. [Wall-minus](c-wall-minus.png) |
| k one-pass skin | 5/8 | 7.093 | 0 | 0.075–2.408 | 0–17 / 0.004 when solved | Mirror has three uncleared travel chords. Wall-minus adds a one-way pass, 26.476 mm of cut and one unexcepted tiny move. The dump also differs by more than the field pitch. [Mirror](k-mirror.png) |
| l asymmetric skin | 0/8 | 2.347 | 0 | 1.476–1.834 | 10–11 / 0.016–0.019 | Dump clears the former 20.707 mm² strip. Every variant still exceeds the normal engagement ceiling and has three same-family crossings. [Dump](l-dump.png) |
| n short-side band | 0/8 | 0.281 | 0 | 4.148–6.692 | 8 / 0.149–0.180 | Dump clears the former 142.304 mm² strip. Same-family crossings and unexcepted tiny moves remain on all variants. [Dump](n-dump.png) |
| q exterior thin skin | 7/8 | 278.446 | 0 | 0.063–0.088 | 0 | One wall run on every variant. Mirror passes the absolute gates, but the mapped cut spans differ by 5.973 mm at the open ends in the sampled path comparison. [Dump](q-dump.png) · [Mirror](q-mirror.png) |

The harmonic columns use the archived baselines from run 16 for k and l, the run 19w recheck for a, b, c and n, and the run 19 Mac default control for q. [Run 16](../../run16/coupons.md) · [Run 19w](../coupons.md) · [Run 19 Mac](../../run19-mac/residue-map.md)

### Coupon d diagnostic

The mirror mismatch persists and absolute coverage regresses. The base now leaves 11.830 mm² and the mirror 16.049 mm², a 4.219 mm² difference against the 1 mm² twin tolerance. Run 19i measured 2.136 and 5.968 mm² respectively. The planner records no certified climb approach from cleared stock at the mirror’s largest remaining wall patch, 7.198 mm² near (−12.891, 33.516) mm. Sampled corner leads in the previous base receipt approach the protected profile within the old allowance without a centre on the dumped wall. The shared-wall certificate leaves those leads subject to ordinary clearance. [Mirror](d-mirror.png) · [Run 19i baseline](../integration.md)

## Bracket wavefront L0–L6

The production replay passed all seven levels. L6 posted all 739 reconstructed cut chords. The independent replay reports zero illegal-centre and protected-overlap chords. The reachable residue spans match run 19w at every level. L0–L2 left-fillet residue remains **pending-wedge**. L0 and L1 still leave 10.459 mm² each at the right notch. Crossings and unexcepted tiny moves remain on all levels. Posted cutting is 1,124.119 s, including 25.052 s of air cutting, and the posted cycle is 1,239.950 s. [Level measurements](bracket.csv) · [L6 path](bracket-l6.png) · [Left fillet comparison](../run19w-one-wall-bracket-left-fillet.png)

| Level | Kernel residue, mm² | Wavefront residue, mm² | Left fillet pending-wedge, mm² | Same-family crossings | Unexcepted tiny | Uncleared travel chords |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| L0 | 17.262 | 91.195 | 24.548 | 49 | 42 | 0 |
| L1 | 14.959 | 87.478 | 24.662 | 29 | 44 | 1 |
| L2 | 13.975 | 22.729 | 22.729 | 18 | 13 | 0 |
| L3 | 0 | 115.796 | — | 15 | 29 | 3 |
| L4 | 0 | 0 | — | 2 | 4 | 0 |
| L5 | 0 | 0 | — | 10 | 8 | 0 |
| L6 | 0 | 147.120 | — | 52 | 52 | 3 |

## Reproduction

Use the frozen `target/s5` dumps and the release binaries from the Nix shell. The focused planner suite passed 35 checks with one existing ignored case. The focused evaluator suite passed 25 checks with one existing ignored case. The raw run receipts are under `/tmp/s5-run19b/final` on the NixOS host.

```sh
export CARGO_BUILD_JOBS=8 RUST_TEST_THREADS=8 RAYON_NUM_THREADS=1
nix develop ~/src/github.com/gardnervickers/chipwise -c bash -eu -c '
  spike=cam/spikes/s5-front
  cargo build --release --offline -j 8 --manifest-path "$spike/Cargo.toml"
  cargo test --release --offline -j 8 --manifest-path "$spike/Cargo.toml" plan::
  cargo test --release --offline -j 8 --manifest-path "$spike/Cargo.toml" eval::
  s5="$spike/target/release/s5"
  out=$(mktemp -d /tmp/s5-run19b-replay.XXXXXX)
  for sample in bracket manifold mold; do
    S5_POST_MODEL="$PWD/cam/design/multiaxis/s5/iter4/run13b/$sample/after-camcheck.json" \
      timeout 300 "$s5" plan "target/s5/$sample" "$out/$sample" --fronts harmonic-trial
    S5_SAMPLE="$sample" S5_AFTER_DIR="$out/$sample" timeout 360 cargo test --release \
      --offline -j 8 -p chipwise-cam --lib s5_after_camcheck -- --ignored --nocapture
  done
  timeout 700 python3 "$spike/run16.py" coupon-twins --fronts wavefront --out "$out/coupons" \
    --coupon a-straight-band --coupon b-convex-band --coupon c-round-pocket \
    --coupon d-off-centre-rectangle --coupon k-one-pass-skin --coupon l-asymmetric-skin \
    --coupon n-short-side-band --coupon q-exterior-thin-skin
  export S5_POST_MODEL="$PWD/cam/design/multiaxis/s5/iter4/run15d/bracket/after-camcheck.json"
  timeout 240 "$s5" plan target/s5/bracket "$out/wavefront-bracket" --fronts wavefront
  S5_SAMPLE=bracket S5_AFTER_DIR="$out/wavefront-bracket" timeout 360 cargo test --release \
    --offline -j 8 -p chipwise-cam --lib s5_after_camcheck -- --ignored --nocapture
  timeout 180 "$s5" compare target/s5/bracket "$out/wavefront-bracket" \
    --levels 0,1,2,3,4,5,6 --residue-data
'
```
