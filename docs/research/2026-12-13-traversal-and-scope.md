# Different roughing strategies on one part

A mold can have a broad drafted cavity, a narrow recess and an exterior that
must come off first. The operator may want a deep bulk cut in the cavity,
small descending cuts in the recess and a different tool on the outside.
That involves three independent choices.

| Choice | Example | Owner |
| --- | --- | --- |
| Where can this operation cut? | A selected pocket rim, with a floor height | Operation geometry and heights |
| How should it clear that material? | Clear a deep core, then step up along its wall | Adaptive traversal |
| What goes first? | Open the exterior before entering the cavity | Operation order and incoming stock |

## How existing CAM systems separate those choices

**Fusion.** Within 3D Adaptive, the main stepdown and finer upward cleanup
control how a stage clears material. Ordering by depth groups the cavities
at a common height. Ordering by area finishes one cavity before moving on.
Neither ordering control assigns different recipes to individual cavities.
Fusion also provides an exterior-only option, selected machining boundaries
with tool containment, and rest machining from previous operations.
[3D Adaptive Roughing reference](https://help.autodesk.com/view/fusion360/ENU/?contextId=MFG-REF-3D-ADAPTIVE-CMD)

Where supported, Fusion's [Surface Manager](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/GUIDFCF0C83A-507A-48E3-9F08-15F104B20CBF.htm)
adds 3D face groups for machining and avoidance. Saved sets can supply
geometry to another path. This distinction matters when two surfaces
overlap in the projected boundary.

**PowerMill.** [Step cutting](https://help.autodesk.com/cloudhelp/2022/ENU/PWRM-ReferenceHelp/files/GUID-7304A67C-DEB4-4A46-9CEA-DBA7A0E57A46.htm)
visits the terraces above a main cut from the bottom up with the same tool,
then descends to the next main cut. This gives a direct precedent for
keeping bulk removal and its wall cleanup together in one operation.

**Creo.** [Milling sequences](https://support.ptc.com/help/creo/creo_pma/r12/usascii/manufacturing/nc/about_milling_nc_sequences.html)
can rough inside a mill window or a specified volume. Separate re-rough
and local milling sequences target what earlier operations left behind.

**FeatureCAM.** [Feature and operation ordering](https://help.autodesk.com/cloudhelp/2019/ENU/FCAM/files/GUID-1F342BFE-AF1F-475A-91DF-3BE25C1A8EC6.htm)
decomposes a feature into operations with precedence constraints. The
operator can adjust their order. This is useful precedent for keeping a
future feature authoring layer separate from toolpath generation.

## Chipwise design

Use one Adaptive operation for each group of features sharing traversal,
tool, limits and orientation. Reuse existing selections wherever they
express the intended region. Each operation consumes the material left by
its predecessors. In Chipwise [area selection](../../crates/chipwise-cam/src/operation_targets/area_chains.rs),
a stock contour bounds the outer area and closed chains inside it designate
standing islands. The selection restricts the cutting area. It does not
reset the stock snapshot. See the earlier
[geometry selection review](2026-12-12-geometry-selection-roles.md).

For the mold, first distinguish the surrounding work from the drafted
cavity. A whole-part roughing operation that already cleared that cavity
would leave little work for the second operation. An exterior-only opening
can also leave other cavities untouched. Chipwise’s outside-only entry
limits how the tool enters stock. It does not exclude every pocket. Explicitly cover each desired
region and inspect residual material near boundaries and at shared heights.
A projected loop alone cannot distinguish features stacked along the tool
axis. Use an available bottom limit where it suffices. A more general volume or face mask
would need its own selection semantics.

Keep the ordering of different cavities separate from the traversal inside
one cavity. A request for depth-first removal should not imply a new order
for unrelated features or silently select a new cutter. Comparison can
spend extra planning time evaluating alternatives when requested. A direct
strategy needs its own coverage criterion, independent of the output of a
competing strategy.

The [mold experiment](depth-width/mixed-features.md) uses two operations
and records the stock between them. The [traversal comparison](depth-width/traversal-acceptance.md)
measures the cost and result of each choice independently.
