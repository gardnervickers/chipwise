# Selecting feed direction on the saddle

11 December 2026 · #406 · Base a2415ced · [48 trials](2026-12-11-saddle-direction.csv)

On this symmetric saddle, the 3 mm ball benefits from changing the feed axis. The 6 mm ball gains at most 0.024 seconds. The selector runs in the downstream example and uses the existing STEP spacing, planning, release and replay APIs. It chooses one raster for the entire patch before machining. It does no online steering.

![Saddle design with the 31 original and selected contact rows for the 3 mm ball at 10 µm](2026-12-11-saddle-direction.svg)

The figure compares the original X start with the selected Y start. Lines show the contact rows on the design, with vertical exaggeration. The ball center follows normal-offset guides. Links are omitted. The table gives X the same opportunity to optimize its starting corner and spacing as Y.

| Ball mm | Target µm | Best qualifying X s | Selected s | Saved | Selected feed | X / selected rows | X / selected peak µm |
|---:|---:|---:|---:|---:|---|---:|---:|
| 3 | 5 | 205.60 | 120.50 | 41.4% | Y | 46 / 43 | 4.30 / 4.92 |
| 3 | 10 | 128.56 | 89.64 | 30.3% | Y | 31 / 31 | 9.54 / 9.55 |
| 6 | 5 | 42.71 | 42.69 | 0.06% | Y from left | 33 / 33 | 4.76 / 4.36 |
| 6 | 10 | 32.92 | 32.92 | 0% | X from right | 24 / 24 | 9.00 / 9.00 |

At 10 µm with the 3 mm tool, moving from X to Y at the same lower-left start reduces simulated time from 129.82 to 98.06 seconds. Starting Y on the right brings it to 89.64. The original X path has 340.1 mm of cutting motion against 326.3 mm for the winner. Replay time on moves programmed below peak cutting feed falls from 45.27 to 5.70 seconds. This points to slow-feed motion as the main opportunity. Replay durations and blended machine estimates use different clocks. Inspect the move semantics before assigning the difference to entries or links. The winning path also increases peak sampled excess from 35.6 to 45.9 µm.

At 5 µm with the 3 mm tool the original 43-row X plan took 201.42 seconds but peaked at 5.06 µm. The comparison therefore uses a denser qualifying X plan. At the same 46 rows Y still takes only 127.97 seconds. The two diagonals exceeded the sampled peak threshold across the tested settings.

## Reproduce and interpret

Run `nix develop -c cargo run --profile quick -p chipwise --example saddle -- --directions > directions.jsonl`. Each line holds one candidate. Group by tool and target and inspect selected and fixed_control. Failures remain visible and no winner yields a nonzero exit. The search evaluates twelve complete plans per group. Cycle estimates exclude this offline search cost.

Use the [previous protocol](2026-12-11-curvature-finishing.md) with the same PM728VT profile, cutter-specific feed controls, square, post and finest measurement. Sample X and Y from each lower corner, plus ±45° chords clipped to the square with the outermost parameter inset 0.01 mm to avoid zero-length guides. Recompute spacing from STEP normals per frame at the requested height and at 88% of that height. The second setting gives the locator some margin. Both must satisfy the original target.

Select the least simulated machine time with a finite sweep on every trace sample, at least half the classified trace length in accepted brackets, maximum accepted crest at or below target, and no sampled gouge or projected area over 50 µm high on either fine grid. These are experimental filters. Wide brackets include along-row variation and can exceed the target. Only about 55% of classified trace length contributes to the selected 3 mm peak statistics. Finite sampling and a direction-sensitive bracket filter cannot establish whole-surface compliance. Measure perpendicular to passes and isolate low-feed motion in #378 before generalizing this result to other parts or profiles.
