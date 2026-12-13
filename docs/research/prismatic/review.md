# What I would actually run on the plate

I would start with the [alternate Workbench job](shop-trial.chipwise.json) and the [original STEP](plate.step). Keep the large cutter in the open material, use the smaller cutter where the neck closes, then get the long-flute tool back into the bowl. Leave the two tight features and the open edge on different finishing schedules. The trial changed the saved job in three places. It runs the keyway and relief floors in zig-zag and separates the boss lead-out from the lead-in with 2 mm of overlap.

## Which operations earn a place?

| Machining intent | Decision on this plate | Evidence |
| --- | --- | --- |
| Clear an open bulk region and the narrow neck behind an island | Keep Adaptive and the smaller stock-aware follow-up. The 8 mm tool cannot fit the 7 mm neck. | [Roughing](README.md#why-the-plan-uses-five-tools) |
| Finish around the boss with few interruptions | Keep outside-in offset. One plunge and 69 modeled seconds beat the 24 plunges and 144 seconds of the lengthwise raster. | [Floor trials](finish.md) |
| Finish a narrow keyway or open floor efficiently | Prefer lengthwise zig-zag. It cuts the combined plunge count from ten to two. Retain one-way rows for a specified cutting direction. | [Floor trials](finish.md) |
| Keep one direction on a visible floor | One-way needs better control of the perimeter pass. The existing combination of switches can change the last sweep over most of the floor. | [Two-stage trial](finish.md#a-harder-request) |
| Put the boss join on a particular side | Keep wall profiling with explicit start, overlap and independent exit. The roomier southeast join gives the requested leads. The west start compresses them. | [Entry and exit](entry.md) |
| Control which cutter motion reaches an open edge last | Keep local sequence and direction controls. Wall-first on the relief gives the wall cutter real material. Floor-first on the keyway gives that cutter room to enter. | [Ordering](order.md) |

I would drop the redundant air pass in the relief floor-first variant and the second bowl sweep over an already finished floor. Neither gives me a reason to remove the underlying wall or one-way strategy. The plate does not exercise all the other strategies in the picker.

## The controls I would change first

1. **Show the actual join on the selected pass.** Mark the start, exit, direction and overlap at each depth. If the requested 5 mm lead became 2.5 mm, show that at the pick. Hide closed-loop seam controls for an open chain when they have no effect.
2. **Separate row direction from how rows connect and when the perimeter runs.** Let me pick an edge as my reference, choose one-way or alternating cuts and put cleanup before or after them. A preview should show what touches the selected area last. Angle is irrelevant for concentric offsets.
3. **Make a tool change easy to compare.** In the fresh job the 4 mm tool cut four rows. Increasing stickout barely changed anything. Switching to the longer-fluted 6 mm tool filled the floor. I want that difference visible on the operation, without searching through 33 notes. A deliberate stock allowance needs no alarm.
4. **Show what a finish request actually changes.** On a flat tip the [Ra calculation](../../../crates/chipwise-cam/src/operation_settings.rs) limits feed marks. Show whether it constrained feed, what setting was pinned and which result is merely an estimate. Choosing Ra does not specify a direction or guarantee a measured finish.
5. **Keep order local to the feature.** When dragging a profile, show the incoming stock and the entry on that feature. A later wall pass can cut air. Reversing an open contour can swap the exit edge even when the final shape looks identical.

The priority is to make intentional exceptions easy to author. These are recommendations for the editor and planner. No posting policy changed. Neither the stock result nor elapsed time tells us which edge has a burr, how a seam feels or what surface roughness the machine produced.

[Fresh authoring with screenshots](authoring.md) · [Editing and reopening the saved job](iteration.md)
