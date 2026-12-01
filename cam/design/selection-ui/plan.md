# Selection, limits, tool axis, wear and refusals: design plan

Mockups: `*.html` (PNG in `screens/`). For sign-off before any product code changes.
Dashed purple tags and the purple strip are reviewer notes, not UI. "server" and "engine" mark controls that
cannot work today. Facts were checked on commit `e6c341a`, partly by driving a scratch server with the mold sample.
Screens 08-11c add the merged workflow asked for on 30 November; see "Merged toolpaths and simulation".
Part images are the real workbench viewport with drawn overlays. Where an overlay shows something Chipwise does not compute yet
(boundaries, avoid, axes, wear band), it is drawn geometry, not output.

## Design in one page

1. **Four rows at rest (01).** Surface finishing: Faces, Boundary, Limits, Tool axis. Contour: Walls, Depth, Compensation, Tool axis. Defaults are dim, changed values bright. A row opens one focused panel.
2. **One panel at a time, in the inspector (02-06).** Back link, the setting, one `old → new` footer, Cancel, Apply and plan. Picking is a small bar in the viewport. Nothing changes the job until Apply, so one Apply gives one revision and one undo step.
3. **Empty fields mean "calculated".** The placeholder is the calculated value. Typing overrides it; clearing restores it. This changes how existing fields work, so it is a separate slice.
4. **Words (03).** Cutter inside, Centre inside, Follow line, Cutter outside. Offset: plus is always outward. Boundaries limit cutting passes; entries and links can start outside, and the panel says so.
5. **Avoid is one list (04).** Job fixtures read-only, operation zones editable. No priority rules. Slope is measured from horizontal. The shading is a preview from the mesh.
6. **Tool axis (05).** Pick a face and show old → new A/B/C and axis error before Apply. If it cannot be reached, show the nearest axis and its error and disable Apply (05b).
7. **Wear (06).** Computer or Wear. Shows register, range and a worked sign example. The only warning is the one that can break a part: the D entry is a wear value, not the diameter.
8. **Refusals (07, 07b).** Cause in the tree row. In the inspector: cause, one measurement, actions, planner message folded away. A one-click fix appears only when the server supplies a patch. Otherwise the button opens the relevant field and promises nothing.
9. **Readiness counts operations, not messages.** Today each refused operation appears twice.

**Fork for screens 01-07.** 03 (focused panel, recommended) or 03b (expand in place). In 03b the panel pushes feeds off-screen and two editors can be open at once. 03 gives picking and Apply a clear boundary.

The only theme in `cam/web-next` is dark, with a light viewport field. No light theme exists, so none is mocked.

## Merged toolpaths and simulation

**Recommendation: merge, with 08 (a 44 px timeline always visible).** No correctness or posting rule depends on the Simulate tab today, so removing it removes no check. The alternative, 08b, shows the timeline only after a Simulate button. It is quieter, but hides finding markers and the out-of-date state, which are the reasons to merge.

### What happens today (read in source, times measured on the mold sample)

| Question | Fact |
|---|---|
| What runs when | Every edit plans inside the request, then verification starts by itself (`sessions.rs` `start_verification`). Verification **is** the simulation: both use one cache per revision and setup (`simulation_evidence`). Opening Simulate only downloads results (`app.js` `syncSimulation`). |
| How long | Plan 0.1 to 11 s depending on what is downstream (boundary edit 6.6 s; stepover on the first operation 7.4 s). Check 0.25 to 0.9 s. Manifest 1.6 MB in 7 ms. Stock at 384: 54 MB in 0.1 s; at 192: 6.9 MB. Simulate tab ready 0.9 s after the click. |
| Scrubbing | All in the browser. The volume stores when each voxel is removed. |
| Can it be stale | Not playable when stale: the server answers 409 for an old revision and the client drops it when a newer revision is announced. Old **toolpaths** do stay on screen in full colour while planning (F12). |
| Findings | Cutter in a rapid, shank or holder contact, and gouge carry operation, time and place. A refused operation has an operation but **no time**, and no toolpath, so it is not in the simulation. Fixtures and NC lines are deferred (`simulation.rs`). |
| Acceptance | Only notes and stock-left warnings (`output/verification.rs` `can_accept`). Errors cannot be accepted. Gouge, collision, rapid and stock-left blockers can be overridden by typed confirmation in Post (`post_override_allowed`). Accepting is an edit: new revision, plan and check again. |
| Posting | Needs a current check at this revision, no unresolved blocker, and an eligible export (`output.rs` `post`, `views.js` `canDownload`). Visiting Simulate is not a condition. |
| Setups | One simulation per setup, each from 0:00. There is no whole-job timeline. Toolpaths shows all setups in one frame; Simulate shows one setup in its own frame, and switching reloads mesh, paths and features (`useDisplaySetup`). |
| Inspectors | Toolpaths: the operation. Simulate: setup, problems, verification settings, jump list. |

### Design

1. **Tabs: Job setup, Toolpaths, Post (08).** The timeline sits under the viewport only, so tree and inspector keep their height. It needs the manifest at rest; stock loads on the first play, scrub or Stock click, to avoid 54 MB per edit.
2. **Toolpaths or Stock (09).** One switch. Play or scrub turns Stock on; picking or opening a panel turns Toolpaths on and pauses, keeping the playhead. Tool, trail and colouring are under Display. Plain colour by default (F14).
3. **Scope (09, 09b).** Selecting an operation highlights its band. Play from a selected operation plays only it, from the stock earlier operations left, and stops at its end; the chip's × returns to the setup. Whole-setup play never changes the selection: the tree marks the playhead with a triangle and the inspector stays where you are editing.
4. **Findings (10).** Timed findings appear in three places with one jump: marker, tree row, inspector. Findings without a time (refusals) appear on the row and in the inspector as in 07, and as "3 not simulated" on the timeline, because the stock shown is as if those operations were skipped.
5. **Editing (11, 11b, 11c).** An open panel changes nothing, so the simulation is current and says "Before this edit". After Apply: band hatched, playback off, time blank, stock hidden, old path grey and labelled, every row "…" because the server reports all operations as planning. When the plan returns: rows show old → new only where the time changed. Timeline and stock return once the check is done.
6. **Keys.** Space and arrows drive the timeline only when focus is on the timeline or viewport; in the tree and in fields they keep their present meaning.
7. **Where Simulate's inspector goes.** Problems: Readiness details for the job, inspector for the operation. Setup selector: the selected operation's setup. Colour and tolerance: Display. Run verification: Readiness details. Jump list: replaced by the tree. Machine or Part view: View menu, Part view at rest.

**Whole job.** With several setups the timeline shows the selected operation's setup and names it. A job-wide timeline would be a new server feature and is not proposed.

**Narrow windows** (not mocked). Below 1000 px: tree 220 px as today, second timeline row opens as an overlay and telemetry is dropped. Below 760 px (stacked layout): viewport, timeline, tree, inspector; the timeline keeps Play, track and time, and sticks to the bottom edge.

### Where the merged screen is worse

- The simulation picture is narrower: 850 px beside tree and inspector against 1109 px today at 1440. A collapse-side-panels key is the fix if it matters; not mocked.
- All setups' toolpaths can no longer be seen at once, or selecting across setups reloads the scene. This is a real loss.
- Edits now visibly take the simulation away for the planning time, up to 11 s on this small part.
- A separate tab is a habit that says "review before posting". It never enforced anything.
- 11b needs a new kind of state, and it is the part most likely to go wrong.

### Readiness, acceptance and posting

Assumptions: one job revision at a time; the server decides whether a check is current; the browser may miss or receive events late.

- **Correctness.** (a) Nothing labelled current may come from another revision: stock, playhead, findings, times and paths are all keyed to the plan revision. (b) Posting still needs a current check and no blocker, enforced by the server; unchanged. (c) The timeline states when operations are missing from it. (d) Jump opens the setup the finding belongs to and positions are converted to that frame, which today happens only on the Simulate step (`ui.js` `simulationProblems`).
- **Availability.** If the stock or GPU path fails, timeline and tool playback still work as today, and editing never depends on simulation loading. A failed check shows Run verification in Readiness details.
- **Operational.** Compact timeline, operation scope, old → new times, one jump. Keeping the playhead when a new revision has the same plan, for example after accepting a note.
- **Misuse safeguards.** The inspector does not follow the playhead, so an edit cannot land on an operation that happened to be playing. Playback is disabled, not hidden, when out of date. No acceptance control on the timeline. Optional: a "not played since this plan" note in Post. I would not add it; it guards a habit and checks nothing.

The readiness bar keeps its place and wording. While planning it says posting waits for the check; it stays the only place that answers "can I post".

### F1 rerun on a clean server

Scratch build of `e6c341a` (no change under `crates` or `cam/web-next` since), new workspace, fresh `{"sample":"mold"}` job, port 18999, 30 November. Repeated twice, in two new workspaces.

```
PATCH /api/jobs/{id}/ops/top-parallel_finish-acce26915cf2086f
{"params":{"containment":{"minX":200,"maxX":220,"minY":5,"maxY":10}}}

200  rev 2, changed {"opsRecalculated":2,"cycleTime":{"before":1077.8,"after":318.6}}
op   {"n":9,"name":"Cross finish surface","status":"generated","reason":null,"time":17.22,
      "timeBreakdown":{"cutting":1.89,"rapids":0.03,"ramps":3.96,"linking":3.34,"toolChange":8.0,"dwell":0.0}}
     "containment":{"value":{"minX":200,"maxX":220,"minY":5,"maxY":10},"source":"override","valid":true}
GET /verify      rev 2, current true; no problem names this operation
GET /toolpaths?ops=9   cut 140, lead 82, plunge 1; X200.28-219.72 Y5-10
                       cut Z-13.04; plunge at X219.72 Y10, Z10.5 to -13.04
readiness        no blocker or note names this operation
```

Stock ends at X114. **F1 reproduces.** The check does not catch it either, because cutting air beside the part is not a collision or gouge.

## Exists or missing

| Feature | Engine | HTTP | UI today | Missing |
|---|---|---|---|---|
| Pick faces | `Target::Faces`, only for authored picks | `PATCH targets` | Pick, hover, checklist | Row; "Whole part (auto)" |
| Tangent chain | None | No tangency data; edge list lacks some faces | None | Server |
| Boundary | Loops, silhouettes, 4 modes, offset; several boundaries **intersect** | XY rectangle, centre only | Four numbers, offered on every op | Server schema; hide on contour |
| Avoid zones | Faces, volume, loop, clearance | Read by the adapter, but HTTP stores it as unsupported | Job keep-outs only | Server |
| Slope | Yes | `slopeMin/Max` | Number fields | Row and preview |
| Height | Z range | `floorZ` only | Depth limit | Server for top |
| What was trimmed | `SplitReason` per sample | None | None | Server (report) |
| Indexed tool axis | Branch `wp30` (not yet on main): fixed rotary angles or a tool-axis vector, for facing, contour, trace, parallel and waterline | Branch `wp30`: `PATCH orientation`, `readouts.rotaryIndex`, machine `rotaryAxes` | Branch `wp30`: plain A/C angle fields | Face pick to axis; reach preview before Apply |
| Wear | Yes | `compensation`, leads | Select under More | Row and panel |
| Wear registers in Post | Yes | `cutterWear` in response | Not shown | UI |
| Refusal cause | Typed kind, stage, location | Flattened to text | Red paragraph, generic "Review tools" | Server (structured) |
| Fix button | - | `fix` for kind `limit` | Readiness drawer | Server and UI |
| Timeline in Toolpaths | - | Manifest per setup | Simulate step only | UI |
| Stock at any moment | Yes | Volume per setup | Simulate step only | UI |
| One-operation playback | Start and end per operation | Manifest `ops[].t0,t1` | Jump only | UI |
| Playhead mark in the tree | - | Operation per segment | No tree on Simulate | UI |
| Finding on row, timeline, inspector | Contact and gouge, with time | `problems[]` | Row `!`, marker, Simulate list | UI |
| What was replanned | Reuse per operation | `op.planning.source` after the plan | Hidden hint | UI; per-operation progress needs server |
| Out-of-date state | - | 409 on old revisions | Simulation cleared, paths unmarked | UI |
| Whole-job timeline | - | None | None | Server; not proposed |

## Faults found, for Codex to confirm

Observed on the scratch server; each is a separate bug, not a design choice.

| # | Observed | Class |
|---|---|---|
| F1 | Parallel finish with containment X200-220, Y5-10 (stock is 114 × 84) is **Generated**, with no note. It plunges at X219.72 to Z−13.04 and cuts beside the part. `select/region.rs` lets a containment define the domain when the operation has none. | Correctness |
| F2 | With containment Y5-70, 63 moves of kind `cut` reach past Y70; the ones inspected run from Y90 to Y70 at Z−11. They look like straight-in approaches, but the path labels them as cutting. | Correctness of labelling, needs confirming |
| F3 | An automatic surface op says "16 faces"; the engine plans the whole part. Picks matter only after the user picks. | Misuse safeguard |
| F4 | Contour offers "Limit to region…" and then always refuses it. | Availability |
| F5 | "Change the pass angle" is advice a user cannot follow: HTTP saves `passAngle` as unsupported. | Availability |
| F6 | Refused ops appear twice in readiness blockers. | Operational |
| F7 | Locations use different frames ("at [-57,-42,36]" and "setup X54.00, Y23.64"). | Operational |
| F8 | `face-26` alone refuses with "No continuous cutting motion remains"; the message gives no cause. | Operational |
| F9 | API.md says no kinds are registered; four are. | Operational |
| F10 | With the eight operations that have no path disabled, the mold job says **Ready** with no findings; the simulation summary reports up to 2.63 mm left over. `simulation.rs` skips regions that are not gouges, and I found no producer of a stock-left finding in the server, so accepting stock regions cannot happen. May be a deliberate deferral. | Correctness, if Ready is meant to cover stock left |
| F11 | Refused operations are planned again on every edit that replans their setup: 2.8 of 6.6 s here. | Operational |
| F12 | While planning, the old toolpaths stay in full colour and every row shows 0:00. Read in source; row data observed over HTTP. | Misuse safeguard |
| F13 | Tree total 19:14, timeline total 18:49: the timeline omits three 8 s tool changes. Side by side they look like an error. | Operational |
| F14 | Deviation colouring shows red "Gouge" specks in the dish with no gouge finding. | Operational |

## Requirements, by kind

Assumptions: one user edits one job; the server plans every revision, and the planner is the only judge of collisions and reach. Wrong geometry picks are possible. The machine operator may mistype a D value.

- **Correctness.** (a) The inspector never describes a selection the plan did not use (F3). (b) A boundary that selects nothing must not produce a path (F1). (c) The plan used for posting matches the applied values: existing `If-Match` and plan revision. (d) An indexed op must not post unless the orientation and travel are reachable. (e) Wear output must match the stored mode.
- **Availability.** Every refusal names something the user can do, or says that nothing can be done yet (07 does this for roughing). Controls an operation will always refuse are hidden (F4).
- **Operational improvements.** Trim reports, tangent picking, slope shading, jump to location. The plan is equally correct without them.
- **Misuse safeguards.** Disabled Apply on an unreachable axis (the planner would refuse anyway). D-register reminder. A runtime range check in the posted program would be stronger: I found none in the post source. LinuxCNC can test tool parameters, so it is a candidate, at the cost of control-specific output. Alternative: setup sheet and Post note only, which exist or are cheap. The G41/G42 toolpath itself is correct given a D value within ±0.200 mm; nothing in the program enforces that range.

## Decisions for Gardner

1. **Focused panel (03) or expand in place (03b)?** Recommend 03.
2. **Several boundaries:** the engine intersects them, so two separate loops cut nothing. Keep one loop per operation for now (as mocked), or add union in the engine? Recommend one loop first.
3. **Wear guard:** reminder only, or also a range check in the posted LinuxCNC program? Recommend both, guard in its own slice.
4. **Empty field = calculated** for all fields, or only overrides in these panels? Recommend all, separate slice.
5. **Tool axis:** replace the plain angle fields that branch `wp30` adds with the panel in 05 (angles stay editable inside it), or keep the fields and add face picking later? Recommend the panel.
6. **Merge Toolpaths and Simulate?** Recommend yes, with 08 rather than 08b.
7. **Stock loading:** on first use (recommended), or after every plan for instant scrubbing at 54 MB per edit?
8. **Several setups:** show one setup at a time (recommended), or keep all setups' toolpaths visible at rest and switch only when playing?
9. **Missing roughing:** should Ready cover stock left over (F10)? Recommend yes, at least as a note.

## Implementation slices

Sizes: S under a day, M one to two days, L three or more. Each is one Codex task on its own branch. The reviewer runs `nix develop -c scripts/check.sh` and the feeds-fixtures check once on the final candidate; tests listed are the focused ones.

| # | Slice | Files | Server/API | Tests | Size |
|---|---|---|---|---|---|
| 0 | Fix F1, F2, F4, F6; correct API.md (F9) | `camcore/src/select/region.rs`, `chipwise-cam/src/engine/next_surface.rs`, `cam-server/src/presentation.rs`, `cam/API.md` | Hide containment for contour | Off-part boundary refuses; Y90 moves typed as entries or rejected; contour containment 422; readiness has one blocker per op | M |
| 1 | Structured refusal | `cam-server/src/{presentation,draft,next}.rs`, `chipwise-cam/src/lib.rs` | `op.refusal = {code, stage, title, detail, at:{frame:"setup",xyz}, actions:[{label, field?, patch?}]}`; keep `reason` text | API test per code (entry blocked, stock too large, empty region, wear lead, unreachable, no strategy); location in setup frame; a patch only where re-planning with it is tested | M |
| 2 | Refusal UI and tree reason | `web-next/operations.js`, `views.js`, `app.js`, `inspector.css`, `workbench.css` | Uses 1 | `inspector.test.mjs`: each code; no one-click without `patch`; long text folded; `problems.test.mjs`: jump to location | M |
| 3 | Selection rows and focused panel shell | `operations.js`, `app.js`, `workbench.js`, `inspector.css` | None; reuses existing `PATCH` | Esc, Cancel and Apply leave no partial edit; one undo per Apply; "Whole part (auto)" | M |
| 4 | Faces panel | `app.js`, `viewport.js` | Expose whether picks restrict the plan (F3) | `h2-authoring.mjs`: pick, remove, cancel; row matches plan target | S |
| 5 | Wear panel and Post registers | `operations.js`, `views.js`, `post.css` | Uses `cutterWear` | `post.test.mjs`; lead and arc refusals | S |
| 6 | Boundary and avoid over HTTP | `cam-server/src/draft.rs`, `geometry.rs`, `next_surface.rs` | Edge-loop ids to part polyline; schemas for `boundary{source,mode,offset}`, `avoid[]`, `height`; `trimmed` report | Round-trip; mode and offset per source; intersection of two boundaries; unsupported refuses, never ignores | L |
| 7 | Boundary and Limits panels | `operations.js`, `viewport.js` | Uses 6 | Offset sign; slope preview labelled as a preview | M |
| 8 | Tangent picking | `cam-server/src/geometry.rs`, `viewport.js` | `/features` adjacency with a tangency angle | Chain preview equals click result; angle threshold | M |
| 9 | Tool-axis endpoint | `cam-server/src/api.rs`, `sessions.rs`; builds on branch `wp30` | `POST /ops/{id}/axis-preview {face,flip}` returns `{angles, errorDeg, inTravel, codes}` | Reachable, unreachable, wrapped A, flipped | L |
| 10 | Tool-axis panel | `operations.js`, `viewport.js` | Uses 9 | Apply disabled when unreachable; nothing hard-coded for one machine | M |
| 11 | Empty = calculated fields | `operations.js`, `inspector.css` | None | Clear restores; Reset still works | M |
| 12 | Simulation state independent of the step, no visual change | `app.js`, `workbench.js`, `ui.js`, `views.js` | None; replace every `step === 'sim'` with one predicate, and key findings' frame to the display setup | `simulation.test.mjs`, `simulation-setups.mjs`, `session.mjs`: a saved Simulate step reopens as Toolpaths | M |
| 13 | Merged layout and compact timeline (08) | `views.js`, `app.js`, `workbench.css`, `simulate.css` | Manifest at rest, stock on demand | `smoke.mjs`, `browser.mjs`: three tabs; no volume request before use; 1000 and 760 px layouts | M |
| 14 | Toolpaths or Stock, picking and key rules (09) | `app.js`, `viewport.js`, `views.js` | None | Pick pauses and restores; Space in a field types a space; tree arrows unchanged; `playback-perf.mjs` | M |
| 15 | Operation scope and playhead mark (09, 09b) | `app.js`, `views.js`, `simulation.js` | None | Scope ends at `t1`; stock at `t0` equals full playback at that time; selection unchanged by play | M |
| 16 | Findings in three places (10); move Simulate's inspector contents | `views.js`, `ui.js`, `app.js` | Uses slice 1 for refusals | `problems.test.mjs`: timed, untimed and other-setup findings; accept unchanged; `post.test.mjs` | M |
| 17 | Out-of-date state and old → new (11-11c) | `workbench.js`, `app.js`, `viewport.js`, `views.js` | None; optional per-operation progress later | Late event, failed plan, two quick edits, undo during planning: never playable while stale; playhead kept when `planRevision` is equal | L |
| 18 | One setup shown at a time, by selection | `workbench.js`, `app.js` | None | `simulation-setups.mjs`: switching cancels loads; finding in setup 2 opens setup 2 | M |
| 19 | Same total in tree and timeline (F13) | `cam-server/src/simulation.rs`, `views.js` | Manifest reports tool-change time, or tree labels it | API test: totals reconcile | S |

**Effect on 0-11.** 1, 5, 6, 8, 9 and 11: none. 2: its tree row text and jump are reused by 16, so do 2 first. 3, 4, 7 and 10: opening a panel selects Toolpaths and pauses; build them after 14 to avoid doing that twice. 0: add F12 only if 17 is declined.

Revised order: 0, 1, 2, 12, 13, 14, 3, 4, 5, 18, 15, 16, 17, 19, then 6 and 7, 8, 11. Ship 13 to 18 together or behind a setting: the tab must not disappear until 14, 16, 17 and 18 work. Before this section the order was: 0, 1, 2, 3, 4, 5, then 6 and 7 together, then 8, then 11. Slices 9 and 10 wait for `wp30` to reach main. Slices 0 and 1 are the most valuable; 2 depends on 1.

## Not verified

- A real collision, gouge or rapid finding: the planner refused every attempt (6 mm stickout, clearance at Z−8, depth limit Z−12) on the mold job. Screen 10 is illustrative; its stock, tool position and colours are real, the finding is not.
- Loading time when switching setups, GPU memory with two setups' stock, and behaviour on a large part. All measurements are the mold sample on this Mac.
- A rotary job in Machine view inside the merged screen.
- Whether an operation before the edited one can ever change. In the boundary edit the server reused only operation 1, the one before it that has a path.

- F2's cause, and why `face-17` with `face-28` plans while `face-26` alone does not.
- `-90°` for A in screen 05 is a sign example for a table rotation about +X, not a machine fact. The real sign comes from the machine profile.
- Behaviour of indexed orientation: branch `wp30` was read only in its UI and server diff, not run, so screens 05 and 05b remain layout proposals.
- Whether the D register must also be cleared for other operations using the same tool with computer compensation.
