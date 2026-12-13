# Which toolpaths earn a place in Chipwise?

December 13, 2026 · Review of `f41b927b7` · [Inventory](inventory.md) · [Field list](inventory-fields.tsv) · [Shared controls](shared.md) · [Locating plate](../prismatic/README.md)

**Withdraw three picker choices, fold two into existing operations and retain 22 for the jobs below.** This is a recommendation for the product. The review changes no picker, planner or post behavior. Several retained operations need immediate restrictions.

A good operation gives the machinist a specific advantage on a recognizable job. A good option lets them control the cut predictably. A ceiling can legitimately have no effect until it binds. A direction selector that the planner ignores has no place in the editor. When the requested process is unavailable, say so at authoring time. Never silently substitute a different cut. Ordinary leftover stock belongs in the stock view.

## First cuts, in order

1. **Prevent contradictory thread instructions.** A left-hand Tap request reached the clockwise-only backend and posted the rigid cycle. A right-hand M5×0.8 target with synthetic authored provenance accepted a left-hand milling override and reversed the helix's axial travel. Resolve hand once across target, tool, operation and backend. Refuse conflicts even for hidden fields, recipes and loaded jobs. Preserve the ability to specify hand when recognition has no authoritative answer. [Six posted probes](holes.md)
2. **Stop switching machining processes silently.** Withdraw the exact-size axial G85 substitution under Helical bore. Require a real orbit for that operation. Separate axial and interpolated seats where Counterbore changes process. Remove the multi-ring width override until calculation and generated spacing agree. [Holemaking](holes.md)
3. **Apply withdrawals everywhere a job can start.** The feature menu still suggests standalone Rest roughing and offers two Drill routes for one hole. Resolve availability from the same authored methods for the picker, suggestions and recipes. Keep smaller-tool Adaptive against current stock. On the keyway, standalone Rest stopped 0.798 mm above the requested rough floor and left 225.65 mm³ of sampled excess. [Live proposals](inventory.md) · [Decoded keyway](roughing.md)
4. **Remove settings that lie about motion.** Start with Chamfer angle and direction, Trace direction and overlap, Waterline direction, and offset-floor pass angle. Collapse contradictory Pattern and Linking choices for Face and Flat finish. Keep unrestricted choice where it works, including raster angle, offset order and independent lead geometry. [Profiles](profiles.md) · [Floors](floors.md) · [Surfaces](surfaces.md)
5. **Make the finish sequence intentional.** A floor pass that takes the last wall stock deprives the wall pass of a cut. Let the machinist choose that contact for burr control or leave a radial allowance for walls. The plate's 0.035 mm trial is evidence of control, never a universal default. Show when a lead was shortened or a feed ceiling actually bound. [Floor stock](floors.md) · [Entries](../prismatic/entry.md) · [Iteration](../prismatic/iteration.md)

## Withdraw from ordinary authoring

| Picker choice | What would earn it back |
| --- | --- |
| [Steep and shallow](surfaces.md) | Coordinate spacing and seam ownership. Show the crest and double-cut width through a changing slope against independently bounded Parallel and Waterline passes. |
| [Scallop finish](surfaces.md) | Demonstrate a useful trim-following lay at the requested crest on a cap and through a saddle. At a 10 µm target the saddle measured 20.992 µm on the 5 µm mesh. The experimental adaptive Y control measured 9.746 µm. This is a research comparison. |
| [Rotary rough](rotary.md) | Preserve axial-stroke research. Demonstrate controlled entry and engagement over the requested angular scope. In the archived eccentric test a full turn took 159.3 s against 133.5 s indexed. A different access or setup advantage could justify the time. |

## Consolidate while preserving the cut

| Picker choice | Where it belongs |
| --- | --- |
| [Peck drill](holes.md) | Drill cycle selection. Keep chip breaking and full withdrawal distinct, with their corresponding stroke controls. |
| [Wrapped engraving](rotary.md) | Trace on a cylindrical surface. Preserve seam crossing, radial depth and separate strokes. A shared authoring model can still dispatch a specialized geometric implementation. |

## Retain within these limits

| Picker choice | Distinct job and boundary |
| --- | --- |
| [Face](profiles.md) | Establish a datum across the blank. A selected height does not imply a local machining boundary. Offer climb choice on one-way rows. |
| [Adaptive Wavefront](roughing.md) | Bulk clearing and smaller-tool cleanup. Keep explicit traversal, restrict depth-first to supported entries and coverage, and move strategy comparison to experiments. |
| [Wrapped pocket](rotary.md) | Cut a coaxial annular groove or sector with radial walls, including seam crossings. |
| [Flat finish](floors.md) | Control floor texture and last contact around islands. Keep rows and offsets. Describe modeled roughness as a feed limit. |
| [Finish walls](profiles.md) | Place the join and control the final wall cut independently of the floor. Preserve independent entry and exit where the requested geometry fits. |
| [Parallel finish](surfaces.md) | Establish a specific lay on a shallow die face. Preserve directional control and distinguish planar pitch from surface crest. |
| [Waterline finish](surfaces.md) | Cut predictable axial levels on steep tapered walls. All 1,637 endpoints matched in order across direction edits on the step wall. |
| [Pencil finishing](surfaces.md) | Follow a concave valley directly. Keep the centre trace and withhold unqualified adjacent bands. |
| [Rest finishing](surfaces.md) | Selectively clean broad residual strips. Identify whether the source is current stock or a theoretical prior cutter. Restrict narrow-band and automatic pattern claims. |
| [Swarf flank finish](rotary.md) | Finish reachable planes and cones with the flank. Withhold general near-ruled surfaces until whole-face residual is demonstrated. |
| [Rotary finish](rotary.md) | Maintain continuous contact around an eccentric lobe. Restrict extent and cusp claims. Resolve the outstanding reach discrepancy before broadening support. |
| [Contour](profiles.md) | Control an outside profile, depth and holding tabs where stock crosses the profile. An air pass on a sized blank says little about tab quality. |
| [Slot](roughing.md) | Open a straight keyway in bounded shallow layers. Keep the full-width opening explicit. Drop unsupported width edits. |
| [Spot drill](holes.md) | Prepare difficult or recessed entries. Offer only implemented stroke and dwell choices. |
| [Drill](holes.md) | Drill repeated holes with the selected cycle. Show the resolved process for every hole in a mixed group. |
| [Helical bore](holes.md) | Interpolate a larger bore with a smaller cutter. Keep the single-orbit case where the sweep covers the centre. |
| [Ream](holes.md) | Finish a suitably undersized pilot. Retain pilot and allowance control. |
| [Counterbore](holes.md) | Machine coaxial shoulders and mixed seat sizes while preserving the pilot. Require an explicit process. |
| [Tap](holes.md) | Restrict to supported right-hand rigid tapping pending hand resolution. Keep blind-hole lead and reversal clearance explicit. |
| [Thread mill](holes.md) | Control pitch, hand and helix travel independently of a tap. Retain only unambiguous target and cutter combinations. |
| [Chamfer / deburr](profiles.md) | Size a real edge break by width and actual tool geometry. Width edits changed the cut where angle and direction edits did nothing. |
| [Trace](profiles.md) | Follow a directed centreline at a deliberate depth. Distinguish original stock top from the newly faced surface to avoid engraving in air. |

## Why the niche choices survived

At a 1 mm depth ceiling, Slot took **145.8 s** against Adaptive's **603.2 s** in the same closed keyway. Allowing Adaptive its calculated 7 mm depth brought it down to **79.5 s**. The shallow comparison holds the depth ceiling fixed, with different engagement and feeds. The machinist's constraint changes the winner.

On the eccentric floor, outside-in offsets needed **one plunge and 68.5 s**. One-way Y rows needed **24 plunges and 144.3 s**. On the keyway, simply turning rows from across to along reduced **115.6 s to 41.0 s**. Those are choices worth preserving even when a default happens to work.

## Evidence limits

The [inventory](inventory.json) covers 27 direct picker choices and 605 field occurrences across 29 client kinds, including 446 potentially editable entries. Shared fields repeat. This is a census of the interface. The chapters identify the subset exercised through generated paths, decoded output, simulated stock, focused tests or source inspection. Times are modeled or decoded unless labeled otherwise. No physical finish, burr, tool-life or machine trials were performed.

Six baseline Rotary finish cases failed diagnostic assertions in a broader focused run. All six generated paths, and one eccentric flat-cutter case reported an additional unreachable face. The [rotary report](rotary.md) records the stopped run and the independent passing checks. A passing check alone never qualified an operation for this shortlist.
