# E2 automatic second setup

## Minimal correctness requirements

The job owns one part and one starting blank. Each setup has a rigid transform from the part frame to its work frame. Setup 2 sees the material left by setup 1, including the holding web. Setup 1 has to leave enough material and usable surfaces to locate and restrain the part during setup 2. The cut that separates the part from the web must keep the part restrained and account for any freed stock. The final setup must remove the bottom allowance, the remaining exterior band, and reachable underside features within the stated tolerance. Name any intentional retention or allowance on the setup sheet.

This is sequential machining on a fixed revision. The planning model assumes the operator executes the programs in order, locates each work offset as specified, and uses the modeled stock, fixture and tools. It checks geometric contact and clearance under those assumptions. Clamping force, deflection and actual seat repeatability require shop validation. A refused or missing cutting operation, stock replay error, or unavailable fixture model leaves the dependent setup unverified. Results from a canceled or edited revision cannot verify a later revision.

## Detect the remaining work

Use part insight's sampled directional face access on the CAM tessellation. Compare the current approach with its `opposite_of` direction. Record reachable underside faces and feature IDs. Separate the nominal bottom face from deeper features such as underside pockets. Combine the access evidence with the primary profile's depth, the vise side limit, and the stock and part bounds. The same outer wall can be visible from both directions while the lower segment is beyond the primary jaw limit. Even with zero bottom allowance, a profile or roughing floor above nominal bottom can retain a web. Conversely, a full-depth cut and a finished bottom require actual coverage evidence before the need for a flip can be cleared.

The access map samples part visibility. A rectangular part whose faces all lie on its bounding planes follows the single-setup stock-preparation workflow. Tool diameter, holder clearance, and fixture interference are evaluated when planning and verifying the setup. Report sampled access and expected remaining stock as evidence for a proposal. Missing tessellation or inconclusive coverage needs further review.

## Resolve the setup and its cuts

Use the existing setup and operation templates. The default job may turn the proposal into an opposite setup, with a job preference to disable automatic creation. Keep explicit setups authoritative and reuse an existing opposite setup when appropriate. Use `second_side`, `flip_grip`, `secondary_roughing` and `second_floor` for the work they already express. A facing-only flip must also be possible. Underside pocket depth and the band overlap are separate requirements and may need different operation bottoms.

Start with a vise candidate on opposed parallel faces machined in setup 1. Check actual face extent and separation, the available contact height at the primary cut depth, a locating stop and a stable seat. Resolve those surfaces separately from the full stock envelope. Choose a grip height that leaves room for the tool assembly to cut the lower band into the primary cut and reach the underside targets. Verify the overlap, contact and separation sequence against the carried stock. A soft-jaw nest or a screwed plate can provide a valid alternative if contact, fastener clearance and removal order are modeled. The fixture choice depends on the part and stock after setup 1.

Use the next available work offset, normally G55 after G54. Choose a repeatable corner on the part or retained material with machined references where possible. Keep the setup-local XY corner convention and give the operator the flip axis, contact surfaces, stop and touch-off instructions. Keep the origin, fixture and stock transforms consistent in planning, posting and replay.

When a viable holder or required cut cannot be resolved, return a typed reason with the setup and affected geometry. Report the available grip or collided fixture where known. Offer the relevant change, such as a soft-jaw nest, tabs, a screwed plate, or a thicker holding web. Required cleanup cuts must remain visible in readiness if they fail. Post both programs as a verified complete job only after both setups pass, with final coverage and intentional leftovers accounted for.

## Carry and verify stock

`JobStock` already sweeps each accepted canonical toolpath into one part-frame dexel state. Query that state through the second setup transform. The server already replays each setup independently and passes `StockTransfer` with the transform from the current work frame into the previous one. Require that transfer for an automatic flip. Initializing a blank is valid in setup 1. If setup 2 lacks its predecessor's stock, make the missing dependency visible in readiness. Measure final leftover against the aligned part in the final setup. Use setup 1 for a retention and clearance check, since material left for setup 2 is expected there.

## Availability, operations and safeguards

- For availability, preserve the current single-setup workflow when automatic flips are disabled or the workholding proposal is unresolved. Show the typed refusal and suggested change in readiness. Setup 1 remains eligible for posting after it passes its own checks.
- Reuse setup geometry caching, incremental stock commits, and server replay caching to reduce replanning time. The plan and replay must agree whether their caches hit or miss.
- Use revision-matched verification and an explicit setup-sheet handoff to reduce the risk of running the programs out of order or touching off on the wrong reference. The operator still controls the physical refixture.

## Trial evidence and delivery

Bracket's profile stopped at Z−20, 6 mm above the underside. Mold stopped at Z−30 with 7 mm remaining above stock bottom and roughly 1 mm of nominal jaw clearance. Challenge seed `20261201` stopped half a millimetre above the modeled bottom and retained its sacrificial base. In all three cases the operator had one program and needed a second setup. The manifold already had G54 and G55, but no lower outside contour. Its B5 failures were the 50 × 30 mm underside pocket and floor selection refusals and a bottom roughing refusal at Z−10.8 mm. Base `3900ff28` contains `2efae20e`, which fixes the floor selection and roughing depth and includes posted replay evidence for the bottom pocket.

Land detection first as CAM plan and readiness evidence. Enable a generated setup once its workholding, datum and stock dependency can be checked end to end. Acceptance is two posted programs for the default Bracket, Mold and seeded Challenge, with separate setup simulations, no fixture collisions or gouges, and final leftover within tolerance apart from named allowances. Retain the manifold default-job and selected-pocket regression coverage.

The detection slice reports opposite-only faces at face granularity. Partially visible faces can have different patches exposed in each direction and require a finer comparison. It estimates the bottom allowance and retained web from the default geometry and the resolved vise limit. The web measurement includes any allowance within that thickness. Existing opposite setups dedicated to holemaking still qualify for a cleanup note. Jobs with active secondary roughing geometry continue through the existing coverage path.

## Bracket server replay

The default plan posts G54 with 16 operations and G55 with two. The flip locates on machined faces 10 and 12 across an 80 mm jaw opening, face 0 at the stop, and face 11 on the parallels. The 6 mm jaw height yields 4.998 mm of continuous modeled contact. G55 faces off 1 mm and cuts the outside profile to Z18.5, overlapping the primary cut by 0.5 mm. The planner samples the settled primary dexels for contact at these locators and clearance within the fixture boxes.

Both lowered replays report zero collisions and gouges, and the G55 replay confirms predecessor stock transfer. Final replay finds no excess beyond the 0.10 mm tolerance in the flip cleanup. It also reports six areas of setup-1 residual stock, totaling 7,620.04 mm³ with a maximum deviation of 5.759 mm. The open recess, right recess, slot and three blind-hole bottoms still need primary-side work to achieve whole-part tolerance.

## Seeded challenge server replay

The round seed `20261201` selected part seed `16653068502039449290`. The checked-in STEP matches the trial file byte for byte. The default job posts G54 with eight operations and G55 with facing and the lower outside profile. G54 profiles to Z−11 and leaves a 7 mm web including 1 mm of bottom stock. G55 locates on machined faces 3 and 1 across a 66 mm jaw opening with 6 mm of contact, face 0 at the end stop, and face 2 on both parallels. G55 faces the 1 mm allowance and profiles to Z9.5, overlapping the primary profile by 0.5 mm.

The incoming dexel boundary can exceed the full mesh budget. Facing can use a conservative stock enclosure to establish its row extents and levels. The sections and, when the boundary is unavailable, local swept-clearance checks use the carried stock. Both lowered replays report zero fixture collisions and gouges. The G55 replay confirms stock transfer and reports zero excess beyond 0.10 mm in the flip cleanup. Three primary residual regions near two blends and a hole total 4,448.16 mm³ with a maximum deviation of 3.875 mm.

## Mold workholding refusal

The default G54 profile stops at Z−30 with a 7 mm web and 1 mm nominal jaw clearance. The available wall patches allow 6 mm of continuous nominal grip. The two top levels are 10 mm apart, and the planner cannot find a common machined plane that seats the part and stock centers between both parallels. Readiness reports `flip_no_stable_seat` as a warning with the available contact, affected cleanup faces, and the failed fixture component. The verified G54 program remains export-eligible. A soft-jaw nest with supports at both seating heights or a primary cut that establishes a common seating plane would provide a new candidate for stock and clearance verification.
