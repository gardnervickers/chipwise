# Curvature-adaptive ball finishing at matched scallop targets

11 December 2026 · #403 and #378 · Engine base 86b19d97 · [All 78 cases](2026-12-11-curvature-results.csv)

**Use the adaptive pattern when the cross-feed curvature varies appreciably.** On the S-curve, redistributing 30 rows brought the largest sampled crest down from 8.49 to 4.98 µm at practically unchanged cycle time. The saddle has little spacing variation in this direction. There, adaptive used as many rows as uniform contact guides or one more. Keep both strategies available to the host.

## What the same target buys

These are simulated seconds on the PM728VT profile. The table uses the 6 mm ball and 5 µm request. P95 and maximum are local crest heights among accepted valley pairs at the finest resolution. The bracket column shows the fraction of classified trace length included in those statistics. The last column measures a different property, peak vertical stock above design across the entire coupon on both grid phases and all three step sizes.

| Part | Pattern | Rows | Seconds | P95 µm | Max µm | Bracket % | Excess µm |
|---|---|---:|---:|---:|---:|---:|---:|
| S-curve | Parallel | — | 38.03 | 6.88 | 7.72 | 82 | 295.0 |
| S-curve | Scallop | — | 177.72 | 6.35 | 11.79 | 59 | 31.3 |
| S-curve | Uniform contact | 30 | 38.73 | 8.20 | 8.49 | 100 | 25.2 |
| S-curve | Adaptive | 30 | 38.63 | 4.94 | 4.98 | 100 | 30.2 |
| Saddle | Parallel | — | 56.26 | 5.04 | 5.12 | 58 | 123.4 |
| Saddle | Scallop | — | 288.85 | 7.10 | 9.31 | 48 | 33.5 |
| Saddle | Uniform contact | 30 | 39.51 | 5.15 | 5.76 | 57 | 31.9 |
| Saddle | Adaptive | 31 | 40.51 | 4.79 | 5.15 | 57 | 31.4 |

Only the custom patterns count authored rows. Parallel and Scallop retain their own containment, linking and entry behavior. Their time differences include all of those effects. The plane-pitch Parallel path left 7 mm² of the S-curve over 50 µm high in this case. Comparing its time alone would reward missing the edge.

## When both strategies reach the sampled target

For the S-curve, sweep every integer uniform row count from the nominal plane pitch through the tightest adaptive interval applied everywhere, rounding up to fit both edges. Pick the fastest tested uniform contact plan whose **finest** traces have complete sweep, at least one accepted crest, no wide brackets and maximum relief at or below the target. Require zero sampled gouge and zero projected area over 50 µm on both fine grids. The adaptive plan passes the same screen for all four cases. This gives the uniform control the benefit of offline tuning. The times exclude tuning.

| Ball mm | Target µm | Adaptive rows | Uniform rows | Adaptive max µm | Uniform max µm | Adaptive s | Uniform s | Time saved |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 6 | 5 | 30 | 40 | 4.977 | 4.736 | 38.63 | 49.44 | 21.9% |
| 6 | 10 | 22 | 28 | 9.517 | 9.601 | 30.17 | 36.59 | 17.5% |
| 3 | 5 | 43 | 50 | 4.900 | 4.992 | 119.19 | 137.06 | 13.0% |
| 3 | 10 | 31 | 36 | 9.613 | 9.905 | 88.55 | 101.29 | 12.6% |

Treat the cutoff as a sampling decision. For example, 39 uniform rows produced 5.017 µm with the 6 mm ball. At 40 rows the two coarser traces merged valleys into wide brackets, while the finest resolved them. The adaptive 4.977 µm leaves just 0.023 µm of nominal margin. These numbers cannot certify a finish tolerance.

On the saddle, the strictest row spacing changes by under 0.5% across the patch for each combination. Three of four adaptive maxima exceed the request despite all four P95s falling below it. The 3 mm ball at 10 µm takes 129.82 s adaptive versus 88.94 s uniform, with 31 versus 30 guides. Investigate the links and motion timing before predicting time from pass count. No saddle variant earns a matched-quality speed claim from these traces.

**Absolute deviation.** No adaptive case cut below the analytic surface at sampled points. Scallop with the 6 mm ball and a 10 µm request on the saddle reached 3.81 µm below design at (−1.675, −4.775) mm on the shifted fine grid. The centered fine grid measured 3.51 µm. This is a benchmark observation. Compare the mesh, path, post and replay tolerances separately in #378 before attributing the deviation to a stage.

## Reproduce

```sh
nix develop -c cargo run --profile quick -p chipwise --example saddle -- --compare > comparison.jsonl
nix develop -c python crates/chipwise/examples/saddle/summarize.py < comparison.jsonl > results.csv
```

The example keeps failed cases in JSON and exits unsuccessfully if any failed. All 40 primary combinations and 38 additional uniform runs released a program and replayed it in this run. The original [saddle study](2026-12-11-saddle.md) runs without the flag. Measurements here use decoded cutting moves only, excluding rapid and explicitly non-cutting motion.

- Both STEP tops span −5 to 5 mm in X and Y. The S-curve is the extrusion of `z = 0.009y³ − 0.135y`. The two-patch saddle is `z = 0.04xy`. The analytic functions are measurement references. Guide generation samples the STEP faces.
- Each case uses a fresh import, a tight rectangular blank, fixed vertical axis and the same post. Inputs are fixed per ball across strategies, including feed, ramp, plunge and spindle. The run checks the tool radius and peak decoded cutting feed. These are simulation controls. No part was machined.
- Scallop receives the requested cusp directly. Parallel and the normal-offset control use the planar pitch `2√(h(2R−h))` for radius R and height h. Uniform contact guides fit whole intervals across the patch. The custom patterns move the ball center in XY by the radius times the STEP unit normal. They share the stock parallel strategy's height locator, links, verification and post.
- [ball_rows](../../crates/chipwise/src/strategy/curvature.rs) samples contact P and ball center C = P + Rn. The local second-order normal separation is approximately dP·dC/(2R). Minimizing this form along feed gives a cross-feed metric for the moving ball. The pattern takes the strictest demand along each strip of a 101 × 21 grid, integrates across the patch and equalizes that demand between rows. On the S-curve at 6 mm and 5 µm this yields 0.246–0.502 mm between guides. The approximation needs smooth, aligned grids and a regular offset. A sampled fold is rejected. The host still owns trims, accessibility and verification.
- The sampler evaluates the lower envelope of a swept ball on decoded chords independently of mesh location and stock replay. Maximum motion steps of 0.5, 0.25 and 0.125 mm pair with trace steps of 10, 5 and 2.5 µm respectively, with chord tolerance 0.5 µm. Two full 0.1 mm XY grids shifted by 0.025 mm measure absolute vertical errors from the blank and design. Finite samples can miss defects.
- Eleven X and eleven Y traces span ±4.5 mm at stations from −4 to 4 mm. Project vertical error onto the design normal and measure each crest above the line joining adjacent valleys. This removes local linear allowance. Ignore ripples below 5% of target and intervals below 0.45 planar pitches. Report brackets over 1.7 pitches separately. Oblique or along-row traces can form wide brackets even on a swept surface. Adaptive saddle wide brackets reached about 20 µm. P95 weights accepted crests equally. Bracket fraction is accepted length divided by accepted plus wide length. Sweep fraction counts finite envelope samples. Neither measures finished area.
- Machine time uses the motion estimate, with replay time reported separately. Across eight cases per pattern, median row preparation plus cold planning was 47 ms adaptive (4.3 ms median preparation), 45 ms uniform contact, 37 ms Parallel and 117 ms Scallop. Single runs exclude import and verification and are sensitive to host load. The filename-only edit reuses the same guides. Custom registrations recompute paths while built-ins may reuse them, so edit times compare cache configurations.

The next useful experiment in #378 is to separate row spacing from travel cost and measure along the actual cross-feed direction. Keep the adaptive policy opt-in until those checks extend to more general trims and changing tool orientation.
