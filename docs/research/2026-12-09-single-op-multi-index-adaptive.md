# 3+2 Roughing: one Adaptive operation from several locked orientations

Dec 9, 2026. Gardner: "let me know when we get to the point that I can single-op adaptive clear on a 4 axis part ... how would we implement it, like what do other CAM packages do", then "i think the main one we want is 3+2 roughing". Issue #229. Builds on `2026-12-03-rotary-wrapped-and-auto-indexing.md` and on #202 (Adaptive Wavefront on a tilted or indexed tool axis). Written against main `06741fa6`; check file references before acting.

## The goal

A "3+2 Roughing" toolpath, as in Fusion. It is one Adaptive Wavefront operation that roughs from several locked tool orientations. The orientations are chosen automatically, seeded by the user, or both. Each orientation is roughed against the stock the earlier ones left. Between orientations the tool retracts and the rotaries turn. Whatever no orientation reaches is reported as stock left. On a 4-axis machine the orientations are angles of the one rotary axis. On a 5-axis machine they are any directions the machine reaches. The user adds one operation and picks a tool; they do not set up one operation per side.

## What other packages do

| Package | Multi-side roughing in one operation | How orientations are chosen | Pattern at each orientation |
|---|---|---|---|
| Fusion (Manufacturing Extension) | **3+2 Roughing** removes stock "from multiple fixed 3+2 orientations in a single toolpath", locked during cutting, with "efficient linking motions between machining directions". | Automatic (Fusion searches; "may not produce the most efficient toolpath"), semi-automatic (yours first, then it adds), or picked faces. A "virtual fixture" box keeps orientations from dropping below the part. | Offset (pocket), parallel, or Adaptive. |
| Fusion (base) | No. The usual workflow is one indexed Adaptive per rotary position (3+1); Rotary Pocket is a preview 4-axis rough. | By hand, per operation. | Adaptive. |
| hyperMILL | 3D optimized roughing has a 5-axis mode that "indexes where possible"; automatic indexing analyses the whole path and splits it into indexed and simultaneous segments. | Automatic, from a pre-analysis of the path and collisions. | Its own optimized roughing. |
| Mastercam | Rotary Advanced (Multiaxis add-on) roughs while turning: simultaneous, not indexed. | Not index-based. | Rotary roughing pattern. |
| PowerMill | No native multi-axis rough; users copy a toolpath with a rotation per side. | By hand. | Area clearance. |
| Creo | HSM 4 Axis Rotary Rough sequence (turning, not indexed). | Not index-based. | Rotary. |

Research: accessibility cones and minimum set cover for setup directions (MIT thesis), setup orientations from slice visibility (Penn State), and DSCarver/Zhang 2024 (cover, then make patches contiguous) as summarised in the Dec 3 note. Our case is narrower: one rotary axis, so the candidate orientations are angles on a circle.

Sources: [Fusion 3+2 Roughing](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-3-PLUS-2-READ.htm), [Fusion Multi-Axis Roughing](https://help.autodesk.com/cloudhelp/ENU/Fusion-CAM/files/MFG-MULTI-AXIS-CLEARING-OVERVIEW.htm), [Fusion 4-axis workflows](https://www.autodesk.com/products/fusion-360/blog/4-axis-machining-in-autodesk-fusion-capabilities-workflows-and-when-to-use-it/), [hyperMILL 2025 what's new](https://www.openmind-tech.com/fileadmin/user_upload/pdf/cam/whats-new/2025/bro-whats-new-2025-en.pdf), [Mastercam Multiaxis](https://www.mastercam.com/solutions/multiaxis/), [PowerMill forum on multi-axis roughing](https://forums.autodesk.com/t5/powermill-forum/mutiaxis-roughing-pmill-vs-fusion360/m-p/7788682), [Creo HSM 4 Axis Rotary Rough](https://support.ptc.com/help/creo/creo_pma/r12/usascii/manufacturing/nc/to_create_4xis_rotary_rough_sequences.html), [Penn State setup orientations](https://pure.psu.edu/en/publications/determining-setup-orientations-from-the-visibility-of-slice-geome/), [MIT thesis](https://dspace.mit.edu/bitstream/1721.1/50463/2/42192721-MIT.pdf).

Fusion's 3+2 Roughing is the model to copy: one operation, a list of locked orientations chosen automatically (or seeded by the user), the ordinary roughing pattern at each, and linking between them. Its documentation is silent on how stock carries between orientations and how they are ordered; we already have the pieces for both.

## What Chipwise already has

- **One stock model.** Adaptive Wavefront takes each level's stock from the judge's rolling stock (#75), so a later orientation sees exactly what earlier ones left.
- **Indexed operations.** An operation with an orientation plans in its index frame (`engine/indexed.rs`, `IndexTemplates`), and the default plan for a rotary bar already roughs at A0 to the axis level and then roughs flats at other indexes (`rotary_plan`).
- **Automatic indexing.** `auto_index::suggest` and `partition` rank fixed orientations by certified coverage and split faces into ordered visits. Today the server can split one operation into one copy per visit (`draft.rs`, "visits").
- **Moves between orientations.** `heights::between_orientations` and the safe cylinder for indexed moves (`HeightSurface::Cylinder`).
- **Tilted axes.** M2's exact probe on any fixed axis (8d1cb731) plus the parked #202 patch let Wavefront plan at angles that are not 0/90/180/270.
- **Warnings.** Stock a pass cannot reach is a located `stockLeft` line, not a refusal.

## Design

A new toolpath kind, "3+2 Roughing", planned by Adaptive Wavefront on any setup whose machine has rotary axes. The steps below say "angle" for the 4-axis case; on a 5-axis machine read "orientation".

1. **Candidate orientations.** On 4-axis: every 15° around the rotary axis, plus the normals of large flat faces perpendicular to it, so flats are hit square. On 5-axis: the normals of large flat faces and a coarse sphere of directions (about 15° apart). Keep only directions the machine reaches within its joint limits (`chipwise-kinematics`).
2. **Choose angles by stock, not by faces.** For each candidate, measure the stock this tool could remove from that direction. That is the standing stock above the part in the index frame, read as level sections the same way Wavefront does, limited to the tool's reach and the depth to the rotary axis. Pick greedily: take the angle that removes the most, subtract it, and repeat until what is left is under a threshold or a cap (default 6 angles). Ties go to angles nearer the previous one. This is the set cover from the Dec 3 note, scored by stock volume instead of face area.
3. **Order.** Sort the chosen angles to minimise total rotation, starting at the one nearest the current A.
4. **Rough each angle.** Run Wavefront in that index frame, with levels from the stock top down to the rotary axis level (or the part), against the carried stock. Each angle is a "visit" of the one operation.
5. **Link.** Between visits, retract to the safe cylinder, turn A, and approach, as indexed operations do now.
6. **Report.** Stock no angle reached becomes one located stockLeft warning per place.

### How to build it, in order

- **Slice 1: user-listed orientations, one operation** (about 1.5 to 2 days). The operation takes a list of orientations: A angles on 4-axis, tool directions on 5-axis. Planning runs one indexed Wavefront plan per angle with carried stock and joins them in one program with index moves. Internally each visit is an indexed sub-plan of the same operation id, reusing today's indexed operation path. This avoids teaching camcore's prepared stream to change axis mid-stream. Test on the bearing block and the shaft: one operation, four angles, no gouge on replay.
- **Slice 2: automatic angles** (about 1 to 1.5 days). Score candidates by removable stock (step 2) and pick and order them. Show the chosen angles in the inspector so the user can pin or remove one (Fusion's semi-automatic mode).
- **Slice 3: any orientation** (needs #202 to land). Directions off the part's X, Y and Z, such as hex flats and 5-axis tilts.
- **Later:** mixing a turning sweep (rotary rough) for round regions with indexed visits for flats, as hyperMILL mixes indexed and simultaneous segments.

### Known risks

- Square-from-round: whole-part side roughs at 90/180/270 failed on Dec 5 ("No load-bounded roughing pass reaches material"). That predates the one-stock-model work and the level fixes, so re-test it first.
- Plan time: four to six Wavefront plans per operation. The rest-roughing profile shows the stock reads and the audit dominate on in-process stock, so M2's speed work matters here too.
- Holding: an index that turns a vise jaw toward the tool must be refused or skipped as a candidate. The candidate scorer has to use the fixture scene.

## Recommendation

Build slice 1 first, on the existing indexed-operation path, so Gardner can try a 3+2 Roughing toolpath on the bearing block within a couple of days. Then add automatic angle choice. Do not start with a camcore stream that changes axis mid-operation; the sub-plan approach gives the same program with much less risk.
