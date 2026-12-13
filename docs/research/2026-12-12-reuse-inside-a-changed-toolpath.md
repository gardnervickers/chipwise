# Reuse inside a changed toolpath, December 12

For [#295](https://github.com/gardnervickers/chipwise/issues/295) and [#575](https://github.com/gardnervickers/chipwise/issues/575). Measurements use the shared NixOS build slot and the Cargo `quick` profile at `160d95ad`, with Adaptive Wavefront roughing. They are single native previews on a loaded host (one-minute load 5 to 12), so read differences under about 10% as noise. Temporary probes printed the numbers and are not in the tree.

## Feed edits and link choices

A roughing plan is not keyed by its feeds. It stands while every arrival, tried in the order the edited rates give, is still won by the same way (`drive::Choice::holds`), and while rates that were equal or different stay so.

| Toolpath | Arrivals | Feed | Orders changed | Winning ways changed | Result |
| --- | ---: | --- | ---: | ---: | --- |
| Flip coupon top roughing | 1 | × 0.2 | 0 | 0 | reused |
| Bracket top roughing | 61 | × 0.9 | 2 | 0 | reused, preview 0.019 s |
| Bracket top roughing | 61 | × 0.5 | 24 | 5 | planned again, 4.94 s |
| Bracket top roughing | 61 | × 0.2 | 44 | 5 | planned again, 4.96 s |
| Bracket rest roughing | 91 | × 0.9, × 0.5, × 0.2 | 1 | 0 | reused, preview 0.021 s |

The flip coupon's top roughing has one arrival, at its first pass. Nothing precedes it, so no way to it has a leg at the cut feed and no cut feed can reorder them. Its rates were cut 4999.995, entry and ramp 714.14, travel 5000 and rapid 8000 mm/min. At a fifth of the feed the cut is 999.999 mm/min, the reused plan and a fresh one agree byte for byte, and nothing needs planning. `stock_read_reuse.rs` expected a replan there and attributed it to the cut meeting the ramp rate. The ramp rate is now the plunge rate, which a cut of 999.999 mm/min does not meet. The test now sets the cut to the plunge rate instead, and plans only the roughing's setup without its rest roughing.

On Bracket both plans made after a change of winning way equal plans made with every store off.

### Undo across more than one plan

The path store kept two answers per key. After × 0.5 and × 0.2, returning to the original feed planned Bracket top roughing again in 4.93 s. With every answer kept inside the existing 192 MiB path budget, the same return takes a 0.024 s preview and publishes the cold bytes, and so does each later return to × 0.5 or × 0.2. One answer for this toolpath is 0.91 MB of path JSON, charged at about twice that. A lookup that passes two older answers first took 0.024 to 0.026 s for the whole preview, against 0.019 to 0.021 s without them. Edits of 10% changed no winning way here, so this only matters after large feed changes.

## Adaptive, by level

Stages of the Bracket top roughing plan, 4.95 s: sections 534 ms, level 429 ms, level plans 1068 ms, links and audit 2264 ms. A level plan is a function of its `Level` alone, so it could be kept by that value. How many levels of a replan had the same `Level` as an earlier plan:

| Edit | Toolpath planned again | Levels the same | Level-plan time they took |
| --- | --- | ---: | ---: |
| Feed × 0.5 | top roughing, 4.95 s | 6 of 6 | 1068 of 1068 ms |
| Stepover × 0.9 | top roughing, 5.13 s | 0 of 6 | 0 of 1114 ms |
| Stepover × 0.9 | rest roughing, 2.11 s | 6 of 10 | 0 of 316 ms |
| Stepdown × 0.9 | top roughing, 4.49 s | 0 of 6 | 0 of 1000 ms |
| Stepdown × 0.9 | rest roughing, 2.11 s | 6 of 10 | 0 of 312 ms |

Keeping level plans would save 22% of a replan caused by a feed edit that changes a winning way, and nothing on a stepover or stepdown edit, where every level's input changes, or on the rest roughing behind one, where the levels that repeat are the empty ones. On Mold the level plans are 1296 of 5914 ms for roughing and 588 of 4313 and 87 of 3995 ms for the two rest toolpaths.

**Parked.** The one case that pays needs a feed change large enough to change a winning way. The remaining stages read the stock the judge holds after every accepted leg. Reusing them needs each level's stock reads recorded and the judge advanced past accepted legs without auditing them again, which is linker and prepared-replay work. Because each level is rolled against the stock the levels above it left, only the levels above the first changed one could be reused.

## Steep and shallow, by band

The Mold toolpath plans a steep band of waterline levels and a shallow band of rows, each through the chain, and joins them. Cold it takes 14.2 s: steep 9.7 s, shallow 4.5 s.

| Edit | Steep | Shallow | Toolpath | Whole edit |
| --- | ---: | ---: | ---: | ---: |
| Feed × 0.9 | 9.5 s | 4.5 s | 14.1 s | 14.1 s |
| Feed × 0.2 | 10.0 s | 4.7 s | 14.7 s | 24.8 s |
| Stepover × 0.9 | 10.6 s | 6.5 s | 17.1 s | 30.2 s |
| Stepdown set to 0.18 mm | 26.8 s | 4.7 s | 31.6 s | 53.9 s |

* **Stepover.** Both bands change. The rows move, and unless a stepdown is set the steep band's level spacing is the stepover times the sine of its shallowest slope, where that exceeds the calculated stepdown, as it does here. The waterline also reads the stepover for its flats and step links. No level or row keeps its place, so there is nothing below the toolpath to reuse.
* **Stepdown.** The shallow band's inputs are unchanged, 4.7 of 31.6 s. A pass angle or row linking edit leaves the steep band unchanged, 9.7 of 14.2 s. Reusing a band needs its setting and stock reads recorded apart from the toolpath's, as the operation cache does for a whole toolpath.
* **Feed.** The whole toolpath is planned again, because surface finishing does not stamp its feeds as facing, flat and wall finishing do. Stamping them would make this edit a preview. A plan that fails the stamp check is planned twice, so each finish kind needs its feed-dependent decisions listed first.

**Parked.** Band reuse does not help the stepover edit this issue reports. The feed edit is the larger cost and is a separate change to surface finishing.

The whole edit takes 10 to 22 s longer than the toolpath's plan once its path changes. That is the stock commit and the reuse checks behind it, outside this note.
