"""Writes the test coupons (mm): small parts with one kind of feature each.

usage: nix develop .#trials -c python cam/fixtures/coupons/make_coupons.py [OUT [NAME ...]]

groove-rail.step - Through rail with an 8 mm mouth, 12 mm groove and slotted stock.
groove-ring.step - Retaining ring inside a 12 mm bore with bored stock.
pocket.step     - 40 x 30 x 10 plate with a closed 20 x 14 x 4 pocket, 3 mm corners.
small-pocket.step - 24 x 18 x 6 plate with a closed 14 x 10 x 2 pocket, 3 mm corners.
holes.step      - 40 x 30 x 10 plate: two 5 mm through holes, a 4.2 x 8 blind hole
                  and a 5 mm through hole with a 9 x 3 counterbore.
dome.step       - 30 x 30 x 10 block with a spherical cap 3 high (20 mm radius).
flip.step       - 40 x 30 x 12 plate with a 16 x 12 x 4 pocket on top and a
                  12 x 10 x 3 pocket underneath.
profile.step    - 36 x 26 x 8 plate with 5 mm corner radii and a 2 mm step along
                  one long edge.
tall-block.step - 40 x 30 x 30 block: a deep outside wall and nothing else.
drilled-plate.step - 40 x 30 x 10 plate with one 5 mm through hole in the middle.
motor-seats.step - Four 6.5 x 3.3 counterbores and one 22.5 x 2.5 seat on a 70 x 70 x 10 plate.
bores.step      - 44 x 30 x 12 plate: a 16 x 6 flat-bottomed bore and a 6 mm
                  through hole with a 14 x 4 counterbore.
blind-hole.step - 40 x 30 x 12 plate with one 5 x 8 flat-bottomed blind hole,
                  which the default job bores with the 3 mm end mill.
underside-pocket.step - pocket.step upside down: a 40 x 30 x 10 plate with the
                  closed 20 x 14 x 4 pocket, 3 mm corners, opening downward.
slots.step      - 40 x 40 x 16 plate with two slots: one 12 mm wide and 11 mm deep,
                  open at one edge and ending square 28 mm in; one closed,
                  6 mm wide, 24 mm long and 4 mm deep with round ends.
split-slot.step - 40 x 24 x 20 block split by a slot 10 wide and 12 deep along X,
                  open at both ends, like bearing-block.step's.
bodies.step     - three solids in one part: drilled-plate.step's plate, a
                  44 x 34 x 12 stock block around it (z -1..11) and a
                  60 x 20 x 5 fixture plate under it (z -6..-1).
blind-hole-moved.step - blind-hole.step with its hole 6 mm along +X, for
                  re-importing a changed model.
angled-hole.step - 40 x 30 x 12 plate with one long top edge cut off by a flat
                  face leaning 30 degrees (4 mm deep along its normal, 9.2 mm
                  wide) and a 5 mm hole square to that face, through to the
                  underside: features for a setup tilted to the model.
tilted-plate.step - drilled-plate.step's plate with a second 5 mm through hole
                  9 mm along its width, turned 30 degrees about X through
                  the middle of its underside: a part modelled off the model
                  axes, whose box and blank are tilted to it.
tilted-pocket.step - 24 x 20 x 6 plate and a closed 16 x 14 x 2 pocket with
                  4 mm corners, both rotated 28 degrees about X.
deep-pocket.step - 50 x 40 x 12 plate with a closed 34 x 24 x 10 pocket, 4 mm
                  corners: its floor lies below the top of the vise jaws.
boss-pocket.step - 50 x 40 x 12 plate with a closed 34 x 24 x 4 pocket, 4 mm
                  corners, and a 6 mm round boss standing to the top of the
                  plate in it, 5 mm and 2 mm off the middle: an island that
                  breaks a floor finish's rows and takes a loop of its own.
deep-boss-pocket.step - deep-pocket.step with an 8 mm round boss standing to
                  the top of the plate in the middle of the pocket: the floor
                  is two 13 mm wide lobes joined by 8 mm necks.
bar-flat.step   - a 12 mm round bar 24 long along +X from the origin with a
                  flat 1.5 deep along its whole -Z side: shaft.step's flat on
                  a bar half its diameter, for rotary work on bar stock.
bar-flat-short.step - bar-flat.step only 8 long, for whole-part rotary
                  roughing that stays quick.
bar-flat-walled.step - bar-flat.step's bar with its flat only from x 8 to
                  x 18, between two end walls: shaft.step's walled flat (#222).
pocket-hole.step - pocket.step with a 6 mm through hole in the middle of the
                  pocket floor: a bore that opens into a recessed floor.
filleted-slot.step - 50 x 30 x 10 plate with one closed slot 10 wide, 33 long
                  and 5 deep whose square ends have 4 mm corner fillets.
chamfered-plate.step - 40 x 30 x 10 plate whose four top edges have a 1 mm
                  45 degree chamfer.
bar-flat-keyway.step - a 12 mm round bar 24 long along +X from the origin with
                  a flat 1 deep on top from X2 to X10 that runs out onto the
                  round each side, and a keyway 3 wide and 1 deep underneath
                  from X14 to X22.
bar-cross-bore.step - a 12 mm round bar 24 long along +X from the origin with a
                  4 mm hole through it along Y at its middle: a turned face, two
                  end faces across the bar and a bore through it, for rotary
                  picks.
dish.step       - 30 x 30 x 8 plate with a spherical dish 4.5 deep (12 mm
                  radius) in its top: a top land around a cavity whose wall
                  is 51 degrees steep at the rim and level at the bottom.
step-holes.step - 40 x 30 x 20 block whose +X half steps down to Z4, 16 below
                  the top: a 6 mm through hole on the step, and on the top a
                  9 mm through hole and a 4.2 x 8 blind hole with a 118
                  degree drill point below its 8 mm.
split-bore.step - bearing-block.step at half size, for rotary work on 23 mm
                  bar along X: an 18 mm square body 24 long with R4 corners
                  split from the top by a slot 8 wide and 9 deep along X, and
                  an 11 mm bore along Y at x 12, z 3 through both blocks.
rot-eccentric.step - a 12 mm collar 3 long along +X from the origin, then an
                  eccentric round 7.6 across centred 2 mm above the axis to
                  x 15: a cam lobe whose distance from the axis runs from 1.8
                  to 5.8, for rotary finishing on 12.4 mm bar.
rot-journal-step.step - a 12 mm bar 12 long along +X from the origin, then an
                  8 mm journal to x 24: two rounds and a square shoulder.
rot-groove.step - a 12 mm bar 24 long along +X from the origin with a groove
                  5 wide and 2 deep around it from x 9.5 to x 14.5: two
                  shoulders facing each other across a 4 mm floor round.
rot-slot.step   - a 12 mm bar 24 long along +X from the origin with a slot 4
                  wide and 3 deep along its whole +Z side: two walls along
                  the axis and a flat floor 3 from it.
bodies-assembly.step - bodies.step written as OpenCascade writes a compound
                  by default: an assembly of one product per solid.
one-part-assembly.step - drilled-plate.step written as build123d's export_step
                  writes a part: an assembly of one product holding it, each
                  with its own unit context.
instances-assembly.step - an assembly of two products: drilled-plate.step's
                  plate placed twice (the second 50 along +X), and a 60 x 20
                  x 5 plate under the first (z -6..-1).
boss-wall-pocket.step - boss-pocket.step's plate and pocket with the 6 mm
                  boss on the pocket's middle line, 1.5 mm from its +Y long
                  wall: a gap no 6 mm cutter fits, so a wall finish trims
                  there and keeps the rest of the wall.

prongs.step - Three 3 mm prongs with 3 mm gaps and a common 5 mm hole.

open-steps.step - Two full-width shelves open toward -Y. The floors
                  at 9.7 and 6.25 mm span 12 and 10 mm respectively.
sloped-rim-slot.step - A 16 x 6 capsule with its floor at local Z5 and an
                  opening on a 15-degree slope rising toward +X from Z12
                  at X0. The entire part is rolled 27 degrees about X.

round-step-hole.step - A 9 mm through hole at the origin crosses the edge
                  of a radius 8 boss centred at X-7, rising from Z6 to Z16.
ramp-hole.step - A 9 mm through hole at the origin in a 30 mm square block
                  whose roof falls 20 degrees toward +X through Z12.

countersink-hole.step - A 9 mm through hole with a 14 mm 90° countersink
                  in a 12 mm thick plate. The pilot starts at Z9.5.

edge-hole.step - A 9 mm hole at the origin breaks through the X2 side
                  of a flat 24 x 30 x 12 plate.
roof-hole.step - The same bore on a spherical roof of radius 13 centred
                  at X-3, bounded by a 17 x 16 blank above Z0.

opposed-bores.step - Two Y-axis through bores with symmetric and unequal
                  counterbores on both sides of a 20 mm plate.

plain-ring.step and seated-ring.step - Concentric through pilots in round
                  blanks, with no seats and with different seats at each end.

Add a coupon at the end of COUPONS when a test needs a feature these and the
cube in ../step-units lack, and commit the STEP file it writes. The STEP
writer numbers each product by its place in the run, so every run writes all
coupons in order and keeps the ones asked for: a rerun then writes the same
bytes, and a new coupon at the end leaves the others unchanged. What the
default job did on each when they were added
(2026-12-07) is in docs/research/2026-12-07-test-speed.md: the pocket's wall
finish and the profile's floor rest cut were switched off by the planner, the
holes job came back blocked, and the dome took minutes to plan.
"""
import math
import os
import re
import shutil
import sys
import tempfile

from OCC.Core.BRepAlgoAPI import BRepAlgoAPI_Common, BRepAlgoAPI_Cut, BRepAlgoAPI_Fuse
from OCC.Core.BRepBuilderAPI import BRepBuilderAPI_Transform
from OCC.Core.BRepPrimAPI import BRepPrimAPI_MakeBox, BRepPrimAPI_MakeCone, BRepPrimAPI_MakeCylinder, BRepPrimAPI_MakeSphere
from OCC.Core.gp import gp_Ax1, gp_Ax2, gp_Dir, gp_Pnt, gp_Trsf, gp_Vec
from OCC.Core.TopLoc import TopLoc_Location
from OCC.Core.IFSelect import IFSelect_RetDone
from OCC.Core.Interface import Interface_Static
from OCC.Core.ShapeUpgrade import ShapeUpgrade_UnifySameDomain
from OCC.Core.BRep import BRep_Builder
from OCC.Core.STEPControl import STEPControl_AsIs, STEPControl_Writer
from OCC.Core.TopoDS import TopoDS_Compound, topods
from OCC.Core.BRepFilletAPI import BRepFilletAPI_MakeChamfer, BRepFilletAPI_MakeFillet
from OCC.Core.TopExp import TopExp_Explorer
from OCC.Core.TopAbs import TopAbs_EDGE
from OCC.Core.GProp import GProp_GProps
from OCC.Core.BRepGProp import brepgprop


def box(cx, cy, z0, lx, ly, h):
    return BRepPrimAPI_MakeBox(gp_Pnt(cx - lx / 2, cy - ly / 2, z0), lx, ly, h).Shape()


def cylinder(cx, cy, z0, r, h):
    return BRepPrimAPI_MakeCylinder(gp_Ax2(gp_Pnt(cx, cy, z0), gp_Dir(0, 0, 1)), r, h).Shape()


def fuse(a, *others):
    for b in others:
        a = BRepAlgoAPI_Fuse(a, b).Shape()
    return a


def cut(a, *others):
    for b in others:
        a = BRepAlgoAPI_Cut(a, b).Shape()
    return a


def unified(shape):
    """Merge the coplanar faces a boolean leaves behind."""
    unify = ShapeUpgrade_UnifySameDomain(shape, True, True, True)
    unify.Build()
    return unify.Shape()


def rounded(cx, cy, z0, lx, ly, r, h):
    """A rectangular prism with rounded vertical corners."""
    corners = [cylinder(cx + sx * (lx / 2 - r), cy + sy * (ly / 2 - r), z0, r, h)
               for sx in (-1, 1) for sy in (-1, 1)]
    return unified(fuse(box(cx, cy, z0, lx - 2 * r, ly, h), box(cx, cy, z0, lx, ly - 2 * r, h), *corners))


def pocket():
    return cut(box(0, 0, 0, 40, 30, 10), rounded(0, 0, 6, 20, 14, 3, 6))


def small_pocket():
    return cut(box(0, 0, 0, 24, 18, 6), rounded(0, 0, 4, 14, 10, 3, 4))


def holes():
    part = box(0, 0, 0, 40, 30, 10)
    part = cut(part, cylinder(-13, -8, -1, 2.5, 12), cylinder(-13, 8, -1, 2.5, 12))
    part = cut(part, cylinder(0, 0, 2, 2.1, 9))
    return cut(part, cylinder(13, 0, -1, 2.5, 12), cylinder(13, 0, 7, 4.5, 4))


def dome():
    radius, height, top = 20.0, 3.0, 10.0
    sphere = BRepPrimAPI_MakeSphere(gp_Pnt(0, 0, top + height - radius), radius).Shape()
    cap = BRepAlgoAPI_Common(sphere, box(0, 0, top, 60, 60, height + 1)).Shape()
    return unified(fuse(box(0, 0, 0, 30, 30, top), cap))


def flip():
    part = box(0, 0, 0, 40, 30, 12)
    return cut(part, rounded(-6, 0, 8, 16, 12, 3, 6), rounded(8, 0, -2, 12, 10, 3, 5))


def profile():
    return cut(rounded(0, 0, 0, 36, 26, 5, 8), box(0, 12, 6, 40, 4, 4))


def tall_block():
    return box(0, 0, 0, 40, 30, 30)


def drilled_plate():
    return cut(box(0, 0, 0, 40, 30, 10), cylinder(0, 0, -1, 2.5, 12))


def bores():
    part = cut(box(0, 0, 0, 44, 30, 12), cylinder(-11, 0, 6, 8, 7))
    return cut(part, cylinder(11, 0, -1, 3, 14), cylinder(11, 0, 8, 7, 5))


def blind_hole():
    return cut(box(0, 0, 0, 40, 30, 12), cylinder(0, 0, 4, 2.5, 9))


def underside_pocket():
    return cut(box(0, 0, 0, 40, 30, 10), rounded(0, 0, -2, 20, 14, 3, 6))


def slots():
    part = box(0, 0, 0, 40, 40, 16)
    part = cut(part, box(-6.5, -8, 5, 29, 12, 12))
    obround = unified(fuse(box(0, 10, 12, 18, 6, 5), cylinder(-9, 10, 12, 3, 5), cylinder(9, 10, 12, 3, 5)))
    return cut(part, obround)


def split_slot():
    return cut(box(0, 0, 0, 40, 24, 20), box(0, 0, 8, 42, 10, 13))


def blind_hole_moved():
    return cut(box(0, 0, 0, 40, 30, 12), cylinder(6, 0, 4, 2.5, 9))


def angled_hole():
    # The face's outward normal leans 30 degrees from +Z toward -Y.
    s, c = math.sin(math.radians(30)), math.cos(math.radians(30))
    normal, across = gp_Dir(0, -s, c), (0, c, s)
    # The plate's highest point along the normal is its edge at y -15, z 12.
    level = 15 * s + 12 * c - 4
    corner = gp_Pnt(-30, -s * level - 40 * across[1], c * level - 40 * across[2])
    above = BRepPrimAPI_MakeBox(gp_Ax2(corner, normal, gp_Dir(1, 0, 0)), 60, 80, 20).Shape()
    part = cut(box(0, 0, 0, 40, 30, 12), above)
    # The hole starts above the middle of the face and runs out of the underside.
    y, z = -11.0, (level - 11 * s) / c
    start = gp_Pnt(0, y - 2 * s, z + 2 * c)
    drill = BRepPrimAPI_MakeCylinder(gp_Ax2(start, gp_Dir(0, s, -c)), 2.5, 20).Shape()
    return cut(part, drill)


def tilted_plate():
    plate = cut(box(0, 0, 0, 40, 30, 10), cylinder(0, 0, -1, 2.5, 12), cylinder(0, 9, -1, 2.5, 12))
    turn = gp_Trsf()
    # Its top then faces 30 degrees from +Z toward -Y, as the angled face does.
    turn.SetRotation(gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0)), math.radians(30))
    return BRepBuilderAPI_Transform(plate, turn, True).Shape()


def tilted_pocket():
    plate = cut(box(0, 0, 0, 24, 20, 6), rounded(0, 0, 4, 16, 14, 4, 4))
    turn = gp_Trsf()
    turn.SetRotation(gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0)), math.radians(28))
    return BRepBuilderAPI_Transform(plate, turn, True).Shape()


def deep_pocket():
    return cut(box(0, 0, 0, 50, 40, 12), rounded(0, 0, 2, 34, 24, 4, 11))


def bodies():
    compound = TopoDS_Compound()
    builder = BRep_Builder()
    builder.MakeCompound(compound)
    for solid in (drilled_plate(), box(0, 0, -1, 44, 34, 12), box(0, 0, -6, 60, 20, 5)):
        builder.Add(compound, solid)
    return compound


def instances_assembly():
    # One plate shape at two places is one product with two instances.
    plate = drilled_plate()
    moved = gp_Trsf()
    moved.SetTranslation(gp_Vec(50, 0, 0))
    compound = TopoDS_Compound()
    builder = BRep_Builder()
    builder.MakeCompound(compound)
    for solid in (plate, plate.Moved(TopLoc_Location(moved)), box(0, 0, -6, 60, 20, 5)):
        builder.Add(compound, solid)
    return compound


def one_part_assembly():
    compound = TopoDS_Compound()
    builder = BRep_Builder()
    builder.MakeCompound(compound)
    builder.Add(compound, drilled_plate())
    return compound


def boss_pocket():
    plate = cut(box(0, 0, 0, 50, 40, 12), rounded(0, 0, 8, 34, 24, 4, 5))
    return unified(fuse(plate, cylinder(5, 2, 0, 3, 12)))


def boss_wall_pocket():
    plate = cut(box(0, 0, 0, 50, 40, 12), rounded(0, 0, 8, 34, 24, 4, 5))
    return unified(fuse(plate, cylinder(0, 7.5, 0, 3, 12)))


def deep_boss_pocket():
    return unified(fuse(deep_pocket(), cylinder(0, 0, 0, 4, 12)))


def bar_flat():
    # Put the cylinder's seam on top, away from the flat.
    axes = gp_Ax2(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0), gp_Dir(0, 0, 1))
    bar = BRepPrimAPI_MakeCylinder(axes, 6, 24).Shape()
    return cut(bar, box(12, 0, -10, 26, 14, 10 - 6 + 1.5))


def bar_flat_walled():
    axes = gp_Ax2(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0), gp_Dir(0, 0, 1))
    bar = BRepPrimAPI_MakeCylinder(axes, 6, 24).Shape()
    return cut(bar, box(13, 0, -10, 10, 14, 10 - 6 + 1.5))


def bar_flat_short():
    axes = gp_Ax2(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0), gp_Dir(0, 0, 1))
    bar = BRepPrimAPI_MakeCylinder(axes, 6, 8).Shape()
    return cut(bar, box(4, 0, -10, 10, 14, 10 - 6 + 1.5))


def bar_flat_keyway():
    # A flat 1 deep on top that runs out onto the round each side, and a
    # keyway 3 wide and 1 deep underneath.
    axes = gp_Ax2(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0), gp_Dir(0, 0, 1))
    bar = BRepPrimAPI_MakeCylinder(axes, 6, 24).Shape()
    return cut(cut(bar, box(6, 0, 5, 8, 14, 2)), box(18, 0, -7, 8, 3, 2))


def bar_cross_bore():
    axes = gp_Ax2(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0), gp_Dir(0, 0, 1))
    bar = BRepPrimAPI_MakeCylinder(axes, 6, 24).Shape()
    bore = BRepPrimAPI_MakeCylinder(gp_Ax2(gp_Pnt(12, -10, 0), gp_Dir(0, 1, 0)), 2, 20).Shape()
    return cut(bar, bore)


def pocket_hole():
    return cut(pocket(), cylinder(0, 0, -1, 3, 12))


def filleted_slot():
    return cut(box(0, 0, 0, 50, 30, 10), rounded(0, 0, 5, 33, 10, 4, 6))


def chamfered_plate():
    plate = box(0, 0, 0, 40, 30, 10)
    chamfer = BRepFilletAPI_MakeChamfer(plate)
    edges = TopExp_Explorer(plate, TopAbs_EDGE)
    while edges.More():
        edge = topods.Edge(edges.Current())
        props = GProp_GProps()
        brepgprop.LinearProperties(edge, props)
        if abs(props.CentreOfMass().Z() - 10) < 1e-9:
            chamfer.Add(1.0, edge)
        edges.Next()
    return chamfer.Shape()


def dish():
    radius, depth, top = 12.0, 4.5, 8.0
    sphere = BRepPrimAPI_MakeSphere(gp_Pnt(0, 0, top - depth + radius), radius).Shape()
    return cut(box(0, 0, 0, 30, 30, top), sphere)


def step_holes():
    part = cut(box(0, 0, 0, 40, 30, 20), box(10, 0, 4, 22, 32, 20))
    part = cut(part, cylinder(10, 0, -1, 3, 6), cylinder(-10, -7, -1, 4.5, 22))
    point = 2.1 / math.tan(math.radians(59))
    tip = BRepPrimAPI_MakeCone(gp_Ax2(gp_Pnt(-10, 7, 12 - point), gp_Dir(0, 0, 1)), 0, 2.1, point).Shape()
    return cut(part, unified(fuse(cylinder(-10, 7, 12, 2.1, 9), tip)))


def split_bore():
    side, length, corner = 18.0, 24.0, 4.0
    body = BRepPrimAPI_MakeBox(gp_Pnt(0, -side / 2, -side / 2), length, side, side).Shape()
    fillet = BRepFilletAPI_MakeFillet(body)
    edges = TopExp_Explorer(body, TopAbs_EDGE)
    while edges.More():
        edge = topods.Edge(edges.Current())
        props = GProp_GProps()
        brepgprop.LinearProperties(edge, props)
        # The four edges along X.
        if abs(props.Mass() - length) < 1e-9:
            fillet.Add(corner, edge)
        edges.Next()
    body = fillet.Shape()
    body = cut(body, box(length / 2, 0, 0, length + 2, 8, side))
    bore = BRepPrimAPI_MakeCylinder(gp_Ax2(gp_Pnt(length / 2, -side / 2 - 1, 3), gp_Dir(0, 1, 0)), 5.5, side + 2).Shape()
    return cut(body, bore)


def bar_x(x0, radius, length, z=0.0):
    """A round along +X, seam on top."""
    axes = gp_Ax2(gp_Pnt(x0, 0, z), gp_Dir(1, 0, 0), gp_Dir(0, 0, 1))
    return BRepPrimAPI_MakeCylinder(axes, radius, length).Shape()


def rot_eccentric():
    return unified(fuse(bar_x(0, 6, 3), bar_x(3, 3.8, 12, z=2)))


def rot_journal_step():
    return unified(fuse(bar_x(0, 6, 12), bar_x(12, 4, 12)))


def rot_groove():
    return cut(bar_x(0, 6, 24), cut(bar_x(9.5, 7, 5), bar_x(9, 4, 6)))


def rot_slot():
    return cut(bar_x(0, 6, 24), box(12, 0, 3, 26, 4, 4))


def motor_seats():
    part = cut(box(0, 0, 0, 70, 70, 10),
               cylinder(0, 0, -1, 8, 12), cylinder(0, 0, 7.5, 11.25, 3))
    for x in (-15.5, 15.5):
        for y in (-15.5, 15.5):
            part = cut(part, cylinder(x, y, -1, 1.7, 12), cylinder(x, y, 6.7, 3.25, 4))
    return part


def prongs():
    return cut(box(0, 0, 0, 18, 20, 15),
               box(0, 4, 3, 20, 16, 3), box(0, 4, 9, 20, 16, 3),
               cylinder(0, 3, -1, 2.5, 17))


def open_steps():
    return cut(box(0, 0, 0, 60, 36, 14),
               box(0, -7.5, 9.7, 62, 23, 5.3),
               box(0, -13.5, 6.25, 62, 11, 8.75))


def sloped_rim_slot():
    slope = gp_Trsf()
    slope.SetRotation(gp_Ax1(gp_Pnt(0, 0, 12), gp_Dir(0, 1, 0)), math.radians(-15))
    trim = BRepBuilderAPI_Transform(box(0, 0, 12, 100, 100, 30), slope, True).Shape()
    slot = unified(fuse(box(0, 0, 5, 10, 6, 15), cylinder(-5, 0, 5, 3, 15),
                        cylinder(5, 0, 5, 3, 15)))
    plate = cut(box(0, 0, 0, 44, 32, 20), trim, slot)
    roll = gp_Trsf()
    roll.SetRotation(gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(1, 0, 0)), math.radians(27))
    return BRepBuilderAPI_Transform(plate, roll, True).Shape()


def round_step_hole():
    plate = fuse(box(0, 0, 0, 32, 30, 6), cylinder(-7, 0, 6, 8, 10))
    return unified(cut(plate, cylinder(0, 0, -1, 4.5, 40)))


def ramp_hole():
    turn = gp_Trsf()
    turn.SetRotation(gp_Ax1(gp_Pnt(0, 0, 12), gp_Dir(0, 1, 0)), math.radians(20))
    above = BRepBuilderAPI_Transform(box(0, 0, 12, 80, 80, 40), turn, True).Shape()
    return unified(cut(box(0, 0, 0, 30, 30, 30), above, cylinder(0, 0, -1, 4.5, 40)))


def countersink_hole():
    axis = gp_Ax2(gp_Pnt(0, 0, 5), gp_Dir(0, 0, 1))
    cone = BRepPrimAPI_MakeCone(axis, 0, 10, 10).Shape()
    return unified(cut(box(0, 0, 0, 30, 30, 12), cone, cylinder(0, 0, -1, 4.5, 40)))


def edge_hole():
    return unified(cut(box(-10, 0, 0, 24, 30, 12), cylinder(0, 0, -1, 4.5, 40)))


def roof_hole():
    dome = BRepPrimAPI_MakeSphere(gp_Pnt(-3, 0, 0), 13).Shape()
    plate = BRepAlgoAPI_Common(box(0, 0, 0, 17, 16, 18), dome).Shape()
    return unified(cut(plate, cylinder(0, 0, -1, 4.5, 40)))


def opposed_bores():
    part = box(24, 10, 0, 48, 20, 24)
    for x, radius, lo, hi in [(12, 3, -1, 21), (12, 8, -1, 3), (12, 6, 16, 21), (12, 5, 14, 21),
                              (36, 3, -1, 21), (36, 6, -1, 2), (36, 6, 18, 21)]:
        axis = gp_Ax2(gp_Pnt(x, lo, 12), gp_Dir(0, 1, 0))
        part = cut(part, BRepPrimAPI_MakeCylinder(axis, radius, hi - lo).Shape())
    return part


def groove(ring):
    # The second solid is the stock after preparing only the access opening.
    blank = box(0, 0, 0, 26, 22, 10)
    if ring:
        stock = cut(blank, cylinder(2, 0, -1, 6, 12))
        part = cut(stock, cylinder(2, 0, 3, 7.5, 3))
    else:
        stock = cut(blank, box(0, 0, 3, 30, 8, 8))
        part = unified(cut(stock, box(0, 0, 3, 30, 12, 3)))
    builder = BRep_Builder()
    compound = TopoDS_Compound()
    builder.MakeCompound(compound)
    for solid in (part, stock):
        builder.Add(compound, solid)
    return compound


def plain_ring():
    return cut(cylinder(0, 0, 0, 14, 12), cylinder(0, 0, -1, 3, 14))


def seated_ring():
    return cut(plain_ring(), cylinder(0, 0, -1, 6, 3), cylinder(0, 0, 9, 7, 4))


COUPONS = {"pocket": pocket, "holes": holes, "dome": dome, "flip": flip, "profile": profile,
           "tall-block": tall_block, "drilled-plate": drilled_plate, "bores": bores,
           "blind-hole": blind_hole, "underside-pocket": underside_pocket,
           "slots": slots, "bodies": bodies, "blind-hole-moved": blind_hole_moved,
           "angled-hole": angled_hole, "tilted-plate": tilted_plate,
           "deep-pocket": deep_pocket, "boss-pocket": boss_pocket,
           "deep-boss-pocket": deep_boss_pocket, "split-slot": split_slot,
           "bar-flat": bar_flat, "bar-flat-walled": bar_flat_walled,
           "bar-flat-short": bar_flat_short, "pocket-hole": pocket_hole,
           "filleted-slot": filleted_slot, "chamfered-plate": chamfered_plate,
           "bar-cross-bore": bar_cross_bore, "bar-flat-keyway": bar_flat_keyway, "dish": dish,
           "step-holes": step_holes, "split-bore": split_bore,
           "rot-eccentric": rot_eccentric, "rot-journal-step": rot_journal_step,
           "rot-groove": rot_groove, "rot-slot": rot_slot,
           "bodies-assembly": bodies, "one-part-assembly": one_part_assembly,
           "instances-assembly": instances_assembly,
           "boss-wall-pocket": boss_wall_pocket, "prongs": prongs, "motor-seats": motor_seats,
           "tilted-pocket": tilted_pocket, "small-pocket": small_pocket,
           "open-steps": open_steps, "sloped-rim-slot": sloped_rim_slot,
           "round-step-hole": round_step_hole, "ramp-hole": ramp_hole,
           "countersink-hole": countersink_hole, "edge-hole": edge_hole,
           "roof-hole": roof_hole, "opposed-bores": opposed_bores,
           "groove-rail": lambda: groove(False), "groove-ring": lambda: groove(True),
           "plain-ring": plain_ring, "seated-ring": seated_ring}

# Coupons written as an assembly, and OpenCascade's write.step.assembly mode for
# each: 2 makes one product per solid of a compound; 1 also wraps a lone solid
# in an assembly product, as build123d writes a part.
ASSEMBLIES = {"bodies-assembly": 2, "one-part-assembly": 1, "instances-assembly": 2}


def write(shape, path, name):
    Interface_Static.SetCVal("write.step.schema", "AP214")
    Interface_Static.SetCVal("write.step.unit", "MM")
    writer = STEPControl_Writer()
    # A compound of solids is written as one product holding every solid,
    # not an assembly of one product per solid, unless the coupon is one.
    Interface_Static.SetIVal("write.step.assembly", ASSEMBLIES.get(name, 0))
    writer.Transfer(shape, STEPControl_AsIs)
    if writer.Write(path) != IFSelect_RetDone:
        raise SystemExit(f"could not write {path}")
    # Keep the header free of the date and host so a rerun writes the same bytes.
    text = open(path).read()
    text = re.sub(r"FILE_NAME\(.*?\);", f"FILE_NAME('{name}','',(''),(''),'make_coupons.py','','');", text, flags=re.S)
    # OpenCascade pads continuation lines. Keep generated STEP text stable across hosts.
    text = re.sub(r"[ \t]+$", "", text, flags=re.M)
    open(path, "w", newline="\n").write(text)


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__))
    wanted = sys.argv[2:] or list(COUPONS)
    unknown = sorted(set(wanted) - set(COUPONS))
    if unknown:
        raise SystemExit(f"unknown coupon: {', '.join(unknown)}")
    with tempfile.TemporaryDirectory() as scratch:
        for name, build in COUPONS.items():
            path = os.path.join(scratch, f"{name}.step")
            write(build(), path, name)
            if name in wanted:
                shutil.copyfile(path, os.path.join(out, f"{name}.step"))
                print(name, os.path.getsize(path), "bytes")
