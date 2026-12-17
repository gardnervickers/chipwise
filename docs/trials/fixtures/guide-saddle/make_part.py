#!/usr/bin/env python3
"""Generate the guide saddle on the Chipwise flake's trials shell."""

import argparse
from pathlib import Path
import sys

from OCC.Core.BRepAlgoAPI import BRepAlgoAPI_Cut
from OCC.Core.BRepBuilderAPI import BRepBuilderAPI_MakeFace, BRepBuilderAPI_MakePolygon
from OCC.Core.BRepCheck import BRepCheck_Analyzer
from OCC.Core.BRepPrimAPI import BRepPrimAPI_MakeBox, BRepPrimAPI_MakeCylinder, BRepPrimAPI_MakePrism
from OCC.Core.IFSelect import IFSelect_RetDone
from OCC.Core.STEPControl import STEPControl_AsIs, STEPControl_Reader, STEPControl_Writer
from OCC.Core.TopAbs import TopAbs_FACE, TopAbs_SOLID
from OCC.Core.TopExp import TopExp_Explorer
from OCC.Core.gp import gp_Ax2, gp_Dir, gp_Pnt, gp_Vec

TRIAL_TOOLS = Path(__file__).resolve().parents[4] / "cam" / "acceptance" / "trials"
sys.path.insert(0, str(TRIAL_TOOLS))
from make_challenge_part import rounded_prism


def subtract(shape, cutter):
    operation = BRepAlgoAPI_Cut(shape, cutter)
    if not operation.IsDone():
        raise RuntimeError("Open CASCADE could not subtract a saddle feature")
    return operation.Shape()


def polygon_cutter(points, floor):
    profile = BRepBuilderAPI_MakePolygon()
    for x, y in points:
        profile.Add(gp_Pnt(x, y, floor))
    profile.Close()
    face = BRepBuilderAPI_MakeFace(profile.Wire()).Face()
    return BRepPrimAPI_MakePrism(face, gp_Vec(0, 0, 1 - floor)).Shape()


def bore(x, y, floor, diameter):
    axis = gp_Ax2(gp_Pnt(x, y, floor), gp_Dir(0, 0, 1))
    return BRepPrimAPI_MakeCylinder(axis, diameter / 2, 1 - floor).Shape()


def build():
    part = BRepPrimAPI_MakeBox(gp_Pnt(0, 0, -16), 120, 82, 16).Shape()

    # Two independent guide recesses, with different wall angles and outlets.
    # Extending the outlines past the part leaves the actual outlets at the blank faces.
    western_bay = [(-7, 36), (25, 37), (50, 43), (53, 52), (44, 65), (18, 67), (-7, 74)]
    south_channel = [(53, -8), (78, -8), (96, 21), (91, 32), (71, 34), (61, 23)]
    part = subtract(part, polygon_cutter(western_bay, -4))
    part = subtract(part, polygon_cutter(south_channel, -6.5))

    # Independent rounded seat, central raised locating boss, and shallow key seat.
    seat = rounded_prism(92, 59, -7, 43, 32, 5, 8)
    seat = subtract(seat, bore(92, 57, -8, 14))
    part = subtract(part, seat)
    part = subtract(part, rounded_prism(92, 57, -2, 10, 5, 2, 3))

    for x, y in ((13, 13), (36, 13), (109, 12), (64, 73)):
        part = subtract(part, bore(x, y, -17, 5.5))
        part = subtract(part, bore(x, y, -3.5, 10))
    return part


def count(shape, kind):
    explorer = TopExp_Explorer(shape, kind)
    total = 0
    while explorer.More():
        total += 1
        explorer.Next()
    return total


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()

    part = build()
    writer = STEPControl_Writer()
    if writer.Transfer(part, STEPControl_AsIs) != IFSelect_RetDone:
        raise RuntimeError("Could not transfer the saddle to STEP")
    if writer.Write(str(args.output)) != IFSelect_RetDone:
        raise RuntimeError("Could not write the STEP file")
    reader = STEPControl_Reader()
    if reader.ReadFile(str(args.output)) != IFSelect_RetDone or reader.TransferRoots() != 1:
        raise RuntimeError("Could not read the exported STEP file")
    imported = reader.OneShape()
    if count(imported, TopAbs_SOLID) != 1 or not BRepCheck_Analyzer(imported).IsValid():
        raise RuntimeError("The exported STEP must contain one valid solid")
    print(f"{args.output}: one valid solid, {count(imported, TopAbs_FACE)} faces")


if __name__ == "__main__":
    main()
