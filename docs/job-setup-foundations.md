# Job and setup foundations

Status: proposal, 2026-12-08. Owner: the "Build job and setup foundations"
thread. The visual flow belongs to the "Mock up the new job and setup flow"
thread; this note fixes the model and the API it calls.

The flow (Gardner): a new job starts empty. Pick a machine. Create a setup:
orient the model, make stock (box or round, fixed or relative, or an existing
body), set the WCS (stock point, model point, compass flips, picked
faces/edges for X/Y/Z). Then create toolpaths, with auto-create offered, not
forced. Agreed additions: body selection, re-import keeping ops linked,
per-side relative stock and stock carried from the previous setup, per-setup
workholding (#45, landed), the WCS number with snap points, per-setup safe and
retract heights, a rotary setup, undo.

No backwards compatibility: old drafts and job files are refused, not
migrated.

## 1. What exists today (main at 300aea76)

| Area | Today | Gap |
| --- | --- | --- |
| Job start | `Draft::new` fills settings with stock, origin, G54 and a machine. The planner always produces recognized operations ("suggestions"); deleting one only hides it (`Draft.deleted`). | Job is not empty; auto-created toolpaths are forced. |
| Machine | `settings.machine.profileId`, defaults to `DEFAULT_MACHINE`. | No "no machine yet" state. |
| Setup identity | `Setup.id == Setup.side`, one of six names. `add_setup` refuses a second setup on a side. | No free ids, no two setups with the same up direction (e.g. two vises at 90°). |
| Orientation | `plan.rs` `SETUPS`: six fixed rotations. X is fixed per side. Frames are keyed by side name across `plan_impl`. | No spin about Z, no compass flips, no orientation from a picked face/edge. |
| WCS origin | `Origin {reference, xy, z, x, y, custom, offset}`; X/Y/Z pick min/center/max of stock or part box; `custom` is a model point. | Works, but redundant (`xy` vs `x`/`y`, `z` mixes reference). No snapping to a picked vertex/edge/face point. |
| Work offset | `Setup.work_offset` plus a job-level `wcs` and `settings.wcs` for the first setup; the planner allocates blanks. | Three places own one value. |
| Stock | One job-level `Stock` with six shapes (`offsets`, `offset`+`perSide`, `size`, `box`, `explicit`, `bar`), in part (model) axes. Later setups start from earlier setups' cuts (`entry_stock`, #176/#186). | Not per setup; relative offsets are in model axes, not setup axes; no fixed bar length; no body-as-stock. |
| Bodies | `specify_core::part::load_bytes` loads every solid into one part; part-insight warns when there are several. | No body list, no choosing the part body, no other body as stock or fixture. |
| Re-import | None. Picks (`face-N`, `edge-N`) and op targets are STEP face/edge indices. `tool_axis::relink` re-derives directions on the same part only. | No replace-model; indices do not survive a changed STEP. |
| Heights | Per operation (`spec::heights`, `engine/heights.rs`). | No setup-level safe/retract that ops inherit. |
| Rotary | `Setup.rotary_axis: RotaryLine` from a face/edge pick (`rotary_plan::rotary_line`); zero is on the line. | No choice of A direction (sense). |
| Workholding | `Setup.vise`, setup-scoped fixture items, presets (#45). | None for this work. |
| Undo | Whole-draft snapshot stack (`sessions.rs` `push_history`), `/api/undo`, `/api/redo`. | Reuse as is. |
| API | `POST /api/jobs/{id}/setups` (side + fixture), `PATCH /settings` with `setupSettings`, `/suggest`. Every edit replans. | No setup CRUD by id, no fast preview that skips planning. |

Draft state is split three ways: `Draft.settings` (client JSON, owns the first
setup's origin and offset and the job stock), `Draft.setup_settings` (other
setups), and `engine: Job`. `Draft::prepare` reconciles them with `compat`
code. The rebuild collapses this: the engine `Job` is the single owner of
setups, and the draft keeps only edit bookkeeping.

## 2. Model

### Semantics and assumptions

- Model frame: STEP coordinates in mm. All saved geometry is in model frame
  or setup frame, named explicitly.
- A setup frame is a rigid transform: `p_setup = R (p_model - o)`, with `R`
  orthonormal and right-handed, `o` the work zero in model coordinates.
- Single-threaded edits per job (the session mutex); every edit is one undo
  step.

### Job

```
Job {
  step, bodies: BodySelection,           // which solids are part / stock / fixture
  machine: Option<MachineId>,            // None until picked; planning refuses without it
  setups: Vec<Setup>,                    // empty on open
  operations: Vec<Operation>,            // empty on open; each names its setup id
  tool_library, material, post, prefs, ...
}
```

### Setup

```
Setup {
  id: String,                 // free, unique; "setup-1", renamable label separate
  name: String,
  orientation: Orientation,   // tool axis Z and X in model frame
  origin: OriginPoint,        // where the zero is
  work_offset: WorkOffset,    // G54..G59.3, required, unique per job
  stock: SetupStock,
  heights: SetupHeights,      // safe, retract; ops inherit unless they override
  vise / fixture_clearance,   // unchanged (#45)
  rotary: Option<RotarySetup>,
}
```

**Orientation.** Two axes, each given by a model direction plus the pick it
came from:

```
Orientation { z: Axis, x: Axis }
Axis { direction: [f64;3], from: Option<Pick> }   // Pick = face-N | edge-N
```

`R` rows are `X' = unit(x - (x·Z)Z)`, `Y = Z × X'`, `Z`. A compass flip negates
one axis and fixes the third to keep the frame right-handed (flip X negates X
and Y; flip Z negates Z and Y). "Pick a face for Z" uses the planar face's
outward normal (`tool_axis::direction`); "pick an edge for X" uses the edge
direction pointed toward the current X. Picking Y sets X = Y × Z.

- Correctness requirement: `R` is orthonormal and right-handed, and Z is not
  parallel to X. These are checked at the edit; a degenerate edit is refused.
- Design choice, first version: Z and X must each lie along a model axis
  (the 24 axis-aligned frames). The planner's stock and part boxes, the
  `SETUPS` feature-to-setup mapping and the integer rotation output assume it.
  A non-aligned pick is refused with "tilted setups are not supported yet;
  tilt the operation instead" (per-op tool orientation already exists).
  Tilted setups are a separate issue. This is a scope limit, not a protocol
  requirement.
- The pick is kept so re-import can re-derive the direction (as
  `tool_axis::relink` does for ops).

**Origin.**

```
OriginPoint =
  | Box { of: Stock | Model, x: Min|Center|Max, y: ..., z: ... }   // 27 snap points, in setup axes
  | Pick { pick: Pick, at: Centroid|Start|Mid|End|Center }          // a face centroid, edge point, circle centre
  | Model { point: [f64;3] }                                        // typed coordinates
plus shift: [f64;3] in setup axes
```

`Box` covers stock point and model point (corners, edge midpoints, face
centres, centre). `Pick` covers "click a vertex/edge/hole". This replaces
`Origin {reference, xy, z, x, y, custom, offset}`.

**Stock.** As built (74a57a1f), the job's blank in model coordinates:

```
Stock =
  | Relative { xMin, xMax, yMin, yMax, zMin, zMax }      // part box grown per side
  | Fixed    { size: [x,y,z], place: [center | {fromMin:d} | {fromMax:d}; 3] }
  | Bounds   { min, max }                                // e.g. a stock body's bounds
  | Round    { axis: x|y|z, diameter: {fixed:d}|{grow:g}, length: {fixed:l}|{grow:ends} }
```

The UI shows the six relative offsets in the current setup's axes and maps
them to model sides; the stored blank does not move when a setup is turned.
A setup after the first starts from what the earlier ones leave (entry
stock, #176/#186). Any kind is allowed on a rotary (4th-axis) setup: round,
box, body or the previous setup's stock (Gardner, 2026-12-08).

- Correctness requirement: the blank encloses the part (checked; for a body,
  by bounds first and the stock view's containment later).

**Three pick slots, unset = generated** (Gardner, 2026-12-08). A setup flow
has one pick each for the part, the stock and the fixture:

| Slot | Picked | Unset (generated) |
| --- | --- | --- |
| Part | one body | the STEP's only solid; a multi-solid STEP asks |
| Stock | a body (`Bounds` from it now, its mesh later) | `Relative` 2/2/2/2/1/1 around the part |
| Fixture | a body | the default vise sized to the stock (`Setup.vise` unset) |

`BodySelection { part: Option<BodyId>, stock: Option<BodyId>, fixture:
Option<BodyId> }`; one part body, since the UI picks one.

**Heights.** As built: `Setup.heights { clearance, retract }`, each an
operation-style height `{from, offset, point?}` along setup Z, `from` one of
`stockTop`, `modelTop`, `selection` (a picked point, e.g. on a face, in
`point`) or `origin` (the work zero). Clearance is the safe height. An
operation's own clearance or retract wins; slots it leaves automatic take
the setup's. Set with `PATCH .../setups/{id}` `{"heights":{"retract":{..}}}`
(each key replaced, null clears). The linker stays in charge of safety
(heights only raise the transfer plane, as `engine/heights.rs` says).

**Rotary.** `Setup.rotary_axis: RotaryLine` from a face/edge pick (exists),
zero on the line. A-direction convention: the line's direction points from
the chuck toward the tailstock (+X on the sample machines), and +A turns by
the right-hand rule about that direction, i.e. counter-clockwise seen from
the tailstock end looking toward the chuck. The setup stores
`aSense: positive | negative` against that convention. A "4th axis" switch
in the UI sets the rotary line and, by default, round stock along it.

**Bodies.** `BodyId` is the solid index in the STEP plus a fingerprint
(volume, bounds) so re-import can match it. Analysis and planning see only
the part body.

**Re-import.** `PUT /api/jobs/{id}/model` with a new STEP. Faces and edges in
the new file are matched to the old by kind, normal/axis, centroid and area
(tolerance 0.01 mm / 1e-4 rad), producing an old→new index map. Every pick
(setup orientation, origin, rotary line, op targets, op tool axes) is
rewritten through the map. Unmatched picks keep their last resolved value and
the op or setup is flagged "re-pick this face". This is the minimal correct
behaviour: nothing silently retargets to a different face.

## 3. API (for the mockup thread)

All bodies JSON. Every mutating call is one undo step, returns the job's
new `rev` and the resolved setup(s), and does not plan toolpaths. Planning
starts only on toolpath edits or an explicit plan.

| Call | Purpose |
| --- | --- |
| `POST /api/jobs` (STEP) | Open a part. Returns an empty job: no machine, no setups, no ops, and the body list. |
| `GET /api/jobs/{id}/bodies` | Solids: id, name, volume, bounds, role. |
| `PUT /api/jobs/{id}/bodies` | `{part:[ids], stock, fixtures:[ids]}` |
| `PUT /api/jobs/{id}/machine` | `{profileId}` |
| `POST /api/jobs/{id}/setups` | Create from a partial setup; unspecified fields take defaults (Z up = +Z model, X = +X model, origin stock top min-min, next free G5x, stock relative 2/2/1, or `Previous` after the first). Returns the resolved setup. |
| `PATCH /api/jobs/{id}/setups/{setup}` | Partial edit of any field above, e.g. `{"orientation":{"z":{"pick":"face-12"}}}`, `{"orientation":{"flip":"x"}}`, `{"origin":{"box":{"of":"stock","x":"min","y":"max","z":"max"}}}`, `{"stock":{"round":{...}}}` |
| `DELETE /api/jobs/{id}/setups/{setup}` | Refused while ops use it unless `?withOps=true`. |
| `POST /api/jobs/{id}/setups/{setup}/preview` | Same body as PATCH, applies nothing, returns the resolved frame. For live drag/hover; target under 20 ms. |
| `POST /api/jobs/{id}/setups/{setup}/auto-toolpaths` | Opt-in: add the recognized operations for this setup. |
| `PUT /api/jobs/{id}/model` | Re-import; returns the match report (matched, moved, unmatched picks). |
| `/api/undo`, `/api/redo` | Unchanged. |

Resolved setup (what the viewport draws):

```
{ id, name, workOffset,
  frame: { rotation: [[...],[...],[...]], origin: [x,y,z] },   // model frame
  axes:  { x:[..], y:[..], z:[..] },                            // model-frame unit vectors for the compass
  stock: { kind, box?: {min,max} (setup frame), round?: {start,end,radius} (model frame), body? },
  snap:  { stock: [27 points], model: [27 points] },            // model frame, for snap markers
  heights: { safe, retract },
  problems: [ "Pick a planar face or straight edge", ... ] }
```

### Built so far (2026-12-08)

- `POST /api/jobs/{id}/setups` body: `faceUp` (default `top`) or `axes`, plus
  any edit key below and any setup setting (`origin`, `wcs`, `fixture`,
  `vise`, `note`, `rotaryAxis`, `fixtureClearance`). IDs are the face name,
  numbered when taken (`top`, `top-2`). The response's `setup` is the new
  setup's view.
- `PATCH /api/jobs/{id}/setups/{setup}` edit keys, applied in this order:
  `faceUp`; `axes` (`{"z":{"direction":[..],"from":{"face":3}},"x":{..}}`);
  `z`, then `x` or `y` (or `x` and `y` together, Z = X × Y), each
  `{"pick":"face-3"|"edge-7"}`, `{"points":[[x,y,z],[x,y,z]]}` (from the
  first toward the second) or `{"direction":[x,y,z]}`. A planar face gives
  its normal; a cylindrical or conical face, a straight edge or a circular
  edge gives its axis, so a part with only curved surfaces orients by its
  round faces. A picked line points the way the axis already runs; a new Z
  keeps X, or another old axis, square to it. These cover Fusion's
  orientation options: model orientation (`faceUp`), Z axis/plane and X,
  Z and X axes, X and Y axes, and a typed coordinate system (`axes`);
  `flip`
  (`"x"|"y"|"z"`); `turn` (quarter turns about Z). Other keys are the
  setup's settings, as above.
- `DELETE /api/jobs/{id}/setups/{setup}`, body `{"withOps":true}` to drop
  its operations too.
- `POST /api/jobs/{id}/setups/{setup}/preview`: same body as PATCH, applies
  nothing. Returns `faceUp`, `axes`, `frame {rotation, origin}`, `compass
  {x,y,z}` (model directions), `stock` and `part` boxes in the setup frame,
  and `snaps {stock, model}`: 27 points each, `{x,y,z: min|center|max,
  point: [model xyz]}`, and the job `rev`.
- `POST /api/jobs/{id}/setups/{setup}/auto-toolpaths`: adds the recognized
  operations for that setup (`keepEdited`, default true; `skip`: IDs from
  the dry run to leave out).
- `GET /api/jobs/{id}/setups/{setup}/auto-toolpaths/preview`: the dry run,
  `{rev, setup, suggested:[{id, kind, name, features, faces}]}`, adding
  nothing (#206).

- Opening a part (`POST /api/jobs` multipart with only `file`) gives an
  empty job: no setups, nothing planned. A multipart field
  `autoToolpaths=true` opens it the old way, with setups and suggested
  toolpaths for every face it cuts (the samples still open that way). A
  setup created in an empty job offers no toolpaths until
  `.../auto-toolpaths` (`Setup.suggest`). In the engine a job with no
  setups plans nothing (#190). An upload that asks for automatic
  toolpaths first requests setup suggestions through
  `Planner::with_suggested_setups`.

- A zero can sit on a picked feature: setup origin `{"pick":"face-3"}` (or
  `edge-7`) puts X0 Y0 on its centre (a hole's centre line, a planar face's
  centroid, a round edge's centre, a straight edge's middle); Z0 still
  comes from `z`. The pick is re-derived every plan, so the zero follows the
  hole when the part changes.

- Bodies (#191): `GET /api/jobs/{id}/bodies` lists the part's solids
  (`id`, `faces`, `bounds`) and the job's `selection`; `PUT .../bodies`
  assigns the string body IDs to the part, stock, and fixture roles for the
  job. Before the first setup, the workbench asks for a part if multiple
  solids in the same product remain unassigned. Faces keep their numbers
  when a solid is picked within a product. Selecting another product of a
  STEP assembly as the part uses the model comparison and re-import flow.

- Re-import (#192): `POST /api/jobs/{id}/model`, multipart `file` and
  optional `apply=true`. Faces are matched by kind, area, radius and
  direction: in place (same centroid) or moved (the one alike face left,
  nearest, with no tie); edges by their ends and middle. The response's
  `report` has `size {before, after}` (the part's bounding-box size in the
  model frame), counts of kept, moved and lost faces and edges, the old
  face numbers `faces.movedIds` and `faces.lostIds`, and lists `detached`
  setups and operations (each with the picks it lost). Setup axes, zero
  picks, operation targets, chains and tool axes are renumbered; a pick
  with no match keeps its number and is listed, never moved to another
  face. With `apply=true` the job opens on the new model as a new job
  (`jobId`); the old one is untouched, so going back is opening it.
  Suggested toolpaths whose geometry changed are recognized afresh, so
  edits made to them do not carry over.

- Machine first (#196): an empty job opens with `settings.machine.profileId`
  null. It plans nothing until it has setups, and creating or planning a
  setup without a machine is refused ("Pick a machine for this job before
  planning its setups"). `PATCH /settings {"machine":{"profileId":...}}`
  picks one.

- Tilted setups (#195): any right-handed frame is accepted; axes within a
  millionth of a model axis snap to it. The planner holds the blank as the
  box round it in the setup's frame, which is larger than the blank, so a
  tilted setup faces and clears some air (conservative). Recognized
  suggestions are only made for features square to the setup; operations
  the operator adds plan as usual. Tight oriented boxes are a follow-up.

- Workbench stock setting `{"mode":"cylinder","axis":"x|y|z", ...}` takes
  either `"diameter"` (fixed) or `"grow"` (radial allowance round the part,
  `Size::Grow`, so it follows a changed model), plus `"ends"` (per end) or
  `"height"` (fixed length).

- 4th-axis setups (#205): `PATCH .../setups/{id}` `{"threeAxis":true}`
  holds the part still even on round stock (no turning line, zero not
  seated on the bar; clears the setup's rotaryAxis). `{"chuck":{...}}`
  (null clears) holds a turning setup in a chuck: `diameter` 125, `length`
  60 behind the stock's chuck end, `grip` 10 into the stock, `stickOut`
  25 beyond the jaws, `tailstock` false, `tailstockDiameter` 40 and
  `tailstockLength` 80 beyond the other end (defaults in mm). The live
  centre tapers to the stock. Planning refuses a chuck on a setup that
  does not turn and refuses a vise and a chuck together.

- On a single table A, the setup's Y0 and Z0 are the rotation line.
  The profile's original pivot locates the chuck in the machine body
  model. Work coordinates use the touched-off line through Y0 Z0 for
  both pivot posting and TCP. X0 defaults to the stock end opposite
  the chuck. An explicit end or middle and any axial shift remain the
  setup's choices when the stock or chuck changes.

- A+ sense is a machine setting: the profile's rotary `sign` (1 = right
  hand about its axis), reported as `settings.rotarySignStatus {value,
  source: machine|job, verified}`; profiles are unverified until measured
  on the machine. `PATCH /settings {"machine":{"rotarySign":-1}}` states
  it for the job. Per setup, `{"rotaryReversed":true}` turns the part end
  for end (the rotary line or bar axis runs the other way, so the chuck
  end swaps).

Not yet: the client stock/origin settings still use the workbench's
existing keys, and the first setup's zero and work offset still live in
the job settings (#194, waits for the new setup panel).

## 4. Slices (side branches, in order)

1. **Setup model core** (chipwise-cam): `Orientation`, `OriginPoint`,
   `SetupStock`, `SetupHeights`, free setup ids; resolve to a frame; planner
   frames keyed by setup id instead of side. Drop `side`, `SETUPS` names,
   job-level `stock`/`wcs`/`origin`, `Draft.settings` stock/origin/wcs,
   `setup_settings`, `compat`. Coupon tests on the resolver.
2. **Empty job and opt-in toolpaths** (cam-server): open gives an empty job;
   machine unset until picked; suggestions only via `auto-toolpaths`.
3. **Setup API** (cam-server): CRUD + preview above, server tests only for
   what the server adds.
4. **Bodies**: body list from the loader, part/stock/fixture roles, body stock.
5. **Re-import**: face/edge matching and pick rewrite.
6. **Heights and rotary sense**: setup defaults read by op heights; A sense
   into the post's rotary mapping.

Deferred to issues: tilted (non axis-aligned) setups; body-as-fixture
collision meshes beyond bounds; re-import of a changed body count.
