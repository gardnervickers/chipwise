Study · workbench geometry selection · Dec 3 2026

# Picking geometry in Chipwise

How Fusion, Mastercam, NX, SolidWorks/CAMWorks, HSMWorks, Onshape, FreeCAD and Kiri:Moto let you pick what to cut, what recent HCI and CAD research adds, where Chipwise falls short today, and the selection model I recommend we build.

Code read at main 24a3d9af · cam/workbench · for the workbench thread

## The short answer

The tools that feel good all do the same three things. Hover always shows exactly what a click will take. A click picks the *intent* (a whole pocket, a tangent chain, every Ø6 hole) with one keystroke to step down to a single face or edge. The selection always lives in a visible field on the operation, so you edit it the same way you made it.

Chipwise has good bones (click to feature, chips with ×, planner-checked suggestions), but one click means three different things depending on hidden state, you can only add picks right after creating a toolpath, edges and single faces can't be reached, and nothing tells you what a click will do before you make it. The fix is one always-live, op-aware selection with a pick ladder, a hover tag, and suggestions moved into the settings pane.

## What Chipwise does today

From `main.js`, `contracts/proposals.js`, `ui/card.js`, `ui/inspector.js` and `view/viewport.js`, plus the Dec 1 thread "Make geometry selection intuitive".

- **Hover** lights the smallest recognized feature under the cursor (specific kinds beat generic Face/Edge). The highlight ignores which operation is open, so it shows things the op can't take.
- **Click, nothing open:** a tethered feature card pops out next to the part with ranked toolpaths, first from a local ranking, then replaced by the server's proposals.
- **Click, just after adding an empty toolpath:** a hidden "picking" state adds the feature to that toolpath until you press Done. Selecting anything else ends it, and there is no way back in, so an existing toolpath can only *lose* picks (chip ×), never gain them by clicking.
- **Clicking a picked feature again** does nothing. It doesn't toggle it off.
- **No way to reach a single face, a parent feature, or an edge.** The ray only hits triangles, edges are never pickable, and the Tab-to-cycle idea from the Dec 1 brief was not built.
- **One pick per click.** No shift-add, box, "all same size" or "same plane".
- **Picks are stored as STEP face indices** (`face-N`) and recognizer ids. A re-imported or edited part renumbers faces, so picks would silently land on the wrong face or vanish.
- **The feature card is a pop-out**, which runs against your rule that suggestions live in the settings pane.

## How other tools do it

| Tool                     | Core model                                                                                                                                                                                                                                                      | What's worth taking                                                                                                                                                                                                                                                                                                                                                          | What hurts                                                                                                                     |
|--------------------------|-----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|--------------------------------------------------------------------------------------------------------------------------------|
| Fusion (and HSMWorks)    | Each op's Geometry tab has typed fields: Pockets, Face contours, Chains, Silhouette, Sketch, plus Stock contours and Machining boundary. The active field sets what a click means.                                                                              | Hover previews the longest tangent chain before you click. Alt limits to one segment, Ctrl/⌘-click removes. "Select same plane faces". Pocket and hole recognition groups same-diameter holes. Selection Bar: window (left-to-right inside, right-to-left crossing), freeform lasso, paint, "Hide unselectable". Silhouette and contact-point boundaries for 3D containment. | Many selection modes per op to learn up front. Chains break or show "invalid geometry" after design edits and need re-picking. |
| Mastercam                | Chaining dialog with modes (Chain, Window, Area, Single, Polygon, Vector, Partial) and a Chain Manager list. Solid chaining by edge loop, 3D loop or partial loop.                                                                                              | Direction and start arrows shown on the part. "Chain feature" finds geometry that matches a picked shape. Selection masks by type. 2026 removed the separate Solid Selection window and folded it into the Selection Bar because the two conflicted.                                                                                                                         | Dialog-heavy, with lots of modes. Edits mark ops dirty (red X), and re-chaining is manual.                                     |
| Siemens NX CAM           | Selection Intent rules on a toolbar: curve rules (Single, Tangent, Connected, Face edges) and face rules (Single, Feature faces, Tangent, Adjacent, Region, Boss/Pocket/Slot). Feature Based Machining finds features, groups them, and creates ops from rules. | Picking *intent* instead of entities. QuickPick lists the candidates under the cursor when a pick is ambiguous. Geometry groups (Workpiece, feature groups) are inherited by child ops, so picks are made once.                                                                                                                                                              | Expert-grade density. Navigators and rule toolbars are the opposite of calm.                                                   |
| SolidWorks / CAMWorks    | AFR (automatic feature recognition) fills a machinable-feature tree. IFR (interactive feature recognition) adds the ones it misses. Ops are generated from a technology database.                                                                               | Recognition first, manual as a fallback, which is where Chipwise already is. SolidWorks "Select Other" cycles through hidden or overlapping faces under the cursor. Filter toolbar (F5), Select tangency, Select loop.                                                                                                                                                       | Two trees (CAD features vs machinable features) confuse people. When AFR misses, the manual path is clunky.                    |
| Onshape (and CAM Studio) | Selections are stored as queries resolved by the model's history, so they survive edits. Query variables are named selections that re-evaluate.                                                                                                                 | The best persistence story of any tool here. Box select (inside vs crossing), Select other, tangent/loop helpers.                                                                                                                                                                                                                                                            | Relies on owning the CAD history. Chipwise imports STEP and has none.                                                          |
| FreeCAD CAM              | Select faces or edges in 3D, then press Add in the op's Base Geometry list.                                                                                                                                                                                     | Explicit and inspectable list.                                                                                                                                                                                                                                                                                                                                               | Two-step add, raw entity names (Face12), and the topological naming problem breaks references after model edits.               |
| Kiri:Moto                | Browser CAM on meshes. Ops let you click surfaces; coplanar regions are detected on the mesh.                                                                                                                                                                   | Zero ceremony and fast.                                                                                                                                                                                                                                                                                                                                                      | No intent (feature) level and no way to limit a pocket region. Nothing persists across a new mesh.                             |

## Patterns across tools

| Topic                 | Common answer                      | Best in class                                                         | Chipwise now                                  |
|-----------------------|------------------------------------|-----------------------------------------------------------------------|-----------------------------------------------|
| Filters               | A toolbar of entity types          | Fusion: the op's active field *is* the filter, so nothing to set      | Partly: feature-only, not op-aware            |
| Chains                | Click an edge, then extend         | Fusion: hover previews the longest tangent chain; Alt for one segment | None                                          |
| Tangency              | Rule or toggle                     | NX intent rules: Tangent faces / Tangent curves                       | None beyond recognized features               |
| Recognition vs manual | Recognition proposes, manual fixes | CAMWorks AFR + IFR; NX FBM                                            | Good: features plus planner-checked proposals |
| Ambiguity             | Cycle candidates                   | SolidWorks Select Other; NX QuickPick                                 | None: always smallest feature                 |
| Box / lasso           | Window and crossing                | Fusion Selection Bar: window, lasso, paint                            | None                                          |
| Hover preview         | Highlight                          | Fusion chains: highlight shows the exact result                       | Partly: highlight, no label, not op-aware     |
| Multi-pick, deselect  | Click adds; modifier removes       | Click toggles; Ctrl/⌘ removes; "same plane"                           | Add only, and only at creation                |
| Model changes         | Re-pick by hand                    | Onshape history queries                                               | Face indices, unchecked                       |
| Tied to an op         | Per-op field                       | Fusion fields; NX inherited geometry groups                           | Good: Cuts chips                              |

## What recent research adds

Shipping tools are mostly 1990s interaction plus filters. Research points at three things they don't do well: making small targets easy to hit, guessing the right level of a pick, and keeping references alive through change.

| Thread                         | Idea                                                                                                                                                                                                                                                             | For Chipwise                                                                                                                                                                                          |
|--------------------------------|------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|-------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------|
| Area and bubble cursors        | The cursor's hit zone grows to the nearest valid target, so tiny or thin targets become as easy to hit as big ones (Grossman & Balakrishnan's bubble cursor; the Argelaguet & Andujar survey of 3D selection, which also covers disambiguation in dense scenes). | **Adopt.** Only targets the active field accepts compete, so edges and small holes snap within ~12 px. Folded into S3.                                                                                |
| Probabilistic intent inference | Combine several weak cues (pointer, context, history) into a probability over candidates instead of a single ray hit (for example *Point & Grasp*, 2026).                                                                                                        | **Adopt as rules, not a model.** The op kind, earlier picks and the field choose the default rung of the pick ladder; Tab still corrects it. Folded into S2.                                          |
| Learned feature recognition    | Graph and transformer networks label B-rep faces by machining feature, including interacting features that rule-based recognizers miss (AAGNet, BRepFormer, BRepMAE).                                                                                            | **Watch, don't build.** Recognition misses are the weak spot of geometry-first, but the project rule is to skip ML for now. Log each miss as a fixture so a learned recognizer could be judged later. |
| Persistent references          | Resolve a reference by its lineage or by representation-independent descriptors, not by entity index (lineage-based CAD referencing, PLDI '23; *Learn the Solid, Not the File*, 2026).                                                                           | **Adopt the descriptor half.** Chipwise has no history, so geometric fingerprints are the practical form. This is S6.                                                                                 |
| Language grounding to B-rep    | Models that point at specific faces and edges from text or programs (*Pointer-CAD*; text-based B-rep primitive grounding, 2026).                                                                                                                                 | **Later.** "Every Ø6 hole on the top" typed into a filter box is a nice future shortcut, but it isn't what makes selection feel wrong today.                                                          |

I worked from titles, abstracts and well-known results here, not full readings of each paper.

## Recommended model: one live, op-aware selection

There is no pick mode and no Done button. What a click means depends only on what's open, and that's always visible. Every rule below names where it comes from and how to test it.

### S1Two contexts, nothing hidden

- **A toolpath is open:** its first selection field (Pockets, Holes, Edges, Faces…) is active, with a subtle accent outline. A click on the part adds to or removes from that field. Clicking another field makes it active. This applies to a new toolpath and to one you made yesterday.
- **Nothing is open:** a click builds a free selection. The settings pane shows it ("Open pocket 31×12 + 1 more") and lists the planner's suggestions under it, best first. One click on a suggestion creates the toolpath with those picks. **This replaces the pop-out feature card.**
- Esc clears the free selection, or closes the toolpath. Delete the `S.picking` state and the Done button.

From: Fusion fields, your settings-pane rule. Test: open an existing Adaptive, click a second pocket, and it joins.

### S2The pick ladder

A click takes the largest sensible thing the active field accepts. Tab (or a scroll tick while hovering) steps along the ladder; the hover tag shows the current rung.

Feature (pocket, hole, step)→Parent feature→Tangent face group→Single face

The starting rung comes from context: Adaptive starts at pocket, Contour at tangent chain, 3D finishing at face group, and a field that already holds single faces starts at face.

For edge fields the ladder is **tangent chain → single edge**, and Alt-click jumps straight to the bottom rung. Edges need to become pickable: draw feature edges as lines and hit-test them in screen space (about 6 px).

From: NX intent rules, SolidWorks Select Other, Fusion Alt. Test: on Bracket, Tab on the open pocket floor walks pocket → floor face, and the tag updates.

### S3Hover tells the truth

- Hover lights exactly what a click will add, at the current rung, only if the active field accepts it.
- A small cursor tag names it in machinist words: `Open pocket 31×12×10 · Tab: floor face`. On something already picked: `Click to remove`.
- On something the field can't take, there's no highlight and the tag says why: `Not a hole · Holes takes cylinders`.
- Snap radius: when the ray misses, the nearest acceptable target within about 12 px wins, so edges and small holes are easy to hit.
- While a toolpath is open, other toolpaths and stock ghosts hide, and faces the field can't take dim slightly (Fusion's "Hide unselectable", made quieter).

From: Fusion chain preview, the Dec 1 mockup brief. Test: a persona hover sweep, where every tag matches what the click then adds.

### S4Toggle, add, grow

- A click toggles: on an unpicked item it adds, on a picked item it removes. Shift is not needed in a toolpath field. In the free selection, a plain click replaces and Shift-click adds.
- After a pick, the field offers at most one quiet "grow" line from recognition: `+ 3 more Ø6 holes`, `+ 2 pockets on this floor`, `+ tangent faces`. One click accepts it. No dialogs.
- Chips: one per pick, with the feature name and size; × removes it. Hovering a chip lights it on the part, and hovering the part lights its chip.

From: Fusion "same plane faces" and hole grouping, Mastercam "Chain feature". Test: Manifold Drill, pick one Ø6 hole, accept the grow line, and the chip count matches recognition.

### S5Box and paint (second phase)

Drag with Shift held: dragging left to right takes acceptable features fully inside the box, and dragging right to left takes everything it touches. It feeds the active field, or the free selection. Plain drag stays orbit, so nothing changes for people who never use it. Paint and lasso can wait until someone asks.

From: Fusion Selection Bar, Onshape box select.

### S6Picks survive part changes

Store each pick as **intent plus fingerprint**, not face index: the feature kind and size, plus, for each face, its surface type, area, centroid and normal in the setup frame. When a part is re-imported or recognition changes, re-resolve every pick by matching fingerprints and show the result on its chip:

Open pocket 31×12 ✓Pocket 31×14 · resized, checkØ6 hole · missing

Amber and red chips also raise an issue in the settings pane. They never open a modal, and a toolpath with a missing pick refuses to plan rather than cutting the wrong face.

From: Onshape's persistence goal, adapted for STEP-only input; avoids FreeCAD's toponaming trap. Test: renumber faces in a Bracket fixture and every chip stays green.

### S7Suggestions stay planner-driven

Keep what Gardner approved on Dec 1. The free-selection suggestions and the grow lines come from the server's target resolver, never from a UI table, and the Bracket/Manifold/Mold acceptance matrix keeps them honest. A raw face or edge pick always works as a fallback.

## What we leave out on purpose

- Mode toolbars and selection-filter dropdowns (Mastercam, NX). The active field is the filter.
- A separate machinable-feature tree (CAMWorks, NX navigator). Recognized features show on the part and in chips, and the setup tree stays two levels.
- A chain-manager dialog. Chains are edited by clicking, like everything else.
- Floating cards and pop-outs, including today's feature card.

## Build order

Phase 1

S1 (one live selection, suggestions in the settings pane, card and pick mode removed), S3 (hover tag, op-aware highlight), S4 toggle and chips. This fixes most of what feels wrong.

Phase 2

S2 pick ladder with Tab, pickable edges and tangent chains, and S4 grow lines.

Phase 3

S6 fingerprinted picks and chip states, then S5 box select.

Each phase adds to the persona browser test: hover sweep (tag equals result), toggle round trip, edit an existing toolpath's picks, and, in Phase 3, the renumbered-faces fixture.

Sources: Autodesk Fusion help on [geometry selections](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-GEOMETRY-SELECTIONS.htm), [direct chain selection](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-GEOMETRY-SELECTION-USING-CHAIN-DIRECT.htm), [pockets](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-GEOMETRY-SELECTION-POCKETS.htm), [Selection Bar](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-SELECTION-BAR-USE.htm), [silhouette](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-GEOMETRY-SELECTION-SILHOUETTE.htm); [Mastercam 2026 solid selection](https://my.mastercam.com/whats-new-2026/whats-new-2026_solid_selection/), [Mastercam chaining guide](https://industrialmonitordirect.com/blogs/knowledgebase/mastercam-chain-selection-complete-machinist-guide); [NX feature based machining](https://blogs.sw.siemens.com/nx-manufacturing/feature-based-machining-in-nx-cam); [CAMWorks feature recognition](https://mmsonline.com/articles/feature-recognition--the-missing-link-to-automated-cam); [Onshape architecture](https://onshape-public.github.io/docs/api-intro/architecture), [lineage-based CAD referencing (PLDI '23)](https://dcascaval.github.io/lineage-based-cad-referencing-pldi23.pdf); [Kiri:Moto forum](https://forum.grid.space/t/pocket-limit-operation/2675). Research: [Argelaguet & Andujar, survey of 3D selection](https://hal-univ-rennes1.archives-ouvertes.fr/hal-00907787); [Point & Grasp](https://arxiv.org/pdf/2604.22491); [GNN machining feature recognition (Sci. Rep. 2024)](https://www.nature.com/articles/s41598-024-61443-2.pdf), [BRepFormer](https://arxiv.org/html/2504.07378v3), [BRepMAE](https://arxiv.org/html/2602.22701v1); [Learn the Solid, Not the File](https://arxiv.org/pdf/2609.11573); [Pointer-CAD](https://arxiv.org/html/2603.04337); [text-based B-rep grounding](https://pith.science/paper/2603.11831); [JoinABLe](https://www.research.autodesk.com/app/uploads/2023/03/JoinABLe.pdf_recaPbAEw9ElpWPC8.pdf). NX selection intent, SolidWorks Select Other and FreeCAD's Base Geometry list are from product knowledge and were not re-checked against live docs.
