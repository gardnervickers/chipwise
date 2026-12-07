# L-pocket walkthrough

Open `L-pocket with island.step` in Chipwise. The 6 mm deep floor is a single planar face with an L-shaped boundary and a circular island. Its 80 mm X span has its midpoint at model X40. The setup used below puts that midpoint at G54 X47.

1. Open an Adaptive Wavefront operation with the 6 mm flat end mill. Pick the pocket floor under **Geometry → Cuts**. **Edge chains** shows a six-edge outer loop and a one-edge inner loop. The inner loop preserves the 16 mm diameter island. [Full-pocket workbench](01-pocket.png)
2. Expand **Stay inside → Setup XY limits**. Choose **Keep left half**. The inspector sets the maximum cutter-center X to 44 mm, one tool radius inside the pocket midpoint. These are fixed setup coordinates. Recheck them if the tool or geometry changes. [Half-pocket workbench](02-half-limit.png)

## Native motion readback

Both operation revisions reached `generated`. The measurements below use the native workbench toolpath segments, including cutting and lead moves below the original part top. Island clearance is the nearest distance from the cutter centerline to the island axis, less the 8 mm island radius and 3 mm tool radius. Rightmost swept X includes the tool radius.

| Scope | Engaged segments | Rightmost swept X in G54 | Minimum island clearance |
| --- | ---: | ---: | ---: |
| Full pocket | 25,327 | 86.634 mm | 0.331 mm |
| Left half | 18,193 | 46.938 mm | 0.342 mm |

The isolated job contained only this roughing operation, had workholding disabled, and reported incomplete overall job readiness. This walkthrough evaluates generated cutting motion. No machining or posting took place.
