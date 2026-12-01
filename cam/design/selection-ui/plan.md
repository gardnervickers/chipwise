# Selection, limits, tool axis, wear and refusals: design plan

Mockups: `*.html` (PNG in `screens/`). For sign-off before any product code changes.
Dashed purple tags and the purple strip are reviewer notes, not UI. "server" and "engine" mark controls that
cannot work today. Facts were checked on commit `e6c341a`, partly by driving a scratch server with the mold sample.
Screens 08-11c show simulation inside Toolpaths; see "Toolpaths with simulation".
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

## Toolpaths with simulation

**Recommendation: selection drives everything (08, 09).** A setup shows all its paths over the stock before its first operation. An operation shows only its path over the stock it meets. Play runs what is selected, in place. No correctness or posting rule depends on the Simulate tab, so removing it removes no check.

**Changed from the first merged draft.** Removed: Toolpaths/Stock switch, scope chip, second timeline row, "3 not simulated" link, dimmed bands of other operations, stock on first use. Added: selectable setup row with its own inspector, stock as the resting background, see-through stock while picking, stock caption. Screens 08b, the old 09 and 09b, and the merged 10 and 11 to 11c are replaced.

### What happens today (read in source, times measured on the mold sample)

| Question | Fact |
|---|---|
| What runs when | Every edit plans inside the request, then verification starts by itself (`sessions.rs` `start_verification`). Verification **is** the simulation: both use one cache per revision and setup (`simulation_evidence`). Opening Simulate only downloads results. |
| How long | Plan 0.1 to 11 s depending on what is downstream (boundary edit 6.6 s; stepover on the first operation 7.4 s). Check 0.25 to 0.9 s. |
| Stock at any moment | One volume per setup holds the removal time of every voxel. Another moment is one shader value, no request. Times are rounded up to 1/65534 of the setup's length (4 to 17 ms). |
| Start of an operation | Manifest `ops[].t0,t1`, only for operations with a path. |
| Can it be stale | The server answers 409 for an old revision and the client drops it when a newer one is announced. Old **toolpaths** stay in full colour while planning (F12). |
| Findings | Rapid, shank or holder contact and gouge carry operation, time and place. A refused operation has no time and no path. Fixtures and NC lines are deferred (`simulation.rs`). |
| Acceptance | Only notes and stock-left warnings (`can_accept`). Gouge, collision, rapid and stock-left blockers can be overridden by typed confirmation in Post. Accepting is an edit: new revision, plan and check again. |
| Posting | Needs a current check at this revision, no unresolved blocker, and an eligible export. Visiting Simulate is not a condition. |
| Picking | Rays hit the part only. Simulate disables picking and hides the Selection layer. |
| Setups | One simulation per setup, each from 0:00. Toolpaths shows all setups in one frame; Simulate shows one, and switching reloads mesh, paths and features (`useDisplaySetup`). |

### Design

1. **Setup selected (08).** Its row in the tree is selectable. All its paths, stock at 0:00, one band per operation. Inspector: what it starts from, work offset, workholding, cycle time, problems. Values are edited in Job setup. The tree foot's actions become Setup actions.
2. **Operation selected (09).** Only its path, band, markers and findings; the timeline is the operation's own time. Other rows keep their own status, which is how their problems are reached. Parts of the path inside stock are drawn faintly through it. The caption names the stock and lists earlier operations it lacks ("2-4 not cut").
3. **Play (09b, 08c).** The tool appears at the start and moves; camera, layout and inspector do not change. The caption line adds the tool position. Setup play marks the running operation in the tree and does not change the selection.
4. **End of play.** Stops on the last move with the tool and the cut stock showing; Play becomes replay. Esc, or clicking the selected row again, returns to the start. This is how the stock after an operation is seen.
5. **Changing selection mid-play** stops playback and shows the new selection at rest. Opening a picking panel also stops and returns to the start. Apply stops.
6. **Picking with stock in the way (11).** Opening Faces, Boundary, Limits or Tool axis makes the stock see-through with the solid part beneath; clicks land on the part, never on stock. Closing restores solid stock. Wear and feeds keep it solid. Hovering a row may preview its faces through the stock.
7. **Findings (10, 10b).** With an operation focused: marker, tree row, inspector, one jump. With the setup focused: all markers, and a Problems list with timed and untimed findings; a row selects its operation and jumps. Times are operation times when an operation is focused (3:13) and setup times when the setup is (4:11).
8. **Keys.** Space and arrows drive the timeline only when focus is on the timeline or viewport.
9. **Where Simulate's inspector goes.** Problems: setup or operation inspector, and Readiness details for the job. Colour, tolerance, tool and trail: Display. Run verification: Readiness details. Jump list: the tree. Machine or Part view: View menu.

**Before or after.** Autodesk's page on automatic in-process stock says selecting a toolpath shows the current state of the machined model. I read that as stock **after** it; no page says before or after in plain words (`research.md`). The coordinator and I read Gardner's "remaining stock for the given toolpath" as before. Recommended: before (09), because it is what the cutter meets and Play can start without a jump. After (09c) is a real alternative: it shows the result at a glance, but the path floats in cut air and Play must jump back. Cost is equal: the moment is one value.

**Later setups.** Setup 2 starts from setup 1's result; observed on the manifold sample, where part of setup 2's stock is already gone at 0:00. Limits (read): only from the setup immediately before; that setup must have a simulation and no machine-limit error in it; the turn between the two must be in steps of 90 degrees along the axes. Otherwise it starts from its stock box with a note, and an empty setup breaks the chain. Refused operations in setup 1 do not break it; their material is simply still there. The setup inspector's "Starts from" row must state which case applies.

**What each state shows**

| State | Path | Stock | Play |
|---|---|---|---|
| Generated | Its own | Before it | On |
| Refused (10c) | None | What it would meet, labelled | Off, "No path" |
| Disabled | None | What it would meet, labelled "Off" | Off |
| No strategy, or check failed | None, or its path | None if there is no check; the part is shown instead | Off |
| Panel open, nothing applied (11) | Current | Current, see-through | On; a picking panel returns it to the start |
| Planning after Apply (11b) | Old, grey | Old, see-through, "from before your change" | Off |
| Planned, check running | New | None yet; the part is shown | Off, "Checking" |
| Checked (11c) | New | New, solid | On |

For refused and disabled operations the moment is derived by the client: the end of the last earlier operation in the setup that has a path, or 0:00. The planner's own incoming stock is a separate calculation from the simulation, so the two can differ slightly.

**Stale, precisely.** The stock before operation E is unchanged only if the stock box, part, frames and tools are unchanged, and every earlier operation in the setup, and the result of earlier setups, is unchanged. The server states this only after planning (`planning.source: "reused"`), never during. So while planning, nothing is shown as current: old stock and path stay only as grey, see-through, labelled context, for position. Solid stock returns when the new revision's volume has loaded. Showing the old stock as current as soon as the plan returns is possible under that rule, but it saves only the check (0.25 to 0.9 s) and adds a correctness claim. Not recommended.

### What stock at rest costs

Mold sample, M4 Max, headless browser on Metal, median of five:

| | 192 | 384 |
|---|---|---|
| Size, uncompressed as sent today | 6.9 MB | 54.3 MB |
| Voxel on 114 mm stock | 0.59 mm | 0.30 mm |
| Server builds the volume, once per revision | 16 ms | 92 ms |
| Download and decode | 13-19 ms | 33-40 ms |
| Upload to GPU | 126-146 ms | 527-674 ms |
| zlib level 1 (measured offline, not sent today) | 0.44 MB | 2.3 MB |

- **Another operation, same setup: 5 to 10 ms, one frame.** No request. Already instant.
- **Another setup:** 750 ms the first time, 45 to 50 ms when cached, at 384.
- **After an edit:** the volume must be reloaded: about 0.2 s at 192. The manifest is 1.6 MB, 5 to 21 ms.
- The browser drops its volumes on every job revision, so accepting a note reloads them although the plan did not change.

**Recommended:** load 192 for the selected setup as soon as the check finishes; replace it with 384 when idle; load other setups at 192 in the background; key the cache by plan revision. 54 MB stays in GPU memory for each setup kept at 384, so keep only the selected one at 384. The 384 upload can hitch a frame for over half a second; upload it in slices, or wait for a pause. Compression matters only over a network. Nothing new is required from the server.

### Where this is worse

- The picture is narrower: 850 px beside tree and inspector against 1109 px on today's Simulate, at 1440.
- All setups' toolpaths can no longer be seen at once.
- Solid stock hides the part's target surfaces at rest; they are seen by opening a panel or hovering a row.
- Edits take the stock away for the planning time, up to 11 s on this small part.
- Every edit now downloads stock even if no one looks: 6.9 MB, then 54 MB when idle.
- Planning (11b) needs a new kind of state, and it is the part most likely to go wrong.

**Narrow windows** (not mocked). Below 1000 px the caption's tool position is dropped. Below 760 px: viewport, timeline, tree, inspector; the timeline keeps Play, track and time.

### Readiness, acceptance and posting

Assumptions: one job revision at a time; the server decides whether a check is current; the browser may miss or receive events late.

- **Correctness.** (a) Stock, playhead, findings, times and paths labelled current all come from one plan revision. (b) Posting needs a current check and no blocker, enforced by the server; unchanged. (c) The stock caption names operations missing from it, because the stock is as if they were skipped. (d) Only the selected setup's frame is used for findings, which today is ensured only on Simulate (`ui.js` `simulationProblems`). (e) A later setup says when it starts from its box. (f) A pick records a part face, never a stock surface.
- **Availability.** If the stock or GPU path fails, paths over the part, timeline and tool playback still work, and editing never waits for stock. A failed check shows Run verification in Readiness details.
- **Operational.** Stock at rest, single-operation play, old → new times, resolution upgrade, cache kept across revisions with the same plan.
- **Misuse safeguards.** Play never changes the selection, so an edit cannot land on an operation that happened to be playing. Playback is disabled, not hidden, when out of date. No acceptance control on the timeline. Optional: a "not played since this plan" note in Post; I would not add it.

The readiness bar keeps its place and wording and stays the only answer to "can I post".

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
| Stock at any moment | Yes | Volume per setup | Simulate step only | UI: load after check, at rest |
| Path inside stock drawn faintly; see-through stock | - | - | Shader has no transparency; lines are depth-tested | UI |
| Selectable setup, setup inspector | - | Setup data exists | Heading only | UI |
| Whether a setup starts from the previous result | Yes | Only a note when it does not | Note in list | Server field, or read the note |
| One-operation playback | Start and end per operation | Manifest `ops[].t0,t1` | Jump only | UI |
| Stock a refused or disabled operation would meet | - | No `t0` without a path | None | UI derives it |
| Playhead mark in the tree | - | Operation per segment | No tree on Simulate | UI |
| Finding on row, timeline, inspector | Contact and gouge, with time | `problems[]` | Row `!`, marker, Simulate list | UI |
| What was replanned | Reuse per operation | `op.planning.source` after the plan | Hidden hint | UI; per-operation progress needs server |
| Out-of-date state | - | 409 on old revisions | Simulation cleared, paths unmarked | UI |
| Volume cache across equal plans | - | `planRevision` | Cleared on every job revision | UI |
| Compressed volume | - | Sent uncompressed | - | Server; optional |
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
6. **Stock at rest: before the operation (09, recommended), or after it as Fusion appears to do (09c)?**
7. **Stock solid with the path drawn faintly inside (recommended), or see-through all the time?** Solid reads better as remaining material; see-through always shows the part.
8. **One setup shown at a time** follows from this model. Is losing the all-setups view acceptable? Recommend yes.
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
| 12 | Simulation state independent of the step, no visual change | `app.js`, `workbench.js`, `ui.js`, `views.js` | None; replace every `step === 'sim'` with one predicate; findings' frame keyed to the display setup | `simulation.test.mjs`, `simulation-setups.mjs`, `session.mjs`: a saved Simulate step reopens as Toolpaths | M |
| 13 | Stock loading: 192 after check, 384 when idle, cache by plan revision, other setups in background | `app.js`, `simulation.js`, `viewport.js` | None | Note acceptance reloads nothing; a newer revision cancels loads; one setup at 384; `playback-perf.mjs` | M |
| 14 | Setup selection and setup inspector; one setup shown (08) | `workbench.js`, `views.js`, `app.js`, `workbench.css` | `startsFrom` per setup, or use the existing note | `simulation-setups.mjs`: switching cancels loads; "Starts from" in both cases; keyboard selection of the row | M |
| 15 | Operation focus, timeline and Play in place (09, 09b, 08c) | `app.js`, `views.js`, `simulation.js`, `simulate.css` | None | Stock at `t0` equals full playback at that time; ends at `t1`; selection change mid-play; camera unchanged; refused and disabled moments; 1000 and 760 px | L |
| 16 | Path through stock, see-through stock and picking (11) | `viewport.js`, `app.js` | None | Pick over stock returns the part face; panel open and close restore; rest with GPU path unavailable; software fallback | M |
| 17 | Findings on focus (10, 10b, 10c); move Simulate's inspector contents; remove the tab | `views.js`, `ui.js`, `app.js` | Uses slice 1 for refusals | `problems.test.mjs`: timed, untimed and other-setup findings; no other operation's finding while one is focused; accept unchanged; `post.test.mjs` | M |
| 18 | Out-of-date state and old → new (11b, 11c) | `workbench.js`, `app.js`, `viewport.js`, `views.js` | None; per-operation progress later | Late event, failed plan, failed check, two quick edits, undo and added operation during planning: never solid or playable while stale | L |
| 19 | Same total in tree and timeline (F13) | `cam-server/src/simulation.rs`, `views.js` | Manifest reports tool-change time, or tree labels it | API test: totals reconcile | S |

**Size against the first draft:** still eight slices, two L and one S. Gone: switch, chip and second row. New work: 13 and 16. The old scope and setup slices are now 14 and 15.

**Effect on 0-11.** 1, 5, 6, 8, 9 and 11: none. 2: its tree text and jump are reused by 17, so do 2 first. 3, 4, 7 and 10 open picking panels: build them after 16. 0: add F12 only if 18 is declined.

Revised order: 0, 1, 2, 12, 13, 14, 15, 16, 3, 4, 5, 17, 18, 19, then 6 and 7, 8, 11. Ship 13 to 18 together or behind a setting: the tab must not disappear until 15 to 18 work. Slices 9 and 10 wait for `wp30` to reach main. Slices 0 and 1 are the most valuable; 2 depends on 1.

## Not verified

- A real collision, gouge or rapid finding: the planner refused every attempt (6 mm stickout, clearance at Z−8, depth limit Z−12) on the mold job. Screens 10 and 10b are illustrative; their stock and tool are real, the finding is not.
- GPU memory with several setups, behaviour on a large part, a slow GPU, a network. All measurements are two small samples on one fast Mac.
- See-through stock and the path inside it were patched into a scratch copy of the viewport for the captures; frame time with them was not measured. The boundary rectangle (11, 11b) and entry cutter (10c) are drawn.
- Setup transfer was observed only for the manifold; the refusal cases were read. No setup 2 is mocked.
- A rotary job in Machine view inside Toolpaths.
- Whether an operation before the edited one can ever change. In the boundary edit the server reused only operation 1, the one before it that has a path.

- F2's cause, and why `face-17` with `face-28` plans while `face-26` alone does not.
- `-90°` for A in screen 05 is a sign example for a table rotation about +X, not a machine fact. The real sign comes from the machine profile.
- Behaviour of indexed orientation: branch `wp30` was read only in its UI and server diff, not run, so screens 05 and 05b remain layout proposals.
- Whether the D register must also be cleared for other operations using the same tool with computer compensation.
