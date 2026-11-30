# Chipwise CAM local API

Start the workbench with `chipwise-cam serve --host 127.0.0.1 --port 8737`. The browser UI at `/` and the JSON API use the same loopback origin. Lengths are millimetres, angles are degrees, feeds are mm/min, and cycle times are seconds.

A job identifies one editable document. Two jobs created from the same STEP have independent revisions, settings, and history. The server reuses STEP recognition and its mesh by SHA-256. The planner reuses unchanged setup results. During an operation edit it replays and checks the unchanged operation prefix, then plans the affected operation and the stock-dependent suffix. Setup-wide changes to stock, the work frame, fixture geometry or tool assemblies invalidate the affected setup. Material, coolant, machine limits and other cutting settings invalidate operations when their effective native inputs change. Display-only edits can reuse the current plan. The final comparison of the machined stock with the part mesh runs after the plan is published.

## Revisions and failures

Send the last observed revision in `If-Match: "3"` on a write. JSON writes also accept a top-level `rev` field. A supplied stale revision returns **409** with `details.rev` set to the current revision. Omitting both is an unconditional write. A write never publishes a plan, verification report, or post for a superseded revision. Retry a conflict only after reading the current snapshot and reviewing the intended edit.

Successful authoring mutations advance the revision, including undo and redo. Verify and post respond with the revision they consume. They update derived results without creating a new authoring revision. Mutations include a `changed` summary. For authoring mutations it includes the recalculated operation count, operations with no tool, and before/after cycle estimates. Invalid operation parameters can be saved and appear with an explanation in the snapshot.

Errors are JSON `{"error":"message","details":null}` unless an HTTP extractor rejects the request before routing. **404** means the job or resource is unknown, **422** means invalid input, and **425** means the dependent plan or verification is still in progress. Internal errors use **500**. Uploads are limited to 32 MiB per STEP and JSON requests to 2 MiB.

## Jobs, events, and geometry

| Method and path | Request | Response |
| --- | --- | --- |
| `POST /api/jobs` | Multipart with a STEP `file`, or JSON `{"sample":"bracket"}`. Samples are `bracket`, `manifold`, and `mold`. | **202** `{jobId,rev:1,progress,changed}` |
| `GET /api/jobs/{id}` | | Current job snapshot |
| `GET /api/jobs/{id}/events` | | SSE carrying unnamed JSON messages |
| `GET /api/jobs/{id}/mesh?what=part\|stock\|fixtures` | Defaults to `part`. | Self-contained GLB, with STEP face and edge IDs on part mesh nodes |
| `GET /api/jobs/{id}/features` | | Array of `{id,kind,faces,z,size,dia,depth,tags}` records, with geometric properties where available |
| `GET /api/jobs/{id}/toolpaths?ops=1,2` | Optional comma-separated display operation numbers. | `{ops:[{id,segments,kinds,lineMap}]}` |

Imports receive a job ID and queue for the planner when its worker is occupied. Follow the job's event stream for progress.

A snapshot has `jobId`, `rev`, `file:{name,sha256,size,bounds,modelBounds,featureCount}`, `settings`, `fixtures`, `setups`, and `readiness:{state,blockers,notes}`. The feature count covers recognized machining features. The features endpoint also includes faces and edges for geometry selection. Each setup has `id,name,side,time,ops`. Operations have stable `id`, display number `n`, `kind,name,enabled,edited,status,reason,toolId,toolDescription,toolNumber,time,targets,params,readouts`. Generated operations supply their recognized features or faces in `targets` where available. Use `toolDescription` and `toolNumber` for display. Keep `toolId` and operation IDs for editing and targeting. User-facing diagnostics use operation names and tool descriptions.

Status values include `planning`, `generated`, `skipped`, `uncertain`, `refused`, `blocked`, `noTool`, and `manual`. A hole operation can report `skippedFeatures` with the protected feature IDs, centers, and reasons. It still generates paths for the remaining centers. A group with every center protected has status `skipped`.

Each parameter appears as `{value,source,calc,valid,unit,message,suggested,reason,explanations}`, with optional values where available. Sources are `calc`, `override`, `job`, and `auto`. Display parameters use whole rpm and mm/min, hundredths of a millimetre for lengths, and tenths of a percent. Calculations and saved edits retain full precision. Readouts report chip load in mm/tooth for milling or mm/rev for drilling, surface speed in m/min, material removal rate in cm³/min, and power in kW and percent of the rated spindle power when the calculator supplies them. Operation time estimates use the planned distances and programmed rates. Controller acceleration, spindle startup, and operator work are outside the estimate.

Readiness is `working`, `ready`, or `blocked`. Blockers carry a `kind`, `text`, and a `target` that can point to an operation, field, or verification problem. Notes are grouped by kind with a `count` and `targets` list so clients can display one summary per kind and keep the individual locations. Check post export eligibility as well as readiness before downloading a program.

The event stream replays a bounded history for the current revision and then follows live changes. Events are `{type:"phase",rev,phase,pct}` for `reading`, `features`, `planning`, `feeds`, `verifying`, or `posting`, `{type:"rev",rev,state}` for `planning`, `ready`, or `error`, and `{type:"verify",rev,pct}`. A ready revision event means the plan is available. Clients can read the completed verification result after the verification event reaches 100. Re-read the snapshot after reconnecting and ignore events older than the last applied revision.

The meshes and display toolpaths share the first setup's work frame, including when another setup's motions are displayed. The posted files use each setup’s own work coordinates. Toolpaths encode six little-endian float32 values per line segment, in order `x0,y0,z0,x1,y1,z1`, as standard Base64. `kinds` contains `cut`, `rapid`, `lead`, or `plunge`. `lineMap` contains physical one-based program line numbers after a post, or nulls where unavailable. Display arcs are tessellated into line segments. Playback uses the client-side heightfield from these segments.

## Editing routes

All paths in this table are relative to `/api/jobs/{id}`, except the history routes.

| Method and path | Request | Additional response fields |
| --- | --- | --- |
| `PATCH /settings` | Partial settings, with nested objects merged and arrays replaced. `origin.custom` replaces axis-based origin selection. | `job` |
| `PUT /fixtures` | Entire `{vise?,items:[...]}` payload. | `job` |
| `POST /ops` | `{kind,setup,after?,targets?,params?}` | `op,job` |
| `PATCH /ops/{opId}` | `{params?,reset?,enabled?,name?,toolId?,targets?}`. Reset accepts an array of fields or `"all"`. | `op,job` |
| `POST /ops/{opId}/preview` | Same edit body as PATCH and the current revision in `If-Match`. | `rev,opId,op,job,baselineSeconds,proposedSeconds,toolpaths,tools` |
| `DELETE /ops/{opId}` | | `job` |
| `POST /ops/{opId}/duplicate` | Optional empty object | `op,job` |
| `POST /ops/reorder` | `{setup,order:[opIds]}` | `job` |
| `POST /suggest` | `{setup,keepEdited:true}` | `diff:{added,removed,changed},job` |
| `POST /setups` | `{side:"bottom",fixture:"vise"}` | `setup,job` |
| `POST /api/undo`, `POST /api/redo` | `{jobId}` | `label,job` |
| `GET /file` | | Opaque workbench job JSON |
| `PUT /file` | The JSON returned by `GET /file` for the same STEP fingerprint. | `job` |

Targets can include `faces`, `edges`, `features`, and a `filter` of `allTopFaces`, `allHoleEdges`, or `allOuterTopEdges`. A filter array selects the union, so one chamfer operation can target both top-outer and hole edges. Pass raw values or `{value,source}` in `params`. For example, `{"params":{"feed":2400},"reset":["plunge"]}` replaces the feed and resets plunge on that operation. The server retains failed edits so clients can display the original value and its validation result.

The operation preview plans the proposed edit against a copy of the current draft. Its toolpath rows include the generated operations through the selected operation, so clients can reconstruct incoming stock before playing the edited cut. A blocked operation carries its diagnostic in the snapshot. A stale revision returns HTTP 409. Use PATCH to apply the same edit at the preview revision.

Finish parameters include `ra`, `pattern`, `passAngle`, `linking`, `cutDirection`, and, for 3D finishes, `finishStrategy` and `floorZ`. Set `chamferWidth` and `angle` on chamfer operations. Outside profiles accept `holdingTabs`, `tabCount`, `tabWidth`, `tabHeight`, `tabPlacement`, and `tabPositions` as setup-XY pairs. Pocket and 3D roughing operations accept `strategy` and `radialEngagementPct`. The operation-kind library lists the applicable parameters per kind. For mesh roughing the operation snapshot reports `requestedStrategy`, `effectiveStrategy` and, when applicable, `pathStrategy`. These also describe the proposed geometry in an operation preview. Adaptive operations can return `adaptiveCoverage.layers` with the layer depth, the ordinary and confined engagement bounds, and residual areas. Each area applies at the indicated depth.

Multi-region operations include a `regions` array. Each entry reports the region's `id`, `name`, `status`, `reason`, `toolId`, `toolDescription`, `toolNumber`, `rpm`, `feed`, `plunge`, and tagged `params` when available. Recognized features without a verified dedicated cut appear by name in the readiness notes.

Machine IDs come from the shared chipwise-tools catalog. Saved jobs with the `generic-vmc-linuxcnc` profile use `generic-mill`, which retains the former CAM default's 300–24000 RPM range. The `machine.rigidTap` setting defaults to `false` and reaches native operation dispatch and the planned operation parameter `params.rigidTap.value` with source `job`.

Coolant defaults to `auto`. The material profile recommends flood for aluminium and titanium, air for acetal, and dry cutting for cast iron. Automatic selection falls back to an available machine mode when the profile lacks the recommended mode. The snapshot exposes effective coolant in `settings.coolantStatus` with `value`, `source`, `recommended` and, for automatic selection, `reason`. `settings.coolant` keeps the authored selection so material and machine edits can recalculate it. Explicit `off`, `flood`, `mist`, and `air` settings stay explicit choices. LinuxCNC air defaults to M7. A configured `air_output` uses the selected digital output.

Stock offsets use `sides`, `top`, `bottom` and optional `perSide` values `minX`, `maxX`, `minY` and `maxY`. A centered box uses `size:[x,y,z]`. Explicit stock uses `mode:"explicit"` with model-coordinate `min` and `max` vectors. The snapshot reports the allowances in `settings.stockResult` once planned. The work offset can be G54 through G59.3. Origin supports independent X and Y picks of `min`, `center` and `max`, with Z of `stockTop`, `partTop`, `bottom` or a custom XYZ point in model coordinates.

Fixture definitions resolve in each active setup's work frame. The fixture mesh shows the first setup. The accepted item kinds are `clamp`, `keepout`, and `box`. Every item has an `id` and may have a display `name`. `appliesTo` defaults to `"all"` and also accepts an array of operation IDs to limit which toolpaths avoid the box.

- Use `{id,kind,center:[x,y],size:[sx,sy],height}` for a box that starts at stock top. For explicit Z bounds, supply `zMin,zMax` in place of `height`.
- Box bounds can also use XY `min,max` with height or a Z range, or XYZ `min,max` on their own.
- Use `{id,kind:"keepout",corner:"-X-Y",size:[sx,sy],depth:"all"}` to anchor a keep-out to the indicated part corner. Corner values are `-X-Y`, `+X-Y`, `-X+Y`, and `+X+Y`. A positive depth in millimetres starts at part top. An omitted depth or `"all"` protects the full stock depth.
- `vise` carries `{gripDepth,jawWidth,axis,jawThickness?}`, where axis is `X` or `Y` and jaw thickness defaults to 15 mm. The modeled jaws limit side-cutting depth. Tall fixtures raise the applicable clearance and retract heights.

The workbench JSON carries the native `engine` job, workbench settings, fixture definitions and operation edits. Keep the original STEP to reopen the file. `--workspace DIR` additionally persists the authoring revision and draft in `<uuid>.job.json` and the STEP in `<sha256>.step`. An existing job ID can be opened after a restart. Plans and checks are regenerated. History and posted file URLs are scoped to the running server.

## Guided roughing

For a generated operation whose operation-kind record has `roughingComparison:true`, send `POST /api/jobs/{id}/ops/{op}/roughing-options` with an empty JSON object and the observed revision in `If-Match`. The comparison plans candidate strategies on copies of the current job. It returns `rev`, `opId`, `options`, and two recommended option IDs. `winner` is the fastest qualifying path at or below the current path's sampled peak chip section when the reference is free of sustained slotting. A reference with sustained slotting permits a faster qualifying replacement with a higher peak chip section. `lightest` is the fastest qualifying path within 1% of the lowest sampled peak. An unavailable recommendation is null. Concurrent job edits invalidate the comparison. A valid comparison waits for shared native planner capacity. A superseded revision returns HTTP 409 and sustained planner saturation can return HTTP 425.

While a capped comparison runs, `GET /api/jobs/{id}/ops/{op}/roughing-options/progress?maxCuttingForceN=250` with the same revision returns the current stage, candidate label and 1-based position in the current pass. An idle search returns JSON `null`.

Each option includes its eligibility and reason, nominal move time, the sampled peak and its position, a time-binned load trace, remaining-stock checks, cutting-chord preview and a reproducible parameter patch where applicable. Positions are in the first setup's display work frame. The preview may omit segments on very long paths. The load score uses the programmed feed and RPM with a flat end mill, assumes straight equally spaced flutes, and weights end cutting by radius. The optional force number uses the operation's material-specific cutting energy to estimate revolution-average tangential force at each sampled pose.

The `slotting` result reports the cutter diameter, the axial depth threshold, total sampled near-full-width travel, the longest contiguous run and its first sampled position. A sustained run spans at least one cutter diameter. A candidate with a sustained run is ineligible.

Applying a candidate uses the ordinary operation PATCH with the option's exact patch and the comparison revision. This creates a normal undoable job edit. Existing stock review remains part of the normal export workflow.

### Force-limited roughing

For operation kinds with `roughingForceLimit:true`, send `{"maxCuttingForceN":250}` to the comparison endpoint. The `winner` is the fastest eligible candidate after feed scheduling. A null winner means none of the candidates passed. Each verified option has `forceLimit` with the requested limit, peak, XYZ witness, original and scheduled duration, feed range, and time-binned force and feed traces. Its `transitions` report gives the acceleration and its source, the number of steady cutting runs, programmed feed changes at clear and loaded motions, and controller-limited transitions. Its nested `posted` report describes replay of the emitted LinuxCNC file and includes the peak's physical line. Candidates whose full-speed duration exceeds the verified winner can be skipped. They have `comparisonState:"slower"`.

If a saved force limit was refused, a new force comparison can use the operation’s uncapped geometry as its reference. The response marks this row with `comparisonState:"nominal-reference"`. Only an independently verified candidate can be applied.

Apply the winning patch with the observed revision. The operation keeps `maxCuttingForceN` on regenerate and save/reopen. Use `{"maxCuttingForceN":null}` to clear it. The regular toolpath result includes `feedMmMin` per displayed segment, with null for uncommanded rapid travel. Scheduled previews include their programmed feed for the colored overlay. A failed force limit withholds NC contents even if a blocked job would otherwise be eligible for a diagnostic post preview.

## Verify, post, and report

| Method and path | Request | Response |
| --- | --- | --- |
| `POST /verify` | Optional empty object | **202** `{rev,changed}`; completion on the event stream |
| `GET /verify` | | `{rev,current,problems,problemGroups?,deviationMesh?}` |
| `GET /verify/stock?rev=N` | Optional revision bound | Binary GLB of the sampled verification stock |
| `POST /verify/problems/{pid}/accept` | Optional empty object | `{rev,changed,job}` for a review note |
| `POST /post` | `{post,programNumber,fileName,split,options}` | `{rev,changed,files,sections,checks,export}` |
| `GET /posted/{key}/{name}` | Use the URL from post. | Program text |
| `GET /summary.txt` | | Alias for the plain-text setup sheet |
| `GET /setup-sheet.html` | | Printable setup sheet, `text/html; charset=utf-8` |
| `GET /setup-sheet.txt` | | Plain-text setup sheet, `text/plain; charset=utf-8` |
| `GET /setup-sheet.json` | | Setup sheet render model, `application/json` |
| `GET /api/materials`, `/api/machines`, `/api/tools`, `/api/posts` | | Picker arrays keyed by `id` with a display `name` |
| `GET /api/operation-kinds` | | Operation picker rows with `id`, `name`, `nativeKind`, `editableParams`, and supported strategies where applicable |

Verify problems include `id,kind,severity,setup,op,line,moveIndex,attemptedMoveIndex,xyz,what,with,depth,text,accepted,fix` when available. Kinds are `collision`, `fixture`, `holder`, `rapid_into_stock`, `gouge`, `left`, and `limit`. Severity is `error`, `warning`, or `note`. `blocksPost:true` denotes a reviewable warning that gates readiness and export. Locations use the display work frame in millimetres. Displayed coordinates and depths have up to three decimal places. Display move indexes are zero-based. Program lines are one-based and refer to the verification reference post. For a specific download, use the post checks and toolpath line map for that file. A finding for a rolled-back motion can carry `attemptedMoveIndex` in the setup's motion sequence.

When a problem has `fix:{label,patch}`, send the patch fields other than `op` to `PATCH /ops/{op}` at the current revision. A facing gouge can set `params.floor_z_mm`, and an attributed collision can set `enabled:false` to defer the affected operation. Accept records review of a current note or a confirmed leftover warning by numeric problem ID. Accepting a leftover warning covers the locations with the same `stockReview` in that setup. The review identity is tied to the checked stock and target evidence. Errors require a new checked plan. The deviation mesh shows sampled stock heights.

`problemGroups` collects matching findings in one setup under `{id,setup,kind,severity,text,count,locations}`. Each location carries `problem` (the individual finding ID) and any available `xyz`, `op`, `line`, `moveIndex`, and `attemptedMoveIndex`. Optional `nearestFeature` and `nearestOp` name and ID pairs give display context based on recognized feature anchors and nearby cutting paths. Acceptance and move navigation use the individual findings. Counts reflect reported witnesses, including sampled locations from the stock comparison.

During path generation the swept verifier checks the tool assembly against authored fixture prisms and the evolving stock, including material left in the retained part. The final stock comparison checks the STEP target for gouging and leftover material. Collision findings can include `what` naming the cutter, shank, neck or holder, `with` naming the contact object, and `contactStatus` distinguishing confirmed violations from unresolved contact. This verification uses the stock envelope for tool contacts with the retained part.

The material review uses the final stock after scheduled cuts. It excludes authorized tabs, intentionally protected keep-out stock and hole locations, and offcuts outside a verified through-profile. A review's `residualCells` counts confirmed excess cells outside those allowances. The detail list retains a bounded sample of their locations.

Post accepts `split:"perSetup"` or `"single"`. Common options are `comments`, `lineNumbers`, and `arcs`. Plugin options are described by each post's `optionsSchema`. `files` entries include `name`, `lines`, and an immutable preview URL. Each section identifies its operation and inclusive physical line range in a file. The LinuxCNC setup header states the work offset, touch-off, stock dimensions, material, and coolant. With comments enabled, each operation section starts with its numbered display name and loaded cutter description. Checked setup comments also carry tool geometry and stickout, programmed RPM and feed, modeled chip load, and the stock allowance when verified facing, roughing and outside contour cover it. Checks report `pass`, `note`, `fail`, or `info`, including LinuxCNC interpretation and motion comparison against the plan. A blocked revision may return a preview. Export requires `export.eligible:true`; otherwise read `blockedReasons` and `limitations`. URL contents are immutable while retained. The server keeps the last eight post results per job.

The three setup sheet formats use the same [report model](report/README.md). Each request reads the current job revision together with its available verification and most recent post. Jobs without a current post still have a draft sheet, and the sheet identifies blockers. The printable HTML links to the text route.

## Plan timing

Set `CHIPWISE_CAM_TIMINGS=1` when starting the server to log STEP parsing, recognition, meshing, setup geometry, feed preparation, each operation, and the final stock comparison in milliseconds. The planner logs reused setups and replayed operations separately. An optimized build with `--features chipwise-cam/profile-planning` also logs CAM kernel spans for the executing planner thread. Use a fresh server process for each cold measurement. Measure from `POST /api/jobs` to `{type:"rev",state:"ready"}` for plan publication and to the `verify` event at 100% for verification completion.

## Engine status

The API saves the complete authoring payload. Active unsupported machining constraints appear in readiness with the affected field or operation.

| Field | Engine status |
| --- | --- |
| `material` | Native material profiles, source-tagged per-operation recalculation, and profile-specific coolant recommendations. Acetal selects dwell-free G81 drilling. Titanium defaults to the shortest planned stickout. |
| `coolant` | Automatic material- and machine-based selection, or explicit off, mist, flood or air. Effective mode affects feeds and the LinuxCNC program. |
| `machine.profileId` | Shared machine profile picker and native calculator/post limits. |
| `machine.powerKw/rpmMin/rpmMax/maxFeed` | Per-job limits used for cutting calculations, load readouts, readiness and posting. |
| `machine.rigidTap` | Selects LinuxCNC `G33.1` when enabled. The default uses LinuxCNC 2.9+ `G84` with a floating or tension-compression holder and feed equal to spindle RPM times thread pitch. |
| `machine.rapid/travelX/travelY/travelZ/toolSlots` | Machine profile values are available to the workbench. Per-job overrides remain saved pending native support. |
| `stock.mode:offset/box/explicit`, per-side extents | Native rectangular stock. Facing, roughing, outer-contour planning and stock verification use the updated bounds. |
| `stock.mode:cylinder/body` | Shape is saved; exact curved and arbitrary stock removal depends on the engine. |
| `wcs`, `origin` | Native work offset through G59.3, independent XY choices, stock/part Z origins and custom model coordinates. The post uses the planned setup frame. |
| `fixtures.items`, `items[].appliesTo` | Native physical boxes, scoped avoidance, and swept collision checks. Facing and roughing allow for the cutter, shank, and holder at reachable fixture heights. Fixture edits replan setups whose resolved workholding changed. |
| `fixtures.items[].corner/depth` | Native part-corner keep-outs. Protected hole centers are deferred individually so their groups can cut the remaining centers. |
| `fixtures.vise` | Native jaw geometry with default thickness, automatic clearance, and a lower bound on side cuts from grip depth. |
| `verify.problems`, `verify.problemGroups`, `verify/problems/{pid}/accept` | Native severity, grouped findings with individual locations, depth, and repair patches when available. Review notes can be accepted. Posted LinuxCNC motion is checked against the plan. |
| `tools.restrict/allowed` | Native restricted tool library, with stable library IDs or T-number aliases. |
| `tools.shortestStickout` | Calculates a shared stickout for each tool number. Hole operations account for scoped fixtures that the holder passes over. |
| `tools.maxStickout` | Saved pending native support. |
| `prefs.plasticFinish` | Applies a full-depth, springless contour finish when geometry and prior roughing permit it. Enabled by default for acetal. |
| `prefs.pocketRoughing`, `maxEngagementPct` | Native `adaptive`, `offset`, and `zigzag` strategies for pocket and 3D roughing. Max engagement caps radial engagement. |
| `prefs.finishAllowance`, `cutDirection`, `autoChamfer` | Allowance accepts a shared value or `{walls,floors}` in mm and defaults to 0.3 mm walls and 0.2 mm floors. Roughing leaves the allowance for subsequent finishing. Climb is the default finishing direction. Auto chamfer adds a deburr pass on reachable sharp edges. Modeled chamfers are detected independently. |
| Basic op edits, tool, feed, RPM, plunge, stepdown, stepover, peck, allowances | Bound to native operations where supported; invalid or incompatible values remain visible with blockers. |
| Finish Ra, pattern, pass angle, linking, 3D strategy and depth limit | Facing and flat finishes accept `parallel`, `zigzag`, and `offset` patterns with pass angle and one-way or zigzag linking. For a narrow flat ledge, Automatic can choose offset contours when the same finish region takes fewer entries and less feed time. Explicit pattern, angle, linking and cut direction take precedence. Selected flat faces bound the cutter footprint. 3D finishing supports `parallel`, `waterline`, and `scallop`, selected faces, and a setup-Z depth limit. Whole-slope parallel accepts ball, bullnose, and flat end mills. Mixed sculpted surfaces default to parallel through 45° and waterline from 45° to 90°. |
| Rectangular containment | Saved with a readiness blocker. Use selected faces to bound a finish to the corresponding geometry. |
| Outside profile, holding tabs and chamfer/deburr | Outside profiles target 0.2 mm of breakthrough below stock or report the remaining stock and a second setup. Tab height is measured above the stock bottom. Tabs can be placed evenly or at specified positions. Chamfer width and angle can be applied to selected edges or top-outer and hole-edge filters. |
| Hole cycles | Spot, drill, tap, counterbore, and helical bore as appropriate. The planner tries a compatible drill first and falls back to helical bore. Select a compatible smaller end mill to force helical bore. Drills with tip travel over 3×D default to full-retract pecks. Set a positive `peck` value to peck a shallower hole. The job reports modeled bore depth, tip travel, and full-diameter depth. Flat blind floors limit tip travel, and verified drill-point cones permit travel up to the modeled apex. |
| `simulation.tolerance` | Saved. The checked stock comparison currently uses its native tolerance. |
| `post.options.g28` | Blocked until the controller home position is modeled for the job. |

Parallel and Scallop check where the cutter actually contacts the selected faces. The complete part mesh protects neighboring surfaces throughout the move. Chipwise checks entry against remaining stock and the cutter’s ramp angle. When a short finishing pass has too little room to enter at that angle, the operation reports the location, remaining stock and required ramp length. A refused operation blocks export.
