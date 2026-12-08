# Open and closed chains across Chipwise toolpaths

Design direction for [#83](https://github.com/gardnervickers/chipwise/issues/83), [the shared picker](https://github.com/gardnervickers/chipwise/issues/20) and [the nine CAM commands](https://github.com/gardnervickers/chipwise/issues/64). The parity target is the Fusion Manufacture **geometry selection option set for the corresponding strategy and field**. Each supported control must have a demonstrated effect through planning. This is the integration contract for review. The workbench example currently demonstrates a single planar pocket.

## Current picker scope

The operator selects model faces and open or closed chains of existing model edges. A single edge is a chain. Recognized pockets and holes can still gather those selections and preserve the associated floor or bore. Existing jobs retain their saved limits.

## Why selection and curve resolution are separate

A saved selection answers “which geometry did the operator pick?” A resolved curve answers “which way does this path run, and does it close?” The distinction lets a pocket picked in one click and a perimeter assembled edge by edge share the same area calculation. It also lets a planner look back at the part when the shape of the path alone cannot establish what to cut.

**From a pick to a curve.** A saved STEP chain holds edge references, requested closure and direction. The STEP resolver uses shared model vertices to order the edges, checks that they form one unbranched path with the requested closure, and applies the chosen direction. It produces a `DirectedCurve` containing ordered 3D samples in one coordinate frame. A closed curve repeats its start point. Two separate chains resolve independently, so selecting two disjoint runs never implies a connecting cutting segment. The original references remain available alongside the curve. [STEP resolver](../../crates/chipwise-cam/src/operation_targets/edge_loop.rs) · [DirectedCurve](../../crates/chipwise-cam/src/operation_targets/directed_curve.rs)

**From a curve to a cut.** The receiving operation decides what the curve means. Trace can follow a path that changes height. A planar guide must lie at one height in the operation frame. An area selection can project the same samples into setup XY and apply its stock-closure rule to an open boundary. Wall finishing additionally needs the material side and depth. Drilling needs a qualified bore, including its axis and entry level. Those facts come from the model or applicable operation settings. The shared curve carries only the path information these uses have in common. [Guide handling](../../crates/chipwise-cam/src/operation_targets/guide_chains.rs) · [Area handling and projection test](../../crates/chipwise-cam/src/operation_targets/area_chains.rs)

**Where a sketch would fit.** Picking the L-pocket floor supplies its six-edge perimeter, the inner loop around the island, and the floor reference. There is no model edge halfway across that floor. In a future sketch workflow, the operator could draw a closed outline across it and use that outline as a containment boundary. The pocket would still supply the machining target and depth. The sketch resolver would own the sketch references and traversal, then supply a directed curve to the boundary calculation. An unresolved sketch reference must leave the operation awaiting repair. Sketch editing, projection and persistence are follow-up work. [L-pocket walkthrough](../../cam/design/issue-83/actual/README.md)

## One authoring path

1. **Pick or construct.** The operator can seed from a pocket, boss, hole, face, model edge or, in the follow-up, a sketch curve. Edge mode supports a single edge, connected open range, closed loop and multiple independent chains. An ordered chain records source geometry, traversal direction and endpoints. A closed circle can consist of one edge. Manual picks can arrive out of order if the resulting connections and route are unambiguous.
2. **Expand the feature.** A pocket supplies its surrounding walls and islands, floor reference and any recognized openings. A boss supplies its rim; clearing *around* it also requires an outer stock or machining boundary. A hole mouth supplies a circular loop, while its recognized cylindrical segment can supply axis, diameter and depth. The generated chains open in the same editor as hand-picked edges. Preserve the feature association and distinguish deliberate manual overrides when geometry changes.
3. **Interpret for the field.** A guide follows an ordered curve. A removal region has an interior and may have holes or disjoint components. A containment boundary limits a separately selected target. A picked face can still supply surface contact geometry; two faces with identical outer loops can have different interiors in 3D. Retain the original surface, height or axis references where the operation consumes them.
4. **Resolve and plan.** The workbench and headless callers submit the same selection. The backend resolves it in the operation frame against the part and stock revisions. Preview and planner consume the same resolved curves and region. A boundary edit must preserve the other independent chains, references and settings.

## Selection options

The [Fusion option audit](issue-83-chain-options.md) gives the source and scope for each interaction. Keep a parity checklist per operation field with the Fusion reference, the Chipwise behavior and an acceptance case. Record gaps explicitly; a control appearing in a dialog is insufficient evidence of parity.

| When | Options to support where applicable |
|---|---|
| Acquiring a chain | Preview before click; direct inferred chain; single segment; explicitly open or closed chain; select a second independent chain; add, remove and reopen selections. |
| Editing the route | Extend or shorten endpoints, select a range by its ends, pin or release a through-edge, preview alternatives at a branch, reverse direction. Display the effective start, end and cutting side for directed contour operations. |
| Gathering loops | Face outer, inner or all loops; multiple faces or pockets, same-plane growth, supported pocket-recognition filters, silhouette in the operation frame, and available sketch curves. Keep selection membership and machining order separately editable where the strategy exposes order. |
| Following an open contour | Independent start/end extensions where supported. Show extension geometry and retained-material side. Lead motion and cutter compensation are separate settings. |
| Clearing an open pocket | Show the selected walls, candidate closing segments and stock reference. Support the corresponding Fusion strategy's tangent, closest-boundary and parallel closure options with a shaded, validated region before planning. |
| Limiting an existing target | Separate source, offset, cutter-center/periphery relation and, on applicable surface strategies, contact-point semantics. Document the actual included area for each mode. Fusion's outside allowance and Chipwise's existing outside exclusion have different meanings. |
| Reuse and repair | Reopen a chain, reuse a named selection or an operation's geometry, show dependencies, and repair broken references on model or setup changes. Reproject and revalidate for the receiving field. |

## Operation coverage

The command names below follow the [toolpath command design](https://github.com/gardnervickers/chipwise/issues/64). The [manifest audit](issue-83-fields.md) lists individual method IDs. Each row describes the intended integration, including cases in which a loop identifies geometry but leaves other inputs outstanding.

| Command / method | Chain role and feature helper | Evidence required |
|---|---|---|
| Face stock | Closed machining footprint, with outer boundary and exclusions where supported. A face can supply loops and a separate finish plane. Whole stock remains a valid scope. | Two coplanar pads: selecting one footprint changes XY coverage; changing only the plane changes Z. |
| Clear material, adaptive and rest roughing | Closed regions, island loops and explicitly closed open-wall selections. Pocket, step and boss helpers supply applicable chains, open sides and floor levels. Rest selection still intersects incoming stock. | Same L-pocket via feature or manual loops; U-shaped pocket with closure against stock; boss inside a separate outer boundary. |
| Finish faces, including flat, parallel, scallop, waterline, pencil and rest | Retain the target surfaces. Loops supply machining limits, exclusions and strategy-specific guides. Wall finishing can consume open wall chains or full loops. Swarf requires its ruled surface or paired rails as applicable. | Two surface patches sharing a silhouette but differing in height; trim one patch; two independent open walls; verify surface contact and cut extent. |
| Profile / cut out | One or more directed open or closed contours. Wall or face helpers supply edges. A through cut-out additionally requires a closed release perimeter; inner cuts and tabs retain their own references. | Two opposite walls, one shared-edge fork, a closed perimeter with inner cutouts. Verify material side, traversal and open endpoints. |
| Mill slot | Follow the centerline supported by the slot strategy. A slot feature can supply a guide, width, ends and floor. Picking a wall edge alone cannot determine centerline offset and groove width. | Feature and explicit guide plus dimensions agree; name missing width or floor. |
| Machine holes: spot, drill, peck, ream, bore, counterbore | A closed circular edge can identify a hole mouth; a feature can supply the same rim plus the specific hole segment. Resolve the axial target or bore geometry required by the process. | Stepped bore: choosing the shallow rim versus the deeper segment changes the intended target. Arbitrary open edges cannot identify a drilling cycle. |
| Thread: tap and thread mill | Use circular rim and cylindrical segment selection for location and axis. Supply thread form, pitch, hand and depth from annotation or explicit intent. | One diameter with two pitches: equal rim picks must preserve distinct process specifications. |
| Chamfer / deburr | Open edge runs, complete rims, multiple chains. Hole groups emit mouth loops; modeled bevel faces can additionally supply width and angle. | Three sides of a rim, then all hole mouths except one; verify included edges and bevel dimensions. |
| Trace / engrave | Directed open or closed guides, multiple strokes, model edges or available sketch curves. Preserve source elevation or apply the selected depth reference. | Two open strokes remain separate with no cutting connector; reversing a stroke changes traversal. |
| Indexed or wrapped variants | Indexed operations resolve in their setup frame. Wrapped guides and pocket boundaries resolve in the selected cylindrical chart, with seam continuity and explicit local versus full-turn scope. | Trace across the seam, clear a local pocket crossing it, and verify the opposite sector stays untouched. |

## Acceptance and delivery

**Correctness.** At a fixed part, setup, stock, tool and operation revision, identical resolved curves, roles and remaining process inputs must produce equivalent cut geometry whether authored by a feature or by hand. Preserve independent open chains. Reject gaps, ambiguous branches, invalid region closure and unresolved references in fields that need a definite area. Never silently promote a failed local selection to the whole part. A preview may update the visible result only for the revision that requested it.

**Availability and usability.** Keep a broken selection editable, identify its failed reference and offer local repair. Preview the whole loop, side or closure under the cursor. Keep the single-edge option discoverable without requiring a modifier. Sketch authoring is a separate design decision. An imported STEP model can lack the construction geometry that defined it.

**Integration sequence.** First qualify the shared editor and resolver on one directed open contour and one closed pocket with an island. Next exercise two disconnected wall passes, branch choice, stock closure and repair. Wire the same field capabilities into every applicable command above. For each supported combination, compare feature/manual selection, save/reopen, generated motion and the changed result after a targeted edit. Run these checks through the normal workbench and headless planning entry points. Track unsupported combinations by strategy until qualified.
