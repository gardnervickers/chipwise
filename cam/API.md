# Chipwise CAM local API

Start the workbench with `chipwise-cam serve --host 127.0.0.1 --port 8737`. The browser UI at `/` and the JSON API use the same loopback origin. Lengths are millimetres, angles are degrees, feeds are mm/min, and cycle times are seconds.

A job identifies one editable document. Two jobs created from the same STEP have independent revisions, settings, and history. The server reuses STEP recognition and its mesh by SHA-256. The planner reuses unchanged setup results. During an operation edit it replays and checks the unchanged operation prefix, then plans the affected operation and the stock-dependent suffix. Setup-wide inputs such as stock, the work frame and fixture geometry invalidate the affected setup. Display-only edits can reuse the current plan. The final comparison of the machined stock with the part mesh runs after the plan is published.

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

A snapshot has `jobId`, `rev`, `file:{name,sha256,size,bounds,featureCount}`, `settings`, `fixtures`, `setups`, and `readiness:{state,blockers,notes}`. The feature count covers recognized machining features. The features endpoint also includes faces and edges for geometry selection. Each setup has `id,name,side,time,ops`. Operations have stable `id`, display number `n`, `kind,name,enabled,edited,status,reason,toolId,toolDescription,toolNumber,time,targets,params,readouts`. Generated operations supply their recognized features or faces in `targets` where available. Use `toolDescription` and `toolNumber` for display. Keep `toolId` and operation IDs for editing and targeting. User-facing diagnostics use operation names and tool descriptions. Status values include `planning`, `generated`, `uncertain`, `refused`, `blocked`, and `noTool`. Each parameter appears as `{value,source,calc,valid,unit,message,suggested}`, with optional values where available. Sources are `calc`, `override`, `job`, and `auto`. Display parameters use whole rpm and mm/min, hundredths of a millimetre for lengths, and tenths of a percent. Calculations and saved edits retain full precision. Readouts include chip load, surface speed, material removal rate, and power when the calculator supplies them. Operation time estimates use the planned distances and programmed rates. Controller acceleration, spindle startup, and operator work are outside the estimate.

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
| `DELETE /ops/{opId}` | | `job` |
| `POST /ops/{opId}/duplicate` | Optional empty object | `op,job` |
| `POST /ops/reorder` | `{setup,order:[opIds]}` | `job` |
| `POST /suggest` | `{setup,keepEdited:true}` | `diff:{added,removed,changed},job` |
| `POST /setups` | `{side:"bottom",fixture:"vise"}` | `setup,job` |
| `POST /api/undo`, `POST /api/redo` | `{jobId}` | `label,job` |
| `GET /file` | | Opaque workbench job JSON |
| `PUT /file` | The JSON returned by `GET /file` for the same STEP fingerprint. | `job` |

Targets can include `faces`, `edges`, `features`, and a `filter` of `allTopFaces`, `allHoleEdges`, or `allOuterTopEdges`. Pass raw values or `{value,source}` in `params`. For example, `{"params":{"feed":2400},"reset":["plunge"]}` replaces the feed and resets plunge on that operation. The server retains failed edits so clients can display the original value and its validation result.

Fixtures are in the first setup's work frame. Use `{id,kind,center:[x,y],size:[sx,sy],height,appliesTo:"all"}` for an above-stock clamp, or use `zMin,zMax` for explicit Z bounds. A keep-out without a height spans the part. The accepted fixture kinds are `clamp`, `keepout`, and `box`. `vise` carries `{gripDepth,jawWidth,axis}`.

The workbench JSON carries the native `engine` job, workbench settings, fixture definitions and operation edits. Keep the original STEP to reopen the file. `--workspace DIR` additionally persists the authoring revision and draft in `<uuid>.job.json` and the STEP in `<sha256>.step`. An existing job ID can be opened after a restart. Plans and checks are regenerated. History and posted file URLs are scoped to the running server.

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

Verify problems include `id,kind,severity,op,line,moveIndex,xyz,what,with,depth,accepted` when available. Kinds are `collision`, `gouge`, `left`, and `limit`. Move indexes are zero-based and program lines are one-based. Accept records review of a specific note. Errors require a new checked plan. The deviation mesh shows sampled stock heights and is a visualization of the comparison input.

`problemGroups` collects matching findings in one setup under `{id,setup,kind,severity,text,count,locations}`. Location records carry `problem` (the individual finding ID), `xyz`, and optional `nearestFeature` and `nearestOp` name and ID pairs. These are display associations from recognized feature anchors and nearby cutting paths. They do not assign responsibility for material left. Acceptance and move navigation still use the individual findings. Counts reflect reported witnesses, including sampled locations from the stock comparison.

During path generation the swept verifier checks the tool assembly against authored fixture prisms and the evolving stock, including material left in the retained part. The final stock comparison checks the STEP target for gouging and leftover material. Collision findings can include `what` naming the cutter, shank, neck or holder, `with` naming the contact object, and `contactStatus` distinguishing confirmed violations from unresolved contact. This verification uses the stock envelope for tool contacts with the retained part.

Post accepts `split:"perSetup"` or `"single"`. Common options are `comments`, `lineNumbers`, and `arcs`. Plugin options are described by each post's `optionsSchema`. `files` entries include `name`, `lines`, and an immutable preview URL. Each section identifies its operation and inclusive physical line range in a file. The LinuxCNC setup header states the work offset, touch-off, stock dimensions, material, and coolant. With comments enabled, each operation section starts with its numbered display name and loaded cutter description. Checks report `pass`, `note`, `fail`, or `info`, including LinuxCNC interpretation and motion comparison against the plan. A blocked revision may return a preview. Export requires `export.eligible:true`; otherwise read `blockedReasons` and `limitations`. URL contents are immutable while retained. The server keeps the last eight post results per job.

The three setup sheet formats use the same [report model](report/README.md). Each request reads the current job revision together with its available verification and most recent post. Jobs without a current post still have a draft sheet, and the sheet identifies blockers. The printable HTML links to the text route.

## Plan timing

Set `CHIPWISE_CAM_TIMINGS=1` when starting the server to log STEP parsing, recognition, meshing, setup geometry, feed preparation, each operation, and the final stock comparison in milliseconds. The planner logs reused setups and replayed operations separately. An optimized build with `--features chipwise-cam/profile-planning` also logs CAM kernel spans for the executing planner thread. Use a fresh server process for each cold measurement. Measure from `POST /api/jobs` to `{type:"rev",state:"ready"}` for plan publication and to the `verify` event at 100% for verification completion.

## Field support at the phase-one engine checkpoint

The API saves the complete authoring payload. Active unsupported machining constraints appear in readiness with the affected field or operation. This table reflects the engine at the E4 base; sibling tracks can extend the native projection as they land.

| Field | Engine status |
| --- | --- |
| `material` | Native material profiles and per-operation recalculation. The material picker recommends flood for titanium. Acetal selects its material data. |
| `coolant` | Job-wide off, mist, flood or air. Air posts through M7 on the built-in LinuxCNC profile. |
| `machine.profileId` | Native profile picker and calculator/post limits. |
| `machine.powerKw/rpmMin/rpmMax/maxFeed/rapid/travelX/travelY/travelZ/toolSlots/rigidTap` | Saved in the workbench job; custom profile and capability enforcement depends on E3. |
| `stock.mode:offset/box`, per-side extents | Native rectangular stock. Facing and stock verification operate on the updated bounds. |
| `stock.mode:cylinder/body` | Shape is saved; exact curved and arbitrary stock removal depends on the engine. |
| `wcs`, corners/center origin | Native work offset and supported origin combinations. Independent mixed-axis selection, custom coordinates, and mixed stock/part origins need the E3 origin fields. |
| `fixtures.items` | Global physical boxes and toolpath avoidance, with fixture findings based on swept geometry. |
| `fixtures.items[].appliesTo`, `vise` | Saved scope and vise settings. Per-operation scope and full vise-depth machining behavior depend on E1. |
| `tools.restrict/allowed` | Native restricted tool library, with stable library IDs or T-number aliases. |
| `tools.shortestStickout/maxStickout` | Saved. Native tool geometry and reach checks still apply. Per-op stickout optimization and max-stickout policy depend on E3. |
| `prefs.pocketRoughing`, `maxEngagementPct`, `finishAllowance`, `cutDirection`, `autoChamfer`, `plasticFinish` | Saved. Native allowances and roughing strategy edits are usable where the selected operation implements them. Job-wide propagation and geometry strategies depend on E2/E3. |
| Basic op edits, tool, feed, RPM, plunge, stepdown, stepover, peck, allowances | Bound to native operations where supported; invalid or incompatible values remain visible with blockers. |
| Targets, finish Ra/pattern, chamfer width, containment, tabs, and extra operation kinds | Saved. Compatible geometry templates can be duplicated and restricted by recognized features. Broader authoring and strategy parameters depend on E2. |
| `simulation.tolerance` | Saved. The checked stock comparison currently uses its native tolerance. |
| `post.options.g28` | Blocked until the controller home position is modeled for the job. |
