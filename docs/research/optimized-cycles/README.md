# Repeating cuts constrained by the preceding front

**The nominal cycles missed the 15% target.** On an 80 mm slot with 3.4 mm of room for the cutter center, the central 40 mm took 74.18 s. That saves 11.54% against guided and 14.92% against Continuous. Entry and finishing both ends reduced the savings to 5.62% and 10.73%. The direction of the bend matters. The same method lost to both controls on a variable-width bend.

This is an isolated planar research driver. It uses prescribed channel rails and assumes full incoming material. Keep it outside the production kernel. The most promising transferable result is the effect of rolling out of the loaded front into the return. On the long straight it saved 23.0 s even at the same contact setting.

## Development results

[Full measurements](measured.csv) · [Finer replay](fine.csv) · [Faceted boundary challenge](facets.csv)

Times are seconds for all emitted XY movements with the shared [XYZ timing model](../roughing-comparison/timing.rs). Cut and entry are 600 mm/min and links are 1,200 mm/min. XY rapid uses the profile maximum. No vertical time is charged. The guided comparison disables the straight trochoid via a zero width threshold. Both controls use minimum width 0.75R and link clearance 0.05 + 2.5R/24 mm. The usual 1.25R trochoid threshold would select another path on some of these coupons. The rail experiment has no link clearance buffer or minimum-width filter, so compare actual swept paths and keep host link acceptance open.

| Development channel | Guided | Continuous | Nominal cycle | 55° sensitivity |
|---|---:|---:|---:|---:|
| 3.4 × 80 mm | 165.93 | 175.44 | 156.61 | 111.52 |
| 3.4 × 18 mm | 36.54 | 40.03 | 41.15 | 29.07 |
| 2.6 × 60 mm | 131.93 | 128.52 | 114.65 | 80.94 |
| 5.0 × 65 mm | 148.86 | 150.81 | 144.30 | 102.99 |
| Rounded ends, 65 mm between centers | 138.81 | 145.04 | 126.40 | 90.16 |
| 1.7 × 40 mm, Ø3 | 107.49 | 125.94 | 104.61 | 68.88 |
| 180° arc, 15 mm radius | 93.26 | 103.84 | 103.29 | 72.28 |
| Opposite traversal of mirrored arc | 93.26 | 103.84 | 106.86 | 75.45 |
| 180° arc, 10 mm radius, Ø4 | 74.62 | 81.55 | 84.20 | 57.42 |
| Widening 3.6 to 5.6 mm, Ø8 | 115.42 | 118.12 | 119.17 | 84.92 |
| Variable-width straight | 130.22 | 132.15 | 133.79 | 94.61 |
| Variable-width bend | 104.18 | 107.40 | 112.05 | 78.62 |

The default cutter is Ø6. All commands request a radial width of 0.3R. The nominal generator translates that to a leading rim angle of acos(1 − 0.3), about 45.57°. The **55° column deliberately relaxes this**. It asks for the straight-flank equivalent of 1.279 mm on Ø6. Its large time savings are ineligible at 0.9 mm. The first two controls are measured as generated. Their rim angles can exceed their nominal references.

On the 80 mm channel, the nominal method traded 203 mm of Continuous cutting for 290 mm of extra links. It accumulated 28.53 mm of air on cuts versus 203.85 mm, and produced 10,248 chords versus 9,800. Guided emitted only 2,987. At steady feed the nominal method took 143.23 s against 150.75 and 148.76. The separate 200 mm/s² model gave 150.17 s against 155.60 and 153.67. The XYZ model accounts for geometric and tangential jerk. Its ranking changes with scale even when all geometric proportions stay fixed. The 200 mm/s² diagnostic caps speed by three-point curvature, stops at turns ≥90°, and propagates acceleration and braking limits in both directions. The tangential and normal limits act separately.

The central clock starts at rest at the first forward crossing of one-quarter length and stops at the first forward crossing of three-quarters. It includes every intervening motion. Moving both stations symmetrically in five steps from 15/85% to 35/65% gave savings of 11.26–12.29% against guided and 14.36–15.06% against Continuous. The 15% conclusion against Continuous is sensitive to phase. At 2.6 mm room the nominal central time was 53.62 s against 67.63 and 62.67. At 5 mm it was 68.19 s against 74.41 and 75.43. Each generator picks its own entry and traversal. The nominal method always starts at the first supplied station. Guided can start elsewhere, including in the middle. The two arc inputs describe the same region in opposite order. The controls independently chose the same traversal both times.

## What generated the paths

The [previous cubic experiment](../roughing-cycle/README.md) found that clearance at the two ends and the width definition dominated the result. This experiment advances a physical front from right rail to left, building the next cut from the previous one. The incoming level uses the [adaptive-drv protocol](../../../crates/chipwise-adaptive/src/bin/adaptive-drv.rs). Supply an ordered sidecar named by appending `.rails` to the level filename. Each row contains `right_x right_y left_x left_y`, looking along advance. Four-vertex rectangular D or D ordered as the right rail followed by the reversed left rail can omit the sidecar. The flat end connects corresponding endpoints. With `--round` the first and last rail sections are diameters of semicircles. Supply parallel straight shoulders near both caps. The solver assumes gentle bends, positive width, transverse stations, one simple channel and local entry radius between 0.2R and R. There is no medial-axis extraction, stock segmentation, collision-aware arrival or fallback. M is used by the independent replay. Partial stock retains the full geometric path and can change the measured engagement.

For center P, trial feed unit vector v and target angle φ, define the limiting point Z = P + R·rotate(v, φ − π/2). For each previous center sample Q, project Q − Z onto feed and normal to obtain x and y. When |y| < R the last intersection with that witness disk along feed occurs at x + √(R² − y²). The largest positive intersection proposes the next chord length. This tests a single rim direction. It cannot prove the whole contact band, continuous coverage of the ray, or absence of wrong-side contact. Rounded exits and wall trims also need independent replay.

[plan.py](plan.py) advances first along the right rail then in increments of 3° until the opposite rail. Sampling the previous front at most 0.04R apart limits witness work. The tangent roll toward the left rail has radius 0.12R. A short loaded sweep back along the rail leaves an endpoint gap sized from the sagitta of two cutter disks on a straight wall. During termination the sweep goes back to the preceding endpoint. The return joins a pair of 0.17R circles through an outer tangent, emitted as chords. Their endpoints include the next right-wall bite. These polylines have finite corners. Even a tangent construction in the underlying geometry does not make the emitted path tangent continuous. The next cut starts at the same point and uses the just-completed front. There is no per-cycle search over future branches. The complete periodic shape, advance and return were varied offline. A test checks translation of two late successive fronts to 10⁻⁵ mm for three rotated or rescaled straight examples.

A full entry orbit is charged as type 3. For a flat start, the orbit touches the two rails and the near cap. The rear half seeds reverse progress into the near corners. The tool follows the rail back to the forward start. A direct chord over this interval had crossed a concave wall on the reverse arc. At the far end the solver clips at the cap, adds the cap direction to the headings and finishes with shorter sweeps once the upper corner is within 0.012R and the cap midpoint is reached. Coarsening to 15° within 0.1R of the right corner avoids vanishing steering chords there. Earlier attempts with a fixed fine angular increment produced clusters of submicron chords and apparent 90° turns after filtering. For a round end the solver interpolates a sampled front toward the closing semicircle and bisects the permissible step against the same disk witnesses. The 4,096-front and 128-cap iteration limits produce explicit failure.

An exploratory straight-only linear program initially represented a translated convex front by positive edge lengths at fixed normal angles. Support constraints for the limiting point suggested about 0.37 mm advance at 45° and 0.57 mm at 55° for 3.4 mm room and 36 directions. It required a constant front, so the retained experiment uses the local ray construction. These early estimates are illustrative. They were excluded from the measured results.

### What mattered in the cycle

These one-factor changes used the frozen driver options on the same two development inputs. The shared timing tool consumed each resulting JSON. All five had zero sampled link stock touch. The long straight peak was 45° at standard replay resolution.

| Driver option | Straight s | Variable bend s |
|---|---:|---:|
| Nominal | 156.6 | 112.0 |
| Omit tangent roll with `--edge 0` | 179.6 | 120.0 |
| Three return arc chords with `--arc 3` | 164.4 | 112.3 |
| Finer front with `--step 1.5` | 163.3 | 115.4 |
| Coarser front with `--step 6` | 165.5 | 117.0 |

At fixed relative width and station density, the number of fronts grows approximately as length / R. Each front scans the preceding sampled front once per heading plus local rail segments. Entry also scans both rails. Stored path size grows with emitted chords. The half-scale straight emitted the same number of chords as the full-size one. In a single local run generator-only timings for nominal ranged from 15 to 97 ms. These timings exclude rail construction, JSON, independent replay and process startup. Two overlapping research runs and other host activity make them unsuitable for latency claims.

## Independent checks and failure boundaries

[Chronological replay](../continuous-eval/replay.rs) samples the leading semicircle against incoming material and every prior cutting capsule. The standard screen uses maximum step 0.045 mm, stock pitch 0.04 mm and 288 bins. The finer run halves both distances and doubles angular resolution. On the 12 development channels, neither cycle setting showed gaps, lifts, link-stock touch, wrong-side cut exposure or turns over 60° at the replay's 0.001 mm chord threshold. Continuous needed lifts on five of the curves and variable-width cases. Guided showed wrong-side exposure and turns over 90° on all 12. Entry is separate and can expose the full leading semicircle.

On the long straight, finer replay measured nominal cut p99/peak of 45.31°/45.31°, against guided 57.81°/114.06° and Continuous 46.25°/48.13°. The finer nominal peak effective width was 0.890 mm there and 0.902 mm on the varying bend. An angular target and sampled width are different constraints. The latter is a small overshoot of the nominal request, so there is **no hard width guarantee**. Fine residuals on the straight were 8.208, 9.852 and 11.180 mm² respectively. The rectangular incoming stock includes square outer corners unreachable by the tool. Even an ideal sweep leaves (4 − π)R² there. Nominal newly left 0.0016 mm² relative to guided on this finer screen. At standard resolution the largest newly left area relative to guided was 0.0128 mm² across the nominal runs, and zero relative to Continuous. Residual masks share a common lattice. Zero observed difference cannot exclude thinner slivers.

### Faceted geometry

The frozen [plan.py](plan.py) uses the supplied rails as its geometry and assumes they match D. A separate [checked.py](checked.py) adds a geometric acceptance step. On all 24 emitted development paths the direct integer segment test accepted the original XY chords. [Two new elbows](facets.py) deliberately use dense analytic rails with much coarser D arcs. The original paths left D on both, including the entry. Trusting the analytic rail shape is unsafe in the presence of chordal error.

The separate wrapper fits a uniformly narrower channel by bracketing and bisecting the contraction until the rail outline lies inside D. Round ends use a 96-step circumscribing outline for the fit. It regenerates the path, checks every emitted XY chord, and can contract further if needed. It rejects unresolved cases. Each finite binary64 coordinate is lifted losslessly to a common integer lattice. For a valid single D ring a path starts strictly inside if the even-odd test admits it and its first segment avoids the boundary. Inclusive segment intersection rejects all crossings, tangencies and overlaps. Each path gets its own start test. An integer grid only filters candidate edges by bounding boxes. This establishes strict center containment for the emitted chords under the input representation. It gives no guarantee after coordinate rounding or controller blending.

The 20-facet bend with 12-facet semicircles required 0.0165 mm contraction per side. The opposite 32-facet bend with nine-facet semicircles required 0.02325 mm. Both passed with no detected link contact. The respective increases in residual area over the invalid paths were 1.424 and 2.349 mm². A local fit that confines the penalty to the coarse edges could be worth testing. Keep this revision separate from primary measurements.

## Reproduction

From repository root in the development shell, use an empty scratch directory. The frozen SHA-256 hashes of the primary and checked drivers start with `cc41d7b415a0` and `2e8a281bfd90`. The measured quick-profile adaptive driver hash starts with `3fb1f52dd1ea`.

```sh
out=$(mktemp -d)
d=docs/research/optimized-cycles
python3 docs/research/roughing-comparison/build.py "$out"
python3 "$d/test_cycles.py"
python3 "$d/study.py" "$out" "$out/levels" > "$out/measured.csv"
python3 "$d/study.py" "$out" "$out/fine" --fine --only straight wavy > "$out/fine.csv"
python3 "$d/plan.py" "$out/levels/straight.txt" --edge 0 > "$out/path.json"
"$out/timing" "$out/path.json"
python3 "$d/facets.py" "$out/elbows"
python3 docs/research/continuous-eval/evaluate.py --replay "$out/replay" \
  --angles 288 --sample-step 0.045 --coverage-step 0.04 \
  --driver "primary=python3 $d/plan.py --round" \
  --driver "fitted=python3 $d/checked.py --round" \
  "$out"/elbows/*.txt > "$out/facets.csv"
```

This experiment ends at planar replay. It omits Z entry and lift costs, actual stock-aware relinking, controller interpolation, verification, posting, forces and physical cutting.
