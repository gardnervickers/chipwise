# 4th axis: indexed roughing at angles the user picks, and tool-agnostic rotary finishing

Dec 11, 2026. A plan for another agent to pick up; nothing here is built. Written against main `7750413a`; check file references before acting.

## Direction (Gardner, Dec 10 and 11)

- No rotary roughing. Roughing on the 4th axis is done by indexing: ordinary toolpaths at locked angles. The around-the-axis design is parked; its record is the Claude Doc "Rotary roughing around the axis: design" (https://claude.ai/artifact/1oH4ncu1J1UGEH2jzPn8Sc).
- "Design rotary finishing to be really flexible and not assume any one kind of tool. We should make the most of whatever tool geometry we have."
- Angle choice belongs to the user at first, on every toolpath. An automatic helper can come later. "Automated toolpath selection and configuration has gotten us into trouble in the past."
- "Aim to have a better adaptive toolpath than Fusion, especially when it comes to doing so in an indexed manner."

Three workstreams follow. They are independent enough to hand to three agents. A is the rotary thread's, B is the "Indexed any toolpath" thread's (branch `claude/project-thread-mm1gge`, on hold), C is the adaptive owner's.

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

### Pieces, in order

| Piece | What | Files | Done when |
| --- | --- | --- | --- |
| A0 | Coupons and baselines first: eccentric round, journal step, shoulder, slotted bar. Record today's result on each (some will fail by design). | `chipwise-ops-rotary` tests, `chipwise-gate` coupons | Tests exist and their current results are written down |
| A1 | Reach map and reachable-face filter in the planner | `engine/rotary_finish.rs`, new `chipwise-ops-rotary/src/reach.rs` | Bearing block, all faces: plans in under 10 s, zero collision findings, one note naming the unreached faces |
| A2 | Profile-driven cusp and row placement; lift the tool gate for flat and bull mills | `finish.rs` (`Stepover::Cusp` path), `job.rs` `tool_kind` | Shaft full turn with em6: ready; scallop within the limit; machining time at most a quarter of the bm3 time (59 min) |
| A3 | Lines along the axis as a user layout; one-way cutting | `engine/rotary_finish.rs`, spec setting | A flat on a bar finished by lines with A locked; no conventional cutting unless asked |
| A4 | Contact offset setting | `finish.rs`, planner, spec | Ball mill finish whose contact never includes the tool's centre |
| A5 | Wall passes at cylinder levels | new pattern | Only if asked for |

Dependencies: verification of turning moves is slow (15 to 17 s; #236, the verification owner's). It does not block A1 to A4 but limits how good they feel.

Unknowns to settle in A2 before committing to numbers: the "at most a quarter" target is an estimate from the turn-milling model (no cusp up to a step of about 2·√(R² − e²) for tool radius R and offset e); measure it on the shaft first. The turbine blade cannot be loaded yet (the STEP reader rejects the rotated file: "requires exactly one global 3D context, found 2"); fix that so the hardest sample can be run.

## B. Angles on every toolpath, picked by the user

### Principle

Every toolpath can run at a locked angle, and a roughing toolpath can run at a list of angles. The user enters them. The app helps by showing what each angle reaches and what the list leaves, and never adds or changes an angle on its own.

### What exists

- `Operation.orientation` on every op: setup axis, rotary angles, or a tool axis picked from a face or edge that stays linked (`chipwise_ops_rotary::indexed::Orientation`, `chipwise_cam::tool_axis::relink`, endpoint `ops/{op}/axis-preview`).
- 3+2 Roughing: override `orientations` on a roughing op, a list or `"auto"`. `chipwise-cam/src/visits.rs` expands the op into one visit per angle with stock carried and folds the result back into one op. `visits/auto.rs` scores angles by the stock each reaches (about 30 ms).
- The workbench has a "Tool orientation" block in the Geometry step; an "Angles" setting on roughing has no real picker yet.

### Design

- **One control, "Tool direction", on every toolpath**: Setup axis, From selection, or Angle. On roughing it takes an ordered list. The list order is the cutting order.
- **Automatic choice is not offered.** `"auto"` stays as an engine value for tests only, out of the UI and out of every default plan. A later helper is a "Suggest angles" button whose result the user sees and accepts; it never runs unasked.
- **Help the user choose.** Reuse the scorer in `visits/auto.rs` as a display, not a chooser: for the angle under the cursor, shade the stock it can reach; for the current list, shade the stock left. Show travel limits and the A value as today's axis preview does.
- **The same list on other toolpaths** (finishing a face at several angles) is the generalisation of `visits.rs` from roughing to any kind. Do it after the single-angle control is solid on every kind.
- **Sim and readiness** show each angle as its own step of the one op, as they do now.

### Pieces, in order

| Piece | What | Done when |
| --- | --- | --- |
| B0 | Audit: which toolpath kinds plan at an arbitrary angle today, and which refuse or misbehave | A table of kinds by result on one indexed coupon each |
| B1 | "Tool direction" control on every kind; fix the kinds B0 found broken | Every kind in the picker plans at A90 on a coupon, or refuses with a stated reason |
| B2 | Angle list editor on roughing: add, remove, reorder, type a value, pick from a face | Four angles entered by hand on the bearing block plan as one op |
| B3 | Reach and leftover shading while editing | Hovering an angle shades what it reaches in under 100 ms |
| B4 | Remove `"auto"` from the UI and default plans | No default plan or suggestion sets angles |
| B5 | Angle lists on other kinds | After B1 to B4, only if wanted |

Owner: the "Indexed any toolpath" thread, which already holds the context and is on hold awaiting this direction.

## C. An indexed Adaptive that is better than Fusion's

### Where Fusion is weak, and where Chipwise already leads

Fusion users rough a 4th-axis part with one 3D Adaptive per side and report the later sides cutting a lot of air, because each side does not know what the last removed. Fusion's 3+2 Roughing fixes that only in the paid extension, and its help does not say how stock carries over. Chipwise's Adaptive Wavefront already sections every level from the stock in process, so a later angle cuts only what is left. The plan is to keep that lead and fix what the baselines show.

### Strategies

| # | Strategy | Why | Evidence or status |
| --- | --- | --- | --- |
| C1 | **Links with a real margin.** The final stay-down link check keeps the link clearance, not one fine cell. | 3+2 from round bar is blocked on the lobe and shaft today. | Cause traced by the indexing thread to `chipwise-adaptive` `fn link`; draft issue in `chipwise-wt/rotaround/issue-3plus2-round-bar-links.md` |
| C2 | **Deep cuts with thin steps.** Cut at 1 to 2 tool diameters deep with a small stepover, and add intermediate levels only where a floor or a slope needs them. | The lobe runs 7 shallow levels at 2.1 mm with half its length in light engagement. | Calculator and level scheduling; needs the feeds owner |
| C3 | **Each angle stops where the next angle does better.** An angle roughs down to the surface where its neighbours meet it, not to the rotary axis. | A0 alone runs to the axis and the other angles then find little to cut, but pay for the links. | New: a depth limit per angle from the angle list (the bisector between neighbouring angles), user-overridable |
| C4 | **Enter from outside the stock.** On bar stock every side is open, so no helix or plunge is needed. | Entries and their links are a large share of 24 m of links on the lobe. | Open-side entry exists for floors; extend to bar sides |
| C5 | **Fine steps on slopes only** (step-ups between levels where the part is curved). | 3+2 leaves stairs up to 2.4 mm on the lobe and blade in the prototype. | Fusion's "fine stepdown"; new for Wavefront |
| C6 | **Angle order that turns A the least**, as the user listed unless they ask for shortest. | Index moves are slow and each one retracts to the safe cylinder. | `index_move` exists; ordering is a small change |
| C7 | **No fins where two angles meet.** | Thin walls between two sides chatter and break off. | Seam handling exists (be38084e); add a coupon |
| C8 | **Reuse an angle's plan when only another angle changed.** | Editing one angle should not replan all. | Incremental planning (#212) already reuses downstream ops; check it holds for visits |
| C9 | **Report what is left per angle and overall**, from stock on faces. | The user picking angles needs to see the effect of each. | Readiness measure exists (#258); surface it per visit |

### Judging "better than Fusion"

Run the same three samples in Fusion with 3D Adaptive at 0/90/180/270 (and 3+2 Roughing if the extension is available) with the same tool and material, and record machining time, air-cut share and the thickest stock left. Gardner has Fusion; this is a half-day measurement, and it sets the targets. Until it is done, the internal targets are: lobe and shaft unblocked (C1), then machining time on the lobe halved from 34 min (C2 to C4), with nothing left thicker than the stepdown.

### Pieces, in order

C1 first (it unblocks round bar). Then C2 and C3 together, measured on the lobe and the bearing block. Then C4, C5. C6 to C9 as small follow-ups. Each piece lands with a coupon that takes seconds.

Owner: the adaptive thread (owns `chipwise-adaptive` and camcore `link/*`). The indexing thread found C1's cause and owns the issue draft.

## Rules for whoever picks this up

- Build and test only through `~/src/github.com/gardnervickers/chipwise-wt/bin/chipwise-build` with focused nextest filters; run `scripts/ratchets.sh` before every handoff; hand off branch, SHA and the exact command.
- Every test is a small coupon with a known answer that runs in seconds. Whole-sample timing runs belong to the slow tier.
- A toolpath that is broken or takes minutes to plan stays out of the picker.
- Climb preferred, no thin fins, a little air rather than retract-and-reverse.
- Do not edit camcore `link/*` or `chipwise-adaptive` unless you are their owner.
- No setting or toolpath is chosen automatically in a default plan. New automation arrives as a suggestion the user accepts.
- Deferred items become GitHub issues. Filing needs Gardner's own go-ahead in the thread.

## Open questions for Gardner

1. Rotary finish layout default: rows around the axis, with lines along it as the other choice. Agreed?
2. Should the existing automatic angles be removed outright, or kept behind the scenes for a later "Suggest angles" button?
3. Can someone run the Fusion comparison for workstream C, or should the internal targets stand?
