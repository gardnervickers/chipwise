# Selection, limits, tool axis, wear and refusals: design plan

Mockups: `*.html` (PNG in `screens/`). For sign-off before any product code changes.
Dashed purple tags and the purple strip are reviewer notes, not UI. "server" and "engine" mark controls that
cannot work today. Facts were checked on commit `e6c341a`, partly by driving a scratch server with the mold sample.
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

**Fork, one only.** 03 (focused panel, recommended) or 03b (expand in place). In 03b the panel pushes feeds off-screen and two editors can be open at once. 03 gives picking and Apply a clear boundary.

The only theme in `cam/web-next` is dark, with a light viewport field. No light theme exists, so none is mocked.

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

Order: 0, 1, 2, 3, 4, 5, then 6 and 7 together, then 8, then 11. Slices 9 and 10 wait for `wp30` to reach main. Slices 0 and 1 are the most valuable; 2 depends on 1.

## Not verified

- F2's cause, and why `face-17` with `face-28` plans while `face-26` alone does not.
- `-90°` for A in screen 05 is a sign example for a table rotation about +X, not a machine fact. The real sign comes from the machine profile.
- Behaviour of indexed orientation: branch `wp30` was read only in its UI and server diff, not run, so screens 05 and 05b remain layout proposals.
- Whether the D register must also be cleared for other operations using the same tool with computer compensation.
