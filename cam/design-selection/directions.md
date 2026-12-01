# Picking geometry on the Bracket

Both stories start just after choosing **Adaptive pocket**. The highlighted tree row is a local draft. Readiness and machining time still describe the saved job. **Add operation** sends the picks to the planner. The last frame shows a separate Drill draft on the same setup.

| | Choose Adaptive pocket | Hover over the pocket | Click once | Drill all Ø6 holes |
| --- | --- | --- | --- | --- |
| Pocket field | [HTML](mockups/pocket-field/1-add.html) · [PNG](mockups/pocket-field/1-add.png) | [HTML](mockups/pocket-field/2-hover.html) · [PNG](mockups/pocket-field/2-hover.png) | [HTML](mockups/pocket-field/3-selected.html) · [PNG](mockups/pocket-field/3-selected.png) | [HTML](mockups/pocket-field/4-secondary.html) · [PNG](mockups/pocket-field/4-secondary.png) |
| Feature list | [HTML](mockups/feature-list/1-add.html) · [PNG](mockups/feature-list/1-add.png) | [HTML](mockups/feature-list/2-hover.html) · [PNG](mockups/feature-list/2-hover.png) | [HTML](mockups/feature-list/3-selected.html) · [PNG](mockups/feature-list/3-selected.png) | [HTML](mockups/feature-list/4-secondary.html) · [PNG](mockups/feature-list/4-secondary.png) |

## Pocket field

Adaptive pocket opens with **Pocket to clear** active in its own inspector. Hover over a wall or the floor and the entire recognized pocket lights up. Click once to fill the field. In Add, Geometry and free selection, one click picks the whole feature and another removes it. Choosing an operation keeps compatible picks. Stock and toolpaths disappear during the pick. A short list stays folded until needed. For Drill, pick one hole and check **Include all holes of this size** to get both Ø6 holes.

**Build cost — smaller.** Reuse the ray hit and face highlights in `viewport.js`, and anchor the label to the hit. In `app.js`, replace the add checklist with a draft, resolve each hit against the operation’s eligible features for both hover and click, and temporarily hide stock and paths. In `target-panel.js`, replace the mode switch with the field and format the count as “1 pocket”. Group drillable holes by returned diameter in the current setup and submit their feature IDs through the existing add or edit API.

## Feature list

Adaptive pocket opens a list of shapes it can clear. Hover on the part to light the matching row, or hover on a row to locate the cut on the part. Either click selects the same feature and checks the row. Add, Geometry and a prior viewport pick share that list. The inspector shows the draft operation while stock and toolpaths are hidden. For Drill, one row represents the two Ø6 holes, separate from the three smaller blind holes.

**Build cost — higher.** Reuse the same draft and compatible-hit logic in `app.js`. The inspector already sends row hover to `viewport.js`. Wire the reverse direction and keyboard focus, then group the rows in `target-panel.js` by feature or hole diameter. The sample inspection identifies the Ø20 blind bore as a round pocket. Offer that row only when recognition provides a target the roughing planner accepts. Use the available feature dimensions and omit missing measurements. [Bracket inspection](../samples/insight/bracket.report.txt) · [Feature response](../../crates/chipwise-cam-server/src/geometry.rs)

## Recommendation

Build **Pocket field** first. It answers “what do I click?” at the moment Adaptive pocket is chosen, and leaves the cutter’s destination visible when it is time to add the operation. The feature list earns its extra space when the machinist knows a diameter or size and needs help locating it on the part.
