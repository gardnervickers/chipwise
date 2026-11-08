# Accepted toolpath layer: API

Module: `apps/web/src/ui/accepted-toolpaths.js`. It draws the geometry returned by
`buildAcceptedToolpathGeometry` (packages/browser-compute/toolpath-geometry.js) into a THREE `Group`
that the viewport already owns.

- **Nothing created beyond the path objects:** no renderer, scene, camera or store.
- **No reading or recomputing:** it never reads the project, store or compute, never decodes NC,
  and never recomputes paths from an edited document.
- **Imports:** none. The caller passes in the THREE namespace.

The decoder output is already in model millimetres. The layer copies the coordinates exactly and
applies no transform of its own. It also refuses a group whose world matrix is not the identity, so
no second transform can slip in.

## What the layer shows, and what it does not

- **Rapid vs feed:** posted `G0` moves are drawn as rapids. Posted `G1`, `G2` and `G3` moves are
  drawn as feed moves. A feed move says nothing about cut, link or plunge intent
  (`sourceMoveKindsAvailable: false`), so the layer never labels one that way.
- **Independent segments:** each segment pair is drawn on its own. The layer never joins segments
  into a polyline and never adds a connecting segment. Where an initial or tool-change start pose
  is missing from the NC (`omissions`), the gap stays.
- **Operation attribution:** `operationIndices` entries equal to `0xffffffff` stay unknown. Hits
  and highlights report an operation only when the program's `operationAttribution` is
  `explicit-source-ranges-one-block-per-motion`.
- **Diagnostic-only results:** a geometry with `diagnosticOnly: true` is displayed, and
  `generationStatus`, `exportEligible` and `diagnosticOnly` are exposed for the owner's labels.
  Displaying it does not mean export is allowed or that a check passed.
- **Not drawn:** tool, holder, remaining stock, events, checks, timing or feed estimates.
- **No extra claims:** "accepted" means only what the store's generation gate accepted. It is not
  a signature, and it is not a safety or physical-validation claim.

## API

```js
import { createAcceptedToolpathLayer, validateAcceptedToolpathGeometry,
  MOVE_CODES, MOVE_LABELS, UNKNOWN_INDEX } from "./accepted-toolpaths.js";

const layer = createAcceptedToolpathLayer({ THREE, group, onChange, style });
```

| Argument | Meaning |
|---|---|
| `THREE` | The three.js namespace. Used: `BufferGeometry`, `BufferAttribute`, `LineSegments`, `LineBasicMaterial`, `LineDashedMaterial`. |
| `group` | The caller's `Group`, with an identity world matrix. The layer adds and removes only its own children. |
| `onChange()` | Optional. Called after any visible change, e.g. `() => viewport.requestRender()`. |
| `style` | Optional colour overrides: `{ feed, rapid, highlight, stale }` (hex numbers). |

| Method | Returns | Notes |
|---|---|---|
| `install(geometry)` | `{ ok: true, info }` or `{ ok: false, reasons }` | Checks everything first, then replaces the previous geometry in one step. A declined install leaves the layer **empty**: it never keeps the previous geometry or a partial new one. The caller's buffers and tables are never changed. The layer copies what it needs, so later changes to the caller's objects cannot alter what is displayed. |
| `setDisplay({ visible, rapids, feeds, opacity })` | the display state | Changes visibility and material settings only. No buffer is rebuilt. |
| `markStale()` | `true` if a layer was installed | One way: greys out the lines and lowers their opacity, and `info.stale` becomes `true`. The stamp and provenance are unchanged. Only a new `install` can show a non-stale path again. |
| `setReveal(count \| null)` | the number of segments shown | Shows the first `count` segments in posted order; `null` shows all. The limit applies to all path geometry the layer draws, highlights included. Cheap: it only changes draw ranges. |
| `setHighlight(null \| { motionId } \| { operationId })` | `true` if the target has a highlightable range | Selects a motion or operation to draw on top. The return value says the range exists, not that it is drawn now: only the part inside the current reveal is drawn, so a selection entirely after the reveal draws nothing until the reveal reaches it. `false` for an unknown motion, a motion with no segments, or an operation whose attribution is unknown or whose segments are not contiguous. The base lines are dimmed only while some highlighted segment is actually drawn. |
| `pickTargets()` | `Object3D[]` | The visible layer objects, for `raycaster.intersectObjects(targets, false)`. |
| `resolveHit(hit)` | frozen metadata or `null` | `null` for objects not owned by the layer, hidden classes and segments outside the reveal range. |
| `info` | frozen summary or `null` | Copied provenance: `basis`, `coordinateSpace`, `stamp`, `source`, `generationStatus`, `exportEligible`, `diagnosticOnly`, `stale`, `frames`, `programs`, `omissions`, `limitations`, error bounds, `bounds` and `counts`. |
| `describe()` | `{ title, status, lines }` or `null` | Factual legend text built from `info`. |
| `clear()` | — | Removes and disposes only the layer's own objects. |
| `dispose()` | — | `clear()`, after which `install` is declined. Safe to call more than once. |

### What `resolveHit` returns

```js
{ kind: "posted-motion", stamp, segmentIndex, moveCode, move,   // move: "rapid" | "feed"
  label,                                                         // e.g. "Posted G0 rapid"
  motionId, ncLine, setupId, programIndex, postedMotionIndex, toolId,
  operationId,          // string, or null when attribution is unknown
  sourceMotionId,       // string, or null
  attribution,          // the program's operationAttribution
  stale, diagnosticOnly }
```

### What `install` declines

- **Basis and space:** `basis` other than `accepted-restricted-linuxcnc-nc`, or `coordinateSpace`
  other than `model-mm`.
- **Missing context:** no stamp or source, or no programs (a witness without a program is not a
  path).
- **Typed arrays:** wrong typed-array types or lengths; `positions.length` not a multiple of 6; any
  coordinate that is not finite; more than 250,000 segments.
- **Bounds:** coordinates outside `bounds`, or `bounds` that do not match whether there are
  segments.
- **Move codes:** any code outside 0–3.
- **Tables:** motion and program ranges that disagree with the per-segment indices or codes, and
  tool indices or ids that disagree.
- **Attribution:** a known operation index in a program without explicit attribution, an
  operation id mismatch, or an `operationAttribution` value it does not recognise.
- **Flags:** `diagnosticOnly` inconsistent with `generationStatus` and `exportEligible`, and
  `sourceMoveKindsAvailable` other than `false` (the layer cannot label source move kinds).

`validateAcceptedToolpathGeometry(geometry)` runs the same checks without creating anything.
