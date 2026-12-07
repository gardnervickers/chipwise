# L-pocket walkthrough

Open `L-pocket with island.step` in Chipwise. The 6 mm deep floor is a single planar face with an L-shaped boundary and a circular island. Its 80 mm X span has its midpoint at model X40. The setup used below puts that midpoint at G54 X47.

1. Open an Adaptive Wavefront operation with the 6 mm flat end mill. Pick the pocket floor under **Geometry → Cuts**. Expand **Edge chains · 2 loops** to see a six-edge outer loop and a one-edge inner loop. The inner loop preserves the 16 mm diameter island. [Full-pocket workbench](01-pocket.png)
2. Expand **Stay inside → Setup XY limits**. Choose **Keep left half**. The inspector sets the maximum cutter-center X to 44 mm, one tool radius inside the pocket midpoint. These are fixed setup coordinates. Recheck them if the tool or geometry changes. [Half-pocket workbench](02-half-limit.png)

The screenshots replay an earlier native job, part mesh and toolpaths in the production workbench. Both use the top view with stock display off so the floor, island and toolpaths are visible together. The measurements below come from a fresh run on the final acceptance binary.

## Native motion readback

On final merged acceptance binary `90decb46`, both live operation revisions reached `generated`. The measurements use the native workbench toolpath segments, including cutting and lead moves below the original part top. Island clearance is the nearest distance from the cutter centerline to the island axis, less the 8 mm island radius and 3 mm tool radius. Rightmost swept X includes the tool radius.

| Scope | Engaged segments | Rightmost swept X in G54 | Minimum island clearance |
| --- | ---: | ---: | ---: |
| Full pocket | 25,273 | 86.634 mm | 0.337 mm |
| Left half | 18,193 | 46.938 mm | 0.342 mm |

Both paths reached Y63.634 mm and Z−6.800 mm in G54. The isolated job contained only this roughing operation, had workholding disabled, and reported incomplete overall job readiness. This walkthrough evaluates generated cutting motion. No machining or posting took place.

## Repeat the motion check

Run this command from the repository root against a local workbench. It opens the bundled STEP as a new job, plans the full floor, adds the half-width rectangle, saves each revision’s native toolpath, and checks the cutter against the circular island and the split.

```sh
python3 cam/design/issue-83/actual/check_motion.py --capture http://127.0.0.1:8837 /tmp/full-paths.json /tmp/half-paths.json
```

Omit `--capture` and the URL to check two previously saved toolpath readbacks. The measurements establish centerline reach and clearance from the island. Areas of residual stock require a separate stock simulation.
