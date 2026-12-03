# S5 run 25 · closed wavefront regions

Run 25 starts from the `11cfb587` merge. The stock-band changes, wall-contour cleanup and split wall laps are present in all run 25 measurements. The chart builds the scheduled arrival replay from the world section and cleans the mapped wall before constructing the planning field. The evaluator independently recognizes the same cleaned wall while replaying the original section.

The merge restored all eight historical d patches and caused scheduled wall omissions. The box's split-lap recovery accepted locally checked geometry whose arrival or loaded prefix failed on the chronological stock. The shared wedge hook applies the scheduled check to enclosed recovery before the pass can commit. Rounded peels retry mixed wall and arc chords just inside the declared band, and a successful peel can continue along its incident straight wall.

See the frozen run 24 baseline and the box's run 19d and 19e evidence. [Run 24](../run24-mac/closed.md) · [Run 19d](../run19d/diagnosis.md) · [Run 19e](../run19e/report.md)

## Run 19d patch audit

The four-neighbor R/64 reach replay reproduced the run 19d masks and intersected them with each subsequent residue raster. “Gone” means the largest connected remnant inside that historical mask is below the original 1 mm² reporting threshold. Isolated cells and thin strips remain in the total residue.

| Patch and reported centroid, mm | Run 19d area, mm² | Largest remnant run 24 → merge → run 25, mm² | Run 25 |
| --- | ---: | ---: | --- |
| D.1 southwest (14.26, 12.20) | 4.131 | 0.009 → 2.707 → 0.009 | gone |
| D.2 southeast (58.13, 12.46) | 2.900 | 0.018 → 1.696 → 0.018 | gone |
| D.3 northeast (57.64, 36.06) | 2.804 | 0.009 → 1.661 → 0.009 | gone |
| D.4 northwest (14.01, 35.69) | 1.986 | 0.018 → 1.670 → 0.018 | gone |
| M.1 northeast and east flank (−13.55, 33.15) | 7.198 | 0.009 → 5.994 → 0.009 | gone |
| M.2 southwest (−57.91, 12.32) | 3.964 | 0.009 → 1.679 → 0.009 | gone |
| M.3 southeast (−13.87, 12.46) | 2.892 | 0.018 → 1.696 → 0.018 | gone |
| M.4 northwest (−57.96, 35.75) | 1.951 | 0.018 → 1.635 → 0.018 | gone |

The rounded restart addresses the mixed wall-to-arc rejection under the new band. The straight extension uses the already-cleared arrival and the outgoing heading of the peel, stopping before the next corner or at the first refusal. It resolved the mirror's east flank and the wall-minus strips.
