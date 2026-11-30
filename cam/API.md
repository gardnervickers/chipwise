# Chipwise CAM local API

Start the workbench with `chipwise-cam serve --host 127.0.0.1 --port 8737`. The browser UI at `/` and the JSON API use the same loopback origin. Lengths are millimetres, angles are degrees, feeds are mm/min, and cycle times are seconds.

A job identifies one editable document. Two jobs created from the same STEP have independent revisions, settings, and history. The server reuses STEP recognition and its mesh by SHA-256. The planner reuses unchanged setup results and their verified stock. During an operation edit it restores the latest matching verified operation boundary when retained, replays any intervening unchanged operations, then plans the affected operation and stock-dependent suffix. Stock, work-frame, fixture, material, coolant, machine and tool changes invalidate affected work when their effective inputs change. Display-only edits can reuse the current plan. After publishing the plan, the server exposes sampled stock for preview and runs the full stock comparison and reference-post readback concurrently. Mutation responses contain the plan snapshot captured before background verification starts. The job's `planRevision` identifies the revision that built the current native plan. A display-only edit or exact repeat can advance `rev` while retaining `planRevision` and its path geometry. It is null while a plan is pending.

## Revisions and failures

Send the last observed revision in `If-Match: "3"` on a write. JSON writes also accept a top-level `rev` field. A supplied stale revision returns **409** with `details.rev` set to the current revision. Omitting both is an unconditional write. A job publishes derived results for its current revision. An authoring response returns the committed revision's snapshot even if a second write has already advanced the job. The workbench serializes edits and refreshes the plan before retrying a queued write after **425** or a revision conflict.

Successful authoring mutations advance the revision, including undo and redo. Verify and post respond with the revision they consume. They update derived results without creating a new authoring revision. Mutations include a `changed` summary. For authoring mutations it includes the recalculated operation count, operations with no tool, and before/after cycle estimates. Invalid operation parameters can be saved and appear with an explanation in the snapshot.

Errors are JSON `{"error":"message","details":null}` unless an HTTP extractor rejects the request before routing. **404** means the job or resource is unknown, **422** means invalid input, and **425** means the dependent plan or verification is still in progress. Internal errors use **500**. Uploads are limited to 32 MiB per STEP and JSON requests to 2 MiB.

## Jobs, events, and geometry

| Method and path | Request | Response |
| --- | --- | --- |
| `POST /api/jobs` | Multipart with a STEP `file` and optional `saved` field containing a draft as JSON. JSON bodies accept `{"sample":"bracket"}` or `{"saved":draft}`. Samples are `bracket`, `manifold`, and `mold`. | **202** `{jobId,rev:1,progress,changed}` |
| `GET /api/jobs/{id}` | | Current job snapshot |
| `GET /api/jobs/{id}/events` | | SSE carrying unnamed JSON messages |
| `GET /api/jobs/{id}/mesh?what=part\|stock\|fixtures` | Defaults to `part`. Optional `setup`. | Self-contained GLB, with STEP face and edge IDs on part mesh nodes |
| `GET /api/jobs/{id}/features` | Optional `setup`. | Array of `{id,kind,name,faces,z,size,dia,depth,tags}` records, with geometric properties where available |
| `GET /api/jobs/{id}/toolpaths?ops=1,2` | Optional comma-separated display operation numbers and `setup`. | `{ops:[{id,segments,kinds,lineMap,motions,toolAxis}]}` |

Imports receive a job ID and queue for the planner when its worker is occupied. Follow the job's event stream for progress.

A snapshot has `jobId`, `rev`, `file:{name,sha256,size,bounds,modelBounds,featureCount}`, `settings`, `fixtures`, `setups`, and `readiness:{state,blockers,notes}`. The feature count covers recognized machining features. The features endpoint also includes faces and edges for geometry selection. Each setup has `id,name,side,time,ops`. Planned setups include `stockBounds` and `partBounds` as `{min,max}` in their own work coordinates. Operations have stable `id`, display number `n`, `kind,name,enabled,edited,status,reason,toolId,toolDescription,toolNumber,time,targets,params,readouts`. Generated operations report the deepest cutting Z in `zMin` and Z travel heights in `params.clearance` and `params.retract`, also in the setup frame. Generated operations supply their recognized features or faces in `targets` where available. Use `toolDescription` and `toolNumber` for display. Keep `toolId` and operation IDs for editing and targeting. User-facing diagnostics use operation names and tool descriptions.

Status values include `planning`, `generated`, `skipped`, `uncertain`, `refused`, `blocked`, `noTool`, and `manual`. A hole operation can report `skippedFeatures` with the protected feature IDs, centers, and reasons. It still generates paths for the remaining centers. A group with every center protected has status `skipped`.

Each parameter appears as `{value,source,calc,valid,unit,message,suggested,reason,explanations}`, with optional values where available. Sources are `calc`, `override`, `job`, and `auto`. Display parameters use whole rpm and mm/min, hundredths of a millimetre for lengths, and tenths of a percent. Calculations and saved edits retain full precision. Readouts report chip load in mm/tooth for milling or mm/rev for drilling, surface speed in m/min, material removal rate in cm³/min, and power in kW and percent of the available spindle power when the calculator supplies them. For cutting arcs and helices in the setup XY plane, `readouts.arcFeed` reports min/max ranges for `center`, `outerEdge` and `innerEdge` in mm/min. Edge values use the programmed move duration and the corresponding radial path. The inner range is null when no positive inner radius is available. Operation time estimates use the planned distances and programmed rates. `timeBreakdown` contains `cutting`, `rapids`, `ramps`, `linking`, `toolChange`, and `dwell` in seconds. Tool change duration comes from the machine profile. The total for an operation that changes tools is null when the profile omits the duration. `timeSharePct` compares the operation to the job total and `dominatesTime` flags shares of at least 35%. Controller acceleration, spindle startup, and operator work are outside the estimate.

Readiness is `working`, `ready`, or `blocked`. Blockers carry a `kind`, `text`, and a `target` that can point to an operation, field, or verification problem. `safetyCritical` flags part contact, collisions, and machine-limit findings. `postDisposition` is `resolve` for blockers that require a correction, and `confirm` for findings that can be included in a typed override of an otherwise valid program. Notes include a `count` and `targets` list. Most notes are grouped by kind. The stock notes and blockers describe each region separately. Check post export eligibility as well as readiness before downloading a program.

The event stream replays a bounded history for the current revision and then follows live changes. Events are `{type:"phase",rev,phase,pct}` for `reading`, `features`, `planning`, `feeds`, or `posting`, `{type:"rev",rev,state}` for `planning`, `ready`, or `error`, and `{type:"verify",rev,pct}`. A ready revision event means the plan and sampled stock preview are available. Verification percent advances as stock comparisons and reference posts finish. The snapshot exposes `planning` and `verification:{pct,current}`. `current` becomes true after the completed result is published at 100%. `history:{undo,redo}` gives the server's next action labels or null. Re-read the snapshot after reconnecting and ignore events older than the last applied revision.

The default meshes and display toolpaths use the first setup's work frame. Supply `?setup=<id>` on the mesh, features and toolpath routes to see the chosen setup in its own work coordinates, including the flipped part and only that setup's toolpaths. Operation display numbers stay job-wide when filtering by setup. The snapshot gives each planned setup's `frame:{originModel,rotation}` for transforming model coordinates. Posted coordinates are local to the program's setup.

The toolpath endpoint streams a single JSON document. Toolpaths encode six little-endian float32 values per line segment, in order `x0,y0,z0,x1,y1,z1`, as standard Base64. `kinds` contains `cut`, `rapid`, `lead`, or `plunge`. `lineMap` contains physical one-based program line numbers after a post, or nulls where unavailable. Display arcs are tessellated into line segments. Dense setups can use fewer display chords to limit the preview size.

Playback metadata includes one `motions` record per programmed move. Its `segments` count consumes that many consecutive display segments in the same operation. The first segment start and last segment end give the programmed endpoints. `feed` is the programmed rate in mm/min, or null for a traverse at the machine rapid rate. `tool` is the cutter ID. An arc or helix also carries `arc:{center,normal,sweep}` in the display frame, with a signed right-handed sweep in radians and linear travel along the normal when the endpoint heights differ. `toolAxis` is the setup's positive Z in the display frame. Problem indexes still refer to the display segments.

## Editing routes

All paths in this table are relative to `/api/jobs/{id}`, except the history routes.

| Method and path | Request | Additional response fields |
| --- | --- | --- |
| `PATCH /settings` | Partial settings, with nested objects merged and arrays replaced. `origin.custom` replaces axis-based origin selection. | `job` |
| `PUT /tools/{toolId}` | Add or update a job cutter with flat metric geometry. Optional `copyFrom` names a library cutter to duplicate into a new ID. | `toolId,job` |
| `PUT /fixtures` | Entire `{vise?,items:[...]}` payload. | `job` |
| `POST /ops` | `{kind,setup,after?,targets?,params?}` | `op,job` |
| `PATCH /ops/bulk-feeds` | `{scope,field,value}` for one revisioned bulk edit. | `bulkEdit:{applied,skipped},job` |
| `PATCH /ops/{opId}` | `{params?,reset?,enabled?,name?,toolId?,targets?}`. Reset accepts an array of fields or `"all"`. | `op,job` |
| `DELETE /ops/{opId}` | | `job` |
| `POST /ops/{opId}/duplicate` | Optional empty object | `op,job` |
| `POST /ops/reorder` | `{setup,order:[opIds]}` | `job` |
| `POST /suggest` | `{setup,keepEdited:true}` | `diff:{added,removed,changed},job` |
| `POST /setups` | `{side:"bottom",fixture:"vise"}` | `setup,job` |
| `POST /api/undo`, `POST /api/redo` | `{jobId}` | `label,job` |
| `GET /file` | | Opaque workbench job JSON |
| `PUT /file` | The JSON returned by `GET /file` for the same STEP fingerprint. | `job` |

A bulk scope is `{ops:[opIds]}`, `{tool:"T7"}` (or a library tool ID), or `{material:"titanium"}` for the current material. Fields are `rpm`, `surfaceSpeed` in m/min, `chipLoad` in mm/tooth, `feed` in mm/min, and `scaleSpeeds` as a percentage of the currently applied values. For example, 90 scales the editable RPM, feed and plunge to 90%. Speed and chip-load targets convert using each operation's effective cutting data. The edit skips incompatible operations with reasons and returns the applied operation IDs. An invalid converted value rejects the mutation before any operation is changed.

The snapshot's `toolLibrary` includes the complete job library before carousel filtering. Tool edits use `name,type,diameter,flutes,flute_length,overall_length,corner_radius,shank_diameter,stickout,holder_diameter,holder_length` and cutter-specific fields. A new tool receives an unused T number and is added to the job's allowed tool list. The job file stores additions and overrides and a subsequent revision replans against them. `GET /api/tools` remains the bundled reference catalog.

Targets can include `faces`, `edges`, `features`, and a `filter` of `allTopFaces`, `allHoleEdges`, or `allOuterTopEdges`. A filter array selects the union, so one chamfer operation can target both top-outer and hole edges. Pass raw values or `{value,source}` in `params`. For example, `{"params":{"feed":2400},"reset":["plunge"]}` replaces the feed and resets plunge on that operation. A parameter value of `{"source":"calc"}` also clears its override. The server retains failed edits so clients can display the original value and its validation result.

Filtered operations can include `resolvedTargets` with the native target IDs. Use them when seeding an explicit geometry edit. Chamfer operations can also include `edgeNotes` entries with `id`, `status`, and `reason`. The ID matches the picker edge. A `deferred` edge was skipped and a `limited` edge was only partly cut.

An explicit feed on a planar Ra finish reports `params.ra.overriddenBy:"feed"`. On a curved Ra finish this field identifies an explicit `stepover` or `stepdown` that replaces the calculated spacing. Finish parameters include `ra`, `pattern`, `passAngle`, `linking`, `cutDirection`, and, for 3D finishes, `finishStrategy` and `floorZ`. Set `chamferWidth` and `angle` on chamfer operations. Outside profiles accept `floorZ`, `breakthrough`, `leadInType`, `leadInSize`, `leadOutType`, `leadOutSize`, `profileStart`, and holding-tab options. Use `"auto"` or a setup-XY pair for `profileStart`. `tabPositions` accepts an array of setup-XY pairs. Pocket and 3D roughing operations accept `strategy` and `radialEngagementPct`. 3D roughing also accepts `floorZ`. Roughing and 3D finishing can cut to the available flute and holder reach and report the deeper stock for a follow-up operation. The operation-kind library lists the applicable parameters per kind.

Multi-region operations include a `regions` array. Each entry reports the region's `id`, `name`, `status`, `reason`, `toolId`, `toolDescription`, `toolNumber`, `rpm`, `feed`, `plunge`, and tagged `params` when available. The operation and its regions can each carry `calculationNotes` with native explanations such as the spindle-power limit. Recognized features without a verified dedicated cut appear by name in the readiness notes.

Machine IDs come from the shared chipwise-tools catalog. Saved jobs with the `generic-vmc-linuxcnc` profile use `generic-mill`, a 300–24000 RPM mill with a 12-pocket carousel and an 8-second estimated tool change. The `machine.rigidTap` setting defaults to `false` and reaches native operation dispatch and the planned operation parameter `params.rigidTap.value` with source `job`.

Coolant defaults to `auto`. The material profile recommends flood for aluminium and titanium, air for acetal, and dry cutting for cast iron. Automatic selection falls back to an available machine mode when the profile lacks the recommended mode. The snapshot exposes effective coolant in `settings.coolantStatus` with `value`, `source`, `recommended` and, for automatic selection, `reason`. `settings.coolant` keeps the authored selection so material and machine edits can recalculate it. Explicit `off`, `flood`, `mist`, and `air` settings stay explicit choices. LinuxCNC air defaults to M7. A configured `air_output` uses the selected digital output.

Stock offsets use `sides`, `top`, `bottom` and optional `perSide` values `minX`, `maxX`, `minY` and `maxY`. A centered box uses `size:[x,y,z]`. Explicit stock uses `mode:"explicit"` with model-coordinate `min` and `max` vectors. The snapshot reports the allowances in `settings.stockResult` once planned. The work offset can be G54 through G59.3 and defaults to G54 for setup 1 and G55 for setup 2. Both default to the original stock's minimum XY corner and top in their own orientation. Setup 2's `operatorNote`, program header and setup sheet identify its separate touch-off. Origin supports independent X and Y picks of `min`, `center` and `max`, with Z of `stockTop`, `partTop`, `bottom` or a custom XYZ point in model coordinates.

The Job setup workholding setting is `settings.workholding` with `none`, `vise`, `clamps`, or `plate`. Explicit setup overrides remain scoped to their setup. Fixture definitions resolve in each active setup's work frame. The fixture mesh defaults to the first setup. The accepted item kinds are `clamp`, `keepout`, and `box`. Every item has an `id` and may have a display `name`. `appliesTo` defaults to `"all"` and also accepts an array of operation IDs to limit which toolpaths avoid the box.

- Use `{id,kind,center:[x,y],size:[sx,sy],height}` for a box that starts at stock top. For explicit Z bounds, supply `zMin,zMax` in place of `height`.
- Box bounds can also use XY `min,max` with height or a Z range, or XYZ `min,max` on their own.
- Use `{id,kind:"keepout",corner:"-X-Y",size:[sx,sy],depth:"all"}` to anchor a keep-out to the indicated part corner. Corner values are `-X-Y`, `+X-Y`, `-X+Y`, and `+X+Y`. A positive depth in millimetres starts at part top. An omitted depth or `"all"` protects the full stock depth.
- A `vise` setup defaults to the greater of 6 mm and 15% of its stock height for grip, with 150 mm jaws along X and 15 mm jaw thickness. Side cuts stop 1 mm above the jaw top by default. `fixtures.vise` can override `{gripDepth,jawWidth,axis,jawThickness,clearance}`. Explicit `gripDepth:0` turns off the jaw geometry and depth limit. The snapshot carries the resolved vise dimensions on each applicable setup. Tall fixtures raise clearance and retract heights.

The workbench JSON carries the native `engine` job, workbench settings, fixture definitions and operation edits. `--workspace DIR` persists the authoring revision and draft in `<uuid>.job.json` and the STEP in `<sha256>.step`. To open a portable draft as a new job, send `{"saved":draft}` using the draft returned by `GET /api/jobs/{id}/file`. The server validates the indexed STEP by SHA-256. If necessary, it also checks the original filename in the workspace and indexes a matching file. If neither file matches, the API returns **404** with `details.file:{name,sha256}`. Submit the selected STEP and draft together with multipart. A mismatched upload returns **422** with the same expected-file details. An existing job ID can also be opened after a restart. History and posted file URLs are scoped to the running server.

## Verify, post, and report

| Method and path | Request | Response |
| --- | --- | --- |
| `POST /verify` | Optional empty object | **202** `{rev,pct,changed}`; progress on the event stream |
| `GET /verify` | | `{rev,current,pct,problems,problemGroups?,leftoverCount?,deviationMesh?,deviationTolerance?}` |
| `GET /verify/stock?rev=N` | Optional revision bound | Binary GLB of the sampled stock once the plan is available |
| `POST /verify/problems/{pid}/accept` | Optional empty object. Pass a current problem ID or its `regionFingerprint`. | `{rev,changed,job}` for the reviewed finding |
| `POST /post` | `{post,programNumber,fileName,split,options,confirmPost?}` | `{rev,postKey,changed,files,sections,checks,programTools,toolNumbers,setupTools,export}` |
| `GET /posted/{key}/{name}` | Use the URL from post. | Program text |
| `GET /summary.txt` | | Alias for the plain-text setup sheet |
| `GET /setup-sheet.html` | | Printable setup sheet, `text/html; charset=utf-8`. Use `?download=1` for a named HTML attachment. |
| `GET /setup-sheet.txt` | | Plain-text attachment named `<part>-setup-sheet.txt`, `text/plain; charset=utf-8` |
| `GET /setup-sheet.json` | | Setup sheet render model, `application/json` |
| `GET /api/materials`, `/api/machines`, `/api/tools`, `/api/posts` | | Picker arrays keyed by `id` with a display `name` |
| `GET /api/operation-kinds` | | Operation picker rows with `id`, `name`, `nativeKind`, `editableParams`, and supported strategies where applicable. Unsupported kinds include `available:false` and `reason`. |

Verify problems include `id,kind,severity,setup,op,t,line,moveIndex,attemptedMoveIndex,xyz,what,with,depth,text,accepted,fix` when available. Kinds are `collision`, `fixture`, `holder`, `rapid_into_stock`, `gouge`, `left`, and `limit`. Severity is `error`, `warning`, or `note`. `blocksPost:true` denotes a reviewable warning that gates readiness and export. Locations use the display work frame in millimetres. Displayed coordinates and depths have up to three decimal places. Display move indexes are zero-based. Program lines are one-based and refer to the verification reference post. For a specific download, use the post checks and toolpath line map for that file. A finding for a rolled-back motion can carry `attemptedMoveIndex` in the setup's motion sequence.

When a problem has `fix:{label,patch}`, send an Add op patch containing `kind` and `setup` to `POST /ops` at the current revision. For edit patches, send the fields other than `op` to `PATCH /ops/{op}`. A facing gouge can set `params.floor_z_mm`, and an attributed collision can set `enabled:false` to defer the affected operation. Accept records review of a current note or one remaining-stock region. Acceptances use the native region fingerprint and survive revisions with matching regional evidence. A completed stock comparison retires decisions for regions that have changed or disappeared. Undo or restoring a saved job can recover its review decisions. Groups expose each location's dimensions, depth, position, and review state. Older setup-wide decisions still apply when their original checked-stock hash matches. Decisions based on the former region summaries require a fresh review. The deviation mesh shows a closed surface of the final volumetric stock.

`problemGroups` collects matching findings in one setup under `{id,setup,kind,severity,text,count,locations}`. Matching `left` findings share a single row in `problems`, with the group `id` and `count`. Stock groups include `maxThickness` in mm when available. An engine-aggregated region also supplies `regionCount` for the underlying stock patches and retains a single location ID for review. Each location carries `problem` (the individual finding ID), `accepted`, and any available `xyz`, `bounds:{min,max}`, `depth`, `op`, `line`, `moveIndex`, `attemptedMoveIndex`, and `fix`. Optional `nearestFeature` and `nearestOp` name and ID pairs give display context based on recognized feature anchors and nearby cutting paths. Use individual location IDs for acceptance and navigation. Bounds use the display frame. `deviationTolerance` reports the display setup's checked comparison threshold in mm.

During path generation the swept verifier checks the tool assembly against authored fixture prisms and the evolving stock, including material left in the retained part. The final stock comparison checks the STEP target for gouging and leftover material. Collision findings can include `what` naming the cutter, shank, neck or holder, `with` naming the contact object, and `contactStatus` distinguishing confirmed violations from unresolved contact. This verification uses the stock envelope for tool contacts with the retained part.

The material review uses the final stock after scheduled cuts. For axial plans the heightfield planner supplies the machining intent and the posted volume checks that stock remains in the review region. The intent scope excludes authorized tabs, intentionally protected keep-out stock and hole locations, offcuts outside a verified through-profile, and margin cells that a checked opposing setup clears across their entire footprint and depth. It groups adjoining confirmed excess with overlapping heights and the same machining intent. Each region has its own finding with a centre in `xyz`, approximate bounding dimensions in `regionSize`, and maximum confirmed excess in `depth`. The text names the associated or nearby feature or face when available. `leftoverCount` in verification, readiness and native simulation counts outstanding regions. `residualCells` counts the confirmed excess cells in each region for diagnostics.

Post accepts `split:"perSetup"` or `"single"`. The default per-setup filenames are `<part>-setup1.ngc`, `<part>-setup2.ngc`, and so on. `fileName` overrides the stem. A combined `single` file uses `<stem>.ngc`. Program numbers start at `O1001` unless `programNumber` supplies a different starting value. Common options are `comments`, `lineNumbers`, and `arcs`. Plugin options are described by each post's `optionsSchema`. `files` entries include `name`, `program`, `lines`, and an immutable preview URL. Each section identifies its operation and inclusive physical line range in a file. The LinuxCNC setup header states the program number, work offset, touch-off, stock dimensions, material, and coolant. With comments enabled, each operation section starts with its numbered display name and loaded cutter description. Checked setup comments also carry tool geometry and stickout, programmed RPM and feed, modeled chip load, and the stock allowance when verified facing, roughing and outside contour cover it. Checks report `pass`, `note`, `fail`, or `info`, including LinuxCNC interpretation and motion comparison against the plan. A blocked revision may return a preview. Export requires `export.eligible:true`; otherwise read `blockedReasons` and `limitations`. URL contents are immutable while retained. The server keeps the last eight post results per job.

When an otherwise valid program is blocked only by reviewed excess stock or gouge findings, the response includes `export.canPostAnyway`, `export.confirmationKey`, and `export.confirmationText`. Display `blockedReasons` and identify any `criticalReviewReasons`. After the operator types `POST ANYWAY`, repeat the same POST with `confirmPost:{key,text}`. The server binds the override to the revision, verification report and post options. A confirmed program records the typed phrase and review digest in its header, including when optional comments are off. The response lists `export.reviewedReasons` and the job retains the findings. A changed output requires a fresh review. Planning errors, collision and travel findings, and failed controller readback remain in `mustResolveReasons` and require a correction before export.

LinuxCNC `options.units` defaults to `"mm"` (G21) and also accepts `"inch"` (G20). The file uses whole RPM, whole mm/min or tenths of an inch per minute for ordinary feeds, and up to four decimal places for coordinates. As needed, `G84` feed uses up to six decimal places to preserve spindle RPM times pitch. Readback checks the decoded rates against the machine limits. Job data and API geometry remain in millimetres.

`programTools` and `toolNumbers` describe the same cutter inventory from the post's actual tool assignments. `setupTools` also records the length registers and controller-managed changes per setup. A preloaded tool is included through its length assignment. The workbench compares the inventory with the sheet for that exact artifact.

The three setup sheet formats use the same [report model](report/README.md). Each request reads the current job revision with its verification and most recent post. Pass `?post=<postKey>` to select the exact posted artifact for the current revision. Jobs without a current post still have a draft sheet, and the sheet identifies blockers. The printable HTML links to the matching text route.

## Posted simulation

`GET /api/jobs/{id}/sim?rev=R&setup=S&resolution=N` replays an in-memory post using the current job and its saved post options. The default setup is the first setup. Resolution counts voxels along the longest side, defaults to 192, and is clamped to 32–384. It controls the output sampling grid. Stock removal uses its own dexel spacing, the coarser of 0.2 mm and the longest stock side divided by 256. The manifest and volume share the same replay. The manifest waits for the revision’s automatic verification report. Repeating POST /verify for that revision reuses the same report. Per-request download overrides such as arc lowering are checked against the plan when posted. Playback represents the saved job options. A later setup inherits the previous setup’s final stock across supported cardinal remounts. The report records a stock-box fallback if the transfer is unavailable. A superseded revision returns **409** and a plan still in progress returns **425**.

Coordinates match `/mesh?what=part&setup=S`. Index `from` and `to` by the names in `joints`. An XYZ machine supplies a legacy `a = 0` slot and `kinematics.kind = "xyz"`. Single-rotary kinds are `xyza`, `xyzb`, and `xyzc`. The two-rotary kinds describe the physical chain as `table_table`, `head_head`, or `head_table`. Coordinates are in mm and angles in degrees.

`kinematics.workFromPart` is the row-major 4×4 part-to-work transform with every rotary at zero. `kinematics.rotary` lists the table rotaries first, innermost (nearest the part) first, then the head rotaries, innermost (nearest the tool) first. Each operation acts on the result of the previous one. Axes and centres are expressed with every rotary at zero. `moves` is `"table"` or `"head"` and defaults to `"table"` in older manifests. `parallelTo` gives the profile direction as `"x"`, `"y"`, or `"z"`. The numeric `axis` and `sign` determine the rotation.

Apply `workFromPart` and then each table rotation to move a part point to work coordinates. For angle `a` and centre `c`, each rotation maps `p` to `c + R(axis, sign*a) · (p - c)`. The spindle axis starts at +Z and head rotations tilt it in head chain order. Head centres are pivots relative to the zero-angle spindle gauge point. In joint mode, XYZ locates the tip at zero head angles. Let `v0 = [0,0,-gaugeLength]`. Apply the head chain with its pivots to `v0` and add the displacement from `v0` to the programmed XYZ. Apply the inverse table-to-work transform to express the resulting tip and axis in the part frame. In TCP mode the part-frame tip is authoritative. For machine view, transform it to work coordinates using the table chain and tilt the tool using the head chain. TCP tip placement does not need the head pivot.

The response has the following layout. The example abbreviates the parallel segment buffers.

```json
{
  "rev": 7, "setup": "setup-1", "source": "posted",
  "joints": ["x", "y", "z", "a"],
  "kinematics": {
    "kind": "xyza",
    "workFromPart": [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1],
    "rotary": [
      {"name":"A","axis":[1,0,0],"center":[0,0,0],"sign":1,"wrapped":false,"min":-999999,"max":999999,"moves":"table","parallelTo":"x"}
    ]
  },
  "tools": [
    {"id":"T7","number":7,"kind":"flat","diameter":6,"cornerRadius":0,"fluteLength":18,
     "stickout":26,"shankDiameter":6,"holder":[{"diameter":20,"length":30}],"gaugeLength":56}
  ],
  "ops": [{"id":"op-3","name":"Rough pocket","colorIndex":0,"t0":0.0,"t1":312.4,"tool":"T7"}],
  "segments": {
    "count": 0, "t0": [], "t1": [], "kind": [], "interp": [], "op": [], "tool": [], "line": [],
    "from": [], "to": [], "arc": {"index":[],"center":[],"normal":[],"sweep":[]}
  },
  "total": 4521.7, "timing": "trapezoid",
  "volume": {
    "url":"/api/jobs/example/sim/volume?rev=7&setup=setup-1&resolution=192",
    "dims":[192,144,77],"min":[-20,-15,-8],"max":[20,15,8],"timeScale":0.069
  },
  "summary": {
    "remainingMm3":0,"leftoverMaxMm":0.31,"leftoverInScopeMaxMm":0.16,"gougeMaxMm":0.0,"collisions":0,
    "maxTipFeedRatio":1.0,"windingTurns":2.0,"windingTurnsByAxis":{"a":2.0}
  },
  "problems": []
}
```

Tool kinds are `flat`, `ball`, `bullnose`, `drill`, `chamfer`, and `tap`. Lengths are in mm. The holder cylinders begin at stickout and extend toward the spindle in array order. Optional `gaugeLength` is the gauge-point-to-tip distance. Its default is stickout plus the sum of holder lengths.

Each segment has a start and end time in seconds, numeric kind (0 rapid, 1 linear feed, 2 clockwise arc, 3 counterclockwise arc), zero-based indices into `ops` and `tools` (-1 for none), and a one-based physical G-code line (0 for none). `from` and `to` hold `count × joints.length` values. `interp[i] = 0` denotes joint interpolation, with work-coordinate XYZ describing the zero-head-angle tip. `interp[i] = 1` denotes TCP interpolation, with XYZ describing the part-frame tip. A missing `interp` means all 0. In both modes rotaries interpolate linearly in segment fraction. Arc metadata gives the segment index, centre and unit normal in the same XYZ frame as the segment, and right-handed sweep in radians. A G17 counterclockwise arc around +Z has positive sweep and its clockwise counterpart has negative sweep. The tip follows the arc with helical rise along the normal.

Treat successive `t0` and `t1` values as continuous except across dwell and tool-change gaps. The block time incorporates available axis limits under an exact-stop assumption. Clients can use a linear fraction across that time. `timing` is `"trapezoid"` when moved joints have acceleration limits or `"feed"` when the result uses a fallback. G95 uses the programmed feed per revolution and the active spindle speed. When RPM is unavailable, the block uses a joint rapid-rate estimate and carries a `feed_per_rev_missing_spindle` finding. `windingTurns` is the greatest absolute unwrapped A position divided by 360. `windingTurnsByAxis` gives that value separately for each configured rotary. Verification findings have the existing problem shape with `t` in seconds and `line` where a source block is known. Findings lowered from a canonical toolpath can also carry `source: {"span": 7, "index": 11}` with zero-based span and move or sample indices. Posted readback has no canonical source, so it omits this member. Structured locations and bounds use the selected setup frame. The review text retains coordinates from the verification display.

A machine profile can declare a canonical joint list via `axes`, rotary geometry in `rotaries` in application order, and modal TCP commands in `tcp`. The simulator solves the XYZ joints that keep the TCP tip on its part-frame path. G43.4 and G43.5 enable the modeled TCP mode, and G49 is the default off command. In G43.5, G0/G1 may specify a part-frame tool axis with I/J/K in place of rotary addresses. The interpreter normalizes the vector, rejects zero vectors, and resolves the rotary endpoint by joint limits and continuity from the current winding. The manifest carries the resolved rotary endpoints. G2/G3 retain the arc-center meaning of I/J/K. M128 and TRAORI are dialect hooks. The interpreter requires unwrapped rotary addressing for simulation. Wrapped axes remain visible in metadata.

Chipwise recognizes explicit move semantics such as `(MOVE: Link)` on a motion or on a standalone line immediately before the motion. A feed block marked Rapid, Link, or Retract is checked for stock contact as a non-cutting move. A cutter contact on such a move reports `rapid_into_stock` and uses collision class 4.

`leftoverMaxMm` and the binary class plane describe the entire stock. `leftoverInScopeMaxMm` measures excess in the machining-review scope. The scope excludes authorized tabs, protected and held stock, verified offcuts, and margins cleared by an opposing setup. Excess outside that scope stays visible in the volume. In-scope volumetric regions supplement the native heightfield review where its reviewed intervals and the two grids' transverse projection bounds do not account for the excess. For an axial setup, a possible-stock heightfield cell and a partially supported dexel footprint leave an upward-exposed residual unresolved. The finish tolerance, mesh deflection and transverse projection distance bound near-surface ties. An upward-exposed continuation around a recognized concave fillet joins its existing review when connected samples on the same STEP face reach an exact reviewed interval in the same Z slice. Resolved uncovered excess and voids hidden below another part surface still contribute volumetric findings. A planned opposed setup owns exterior voids exposed only in its approach direction. Existing heightfield region IDs and acceptance keys are preserved. The CLI has no CAM machining exclusions, so its two leftover maxima use the same scope. Its JSON includes the same joints, kinematics, tools, and segment buffers.

`GET /api/jobs/{id}/sim/volume` with the same query returns `application/octet-stream`. For `N = nx × ny × nz`, the file is exactly `4N` bytes. Voxel centres are at `min + (i + 0.5) × (max - min) / dims`, with X fastest, then Y, then Z. The planes are:

1. `Uint16[N]` little-endian removal time. 0 is air, 65535 is stock retained at the end, and all other values are seconds divided by `timeScale`.
2. `Uint8[N]` operation index of the removal. 255 means no represented operation.
3. `Uint8[N]` class. 0 is air or ordinary removed stock, 1 is excess remaining stock outside the part by more than the finish tolerance, 2 is retained stock within tolerance or inside the part, 3 is a gouge deeper than tolerance, and 4 is stock hit by the holder, shank, or a rapid.

Draw a voxel while its time value is nonzero and `t < value × timeScale`, with 65535 retained throughout. The finish tolerance is shared by native and posted stock verification. The job default is 0.10 mm and settings.simulation.tolerance overrides it. A STEP gouge that exceeds this tolerance by less than the nominal tessellation deflection is reported as unresolved. `GET /api/jobs/{id}/verify/stock?rev=R&setup=S` returns the final stock GLB in the same frame.

## Plan timing

Set `CHIPWISE_CAM_TIMINGS=1` when starting the server to log STEP parsing, recognition, meshing, setup geometry, feed preparation, each operation, and the final stock comparison in milliseconds. The planner logs reused setups and replayed operations separately. An optimized build with `--features chipwise-cam/profile-planning` also logs CAM kernel spans for the executing planner thread. Use a fresh server process for each cold measurement. Measure from `POST /api/jobs` to `{type:"rev",state:"ready"}` for plan publication and to the `verify` event at 100% for verification completion.

The workspace caches recognized geometry by STEP SHA-256 and fully checked plans in `.chipwise-cache/plans-v1`. A plan key includes the STEP SHA-256, a canonical hash of the prepared engine job, and a build fingerprint covering the engine, camlib, the bundled tool library, and feeds profiles and data, including material YAML. Job-local edits participate in the prepared job hash. A completed plan also records the key for its reconciled saved job. A restart hit restores native programs, sampled end stock, and checked stock and reference-post evidence. The server rebuilds job-specific verification responses and applies current review decisions. Operation execution checkpoints stay in memory.

The plan cache retains up to 16 entries and 256 MiB, with a 64 MiB limit per entry. Access refreshes the eviction timestamp. Writes are atomic and corrupt entries are treated as misses. Builds with a changed fingerprint regenerate both geometry and checked plans. Use `plan disk hit` and `plan disk store` in timing logs to distinguish restart reuse from fresh planning.

## Edit-path profiling

Set `CHIPWISE_CAM_TIMINGS=1` on the server to log the native operation timings and cache hits alongside the authoring, queue, prepare, native plan, motion summary, publish, response and verification stages. Plan times include any affected setup work and stock-dependent suffix. Verification progress reaches 100 after the current report is published. The manifest and verifier share revision-local background work. Superseded revisions drop queued work and cancel active stock passes.

## API integration tests

Set `CHIPWISE_CAM_TEST_WAIT_SECS` to a positive whole number of seconds to override the 300-second timeout for each plan, verification, or SSE completion wait. The tests run in parallel, with one sample job active at a time. The overlapping-import test can still run a sample and a cube job together.

## Engine status

The API saves the complete authoring payload. Active unsupported machining constraints appear in readiness with the affected field or operation.

| Field | Engine status |
| --- | --- |
| `material` | Native material profiles, source-tagged per-operation recalculation, and material-specific coolant recommendations. Ti-6Al-4V uses its own speed and diameter-dependent chipload defaults. Acetal selects dwell-free drilling. |
| `coolant` | Automatic material- and machine-based selection, or explicit off, mist, flood or air. Effective mode affects feeds and the LinuxCNC program. |
| `machine.profileId` | Shared machine profile picker and native calculator/post limits. |
| `machine.powerKw/rpmMin/rpmMax/maxFeed` | Per-job limits used for cutting calculations, load readouts, readiness and posting. The planner targets up to 85% of rated spindle power and explains power-limited recommendations in the inspector. Readouts update from effective engagement and programmed feed. |
| `machine.rigidTap` | Selects LinuxCNC `G33.1` when enabled. The default uses LinuxCNC 2.9+ `G84` with a floating or tension-compression holder and feed equal to spindle RPM times thread pitch. |
| `machine.rapid/travelX/travelY/travelZ/toolSlots` | Machine profile values are available to the workbench. Per-job overrides remain saved pending native support. |
| `stock.mode:offset/box/explicit`, per-side extents | Native rectangular stock. Facing, roughing, outer-contour planning and stock verification use the updated bounds. |
| `stock.mode:cylinder/body` | Shape is saved; exact curved and arbitrary stock removal depends on the engine. |
| `wcs`, `origin` | Native work offset through G59.3, independent XY choices, stock/part Z origins and custom model coordinates. The post uses the planned setup frame. |
| `fixtures.items`, `items[].appliesTo` | Native physical boxes, scoped avoidance, and swept collision checks. Facing and roughing allow for the cutter, shank, and holder at reachable fixture heights. Fixture edits replan setups whose resolved workholding changed. |
| `fixtures.items[].corner/depth` | Native part-corner keep-outs. Protected hole centers are deferred individually so their groups can cut the remaining centers. |
| `settings.workholding` | Projects to the native job's `workholding` field with `none`, `vise`, `clamps`, or `plate`. The default is vise. `settings.workholdingStatus` and each setup's `workholding` carry the effective value and its source. Explicit setup choices apply in their own frames. Vise jaws and depth limits apply only to vise setups. Clamps and plate use the authored fixture geometry. |
| `fixtures.vise` | Native jaw geometry. `clearance` defaults to 1 mm above the grip top and sets the deepest side cut. An operation can use a shallower `floorZ`. |
| `verify.problems`, `verify.problemGroups`, `verify/problems/{pid}/accept` | Native severity, locations, bounds, fingerprints, and repair patches. Native thin-stock groups supply `regionCount` and maximum thickness without re-grouping their checked regions in the API. The workbench uses the union bounds to frame and accept the finding. Refused facing cuts use the part top and requested cutting depth for display bounds. Review persists while the checked region evidence matches. |
| `tools.restrict/allowed` | Native restricted tool library, with stable library IDs or T-number aliases. |
| `toolLibrary` | Job-local cutter edits feed native selection, calculation, and verification. Holder authoring uses the native cylindrical collision envelope. |
| `features[].name` (edges) | Native setup-specific hole names identify diameter, lip type and Z, including counterbore floors. Other edges use shape, approximate polyline length and setup Z. |
| `tools.shortestStickout`, `tools.maxStickout`, op `stickout` | Selection checks feature fit, flute reach from remaining stock, and holder clearance. Refusals explain the limiting dimension in the inspector. Operations sharing a tool and length register share its physical stickout, which drives the deflection calculation and appears in the sheet and post. |
| `prefs.plasticFinish` | Applies a full-depth, springless contour finish when geometry and prior roughing permit it. Enabled by default for acetal. |
| `prefs.pocketRoughing`, `maxEngagementPct` | Native `adaptive`, `offset`, and `zigzag` strategies for pocket and 3D roughing. Max engagement caps roughing radial engagement. Floor finishing calculates its own stepover and wall cleanup uses a separate contour and allowance. |
| `prefs.keepOperationOrder` | The planner groups independent finishing passes by cutter where their order permits it. Keep operation order in Job setup preserves the authored sequence. |
| `prefs.finishAllowance`, `cutDirection`, `autoChamfer` | Allowance accepts a shared value or `{walls,floors}` in mm and defaults to 0.3 mm walls and 0.2 mm floors. Roughing leaves the allowance for subsequent finishing. Climb is the default finishing direction. Auto chamfer adds a deburr pass on reachable sharp edges. Modeled chamfers are detected independently. |
| Basic op edits, tool, feed, RPM, plunge, stepdown, stepover, peck, allowances | Bound to native operations where supported; invalid or incompatible values remain visible with blockers. |
| Finish Ra, pattern, pass angle, linking, 3D strategy and depth limit | Facing and flat finishing use the Ra target to bound feed marks while retaining the geometry-selected tool. Curved finishes also bound scallop spacing. The inspector identifies explicit feeds or spacing that take precedence over calculated values. Facing and flat finishes support parallel, zigzag, and offset patterns. 3D finishing supports parallel, waterline, and scallop strategies with face and setup-Z limits. |
| Rectangular containment | Native for outside profiles, which split into checked open segments at containment or fixture limits. Other unsupported uses remain visible with a readiness blocker. |
| Outside profile, holding tabs and chamfer/deburr | An outside profile defaults to part-bottom Z and zero breakthrough. An explicit `breakthrough` (`breakthrough_mm`) requires matching part and stock bottoms. Tabs require a closed contour and measure height above the stock bottom. Chamfer width and angle apply to selected edges or the top-outer and hole-edge filters. Presets display resolved native targets and `edgeNotes` for dropped or partly cut edges. |
| Hole cycles | Spot, drill, tap, counterbore, and helical bore use feature geometry. R planes follow the entry surface, pecks start at R, and links clear obstructing fixtures. Drilled flat bottoms can suggest a following helical cleanup. A compatible thread mill is offered as a tapping alternative. The job reports modeled bore depth, tip travel, and full-diameter depth. |
| Pencil, rest rough and rest pocket | The picker reports the missing native capability for each strategy. A kind becomes selectable when the native catalog supplies it. |
| Cycle time and arc feed | Operation and setup sheet totals share the native estimate, including dwell and configured tool-change time. Playback shows motion time. Arc edge feeds omit circles below machining tolerance. |
| `simulation.tolerance` | Finish tolerance in mm for the posted volumetric stock comparison. |
| `post.options.g28` | Defaults to `true`, emitting `G91 G28 Z0` followed by `G90` before each `M6`. Use `false` to omit the retract. The route uses the controller's commissioned stored G28 Z. |
| `post.options.pathMode/blendTolerance/naiveCamTolerance` | LinuxCNC defaults to blend mode with `G64 P0.01 Q0.01`. Exact mode emits `G61.1`. Both tolerances are entered in millimetres. The Post panel shows effective settings under More and the server preserves saved values when the request omits them. |
