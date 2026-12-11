# 4th axis: one angle per toolpath, picked by the user, and tool-agnostic rotary finishing

Dec 11, 2026. A plan for another agent to pick up; nothing here is built. Written against main `7750413a`; check file references before acting.

## Direction (Gardner, Dec 10 and 11)

- No rotary roughing. Roughing on the 4th axis is done by indexing: ordinary toolpaths at locked angles. The around-the-axis design is parked; its record is the Claude Doc "Rotary roughing around the axis: design" (https://claude.ai/artifact/1oH4ncu1J1UGEH2jzPn8Sc).
- "Design rotary finishing to be really flexible and not assume any one kind of tool. We should make the most of whatever tool geometry we have."
- Angle choice belongs to the user at first, on every toolpath. An automatic helper can come later. "Automated toolpath selection and configuration has gotten us into trouble in the past."
- "Aim to have a better adaptive toolpath than Fusion, especially when it comes to doing so in an indexed manner."

Revised the same day after Gardner read the first version (Dec 11, 03:40Z):

- **One angle per toolpath.** No toolpath that cuts from several angles. Four sides are four toolpaths.
- **The angle picker is a visual control**, "really intuitive and visual", with typing any angle as the fallback.
- **No suggested angles.** "We should remove all of that crap and save it for last."
- Rotary finish defaults to rows around the axis, with lines along it as the other choice.
- On rotary finishing for any tool: good, but "think through if it'll cause a lot of frustration if users pick the wrong tool".

Three workstreams follow. They are independent enough to hand to three agents. A is the rotary thread's, B is the "Indexed any toolpath" thread's (branch `claude/project-thread-mm1gge`, on hold) with the workbench owner, C is the adaptive owner's.

## Baselines to beat (main 7750413a, PM728 profile, aluminium)

| Case | Today |
| --- | --- |
| Rotary finish, cam lobe, full turn, bm3 | ready; 34 min; plan 2.9 s; verify 17 s |
| Rotary finish, shaft, full turn, bm3 | ready; 59 min; plan 3.4 s; verify 16 s |
| Rotary finish, bearing block outer faces, bm3 | ready; 72 min |
| Rotary finish, bearing block, all 16 faces | blocked, 444 findings; plan 149 s |
| Rotary finish with em6 (flat) | refused: "unsuitable for rotary_finish" (`chipwise-cam/src/job.rs`, `tool_kind`) |
| 3+2 Roughing, 0/90/180/270, cam lobe Ø26 bar, em6 | blocked by 13 link collisions; 34 min |
| 3+2 Roughing, shaft Ø28 bar, em6 | blocked by 8 link collisions; 32.5 min |
| 3+2 Roughing, bearing block Ø46 bar, em8 | ready; 18.3 min; plan 27.7 s |

### Fusion, four 3D Adaptive sides (Gardner's Mac, Dec 11)

Run as the recipe below says: STEP imported as is (parts lie along X, centred on the axis), fixed-cylinder stock along X at the bar diameter and the part's length, four 3D Adaptive operations with Tool Orientation Z = +Z, −Y, −Z, +Y (A0, A90, A180, A270) and X along the bar, bottom height at the rotary axis on every side (stock top − radius), 0.3 mm stock to leave, rest machining from previous operations (Fusion's default for 3D Adaptive), climb. Tools are Fusion's sample "6mm Flat Endmill" and "8mm Flat Endmill" (3 flutes, 20 mm flute) with their "Aluminum - Roughing" preset. Times come from `CAM.getMachiningTime` at 5000 mm/min rapid with no tool change. They agree with the simulator's own Statistics (lobe 2:03, 9.23 m).

| Part | Fusion defaults | Fusion at Chipwise's engagement | Chipwise today |
| --- | --- | --- | --- |
| Lobe, Ø26, em6 | 2.1 min; cut 4.55 m, rapid 4.68 m | 40.7 min; cut 35.7 m, rapid 27.9 m | 34 min (blocked) |
| Shaft, Ø28, em6 | 3.6 min; cut 8.05 m, rapid 7.64 m | 35.9 min; cut 31.3 m, rapid 30.9 m | 32.5 min (blocked) |
| Bearing block, Ø46, em8 | 2.6 min; cut 7.67 m, rapid 5.63 m | not run | 18.3 min |

Thickest stock left, Fusion defaults, read in the simulator at the end of the four sides. The method was Comparison colouring, stepping Leftover Stock (±0.2 mm tolerance) until no green or blue was left, from two views:
- Lobe: about 1.7 mm, in the corners where the flanges meet the journal. Everywhere else it is under 1.1 mm. The round faces carry visible stairs from the 15 mm levels.
- Shaft: about 2 mm in a strip along one side, and about 1.7 mm on the two flats. A small hole the 6 mm tool cannot enter keeps about 2.5 mm.
- Bearing block: the round outer faces keep about 5 mm, which is the whole Ø46-over-Ø36 allowance, so they were never cut. The cross bore along Y (the A90/A270 direction) is left with more than 10 mm. Everything else is about 1.5 mm or less.

Against this plan's rule of nothing thicker than the stepdown (2.1 mm on em6): the lobe passes, the shaft is at the limit (2.5 mm in the small hole), and the block fails. All three leave far more than the 0.3 mm stock to leave that was asked for.

"Fusion defaults" is what a user gets by picking the tool and its aluminium preset: stepdown min(0.75 × flute, 2.5 × D) = 15 mm on both tools, optimal load 0.4 × D (2.4 mm; 3.2 mm on em8), 2388 mm/min at 12000 rpm on em6 and 3177 mm/min on em8. "Chipwise's engagement" sets only stepdown 2.1 mm, optimal load 0.47 mm and 897 mm/min, the calculator's values for em6 on the PM728 quoted above. The em8 values were not at hand on the Mac, so the block has no matched run.

Per side, defaults (cut length, m): lobe 1.46 / 1.30 / 1.11 / 0.68; shaft 1.90 / 2.49 / 1.63 / 2.03; block 2.91 / 2.12 / 0.99 / 1.65. Matched engagement: lobe 15.2 / 10.5 / 7.5 / 2.5; shaft 14.0 / 7.9 / 8.7 / 0.67.

Rest machining between sides. With rest machining turned off (each side starts from the full bar, silhouette containment), the defaults cut 4.74 m on the lobe, 8.63 m on the shaft and 7.55 m on the block. So at Fusion's 15 mm stepdown, rest machining saves 4 % and 7 % of cut length on the lobe and shaft, and costs 2 % on the block: the later sides retrace most of what the earlier ones cleared. At 2.1 mm steps it works better: the fourth side cuts 2.5 m of 35.7 on the lobe and 0.67 m of 31.3 on the shaft. On the shaft, A180 still cuts more than A90 (8.7 m against 7.9). Fusion's simulator does not report air cutting, so that stays unmeasured. The ON/OFF difference above is the best proxy. Plan time in Fusion: 6 to 9 s per part at defaults, 14 to 20 s at matched engagement.

What this says for C:
- At the same engagement, Chipwise's current plans (34 and 32.5 min) are already shorter than Fusion's (40.7 and 35.9 min). Chipwise's plans are blocked by link collisions, though, and Fusion's are not. C1 is still the first job.
- Fusion's 15 to 17 times shorter default times come from its engagement (15 mm deep at 2.4 mm wide, against 2.1 mm deep at 0.47 mm wide) and feed, not from a better path. That gap belongs to the calculator and the machine, not to Adaptive.
- Fusion's defaults also leave work behind: 1.7 to 2 mm on the lobe and shaft, the round faces of the block uncut, and its cross bore solid. A Chipwise plan that is close in time but leaves no slivers or uncut regions is already better.
- The fair target for C2 to C4 is the matched column: lobe under 35.7 m of cut and 40.7 min, shaft under 31.3 m and 35.9 min, with rest material carried between sides. Fusion's rest machining only pays off at small stepdowns, so this is where Chipwise can be clearly better.

Harness: `~/src/github.com/gardnervickers/chipwise-wt/rotaround/runs` (`run.sh`, `run2.sh`, `run3.sh`; see the README one level up). Sample face ids are listed in the memory note `rotary-finishing-gaps`.

Why 3+2 on the lobe takes 30 min (measured by the indexing thread): 23.7 m of cut at 897 mm/min plus 24 m of links. The calculator gives stepdown 2.1 mm and stepover 0.47 mm, and A0 alone runs 7 levels down to the axis. Effective removal is about 340 mm³/min against about 885 nominal, so half the cut length is light engagement over the round.

## A. Rotary finishing that makes the most of any tool

### Principle

The pattern never asks what kind of tool it has. It asks the cutter's profile two questions:

1. **Reach.** Where can this profile sit, at this angle and axial position, without cutting into the part? That is a drop of the real profile (`chipwise_contact::Locator` already takes any `CutterShape`).
2. **Cusp.** If two neighbouring rows are a step s apart here, how much does this profile leave standing between them?

Rows are then placed as far apart as the cusp limit allows at each place. A flat end mill on a round surface gets steps near its own width. A ball mill gets the small steps it needs. A bull mill sits between. Nothing in the layout names a tool kind.

### What exists

- `crates/chipwise-ops-rotary/src/finish.rs`: `RotaryFinish` (rings, sector arcs with run-off), `HelicalFinish` (one seamless turn), `FinishStyle::{Rings, Helix, Axial}`, `Stepover::{Cusp, Distance}`. The pattern lays guides on a cylinder chart and the contact engine drops the real cutter.
- `crates/chipwise-cam/src/engine/rotary_finish.rs`: the planner. It always asks for `Rings` (or the helix on a full turn), `Stepover::Distance`, and `LineDirection::Zigzag`. `PickedBand` measures the picked faces and drops those that do not run around the axis.
- Tool gate: `tool_kind` in `chipwise-cam/src/job.rs` refuses every tool but a surface mill for `rotary_finish` (since #231).
- Prototype of the reach map: `chipwise-wt/rotaround/proto/reach.py` (`reach_map`, flat tool only).

### Design

**Reach map.** h(θ, x): the lowest the profile's tip can sit, per angle and axial position, from fixed-axis drop lines along the bar (the way `RotaryLevels` in `rough.rs` locates strokes; cheap and parallel). One map per tool, built from the whole assembly: cutter profile, shank and holder each lifted by its height above the tip.

**Reachable faces.** A face is finished by this op only where the profile's contact on the map lies on that face. Faces with no such contact (slot walls parallel to the axis, floors on the axis, bores) are listed once, in one note, as faces for an indexed finish. The op never emits a piece it cannot enter. Correctness still rests on the pipeline's pose clearance check; the map only decides what to attempt.

**Cusp from the profile, numerically.** For a candidate step s at a place on the map, put the profile at the two row positions it would take (each at its own reach) and measure the highest point of the part-side gap between their two swept bottoms. That is the cusp. It needs only the profile's radius-versus-height function and the map, so it covers flat, ball, bull, tapered and form tools with one routine. The next row goes at the largest s whose cusp is within the limit (bisection), capped by a largest step and floored by a smallest.

- Correctness requirement: none beyond the clearance check. A wrong cusp estimate leaves a rougher surface, not a gouge.
- Quality requirement: the measured scallop after simulation is within the limit plus the stock grid's resolution. That is the acceptance test.

**Two layouts, chosen by the user.** Rows around the axis (rings, or one helix on a full turn) and lines along the axis with A locked. The cusp routine works for both, and the op shows the estimated time of each so the user can choose. The default stays rows around. The op does not switch layout on its own.

**One-way cutting.** Sector arcs and axial lines cut one way (climb) with a lifted return, or both ways as a setting. Today's zigzag makes half of every sector conventional.

**Contact offset.** One setting moves the tool sideways off the axis line, so the contact sits where the user wants on the profile: off the dead centre of a ball, or on the outer teeth of a flat mill. It changes the reach map (a map for the shifted tool) and the cusp, nothing else. Fusion calls it Tool Offset, Creo TOOL_AXIS_OFFSET, the turn-milling literature eccentricity.

**Walls, later.** Shoulders and groove walls square to the axis need the tool's flank at cylinder levels (Fusion's Rotary Contour). Build only when a part needs it; indexed contours already reach most shoulders.

### When the user picks the wrong tool

Accepting every tool moves a failure from "refused" to "planned but poor". That is only better if the user can see it is poor and why, before they cut. The ways a tool can be wrong, and what the op does about each:

| Wrong how | What happens | What the user sees |
| --- | --- | --- |
| Too small or too pointed for the surface (a 3 mm ball on a Ø24 round) | Correct part, hundreds of rows, an hour of machining | Rows, time and step on the toolpath before planning finishes, with the cause in words: "0.36 mm steps: the ball's tip sets the ridge" |
| Too large for a concave corner or a narrow groove | The corner or groove keeps stock | The unreached area drawn on the part and named once ("groove floor: tool is wider than the groove"); the rest is finished |
| Flat tool across a steep or sharply curved surface | Steps collapse to the smallest allowed | The same readout, and the share of rows at the smallest step |
| Holder or shank too short to reach down | The deep part is unreached | Unreached area, with "holder would hit" as the reason |
| Tool that cannot cut where it must (a flat mill's centre plunging) | Entry refused for that region only | One note; other regions finish |

Design rules that follow:

1. **Never refuse by tool kind.** Refuse only what cannot be entered or would collide, region by region.
2. **Always show the cost before the wait.** Row count, total row length and machining time come from the reach map and the cusp routine alone, in milliseconds, before any toolpath is laid out. Show them as soon as the tool is chosen.
3. **Say why, in one line, from the numbers**: what sets the step here (tip radius, corner radius, flat width, surface curvature) and how much of the area is unreached.
4. **Compare, do not choose.** In the tool picker, show the same three numbers (reach, rows, time) for each tool in the library that could run this op. The user sees that the 6 mm flat takes 6 minutes and the 3 mm ball 59, and picks. The app does not switch tools. This is information, not automation, and it is cheap because the estimate needs no planning.
5. **Bound the damage of a bad pick.** A largest row count and a plan-time budget: past them the op stops with the estimate and the reason, not a spinner. A smallest step keeps a hopeless tool from planning forever.
6. **Ready means the surface is within the ridge limit where reached**, judged from the stock on the faces (the #258 measure). An unreached area is reported as left, never as finished.

Open risk: the estimate and the real plan must agree, or the readout becomes one more thing to distrust. Acceptance for the readout is that estimated time is within 15% of planned time on the coupons and the three samples.

### Pieces, in order

| Piece | What | Files | Done when |
| --- | --- | --- | --- |
| A0 | Coupons and baselines first: eccentric round, journal step, shoulder, slotted bar. Record today's result on each (some will fail by design). | `chipwise-ops-rotary` tests, `chipwise-gate` coupons | Tests exist and their current results are written down |
| A1 | Reach map and reachable-face filter in the planner | `engine/rotary_finish.rs`, new `chipwise-ops-rotary/src/reach.rs` | Bearing block, all faces: plans in under 10 s, zero collision findings, one note naming the unreached faces |
| A2 | Profile-driven cusp and row placement; lift the tool gate for flat and bull mills | `finish.rs` (`Stepover::Cusp` path), `job.rs` `tool_kind` | Shaft full turn with em6: ready; scallop within the limit; machining time at most a quarter of the bm3 time (59 min) |
| A2b | Cost and reach readout from the map (rows, time, unreached area, what sets the step), on the op and per tool in the tool picker | planner, server op summary, workbench tool picker | Estimate within 15% of planned time; a 3 mm ball on the shaft shows its hour before planning; no tool is switched automatically |
| A3 | Lines along the axis as a user layout; one-way cutting | `engine/rotary_finish.rs`, spec setting | A flat on a bar finished by lines with A locked; no conventional cutting unless asked |
| A4 | Contact offset setting | `finish.rs`, planner, spec | Ball mill finish whose contact never includes the tool's centre |
| A5 | Wall passes at cylinder levels | new pattern | Only if asked for |

A0 results (Dec 11, main `e90d5ba2`, #318). Coupons `rot-eccentric`, `rot-journal-step`, `rot-groove` and `rot-slot` in `cam/fixtures/coupons`; `crates/chipwise-cam/tests/rotary_finish_coupons.rs` picks every face for a full turn. With bm3 all four plan in 1 to 2 s and leave out only the faces across the axis; the slot's walls along the axis are kept, though no radial tool reaches them. em6 is refused by kind on all four. On the shaft's outside face (24.4 mm bar), bm3 is ready at 58.0 min (verify 31 s). With the gate lifted, em6 plans in 120 to 134 s on the shaft and 44 s on the eccentric coupon, against 1 to 3.4 s for the ball: `Locator::sample_guide` never certifies a flat bottom while the axis turns, so every ring is subdivided to the 1 µm minimum step (one ring: 18,433 samples flat, 2,537 bull, 385 ball). Rows placed from the reach map (fixed-axis drops) avoid that path. Estimated em6 time on the shaft: about 3 min at 4.5 mm rings, 12 min at the calculator's 0.72 mm, against 58 min.

Dependencies: verification of turning moves is slow (15 to 17 s; #236, the verification owner's). It does not block A1 to A4 but limits how good they feel.

Unknowns to settle in A2 before committing to numbers: the "at most a quarter" target is an estimate from the turn-milling model (no cusp up to a step of about 2·√(R² − e²) for tool radius R and offset e); measure it on the shaft first. The turbine blade cannot be loaded yet (the STEP reader rejects the rotated file: "requires exactly one global 3D context, found 2"); fix that so the hardest sample can be run.

## B. One angle per toolpath, picked with a visual control

### Principle

Every toolpath runs at one locked angle that the user sets. A part roughed from four sides has four roughing toolpaths. Nothing chooses, suggests or adds an angle.

### What exists

- `Operation.orientation` on every op: setup axis, rotary angles, or a tool axis picked from a face or edge that stays linked (`chipwise_ops_rotary::indexed::Orientation`, `chipwise_cam::tool_axis::relink`, endpoint `ops/{op}/axis-preview`, which reports travel limits and the A value without editing).
- Stock is carried between toolpaths whatever their angle, so a later side cuts only what earlier ones left.
- `ops/{op}/duplicate` copies a toolpath.
- The workbench has a "Tool orientation" block in the Geometry step with From selection.

### The angle control

A dial in the 3D view, not a form field.

- **A ring around the rotary axis**, drawn at the part, with a handle on it. The handle carries the tool: a silhouette of the cutter and holder coming in from that side. Dragging the handle around the ring sets the angle.
- **Snapping.** The handle snaps to 0, 90, 180 and 270, and to any direction that squarely faces a flat on the part; the face lights up when it snaps. Holding a modifier turns snapping off.
- **Click a face** to point the tool at it (today's From selection), and the handle jumps there.
- **Typing.** The angle shows as a number beside the handle and in the panel. Any value can be typed. Arrow keys step 1°, with shift 15°.
- **Live feedback while dragging**: the cutter and holder at the new side, a red ring segment where the machine cannot go (from the axis preview), and the A value. Planning waits until the handle is released.
- **Two views of the same thing**: the tool moves around a still part (default, how people think about the part), or the part turns under a vertical tool (how the machine looks). One toggle.
- **On the toolpath list** each row carries its angle as a chip ("A90"), so four sides read as four rows at a glance.
- **"Duplicate at angle"** on any toolpath: copy it and open the dial on the copy. This is the whole workflow for doing another side.
- Machines with two rotaries keep face and edge picks, and later get a second ring.

### Remove

Everything that picks or suggests angles, and the multi-angle toolpath. Saved jobs may break; the standing project rule is no migrations and no shims.

- The `orientations` setting on roughing, list and `"auto"`: `chipwise-cam/src/visits.rs`, `visits/auto.rs`, the "Angles" setting, and the visit mapping in job_policy, the server's geometry, simulation, diagnostics and oracle code, and the `chipwise` crate's program, output and verify modules.
- Suggested and split indexes: routes `setups/suggest-indexes` and `ops/{op}/split-indexes`, `chipwise-cam-server/src/auto_index.rs`, `chipwise-cam/src/auto_index.rs`, `chipwise-ops-rotary/src/auto_index.rs`, and the workbench's "index-setup" entry.
- Angles in default plans: the automatic indexed flats and holes for rotary bars in `chipwise-cam/src/rotary_plan.rs`. After this a rotary bar opens with its A0 toolpaths only, and the user adds sides.

Keep `index_move` and the heights between orientations: they are how any two toolpaths at different angles are joined.

### Pieces, in order

| Piece | What | Done when |
| --- | --- | --- |
| B0 ([#304](https://github.com/gardnervickers/chipwise/issues/304)) | Audit: which toolpath kinds plan at an arbitrary angle today, and which refuse or misbehave | A table of kinds by result on one indexed coupon each |
| B1 ([#305](https://github.com/gardnervickers/chipwise/issues/305)) | Removal, as listed above | No code path sets or proposes an angle; the samples still open; goldens re-blessed by the lane |
| B2 ([#306](https://github.com/gardnervickers/chipwise/issues/306)) | The dial: ring, handle, snapping, typing, live preview, angle chip | A user sets A90 on a roughing toolpath by dragging, and A37.5 by typing, on the bearing block |
| B3 ([#307](https://github.com/gardnervickers/chipwise/issues/307)) | "Duplicate at angle" | Four sides of the bearing block made from one toolpath in three duplications |
| B4 ([#308](https://github.com/gardnervickers/chipwise/issues/308)) | Fix the kinds B0 found broken at an angle | Every kind in the picker plans at A90 on a coupon, or refuses with a stated reason |
| last | Any helper that proposes angles | Only when Gardner asks |

Owner: the "Indexed any toolpath" thread. The dial is workbench work and needs the workbench owner.

## C. An indexed Adaptive that is better than Fusion's

### Where Fusion is weak, and where Chipwise already leads

Fusion users rough a 4th-axis part with one 3D Adaptive per side and report the later sides cutting a lot of air, because each side does not know what the last removed. Fusion's 3+2 Roughing fixes that only in the paid extension, and its help does not say how stock carries over. Chipwise's Adaptive Wavefront already sections every level from the stock in process, so a later angle cuts only what is left. The plan is to keep that lead and fix what the baselines show.

### Strategies

| # | Strategy | Why | Evidence or status |
| --- | --- | --- | --- |
| C1 (#309) | **Links with a real margin.** The final stay-down link check keeps the link clearance, not one fine cell. | 3+2 from round bar is blocked on the lobe and shaft today. | Cause traced by the indexing thread to `chipwise-adaptive` `fn link`; draft issue in `chipwise-wt/rotaround/issue-3plus2-round-bar-links.md` |
| C2 (#310) | **Deep cuts with thin steps.** Cut at 1 to 2 tool diameters deep with a small stepover, and add intermediate levels only where a floor or a slope needs them. | The lobe runs 7 shallow levels at 2.1 mm with half its length in light engagement. | Calculator and level scheduling; needs the feeds owner |
| C3 (#311) | **A depth the user can see and set on each side.** A side roughs down to its own bottom height, shown as a plane in the view and draggable, defaulting to the rotary axis as today. | A0 alone runs 7 levels to the axis and the other sides then find little to cut, but pay for the links. With one angle per toolpath the user decides where each side stops. | The axis-level default exists (`rotary_plan::axis_level`); the visible, draggable bottom is new |
| C4 (#312) | **Enter from outside the stock.** On bar stock every side is open, so no helix or plunge is needed. | Entries and their links are a large share of 24 m of links on the lobe. | Open-side entry exists for floors; extend to bar sides |
| C5 (#313) | **Fine steps on slopes only** (step-ups between levels where the part is curved). | 3+2 leaves stairs up to 2.4 mm on the lobe and blade in the prototype. | Fusion's "fine stepdown"; new for Wavefront |
| C6 (#314) | **Cheap moves between sides.** The toolpaths run in the user's order; the move between two angles retracts only as far as the stock and machine need. | Index moves are slow and each one retracts to the safe cylinder. | `index_move` exists |
| C7 (#315) | **No fins where two angles meet.** | Thin walls between two sides chatter and break off. | Seam handling exists (be38084e); add a coupon |
| C8 (#316) | **Changing one side replans only what it must.** | Editing one angle should not replan the sides before it. | Incremental planning (#212) already reuses unaffected toolpaths; confirm it across angles |
| C9 (#317) | **Show what is left after each toolpath**, from stock on faces. | The user picking angles needs to see the effect of each side. | Readiness measure exists (#258); show it per toolpath |

### Judging "better than Fusion"

Compare against what Fusion users actually do: one 3D Adaptive per side at 0, 90, 180 and 270, each set to rest-machine from the previous one. Gardner's Fusion has no continuous 4th-axis finishing, which does not matter here: indexed Adaptive is in the base product.

Recipe, for an agent that can drive Fusion on Gardner's Mac (the planning thread ran on the NixOS box, which has no Fusion):

1. Import `cam/samples/lobe.step`, `shaft.step` and `bearing-block.step`. Stock: round bar Ø26, Ø28 and Ø46 along X, the same as the baselines above.
2. Four 3D Adaptive operations per part with Tool Orientation at A0, A90, A180 and A270, the same tool (6 mm flat; 8 mm on the block), aluminium, Fusion's own feeds for that tool, 0.3 mm stock to leave, rest machining from the previous operation.
3. Record per part: machining time from the simulation, cutting distance and rapid distance, the thickest stock left (Compare in simulation), and whether rest machining between sides worked or cut air.
4. Put the numbers beside the baseline table in this note.

Results are in "Fusion, four 3D Adaptive sides" under the baselines. The internal targets also stand: the lobe and shaft unblocked (C1), then roughing time on the lobe halved from 34 min (C2 to C4), with nothing left thicker than the stepdown.

### Pieces, in order

C1 first (it unblocks round bar). Then C2 and C3 together, measured on the lobe and the bearing block. Then C4, C5. C6 to C9 as small follow-ups. Each piece lands with a coupon that takes seconds.

Owner: the adaptive thread (owns `chipwise-adaptive` and camcore `link/*`). The indexing thread found C1's cause and owns the issue draft.

### Results so far (Dec 11)

Four separate roughing toolpaths at A0, A90, A180 and A270 on round bar, PM728, aluminium, quick build; harness `chipwise-wt/rotaround/runs/run4.sh`. Stock left is the thickest distance from the verified stock to the part (`leftover.py` in the same folder).

| Part | After C1 (9ce06b51) | After C2 (#310) | After C3 (#311) |
| --- | --- | --- | --- |
| Lobe Ø26, em6 | 22.4 min, blocked (3 findings) | 9.1 min, ready | 6.7 min, ready, 1.76 mm left |
| Shaft Ø28, em6 | 27.6 min, blocked | 11.6 min, ready | 7.0 min, ready, 2.48 mm left |
| Bearing block Ø46, em8 | 18.3 min, ready | 7.5 min, ready | 8.5 min, ready |

- C1: Adaptive's stay-down links keep half the route's standoff from uncut stock (21 collision findings down to 3). The three left were at A90 below the bar's axis, from the level driver's lift-and-drop onto a pass start through stock overhanging inside the level (`chipwise-wt/rotaround/c1-remaining-findings.md`). C3 removes those levels by default.
- C2: the roughing stepdown is no longer capped at 0.35 tool diameters before the feeds calculator runs; it picks the depth (about 1.75 diameters here) and the width, and step-up levels at the old 0.35 diameter spacing, cut after each deep level, take the stairs on sloped walls. Default sample roughing also got faster: Bracket 9.5 to 7.2 min, Mold 13.6 to 9.1, Manifold 37.8 to 24.6.
- C3: an indexed roughing side defaults its floor to the rotary axis. The visible, draggable bottom plane belongs to the angle-dial work in B.
- C4: bar sides already enter from outside the stock; no helix or ramp is left on the lobe or shaft.
- C6, parked: each 90° index posts as 36 separate `G0 A` blocks 2.5° apart (chipwise-kinematics `lower_links.rs`, `reposition_trace`), and withdrawals run at cutting feed up to the stock top (camcore `release_checked`, about 0.7 s each, 8 per side). Both together are under 10 % of the lobe's time. The steps cannot be merged in lowering: there the first three joints are the part-frame tip, so one merged step reads as a chord through the bar to every check after it. The merge belongs in the non-TCP post emitter, which keeps one block per lowered move for its line maps, readback and program identity.
- C8: a feed edit on one side replans in 0.4 s and replans nothing else.

Where the time goes now. Lobe: 4.5 min cutting, 1.7 min stay-down links (6.1 m of links against 5.0 m of cut, mostly one-way returns between passes over the cam lobe). Bearing block: 4.2 min cutting, 2.8 min helix ramps into the cross bore (ramp feed 340 mm/min against 1497 mm/min cutting; the ramp feed is a user setting, left alone), 1.1 min links. Raising the engagement default from 15 % to 25 % gains about 10 % on the shaft and block but runs the block at 85 % of spindle power and gives the lobe a collision, so it stays at 15 %. The PM728's 4000 rpm and spindle power are now the limits more than the path.

## Rules for whoever picks this up

- Build and test only through `~/src/github.com/gardnervickers/chipwise-wt/bin/chipwise-build` with focused nextest filters; run `scripts/ratchets.sh` before every handoff; hand off branch, SHA and the exact command.
- Every test is a small coupon with a known answer that runs in seconds. Whole-sample timing runs belong to the slow tier.
- A toolpath that is broken or takes minutes to plan stays out of the picker.
- Climb preferred, no thin fins, a little air rather than retract-and-reverse.
- Do not edit camcore `link/*` or `chipwise-adaptive` unless you are their owner.
- No angle, tool or toolpath is chosen or suggested automatically. Helpers of that kind come last, and only when Gardner asks.
- Deferred items become GitHub issues. Filing needs Gardner's own go-ahead in the thread.

## Still open

- The Fusion comparison is run (above). Still missing: a matched em8 run on the bearing block, and a direct measure of air cutting, which Fusion does not report.
- The removal in B1 takes away the automatic indexed flats and holes that a rotary bar opens with today. That follows from "no suggested angles", but it changes what the bearing block sample shows on opening; confirm before it lands.
- Filing an issue for C1 (links with a real margin) still needs Gardner's go-ahead. Draft: `chipwise-wt/rotaround/issue-3plus2-round-bar-links.md`.
