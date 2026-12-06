# Chipwise CAM workbench

The local Rust server serves this workbench at `http://127.0.0.1:8737/`. The [workbench design](../design-v3/design-spec-v3.md) includes real screenshots, shop challenge routes and playback integration points. See the [local API contract](../API.md) for current routes and native field support.

## Section 8 integration assumptions

- The Rust server serves this directory and the API on the same origin. To serve the UI separately, set the `chipwise-api` meta tag in `index.html` to the Rust server’s base URL and enable CORS there. Endpoint routing and protocol adaptation live in [api.js](api.js).
- Job revisions are monotonic, including undo and redo. Writes on one client are serialized. Each edit sends its last displayed revision in `If-Match`. Successful edits return a snapshot or make it available on `GET /api/jobs/{id}`. The API rejects stale revisions with HTTP 409. The protocol sketches no idempotency key, so a lost response after a write is an ambiguous retry.
- SSE uses unnamed messages with the JSON `type` discriminator in §8. Background verification runs when a plan contains toolpaths. A completed verification has the snapshot’s exact revision and `current: true`. Run verification requests a check at the current revision. The native server reuses a running or completed check and retries after failure. Cancel stops the browser’s import and event stream. Section 8 specifies no server-side cancellation endpoint.
- Verification progress uses revision-tagged SSE events `{type:"verify", rev, pct}`. At 100 the browser fetches the checked revision before enabling export. A snapshot with `programEmpty: true` supplies `programMessage` for Toolpaths, Readiness details and Post. Authoring and setup sheet access remain available.
- Libraries are arrays keyed by `id` with a display `name`. Materials can include `group` and `recommendedCoolant`; tools use `diameter`, `fluteLength` and `kind`; machine records supply profile defaults alongside `id` and `name`. Job settings PATCH deep-merges nested objects and replaces arrays, origin mode and explicit nulls. The full fixtures payload is replaced on PUT.
- Settings shown in the design but omitted from the settings sketch use `machine.{rapid,travelX,travelY,travelZ,toolSlots}`, `stock.{size,diameter,height}`, `stock.mode: "body"`, `stock.perSide.{minX,maxX,minY,maxY}`, `tools.maxStickout`, `simulation.tolerance` and optional fixture `name`. A keep-out with no height or Z range spans the part. Geometry and fixtures are expressed in the selected work coordinate frame.
- Mesh responses are self-contained GLB. Geometry IDs can be supplied through glTF extras as `faceId`, `edgeId`, `featureId`, or triangle-indexed `faceIds` and `edgeIds`. The deviation mesh carries its colours. Toolpaths request display op numbers and return stable op IDs. Each segment is six little-endian float32 values `x0,y0,z0,x1,y1,z1`; `kinds` and `lineMap` follow segment order. The server sends null `lineMap` entries because display paths carry no posted line numbers; the simulator provides line positions. Problem move indexes are zero-based in flattened program order and G-code lines are one-based.
- Existing targets are edited by passing `targets` to the operation PATCH. Chamfer checkboxes combine edge filters as an array when both are checked. The operation-kind library at `/api/operation-kinds` advertises editable fields for IDs such as `flatFinish`, `adaptive`, `threadMill` and `chamfer`. Strategy parameters use camelCase keys and the same value/source objects as feed. Containment uses `{minX,maxX,minY,maxY}` and explicit tab positions are XY pairs in setup coordinates. A verification fix carries either `{op,params}` for an op edit or an add-operation body. [Operation inspector](operations.js)
- Posts supply extensions with a leading dot and optional JSON Schema `properties` for boolean, numeric, string and enum options. File URLs return the generated G-code as text. Multi-file sections may include `file` as a filename or zero-based file index. Sections without it belong to the first file. Posted URLs should identify immutable outputs. Post checks can be acknowledged locally. When `export.canPostAnyway` is true, the dialog resubmits the same post options with `confirmPost:{key,text}` using the server’s confirmation key and the operator’s typed phrase. Download uses the confirmed response’s `export.eligible`. The verification findings remain open for review.
- `GET /file` returns an opaque job JSON payload. The browser saves it with STEP identity and post options in a small envelope. Reopen creates a job from the original STEP or sample, then sends exactly the saved server payload to `PUT /file`. No second STEP upload is needed when the original file is still in the open workbench. Machine profiles can be downloaded as JSON. The sketch has no endpoint for registering a profile or acknowledging a post check.
- Toolpaths loads joint-space segments for the selected setup, operation intervals and timed findings from `GET /api/jobs/{id}/sim`. Its part, stock box, fixtures, features and toolpaths share that setup's frame. Jumping to a finding or operation selects its setup. Job setup uses the first setup’s display frame. The tree selects the scope for playback and findings. Readiness details shows findings for the whole job and can rerun verification.
- Playback runs on the segment times in seconds and holds the preceding pose across gaps. On TCP segments, the XYZ values are the programmed tool tip in the part frame. Table rotaries move the part, stock and fixtures, while head rotaries tilt the tool. Joint-mode head motion uses the spindle gauge point and the configured pivots. In Part view the work origin and the tool are expressed in the fixed part frame.
- A worker fetches and parses the manifest, prepares the timeline, and decodes the removal-time, operation and final-class planes. The renderer uploads the planes to WebGL2 in slabs across animation frames. Playback uses a 192-voxel longest side, and pause uses 384. Display provides stock colouring, deviation tolerance, tool and trail controls. The cache retains stock by plan revision and keeps the high-resolution volume for the selected setup. When 3D textures are unavailable, playback shows the path and tool over the part.

## Diagnostic events

When the server enables the event log, the workbench batches plan state changes, visible operation refusals, seek outcomes and load or render failures by job revision. It reports one stuck-pending event after 15 seconds of continuous pending work, planning or verification. Seeks record setup-clock seconds and a zero-based move index. A successful draw completes the seek, a newer seek can supersede it, and an outstanding seek expires after 3 seconds. Live Lab sessions use the same seek events with their active replay clock. See the [local API contract](../API.md) for log configuration and schema.

## Run locally

The UI has no build step. The repository Nix shell supplies Node. Playwright is a test dependency.

```sh
cd cam/web-next
npm ci
npx playwright install chromium
npm run smoke
```

From the repository root, run `node cam/web-next/tests/smoke.mjs`. Smoke starts a loopback fixture stub automatically and saves the 3-axis and rotary views at the start, midpoint and end under `cam/web-next/tests/screens/`. Run `npm run mock` from this directory to inspect the stub manually at `http://127.0.0.1:8737/`. Set `PORT` to use another port.

```sh
cd cam/web-next
CHIPWISE_MOCK_EXTENDED=1 CHIPWISE_SCREENSHOTS=test-results npm run smoke
```

Set `CHIPWISE_WEB_URL` to use a Rust server implementing the simulation API. `CHROMIUM_PATH` accepts an installed Chromium binary. `CHROMIUM_SINGLE_PROCESS=1` is available for restricted macOS shells where Chromium cannot start its helper processes. `CHIPWISE_CHROMIUM_CDP` can connect to an existing Chromium endpoint.

The extended mock run covers the save/reopen flow, plugin options, geometry selection, invalid values, undo and redo, and verification notes in addition to the bracket → titanium → keep-out → simulation → LinuxCNC smoke.

Run `npm run perf` for the fixture playback check. It measures frame gaps and tool displacements from the first Play through the coarse upload and the cached Pause and Play transitions, then records three seconds of resumed playback. On hardware both dense fixture runs, 25× and 500×, start with cold coarse volumes. Chromium defaults to Metal on macOS. Set `CHIPWISE_PLAYBACK_GPU=0` to exercise the software renderer. It checks a cold upload at 25× and a cached start at 500×, with a 250 ms gap limit and the same motion bound. Run `node --test tests/*.test.mjs` for the workbench unit tests.

[chipwise.css](chipwise.css) supplies base controls. [workbench.css](workbench.css) defines the frame, shared tokens and viewport chrome. Inspector, setup, simulation and post each load a scoped stylesheet. Three.js r160 and its GLTFLoader and BufferGeometryUtils are vendored under [vendor/](vendor/) with their MIT license.

<!-- WP-07 Lab -->
The [Lab](lab/README.md) opens oracle cases, toolpath playback and gate evidence from the workbench or a static export.
