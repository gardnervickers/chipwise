# S5 adaptive paths as planned (22L10, tracker Auto + link choice)

Pictures of the current adaptive planner output, drawn from the saved 22L10 whole-part run (tracker Auto, link choice on, flags as in `../run22L10/report.md`). Nothing was re-planned. Mold and Manifold use the 22L11 measurement re-run of the same configuration, which also saved the fallback handoff footprints and the evaluator residue replay. Bracket uses the 22L10 plan directly.

| Picture | Level |
| --- | --- |
| [bracket-l0.png](bracket-l0.png) | Bracket L0 |
| [bracket-l3.png](bracket-l3.png) | Bracket L3 |
| [mold-l11.png](mold-l11.png) | Mold L11 |
| [mold-l4.png](mold-l4.png) | Mold L4, a floor level that was empty before 22L10 (bore floor) |
| [manifold-l2.png](manifold-l2.png) | Manifold L2 |
| [manifold-l5.png](manifold-l5.png) | Manifold L5 |

How to read them:

- Cuts are coloured by the planner that produced them: blue for the level tracker, orange for a wavefront fallback region, purple for the default wall finisher. The planner does not tag each chord with its source. A cut is assigned to a fallback when its tool disk, shrunk by two raster cells, reaches stock that was still live when the tracker handed that region off. Cuts made before the handoff cannot overlap that stock. The split is approximate near the edges of handoff regions.
- Fed links and ramps are thin green lines. Rapids and lifts are thin dotted grey lines.
- Residue left after the level is shaded tan. Sliver cells are red, and each sliver is boxed.
- An X marks a tracker fallback event. Orange is a region switch, purple a wall finisher.
- Bracket has no saved residue replay for the tracker arm, so its pictures carry no residue or sliver overlay. Bracket whole-part residue is 38.2 mm² with 7 slivers (22L10).

Regenerate with `render_paths.py --plan <level-N-after.json> --section <target/s5/<sample>/level-N.json> [--residue <residue-data/level-N.json>] --title ... --out ...`, using Python with matplotlib and numpy.
