# Chipwise CAM local API

Start the workbench with `chipwise-cam serve --host 127.0.0.1 --port 8737`. The browser UI at `/` and the JSON API use the same loopback origin. Lengths are millimetres, angles are degrees, feeds are mm/min, and cycle times are seconds.

A job identifies one editable document. Two jobs created from the same STEP
have independent revisions, settings and history. The server reuses STEP
recognition and its mesh by SHA-256. The job's `planRevision` identifies the
revision that built the current plan and is null while planning is pending.
Workspaces cache same-input canonical plans in `.chipwise-cache/plans-v2`.

Each planner caps its in-memory stock replay cache at 25% of the available RAM
at construction, with a 512 MiB floor and a 4 GiB ceiling. Linux uses
`MemAvailable`, and macOS estimates availability from free, speculative and
inactive pages reported by `vm_stat`. If that reading is unavailable, the cap is
512 MiB. Set `CHIPWISE_STOCK_CACHE_MB` to an explicit whole number of MiB to
override the automatic limit. Zero disables replay retention. Invalid values
fall back to automatic sizing. `CHIPWISE_CAM_TIMINGS=1` logs the selected cap.

The strategy registry is the sole planner. A setup's program consists of
canonical toolpaths in operation order. `GET /api/next/kinds` returns the
registered native IDs. The production registry supplies `facing`,
`outside_profile`, `trace`, `parallel_finish`, and `waterline_finish`.
Enabled operations without a strategy report `no strategy available yet for <kind>`.
Job editing, tool and cutting-data resolution, and geometry remain available.

The snapshot exposes `programEmpty` and `programMessage` so clients can render
`no toolpaths yet: no strategies are available`. An empty program also carries
this reason as a job-level readiness blocker.

`readiness.state` is `blocked` when the current revision has any known blockers.
With no blockers, it is `checking` while planning or verification is pending,
`incomplete` when both have settled and machining coverage remains unfinished,
and `ready` when both have settled and the nonempty program has full coverage.

Stock left on the part is not reported: the stock view shows it, and it may
be meant. It never changes `readiness.state`, and it is in neither `/issues`
nor the setup sheet. `incomplete` means a toolpath is switched off or not in
the program. A hole the part means to be threaded (an authored thread, or a
tap drill's diameter) whose thread the final stock shows was not cut is one
note in `/issues` (`kind: "left"`, `target.faces`).

## Revisions and failures

Send the last observed revision in `If-Match: "3"` on a write. JSON writes also accept a top-level `rev` field. A supplied stale revision returns **409** with `details.rev` set to the current revision. Omitting both is an unconditional write. A job publishes derived results for its current revision. An authoring response returns the committed revision's snapshot even if a second write has already advanced the job. The workbench serializes edits and refreshes the plan before retrying a queued write after **425** or a revision conflict.

Successful authoring mutations advance the revision, including undo and redo. Verify and post use the current revision and create no authoring revision. Mutations include a `changed` summary. For authoring mutations it includes the recalculated operation count, operations with no tool, and before/after cycle estimates. Invalid operation parameters can be saved and appear with an explanation in the snapshot.

Errors are JSON `{"error":"message","details":null}` unless an HTTP extractor rejects the request before routing. **404** means the job or resource is unknown, **422** means invalid input, and **425** means the dependent plan or verification is still in progress. Internal errors use **500**. Uploads are limited to 32 MiB per STEP and JSON requests to 2 MiB.

## Operation previews

A preview is a temporary copy of one job revision. Use its own job ID for reads, events, operation edits, tool changes, undo and redo. It plans and verifies like a job. Job-wide changes, posting and export return **409**. The workspace and recent jobs never include previews.

| Request | Input | Result |
| --- | --- | --- |
| `POST /api/jobs/{id}/preview` | Original revision in `If-Match` or JSON `rev` | `{jobId,rev,baseId,baseRev,job}` for the copy |
| `POST /api/jobs/{id}/preview/apply` | Original `If-Match` and JSON `{jobId,rev}` naming the copy and its latest revision | A normal mutation response on the original, closing the copy |
| `DELETE /api/jobs/{previewId}/preview` | No body | **204** closes the copy and leaves the original unchanged |

Apply checks both revisions and the copy's origin. A mismatch returns **409** without overwriting either job. Opening and applying require the original revision (**428** if omitted). A changed preview becomes one undo step. Applying unchanged inputs leaves the revision and history alone. Applying while planning is allowed. Check the resulting plan and verification status separately.

Follow the copy's event stream while editing. The server can reclaim unattended copies after 30 minutes idle or under its retention limit of four previews. Closed or reclaimed copies return **404**.

## Jobs, events, and geometry

| Method and path | Request | Response |
| --- | --- | --- |
| `POST /api/jobs` | Multipart with a STEP `file` and optional `saved` field containing a draft as JSON. JSON bodies accept `{"sample":"bracket"}` or `{"saved":draft}`. Samples are `bracket`, `manifold`, and `mold`. | **202** `{jobId,rev:1,progress,changed,eventLogEnabled}` |
| `GET /api/jobs/{id}` | | Current job snapshot |
| `POST /api/jobs/{id}/model` | Multipart STEP `file` or assembly `product` index, optional `apply=true` | `{report,preview:{model}}`, plus a new `jobId` and `progress` on apply |
| `GET /api/jobs/{id}/events` | | SSE carrying unnamed JSON messages |
| `GET /api/jobs/{id}/mesh?what=part\|stock\|fixtures` | Defaults to `part`. Optional `setup`. | Self-contained GLB, with STEP face and edge IDs on part mesh nodes |
| `GET /api/jobs/{id}/features` | Optional `setup`. | Array of `{id,kind,name,faces,z,size,dia,depth,tags}` records, with geometric properties where available |
| `GET /api/jobs/{id}/toolpaths?ops=1,2` | Optional comma-separated display operation numbers and `setup`. | `{ops:[{id,segments,kinds,lineMap,motions,toolAxis}]}`. The empty response is `{ops:[]}`. |
| `GET /api/next/kinds` | | Array of registered operation kind IDs, including `swarf_finish` |
| `POST /api/jobs/{id}/ops/{op}/next/plan` | Optional `If-Match` revision | `{rev,toolpath,gates,gatesReason}` with `swarfDeviation` for planned swarf operations. Unsupported kinds return **422** with `details.kind`. |

Imports receive a job ID and queue for the planner when its worker is occupied. Follow the job's event stream for progress.

Model coordinates use the STEP document frame in millimetres. The selected
product's first occurrence is machined. Other occurrences share that frame
and can serve as stock or fixtures. The bodies response marks additional
occurrences with `canMachine:false`. A product change loads its first
occurrence. Missing or ambiguous assembly placements fail import.

When that occurrence has a nonidentity placement, a saved job records
`step.frame:"document"` under the engine job. Opening an older job with
setups, operations or body selections for that product requires recreating
them against the placed model. Its STEP checksum alone cannot distinguish
coordinates authored before placement was applied.

Model comparison reports `faces` and `edges` in the original model's numbering.
Each has `kept`, `moved` and `lost` counts. Resized selections are counted
separately by the length of `resizedIds`. Empty ID lists are omitted.
`detached` identifies the owner by `kind` and `id` and lists the affected
`picks`. A lost body role can be cleared. A lost geometry pick, including
one on a disabled operation or held from a previous method, makes `canApply`
false. Applying then returns **422**. The original job stays intact.

Across STEP revisions, a translated face needs matching boundary curves.
Circular edges can be resampled without changing their analytic trim. A
resized straight edge can follow the intersection of two matched planes
when that edge is unique on both models. Repeated indistinguishable
features, split edges and changed circular seams can require a new pick.

A model change preserves chain direction and the start and end extensions,
including when the exporter reverses the underlying edge. An edge point keeps
its fractional distance along the selected edge. A closed loop's canonical
start vertex can change. A split edge or ambiguous correspondence requires
a new selection. Planning and verification run on the new job.

A snapshot has `jobId`, `rev`, `file:{name,sha256,size,bounds,modelBounds,featureCount}`, `settings`, `fixtures`, `setups`, and `readiness:{state,blockers,notes}`. The feature count covers recognized machining features. The features endpoint also includes faces and edges for geometry selection. A STEP or sample starts with no setups or operations. A saved document carries its authored selections and operations. Each setup has `id,name,side,time,ops`. Planned setups include `stockBounds` and `partBounds` as `{min,max}` in their own work coordinates. Operations have stable `id`, display number `n`, `kind,name,enabled,edited,status,reason,toolId,toolDescription,toolNumber,time,targets,params,readouts`. Generated operations report the deepest cutting Z in `zMin` and Z travel heights in `params.clearance` and `params.retract`, also in the setup frame. Generated operations supply their recognized features or faces in `targets` where available. Use `toolDescription` and `toolNumber` for display. Keep `toolId` and operation IDs for editing and targeting. User-facing diagnostics use operation names and tool descriptions.

An enabled operation in a current plan can carry `readouts.machiningTarget`.
It describes the objective resolved by the strategy for this setup, tool and
incoming stock. For example, a bore can have a modeled exit at Z−7 mm and a
stock exit at Z−10 mm before the opposite setup cuts its seat. These values
describe intent. Use the generated path for actual motion and simulation
for remaining stock.

The display object has `operation`, `setup`, `kind`, `tool`, `summary` and an
ordered `groups` array. Each group has an optional `label` and a `facts` array.
Facts have a display `label`, numeric or text `value` and optional `unit`.
Repeated sites share a group when their facts agree. Labels and summaries
are presentation text. Keep authored selections in `targets`. Discard
readouts when the revision changes or the plan is no longer current.

Whole-stock roughing can supply `readouts.machiningTarget.exterior`.
Its `requestedFloorZ` and effective `floorZ` are operation-frame levels
before the intentional `bottomAllowance`, in mm. The exterior tip target
`tipZ` includes that allowance once. `viseLimited` identifies a raised
exterior floor. Check grip depth and clearance in Workholding. A picked
pocket alone has no exterior objective. Compare `tipZ` with the linked
path in the same frame. `readouts.heights.used.bottom.z` describes the
whole operation and can include deeper interior cuts.

A generated Adaptive operation can carry a warning of kind
`adaptive_coverage`. Its `regions` list describes up to 128 significant
patches of stock the planner missed at scheduled levels, largest first.
`additionalRegions` counts any further significant patches. Each item has
a `reason`, display `text`, `areaMm2`, operation-frame `levelZMm` and an
optional part-frame marker `xyzPart` in mm. When the planner identifies a
single recognized bore section, `bore.center` gives its operation-frame XY
in mm and `bore.diameterMm` its nominal diameter. `no_ramp_room` means
the cutter can reach material at that level but lacks room for its entry
loop. `no_cutting_front` leaves the cause of the missing initial cut open.
The same opening can appear on several levels. Verify final stock in replay.

For a retained path with known omissions, `readouts.cutOmissions` includes
a `summary`, a section `count`, `causes` and the known `intervals`. Each
interval identifies a zero-based source `piece`, traversal `reversed`,
`start` and `end` as [curve index, fraction along the directed curve],
a refusal `code`, optional witness `xyzPart` in part mm and display `text`.
The piece end is [number of curves, 0]. Counts include these details.
There can be omitted sections without exact intervals. `tracesPart` is
a bounded sample of tool tips in part mm. Show separate dots. Neither
an empty interval list nor a refused operation proves complete coverage.

Planner warnings in `readiness.notes` carry a stable `warningCode` on each
target. An operation warning has `op`, a feature warning has `feature`, and
a job warning has neither. For grouped notes, read each entry in `targets`.
Replay targets carry `findingCode` alongside `problem` so a standalone
setup sheet can distinguish an uncut thread from ordinary residual stock.
The Issues list omits feature coverage records (`feature_skipped`) while
retaining diagnostics such as an unreadable thread depth on the same feature.
A `feature_roughing_limit` is an informational note about default planning
in the primary setup when that setup has roughing cuts. It can appear
alongside a dedicated finish and says nothing about the material that
remains after the program. Issues and the setup sheet omit this record.

Every snapshot operation also includes three fields from the strategy specs for
the final workbench choice, including draft edits and disabled operations.

| Field | Meaning |
| --- | --- |
| `holeCycle` | Display cycle family, one of `none`, `drill`, `peck`, `spot`, `tap`, `bore`, `counterbore`, `ream`, or `threadMill`. The setup sheet checks hole-exit clearance for `drill`, `peck`, and `tap` when the tool's tip goes below the stock. The cycle parameter and posted NC still provide their own cycle details. |
| `depthIsLength` | Boolean. A positive `params.depth` measures a length and is skipped when looking for a work-coordinate Z bottom. Some older client choices, including `drilling` and `tapping`, retain the Z fallback. |
| `profilesContour` | Boolean. The primary outside-profile choice is subject to the grip-limit warning. Any operation with `params.toGripLimit` enabled is also subject to the warning. |

The setup-sheet route builds a fresh snapshot from the current job, including
jobs restored from saved drafts. The offline report CLI can also open older
snapshot files with `--job`. For each missing classification field it applies
the historical client-kind rule.

An enabled operation with a planner refusal or an unavailable strategy
includes `refusal:{code,stage,title,detail,at?,actions}`. The original planner
message remains in `reason`. Codes are `entry_blocked`, `stock_too_large`,
`stock_section_limit`, `tool_clearance`, `empty_region`, `cutter_too_large`,
`motion_removed`, `wear_lead`,
`breakthrough_fixture`, `unreachable`, `no_strategy`, and `unspecified`
when the planner gives no specific cause. When supplied,
`at:{frame:"setup",xyz:[x,y,z]}` is in millimetres in the operation's owning
setup, including for indexed operations. Each action has a `label`. A `field`
opens an editor. A `patch` can be submitted as the body of
`PATCH /ops/{opId}` at the displayed revision.
For `breakthrough_fixture`, actions can open the fixture editor to clear the
exit or limit drill tip depth when a single shallower depth applies to the operation.

Each parameter appears as `{value,source,calc,valid,unit,message,suggested,reason,explanations}`
with optional values where available. Sources are `recipe`, `calc`, `override`, `job`
and `auto`. Display parameters use whole RPM and mm/min, hundredths of a
millimetre for lengths and tenths of a percent. Calculations and saved edits
retain full precision. Readouts include chip load, surface speed, material
removal rate and power when the calculator supplies them.

Readiness is `working`, `ready` or `blocked`. Blockers carry a `kind`,
`text` and a `target` that can point to an operation, field or verification
problem. Readiness counts a planner refusal once, including after verification.
Notes include a `count` and `targets` list. When a program has toolpaths, an
enabled operation without a strategy blocks posting until it is disabled or removed.

The event stream replays a bounded history for the current revision and
then follows live changes. Events include `{type:"phase",rev,phase,pct}`,
`{type:"rev",rev,state}` for `planning`, `ready` or `error`, and
`{type:"verify",rev,pct}`. The snapshot exposes
`verification:{pct,current}` and `history:{undo,redo}` for the server's next
action labels. If verification fails, `verification.error` carries the failure,
posting stays blocked, and the planned paths remain available. Run verification
to retry the check at the same revision. Re-read the snapshot after reconnecting and ignore events
older than the last applied revision.

During planning, an operation's `phase` event can be followed by
`{type:"target",rev,pass,op,target}` before any path is built. The target
has the same shape as `readouts.machiningTarget`. Show it as provisional
only for the matching job, revision, planning pass, operation and setup.
A retry can replace it. Clear provisional data on disconnect, plan failure
or publication and use the current snapshot when available. A cache hit
may provide only the retained readout.

During planning, `GET /built?rev=R` returns the current attempt's provisional
paths and refusals. Add `op` for a single operation. Each result has a
one-based sequence number `built`, increasing across retries within revision
`R`. Its `builtStart` is the first number of that attempt, also sent on
operation progress and live `built` events. Discard earlier attempts when
`builtStart` advances. To simulate a complete prefix through `N`, request
`/sim?rev=R&built=N` and use its volume URL. A positive `built` on simulation,
volume or load requests returns **409** once that prefix has changed or
the plan has been published.

Mesh, feature and toolpath requests accept an optional `rev` to read geometry
for the displayed job revision. A mismatch returns **409** with the current
job revision in `details.rev`.

The default meshes and display toolpaths use the first setup. Supply
`?setup=<id>` on mesh, features and toolpath routes to request another
setup in its work coordinates. Operation display numbers remain job-wide.
Each planned setup provides `frame:{originModel,rotation}` for transforming
model coordinates.

The toolpath endpoint streams a single JSON document. Display segments
encode little-endian float32 values in order `x0,y0,z0,x1,y1,z1`, as standard
Base64. Companion arrays carry motion kinds and playback metadata. The
display kind `lead` includes fed entries such as the straight approach from
outside stock to the first point of a cutting pass. The preview endpoint
returns one canonical toolpath in a version 1
`chipwise-toolpath` document. Gates are included when available.
Otherwise `gates` is null and `gatesReason` explains why.

### Diagnostic event log

`chipwise-cam serve --event-log-dir DIR` takes precedence over
`CHIPWISE_CAM_EVENT_LOG_DIR`. The default root is the workspace, or a
temporary directory for the server lifetime when no workspace is supplied.
Use an explicit directory to retain such logs across server restarts. The
value `off` disables logging. Each session appends to `<root>/<session_id>/events.jsonl`.
Workbench sessions use the job UUID, live Lab pages use `lab-<uuid>`, and API
errors outside a known job go to `_server`.

Each JSON line includes `version: 1`, server UTC epoch milliseconds in
`ts_ms`, `session_id`, `job_id`, `revision`, `source` (`server` or `client`),
and `event`. The job ID and revision are null for Lab and unassigned API
errors. Event-specific fields are flat. Operation indexes are one-based
display numbers. Seek move indexes are zero-based, and target time is in
seconds on the active replay clock.

| Events | Diagnostic fields |
| --- | --- |
| `plan_requested`, `plan_revision`, `plan_queued`, `plan_started`, `plan_completed`, `plan_failed`, `plan_superseded`, `plan_canceled` | Trigger, plan revision, reuse, failure stage and code, or replacement revision, as applicable. Cancellation records discarded plan work. Verification also records start, completion, failure and cancellation when a newer revision replaces an active check. |
| `op_generated`, `op_refused` | `op_index`, `stage`, and a refusal `reason` code |
| `job_state`, `job_state_published` | Poll and edit snapshots with planning, readiness and verification state, or the state published to SSE |
| `api_error`, `post_requested`, `post_completed`, `export_downloaded` | Route template and HTTP status, post eligibility and file count, or artifact kind |
| `plan_state`, `stuck_pending`, `refusal_shown` | Client state, pending duration in `elapsed_ms`, queue and planning flags, snapshot revision, or the displayed operation index |
| `seek_requested`, `seek_completed`, `seek_timeout`, `seek_failed`, `seek_superseded` | `seek_id`, `target_time`, `move_index`, `move_total`, `elapsed_ms`, `origin` |
| `load_error`, `render_error` | Allowlisted stage and optional HTTP status |

The browser uses the `eventLogEnabled` job snapshot or
`GET /api/event-log` configuration for Lab. It posts up to 32 events in a
16 KiB JSON batch to `POST /api/jobs/{id}/events` or
`POST /api/lab/events/{session}`. A valid batch returns **204**. The
server checks event types, fields and revision bounds before appending.
Logs hold up to 4 MiB per session, with browser writes stopping at 1 MiB
to leave room for server events. The server accepts up to 64 live Lab
session IDs per process. Entries use numeric measurements and allowlisted
labels. Job names, file names, arbitrary error text and geometry are excluded.

### Shop and job copies

The Shop holds reusable machine and tool definitions in the workspace's `shop.json`. Without a workspace these definitions last for the server process. A job records the chosen machine's base profile and limit overrides. Saving, renaming or removing a machine in the Shop leaves that job unchanged. Reapply a machine in the job to take its new settings. The base profile supplies its kinematics and must remain available.

Tool types marked **Job compatible** include flat, ball and bull nose end mills, face, chamfer and straight slot mills, single-form 60° thread mills, drills, spot drills, right-hand taps and reamers. The chosen strategy still decides whether it accepts that cutter. Tools marked **Library only** can be organized and edited in the Shop. For example, a turning tool or a segmented holder can be recorded there even though a milling job cannot use it directly. Custom form tools are planned. The [offline tool converters](tools/API.md) have a separate exchange format.

The tool library can hold more kinds of tools than the current planners can use. Only tools with a supported cutter representation can be copied into a job. The server checks the selected shop tool against the geometry and recipe the operator saw. If the tool changed or disappeared, refresh the library and select it again. A changed cutter receives a new job ID and T number. Repeating an identical choice reuses the job copy. If no number in T1–T99 is free, the copy is refused.

Restricting a job to shop tools captures its available cutters. Refreshing that pool is an explicit edit. A cutter already assigned in the job survives a pool refresh, catalog deletion and file restore. The planner can still use those pinned cutters in the restricted library.

### Tool recipes

A job tool carries one `recipe` named `Default`. Its `rpm` is in revolutions per minute, `feed` and `plunge` in mm/min, and `stepdown` and `stepover` in mm. Values must be positive and finite. Partial tool edits preserve the remaining fields. The built-in values are starting points for preview. Check them against the tool and setup before cutting.

Selecting `toolId` copies the current tool recipe onto the operation. A shop edit leaves existing copies unchanged. Operation overrides win over the copy and stay in effect when the operator changes tools. Resetting a parameter restores its inherited value. A rigid tap follows the thread pitch at the chosen RPM.

`GET /api/jobs/{id}/ops/{opId}/calculate?rev=N` requests cutting data for one configured operation. It returns `{rev,values:[{key,label,unit,value}]}`. The response is valid for that revision. The request leaves the document unchanged. The workbench applies accepted fields through the normal revisioned preview and edit routes.

## Editing routes

Height references and signed millimetre offsets belong to each operation's
`params.heights`. For example, `{"bottom":{"from":"modelBottom","offset":1}}`
stops 1 mm above the model bottom along the current operation axis, before
floor allowance. `origin` uses the offset as a fixed coordinate in that frame.
`selection` takes a model-frame `point`. `selectedFloor` follows the selected
facing level or the lowest picked Adaptive floor, including a bore. Removing
the pick refuses a pinned `selectedFloor` until the reference or pick changes.
A rotary cutting chart measures radii instead of Z.

Read each supported slot in `schema.heights.heights`. A proposed plane has
`defaultFrom` and `defaultOffset`. A rule that varies along a path has a
`defaultLabel` and accepts an explicit replacement from `references`.
Use the operation's `readouts.heights[slot]` proposal when present, replacing
the entire schema proposal. Authored values always take priority. Omit
untouched proposals from the patch. A height can resolve to a `z` or a
hole-relative level. `limitZ` and `limitLabel` describe a tighter limit when
present. `readouts.heights.used` reports actual motion separately. An unset
travel height follows the collision-checked links, including the stock around
each hole. Fixture clearance remains a setup setting.

Face stock follows Model top unless a picked face supplies the level. The
optional `totalDepth` caps stock removal. Contour follows each selected guide
or the tab plane. New whole-model Adaptive operations use Model bottom +0.
An XY boundary alone does not change the bottom. A rotary bar retains its
axis limit. The native operation stores the bulk depth basis in
`roughing_depth` as `modelBottom` or `featureFloor`. Older operations without
this field and generated setup recipes retain the feature and setup web
policy. Where `bottom.canReset` is true, `{"reset":["heights.bottom"]}`
adopts Model bottom and clears only that depth pin. Resetting the whole
operation also adopts the new basis. Clearing `heights` alone preserves the
bulk depth basis. Duplicating an operation preserves its basis and authored
references, never a previously resolved coordinate.

An absolute `floorZ` or `clearance` pin is shown as a height from `origin`.
Setting that slot in `params.heights` replaces the pin. Supplying both forms
for one slot in a single edit is an error. To replace the entire set,
including any numeric pins that no longer appear, send `reset:["heights"]`
and the remaining `params.heights` in the same edit.

A native finish selection `height` may bound the top or bottom, or both.
Its top is an Origin pin. Flat finish also uses its lower bound as Bottom,
and equal bounds select one level. Flat alone also accepts a native
`[bottom, top]` pair. For surface and rest paths the lower contact bound
filters the selected surfaces independently of the cutter depth. Read this
bound from `readouts.heights.contactBand.bottom`. Use the band's `resetKey`
in a reset array to clear that bound while preserving the cut height.
A malformed band supplies an error and a reset key for the whole band.
Clearing travel or cutting heights preserves a separate lower contact bound.

To open a job with saved setup heights, move those references and offsets to
the affected operations and remove the setup's `heights` field.

All paths in this table are relative to `/api/jobs/{id}`, except the history routes.

| Method and path | Request | Additional response fields |
| --- | --- | --- |
| `PATCH /settings` | Partial settings, with nested objects merged and arrays replaced. `origin.custom` replaces axis-based origin selection. | `job` |
| `PUT /tools/{toolId}` | Add or update a job cutter with flat metric geometry and an optional partial `recipe`. Optional `copyFrom` names a library cutter to duplicate into a new ID. | `toolId,job` |
| `PUT /fixtures` | Entire `{vise?,items:[...]}` payload. | `job` |
| `POST /ops` | `{kind,setup,after?,toolId?,targets?,params?,orientation?}` | `op,job` |
| `PATCH /ops/bulk-feeds` | `{scope,field,value}` for one revisioned bulk edit. | `bulkEdit:{applied,skipped},job` |
| `PATCH /ops/{opId}` | `{params?,reset?,enabled?,name?,toolId?,targets?,orientation?}` or a separate `{groupOverrides}` edit. Reset accepts an array of fields or `"all"`. | `op,job` |
| `POST /ops/{opId}/axis-preview` | `{face,flip?}` or `{orientation}`, with optional `If-Match` or `rev`. | `rev,orientation,axis,nearestAxis,previousAngles,angles,errorDeg,inTravel,codes` |
| `DELETE /ops/{opId}` | | `job` |
| `POST /ops/{opId}/duplicate` | Optional empty object | `op,job` |
| `POST /ops/reorder` | `{setup,order:[opIds]}` | `job` |
| `POST /setups` | `{side:"bottom",fixture:"vise"}` | `setup,job` |
| `POST /api/undo`, `POST /api/redo` | `{jobId}` | `label,job` |
| `GET /file` | | Opaque workbench job JSON |
| `PUT /file` | The JSON returned by `GET /file` for the same STEP fingerprint. | `job` |

A bulk scope is `{ops:[opIds]}`, `{tool:"T7"}` (or a library tool ID), or `{material:"titanium"}` for the current material. Fields are `rpm`, `surfaceSpeed` in m/min, `chipLoad` in mm/tooth, `feed` in mm/min, and `scaleSpeeds` as a percentage of the currently applied values. For example, 90 scales the editable RPM, feed and plunge to 90%. Speed and chip-load targets convert using each operation's effective cutting data. The edit skips incompatible operations with reasons and returns the applied operation IDs. An invalid converted value rejects the mutation before any operation is changed.

The snapshot's `toolLibrary` includes the complete job library before carousel filtering. Tool edits use `name,type,diameter,flutes,flute_length,overall_length,corner_radius,shank_diameter,stickout,holder_diameter,holder_length` and cutter-specific fields. A new tool receives an unused T number and is added to the job's allowed tool list. The job file stores additions and overrides, and subsequent revisions use them when resolving cutting data. `GET /api/tools` remains the bundled reference catalog.

Targets can include `faces`, `edges`, `features`, and a `filter` of `allTopFaces`, `allHoleEdges`, or `allOuterTopEdges`. A filter array selects the union, so one chamfer operation can target both top-outer and hole edges. Pass raw values or `{value,source}` in `params`. For example, `{"params":{"feed":2400},"reset":["plunge"]}` replaces the feed and resets plunge on that operation. A parameter value of `{"source":"calc"}` also clears its override. The server retains failed edits so clients can display the original value and its validation result.

`targets.faceSetSizes` is an optional, ordered grouping of `targets.faces` for the workbench's face sets. It is an array of positive integer counts that partitions `faces` in order: the first count takes that many faces from the start, the next takes the following ones, and the counts sum to the number of faces. No face appears twice. Omit it for a single set. The operation stores these runs alongside its picks. Grouping has no effect on the cut.

Each kind declares its selection contract under `schema.targets.geometry`. Render the declared `roles` using their labels, allowed `inputs`, membership limits, order and dependencies. When `alternatives` is present, each row names a supported combination. For example, Swarf supports walls alone, lower and upper guides together, or both walls and guides. A stock outline is an independent limit.

`absence` describes an operation that has never been aimed. A `required` selection needs picks, `settings` depends on the operation settings, and `scope` supplies a named set. To select that set explicitly, use its declared filter, the axial All mode for holemaking, or `{"whole":true}` for whole scopes. Scope IDs are opaque. Only transfer a scope between methods when both name the same population. The new method still qualifies its geometry.

The role's `chainKinds` lists accepted open and closed shapes. Submit each independent curve in `targets.chains`, for example `{"chains":[{"edges":["edge-4","edge-7"],"closed":false,"reversed":true}]}`. The edge IDs must belong to one connected, unbranched run on the current STEP part. Each chain resolves separately in the operation frame. Feature and face picks can supply these same chains together with a depth, surface or axis. Operations return inferred curves in `resolvedTargets.chains` for further editing. The features endpoint includes the complete trimming wires of supported STEP faces, outer loop first.

Keep the original face or edge references when saving an operation. The engine derives directed samples for planning and consults the model again when an operation needs a floor, wall or bore. [Selection lifetime and resolution](../docs/machining-intent.md#selection-lifetime)

Axial operations accept a closed hole rim or an open circular arc from an interrupted rim. An open arc must identify a single reachable cylindrical segment through its STEP circle, axis, radius, level and incident wall. Disconnected arcs occupy separate chains and resolve to one hole location when they belong to the same segment. A recognized hole retains its qualified entry plane and depth. For a stepped bore, `top_z` records the entry plane, `bore_top_z` records the pilot mouth and `bottom_z` records its end. Spotting uses the qualified spot plane and spot depth. An explicitly selected counterbore enlargement uses its own diameter and depth.

Preview an open area pick with `POST /api/jobs/{id}/ops/{op}/boundary-preview`.
Send the proposed `{targets}` as for an edit and the published job revision in
`If-Match`. This read-only request resolves a private draft. It returns
`{rev,components,returns}` without starting an operation preview or changing
history. Discard the result on any draft, source or revision change.

- Each component has an `outer` ring and `holes`. Rings close implicitly.
  The filled area is the selection before tool containment, boundary offset,
  allowance and intersection with the roughing region. It does not show
  cuts or remaining stock.
- Each return has `chainIndex` in the receiving operation's resolved main
  chains, `points` in directed order and `end`, the last picked vertex.
  Segments from that vertex onward complete the loop back to the start.
  Indices start at zero. All positions are parent setup XYZ millimetres
  on the cutting chart's Z=0 plane, including indexed picks.
- Ambiguous, unsupported or invalid selections give an error and no overlay.
  Only a nearest-side tie in the receiver's own Closest closure supplies
  `details.closestTie`, the affected main chain index. A stock return uses
  the planning rectangle in the cutting chart, including at an index.

An open roughing boundary can specify `targets.openClosure` from the role's `chainClosures` list. For an open guide on a method advertising `chainExtensions`, set `startExtension` and `endExtension` on the chain in millimetres. They follow the picked direction. In 2D Contour, these distances add to the operation's tangential extension. The cutter travels the extra distance after compensation. The original guide still determines tab locations and spacing.

On a method advertising `chainPlacement`, a chain can set its cutter `side` (`inside`, `outside` or `on`), which outranks the operation's side, and a signed `offset` in millimetres, which needs a side. Looking from the spindle along the tool, inside is left and outside is right along an open guide. The offset moves the guide before the cutter keeps its side. On a side, positive moves toward the cutter. On the guide, positive moves outside a closed loop whatever its winding, or left along an open chain.

An indexed contour resolves placement in its own cutting plane. On an orientation-only edit to the opposite normal, the editor swaps left and right on carried open chains to keep the cutter on the same physical side. A signed offset on `on` reverses sign. Supplying new `targets` with the orientation defines placement directly in the new plane. Closed loops keep their inside and outside. A nonplanar guide or an offset that collapses, splits or cuts off a guide end is refused. A stock contour or a method without `chainPlacement` cannot take a side or offset.

Use `targets.chainSource` to reference another operation's directed curves. The receiver resolves them in its setup without the donor's side, offset or extensions.

For example, this receiver reverses one route and sets its own extension.

```json
{"targets":{"chainSource":"op-2","chainUses":[{"edges":["edge-4","edge-8"],"reversed":true,"startExtension":1.5}]}}
```

Each use matches exactly one complete edge set, independent of list position.
Changing membership under a use requires repair. Remove `chainUses` to follow
the new routes without local settings. To detach, replace the link and its
uses with explicit `chains`. Deleting the donor leaves unresolved links.
Within explicit chains, `waypoints` records the picked route through edges.
`flipSide` changes cutter placement independently of travel.

Where the kind supports Face Contours, `{"targets":{"faceContours":{"faces":[39],"loops":"inner"}}}`
derives chains from face trims. Choose `all`, `outer` or `inner`. Stock contours
remain a separate limit.

For drilling, spotting, boring, counterboring, reaming, tapping and thread milling, read the axial role's `modes`. Set `targets.axial.mode` to `faces`, `sameDiameter`, `diameterRange`, `all`, or, where supported, `points`. Check the role before offering height references, rims or conical faces. For example, `{"targets":{"axial":{"mode":"diameterRange","range":{"min":4,"max":6},"order":"shortestDistance"}}}`
keeps the inclusive range. The `sameTop` and `sameDepth` switches refine seed
matching. Set `topReference` and `bottomReference` independently to `segment`
or `hole`. An optional `axial.containment` array of closed chains limits
modeled holes by their centers. Nested loops can exclude sites. Point entries carry an `id`, a three-coordinate `position` and a
signed `bottomZ` in the operation frame. Read `resolvedTargets.axialSites` and
`resolvedTargets.axialOmissions` for the result. Preserve the authored rule
on save so the next resolution can evaluate it again.

For Thread mill, an axial role with `bossFaces` also accepts one explicit
outward cylindrical wall in Faces mode. A complete STEP cylinder defines
the **major** diameter. Prepare stock to that diameter first. Set the
**root** diameter and pitch explicitly. For example, on a Ø28 mm boss
with at least 4 mm of free wall, a left-hand single-start cut could use

```json
{"kind":"threadMill","toolId":"tm3","targets":{"faces":[0]},"params":{"threadMinor":27.4,"pitch":1,"threadHand":"left","threadDirection":"bottom_up","radialPasses":2,"springPasses":1,"heights":{"bottom":{"from":"holeTop","offset":-3.5}}}}
```

Use the actual face ID. Native overrides are `thread_minor_mm`, `pitch_mm`,
`thread_hand`, `thread_direction`, `radial_passes` and `spring_passes`.
The top rim and Bottom height bound tool-tip travel in the operation frame.
Leave at least the finish tolerance above any shoulder for runout. The head approaches and leaves
on tangent semicircles outside the root orbit. The default clockwise-spindle
climb direction on a boss is top-down for right hand and bottom-up for left.
The side follows the picked face. Clear the external root setting for a bore.
Rims and automatic hole selections remain internal only.

External cuts require a single-point mill with a documented pitch range
and a full turn or more. Split
or interrupted walls, taper and multiple starts are unsupported. Incoming
stock is sampled at the crest. Replay models the cutting head envelope,
so inspect thread form, pitch diameter, runout and fit independently.

For Drill and Peck drill, choose G73 or G83 under Passes to schedule pecks.

```json
{"params":{"cycle":"G73","peck":3,"peckReduction":0.75,"minimumPeck":1.5,"fullRetractEvery":2,"breakthroughBand":2.25,"breakthroughFeed":75}}
```

In this example each site advances 3, 2.25, 1.5, 1.5… mm from its linked
feed plane, shortening the last step to hit the programmed tip depth. A
positive reduction requires a positive minimum no greater than the first
step. A positive whole interval replaces the cycle's withdrawal pattern
with full returns to the feed plane every N pecks and short lifts between
them. Full returns rapid back to 0.254 mm above the previous depth, limited
to half the first step. G83 uses this distance for short lifts too. G73
keeps its chip-break lift. Blank or zero reduction and interval keep
the fixed cycle when no breakthrough feed is specified.

`breakthroughBand` and `breakthroughFeed` together set a separate feed in
mm/min for the final length of tip travel in mm, including re-entries into
that range. The band must fit between every hole mouth and its final tip
depth. It also works on a single G81 stroke. Breakthrough in Heights
controls extra distance separately. Custom schedules use explicit motion,
require a cycle without dwell and allow up to 100,000 pecks per operation.

A face picked for Face stock sets the facing level. Passes cover that face and run out over the stock around it, standing off any part material above the level. Only the stock connected to the picked face is faced.

Under Clear material, choose **Adaptive Roughing** (client kind `adaptive`).
The native job uses `kind: "roughing"`, `command: "clear_material"` and
`method: "adaptive"`. The continuous planner handles every roughing level.

For roughing, pick the pocket feature, floor face, or corresponding rim chains. A floor with an island contributes both its outer and inner loops. To restrict this target further, set `params.containment` to a rectangle with `minX`, `maxX`, `minY` and `maxY` in setup millimetres. These limits apply to the cutter center. For a 6 mm cutter whose full width must stay left of X40, set `maxX` to 37. The resulting bounds stay fixed after a tool or target change. In the workbench, **Stay inside → Setup XY limits** edits a saved rectangle. A floor or Bottom reference supplies depth independently of this rectangle.

For roughing, `params.stepover` is in millimetres. The default
`radialEngagementPct` follows the edited stepover or the tool recipe as a
percentage of the cutter diameter. An operation limit takes precedence over
`prefs.maxEngagementPct`. If either limits the width, the stepover readout
keeps its requested value and includes `limitedToMm`. Adaptive Roughing also
limits the radial width of a one-sided climb cut to the tool radius. When
that limit governs, the readout includes `limitedBy: "oneSidedClimb"`.
Helical entry has separate constraints. Set `params.fineStepdown` to a
positive distance in millimetres to limit the vertical spacing of step-up
cuts that trim stock stairs after the main cuts. `params.stepdown` still
limits the main cuts. A fine stepdown at or above the main stepdown adds no
regular step-ups. Model floors and accessible hole mouths still set their
own stops. Narrowing pockets can receive independent top-down entry and
reach cuts. For a generated toolpath with an explicit fine stepdown,
`readouts.roughingFineStepUpLevels` counts the spacing-driven levels
that emitted cuts. Use `{"reset":["fineStepdown"]}` to restore the automatic
value of 35% of the cutter diameter. The native override is
`fine_stepdown_mm`.

Set `params.traversal`
to `levelFirst` (default), `depthFirst`, or `compare` to select the
[roughing order](../docs/kernel.md#adaptive-roughing).
For `depthFirst` and `compare`, `readouts.roughingOrder` counts groups of
levels with a depth-first proposal by the order actually used. The
`depthFirst` and `levelFirst` counts both stay zero when there was no
alternative to level-first cutting. The requested setting stays intact.

To direct Adaptive's first approach, set
`params.preparedStart` to `{"point":[10,0,2]}` in part millimetres.
The planner projects that point along the tool axis to the first cutting
level. It checks a clear descent through incoming stock and a straight
approach at depth to the first cut. Either a drilled or milled opening
can work. No preparation operation is implied. A generated path reports
`readouts.roughingStart.site` as operation X, Y, Z in mm at that level.
`fallbackReason` is null on success or explains why automatic entry was used.
With `params.requirePreparedStart: true`, a blocked approach refuses
the operation with `entry_blocked` instead. Clear both with
`{"reset":["preparedStart"]}`. Omit the point for automatic entry.
Outside-only entry conflicts with a selected opening. The native overrides
are `prepared_start` (part XYZ array) and `require_prepared_start`.

The operation's `targets` contains only authored inputs. Read `resolvedTargets` for the result of this planning revision. A generated contour or a matching hole is never a new selection seed. When duplicating an automatically generated cut the engine can retain its exact scope as `generatedScope`. If that population disappears the copy needs repair.

Helical bore and counterbore operations accept `params.boreFinishAllowance` in
millimetres. The roughing helix reserves this much material for a full-depth
wall pass with tangent arc leads. The default is 0.15 mm, capped at half the
tool-center orbit radius. Set it to zero to omit the separate finish pass.
`leaveWalls` and `leaveFloors` set stock remaining after machining.

For Rotary finish (`rotary_finish`), `params.rotaryExtent` accepts `picked`,
`full_turn` or `sector`. The sector limits **surface contact** on one
uninterrupted outside STEP cylinder. Its axis must be parallel to the
table axis and enclose that axis within the cylinder. Pick the cylinder
without a separate boundary. For example, this edits the passes on an
already selected face.

```json
{"params":{"rotaryExtent":"sector","sectorStart":350,"sectorEnd":10,
           "sectorSense":"increasing","rotaryLayout":"around","linking":"zigzag"}}
```

Both angles are required in degrees from −360 to 360. Zero faces the spindle
at setup home. Positive angles follow the right-hand rule about the positive
table axis in part coordinates. This example crosses zero over 20°.
`decreasing` instead selects the other 340°. To traverse the same 20° in
reverse, swap the ends and choose `decreasing`. Equal directions modulo a
turn are ambiguous and refused. Use `full_turn` for a complete revolution.
The native keys are `rotary_extent`, `sector_start_deg`, `sector_end_deg`
and `sector_sense`. The default sense is `increasing`.

The direction chooses the first arc for `around` or the order of lines for
`along`. `linking` separately controls alternating or one-way strokes.
Use a ball, bull or flat mill and keep both axial band ends on the cylinder.
The tool centre, flutes and stock removal can extend past the angular limits
even with zero extra contact run-off. Allow space for the cutter footprint.
Eccentricity and contact offset change the table motion required to touch
an edge. Inspect the posted program and stock before release.

Wrapped Pocket accepts several cylindrical floors about the same rotary axis
in `targets.faces`. Each floor keeps its own boundary, angular extent and
bottom radius, including across the zero angle. The wrap radius is the
reference cylinder for measuring arc length. The operation shares the tool,
stepdown, stepover and `params.leaveWalls` across floors. Use separate
operations for different allowances. A slot matching one cylindrical floor
and two half-round ends is cut as one region. A cutter that just fits the
slot cannot also leave positive stock on both walls.

`targetsAuthored` distinguishes an explicit request, including an intentional clear, from the absence of a request. Send `{"targets":{"empty":true}}` to clear the primary selection. Include any independent limits to keep. The operation waits for geometry even if its method supports whole-part scope. The saved job keeps the selection once, in `engine.operations[].targets`. Parallel, waterline and scallop finishes report their contact faces in `planFaces` when resolved.

### Guided ball finishing

Choose **Finish faces → Guided finish** (client `guided`, native
`guided_finish`). Pick the continuous surface in `targets.faces` and two
ordered STEP edge chains in `targets.chains`. Both must be open on opposite
sides of the strip or closed and nested. Chains can contain unequal numbers
of edges. The tool axis is fixed by the setup or the operation index. All
selected faces must face the tool and support a single projected surface.
Split the selection at holes, folds and inaccessible areas.

On a curved face the current nominal mesh deflection must fit the
tessellation share of the finishing budget. A refusal gives the current
and required limits. Use **Model → Mesh precision** to compare and apply
a finer import. For example, a 0.020 mm scallop with 0.010 mm finishing
tolerance allows 0.003 mm nominal mesh deflection. A planar face has no
normal chord error, so it keeps its existing mesh.

Rows advance from the first guide to the second. **Swap guides** reverses
that progression. The first guide fixes the zigzag start. The planner pairs
projected lengths, aligns open ends or closed seams automatically and
refuses ambiguous pairings. Pick a ball mill. Use `stepover` in mm as a
ceiling on sampled transverse spacing at the contact and ball center.
The first and last rows sit half a spacing inside the guides. The cutter
and connecting moves can extend outside them. If no clear entry exists,
prepare an opening or enable **Allow cutting ramps** to let the planner
check a material-removing entry.

Optional `scallopHeight` in mm can tighten the spacing. The operation
checks linked cutting sweeps at the guides, row contacts and between rows
against the selected mesh and normal allowance. A missed sample refuses
the operation. `readouts.guided` reports `rows`, `samples`, `maxSpacingMm`
and `maxResidualMm` for the current plan. The check samples the linked
motion before posting. It cannot bound the entire surface or account for
STEP tessellation error, machine motion or deflection.

### Groove behind a lip

Choose **Mill slot → Groove** (`kind: "groove"`) with the tool axis normal
to the floor. Prepare the opening first using a previous operation or a
shaped stock body. Pick the flat **floor** or **underside of the lip** in
`targets.faces`. The connected STEP walls determine the whole feature,
including both sides of a straight through T-slot. An internal retaining
groove takes a circular bore. A blind rail, external ring, taper, dovetail
or sculpted undercut needs a different method.

```json
{
  "kind": "groove", "setup": "top", "toolId": "keyseat",
  "targets": {"faces": ["face-5"]},
  "params": {"leaveWalls": 0.2, "leaveRoof": 0.15, "leaveFloors": 0.3,
             "stepover": 0.75, "stepdown": 0.5}
}
```

Use a square `slot_mill`. Its `diameter` and `flute_length` describe the
head diameter and thickness. Enter `neck_diameter`, `neck_length` above
the head, `shank_diameter`, stickout and holder dimensions in mm. Check the
dimensions and recipe of a new cutter before assigning it. Automatic
feed calculation is unavailable for this cutter. Load estimates sample
the mounted profile and use end-mill cutting coefficients.
The head must
enter the bore and return to its centre before withdrawal. On a through
rail it descends beyond one end of the stock and runs clear at the other.
The neck, shoulder and holder must clear the work over the entire path.

The cutting feed applies to radial infeed and grooving. Plunge / ramp
sets the feed on non-rapid connections through the access opening.
The three allowances are independent distances in mm to the back wall,
underside of the lip and floor. Stepover limits the spacing of successive
radial tracks. Stepdown limits the axial shift between bands. Every pass
uses the full head thickness. A head wider than the prepared rail mouth
makes a centred first cut through both shoulders. No axial cut opens a
passage for the head. Keep the cutter fixed in the setup or lock a rotary
index for the operation.

### Constant-width slots

Use Slot geometry (`params.slotGuideMode`) to choose the interpretation.
`outline` uses a keyway outline or a recognized slot. `centerline` takes one
directed chain and a positive `slotWidth` in mm. `rims` measures the normal
spacing of two compatible chains and reports it in
`readouts.slot.widthsMm`. Clear `slotWidth` when switching to rims. The
first rim sets direction and seam. The second may run backwards, divide
a line or arc differently, or start elsewhere on a closed loop.

Pick planar STEP chains in `targets.chains` or draw in `targets.slotGuides`.
Each drawn vertex is `[x,y,bulge]` in operation XY from the setup origin.
A zero bulge gives a line. A circular arc uses the tangent of a quarter
of its signed sweep angle, positive counterclockwise. The editor displays
degrees. The last point has zero bulge. Repeat the first XY to close a
loop. Use two or more arcs for a circle. This example cuts a 4 mm wide
annular channel with a 6 mm radius island and a floor 1 mm below stock top.

```json
{
  "targets": {
    "slotGuides": [
      [[10,0,1],[-10,0,1],[10,0,0]],
      [[6,0,-1],[-6,0,-1],[6,0,0]]
    ]
  },
  "params": {
    "slotGuideMode":"rims",
    "heights":{"bottom":{"from":"stockTop","offset":-1}},
    "leaveWalls":0,
    "leaveFloors":0
  }
}
```

Set the bottom in Heights for drawings. For STEP, check the picked height
or inferred floor and override it as needed. For open chains set both
`slotStartEnd` and `slotFinishEnd`. Each `round` endpoint is a cap centre.
A `square` wall is at the endpoint and needs a tangent straight approach
at least half the width long. The tool leaves its radius in the corners.
Use `open` only for a clear mouth. It extends the cut along the tangent
to beyond the stock. Omit both settings on a loop.

Join lines and circular arcs tangentially. Both walls must survive without
folds, crossings or collapsing radii. Each layer opens at full tool width.
A smaller flat end mill expands to both walls and cleans the ends. The
tool must fit after both wall allowances. Use an area strategy for changing
widths or a limited initial bite. Incomplete drawings are editable and
produce no cut.

### Geometry groups

For a surface role offering Machine and Avoid, select faces from the job's `surfaceFaces`. Each `groupOverrides` row contains a `selector` with numeric face IDs, a `role` of `machine` (default) or `avoid`, and `params`. Machine adds cutting contact. Avoid removes it and accepts a signed `additionalClearance` in millimetres relative to the operation's stock to leave. The last row covering a face wins. A row with unavailable members needs repair and keeps its full original membership.


Flat's Surface Manager can assign Machine settings to faces already selected
by the operation. A selector contains the part's numeric STEP face IDs and
may span multiple selected floors. If several rows contain a face, the last
row supplies its settings once. Wall finishing accepts complete wall bands
and uses `leaveFloors` as the clearance above the wall's selected bottom.
The cutter, pattern and stepover belong to the operation.

Read `geometryGroups` on the planned operation for suggested and saved
groups. Each group includes its `selector`, display `label`, `editableKeys`,
operation values in `inherited`, local settings in `overrides`, and effective
values in `params`. A saved row has a zero-based `order`. `shadowedFaces` counts
faces assigned by later rows. Effective values describe where the row wins.

Use a separate operation patch with `If-Match` or `rev` to replace
`groupOverrides`. This assignment adds 0.2 mm to Passes `leaveFloors` on
face 39. A Passes value of 0.3 mm gives a total axial stock of 0.5 mm.

```json
{"groupOverrides":[{"selector":{"faces":[39]},"params":{"additionalAxialStock":0.2}}]}
```

An adjustment may be negative if its total stays finite and nonnegative.
An explicit `cutOverHoles` value gives the maximum enclosed opening width
for a cap on that row. Zero keeps the opening. The cap defines pass geometry.
The operation opening policy supplies the default when the row has no cap
setting. Flat Finish defaults to `openingMode: "overhang"` (Finish to edges).
The cutter center may move beyond a rim while its flat bottom overlaps the
selected floor. This mode has no width setting. `"keep"` excludes tool
centers from openings, which can leave narrow crescents beside walls.
`"over"` bridges openings up to the maximum width. `"overAndInto"` also
targets their modeled lower floors within the height limits. These two
modes use one tool diameter unless the operator supplies a width.
An explicit operation width without a mode requests `"over"`. An explicit
mode always takes precedence. A per-group cap bridges at the selected
height only.

Preserve the order and authored settings of other rows. Send only local
settings in the patch. Remove a field to inherit its operation value and
remove the row when it has no fields. Send `{"groupOverrides":[]}` to clear
the assignments. A later base or target edit preserves the authored rows.
If any selected face becomes unavailable, the saved assignment remains
available for removal. A removal-only patch may retain unchanged settings
in their saved order.

### Picking geometry

Face records in `GET /features?setup=<id>` include `adjacent:[{face,angleDeg}]`.
The angle is the largest difference between outward surface normals sampled at
nine edge parameters on each shared manifold edge, in degrees. A tangent pick takes the connected component reached
through neighbors at or below the chosen angle. Missing measurements stop the
chain. Edge records include their tessellated `points` in the requested setup.

When a pocket or slot has a resolved floor, `floorFaces` names the incident
planar faces and `floorNormal` points out of the recess in **model** coordinates.
The feature's original `faces` can contain just the walls. A face record's
`normal` and `planePoint` are in **setup** coordinates. For an indexed cut,
evaluate the pick in the operation's cutting plane. The setup view remains
fixed when the tool direction changes.

**All slots** qualifies slots at the requested index. An index with no
matching slot reports that result. For Slot, Adaptive Roughing and Flat
finish, the outer trim of a known pocket floor retains its facing direction.
Pick explicit edge chains for an independent projected boundary.

For a 2D Contour wall finish, **Floor clearance** (`leaveFloors`) defaults to
zero. A positive value holds the tip above the wall's base. It is independent
of the radial allowance.

### Optional passes

A new 2D Contour cuts the selected guide once at the resolved bottom.
`multipleDepths: true` divides that depth using `stepdown`.
`roughingPasses: true` allows additional radial preparation passes where
the resolved contour supports them. A closed exterior profile uses
`roughingStepover` and `roughingFeed` in this mode. Its
`roughingStepdown` applies only when Multiple depths is enabled.
`finishPassesEnabled: true` enables additional finishing passes using
`finishPasses` and `finishStepover`. Tabs, leads, and spring passes
retain their own settings.

For Facing, `finishSkimEnabled: true` enables `finishSkim` and
`finishSkimFeed`. Switching an option off preserves its authored settings
for a later edit. Tool recipe values supply starting numbers. Previously
authored roughing settings, a positive finish-pass count, or a positive
skim depth still imply the associated mode until the switch is set.

### Holding tabs on 2D Contour

For a profile, choose the cutter side and enable **Geometry → Holding tabs**.
Use a closed contour for a window or an open chain for a cut across the blank.
Wall finishing with an inferred side and local wall depths has no through-cut
plane. Select the profile edges and set the side for that use.

For example, the workbench operation settings for two bridges on each end
of an indexed blank can be sent together.

```json
{"params":{"holdingTabs":true,"tabPlane":"center","tabPlacement":"auto","tabCount":2,"tabWidth":3,"tabHeight":2,"tabShape":"rectangle"}}
```

The native job stores these settings under `overrides.tabs`.

```json
{"plane":"center","placement":"auto","count":2,"width":3,"height":2,"shape":"rectangle"}
```

- `auto` requests a count per contour. `spacing` uses a target pitch
  (`tabSpacing`, native `spacing_mm`) to obtain a whole number of tabs.
  Automatic placement respects corners, cutter radius, lead clearance and
  open endpoints. Extending a chain does not extend its placement region.
- `positions` uses `tabPositions` (native `positions`), an array of XY pairs
  in the operation frame. Each point marks one guide. Unmarked guides receive
  no tabs. Recompute coordinates for a different index or pick on the part.
- Width and height describe the material in mm. Shapes are `rectangle`,
  `triangle` and `trapezoid`. A new workbench request starts with four
  rectangular tabs, 3 mm wide and 1 mm high.
- `bottom` defaults Bottom height to the underside of the original stock.
  `center` defaults it to the stock midpoint measured along the operation
  axis. **Total thickness** is the full `tabHeight` across that plane. A
  2 mm bridge spans 1 mm on each side. Explicit heights still apply.
  A floor above that plane leaves a
  continuous web and prevents the tabbed cut. To overlap opposing cuts, use
  a negative offset from `stockCenter` on Bottom height.

For centered tabs, author both cuts on the same projected guide from opposing
sides. Match the cutter, tab settings and physical cutting side. Each cut
leaves half the specified thickness. Automatic locations are independent of
the direction and seam of the matching guides. The planner neither creates
the opposing operation nor reserves the bridges against later operations.
See the [window and rotary examples](acceptance/trials/parts/rotary.md#automatic-holding-tabs).

### Machining boundaries and finishing limits

Flat, parallel, waterline, scallop and roughing accept one
`params.boundary` object.

```json
{"params":{"boundary":{"source":{"kind":"edgeLoop","edges":["edge-8","edge-12"]},"mode":"inside","offset":1.5}}}
```

Pick the edges of one closed loop in any order. The server resolves the saved
STEP IDs to the part-frame display polyline and projects it into the cutting plane,
including after indexing. Other sources are `{"kind":"silhouette"}` (the
projected target triangles for finishing, or the whole part mesh for
roughing and automatic finishing) and
`{"kind":"rectangle","minX":0,"maxX":40,"minY":5,"maxY":30}` (operation XY).
Adaptive Roughing also accepts
`{"kind":"parallelLimits","picks":["face-12","edge-31"]}`. In the workbench,
choose **Pick two limits** under Geometry. Pick planar faces parallel to the
tool axis, or straight edges that project to lines in operation XY. The two
projected lines must be distinct and parallel. The cutting area spans the
stock along those lines, with the ends open for entry. The saved picks
resolve again at the current index and work origin. This source accepts
`inside`, `center`, and `overhang` containment.

`offset` is signed in millimetres and defaults to zero. Positive tightens
`inside` and expands the outline in the other modes. Each mode acts on the
filled region, including any inner loops. Expanding the region moves its
outer edges out and its inner edges into the holes.

| Mode | Guarantee on cutting passes, within planner tolerance |
| --- | --- |
| `inside` (Tool inside boundary) | The cutter footprint stays inside the shifted region. |
| `center` (Tool center on boundary) | The projected tool center stays inside the shifted region. The cutter may overhang. |
| `overhang` (Tool outside boundary) | The center may pass the shifted outline by one cutter radius. The interior remains eligible. |
| `exterior_only` (Exterior only) | The cutter footprint stays in the complement of the shifted region. |
| `on` (Trace the boundary) | The finishing pass traces the shifted outline with the projected center. |

For a 6 mm cutter normal to the plane and a +0.2 mm offset, the straight-edge
center limits measured outward from the source edge are −3.2 mm for `inside`,
+0.2 mm for `center` and +3.2 mm for `overhang`.

Roughing requires an area and accepts every mode except `on`.
For a boundary picked as target chains, `params.boundaryContainment` and
`params.boundaryOffset` apply these same semantics. Roughing
reads saved `outside` values as `overhang`. Finishing reads them as
`exterior_only`. Use explicit mode names when authoring an operation.
The roughing limit uses the
cutter radius independently of wall allowance and minimum clearing width.
The signed offset convention applies to saved operations, including any
nonzero `inside` offsets.

The footprint covers the cutter at its resolved pose. Holder and shank clearance
are separate checks. With stock allowance, the engine's contact witness is a
point on the design surface and can differ from the physical contact on the
remaining stock. Entries, withdrawals and links may start or travel outside a
cutting boundary where the cutter has proved clearance on current stock.
The selected containment and exclusions also apply to material-removing
parts of these moves. Fixture, avoid, shank and holder checks still apply.

Saved `containment:{minX,maxX,minY,maxY}` rectangles retain their centre-inside,
zero-offset meaning. Use `{"reset":["boundary","containment"]}` to clear either spelling. Clearing it
restores whole-part containment and preserves face targets. Creating an
operation with, setting or duplicating an invalid selection returns **422**. Other
edits to an operation that already holds one are accepted.
Opening a saved job preserves those values. The affected operation has no path
and reports an `invalid_selection` refusal with a reset action in the inspector.

- `height:{"bottom":-8,"top":-1}` selects an inclusive interval along operation Z. Either end can be omitted. The resolver tests contact height on contact-resolved motion and tip height on tip-only motion. `floorZ` remains the strategy's depth setting.
- `slopeMin` and `slopeMax` are in degrees from horizontal in the operation frame. The planner uses the contact normal. Workbench shading estimates slope from mesh triangles.
- For a steep to shallow transition, give Waterline and Parallel the same faces and tool axis. Match Waterline `slopeMin` to Parallel `slopeMax`, for example 35°. Set Parallel `crossover` (native `crossover_mm`) to let its contacts extend up to that distance in mm onto the steep side. The distance follows connected front-facing mesh facets from their shared slope edges. Sampling and trimmed rows can leave less overlap. Cutter footprints and links can extend beyond the contact band. Use a slope below 90°, leave openings unfilled, and use face exclusions without a chart boundary, height range or volume exclusion. A missing transition or unsupported selection refuses. Zero or unset keeps ordinary slope selection.
- The machining target reports the starting slope and maximum crossover. The operations are independent. A matching Waterline pass, coverage across the seam and achieved crest are all unchecked. A refusal on one operation can still leave the other available to post. Inspect omissions and verify stock.
- `avoid:[{"name":"Step wall","faces":["face-17"],"clearance":2}]` keeps cutting surfaces clear of the named part faces. Clearance is in millimetres and defaults to zero, which still excludes touching. The native `geometry` form accepts `{"faces":[17]}`, `{"volume":<closed part-frame TriMesh>}` for whole-assembly clearance, or `{"boundary":{"contour":<closed operation-XY Contour2>,"tool":"exterior_only"}}` for a chart-space exclusion on cutting passes. All zones and applicable job fixtures apply together.
- Generated finishing operations report `readouts.trimmed` with counts for `boundary`, `avoid`, `faces`, `height` and `slope`. These count resolver rejections of sampled poses or connecting chords. The `boundary` count includes chart-region exclusions from avoid zones. The `avoid` count is for 3D avoid checks, which can also refuse the entire operation. A zero is possible when pass generation already clipped the input. Counts depend on sampling and do not measure removed area or toolpath length.
- Selected Parallel, Waterline and Scallop can also report
  `readouts.trimmed.uncertain_tracks` and `readouts.trimmed.first_uncertain_track`
  when continuous contact could not be established. The first record gives
  the pass, incoming chord index and reason. An omitted interval needs
  inspection before treating the pass as complete.

Set `orientation` on a fixed-axis operation in a rotary setup with
`{"kind":"rotary","a":90}`, `{"kind":"rotary","a":35,"c":25}`, or
`{"kind":"tool_axis","axis":[0,0.6,0.8]}`. Rotary angles are in degrees
and use the machine's joint letters `a`, `b`, and `c`. A tool-axis vector
is in model coordinates and points from the tip toward the spindle.
Rotary angles specify orientation. For example, A120 and A−240 have the
same orientation and leave different travel available for the next move.
Send `"orientation":null` to restore the setup's default orientation.
The operation snapshot includes the authored `orientation` and the planned
index in `readouts.rotaryIndex`, keyed by uppercase joint letter. On a
qualified plan this readout gives the physical turn chosen for verification,
replay and posting.
When the index resolves, `readouts.selectionFrame` has the same
`originModel` and row-wise model-to-work `rotation` convention as the setup frame. Rotary machine picker records list their letters in `rotaryAxes` and say in `tcp` whether the controller has tool centre point control; without it the post does the pivot arithmetic. A job snapshot on such a machine carries the same `rotaryAxes`.
The Tool axis panel previews a planar STEP face's outward normal, its flipped
normal, or authored joint angles. The read-only preview returns the exact
`orientation` for PATCH. It reports the bound turn for the current qualified
orientation. A proposed edit uses a local orientation check. The requested
`axis` and `nearestAxis` are in model
coordinates. On an unreachable request, `angles` gives the nearest rotary
position and `errorDeg` gives its angular deviation. The check covers rotary
orientation only. Linear travel and clearance require planning and verification.
The setup sheet lists the planned positions for each operation.
In the saved job's `engine.operations`, directly authored indexed geometry
uses coordinates relative to the setup origin in the indexed chart. A
`trace` operation takes `geometry.points` as XY pairs, `geometry.floor_z`,
and optional `geometry.top_z`. A directly authored `outside_profile` takes
`geometry.outer` or `geometry.holes` as closed planar loops with `[x,y,bulge]` rows
and a `geometry.floor_z`; set `geometry.boundaries` to `holes` or `all` to
include holes.

**Projected Trace**

To engrave across a crown, use `kind: "trace"` and choose **Project onto faces**
in Geometry → Depth from. Choose Setup Z, a direction from the part or locked
rotary angles. Pick **Receiving faces** and **Guide edges** separately. In this
mode the selected faces receive the mark. Their borders do not add strokes.
Use directed open or closed chains, including a linked guide, or draw one
polyline with **Pick point** or **Add point**. The numbered sketch shows travel
order. **Closed** adds the closing segment, **Open** removes it, and **Reverse**
keeps the first point of a closed mark as its seam. Set a numeric **Depth**
in Heights. Recheck the mark after changing the direction or the setup origin.

For example, the following operation uses a 12° A index on a machine with that
axis. The face IDs and XY guide must match the part and setup.

```json
{
  "kind": "trace", "setup": "top", "toolId": "em2",
  "orientation": {"kind": "rotary", "a": 12},
  "targets": {"faces": [6], "traceGuide": [[-5,-3], [5,-3], [0,3], [-5,-3]]},
  "params": {"depthFrom": "surface", "traceDepth": 0.25}
}
```

- `targets.traceGuide` contains operation-chart XY pairs in mm from the setup
  origin, like `geometry.points` above. Coordinates turn with the selected index.
  Repeat the first point once to close a polygon of at least three vertices.
  Omit this field when using `targets.chains` or `targets.edges`. Picks retain
  their position on the model and project into the current chart. Trace uses
  the directed XY stroke, including any open-end extensions. Supply a separate
  receiver selection. Face Contours and feature shortcuts cannot supply it.
- Projection looks from the spindle toward the part along **negative operation
  Z**. Each final tip height is the local height of the tool-facing planning
  mesh minus `traceDepth` in mm along that axis. In the workbench file, read settings from `ops[id].params`. In a native
  job use operation overrides `depth_from: "surface"` and `trace_depth_mm`. Absolute
  depth picks cannot define this offset. Multiple depths and the entry ramp
  change the offset relative to the profile. Actual Z slope includes the
  surface slope. The tool axis stays fixed throughout the mark.
- Axial tip depth differs from normal depth. Line width also depends on the
  tool profile and slope. A flat cutter can remove more material uphill.
  Review STEP mesh accuracy for shallow marks. A coarse mesh or grazing angle
  can give a larger depth error against the CAD surface than against the mesh.
- Add every face supporting the groove at a seam. A gap, hidden patch,
  conflicting tool-facing heights or a tool-axis collapse stops the entire
  stroke. Split the mark into supported strokes, select the visible branch
  or change direction. The groove must also clear unselected and back faces.
  Reduce depth or use a smaller tool if a flank reaches a protected face.
  A partial receiver or one point may be saved while editing. Neither can
  produce a cut. Use **Wrapped engraving** separately for a rotating cylinder.

An explicit feed on a planar Ra finish reports `params.ra.overriddenBy:"feed"`. On a curved Ra finish this field identifies an explicit `stepover` or `stepdown` that replaces the calculated spacing. Finish parameters include `ra`, `pattern`, `passAngle`, `linking`, `cutDirection`, and, for 3D finishes, `finishStrategy` and `floorZ`. Set `chamferWidth` and `angle` on chamfer operations. Outside profiles accept `floorZ`, `breakthrough`, the lead block (`leadInRadius`, `leadInSweep`, `leadInLine`, `leadInPerpendicular`, `leadInVertical`, `leadOutDifferent` and the matching `leadOut…` fields), `profileStart`, and holding-tab options. Use `"auto"` or a setup-XY pair for `profileStart`. `tabPositions` accepts an array of setup-XY pairs. Adaptive Roughing accepts `radialEngagementPct` and `floorZ`. The operation-kind library lists applicable parameters per kind. Saved jobs may include settings for future strategies.

An operation can include `calculationNotes` with explanations such as the spindle-power limit.

Add a `swarf` operation with `POST /ops` and put the STEP wall face IDs in
`targets.faces`. For tilted walls, select a capable catalog machine such as
`generic-tcp-trunnion`. Set `stepdown` for walls taller than the usable flute
and `leaveWalls` for radial stock to leave. Optional controls include
`floorOffset` and `maxSegment` in mm, `maxFanning` in degrees per mm,
`maxTilt` in degrees, `nearRuledTolerance` in mm, and `cutDirection`.
Set `maxTilt` to zero to retain the two-point placement. For face-driven cuts,
the setup supplies the spindle-side orientation for the rulings. Use
`containment` to restrict the cutter center to the setup XY bounds.

For a paired-guide cut, supply `targets.chains` in lower, upper order. Both
chains must be open or both closed. Each `reversed` flag sets its own sense.
The default pairs equal fractions of directed arc length. Set `targets.swarf`
to `{"mode":"manual","pairs":[{"lower":[10,0,0],"upper":[30,0,20]}]}` to
anchor part-space XYZ points in millimetres. Open pairs implicitly match the
two ends. For closed guides the first pair sets the seam. The other pairs
must advance along both guides, and each point must resolve to a unique rail
station. Every paired ruling still has to pass flank contact and motion checks.

After planning, `readouts.swarfDeviation` contains the two-point and refined
predicted overcut and undercut for each pass, with witness points in STEP
part coordinates. The operation preview returns the same report before
posting. The report measures deviation from the requested radial allowance.

A native job can instead supply an authored `geometry` object with
`lower_guide` and `upper_guide` polylines. Use XYZ triples in part coordinates
in millimetres. `geometry.swarf_synchronization` accepts the same settings as
`targets.swarf`, including `{"mode":"directed"}` for authored directions.
Omitting this field on raw polylines uses automatic alignment. For named STEP faces, an authored operation with `targets`
can add names to `overrides.face_names`. Use the camcore avoid-zone
representation in `overrides.avoid`.

Machine IDs come from the shared chipwise-tools catalog. Saved jobs with the `generic-vmc-linuxcnc` profile use `generic-mill`, a 300–24000 RPM mill with a 12-pocket carousel and an 8-second estimated tool change. Saved jobs can retain the `machine.rigidTap` preference.

New jobs start with coolant off. Selecting `auto` explicitly enables the material policy. The material profile recommends flood for aluminium and titanium, air for acetal, and dry cutting for cast iron. Automatic selection uses the recommendation when both the machine profile and selected post dialect declare it. An unavailable air recommendation falls back to Off for dry cutting. For an unavailable flood recommendation, the planner tries mist, air, then Off. Readiness and the setup sheet explain any fallback. The snapshot exposes effective coolant in `settings.coolantStatus` with `value`, `source`, `recommended` and, for automatic selection, `reason`. `settings.coolant` preserves the authored choice. Verify reports unsupported explicit choices as `unsupported_coolant` blockers on the affected operations.

LinuxCNC TCP defaults to mist on M7. A job configured with `post_options.air_via_m7: true` declares that its LinuxCNC controller delivers air on M7. The machine profile must also list air.
Verify checks the post selected in job settings. Change that setting to recalculate coolant and verify the new selection.

Constructed box stock uses `mode:"box"` with either absolute model-axis dimensions `size:[x,y,z]` or total extra material per axis `extra:[x,y,z]`. An optional model-axis `placement` array has three entries with `anchor` (`minus`, `center` or `plus`) and `offset` in millimetres. An end anchor's offset is the model's inset from that stock face. A signed center offset moves the model along that axis relative to the center of the stock. The default is centered with zero offset. Round stock can use the same placement along its axis with `axialPlacement` and supply `extraLength` as total extra length or `height` as absolute length. The axial placement must leave sufficient material for the chuck. Stock selected from a STEP body uses the imported shape and location.

Existing offset stock uses `sides`, `top`, `bottom` and optional `perSide` values `minX`, `maxX`, `minY` and `maxY`. Explicit stock uses `mode:"explicit"` with model-coordinate `min` and `max` vectors. The snapshot reports the allowances in `settings.stockResult` once planned.

The work offset can be G54 through G59.3 and defaults to G54 for setup 1 and G55 for setup 2. Both default to the original stock's minimum XY corner and top in their own orientation. Setup 2 has a separate touch-off. Origin supports independent X and Y picks of `min`, `center` and `max`, with Z of `stockTop`, `partTop`, `bottom` or a custom XYZ point in model coordinates. X and Y measure from the stock box unless `origin.ref` (or `reference`, as the snapshot reports it) is `"part"`. With a reference, Z `top` and `bottom` are the top and bottom of that box. A setup's snapshot `origin` can be sent back unchanged.

Each setup's own settings are a `POST /api/jobs/{id}/commands` command `{"action":"setupSettings","target":"<setup id>","body":{origin?,wcs?,fixture?,note?}}`. `origin` takes the `settings.origin` shape, `wcs` is G54 through G59.3 and must differ from every other setup's authored offset, `fixture` is `vise`, `clamps`, `plate` or `none`, and `note` is text. For the first setup, `origin` and `wcs` write `settings.origin` and `settings.wcs`. Other setups store them per setup and report them in the snapshot as `setupSettings`. A `null` value restores the fallback: the job default for the first setup, the planner's choice otherwise.

On a machine whose table rotary carries the part, `rotaryAxis` names the part's line that turns on it: `{"face":"face-N"}` for a picked cylindrical or conical face's axis, `{"edge":"edge-N"}` for a picked straight edge's line or a round edge's axis, or `{"point":[x,y,z],"direction":[x,y,z]}` in STEP model coordinates. `null` clears the pick. The setup reports a `rotaryAxis` source of `set` for an explicit line, `stock` for round stock’s own axis and `unset` otherwise. When `zeroOnAxis` is true (a set line, or bar stock's own axis) the planner places the work zero's Y and Z on the line through the rotary's pivot, as a rotary is touched off, and keeps only the zero's position along the line. A line that does not run along the rotary in that setup's frame is a plan blocker.

The Job setup workholding setting is `settings.workholding` with `none`, `vise`, `clamps`, or `plate`. Explicit setup overrides remain scoped to their setup. Fixture definitions resolve in each active setup's work frame. The fixture mesh defaults to the first setup. The accepted item kinds are `clamp`, `keepout`, and `box`. Every item has an `id` and may have a display `name`. `appliesTo` defaults to `"all"` and also accepts an array of operation IDs to limit which toolpaths avoid the box. An item may name `setup` as one setup ID or an array of them; without it the item applies in every setup. Unknown setup IDs are rejected. Items are in each setup's work frame by default (`frame:"work"`), so they move with that setup's origin. With `frame:"model"`, `center`, `size`, `zMin` and `zMax` are an axis-aligned box in STEP model coordinates, the same space as a setup's `frame.originModel`, where model = Rᵀ·work + originModel. Such an item stays fixed to the part, and each setup checks collisions against the work-frame box around its transformed corners (exact for the axis-aligned STEP setups, conservative for a tilted one). Keep-outs and boxes add to a setup's automatic vise and its parallels, on every setup including the automatic flip. A clamp, a `vise` configuration or legacy boxes define the holding instead: a clamp in a setup replaces its automatic vise, and the automatic flip keeps its default vise model only while no clamp applies outside the first setup and no vise configuration or legacy box is authored. Otherwise the flip is not generated, and its readiness warning names the fixtures responsible. Each snapshot setup lists the `setupSettings` fields it accepts in `settable`, and `settableReasons` gives the reason for each refused field, the same text the command returns. An authored item that overlaps a setup's stock is also a blocker. The automatic flip setup accepts its own `origin` and `wcs`; it is always held in the vise, so `setupSettings` refuses a `fixture` for it.

- Use `{id,kind,center:[x,y],size:[sx,sy],height}` for a box that starts at stock top. For explicit Z bounds, supply `zMin,zMax` in place of `height`.
- Box bounds can also use XY `min,max` with height or a Z range, or XYZ `min,max` on their own.
- With `seat:"stockBottom"`, the hard fixture's upper face follows the incoming stock bottom in setup Z. Optional `stockBottomGap` is the measured nonnegative distance down to that face in mm and defaults to zero. The fixture keeps its transformed height. The gap changes only that fixture. Model spacers and clamps separately for collision checking. The gap provides no evidence of support and does not simulate sacrificial backing.
- Use `{id,kind:"keepout",corner:"-X-Y",size:[sx,sy],depth:"all"}` to anchor a keep-out to the indicated part corner. Corner values are `-X-Y`, `+X-Y`, `-X+Y`, and `+X+Y`. A positive depth in millimetres starts at part top. An omitted depth or `"all"` protects the full stock depth.
- A `vise` setup defaults to the greater of 6 mm and 15% of its stock height for grip, with 150 mm jaws along X and 15 mm jaw thickness. The default side clearance is 1 mm above the jaw top. `fixtures.vise` can override `{gripDepth,jawWidth,axis,jawThickness,clearance,underStockClearance}`. Explicit `gripDepth:0` turns off the jaw geometry and side depth limit. An automatic vise on a job with no authored fixtures derives its under-stock clearance from the planned fixed-axis through drills. It places parallels in clear stock-edge strips where both fit and otherwise models an open underside held by the jaws. For an authored vise, `underStockClearance` records measured clearance at the hole exits in millimetres and defaults to zero. Model authored parallels with fixture boxes to check their positions. The snapshot carries the resolved vise dimensions and fixture boxes for each setup.

The workbench JSON carries the native job under the existing `engine` envelope key, along with workbench settings, fixture definitions and operation edits. Legacy job-wide and per-operation engine choice fields are ignored when the native job is decoded. `--workspace DIR` persists the authoring revision and draft in `<uuid>.job.json` and the STEP in `<sha256>.step`. To open a portable draft as a new job, send `{"saved":draft}` using the draft returned by `GET /api/jobs/{id}/file`. The server validates the indexed STEP by SHA-256. If necessary, it also checks the original filename in the workspace and indexes a matching file. If neither file matches, the API returns **404** with `details.file:{name,sha256}`. Submit the selected STEP and draft together with multipart. A mismatched upload returns **422** with the same expected-file details. An existing job ID can also be opened after a restart. History and posted file URLs are scoped to the running server.

A portable draft can be downloaded while planning is in progress or after a
planning error. It keeps the current authoring inputs. Operation results are
included when the current draft has a published plan. Without one, the file
omits computed operation status, reasons, settings, tool use and planning order.
A saved planner-disabled suggestion can still carry its status and reason as
inputs that preserve how related operations are planned when the file is
reopened. Use the job snapshot for planning state and verification.

## Verify, simulate, post and report

All job paths below are relative to `/api/jobs/{id}`.

| Method and path | Response when the program is empty |
| --- | --- |
| `POST /verify` | **202** with revision, progress and the empty-program state |
| `GET /verify` | **200** with revision, progress, the empty-program state and an empty findings list |
| `GET /verify/stock?rev=R&setup=S` | **422** with the empty-program message. Use `/mesh?what=stock` to see the initial stock. |
| `GET /sim?rev=R&setup=S&resolution=N` | **200** with revision, setup and the empty-program state |
| `GET /sim/volume?rev=R&setup=S&resolution=N` | **422** with the empty-program message |
| `POST /post` | **422** with the empty-program message |
| `GET /summary.txt` or `GET /setup-sheet.txt` | Plain-text setup sheet including the empty-program status |
| `GET /setup-sheet.html` | Printable HTML sheet including the status. Use `?download=1` for a named attachment. |
| `GET /setup-sheet.json` | Setup sheet render model including the status |

An empty verification result completes at `pct:100` with `current:true`.
An empty simulation manifest has no volume. Post creates an artifact only
when a program contains toolpaths. Download URLs use `/posted/{key}/{name}`.
Post returns **425** during planning. With a finished plan, post can generate
a preview during verification. Its `export.state` is `blocked` if the job or
post has blockers, `checking` if verification is pending, and otherwise matches
the snapshot. A checking preview is ineligible for export. A confirmed override
can make a blocked preview eligible.
The setup sheet formats use the same [report model](report/README.md), so
stock, workholding and operation details remain available. A checking snapshot
keeps the sheet in draft with the pending planning or verification message.

The Toolpaths tree uses `setup.playbackTime` and each generated operation's
`playbackTime` from the job snapshot, in seconds. They match the manifest's
`total` and the operation's `t1 - t0`. Cycle time also includes estimated tool changes
(`setup.toolChangeTime` and `op.timeBreakdown.toolChange`).

`GET /api/materials`, `/api/machines`, `/api/tools` and `/api/posts` supply
picker rows keyed by ID. `GET /api/operation-kinds` supplies operation kind
names, parameter metadata and authoring availability. Strategy availability
is a separate property and comes from `GET /api/next/kinds`.

### Stock playback and comparison

The `/sim` manifest reports native replay spacing in `stockPitchMm` for
each axis. The workbench shows the largest of the three. The display
volume has its own spacing, given by `(max - min) / dims`. Neither sets
a minimum feature size. The job's `simulation.tolerance` sets the band
around the target surface used for stock comparison.

When the grids differ, the display tests the cutter and the target at the
same cell centre. It uses the first sweep to reach that point for the
removal clock and operation. Box and cylinder blanks are sampled directly.
Mesh blanks and stock transferred from another setup retain their incoming
ray support. A thin layer outside tolerance can also be visible from a
native ray through the surface region even when the cell centre misses it.
Such a cell marks evidence of stock. Its outer edge alone cannot establish
the thickness. Use a local stock section to examine a small area at finer
spacing. A clear comparison means no excess was detected at that sampling
and tolerance.

## Canonical replay and posting

The workbench plays the planned motion (`/sim` manifest `source: "planned"`).
Verification lowers the paths through the job's machine profile, posts
each setup with the job's post and options, and checks the decoded NC.
Once those checks finish, the manifest adds their results to the same
playback. A path can remain viewable even if it cannot be exported. Each failure
is an error on its own toolpath, with a `lower.*` or `post.*` code and its
place when the failing layer knows it. A toolpath that cannot be lowered at
all is left out of that replay and the rest of the setup still simulates; a
move that hits a machine body keeps its nominal motion and is marked. Only a
setup with nothing left to replay reports `replay.unavailable`; a program
that needs more sweeps than the simulator runs reports `replay.sweep_budget`
at the move where it stopped. A superseded replay reports nothing. Each
export decision lists its `holds` in order. A planner or host `blocker`
carries its `kind` and the affected operation, fixture or report problem
in `target` when known. Problem numbers belong to that revision only.
A `finding` carries its id and original location. Findings include blocking
replay results, post refusals, `release.verification_pending` and
`release.program_differs`. A pending replay alone means `checking`.
Any other hold means `blocked`, even when another setup can be released.

A finding ID identifies a condition within a setup and operation. For
point findings it uses the witness frame and coordinates to a micrometre,
the canonical move (`source.span` and `source.index`), and the contact
participants when known. Optional `moveFraction` is the parameter along
that move from 0 to 1. Two visits to the same point can therefore have
different IDs. A fingerprinted region uses its fingerprint in place of
the sample, move and participants. Wording, program line, playback time
and measured severity do not identify a finding.

For a current toolpath, each retained contact in its errors has a
`finding` ID and `findingEvidence`. Use the evidence for the original
part-frame witness. The row's `at` is rounded for display in the setup
frame, and `t`, when available, is a playback time in seconds. A feed
change can move the playback time without changing the contact ID.
For a hole, `cycleStroke.phase` distinguishes plunge, retract, rapid and
link motion, and optional `visit` counts visits to that point in the same
phase from zero. If the replay collapses pecks and the witness could
belong to several visits, the row omits `t`.
One collision hold covers the affected operation. Its `target.findings`
lists the IDs of the contacts retained on that path. A removed segment
has no station on the published path.

Each decision's `reasons` lists distinct messages for display.
`export.blockedReasons` keeps one line per hold in decision order and adds
the setup name for multi-setup decisions. Equal lines may refer to different
entities. The corresponding `export.heldBy` entries retain the typed cause,
setup and selectable target. Each withheld file in `export.held` lists
only its own setup's entries in `holds` and names the first in `heldBy`.

The setup sheet JSON lists current export holds in `holds`, including those
beyond the printed status summary. Each has a setup, target, type, code and
text. A finding also carries its original evidence. References from the
export and its files share one entry per setup and cause. A superseded post
contributes no holds.

The setup sheet JSON also lists readiness warnings in `warnings` when
present. Each entry names its kind and available targets such as `setup`,
`op`, `fixture`, `field` or `feature`. Planner codes and measured tool
limits travel with the target. A local `problem` number refers only to
this job revision. When current verification links it to a finding,
`finding` carries that identity. Multiple targets can share a finding.

The printed checks may group equal lines, move a note to an operation or
limit the number shown. The JSON retains the individual targets. A warning
without targets can carry a `count`. Use the job readiness state for the
overall status. The shorter `export.warnings` list summarizes Issues and
reports vise-limited exterior floors, omitted sections and significant
adaptive stock left by emitted operations in released programs. The CLI
prints these warnings too. A decoded minimum here covers the entire
operation in setup coordinates. These observations do not decide release.

When nothing is released, `chipwise-cam post` and the library's
`Error::Blocked` list every hold of every held setup with its setup and,
for a finding, its toolpath, program line and witness point. Each
verification report lists `programs`: the identity of every replayed setup
program, a SHA-256 of its NC without comments. `POST /post` returns each
file's `programIdentity` and blocks a file whose identity differs from the
verified one, for example after changing post options. Reports also list
`evidence`: per setup, a key over the part, resolved setup, stock, machine,
post, tolerance, replayed program and the key of the setup whose stock it
received, so a change to an earlier setup changes every later key. `chipwise-cam post`
makes the same release decision. The setup's part,
fixture and initial stock meshes remain independently available. The
standalone G-code checker and simulator can still read existing controller
files. For TCP post capabilities and differences from the retired XYZ
post, see the [post documentation](../crates/chipwise-post/README.md).

The replay also checks the decoded program against the setup's fixtures,
with every tool assembly, and against the machine's own bodies. Contact is
an error with code `replay.fixture_contact` or `replay.machine_collision`,
located on the body it meets; a sweep that cannot be certified is
`replay.fixture_clearance_unresolved` or
`replay.machine_clearance_unresolved` and also blocks export.

A problem that comes from the replay carries `code`, a stable name such as
`replay.gouge`, `replay.rapid_into_stock`, `controller.joint_limit` or
`lower.machine_collision`, and
`class` (`collision`, `gouge`, `excess`, `skipped`, `unreachable`,
`unsupported`, `inconclusive` or `stale`). Decide from `code`, `class` and
`severity`; `text` is for people and may be reworded. The record behind
these fields is `chipwise_finding::Finding`, and `chipwise-gcode sim`
reports the same codes.

A cutter touching stock during a non-cutting feed carries
`replay.noncutting_feed_into_stock`. A commanded rapid carries
`replay.rapid_into_stock` or `replay.rotary_rapid_into_stock`. All three
are collisions. The playback marker can use the originating move's clock
when the decoded span has one unambiguous source. The evidence retains the
controller time and the physical program line.

A posted LinuxCNC wear contour stops before compensation if the tool-table diameter entry is outside the allowed wear range.

LinuxCNC export accepts `options.path_mode` with `off`, `blend` and
`exact`. The default `off`, like Fusion's LinuxCNC post, writes no G64 or
G61: the controller's startup mode applies, given by the job's
`settings.machine.cornerBlendMm` (the Shop's Corner blending), else the
machine profile's `controller_blend` (mm, or `unbounded` for a bare G64,
which is also what an absent value means and what every built-in profile
uses). Each corner's rounding, at most that
far and never past half of either block, is swept against the part and
stock as the chord across the corner; an operation with a corner that
cannot be shown clear gets a located `post.blend_unchecked` warning in
the replay. `blend`
spends part of the operation's tolerance budget on eligible cuts with
G64 P, subject to `options.blend_tolerance_mm` as a cap, and G61
elsewhere. `exact` selects G61. Native splines post in every mode.
Posted sections include the applied `pathControl`. Files include
`cycleTimeJerkS` when the machine profile provides jerk and acceleration,
timed with the path mode the program runs in; the replay manifest gives
the same model as `machineTotal` and per-operation `machineTime`.
