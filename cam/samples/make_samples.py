"""Writes the three Chipwise acceptance-test parts (mm).

bracket.step  - sensor bracket, one setup + profile: stepped shoulders, open slot,
                counterbored + plain + small (tap drill) holes, rounded outer
                profile, chamfered top edges, narrow 6 mm slot.
manifold.step - two-sided valve manifold: deep pocket with an island boss,
                tight 3 mm corner radii, thin wall, holes on top and bottom,
                bottom pocket, side-open step.
mold.step     - mold/cavity insert: freeform-ish 3D surfaces: filleted dome
                boss, spherical recess, drafted pocket, filleted floor edges.
shaft.step    - 24 mm round bar along X for rotary work: a wrapped pocket with
                radial walls, a flat on the opposite side and a cross hole.
shaft-groove.step - the shaft with a groove all the way around (a test fixture).
lobe.step     - a cam: an eccentric lobe between two 24 mm journals (a test fixture).
bearing-block.step - a square bearing block from round bar for rotary work: two
                bearing seats with a slot between them, mounting holes beneath.
"""
import math, sys, os
from build123d import *

# Usage: make_samples.py OUT [NAME ...] writes every sample, or only NAME.
out = sys.argv[1] if len(sys.argv) > 1 else "."
BOT = (Align.CENTER, Align.CENTER, Align.MIN)

def bracket():
    L, W, T = 120, 80, 25
    p = extrude(RectangleRounded(L, W, 8), amount=T)
    # stepped shoulders: lower the right end to 15, then a further step to 8
    p -= Pos(45, 0, 15) * Box(30, W + 2, 20, align=BOT)
    p -= Pos(55, 0, 8) * Box(10, W + 2, 20, align=BOT)
    # open slot from left edge, 12 wide, 10 deep, 30 long
    p -= Pos(-60 + 15, 0, T - 10) * Box(30 + 2, 12, 20, align=BOT)
    # narrow slot 6 wide, 4 deep, 40 long
    p -= Pos(0, 25, T - 4) * extrude(SlotCenterToCenter(34, 6), amount=10)
    # counterbored holes M8: 9 thru, 15 cbore 8 deep
    for x, y in ((-30, -25), (10, -25)):
        p -= Pos(x, y, -1) * Cylinder(4.5, T + 2, align=BOT)
        p -= Pos(x, y, T - 8) * Cylinder(7.5, 10, align=BOT)
    # tap-drill holes M5 (4.2) 12 deep on the 15 mm shoulder
    for y in (-20, 0, 20):
        p -= Pos(38, y, 15 - 12) * Cylinder(2.1, 13, align=BOT)
    # plain 6.0 thru holes on the 8 mm step
    for y in (-25, 25):
        p -= Pos(55, y, -1) * Cylinder(3, 12, align=BOT)
    # round pocket 20 dia 6 deep
    p -= Pos(-25, 15, T - 6) * Cylinder(10, 10, align=BOT)
    # chamfer top outer edges at full height
    top = p.edges().filter_by_position(Axis.Z, T - 0.01, T + 0.01).filter_by(GeomType.LINE)
    outer = [e for e in top if abs(abs(e.center().Y) - W / 2) < 0.01]
    if outer:
        p = chamfer(outer, 1.0)
    return p

def manifold():
    L, W, T = 100, 70, 40
    p = Box(L, W, T, align=BOT)
    # deep pocket 60x40x22 with 3mm corners and an island boss
    p -= Pos(-10, 0, T - 22) * extrude(RectangleRounded(56, 40, 3), amount=30)
    p += Pos(-10, 0, T - 22) * Cylinder(8, 16, align=BOT)          # island, top 6 below surface
    p -= Pos(-10, 0, T - 22) * Cylinder(3, 30, align=BOT)          # hole through island
    # thin wall: small pocket right of the big one leaves a 2.5 mm wall
    p -= Pos(32.5, 0, T - 15) * extrude(RectangleRounded(14, 30, 3), amount=20)
    # top holes 6.8 (M8 tap) 20 deep
    for x, y in ((-44, -29), (-44, 29), (44, -29), (44, 29)):
        p -= Pos(x, y, T - 20) * Cylinder(3.4, 21, align=BOT)
    # bottom: pocket 50x30x8, 4 corner holes 5 dia 10 deep, a 12 dia cross port
    p -= Pos(0, 0, -1) * extrude(RectangleRounded(50, 30, 5), amount=9)
    for x in (-40, 40):
        for y in (-25, 25):
            p -= Pos(x, y, -1) * Cylinder(2.5, 11, align=BOT)
    # side-open step on the +Y edge
    p -= Pos(0, W / 2 - 4, T - 6) * Box(L + 2, 8 + 0.01, 10, align=BOT)
    return p

def mold():
    L, W, T = 110, 80, 35
    p = Box(L, W, T, align=BOT)
    # lower the left half to 25 leaving a dome boss
    p -= Pos(-L / 4, 0, 25) * Box(L / 2 + 0.01, W + 2, 20, align=BOT)
    dome = Pos(-28, 0, 25) * Cylinder(16, 6, align=BOT)
    dome = fillet(dome.edges().filter_by_position(Axis.Z, 30.9, 31.1), 5.5)
    p += dome
    p = fillet(p.edges().filter_by(GeomType.CIRCLE).filter_by_position(Axis.Z, 24.9, 25.1), 2)
    # spherical recess on the right half
    p -= Pos(25, 10, T + 6) * Sphere(14)
    # drafted pocket 30x24 at top, 12 deep, 8 deg draft
    sk = Pos(30, -22, T) * RectangleRounded(30, 16, 4)
    pocket = extrude(sk, amount=-12, taper=8)
    p -= pocket
    try:
        floor = p.edges().filter_by_position(Axis.Z, T - 12.01, T - 11.99)
        p = fillet(floor, 2)
    except Exception as e:
        print("floor fillet skipped", e)
    return p

def shaft():
    """A round bar for rotary work, axis along X through the origin."""
    R, L = 12, 60
    p = Rot(0, 90, 0) * Cylinder(R, L, align=BOT)
    # wrapped pocket: 20 long, 40 degrees wide, floor 2 below the surface,
    # with radial walls; centred on the +Z side at x 10..30
    half = math.radians(20)
    reach = 2 * R
    wedge = Plane.YZ * Polygon(
        (0, 0),
        (-reach * math.sin(half), reach * math.cos(half)),
        (reach * math.sin(half), reach * math.cos(half)),
        align=None,
    )
    wedge = Pos(10, 0, 0) * extrude(wedge, amount=20, dir=(1, 0, 0))
    shell = Rot(0, 90, 0) * (Cylinder(R + 1, L, align=BOT) - Cylinder(R - 2, L, align=BOT))
    p -= wedge & shell
    # a flat on the -Z side, 1.5 deep, x 36..56, for an indexed facing
    p -= Pos(46, 0, -R + 1.5) * Box(20, 2 * R + 2, 10, align=(Align.CENTER, Align.CENTER, Align.MAX))
    # a 5 mm cross hole along Y through the flat region at x 46
    p -= Pos(46, 0, 0) * Rot(90, 0, 0) * Cylinder(2.5, 2 * R + 2)
    return p

def shaft_groove():
    """The shaft with a groove all the way around, x 3..8, floor 1.5 below
    the surface. A test fixture: a 3-axis plan cannot finish the groove, so
    the opening sample leaves it out."""
    R = 12
    p = shaft()
    p -= Pos(3, 0, 0) * Rot(0, 90, 0) * (Cylinder(R + 1, 5, align=BOT) - Cylinder(R - 1.5, 5, align=BOT))
    return p

def lobe():
    """A cam: an eccentric lobe 30 long, a 9 mm radius cylinder 2 mm off the
    X axis, between two 24 mm journals on the axis. A test fixture for
    rotary roughing and finishing."""
    journal = Rot(0, 90, 0) * Cylinder(12, 5, align=BOT)
    lobe = Pos(5, 2, 0) * Rot(0, 90, 0) * Cylinder(9, 30, align=BOT)
    return journal + lobe + Pos(35, 0, 0) * journal

def bearing_block():
    """A bearing block for rotary work, axis along X through the origin: a
    36 mm square body 90 long with R8 corners, cut from 46 mm round bar.
    Two seats for 6000 bearings (26 mm, 8 deep) at x 20 and 70 on the +Z
    face with a 10 mm bore through each for the shaft, a slot 12 wide, 18
    long and 8 deep between them, and two drilled 5 mm mounting holes 10
    deep on the -Z face."""
    S, L, R = 36, 90, 8
    body = Pos(L / 2, 0, 0) * Box(L, S, S)
    body = fillet(body.edges().filter_by(Axis.X), R)
    top = S / 2
    for x in (20, 70):
        body -= Pos(x, 0, top) * Cylinder(13, 8, align=(Align.CENTER, Align.CENTER, Align.MAX))
        body -= Pos(x, 0, 0) * Cylinder(5, S + 2)
    body -= Pos(L / 2, 0, top) * Box(18, 12, 8, align=(Align.CENTER, Align.CENTER, Align.MAX))
    # drilled: a 118 degree point below 10 mm of full diameter
    tip = 2.5 / math.tan(math.radians(59))
    for x in (8, 82):
        body -= Pos(x, 0, -top) * Cylinder(2.5, 10, align=BOT)
        body -= Pos(x, 0, -top + 10) * Cone(2.5, 0, tip, align=BOT)
    return body

for name, fn in (("bracket", bracket), ("manifold", manifold), ("mold", mold), ("shaft", shaft),
                 ("shaft-groove", shaft_groove), ("lobe", lobe), ("bearing-block", bearing_block)):
    if len(sys.argv) > 2 and name not in sys.argv[2:]:
        continue
    part = fn()
    path = os.path.join(out, f"{name}.step")
    export_step(part, path)
    bb = part.bounding_box()
    print(name, round(part.volume, 1), bb.size, part.is_valid)
