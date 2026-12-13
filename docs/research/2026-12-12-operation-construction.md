# Building and revising a job from a blank STEP

Workbench study for [#579](https://github.com/gardnervickers/chipwise/issues/579), Dec 12 2026, at `baa80ebb3`. One operator using Chromium against the native server. These are estimates for two regions on one model. No posting, machining, fixture validation or performance benchmark. The vise grip warning remained open.

## A repeatable editing session

1. Import `cam/samples/manifold.step` as a file. Start with no operations. Choose Generic LinuxCNC mill and Aluminum (6061). Use +Z, G54, 104 × 74 × 43 mm stock with 1.5 mm on each Z side.
2. Add Face stock. Change T31 to T7 and back. Compare 0° and 90°. At 90°, try 8 mm stepover, then 9 and 11 in quick succession. Reset to the calculated 12.5 mm. The facing-only estimate settled at 0:51.
3. Add Adaptive Wavefront. In top view select the floor around the island. Change T7 to T5 (8 mm). At 1.2 mm stepover the job took an estimated 7:39. Enter 1.0, then 1.4 while still planning. It settled at 7:24. There was no settled 1.0 result to compare.
4. Replace Adaptive with Flat finish. The host refused the finish with 21.95 mm of incoming stock above the floor at one point. The 0:51 clock and visible path were for Face stock alone. Undo restored the roughing path. Duplicate Adaptive and change the copy to Flat finish. This time the host reported 1.56 mm of engagement against a 1.50 mm limit. Restoring roughing alone did not resolve the refusal.
5. Change the copy to Parallel finish, explicitly set Zig-zag and vary the angle. Retain T5, 1.4 mm stepover and the selected floor. Repeating 45° and reopening the saved job both reproduced 10:30.
6. Drag Parallel before Adaptive. The clock fell to 7:05, with Adaptive now skipped (no cuts). Undo restored 10:30. A skip can be intentional. The change in which operations cut matters when interpreting that time.
7. Reopen the 45° job. Change just the roughing face to the narrow pocket. Both Geometry panels still said “1 face”. The finish stayed around the island and grew from 3:06 to 7:02. Change its selection separately to the narrow pocket and repeat the angle edits.

| Selected floor for both operations | Pass angle | Parallel finish | Whole job |
| --- | ---: | ---: | ---: |
| Around island | 0° | 3:29 | 10:53 |
| Around island | 45° | 3:06 | 10:30 |
| Around island | 90° | 3:39 | 11:03 |
| Narrow pocket | 0° | 0:18 | 3:19 |
| Narrow pocket | 45° | 0:17 | 3:19 |
| Narrow pocket | 90° | 0:12 | 3:13 |

Times are rounded separately. The lowest estimate changed with the geometry. These numbers say nothing about relative surface quality.

## Changes to try in the workbench

**Start with a draft.** Adding Adaptive immediately chose T7 and planned the whole part. The job clock passed through 1:11 and 5:17 before reaching 10:58. The intended floor and tool had yet to be selected. Put the new row at its intended position in the tree and expose Tool and Geometry immediately. Require explicit inputs including a deliberate whole-part choice where applicable. Keep a draft outside the program until committed. Existing operations should remain inspectable throughout.

**Keep the result attached to its inputs.** In the 90° → 45° capture the field already read 45° while the viewport showed vertical passes and the clock still read 11:03. Label the visible path and estimates with the previous settings while pending. Accept only matching results for the current edit, including when replies arrive out of order. Distinguish calculation from verification. Keep partial program times distinct from whole-job estimates. This extends the interaction under [#3](https://github.com/gardnervickers/chipwise/issues/3).

**Compare in place.** Let the operator pin one computed result, edit normally and hold to see the pinned path at the same camera. Show operation and job times together. Keep the reference outside the operation tree. On an upstream, scope or program membership change, identify the difference before showing any time comparison. Suppress a speed delta when an operation disappears. Restoring settings is an explicit edit against the current job. Never reinstate an old verification for changed inputs.

**Separate replacement from insertion.** In the existing kind picker ([#4](https://github.com/gardnervickers/chipwise/issues/4)), offer Replace and Add after. Show the compatible settings and let the user explicitly copy the tool and selection. Copies stay independent. Show selection footprints on the model when comparing operations. If refused, identify which operation owns any path still shown and keep method selection and recovery close at hand. The host supplies capability, compatibility, outcomes and verification. The UI must not infer feasibility from a method name or a previous result.
