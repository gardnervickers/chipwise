# What a geometry selection means

Proposal for [#593](https://github.com/gardnervickers/chipwise/issues/593) from the [#590](https://github.com/gardnervickers/chipwise/issues/590) editing review. Catalog and bracket observations use 0623c4593. No API change is implied.

## One picker, several fields

Let a strategy declare **what the operator is selecting** before the first click. A field has a purpose, supported inputs, the meaning of an empty value, and any available controls. Reuse the same interactive editor for each field. The operator can recognize the purpose from the field name even when the items all read “Closed chain”.

| Operation | Field to activate | What a pick means | What clearing it should do |
| --- | --- | --- | --- |
| 3D Adaptive | Machining boundary | Limit where the cutter can work | Remove the extra limit and retain the selected model scope |
| 3D Adaptive | Stock contours | Define the starting material outline | Use the supplied stock |
| Profile | Contours | Follow a directed guide with a cutter side and offset | Return to an explicit scope choice if one is available |
| Trace | Curves | Follow the selected run, with optional extensions on open ends | Require a curve |
| Drill | Holes | Supply hole locations and axes | Require a selection or explicit targeting rule |
| Chamfer | Edges | Identify the edges to break | Require a selection or explicit targeting rule |

These are proposed interactions. The host decides which fields and modes a particular strategy actually supports. An empty required field keeps the operation in draft. A broken reference must remain visible for repair. Losing a reference must never silently expand the cut.

## What the existing contract tells us

In the served manifest, 20 of 29 catalog entries accept chains. Three of the 20 accept only closed chains. Nine take hole targets without chains. Seven entries have a positive minimum, including Spot and Trace. Drill and Adaptive both permit zero. Only Profile advertises per-chain placement. Profile and Trace advertise extensions. Facing, Adaptive and Flat Finish advertise stock contours. These counts describe catalog entries, including presets.

[TargetSpec](../../crates/chipwise-cam/src/engine/spec/targets.rs) already describes accepted geometry. Zero permits the host to resolve targets automatically. [scopeOf](../../cam/workbench/contracts/construct.js) converts that into a Whole part choice. It cannot tell us whether the scope is the setup model, eligible holes or another target rule.

Even within one operation a loop can be ambiguous. The [area resolver](../../crates/chipwise-cam/src/operation_targets/area_chains.rs) can recognize a complete floor rim and keep its open sides, apply a general boundary, or interpret loops inside a stock contour as islands. A programmer who explicitly chose Machining boundary should be able to pick a rim without changing the purpose of the field.

## Bracket check

On a fresh import with one 10 mm Adaptive operation and no drilling, the unrestricted path had no cutting endpoints in either 15 mm counterbore. With the top outer loop, Center and +20 mm, both contained cuts reaching Z −6.6 mm. That is partial coverage. The first descent began outside the stock. I could not reproduce the reported first ramp onto the ledge.

The [native adapter](../../crates/chipwise-roughing-adapter/src/native/inputs.rs) reserves recognized bores for unbounded, unoriented roughing. Adding a boundary can change that policy. The [center limit](../../crates/chipwise-cam/src/engine/roughing_picks.rs) constrains where the tool may travel. It cannot request an entry from the side.

Keep model scope, eligibility of cavities and holes, containment and entry independent. With no additional boundary, Adaptive should use the setup model and stock without manufacturing any picks. A boundary that encloses all eligible cuts should leave eligibility unchanged. Test this on an open shelf and an enclosed stepped bore, varying tool reach and orientation. A cavity switch alone cannot establish which bores the tool can machine.

## Contract boundary

* The workbench owns hover, shortest connected path preview, chain construction, face groups, highlighting, Add, Edit, Remove and undo. Keep the in-progress item visually separate from saved items. Show the applicable controls inline.
* The strategy declares the field's purpose, cardinality, allowed sources and shapes, empty behavior, combination rules and settings. Start with those differences that existing strategies demonstrate. Reuse the current target and setting descriptions where possible.
* The host resolves references against the current setup, reports invalid combinations and provides any resolved outlines for display. Show only answers for the current operation revision. An outline indicates scope. A computed path and its verification are separate results.

For a first contract test, use the same closed loop as a boundary and as a guide, then exercise a hole operation that accepts no chain. Remove the final pick in each field. The shared editor should have enough information to handle all three without checking a strategy ID.

Fusion likewise separates [Adaptive containment](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-3D-ADAPTIVE-CMD), [contour extensions](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-2D-CONTOUR-CMD) and [drilling locations](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-DRILL-CMD). See the earlier [four-package comparison](issue-83-cam-comparison.md) and [chain study](issue-83-chain-options.md).
