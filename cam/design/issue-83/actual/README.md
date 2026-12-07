# L-pocket walkthrough

Open `L-pocket with island.step` in Chipwise. The 6 mm deep floor is a single planar face with an L-shaped boundary and a circular island. Its 80 mm X span has its midpoint at model X40. The setup used below puts that midpoint at G54 X47.

1. Open an Adaptive Wavefront operation with the 6 mm flat end mill. Pick the pocket floor under **Geometry → Cuts**. Expand **Edge chains · 2 loops** to see a six-edge outer loop and a one-edge inner loop. The inner loop preserves the 16 mm diameter island.
2. To reproduce the limited cut, the capture command below sets the operation’s containment rectangle to G54 X7–44 and Y7–67 mm through the API. X44 is one tool radius inside the pocket midpoint at X47. In the workbench, expand **Stay inside → Setup XY limits** to inspect or edit the saved bounds, or use the × on the box to clear them. Recheck these fixed coordinates if the tool or geometry changes.

The archived screenshots show an earlier picker design. They illustrate the generated motion with stock display off, and the current workbench controls are described above. [Historical full-pocket view](01-pocket.png) · [Historical half-pocket view](02-half-limit.png)

## Native motion readback

On the recorded acceptance binary `90decb46`, both live operation revisions reached `generated`. The measurements use the native workbench toolpath segments, including cutting and lead moves below the original part top. Island clearance is the nearest distance from the cutter centerline to the island axis, less the 8 mm island radius and 3 mm tool radius. Rightmost swept X includes the tool radius.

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
