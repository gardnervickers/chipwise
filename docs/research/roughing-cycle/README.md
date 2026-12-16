# Straight-slot roughing experiment · December 15, 2026

**Keep the existing generator for now.** The [proposed investment threshold](../2026-12-15-continuous-roughing.md) was 15% steady savings at comparable engagement. With the current moving circle as reference, the best sampled cubic saved 11.3% on a repeating cycle. Savings survived both slot ends, but cleanup still had the largest contact angles. The next experiment should shape the last loaded cuts at each end together with corner cleanup.

## Measured planar motion

Ø6 cutter, nominal 0.9 mm width. Room denotes the full legal width for tool centers after cutter and allowance offsets. Length is the extent of that domain. Each distance includes one XY entry orbit, the advancing turns, one closing lap and the outline. The modeled seconds use a uniform 600 mm/min ceiling and 200 mm/s² acceleration. This isolates geometry. Actual helix descent, clearance above the level, the host linker, posting and controller behavior are outside this test.

| Room × length (mm) | Current mm | Cubic mm | Current → cubic seconds | Middle peak |
|---|---:|---:|---:|---:|
| 3.4 × 80 | 1091 | 990 | 109.40 → 99.27 | 80° → 75° |
| 3.4 × 18 | 242 | 221 | 24.52 → 22.42 | 79° → 74° |
| 2.6 × 80 | 878 | 811 | 88.08 → 81.42 | 83° → 80° |
| 2.6 × 18 | 201 | 186 | 20.38 → 18.94 | 81° → 79° |

The kernel simplifies chords. Resampling the circular control at 64 segments per turn already takes the first row from 80° to 75°. The cubic saves distance against both versions. The closing rectangle is identical and all centers remain within it. Since each half-width is below cutter radius, the two long wall sweeps cover the rectangle and its perimeter sweep covers the entire radius offset. This establishes equal ideal planar coverage for these rectangular controls only.

[Finite paths and central contact](finite.csv) · [Boundary windows and two speed estimates](boundaries.csv) · [3.4 mm search](search-wide.csv) · [2.6 mm search](search-narrow.csv)

## What changed the decision

1. **Advance and immersion differ.** The production straight strip uses width as advance per revolution. On the first row its ideal circle reaches about 74° and 2.17 mm peak effective width. The guided alternative with loops disabled peaks at 59° in the middle. Both received 0.9 mm. An isolated straight flank at 0.9 mm radial immersion corresponds to acos(1 − 0.9/3) ≈ 45.6°. That comparison gives a scale for the difference. It does not establish an enforced angular limit or cutting force.
2. **The comparison depends on the envelope.** At the 59° reference, smooth cubic travel per millimeter advanced fell from 19.48 to 15.13 against a constrained circle. Finite chords reached 60°, so reject that result as a matched comparison. A follow-up with 10% smaller pitch measured 57° at mid-slot and 148.87 modeled seconds versus 180.11 guided. Its near-end peak worsened from 96° to 115°. The production straight-slot path was already faster at higher engagement. Under the strict 0.9 mm effective-width screen the smooth cubic saved 17.5% against the similarly constrained circle, but both are much slower than production.
3. **Cleanup dominates peak contact.** Excluding the last five outline vertices on the long 3.4 mm kernel path drops the near-end peak from 115° to 86° and the far-end peak from 101° to 80°. The near peak occurred around (0.089, 1.661) on the closing wall. The far wall starts with an immediate reversal. Blending the initial orbit into the cubic over one lap and starting the outline tangent to the final lap reduced far-end left-side exposure from 90° to 11°. It left the 115° near peak. Left-side exposure diagnoses contact opposite the desired side and includes mixed engagement.
4. **Real incoming stock matters.** On the 80 mm domain with material starting at X37, the old local field extrapolated a positive boundary sample and placed the entry at X−43.61, outside X0…80. Restricting clearance to the indexed window moved entry to X19.83. Projecting incoming material onto the direction of advance and dropping only complete unreachable turns moved it to X33.22 and reduced travel from 858 to 673 mm. A wider 5 mm guided control went from 2,095 mm full to 1,181 mm partial and did not change with the fix.

For a separate 55 mm domain with material in [14,19] and [30,39], the kernel change reduced travel from 747 to 526 mm. At rotations of 0, 0.42 and 1.57 radians, reported residuals remained 0.985, 0.420 and 1.641 mm² respectively. Resampling the same long walls after trimming had perturbed one residual by 0.003 mm², so the final implementation retains the previous sampling positions over stock. The six archived return-plate level inputs matched before and after in adaptive-drv JSON excluding elapsed time. Three contained motion. This fix provides no return-plate speedup.

## Reproduction and limits

From the repository root, choose an empty scratch directory.

```sh
d=docs/research/roughing-cycle
out=$(mktemp -d)
cargo build --release -p chipwise-adaptive --bin adaptive-drv
rustc --edition=2024 -O "$d/search.rs" -o "$out/search"
python3 "$d/trial.py" "$out" > "$out/finite.csv"
python3 "$d/boundaries.py" "$out" > "$out/boundaries.csv"
python3 -m unittest discover -s "$d"
cargo test -p chipwise-adaptive
```

[Search](search.rs) varies pitch in 5% steps through the nominal width, comparing circles, shortened returns, two half ellipses and four cubic Bézier spans. It estimates new contact on the leading semicircle against two previous periods of sampled discs. Effective width integrates forward normal projection over exposed rim. It screens at 72 stations and 180 bins then refines promising candidates at 384 stations and 720 bins, with a 0.5 mm minimum sampled curvature radius. This finite search can miss better candidates. The radius is a study assumption corresponding to 10 mm/s at 200 mm/s².

[Trial](trial.py) replays the kernel and analytic candidates. [Independent contact sampling](check.py) uses prior chord capsules, 1° bins and midpoint spacing at most 0.15 mm. It checks the middle half. [Boundary follow-up](boundaries.py) checks the first and last 4 mm and a 2 mm central window. Its cubic guided and target rows use the reduced pitch. The speed approximation limits vertices by circumcircle curvature, stops at turns of 90° or greater and propagates speed bounds in both directions. Tangential and normal bounds are separate. No jerk or controller interpolation model is assumed. Peaks are sampled, and the XY helix footprint is treated as cleared. No full-depth engagement, force, machine or physical acceptance claim follows.
