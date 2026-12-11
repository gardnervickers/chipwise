# How much search does the saddle need?

11 December 2026 · #412 · Base 3c218393 · [All timing samples](2026-12-11-direction-search.csv)

The bounded selector matched the exhaustive winner in seven of eight cutter and target combinations. It planned 40 candidates and verified 12 across those eight jobs. Exhaustive search planned and verified 96. Every selected program passed the same sampled screen as [the original study](2026-12-11-saddle-direction.md).

Across 24 searches per mode on the development Mac, median provisional latency was 194 ms (148–401 ms). The median checked result took 613 ms (345–954 ms) versus 3,251 ms (2,799–4,403 ms) exhaustive. Total measured search time fell by a factor of 5.7. Three runs agreed on every selection. All 48 original trials matched #406 in sampled peak, qualification and simulated machine time.

The table shows per-case medians over three repetitions. The first three time columns measure software latency. The final two estimate machining time.

| Ball mm | Target µm | Plans / checks | Preview ms | Checked ms | All 12 ms | Selected s | Best of 12 s |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 3 | 5 | 4 / 1 | 226 | 516 | 4169 | 120.498 | 120.498 |
| 3 | 7.5 | 4 / 1 | 172 | 407 | 3492 | 102.177 | 102.177 |
| 3 | 10 | 4 / 1 | 165 | 370 | 3114 | 89.643 | 89.643 |
| 3 | 12.5 | 4 / 1 | 154 | 355 | 2876 | 81.616 | 81.616 |
| 6 | 5 | 6 / 2 | 268 | 913 | 4242 | 42.690 | 42.690 |
| 6 | 7.5 | 6 / 2 | 208 | 794 | 3324 | 36.040 | 36.040 |
| 6 | 10 | 6 / 2 | 194 | 701 | 3016 | 32.918 | 32.918 |
| 6 | 12.5 | 6 / 2 | 196 | 676 | 2837 | 29.822 | 29.450 |

## Reproduce

```sh
nix develop -c cargo run --profile quick -p chipwise --example saddle -- --shortlist
nix develop -c cargo run --profile quick -p chipwise --example saddle -- --search-all
```

Each command imports the saddle once. Each job gets fresh engines and plans. Both modes plan a batch in parallel with Rayon and verify candidates serially. The timers include spacing, planning, post, replay and the finest surface comparison. They exclude STEP import, compilation, process startup and JSON output. Neither mode replans after renaming the file or collects the additional diagnostic grids and engagement statistics from `--directions`. Run each command three times, reversing command order on the second pair. Compare winners by frame and reserve and compute cycle penalty as the percentage increase over the exhaustive winner.

## How the budget works

1. Plan the four axial frame and start combinations in parallel. The diagonals missed the original saddle targets, so this coupon-specific policy omits them. The exhaustive control retains both.
2. Rank each fixed-axis plan by summing curve length divided by programmed feed across feed moves. This captures the cost of slow entries. Acceleration, rapid travel and post effects remain outside the estimate. Break ties in input order. Report the provisional choice before verification.
3. Verify, release and measure only that candidate. If it fails, replan the two cheapest frames with the 12% spacing reserve from #406, rerank them and check in order until one passes. A search can therefore spend up to six plans and three checks. With no passing plan it emits a null winner and exits unsuccessfully. A host could then widen the search.
4. Measure the same swept-ball envelope using a hierarchy of bounding boxes over consecutive chords. If horizontal distance to a box is d, its minimum tip Z plus d²/(2R) bounds the surface from below for radius R. Skip a box only when it cannot improve the current height, allowing for rounding. Exact chord evaluation handles the remaining leaves.

This policy trades completeness for latency. The 6 mm, 12.5 µm trial exposes one cost. Nominal Y and X from the right rank first, but the denser X from the left is fastest after verification. The shortlist drops it before replanning. Its selected Y path takes 29.822 s versus 29.450 s for X, with a lower accepted peak of 11.33 versus 11.87 µm.

## Scope

The 5 and 10 µm combinations informed the policy. The 7.5 and 12.5 µm targets extend the test on the same surface and profile. There is no evidence yet for skipping diagonal paths across arbitrary geometries. The sampled test excludes wide crest intervals and cannot certify the entire surface. This is a downstream planning example for the PM728VT simulation. It changes no workbench default.
