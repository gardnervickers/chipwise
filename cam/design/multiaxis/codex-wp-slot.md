# Straight slot milling

## Status

Implemented as `slot` in the production registry on base `c0e16780`.
The workbench uses the slotting cutting-data profile and exposes stepdown,
stepover, wall and floor stock to leave, depth limit, and chip clearance.
Existing round slot IDs are stable. Saved jobs with the former pocket floor
keep that operation and its settings.

## Correctness

The planner uses the active operation frame, a fixed axis, and a flat end
mill. STEP recognition accepts proven semicircular caps, an elongated
square-ended slot at the part perimeter, and elongated closed slots with
proved corner fillets. The resolver supplies the local rim, floor, width
and end shapes. Inaccessible end corners produce setup-local leftover
witnesses with the cutter radius and remaining stock, using the same
readiness and verification reporting as wall finishing.

Each level removes at most the programmed slotting stepdown. A tool that
fills the width within planning tolerance cuts on the centreline. A closed
slot enters at the centre of the runway with a 3° ramp that reverses along
the runway as needed. An open slot enters axially in air beyond the actual
stock enclosure and feeds through the mouth at depth.

With a narrower tool, the initial spine opens one full-width track at
slotting feed. Successive climb tracks expand its swept footprint by a
bounded radial increment, then remove the reserved rough wall stock in
the same layer. The square-end increment reserves the diagonal change
at its corners. This uses the straight slot's exact compensated geometry
for the side tracks and its end caps. General pocket adaptive planning
would introduce stock-section offsets and seeded traversal for a region
with one known runway and a nested family of tracks. Authored wall and
floor allowances define the final envelope.

The linker certifies the first layer against incoming stock and replays
each accepted piece before certifying the next. It uses
`FinishStockLimits` to bound engagement from the tip into the cutter
footprint. Material already removed by an earlier operation is absent from
those snapshots. This assumes removal-only machining in documented
operation order, fixed workholding, and an incoming stock model aligned to
the part. Path checks are limited by the stock model and planning
tolerance. Fixed geometry and assembly checks also cover the part,
fixtures, and non-cutting tool surfaces.

Each layer withdraws to the full retract surface before the next piece.
Where a closed slot starts in the preceding flat cutter's terminal
column, the linker can certify the fed return from that surface using
the prior cut and a fresh assembly and scene check. The descent through
new material remains a ramp. Fixture clipping can split the pattern.
Each resulting piece needs its own certified approach and departure, and
the reported fixture name identifies the retained material.

The spindle event precedes motion. LinuxCNC uses the shared checked path
control. Eligible planar blends reserve their deviation within the post
tolerance and use bounded G64 P with Q0. Ramps, transfers, and unproved
junctions use G61. The post and replay assume the programmed setup, tool,
and controller model.

## Availability and safeguards

The app refuses a cutter that exceeds the allowed width or flute reach,
unknown end geometry, a floor above the allowed cutting range, or an
uncertified clearance or stock load. Open geometry requires a clear
in-plane access corridor through the mouth to the stock exterior. A
fixture can limit reachable material and leave a named remainder. The
limits and generated depths are available in the operation readouts.

## Chip evacuation

A closed slot qualifies for E4 once its cut is deeper than 2.5 cutter
diameters below the rim. Deep centreline traversals provide intermediate
stations for the shared timed chip evacuation. Each stroke feeds up above
the rim and stock and returns in the same cleared column after the
assembly and fixed scene checks. The option defaults on for qualifying
cuts. The operation and setup sheet report the depth, its ratio to cutter
diameter, and the actual number of withdrawals.

## Verification

Set `CHIPWISE_ENFORCE_PLAN_BUDGET=1` to enforce a five-second budget for
each generated slot. The production tests exercise default stock and
fixtures in the default job order.

| Default sample | Slot | Result | Plan |
|---|---|---|---:|
| Bracket | 6 × 4 × 40 mm, closed | Generated with a Ø6 mm end mill | 982 ms |
| Bracket | 12 × 10 × 31 mm, open | Generated with a narrower cutter and two end-corner leftovers | 554 ms |
| Manifold | — | No default slot target | — |
| Challenge 16653068502039449290 | 10 × 4 × 23 mm, closed with R4 corners | Generated | 218 ms |

Three independent camcheck coupons exercise a tool-width closed slot, an
open slot with a narrower tool, and a deep closed slot with E4
withdrawals. Each has two mutations. The acceptance tests replace the
reference cutting paths with the production pattern, check repeatability
across one and four Rayon threads, and verify canonical and LinuxCNC
replay against the same gates.

| Generated coupon | Plan, 1 / 4 threads | Full L3 gouge / scoped leftover | Full LinuxCNC L4 gouge / scoped leftover |
|---|---:|---:|---:|
| Closed, Ø2 mm at tool width | 27 / 13 ms | 0 / 0 mm | 0 / 0 mm |
| Open, 3 mm wide with Ø2 mm tool | 36 / 21 ms | 0 / 0.00031 mm | 0 / 0 mm |
| Deep closed, 6.25 mm deep with Ø2 mm tool | 205 / 87 ms | 0.00021 / 0 mm | 0.00021 / 0 mm |

Fast L3 and L4 reported zero gouge and scoped leftover for all three
generated paths. Both tiers reported zero collisions and stock rapid
hits. The deep generated path made three fed chip withdrawals. The
prepared open coupon's full L4 replay removed 14.123 mm³ of residual
material and passed the gouge and collision gates. A named keepout on
the open coupon left material at the affected wall and preserved the
opposite wall's gate. These checks use simulated and posted replay.
