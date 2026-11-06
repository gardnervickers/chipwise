"""Writes two-sided-block.step: a 90 x 60 x 20 mm block that needs two setups.

Top: a rounded rectangular pocket, a round pocket and four through holes.
Bottom: a rounded rectangular pocket and four blind holes.
Faces on both sides are surfaced from oversize stock.
"""
import sys
from build123d import Align, Box, Cylinder, Plane, Pos, RectangleRounded, Circle, extrude, export_step

L, W, T = 90, 60, 20
BOTTOM = (Align.CENTER, Align.CENTER, Align.MIN)

part = Box(L, W, T, align=BOTTOM)
# Top side
part -= extrude(Plane.XY.offset(T) * Pos(-15, 0) * RectangleRounded(40, 26, 5), amount=-6)
part -= extrude(Plane.XY.offset(T) * Pos(25, 0) * Circle(10), amount=-8)
for x in (-38, 38):
    for y in (-23, 23):
        part -= Pos(x, y, -1) * Cylinder(3.3, T + 2, align=BOTTOM)
# Bottom side
part -= extrude(Plane.XY * Pos(-5, 0) * RectangleRounded(36, 30, 4), amount=5)
for x in (-34, 34):
    for y in (-15, 15):
        part -= Pos(x, y, 0) * Cylinder(2.5, 8, align=BOTTOM)

export_step(part, sys.argv[1] if len(sys.argv) > 1 else "two-sided-block.step")
print(part.volume)
