# Chipwise CAM workbench

The local Rust server serves this workbench at `http://127.0.0.1:8737/`. The [workbench design](../design-v3/design-spec-v3.md) includes real screenshots, shop challenge routes and playback integration points. See the [local API contract](../API.md) for current routes and native field support.

## Section 8 integration assumptions

- The Rust server serves this directory and the API on the same origin. To serve the UI separately, set the `chipwise-api` meta tag in `index.html` to the Rust server’s base URL and enable CORS there. Endpoint routing and protocol adaptation live in [api.js](api.js).
- Job revisions are monotonic, including undo and redo. Writes on one client are serialized. Each edit sends its last displayed revision in `If-Match`. Successful edits return a snapshot or make it available on `GET /api/jobs/{id}`. The API rejects stale revisions with HTTP 409. The protocol sketches no idempotency key, so a lost response after a write is an ambiguous retry.
- SSE uses unnamed messages with the JSON `type` discriminator in §8. Background verification runs after each plan. A completed verification has the snapshot’s exact revision and `current: true`. Explicit Verify starts a fresh check and can return an empty 202 response. Cancel stops the browser’s import and event stream. Section 8 specifies no server-side cancellation endpoint.
- Verification progress uses the existing revision-tagged SSE events `{type:"verify", rev, pct}` or `{type:"phase", phase:"verifying", rev, pct}`. The native verifier currently sends 0 and 100. Intermediate percentages from the same events appear in the readiness line and on Simulate. At 100 the browser fetches the checked revision before enabling export.
- Libraries are arrays keyed by `id` with a display `name`. Materials can include `group` and `recommendedCoolant`; tools use `diameter`, `fluteLength` and `kind`; machine records supply profile defaults alongside `id` and `name`. Job settings PATCH deep-merges nested objects and replaces arrays, origin mode and explicit nulls. The full fixtures payload is replaced on PUT.
- Settings shown in the design but omitted from the settings sketch use `machine.{rapid,travelX,travelY,travelZ,toolSlots}`, `stock.{size,diameter,height}`, `stock.mode: "body"`, `stock.perSide.{minX,maxX,minY,maxY}`, `tools.maxStickout`, `simulation.tolerance` and optional fixture `name`. A keep-out with no height or Z range spans the part. Geometry and fixtures are expressed in the selected work coordinate frame.
- Mesh responses are self-contained GLB. Geometry IDs can be supplied through glTF extras as `faceId`, `edgeId`, `featureId`, or triangle-indexed `faceIds` and `edgeIds`. The deviation mesh carries its colours. Toolpaths request display op numbers and return stable op IDs. Each segment is six little-endian float32 values `x0,y0,z0,x1,y1,z1`; `kinds` and `lineMap` follow segment order. Problem move indexes are zero-based in flattened program order and G-code lines are one-based.
- Existing targets are edited by passing `targets` to the operation PATCH. Chamfer checkboxes combine edge filters as an array when both are checked. The operation-kind library at `/api/operation-kinds` advertises editable fields for IDs such as `flatFinish`, `rough3d`, `threadMill` and `chamfer`. Strategy parameters use camelCase keys and the same value/source objects as feed. Containment uses `{minX,maxX,minY,maxY}` and explicit tab positions are XY pairs in setup coordinates. A verification fix carries either `{op,params}` for an op edit or an add-operation body. [Operation inspector](operations.js)
- Posts supply extensions with a leading dot and optional JSON Schema `properties` for boolean, numeric, string and enum options. File URLs return the generated G-code as text. Multi-file sections may include `file` as a filename or zero-based file index. Sections without it belong to the first file. Posted URLs should identify immutable outputs. Post checks can be acknowledged locally. When `export.canPostAnyway` is true, the dialog resubmits the same post options with the server’s confirmation key. Download uses the confirmed response’s `export.eligible`. The verification findings remain open for review.
- `GET /file` returns an opaque job JSON payload. The browser saves it with STEP identity and post options in a small envelope. Reopen creates a job from the original STEP or sample, then sends exactly the saved server payload to `PUT /file`. No second STEP upload is needed when the original file is still in the open workbench. Machine profiles can be downloaded as JSON. The sketch has no endpoint for registering a profile or acknowledging a post check.
- Playback uses programmed feed and machine rapid times. The slider measures seconds of program time, and the step buttons move between programmed move boundaries. The live 2.5D heightfield shows cuts from either side of the display Z axis. Tool-change pose resets and setup changes have no programmed connecting trajectory. The server deviation mesh and problem results are used for final verification and export.

## Run locally

The UI has no build step. The repository Nix shell supplies Node. Playwright is a test dependency.

```sh
cd cam/web-next
npm ci
npx playwright install chromium
npm run mock
```

Open `http://127.0.0.1:8737/`, or set `PORT` to serve the mock on another port. Run the Chromium smoke from a second shell.

```sh
cd cam/web-next
npm run smoke
CHIPWISE_MOCK_EXTENDED=1 CHIPWISE_SCREENSHOTS=test-results npm run smoke
```

Set `CHIPWISE_WEB_URL` to use the Rust server or an alternative workbench URL. `CHROMIUM_PATH` accepts an installed Chromium binary. `CHROMIUM_SINGLE_PROCESS=1` is available for restricted macOS shells where Chromium cannot start its helper processes. `CHIPWISE_CHROMIUM_CDP` can connect to an existing Chromium endpoint.

The extended mock run covers the save/reopen flow, plugin options, geometry selection, invalid values, undo and redo, and verification notes in addition to the bracket → titanium → keep-out → simulation → LinuxCNC smoke.

Run `npm run perf` against the mock server to check frame pacing at 100× on its 15,000-move manifold program and tool continuity within a line and an arc. For the native manifold, set `CHIPWISE_WEB_URL` to a release server and `CHIPWISE_REAL_MANIFOLD=1`. The benchmark prints the WebGL renderer and frame intervals. Run `node --test tests/*.test.mjs` for the playback and problems unit tests.

[chipwise.css](chipwise.css) supplies base controls. [workbench.css](workbench.css) defines the frame, shared tokens and viewport chrome. Inspector, setup, simulation and post each load a scoped stylesheet. Three.js r160 and its GLTFLoader and BufferGeometryUtils are vendored under [vendor/](vendor/) with their MIT license.
