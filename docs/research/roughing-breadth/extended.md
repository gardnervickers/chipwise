# How Fusion connects cuts

16 December 2026. The [planar results](extended.csv) cover 78 geometry variations and 162 parameter trials. There are 205 traces, 26 empty outcomes and 9 failures. The archive also holds 32 STEP-based 3D jobs. This study uses the planar runs only.

## Crossing a connector

Two chambers share a 9 mm long passage. The 6 mm cutter runs at 0.9 mm optimal load with a 0.6 mm minimum cutting radius. LR means travel from the left chamber into the right. Here the floor is at Z−2 mm and the lifted returns reach Z+5 mm.

| Width (mm) | Ramps | First crossing | Return | Center swept | Fusion seconds |
| ---: | ---: | --- | --- | ---: | ---: |
| 7 | 2 | LR, new ramp | — | 0% | 178.42 |
| 8 | 1 | RL, at depth | lifted | 100% | 172.48 |
| 10 | 1 | LR, at depth | lifted | 100% | 169.55 |
| 14 | 1 | LR, at depth | at depth | 100% | 171.51 |

The first traverse and the return have different requirements. At 8 and 10 mm the cutter got through while clearing material, then lifted to come back. On the more complex 10 mm fork and chamber (gallery100), both transfers included lifts despite full center coverage. Increasing minimum radius to 1.2 mm kept full center coverage and eliminated the first lift. At 2 mm only 20.91% of the center was swept. That last operation appears 110 seconds faster because it leaves work behind.

## What changed the decision?

* **Room to turn.** On another pair of chambers joined by a 6.4 mm neck, reducing minimum cutting radius from 0.6 to 0.15 mm changed coverage from 0 to 99.99% and ramps from two to one. Time rose from 207.06 to 219.70 seconds. Cutting runs rose from 72 to 339. Those are contiguous cutting labels, so a link or lead can split runs without a retract. Changing optimal load alone to 0.45, 1.5 or 2.4 mm never opened that neck. Neither did the tested stay-down changes.
* **Approach geometry.** Between circular islands a 6.8 mm gap gave 97.45% coverage across the central 2 mm band. A straight 7 mm passage was missed. At a stock edge a 0.05 mm web changed an outside approach into a helix even though the middle was still swept almost completely.
* **Space to start.** The isolated slot series generated no path through 9 mm width. The 10 mm slot succeeded. On a separate 8 mm slot, a smaller helix (2.5 mm diameter, 1 mm minimum) enabled entry and produced 147 cutting runs in 118.48 seconds.

For Chipwise, test entry space, cutting continuation and return travel independently. Diameter plus twice the minimum turn radius is a plausible estimate for a round turn in a straight channel. It cannot predict the curved island result or whether the return stays down. Compare time and fragmentation at equal coverage. The traces reveal motion, not Fusion's internal strategy selection.

## Feeds in the traces

The capture explicitly set cutting and leads to 600 mm/min and no-engagement travel to 1,200 mm/min. All 205 planar and 32 three-dimensional traces include both cutting at 600 and links at 1,200. The 14 mm connector has 482.08 mm of links across the operation. Both rates occur at floor depth across the passage. The 8 mm connector also has a rapid crossing above the floor. These are programmed feeds, independent of actual controller acceleration.

The 2× ratio was chosen for measurement. [Autodesk’s published expression](https://www.autodesk.com/support/technical/article/caas/sfdcarticles/sfdcarticles/CAM-Expression-Variables-in-Fusion-360.html) takes the maximum of cutting, entry and exit feeds for no-engagement travel. Chipwise Adaptive uses its common cutting and lead rate for these links.

## Reproduction

Use Fusion-extended.zip with SHA-256 `d2bb6040539d9df582e9209386f0ff6eca0f16e7d85a3408b8214c4513a4acd7`. From this folder with Shapely 2.2.0 installed, run

```sh
python extended.py "$archive" /tmp/extended.csv
diff extended.csv /tmp/extended.csv
python extended_view.py "$archive" /tmp/transitions.html
```

The reader verifies each uncompressed trace against its recorded hash. An inter-room interval starts at the last cutting sample at least one tool radius inside one chamber and ends at the first such sample in the other. Labels report a ramp first, then a rise above the floor, rapid, link or cutting and leads. A lift can happen anywhere in that interval. Coverage uses the union of cutter disks swept by coplanar non-link, non-rapid segments, excluding a tool radius at each end of a straight connector. It estimates floor area only. The viewer synchronizes by fraction of XY travel. Times are Fusion estimates for the entire operation.
