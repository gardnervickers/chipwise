# Fixed-axis wall finishing

## Status

`NextRegistry::production` plans `wall_finish`. The workbench exposes it as
`wallFinish`. The strategy takes setup-local wall bands from the STEP geometry
resolver and uses the prismatic contour strategy for cutter compensation,
path direction, offsets and tangent leads. The app resolves the tool,
feeds and spindle speed with the wall finishing cutting profile. The first
canonical event starts the spindle clockwise.

### Geometry and settings

- Each band has a top and floor Z, an oriented line-and-arc boundary, and a
  clear side. The cutter runs inside a pocket, outside an island, and toward
  the open side of a shoulder. The shoulder resolver excludes spans that
  continue down the exterior side of the part. Explicit face selections
  must cover each selected connected boundary.
- The planner finishes reachable wall spans and lets the flat end mill leave
  its own radius at tighter concave corners. The workbench lists each corner
  leftover by name, setup location, fillet radius and residual thickness at
  the corner. A band with no surviving offsets is left uncut when another
  band is reachable. The cutter-fit refusal applies when every band is unreachable.
  For small drafts within tolerance, the resolver shifts the low profile toward
  clearance by the measured outward drift. Whole-part clearance checks cover
  profile joins, other levels and faces outside the selection.
- `radial_allowance_mm` starts the finish sequence and defaults to the job
  wall allowance. Passes reduce the allowance to zero with a bounded radial
  increment. The job allowance and resolved finishing stepover bound the
  accepted standing wall stock, with the planning tolerance added during
  certification. `bottom_allowance_mm` defaults to 0.05 mm
  above the floor. Set it to zero to cut to the floor edge. `floor_z_mm` can
  raise the band's depth limit. `spring_passes` accepts zero or one.
- Axial increments respect the programmed stepdown and exposed flute length.
  The same `plasticFinish` preference as contour enables full-depth finishing
  by default on acetal when the tool reaches, subject to an authored stepdown.
  The workbench reports the actual levels, pass count, floor clearance and
  radial stock limit.
- Link clearance uses the incoming snapshot for the entire operation. It
  checks tangent entries and exits, trying a tangent line when an arc
  cannot fit at a cutter-width opening. The cutter approaches through air and
  withdraws clear of incoming stock before transfer. A sweep of the disc
  inside the allowed radial bite tests for buried material. Excess material reports the
  measured standing height, radial intrusion and setup position when the
  stock supplies a witness. Refusals direct the operator to rough first.
  Setup fixture trimming reports the fixtures that leave material behind.

### Verification

The three camcheck coupons have independent stock prep and reference paths.
The rounded pocket exercises concave arcs and an island, the shoulder has
two open risers, and the rectangular pocket leaves four sharp-corner fillets.
The acceptance test replaces the reference finish with the production
strategy while retaining the stock prep and verification gates.
All use a 2 mm flat end mill and a 0.04 mm finish tolerance. The generated
pockets use one axial level per wall. The shoulder uses stepdowns on both
risers. Tests compare canonical paths from one and four Rayon threads.

| Generated coupon | Plan, 1 / 4 threads | Fast L3 gouge | Fast LinuxCNC L4 gouge | Full L3 gouge |
| --- | ---: | ---: | ---: | ---: |
| Rounded pocket and island | 0.073 / 0.048 s | 0.00632 mm | 0 mm | 0.00458 mm |
| Stepped shoulder | 0.0028 / 0.0014 s | 0 mm | 0 mm | 0 mm |
| Sharp rectangular pocket | 0.0079 / 0.0077 s | 0 mm | 0 mm | 0 mm |

The sharp-pocket plan reports a 1 mm fillet radius and 0.414 mm of predicted
material at each corner. Replay checks the straight wall and the residual
along the corner bisector. Fast replays at 0.18 mm measured zero scoped
leftover on the rounded-pocket and shoulder coupons. Full canonical replay
at 0.08 mm measured 0.04000 mm on the pocket wall, 0.03624 mm on the island,
zero on the upper riser and 0.01000 mm on the lower riser. The full pocket gouge witness is just inside the 1.4 mm island
radius, consistent with chord approximation in canonical stock replay. The
cutting and posting gates passed, with zero collisions and stock rapid hits.
The named `upper-riser-jaw` fixture leaves 0.44 mm on the upper riser while
the lower riser passes its leftover gate in full LinuxCNC replay.

The independent fast and full baselines had zero gouge, collisions and
stock rapid hits. Full replay of the enlarged-cutter mutations measured
0.51906 mm of gouge in the pocket coupon and 0.48000 mm at the shoulder.
The excess-allowance mutation left 0.46473 mm on the island. Skipping the
lower riser left 0.48010 mm there. The mutations also fail their expected
verification gates on LinuxCNC replay. `strategies.json` registers all three
coupons under `wall_finish`.

Set `CHIPWISE_ENFORCE_PLAN_BUDGET=1` to enforce the five-second planning
budget for each generated coupon and each default sample wall. Use
`--nocapture` to print the measured times.

### Default jobs on pre-cleared stock

The app test plans each default wall separately using the original STEP
part and setup fixtures. An idealized dexel snapshot retains a slab below
the wall floor to isolate wall geometry and entry from roughing. All
generated paths have cutting motion, an arc lead, and a positive spindle
event before motion. The shoulder operations retain their saved-job IDs
from `495816d7` while cutting only their riser faces.

| Sample and setup | Operation | Outcome | Plan |
| --- | --- | --- | ---: |
| Bracket, top | Finish stepped shoulder Z−11 | Generated, Ø12 mm, two R6 leftovers (2.485 mm each) | 52 ms |
| Bracket, top | Finish stepped shoulder Z−18 | Generated, Ø12 mm | 54 ms |
| Manifold, top | Finish stepped shoulder Z−7 | Generated, Ø12 mm, three open bands | 50 ms |
| Manifold, top | Finish pocket wall Z−16 | Generated, Ø6 mm | 42 ms |
| Manifold, top | Finish island wall Z−23 | Generated, Ø10 mm | 71 ms |
| Manifold, top | Finish pocket wall Z−23 | Generated, Ø6 mm | 209 ms |
| Manifold, bottom | Finish pocket wall Z−9, faces 33–40 | Generated, Ø10 mm | 60 ms |
| Manifold, bottom | Finish pocket wall Z−9, faces 0, 4, 6, 11 | Generated, Ø12 mm | 15 ms |
| Mold, top | No default `wall_finish` operation on `495816d7` | No wall target | — |

The untouched-blank test refuses the Bracket shoulder with `finish_stock`.
The Manifold HTTP test checks that the workbench presents the standing stock
measurement, setup location and roughing instruction and blocks posting.

### Limits

The STEP resolver traces supported planar, coaxial cylindrical and coaxial
conical walls beside resolved horizontal floors. It uses a flat end mill
with computer compensation. A fixed-axis draft may leave the measured
profile variation within tolerance. Draft beyond tolerance and unsupported
wall topology require a different finishing strategy.

The linker tests arc access and the assembly against the incoming stock
throughout. Earlier passes can open clearances that the incoming-stock
check will still decline. A short-flute tool may need neck clearance for
deeper cuts. The verification results are from simulated stock and
LinuxCNC replay.
