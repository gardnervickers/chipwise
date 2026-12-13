"""Write tapered pocket coupons and a straight-wall control."""
import math
import pathlib
import sys

from OCC.Core.BRepAlgoAPI import BRepAlgoAPI_Cut
from OCC.Core.BRepBuilderAPI import BRepBuilderAPI_MakeEdge, BRepBuilderAPI_MakeWire
from OCC.Core.BRepCheck import BRepCheck_Analyzer
from OCC.Core.BRepOffsetAPI import BRepOffsetAPI_ThruSections
from OCC.Core.BRepPrimAPI import BRepPrimAPI_MakeBox, BRepPrimAPI_MakeCone, BRepPrimAPI_MakeCylinder
from OCC.Core.GC import GC_MakeArcOfCircle
from OCC.Core.gp import gp_Ax2, gp_Dir, gp_Pnt
from OCC.Core.IFSelect import IFSelect_RetDone
from OCC.Core.STEPControl import STEPControl_AsIs, STEPControl_Writer


def write_pocket(blank, pocket, path):
    cut = BRepAlgoAPI_Cut(blank, pocket)
    assert cut.IsDone()
    part = cut.Shape()
    assert BRepCheck_Analyzer(part).IsValid()
    writer = STEPControl_Writer()
    assert writer.Transfer(part, STEPControl_AsIs) == IFSelect_RetDone
    assert writer.Write(str(path)) == IFSelect_RetDone


def rounded_wire(width, height, radius, z):
    x, y = width / 2.0, height / 2.0
    cx, cy = x - radius, y - radius
    diagonal = radius / math.sqrt(2.0)
    wire = BRepBuilderAPI_MakeWire()
    point = lambda xy: gp_Pnt(*xy, z)
    vertices = [
        (x, -cy), (x, cy), (cx, y), (-cx, y),
        (-x, cy), (-x, -cy), (-cx, -y), (cx, -y),
    ]
    midpoints = [
        (cx + diagonal, cy + diagonal), (-cx - diagonal, cy + diagonal),
        (-cx - diagonal, -cy - diagonal), (cx + diagonal, -cy - diagonal),
    ]
    for i, start in enumerate(vertices):
        a, b = point(start), point(vertices[(i + 1) % len(vertices)])
        if i % 2 == 0:
            edge = BRepBuilderAPI_MakeEdge(a, b)
        else:
            arc = GC_MakeArcOfCircle(a, point(midpoints[i // 2]), b)
            edge = BRepBuilderAPI_MakeEdge(arc.Value())
        wire.Add(edge.Edge())
    assert wire.IsDone()
    return wire.Wire()


output = pathlib.Path(sys.argv[1])
output.mkdir(parents=True, exist_ok=True)
for filename, floor_radius in [("wide-draft.step", 9.0), ("pinched-draft.step", 2.0)]:
    # The part occupies Z=[0,16]. The cavity extends to Z=17
    # so the subtraction opens without a coincident face.
    blank = BRepPrimAPI_MakeBox(gp_Pnt(-21, -18, 0), 42, 36, 16).Shape()
    axis = gp_Ax2(gp_Pnt(0, 0, 5), gp_Dir(0, 0, 1))
    pocket = BRepPrimAPI_MakeCone(axis, floor_radius, 13.0, 12).Shape()
    write_pocket(blank, pocket, output / filename)

# Straight comparison of the wide circular draft: same box, floor,
# and 9 mm floor radius, with a vertical wall.
blank = BRepPrimAPI_MakeBox(gp_Pnt(-21, -18, 0), 42, 36, 16).Shape()
axis = gp_Ax2(gp_Pnt(0, 0, 5), gp_Dir(0, 0, 1))
pocket = BRepPrimAPI_MakeCylinder(axis, 9.0, 12).Shape()
write_pocket(blank, pocket, output / "straight-pocket.step")

# A 48 × 42 × 18 block, bottom pocket opening 24 × 17 at Z5 with
# radius 3.25 corners. A 3.5 mm outward normal offset at Z19 creates
# the uniform draft and retains four straight walls and four rounded corners.
blank = BRepPrimAPI_MakeBox(gp_Pnt(-24, -21, 0), 48, 42, 18).Shape()
loft = BRepOffsetAPI_ThruSections(True, True)
loft.AddWire(rounded_wire(24, 17, 3.25, 5))
loft.AddWire(rounded_wire(31, 24, 6.75, 19))
loft.Build()
assert loft.IsDone()
write_pocket(blank, loft.Shape(), output / "rounded-draft.step")
