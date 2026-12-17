# Four-axis shop trials

Use a fresh job per part. Dimensions are in mm. A rotates about X and the chuck is on the left. These are simulated workholding scenarios. Preserve grip stock, model the chuck and check tool and holder access. Record anything the workbench cannot express. No machine run or separation cut is requested.

## [Selector](rotary-selector.step)

Start with Ø42 aluminum bar, 76 of modeled length and 25 extra on the left for 10 of grip and 15 of clearance. Leave the journals and end faces alone. Machine both 22 × 22 pockets with R5 corners centered at X23. Their flat floors are 15 from the axis, 120° apart. The remaining recess spans X44–64 and 80° about the top, with a cylindrical floor at radius 18. Check that both flat floors stay planar and the sector keeps constant radius between its radial walls.

## [Distributor](rotary-distributor.step)

Use the same blank and grip. Cut two 120° sectors with radius 17 floors, X12–34 and X42–64, centered at 45° and 225° measured around +X from +Z. The first crosses the zero angle. Preserve the full-diameter land between them. Compare the two cuts after translating and rotating one into the other's frame. Check for reversals, missed limits and a long way around the seam.

## [Carrier](rotary-carrier.step)

Start with 32 square aluminum stock, 92 long with additional grip stock as required by the simulated fixture. Retain the two full section end pads and all four modeled bridges. The component spans X24–68, 28 across Y and 24 across Z. Cut the three recessed faces and relieve both ends around the bridges. Assess the side and underside access before removing surrounding material. Each 12-wide relief has two bridges centered at Y±7 and Z0 with a 4 × 2 waist and R2.25 roots. Check for a continuous connection to each end pad and clearance between tabs. Leave separation to a later operation. Tab strength and fixture suitability have not been validated.

## [Bridge](rotary-bridge.step)

Use the Carrier blank and grip. This control removes the pockets and rotates the component about X by 90°. Keep the two full-size end pads and all four tabs, now centered at Z±7 and Y0. The center bar spans X24–68, 24 across Y and 28 across Z. Clear the two 12-wide reliefs from opposing sides, retaining the 2 × 4 waists and R2.25 roots. Inspect the middle gap and both outside gaps on each end. Compare the access and picking effort with Carrier. Leave the pads attached.

[Generator](rotary.py) uses build123d and checks single-solid STEP round trips. Keep the supplied STEP files with their saved jobs because regenerating can change file identity.

## First workbench run, 2026-12-17

Two UI-only operators used the generic A table. Checks below use the displayed tool-tip segments in the workpiece frame. Rotate the indexed tips by the reported A angle before comparing depths. For a wrapped floor, compare radius in YZ and unwrap atan2(−Y, Z) about each sector center. Extents use endpoints within 0.01 mm of the deepest tip. These checks describe the paths, not surface tolerance, posted axis travel or workholding strength.

- Selector took 6:41. A0 and A−120° both reached 15.005 with matching bounds at zero allowance. The 4 mm tool reached R18 on the sector. Replay warned of 183.9% peak tip feed relative to plan.
- Distributor took 3:41. The two picks each yielded a single R17 path with cutter centers spanning ±52.247° around their respective centers, including the crossing at zero. Replay warned of 189.7% and 187.7% peak feed. Both round jobs showed edge remnants. Check feed against decoded motion and actual move type before drawing conclusions about cutting speed.
- Carrier reached local heights 6.2 and 9.2 on two indexed roughing operations. A through-gap offered no pocket pick. An open edge preview targeted the grip side and was discarded.
- Bridge reproduced difficulty selecting the relief without recesses. The two directions of a pad-edge chain gave different empty results with a 4 mm tool. A single edge alone does not bound the gap. Check explicit multi-edge boundaries separately from whole-model reach.
- Setup conversion retained a vise in a chuck setup on Distributor. The operator had to return to three-axis mode to clear it. On Carrier the workholding summary reported support while the seat source was unresolved.

Bridge follow-up worked with Setup Model and a numeric rectangle at A90°. The operator entered X−24…−12 and Y−16…16 with tool center on the boundary. The actual work-coordinate part bounds were X−93…−1, putting the intended relief at X−25…−13. The preview was localized but the rectangle was shifted by 1 mm. The operation reported stock outside reach. Use the actual pad faces as references for a repeat and inspect both sides before accepting the relief.

## Follow-up checks, 2026-12-17

After the blind trial, open a saved job with its original STEP file. To reproduce the posted motion from the repository root in the development shell, choose `distributor` or `bridge` and use a fresh output directory.

```sh
part=distributor
base=cam/acceptance/trials/parts
out=$(mktemp -d)
cargo run --locked --profile quick -p chipwise-cam-server --bin chipwise-cam -- \
  post "$base/rotary-$part.step" --job "$base/replays/rotary-$part.chipwise.json" \
  --out "$out/$part.ngc"
```

### Wrapped feeds and transfers

The original peak warnings arose when replay stretched a short move's triangular velocity profile across the requested block duration. Keeping the available acceleration and solving for the lower peak removed the spurious peaks. On the original Selector and Distributor jobs all coordinates matched. Only 2 of 708 and 8 of 4,486 inverse-time feed words changed, adding 0.125 and 0.207 ms respectively. Controller blending remains unchecked.

An initial fresh Distributor trial required two operations. Local inspection also rejected both floors because it charged the whole path to the section budget. Counting relevant rays allowed both sections to render. A sufficiently dense close-up can still reach the work limit.

### [Distributor operator job](replays/rotary-distributor.chipwise.json)

A second operator started blank, using only the workbench. They picked two separate floor face sets in one Wrapped Pocket, chose a T10 Ø6 R1 bull nose and set stock accuracy to Fine. The operator accepted the controls and path for CAM review. Inspection showed a continuous floor at zero and local corner remnants. The workbench now distinguishes floor and reference radii, exposes wall stock and explains length limits imposed by chuck placement.

| Trial | Spindle (rpm) | Cut (mm/min) | Ramp (mm/min) | Stepdown (mm) | Stepover (mm) | Estimate |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Starting recipe | 6,000 | 600 | 150 | 3 | 0.9 | 5:14 |
| Operator edit | 14,000 | 1,250 | 290 | 4 | 1.5 | 2:02 |

These are simulation inputs. The operator also reported briefly duplicating the setup after changing machines and having to confirm some quick numeric edits with Enter.

Independent check of the saved job's posted linear XYZA blocks, G54 at the exposed end on the rotary axis, model X76. Sample each segment at intervals of at most 0.08 mm of combined linear and outer-surface rotary travel. Inverse-rotate material points into the tool frame. At height h above the tip, the T10 cutting radius is 2 + √(1 − (1 − h)²) for 0 ≤ h ≤ 1, then 3 mm. The radial floor and four walls of each sector are known from the drawing.

- At R17.02, test a 0.1 mm × 0.25° grid at least 3.35 mm from the walls. Both sectors reached all 59,670 samples each. Expanding the grid to within 0.5 mm of the walls counts the corner blend and leaves 14,120 of 97,860 samples unreached in each sector. The smallest sampled tip radius was 16.993 mm.
- At 0.35 mm inside each wall, sample radii 18.05 through 20.95 every 0.1 mm. Keep 3.35 mm clear of the adjoining walls. All 20,940 samples per sector were reached. Maximum sampled axial leave was 0.308 mm. Changing only Leave on walls from 0.30 to 0.15 mm moved that maximum to 0.158 mm. These checks exclude the cutter-radius corners and blend into the floor.
- The two cutting envelopes stayed on their own sides of the central land. The 171.19° index between them occurred at Z98.3883 mm. The floor samples include the sector crossing zero.

### [Bridge engineering control](replays/rotary-bridge.chipwise.json)

The earlier Bridge trials omitted the STEP occurrence's 90° rotation about X. Discard those results. In document coordinates, points (18, 0, ±7) are in the tabs and (18, ±7, 0) are in free space. Jobs authored against the unplaced solid must be recreated.

The control uses two picked end faces per relief and repeats both pairs at A90° and A270°. G54 is at model X93. With the Ø4 flat end mill, the posted feeds cross the three gap centers at X18 and X74, Z−13, 0 and 13 in model coordinates. One direction reached the midplane and the other went 0.2 mm past. For each linear block reaching the 2 mm waist, compare its projected cutter disk with the straight tab sides and the R2.25 root fillets. Both endpoints stayed on the same side of each tab, within the convex region clear of its rounded roots. The smallest waist clearance was 0.347 mm. The pads remain attached. This check covers relief access and tab retention only. The center bar still needs finishing.

Both jobs are review inputs. The checks assume nominal geometry and linear interpolation between decoded endpoints. They do not verify machine travel without measured offsets, initial axis position, controller-managed M6/G28, blending, cutting loads, tab strength or workholding.

## Automatic holding tabs

Open [drilled-plate.step](../../../fixtures/coupons/drilled-plate.step) with each saved job below. The 40 × 30 × 10 mm plate has no modeled tabs. These trials isolate separation, so the center hole is intentionally unmachined. All three use a 4 mm flat end mill, a 2 mm maximum stepdown and **2D Contour → Geometry → Holding tabs**. The requested bridges are 3 mm wide and 2 mm thick.

| Job | Blank (mm) | Expected remaining material |
| --- | --- | --- |
| [Window](replays/window-tabs.chipwise.json) | 66 × 56 × 10 | Four bridges join the plate to its surrounding frame at the underside. |
| [Rotary ends](replays/rotary-end-tabs.chipwise.json) | 72 × 30 × 10 | Two open guides at A0° and A180° leave two bridges on each end at Y ±7.5. Extending each end of the cut by 6 mm keeps the same spacing. |
| [Rotary window](replays/rotary-window-tabs.chipwise.json) | 66 × 56 × 10 | Opposing closed profiles leave five centered bridges. Each cut overlaps the midplane by 0.25 mm. The odd count exposes a pattern that changes phase after indexing. |

Check the final stock at model X ±22 along Y and, for the closed profiles, at Y ±17 along X. The window bridges span model Z 0–2 and the rotary bridges span Z 4–6. A rectangular bridge needs a 7 mm tool-center plateau for a 4 mm cutter to leave 3 mm of material. The [stock regression](../../../../crates/chipwise-cam/tests/centered_tabs.rs) counts the intervals on both sides of the bridge midplane and probes above and below them where stock exists.

The rotary examples use an X axis through model (0, 0, 5). Both indexed operations are explicit. Keep the projected guides, physical side, cutter and tab settings matched when editing. Inspect the final stock after any other operations. The jobs omit real fixtures and provide no evidence of grip, bridge strength, machine travel or controller behavior.
