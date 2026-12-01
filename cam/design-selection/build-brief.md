# Build brief: geometry-first selection with op-first chip fields

Gardner approved this design (Dec 1). Build it in `cam/web-next` and `crates/chipwise-cam-server`. Read `brief.md` in this folder for the problems with today's flow. If the `mockups/click-to-pick/` frames exist, use them as the visual reference.

## Behaviour

### Geometry first (default way to add an op)
- With no op panel open on the Toolpaths or Job setup step, the viewport is always live. There is no Faces/Edges/Features mode to choose.
- Hover pre-highlights the **owning recognized feature** of the face under the cursor: the whole pocket (floor and all walls), hole, slot or step. If no feature owns the face, it highlights the bare face. Near an edge (the existing `hitTest` edge threshold), it highlights the edge instead. A small cursor tag names the hovered thing in machinist words with its size, e.g. "Open pocket 31 × 12 × 10", "Ø6 hole · 8 deep", "Face · Z −11".
- Tab while hovering cycles feature → bare face → edge. Shift-click adds to the selection.
- Click selects. A small popover anchored near the click lists **server-provided** op suggestions for the selection, best first, with at most 4 rows plus "More operations…", which opens today's Add operation dialog with the selection pre-filled. One click on a suggestion creates the op with those targets, using the existing `POST /ops`, and opens it in the inspector. Esc or a click on empty space dismisses the popover and clears the selection.
- For a hole, include a "same size" variant when the server reports more holes of that diameter in the setup, e.g. "Drill all Ø6 holes (2)".

### Op first (editing an op's picks)
- An open op's inspector shows named **selection fields** in plain words instead of today's Geometry row → panel with the Faces/Edges/Features segmented control. Adaptive, Pocket and 3D roughing use "Pockets"; drilling kinds use "Holes"; chamfer uses "Edges"; contour uses "Outline"; facing uses "Top face"; 3D finishing uses "Faces"; swarf uses "Walls". The first field is active when the op opens, shown with a subtle accent outline. Clicking another field activates it. Boundary, Limits and Tool axis stay as they are for now.
- With a field active, a viewport click toggles the hovered item in that field. The field interprets the click: a click on any pocket face adds the pocket for "Pockets", a click on a hole wall or rim adds the hole for "Holes". Geometry the field can't take gets no highlight, and the cursor tag says why ("Not a pocket").
- Each pick is a chip ("Open pocket 31 × 12") with ×. The field header shows a count ("Pockets · 2") and a Clear link. Hovering a chip highlights that pick on the part. An empty field shows "Whole part" or "Automatic" in muted text where that applies. Edits save through the existing `PATCH /ops/{id}` `targets`.
- "Choose from a list" stays as a folded fallback inside the field, reusing `featuresPanel`.

### While picking (either flow)
- Hide the stock ghost and other ops' toolpaths, as in the mockups. Restore them afterwards.

### Remove
- Remove the "Pick in 3D…" modal path, the floating "Pick faces · N selected" context bar, and the Faces/Edges/Features segmented controls (Display popover, target panel), plus the `1/2/3` mode hotkeys. Keep keyboard access: Esc cancels and Delete removes the focused chip.

## Server: suggestions come from the planner, not a UI table

Add `POST /api/jobs/{id}/targets/ops`. The body is `{setup?, targets:{faces?,edges?,features?}}`, and the request is read-only (no revision bump). It returns `{suggestions:[{kind,label,targets,reason?}]}` ordered best first.

- For each op kind in the operation catalog that has a strategy (`available !== false`, `supports_kind`), clone the draft and run the **existing add path** (`Draft::edit("add", …)`, which calls `Planned::validate_target_edit` for explicit picks) against the current plan. Keep the kinds that succeed. Hardcoding a feature-to-op table is not allowed.
- Ranking may use a small per-kind priority for display only. For example, roughing comes before finishing for a pocket, and drill comes before spot for a hole. A kind still appears only when its resolver accepts the target.
- For a single hole feature, also try the group of all holes in the setup with the same `dia`. If accepted, return it as a separate suggestion with those targets and a count.
- Raw faces and edges go through the same endpoint, so a face owned by no feature still gets suggestions.
- Document the route in `cam/API.md`.

## Tests (required)

1. **Server (Rust), the suggestion acceptance matrix.** For `bracket`, `manifold` and `mold`, ask for suggestions for every recognized feature, plus one top face and one outer top edge, in each setup. Then add **every** suggested op with its targets and plan the job. Each op must plan without a refusal or appear on an explicit `KNOWN_GAPS` list (kind, sample, feature, reason) in the test file. Print the matrix. A new gap fails the test until it is listed. Keep the runtime sane: plan once per sample with all suggested ops added, and use `#[ignore]` only if it exceeds about 60 s. Also assert that the Bracket open pocket (`pockets:4.8`) suggests adaptive, and that a Bracket Ø6 hole suggests drilling with a same-size group of 2.
2. **Browser persona test (`cam/web-next/tests/selection-persona.mjs`, Playwright against the mock server or `CHIPWISE_WEB_URL`).** Like a persona, it clicks real canvas pixels with no internal hooks for picking. Use the Top camera and project known feature centres to screen coordinates by reading the feature list and the viewport bounds. On the Bracket, it must: click the open pocket and choose "Clear pocket (adaptive)", then confirm the op exists with that target; click a Ø6 hole and choose the same-size drill; click an outer top edge and choose chamfer; click a top face and choose facing or finish. Then open the adaptive op, add the slot pocket by clicking it, remove a chip with ×, and toggle a pocket off by clicking it again. Assert the hover tag text for a pocket and a hole. Save screenshots of each step under `tests/screens/selection/`. Add the test to `package.json` scripts and the extended smoke if one exists.
3. The existing unit tests (`node --test tests/*.test.mjs`) and `h2-authoring.mjs` must keep passing. Update them where they used the removed modal or mode switch.

## Constraints
- Keep it calm: no new floating toolbars. Only the popover and the cursor tag are transient.
- Use the existing `viewport.js` `hitTest` / `highlight` / `showHover`, and the face→feature lookup (`geometryHit`). Hover must stay cheap, with no server calls on hover. Suggestions are fetched only on click.
- Workers run `nix develop -c scripts/check.sh --fast`. Don't run the full suite.
