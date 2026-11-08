# Chipwise browser workspace

Entry point: `index.html` → `src/boot.js` → `src/main.js`. Browser-native ES modules; three.js
0.184.0 comes from cdn.jsdelivr.net through the import map.

The page expects the integrated site layout:

| Path | From |
| --- | --- |
| `project/` | packages/project (canonical document, ProjectStore, detector adapter) |
| `compute/` | packages/browser-compute (client, worker, export gate) |
| `step2cam/`, `specify/`, `build-info.json` | the WASM engine build (`compute_artifacts: true`) |
| `tools.json` | the example LinuxCNC machine and tool library |
| `plate.step`, `plate.analysis.json`, `plate.mesh.json` | tests/fixtures |
| `samples/vise-plate.json` | tests/fixtures/browser-cam (the only fixture/vise source) |

Preview this worktree (engine files taken from a site the integration build produced):

```
nix develop -c node apps/web/tests/assemble-site.mjs <checkout> /tmp/chipwise-web-site <built site>
nix develop -c python3 -m http.server -d /tmp/chipwise-web-site 8791
```

## Real engine (default)

`src/real/session.js` opens the canonical plate/vise the way
`packages/browser-compute/project-browser-proof.js` does: it checks the STEP bytes against the
sample's sha256, detects with the real worker, and builds the project with
`createDetectedProject` (the sample's vise adopted once). Then:

- Tool correction: the operation inspector's tool select is one user-origin
  `setOverride(op, "toolId", id)` transaction; ↺ Auto resets it.
- Generate: `beginGeneration` → `resolveDetectedPlan(store.document, bindings, stamp)` →
  `client.compute(...)` → `acceptGeneration(response, { status: "success", result })`. The
  client is invalidated only when the document object changes (edit, undo, redo, reopen), which
  cancels a running request. The store's gate rejects stale successes and failures.
- Verification: each engine check is shown with its own value and scope (vise clearance,
  readbacks, remaining material `not_configured`, whole-program intent, controller execution).
  There is no combined "verified" state.
- Posted paths: on accept, `buildAcceptedToolpathGeometry(result)` decodes the accepted posted NC
  once (model mm, the result's own plan frame); `ui/accepted-toolpaths.js` draws it in an
  untransformed group. Rapid (G0) and Feed (G1/G2/G3) toggles change visibility only; cut/link
  intent is not available. Selecting an operation highlights its attributed range. Any edit,
  undo, reopen or new run clears the paths until a current result is accepted.
- Export: one "Download checked run (.zip)" button saves the bytes of
  `getCurrentLinuxCNCExportBundle(store)` (stored `setup-N.ngc` + `report.json` of one accepted
  generation). Any edit, undo or reopen disables it until you generate again.
- Vise clearance shown is only the engine's fixture verification, per program and its own
  setup; an incomplete job's programs are reported as an emitted prefix, never job-wide clear.
- Save/Reopen keep the project JSON only, never generated output. Reopen uses `store.reopen` in
  the same store, so ids, the tool override and the vise survive and the result becomes stale.

If the engine cannot start, the page says why. It does not fall back to the demo.

## Demo shell (`?demo`)

This is the fixture-backed shell. It runs demo rules (`checks.js`) and draws illustrative
sketches (`preview.js`). Demo checks keep their own revision binding and never use the store's
generation gate. Coverage reads "assigned", not finished. A suggestion applies only while its
check is current, and only once.

## Checks

```
nix develop -c env CHIPWISE_PROJECT_DIR=<checkout>/packages/project node --test apps/web/tests/core.test.mjs apps/web/tests/real-session.test.mjs
nix develop -c node apps/web/tests/real-engine-node.mjs <assembled site with engine>
```

`real-session.test.mjs` drives the real compute client with a scripted worker
(`fake-worker.mjs`). `real-engine-node.mjs` runs the same session and Workspace headlessly in
Node, using the real worker runtime and WASM. Neither one exercises a browser.
