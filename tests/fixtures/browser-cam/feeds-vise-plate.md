This is an opt-in algorithm integration sample. The accepted original sample
continues to use its explicitly labeled static cutting data until a frontend
chooses this new sample. It is not a machine calibration or physical acceptance.

Load `feeds-vise-plate.json`, its `profileAsset`, and its `baseSample`. The base
sample remains the single source for STEP identity, setup transform, stock and
the three vise solids. Do not copy or independently edit those dimensions in
the feeds asset. `packages/project/feeds-sample.js` exposes
`createFeedsSampleProject` and `resolveFeedsSamplePlan`; use the latter for every
generation after an edit. Send the returned plan and current project stamp to
the ordinary incremental compute API, with `libraryFromProject(document)`.

The complete illustrative machine/material/tool/strategy/input snapshots persist
inside the project. Their values participate in its fingerprint and in each
immutable native task. The binder resolves the current selected tool on every
request; it never saves calculated RPM/feed as authoritative project parameters.
A missing or mismatched profile refuses binding. The native library flag
`cutting_data_mode: operation_profiles_required` also refuses missing operation
inputs rather than using numeric compatibility seeds in the library.

The bounded sample enables facing and twist drilling. Roughing is saved as
disabled with an explicit reason: nominal raster pitch alone does not establish
instantaneous entry/corner engagement. The outside stock margin remains and
finished-to-size coverage is unverified. The eight millimeter hole selects an
explicit drill8; it does not depend on an automatic bore-entry model.

The 0.746 kW / 4000 rpm spindle envelope, generic aluminum unit-power model,
calibration scales, nominal carbide tools and explicit speed/chipload ranges
are frozen illustrative assumptions. Provenance says where each came from.
Maximum thrust, physical clamping strength and measured machine compliance are
not established. All machine/tool data are local snapshots; no live catalog or
external configuration checkout is consulted.

Rust pins the requested DOC/WOC ranges to generated axial layers and the stated
operation-specific engagement model. Facing uses a full-width lateral proxy
because its first row can engage more than subsequent row pitch; this is not a
dynamic cutting-load guarantee. Drill depth includes the actual point extension where
full-diameter depth is requested. The initial stock top is a conservative depth
reference for drilling; stock already removed by a prior operation does not
reduce this modeled depth. The separate roughing adapter reports its nested
raster stepover as nominal engagement, with instantaneous entry/corner engagement
explicitly unverified. Conventional
sample strategies explicitly disable radial chip thinning; an active strategy
would have exactly one calculator correction.

Linear cutting feeds are tool-center mm/min. Automatic bore cutting-data selection
refuses: the steady peripheral model does not establish virgin helical-entry
loads. Existing explicit manual tool-center feeds remain available. A separately
tested low-level post policy supports an explicitly declared
`peripheral_contour_xy` input. At each actual XY cutting arc or helical lead, it
uses its centerline radius, selected cutter diameter and signed axial pitch to
convert once to tool-center three-dimensional mm/min with equal orbit time.
Entry/plunge/link/retract and straight radial cuts retain their separate feed
semantics. Converted machine/axial feed limits refuse; they are never clamped.
Unsupported curved phases, planes or degenerate radii refuse. Static legacy
bore feeds retain their original tool-center meaning.

User RPM/feed layers remain intentional overrides evaluated against the original
cutting ranges and modeled constraints. The automatic bore refusal applies to
numeric overrides too, so a legacy tool-center value is never silently
reinterpreted as a peripheral value. Reset removes the user
or tool layer and recomputes from the current tool and engagement.

The native regression generates real paths against the same nominal vise scene,
checks posted RPM/feed, verifies override/reset/tool-change and
missing-input refusal. Browser/WASM and frontend activation remain separate
acceptance steps. Controller motion, physical machining, general CAD gouging and
continuous stock transfer between setups retain the core export limitations.
The separate explicit post-policy regression checks curved feeds against
independent equal-time formulas and the frozen path oracle; it establishes a
kinematic conversion, not bore-entry cutting-load feasibility.

The future Toolpaths controls can use the existing project APIs directly:

```js
import { createFeedsSampleProject, resolveFeedsSamplePlan } from "/project/feeds-sample.js";
import { libraryFromProject } from "/project/detector-adapter.js";
import { setOverride, resetOverride } from "/project/index.js";

const { store, bindings } = createFeedsSampleProject({
  source, analysis, plan: freshDetectorPlan, sample, profiles, baseSample,
});

store.transact("Choose tool", draft => {
  setOverride(draft.operations.find(op => op.id === operationId), "toolId", selectedToolId);
});
store.transact("Set intentional feed", draft => {
  setOverride(draft.operations.find(op => op.id === operationId), "feed_mm_min", feedMmMin);
});
store.transact("Reset feed to automatic", draft => {
  resetOverride(draft.operations.find(op => op.id === operationId), "feed_mm_min");
});

const stamp = store.beginGeneration();
const currentPlan = resolveFeedsSamplePlan(store.document, bindings, stamp);
const response = await computeClient.compute({
  analysis, mesh, plan: currentPlan, stamp,
  library: libraryFromProject(store.document),
});
store.acceptGeneration(stamp, { status: "success", result: response.result });
```

RPM uses the analogous `spindle_rpm` field. Each edit, undo or reopen must call
the existing compute client's `invalidate()` so an older result cannot become
current. Show the resolved field origin and the generated `cuttingData` separately:
`automaticRecommendation` is the model baseline; `diagnostics.result` describes
the evaluated final cut after overrides. Display `diagnostics.profileBinding`,
`engagementBasis`, `cuttingModelScope` and the profile's illustrative provenance.
A native refusal remains an outcome beside the saved operation; changing a tool
never makes the frontend an authority on cutter fit or entry-load feasibility.
Enable export only from the current result's existing export policy. This is a
helper contract for later explicit UI activation, not an activation by this file.
