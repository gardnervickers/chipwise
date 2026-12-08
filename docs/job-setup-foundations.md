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

**Stock.**

```
SetupStock =
  | Previous                                   // what the earlier setups leave (not allowed on the first setup)
  | Box { size: Relative{ +X,-X,+Y,-Y,+Z,-Z offsets in setup axes } | Fixed{ size:[x,y,z], align: per-axis Min|Center|Max } }
  | Round { axis: X|Y|Z (setup axes), diameter: Relative{radial} | Fixed{d}, length: Relative{ends} | Fixed{l} }
  | Body { body: BodyId }                      // another solid in the STEP
```

- Correctness requirement: the blank encloses the part (checked as today; for
  a body, the part must lie inside the body's mesh, checked by bounds first
  and by the stock view's containment).
- `Previous` reuses the existing entry-stock chain (#176/#186). For a setup
  after the first, `Previous` is the default. Its picture is the simulated
  stock, so its preview is as slow as the simulation; the setup preview shows
  the previous blank outline until that is ready.

**Heights.** `SetupHeights { safe: f64, retract: f64 }` in setup Z above the
stock top. Ops read them as their default `Retract` and clearance slots; an op
override still wins. The linker stays in charge of safety (heights only raise
the transfer plane, as `engine/heights.rs` already says).

**Rotary.** `RotarySetup { line: RotaryLine (from a pick), a_positive:
Clockwise|CounterClockwise looking from the chuck }`. Zero on the line, as
today. Only on a machine with a rotary.

**Bodies.** `BodySelection { part: Vec<BodyId>, stock: Option<BodyId>,
fixtures: Vec<BodyId> }`. `BodyId` is the solid index in the STEP plus a
fingerprint (volume, bounds) so re-import can match it. Analysis and planning
see only the part bodies. A one-solid STEP selects it automatically; a
multi-solid STEP opens with no part body chosen and planning refuses until one
is.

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

- `POST /api/jobs/{id}/setups` body: `face` (default `top`) or `axes`, plus
  any edit key below and any setup setting (`origin`, `wcs`, `fixture`,
  `vise`, `note`, `rotaryAxis`, `fixtureClearance`). IDs are the face name,
  numbered when taken (`top`, `top-2`). The response's `setup` is the new
  setup's view.
- `PATCH /api/jobs/{id}/setups/{setup}` edit keys, applied in this order:
  `face`; `axes` (`{"z":{"direction":[..],"from":{"face":3}},"x":{..}}`);
  `z`, then `x` or `y`, each `{"pick":"face-3"|"edge-7"}` or
  `{"direction":[x,y,z]}` (a picked line points the way the axis already
  runs; a new Z keeps X, or another old axis, square to it); `flip`
  (`"x"|"y"|"z"`); `turn` (quarter turns about Z). Other keys are the
  setup's settings, as above.
- `DELETE /api/jobs/{id}/setups/{setup}`, body `{"withOps":true}` to drop
  its operations too.
- `POST /api/jobs/{id}/setups/{setup}/preview`: same body as PATCH, applies
  nothing. Returns `face`, `axes`, `frame {rotation, origin}`, `compass
  {x,y,z}` (model directions), `stock` and `part` boxes in the setup frame,
  and `snaps {stock, model}`: 27 points each, `{x,y,z: min|center|max,
  point: [model xyz]}`, and the job `rev`.
- `POST /api/jobs/{id}/setups/{setup}/auto-toolpaths`: adds the recognized
  operations for that setup (`keepEdited`, default true).

Not yet: an empty job on open (the job still starts with suggestions),
heights, body roles, re-import, and the client stock/origin settings still
use the workbench's existing keys.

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
