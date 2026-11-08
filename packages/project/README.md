# Editable project contract

`index.js` is a browser ESM module with no runtime dependencies. The matching
`chipwise-project` Rust crate reads the same JSON. A project is single-writer
editable intent; asynchronous extraction, job generation, verification, meshes,
and NC output are separate derived outcomes.

```js
import { ProjectStore, createProject, setOverride, resolvedPlan } from "./project/index.js";

const store = new ProjectStore(createProject({
  source: { filename: "part.step", contentHash: "sha256:…", selectedPart: "0" },
}));
store.transact("Change the selected strategy", draft => {
  setOverride(draft.operations[0], "strategy", "pocket");
});
const stamp = store.beginGeneration();
const plan = resolvedPlan(store.document);
// Send {project: store.document, plan} to compute with the same stamp.
// store.acceptGeneration(stamp, {status: "success", result}) accepts only
// the active request. A failure uses the identical gate.
const savedJson = store.save();
```

The edit example assumes operations have already been adopted or authored.
`createFeature`, `createRegion`, `createSetup`, and `createOperation` create
durable entities for a transaction draft. `reconcileDetection(draft, candidates)`
adopts extraction/planner candidates. Each candidate supplies a stable `sourceKey`,
an optional transient `id`, and `automatic` parameter values. Relationships may
refer to those transient IDs or stable keys during the same adoption; the model
maps them to durable project IDs. Positional upstream operation IDs are never
used as durable project identity.

The first detector handoff is provided by `detector-adapter.js`:

```js
import { createDetectedProject, resolveDetectedPlan, libraryFromProject }
  from "./project/detector-adapter.js";

const { store, bindings } = createDetectedProject({
  source, analysis: detected.analysis, plan: detected.plan, library, sample,
});
store.transact("Select the facing tool", draft => {
  const facing = draft.operations.find(op => op.values.kind?.auto === "facing");
  setOverride(facing, "toolId", "em6");
});
const stamp = store.beginGeneration();
const plan = resolveDetectedPlan(store.document, bindings, stamp);
const response = await client.compute({ stamp, project: store.document, plan,
  analysis: detected.analysis, mesh: detected.mesh,
  library: libraryFromProject(store.document) });
store.acceptGeneration(response, { status: "success", result: response.result });
```

Source hashes and selected parts must match the detector's explicit binding.
The canonical sample's setup metadata must match the current extraction frame;
the same supplied fixture descriptors are adopted for rendering and checking.
Machine, tool and job options are copied into project snapshots. The unsaved
`bindings` hold only current detector geometry and reporting metadata.
`resolveDetectedPlan` checks source, part, operation identity and setup frame before
binding roughing mesh fields to the current input stamp. Reopened intent can reuse
those source-matching bindings within the session. A deliberate re-detection uses
`adoptDetectedPlan(store, {analysis, plan, sample, inputStamp})`; the stamp must match
the current project and the compute client's async gate must have accepted it.
An authoring plan returned by generation cannot be re-adopted as detector authority.

The document contains schema version, project ID and revision, original source
content hash and selected part, millimeter model frame, frozen profile/tool/material
snapshots, and ordered feature, region, setup and operation arrays. Each entity
has `values[field]` with independent `auto`, `tool`, and `user` layers. Presence
of `null` is an explicit value. Precedence is user, tool, auto;
`resetOverride(entity, field)` removes tool and user values. Relations, fixture
solids, enablement, setup frames, manual geometry and array order are explicit
intent and survive detector regeneration. Many operations may reference the same
feature, and each operation may reference several features and regions.

Geometry references retain their original source hash, part, keys and optional
signature. `resolution` separately records the currently matched source/part/keys
or an explicit missing/ambiguous state. Selected source geometry is rebound only
when unique. Authored manual geometry has a `definition` and does not require a
matching detector feature. A supported manual polygon is
`{kind:"polygon", units:"mm", space:"setup", setupId, outer:[[x,y],…], holes:[]}`.
Dangling and ambiguous intent can be saved and edited; enabled operations with
unresolved targets cannot be resolved for generation.

`ProjectStore.transact` is synchronous and atomic. Invalid edits leave the
document and history intact. Undo/redo restore intent with increasing revisions;
they invalidate old outcomes even if the semantic fingerprint returns to an
earlier value. `reopen(json)` parses before replacing the current document, clears
history, advances the revision and invalidates requests. Opening a new store has
a fresh generation nonce. Save/reopen supports explicit v0-to-v1 migration
(`source.hash` became `source.contentHash`) and refuses unknown schema versions
and generated upstream plans.

Every compute stamp includes request ID, session generation nonce, project ID,
revision, source hash and semantic fingerprint. The fingerprint includes source
part, all overrides and snapshots, operation order, geometry references and fixture
solids; project identity and revision are carried separately. The shared Rust/JS
algorithm sorts keys as UTF-16, represents numbers by normalized IEEE-754 bits,
and uses FNV-1a 64-bit. It is an invalidation checksum, not a security hash. Source
content hashes must be computed from the original STEP bytes independently.

`resolvedPlan` preserves the upstream plan format and required setup metadata
from origin-resolved values. Durable `featureIds` remain separate from legacy
`features` geometry keys. Full manual definitions accompany selected regions.
Editable `setup.frame` is the work-coordinate basis expressed in model coordinates:
origin is `origin_model`; its axes are the rows of the model-to-work `rotation`.
`frameFromPlannerSetup` initializes this correctly. Runtime generation must refuse
unsupported edited frames or target corrections rather than ignore them.

The bounded manual hole mapper accepts a setup-local
`{kind:"hole",units:"mm",space:"setup",setupId,center:[x,y],diameter,top_z,bottom_z,bottom}`
definition, with an explicit numeric `exit_clear_mm` for through holes. This is a
user-declared bound, independently checked against supplied fixture solids; it is
not described as an extraction measurement. Unknown/null clearance is refused for
manual or moved through holes. Changes to center, diameter, Z bounds, or through
semantics invalidate old detected exit evidence; operation-scoped changes require
an explicit user/tool clearance override. Grouped holes need consistent dimensions
and complete center association. Other selected source faces require fresh geometry
resolution rather than reuse of old operation coordinates.

Fresh derived roughing geometry can be supplied without persisting it:

```js
const stamp = store.beginGeneration();
const plan = resolvedPlan(store.document, {
  inputStamp: stamp,
  operationInputs: { [operationId]: { positions, indices, surface_error_mm } },
  planMetadata: { warnings, skipped, covered_by_roughing },
});
```

Derived overrides require a stamp matching the current source, selected part,
project, revision and fingerprint. Only `positions`, `indices`, and
`surface_error_mm` may be supplied per operation. Generated parameters cannot
replace user depth, strategy or tool choices. Generated meshes, toolpaths,
verification summaries and NC text are forbidden in the authoritative document.

Each setup has `fixtures`: durable IDs, names, roles and modeled solids. The
initial solid is `{shape:{kind:"box",size:[x,y,z]},frame}`, with positive full
extents and a centered pose in setup/work coordinates in millimeters. Fixtures
participate in fingerprints, undo/redo and persistence and are forwarded intact
to the planner. The initial exact prism checker supports XY rotation and Z-parallel
fixture axes; tilted fixtures remain editable but generation is explicitly blocked.
No fixture supplied means no fixture check was established. Model readiness alone
does not establish collision clearance.

The browser's illustrative sample scene is owned by
`tests/fixtures/browser-cam/vise-plate.json`; its `setup.fixtures` is the single
source for rendering and collision input. `fixturesForSetup` in `sample-vise.js`
validates and copies supplied solids without generating another scene.
`example-project.json` is a separate frozen **unsafe high-jaw regression** tied
to the actual `tests/fixtures/plate.step` hash and part 0. Its jaw tops sit 2 mm
above stock, and its body touches the stock bottom: a runtime must evaluate those
solids, not treat this file as a cleared machining setup. Both languages verify
its fingerprint from `example-project.fingerprint.txt`.

Focused validation:

```sh
nix develop -c node --test packages/project/project.test.mjs
nix develop -c cargo test -p chipwise-project
nix develop -c cargo check -p chipwise-project --target wasm32-unknown-unknown
```
