# Can several committed cuts prove a box empty?

**Yes. Keep this experimental.** Splitting along the latest stroke's transverse direction proved all 20 boxes supported by the inset cutting geometry. One hull proved one. The directed search left every surviving web unknown, but a short stroke or an unrelated final cut defeated it in additional controls. Even its smaller budget cost about 46 times as much as the baseline per query.

## Results on 63 boxes

| Search | Budget per box | Proven empty | Unknown | False certificates | Total work | Median µs per box |
|---|---:|---:|---:|---:|---:|---:|
| Single hull | 1 | 1 | 62 | 0 | 63 | 0.166 |
| Part axes | 128 | 9 | 54 | 0 | 5,470 | 9.086 |
| Part axes | 2,048 | 14 | 49 | 0 | 16,218 | 31.130 |
| Stroke direction | 128 | 16 | 47 | 0 | 4,831 | 7.626 |
| Stroke direction | 2,048 | 20 | 43 | 0 | 8,212 | 14.563 |

45 boxes are nominally clear. Of these, 24 lack sufficient overlap after the inset and one is a plunge. The other 20 include one single pass, nine parallel pairs, nine diagonal pairs and a three-pass case. At 2,048 units, part-axis splitting missed six diagonal pairs. The 0.1 mm overlaps consumed all 2,048 calls. The 0.020001 mm overlaps hit depth 32 in 674–681 calls. Directional splitting resolved all nine diagonals in at most 465 units each. At 128 units it resolved seven.

The exact 0.020000 mm join remained unknown. An extra 1 nm of overlap sufficed on long strokes at the larger budget. All 18 webs stayed unknown. Checking the corners and centre independently would falsely clear 11 of them, including 1 nm webs in both orientations.

## Proof and work limit

The [developer probe](../../../crates/chipwise-dexel/examples/stock_union.rs) commits each stroke separately using `sweep_with_cutting_inset` on a 12 mm cube. Each must remove positive modeled volume without a collision. The baseline asks the final snapshot's `CuttingReplay::covers_hull` once, the native history test used by [generic cell evidence](../../../crates/chipwise-stockview/src/measure/cells.rs). Other cell evidence, stock votes and finish planning are outside this comparison.

Bisect a closed box at a shared representable midpoint. Prefer the direction with the most edges lacking a single witness, then the longest dimension. Both children must be proven empty on the same snapshot. Every accepted leaf needs one inset sweep covering its entire convex hull. A point miss, no interior split, depth 32 or exhausted budget leaves the region unknown. Corner probes can stop work but never certify a box.

The second search takes the cross product of tool axis and travel from the last committed move. If this normal is oblique, divide by its largest absolute component with sign and replace that coordinate by the resulting dot product. This shear preserves the other two coordinates. Bound the original box in these coordinates, then invert each child with the same stored coefficients. Outward rounding on each product and sum brackets both endpoints at each of four fixed transverse corners, so their hull encloses the exact inverse image. An inaccurate direction can waste work without authorizing clearance.

Each hull call costs one unit, including point, edge and original-box checks. The directed version charges one extra unit per query for looking up the last move and choosing a direction. It uses the part axes for axial or cardinal cases. There is no independent retry budget. Timing includes this choice and all transforms.

## Independent truth and challenges

A 1 mm radius flat tool cuts laterally along X with a Z axis, or along (0,4,3) with an X axis. The query lies inside the longitudinal and flute spans. Projecting onto Y or (4Z − 3Y)/5 reduces coverage to an interval union in integer half-nanometres. The nominal oracle uses the closed radius. For supported interiors the 0.01 mm inset on each side requires strictly more than 0.02 mm overlap. One half-nanometre per side is the smallest representable strict decrement in this matrix and exceeds the kernel's extra numerical guard here.

Seam offsets are 0, 0.125 and 0.157 mm. Signed overlaps in nm are −100000, −1000, −1, 0, 1, 19999, 20000, 20001, 100000 and 400000. The axial plunge cylinder encloses its small box but supplies no lateral cutting evidence.

Two further controls are separate from the 63-box timings.

- **Held-out branches.** A +Z stroke covers Y through 0.2 mm. From that same prefix a +Y stroke starts at 0.1 or 0.3 mm. At first trial the frozen part-axis search proved the overlap in 89 calls and declined the hidden web in 68. Both isolated finishing strokes stayed unknown, as did the prefix before and after branching. The directional trial made the same decisions with one extra unit each. Both branches fool a test that tries to distinguish them by corners and centre alone.
- **Asymmetric diagonal seam.** At 0.137311 mm offset and 0.071333 mm overlap, the directed search proved clearance in 135 units on 8 mm strokes. Part-axis splitting exhausted 2,048. Shortening travel to 2.84 mm still spans the query's 2.8 mm projection, but the sheared enclosure extends beyond the cut and fails after four units. Appending an unrelated diagonal stroke elsewhere to the long pair misdirects the search and exhausts 2,048 units. All versions declined the matching 713 nm web.

## Posted Bracket facing rows

**The interior is clear, but a whole-row air certificate is unavailable.** Replay the [archived facing strokes](../stock-bounds/bracket.json) in part coordinates, first +Z then +Y, with the same stock prefix and a Ø25 × 4 mm flat cutting envelope. Query each region **before** appending the row. The stock box is X [−60, 60], Y [−40, 40.8], Z [0, 25.8] mm. Each straight X stroke spans the entire stock. Clip its transverse radius to the blank and take the closed axial interval from the tip plane to the outer stock surface. Lateral bounds round outward.

| Posted line | Tip to stock surface, mm | Transverse interval, mm | Interior of row | Interior of entire face | Subsequent dexel removal, mm³ |
|---|---|---|---|---|---:|
| 36 | Z 25 to 25.8 | Y 19.15 to 40.8 | Unknown | Unknown | 980.440 |
| 38 | Z 25 to 25.8 | Y 31.65 to 40.8 | One hull | 111 calls | 0 |
| 59 | Y 40 to 40.8 | Z 0 to 18.727 | Unknown | Unknown | 680.065 |
| 64 | Y 40 to 40.8 | Z 0 to 6.227 | One hull | 23 calls | 0 |

Here the interior starts 0.011 mm above the tip in the axial direction and includes the outer stock surface. Each preceding stroke alone spans the last row's clipped strip. Extending that question across the entire blank face requires multiple sweeps. One hull declined both larger regions. Part-axis subdivision settled both within 128 calls. Direction selection on these cardinal strokes adds one unit. The penultimate rows still have nominally uncut strips beyond Y 31.65 and below Z 6.227 respectively. Dexel removal is a grid estimate, separate from these analytic extents.

All four complete footprints remained unknown even after moving the lower bound up by exactly 0.010 mm. The previous cuts share the same tip plane, and the 0.010 mm trial inset erodes each tip cap plus a numerical guard of about 0.000000105 mm. Subdivision cannot supply the missing evidence there. The nominal flat envelopes explain the redundant overlap geometrically. A quality report can say that replay detected no removal, but this experiment cannot authorize skipping a stroke or claim physical clearance. Only the twelve archived facing strokes were committed, using line numbers for ordering. Travel, actual timing and other tools are outside the question.

## Where the rule belongs

[Finishing columns](../../../crates/chipwise-stockview/src/clearance/sweep/columns.rs) already subdivide a padded cutter-frame footprint, enclosing travel and sharing cancellation and work limits across spans. General cell evidence has a different domain. A reusable bounded subdivision helper could live in stockview over `StockView::cutting_history_covers`, with callers providing conservative boxes, clipping and a common budget. The last motion here comes from the commit harness. A native direction hint derived privately inside `CuttingReplay` could avoid exposing history through the provider. Nesting an independent search budget inside every hull query would multiply existing finishing work. Measure actual missed queries and the cost of finding relevant directions before changing production.

## Reproduction

Run from the repository root. Drop each `--add` pair once that input is tracked. Omit the final argument to run only the synthetic trials.

```sh
python3 scripts/workstation.py --add crates/chipwise-dexel/examples/stock_union.rs \
  --add docs/research/stock-bounds/bracket.json -- \
  cargo run --locked --profile quick -p chipwise-dexel --example stock_union -- \
  docs/research/stock-bounds/bracket.json
```

NixOS verified revision `6257ec71acdeb76a1e13d51a9ba219af61bdacd5` throughout, including unrelated tracked quality-example edits.

- Initial 2,747-file manifest `9bd6c15292bc2dbb216b7e1045793ca90a037d5ccc6580bcecaf685b08b88b5a`. Initial baseline and part-axis medians over nine batches were 0.163, 9.073 and 31.168 µs. Decisions and call counts matched the final run.
- First crossed-axis run, 2,748 files, `adb34447e41f6bbc47721330426befd2d33d151d700ac022d9cd2e1eb008ef6f`.
- Directional run used for the timing table, 2,748 files, `b226b7f9876bd75c5f2764ba6964d079fe04e6ce8f3d9af618944f203add0e47`, including a draft of this note. Probe SHA-256 `7c1ed11dee71d1e070b51b41c94f1f89b5fa759157e1888a2a5eb93a78802017`.
- Bracket run, 2,749 files, `65c3230171012a4406332234cc346308502040ee9f76c5da443917d326f6e0b1`, including the preceding version of this note. Probe SHA-256 `7b84d42f611ff4d4e797f24666cbc73f68004cd82af2052913c797a6153ba938`. The 63-box decisions and work counts, crossed axes and asymmetric controls reproduced.

The timing table uses the median of ten batch means, rotating execution order and repeating all boxes eight times per batch. Timings exclude stock commits and index construction. This is a synthetic history query comparison on small indexes. It cannot establish planning latency, volume accuracy or physical machining clearance.
