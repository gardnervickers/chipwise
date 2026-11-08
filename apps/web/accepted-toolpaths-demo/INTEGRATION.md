# Accepted toolpath layer: owner integration notes

The API is in [API.md](API.md). These notes give the owner's insertion points in the frozen context
(`/private/tmp/chipwise-ui-path-layer-context-20261106`, hashes in its `manifest.json`). They are
suggestions: every edit to an existing file belongs to the owner.

## 1. Create the layer once: `ui/viewport.js` constructor

Add a `toolpaths` group next to the others (lines 40–44) and create the layer after it:

```js
import { createAcceptedToolpathLayer } from "./accepted-toolpaths.js";
// lines 41–44: add "toolpaths" to ["stock", "fixtures", "regions", "previews", "draw", "wcs"]
this.toolpaths = createAcceptedToolpathLayer({ THREE, group: this.groups.toolpaths, onChange: () => this.requestRender() });
```

- **No transform on the group.** Leave the group at the scene root with no position, rotation or
  scale. The part mesh (`_buildPart`, line 60) is already in model millimetres, and so is the
  decoded path. `install` declines a group whose world matrix is not the identity.
- **Never use `toModel` or the current setup frame on paths.** The decoder captured the accepted
  setup frame once. Re-applying the edited document's frame would be the forbidden second transform.

## 2. Decode once per accepted generation: the session or workspace

`RealSession.generate()` sets `this.last` after the store accepts (`real/session.js:155`). Decode
there, once per `stamp.generationId`, and keep the outcome:

```js
import { buildAcceptedToolpathGeometry } from "../../compute/toolpath-geometry.js";
try { this.pathGeometry = { generationId: stamp.generationId, geometry: buildAcceptedToolpathGeometry(response.result) }; }
catch (error) { this.pathGeometry = { generationId: stamp.generationId, error: { code: error.code, message: error.message } }; }
```

- **Which decoder function to call:** `buildCurrentToolpathGeometry(store)` calls
  `getCurrentLinuxCNCPrograms` first, which presumably refuses results that are not
  export-eligible. A blocked or ineligible result's diagnostic prefix therefore needs
  `buildAcceptedToolpathGeometry(store.generated.outcome.result)`. In that case the geometry
  carries `diagnosticOnly: true`.
- **Never re-decode from `store.document`.**
- **A decode error is not a path.** Show the error's message and draw nothing.

## 3. Install and clear on generation identity: `Viewport.update` (line 121)

```js
const current = this.ws.real?.current;                   // null as soon as the document changes
const id = current?.stamp.generationId ?? null;
if (id !== this._pathGeneration) {
  this._pathGeneration = id;
  const captured = this.ws.real?.pathGeometry;
  if (id && captured?.generationId === id && captured.geometry) {
    const r = this.toolpaths.install(captured.geometry);
    if (!r.ok) this.ws.notify("error", `Paths not shown: ${r.reasons[0]}`);
  } else this.toolpaths.clear();                          // edit, undo, redo, reopen, failure: nothing drawn
}
```

- **Default when the document changes:** `clear()`. The store drops `generated` on any document
  change (`session.js:94–105` and the `status` getter at line 182).
- **Optional stale display:** keep the installed layer and call `markStale()` instead of `clear()`
  while `session.status === "stale"`. The layer greys the lines and keeps the captured stamp. Only a
  new `install` can show a non-stale path. Do not export or check from it.
- **Display filters:** map them onto `setDisplay({ visible, rapids, feeds, opacity })` from
  `ws.view.display` in the same `update`. That is cheap and rebuilds nothing.

## 4. Picking and tooltip: `_pick` (line 401) and `_move` (line 437)

```js
this.raycaster.params.Line.threshold = 4 * (2 * H / this.camera.zoom) / this.host.clientHeight; // ~4 px in mm
const pathHit = this.raycaster.intersectObjects(this.toolpaths.pickTargets(), false)[0];
const meta = pathHit && this.toolpaths.resolveHit(pathHit);
// tooltip: `${meta.label} · NC line ${meta.ncLine} · ${meta.operationId ?? "operation not attributed"}`
```

- **Selections from a hit:** a motion selection can use `{ kind: "motion", stamp, motionId,
  ncLine }`. Do not select an operation when `meta.operationId` is `null`.
- **Pick priority** against the part and fixtures is the owner's decision.

## 5. Framing, legend and layers rows

- **Framing:** `_sceneBox` (line 486) can union `this.toolpaths.info?.bounds` while the layer is
  shown.
- **Legend:** show `this.toolpaths.describe()` (title, status, lines) through `renderRealLegend`.
  It always includes the generation status and export eligibility, and says "Diagnostic only" or
  "Stale" when either applies.
- **Layers panel rows** (`layers-panel.js` view model): for real paths, offer **Rapid (G0)** and
  **Feed (G1/G2/G3)**. Show cut, link and plunge as `not_configured` with the reason "source move
  kinds not available from posted NC". Do not offer them as filters.

## Limits that remain open

- **Browser:** nothing has been drawn in a browser. Colours, dash spacing, the highlight drawing on
  top, picking threshold and z-fighting against the part were not looked at.
- **Performance:** only the code structure suggests filters, reveal and highlight are cheap. There
  is at most four objects, and none of those calls rebuilds a buffer. Install is one O(n) copy.
  Frame rate at 100,000 to 250,000 segments has not been measured.
- **Test double:** the tests use a labelled stand-in for THREE, not three.js. Against real
  three.js, the shared highlight position attribute, `lineDistance` dashes and raycast `index`
  values are taken from three.js behaviour and still need checking in the integrated viewport.
- **Highlight:** it is clipped to the reveal range, so it never shows segments the timeline has not
  reached. `setHighlight` returning `true` means the selection exists, not that it is drawn yet. An
  operation whose segments are not contiguous cannot be highlighted.
- **Not in this module:** tool, holder, stock, timing, events, checks and playback UI.
