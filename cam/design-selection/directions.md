# Picking geometry on the Bracket

## Click to pick

This direction supersedes **Pocket field** and **Feature list**, both rejected by the owner.

| Adaptive | Other cases |
| --- | --- |
| 1. Open Adaptive with **Pockets** active · [HTML](mockups/click-to-pick/1-empty.html) · [PNG](mockups/click-to-pick/1-empty.png) | 5. Pick one Ø6 hole in Drill · [HTML](mockups/click-to-pick/5-drill.html) · [PNG](mockups/click-to-pick/5-drill.png) |
| 2. Hover the open pocket floor · [HTML](mockups/click-to-pick/2-hover.html) · [PNG](mockups/click-to-pick/2-hover.png) | 6. Hover an outer top edge chain in Chamfer · [HTML](mockups/click-to-pick/6-chamfer.html) · [PNG](mockups/click-to-pick/6-chamfer.png) |
| 3. Click to pick the pocket · [HTML](mockups/click-to-pick/3-picked.html) · [PNG](mockups/click-to-pick/3-picked.png) | 7. Pick a pocket with no operation open · [HTML](mockups/click-to-pick/7-no-op.html) · [PNG](mockups/click-to-pick/7-no-op.png) |
| 4. Add the slot, then hover the first chip · [HTML](mockups/click-to-pick/4-two-picks.html) · [PNG](mockups/click-to-pick/4-two-picks.png) | |

Opening an operation activates its first Geometry field. Adaptive asks for **Pockets**, Drill for **Holes**, Chamfer for **Edges**, Face for **Top face**, Contour for **Outline**, and 3D finishing for **Faces**. Clicking a different field changes what the next click can pick. Hovering any pocket wall or floor previews the whole pocket. An ineligible hit leaves the part plain and explains where to click. Opening the operation hides the stock ghost and other operations’ paths. Each click toggles one item in the field. Hover a chip to locate it, use its × to remove it, or clear the field. With no operation open, the same gesture offers matching operations just below the view.

**Build cost.** In `viewport.js`, reuse the face and edge ray hits on every hover and click. Keep the strong visible highlight depth-tested and draw occluded selected walls faintly in a second pass. In `app.js`, route add, edit and free selection through one resolver, keep the operation draft and restore layer visibility when it closes. In `target-panel.js`, bind each named field, count, chip and clear action to that draft. Drill’s “+ 1 more Ø6” adds the remaining same-diameter hole ID in this setup. “Finish floor” passes the pocket’s floor face to flat finishing. [Viewport](../web-next/viewport.js) · [Operation flow](../web-next/app.js) · [Target panel](../web-next/target-panel.js)

**Geometry support.** The server returns feature IDs, face membership, available dimensions and tagged edges with endpoints. Adaptive accepts multiple feature IDs. The client must derive eligible picks, matching operation suggestions and same-size hole groups from those records. The Bracket report lists the open pocket’s floor (6) and sidewalls (4, 8). Its end wall (22) also needs membership for hover, picking and highlighting, through adjacency and face geometry or an enriched feature response. The mockup uses the measured 31 × 12 × 10 mm pocket and 40 × 6 × 4 mm slot. For Chamfer, the client must grow the connected eligible chain from the hit edge and submit its edge IDs. For Contour, the current profile template identifies wall faces. An outline pick needs a mapping to that supported profile or planner support for the selected loop. [Bracket inspection](../samples/insight/bracket.report.txt) · [Bracket STEP](../samples/bracket.step) · [Feature response](../../crates/chipwise-cam-server/src/geometry.rs) · [Target resolution](../../crates/chipwise-cam/src/operation_targets.rs) · [Profile geometry](../../crates/chipwise-cam/src/plan/operation_geometry.rs)

### Geometry first, approved (Dec 1)

With no operation open, clicking geometry is the default way to add one. A small popover next to the click lists the operations that fit. It supersedes the line under the view in frame 7. Frames 7a to 7c were not drawn. [Build brief](build-brief.md) is the spec. Op-first chip fields are for editing an operation's picks.

Weak points: the popover only offers what recognition and the target resolver can handle, so an unrecognized shape falls back to bare faces or edges. A part with many small features needs careful hover and Tab. Operations with no geometry pick (whole part) still need **Add operation**.

#### How it works (not brittle)

1. A click hits a triangle, which maps to a STEP face ID. The part mesh already carries `faceIds`. The face maps to its owning recognized feature through the existing `/features` response. When a face belongs to two features, prefer the smallest. Tab cycles to the larger one or to the bare face.
2. Suggestions come from the server, not a UI table. A new read-only endpoint tries each available strategy's kind through the existing add path (`Draft::edit("add")`, which validates explicit picks with the target resolver) and returns only the kinds that resolve. `Job::add_operation` alone does not validate picks.
3. A raw face or edge pick always works as a fallback, through the same endpoint and popover.
4. A test on the bracket, manifold and mold adds and plans every suggested operation for every recognized feature. Each must plan without refusal or be on an explicit known-gaps list.
5. If an operation is accepted and the planner then refuses it, the refusal shows on the operation as it does today. A suggestion is never hidden because it might refuse.

## First-round mockups

Both stories start just after choosing **Adaptive pocket**. The highlighted tree row is a local draft. Readiness and machining time still describe the saved job. **Add operation** sends the picks to the planner. The last frame shows a separate Drill draft on the same setup.

| | Choose Adaptive pocket | Hover over the pocket | Click once | Drill all Ø6 holes |
| --- | --- | --- | --- | --- |
| Pocket field | [HTML](mockups/pocket-field/1-add.html) · [PNG](mockups/pocket-field/1-add.png) | [HTML](mockups/pocket-field/2-hover.html) · [PNG](mockups/pocket-field/2-hover.png) | [HTML](mockups/pocket-field/3-selected.html) · [PNG](mockups/pocket-field/3-selected.png) | [HTML](mockups/pocket-field/4-secondary.html) · [PNG](mockups/pocket-field/4-secondary.png) |
| Feature list | [HTML](mockups/feature-list/1-add.html) · [PNG](mockups/feature-list/1-add.png) | [HTML](mockups/feature-list/2-hover.html) · [PNG](mockups/feature-list/2-hover.png) | [HTML](mockups/feature-list/3-selected.html) · [PNG](mockups/feature-list/3-selected.png) | [HTML](mockups/feature-list/4-secondary.html) · [PNG](mockups/feature-list/4-secondary.png) |

### Pocket field

Adaptive pocket opens with **Pocket to clear** active in its own inspector. Hover over a wall or the floor and the entire recognized pocket lights up. Click once to fill the field. In Add, Geometry and free selection, one click picks the whole feature and another removes it. Choosing an operation keeps compatible picks. Stock and toolpaths disappear during the pick. A short list stays folded until needed. For Drill, pick one hole and check **Include all holes of this size** to get both Ø6 holes.

**Build cost — smaller.** Reuse the ray hit and face highlights in `viewport.js`, and anchor the label to the hit. In `app.js`, replace the add checklist with a draft, resolve each hit against the operation’s eligible features for both hover and click, and temporarily hide stock and paths. In `target-panel.js`, replace the mode switch with the field and format the count as “1 pocket”. Group drillable holes by returned diameter in the current setup and submit their feature IDs through the existing add or edit API.

### Feature list

Adaptive pocket opens a list of shapes it can clear. Hover on the part to light the matching row, or hover on a row to locate the cut on the part. Either click selects the same feature and checks the row. Add, Geometry and a prior viewport pick share that list. The inspector shows the draft operation while stock and toolpaths are hidden. For Drill, one row represents the two Ø6 holes, separate from the three smaller blind holes.

**Build cost — higher.** Reuse the same draft and compatible-hit logic in `app.js`. The inspector already sends row hover to `viewport.js`. Wire the reverse direction and keyboard focus, then group the rows in `target-panel.js` by feature or hole diameter. The sample inspection identifies the Ø20 blind bore as a round pocket. Offer that row only when recognition provides a target the roughing planner accepts. Use the available feature dimensions and omit missing measurements. [Bracket inspection](../samples/insight/bracket.report.txt) · [Feature response](../../crates/chipwise-cam-server/src/geometry.rs)
