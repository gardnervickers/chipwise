# WP-21b brief: G41/G42 wear compensation for contours

Read `cam/design/multiaxis/codex-wp21.md` (the contour strategy, its
"Wear" upstream gap and the status sections), plan sections 5.11 (post) and
the T1 row "Tool wear and cutter radius compensation (G41 and G42) on 2D
contours", `crates/chipwise-post/README.md`, and the LinuxCNC decoder under
`crates/chipwise-gcode/src/linuxcnc`. This brief narrows them.

## Goal

A contour operation can choose `compensation: wear`. The canonical path stays
at the nominal tool-centre (computer-compensated) position, and the posted
LinuxCNC program turns on controller compensation so the operator can trim
the wall size with a wear offset in the tool table. With a zero wear offset
the machine path is identical to computer compensation. This is the usual
"wear" mode in Fusion and Mastercam.

## Semantics (state these in the post README)

- In wear mode the program still carries the nominal centre path. The
  controller adds only the radius *difference* stored in the tool table's
  diameter/wear for that tool. G41 when the material is on the right of
  travel (climb on an outside profile), G42 when it is on the left, matching
  the contour's direction and side. State which register the post uses:
  LinuxCNC applies D (the tool diameter entry) with G41/G42, so the program
  must say G41 / G42 with `D<tool>` and the operator sets the tool table
  diameter to the *wear delta* doubled, or use LinuxCNC's G41.1/G42.1 with
  an explicit diameter. Pick the form that keeps a zero entry
  meaning "no change", document it, and make the setup sheet say exactly
  what the operator must enter.
- LinuxCNC constraints: compensation is only in the active plane (G17 XY),
  cannot be on while rotary axes move or TCP (G43.4) is active, needs a
  linear entry move at least as long as the compensation radius change before
  the first contour move and a linear exit with G40, and refuses arcs whose
  radius is smaller than the compensation on concave corners. The post must
  enforce these: emit compensation only on fixed-axis spans whose tool axis
  is the work Z (3-axis, or an indexed orientation once WP-30 provides a
  rotated work frame; otherwise refuse with a typed error naming the span),
  turn it on during the lead-in's linear segment and off (G40) during the
  lead-out's linear segment, and never across a link, retract or reposition.

## Design

1. **Intent in the canonical toolpath.** Add the smallest model element
   that carries "controller compensation on, side, for this interval of
   cutting moves" in `chipwise-toolpath` (for example a
   `MachineEvent::Compensation { side: Left | Right | Off }` placed around
   the cutting moves, or a span attribute; choose what validates most
   simply). Validation: compensation must be off before any non-cutting
   link, retract, reposition, tool change or program end; on/off only at
   linear moves with a fixed axis.
2. **Contour.** In `Compensation::Wear`, the strategy produces the same
   nominal geometry as `Computer` and marks each profile ring's interval with
   the side. The lead-in must have a linear segment long enough for LinuxCNC's
   entry move (lead style "arc with line" or "line"); if the authored lead
   cannot give one, refuse with a clear message. Roughing rings from pass 3
   stay computer-compensated; only finishing passes (and the spring pass)
   carry wear compensation.
3. **Post.** `chipwise-post` emits G41/G42 (with the chosen D/diameter form)
   and G40 at the marked points in the LinuxCNC and generic ISO dialects;
   refuse in a dialect that does not support it. Keep everything else byte-
   identical for paths without compensation.
4. **Decoder and simulator.** `chipwise-gcode`'s LinuxCNC decoder must
   understand G41/G42/G40 with a wear value supplied by the verifier (default
   zero) so posted replay checks the program. With zero wear the decoded path
   must equal the canonical one within tolerance. Implement the offset of
   lines and arcs with the LinuxCNC entry and exit rules (do not attempt the
   full LinuxCNC corner algorithm beyond what the contour produces: tangent
   arcs and convex corners as arcs, which a cavalier offset gives; refuse
   concave corners smaller than the radius delta).
5. **App.** The contour adapter maps `compensation: wear` (no longer
   refused). The setup sheet lists, per compensated tool, the register and
   what to enter. Readiness shows a note on the operation that it uses
   controller compensation.

## Tests

- Toolpath validation: compensation left on across a link fails; on/off on
  an arc fails.
- Contour coupon (mixed boss: lines plus convex and concave arcs, outside and
  inside) in wear mode: posted program contains G41 or G42 and G40 at the
  right lines, decoded replay with zero wear equals the computer-compensated
  replay (wall position within tolerance), with +0.05 mm wear the replayed
  wall moves 0.05 mm in the right direction on every wall, for both climb and
  conventional and both sides.
- Refusals: wear on a tilted (TCP) contour, a lead-in with no linear segment,
  a concave arc smaller than the stated maximum wear.
- App: a bracket job with the profile set to wear compensation plans, posts,
  replays and produces a setup sheet with the register note. Plan time stays
  under the 250 ms gate.
- Mutations: swap G41/G42 (wall moves the wrong way and fails), drop G40
  (validation or decoder fails).

## Process

Branch `wp21-wear` in this worktree, which already has the contour work and
pass 3 on top of main. Commit with `robo-git commit` in reviewable steps.
Run focused tests and `nix develop /home/gvickers/src/github.com/gardnervickers/chipwise -c
scripts/check.sh --fast` with `CARGO_BUILD_JOBS=8` and
`CARGO_TARGET_DIR=$PWD/target`. Do not run the full suite and do not push.
Other threads are editing camcore and the surface strategies; keep changes
outside toolpath, post, gcode, the contour and its app adapter small. Finish
with a `## Status` section in this brief (what passes, numbers, refusals,
open gaps).

## Status

The canonical path keeps the nominal tool-centre geometry and carries wear
transitions on checked linear leads. The LinuxCNC and generic ISO posts emit
`G41/G42 D<tool>` and `G40` on those leads. The setup sheet uses the posted
tool number and tells the operator to enter twice the signed radial correction
in the tool-table diameter field. Zero preserves the nominal path. The post
supports up to ±0.100 mm of radial wear and checks the rounded XY leads against
the 0.100 mm entry and 0.200 mm exit bounds. Workbench wear operations default
to 2 mm line leads when the job leaves the lead types and sizes unspecified.

For stock-aware contours, pass-3 roughing rings retain computer compensation.
The profile cuts and spring pass carry wear on the finished wall.

The bracket planned, posted and replayed through the app and produced a setup
sheet with the D register and diameter instructions. The `ci` profile used
eight Rayon threads. Warm planning regenerated the contour three times with
target recognition cached.

| Bracket measure | Result |
| --- | ---: |
| Cold plan | 127.904 ms |
| Warm median | 69.763 ms against the 250 ms gate |
| Maximum wall and floor error | 0.13444 mm and 0 mm against the 1.1 mm replay gate |
| Maximum radial engagement and full-width depth | 0.79772 mm and 0 mm |
| Gouge, collisions and rapids through stock | 0 |

The mixed coupon exercised inside and outside walls, climb and conventional
directions, and line and arc-with-line leads. All eight wear plans took
0.744–2.004 ms. At zero wear, the decoded endpoints and arcs matched
computer compensation exactly. At +0.050 mm radial wear, every straight,
convex and concave wall probe moved 0.050 mm away from the material within
0.0003 mm. Swapping G41 and G42 moved the probes 0.050 mm toward the
material within the same tolerance and failed post readback. Removing G40
failed decoding.

Canonical validation refused wear across a link and transitions on arcs.
The linker refused missing, arc-only and short entry leads. The post
refused TCP wear, insufficient rounded entry or exit travel, arcs that
could collapse at the signed wear limit, and dialects without wear
support.

`scripts/check.sh --fast` passed with 1,076 Rust tests and 2,072 Python tests.
The CAM acceptance diff reported zero failing changes.

Open gaps include rotated indexed work frames (WP-30), LinuxCNC corner
lookahead beyond the local profile joins, and live controller and machining
validation.
