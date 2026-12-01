# Geometry selection: design brief

Gardner (owner, machinist) finds geometry selection in the workbench very unintuitive. His words: "I don't get how to select, say, a pocket for adaptive clearing." He clicks the pocket and gets an error about the geometry being wrong for the toolpath. The engine half of that error is fixed separately. This brief covers the selection UX.

North star: **it is obvious from the operation itself what to pick, and one click on a pocket selects the pocket.**

Earlier feedback on the workbench was that the first build "looks like trash, incredibly busy". Aim for calm and clear: fewer controls on screen at once, plain words, one obvious next step.

## How it works today (screens in `current/`)

1. `+ Add operation…` → `Adaptive pocket` opens a modal titled "Pick targets for Adaptive pocket". It is a checklist of raw B-rep faces ("Planar face · Z -14.57 mm · face-0"), with the filter set to **Faces**. `Pick in 3D…` is a small button at the bottom (`current/03-pick-targets.png`).
2. `Pick in 3D…` closes the modal and shows a floating bar: "Pick faces · 0 selected · Click geometry to toggle it" with Add operation / Checklist… / Cancel (`current/04-pick-in-3d.png`). The selection mode (Faces / Edges / Features) is hidden inside the **Display** popover. Pockets and holes are only pickable in **Features** mode, so in the default Faces mode a click on a pocket picks one wall or floor face (`current/06-clicked.png`).
3. The previous operation's toolpaths, the stock ghost and the right-hand inspector for an unrelated op (Rough stock) all stay on screen while picking.
4. There are three separate pick entry points with different rules: free selection in the viewport (pick first, then a context bar offers actions), this Add-operation modal, and the op inspector's Geometry row (its own Faces / Edges / Features segmented control and "From a list" checklist). Click replaces the selection in one place and toggles it in another. Shift extends. Hover highlight only appears in an explicit pick mode.
5. Recognised features from the server (`GET /api/jobs/{id}/features`): kinds `face`, `edge`, `hole`, `pocket`, `through_step`, `step_level`, `riser`, `fillet`, `chamfer`, `boss`, `recess`, `slot`. Each has `faces`, and holes have `dia` and `depth`. Edges carry tags `top`, `hole-edge`, `outer`.

## What each operation wants

| Operation | Natural pick | Notes |
| --- | --- | --- |
| Adaptive pocket, Pocket, 3D roughing | Pockets / recesses / slots, or "whole part" | One click on any face of a pocket selects the pocket. |
| Face stock | Top face(s) | Usually automatic. |
| Finish flat faces | Floors (planar up-facing faces) | |
| Finish walls | Walls of a pocket / step | |
| Outside profile, Contour | Outer edges / a closed edge chain | Chain selection. |
| Chamfer / deburr | Edges or edge chains; presets "all outer top edges", "all hole edges" | |
| Drill, Peck, Spot, Tap, Ream, Bore, Counterbore, Thread mill | Holes, ideally "this hole and all same-size holes" | |
| 3D parallel / waterline / scallop / rest / pencil | Faces (surface patches), with tangent-chain growth | |
| Swarf | Wall faces | |
| Boundary (finishing) | Closed edge loop | |
| Tool axis | One face | |

## Fusion 360 as a reference (do not copy it)

Fusion's model, briefly: each operation's Geometry tab has named selection slots ("Pocket selections", "Contour selection", "Stock contours", "Hole faces"). The active slot sets what the viewport accepts, so there is no global mode switch. Picking a pocket floor selects its boundary loop. Edge picks auto-chain, and holes offer "select same diameter". A slot shows a count chip with an × to clear. Its weaknesses: the dialog is dense, the slot names are jargon, and the "why is this face not selectable" feedback is weak.

Chipwise has an advantage Fusion lacks: the server already recognises pockets, holes, steps and slots, so we can offer the *feature*, not just the face.

## Ask: 2–3 mockup directions

Make each direction a static HTML mockup that reuses the existing workbench look (`cam/web-next/chipwise.css`, `workbench.css`). Render each to PNG at 1440×900 using the Bracket sample from `current/01-loaded.png` as the backdrop, or a clean redraw of it. For each direction, show the same story:

1. The user adds **Adaptive pocket** (or starts from the op's Geometry row).
2. The user hovers the open pocket. The whole pocket highlights, labelled ("Open pocket · 31 × 12 mm · 10 deep").
3. The user clicks once and the pocket is selected. The op shows "1 pocket", and the next step is obvious.
4. One secondary case: drilling all Ø6 holes, or chamfering outer top edges.

Starting directions (refine or replace them):

- **A. The op asks for it.** A selection slot sits inline in the inspector ("Pocket to clear: [click a pocket]"), and the viewport accepts only what that slot takes. Other geometry dims, unrelated toolpaths hide while picking, and the slot shows a chip per pick with ×. There is no mode switch.
- **B. Smart pick, then act.** Click anything. Hover picks the biggest sensible thing (a pocket or hole over a face), with a small breadcrumb to drill down (Pocket › Floor › Edge, or Tab to cycle). A calm action bar then offers the ops that fit ("Clear this pocket", "Finish floor", "Drill 3 × Ø6").
- **C. Feature list beside the model.** A collapsible "Part features" list (Pockets 2, Holes 8, Steps 3, …) stays in sync with the viewport: hover a row and it lights up in 3D, click a pocket in 3D and its row selects. Ops take features from either side.

For each direction, include one short paragraph: how it handles the five problems listed under "How it works today", and what it costs to build in `cam/web-next` (viewport.js hover/pick, app.js pick flow, target-panel.js).

Deliver: `cam/design-selection/mockups/<direction>/*.html` + `*.png`, and `cam/design-selection/directions.md`.
