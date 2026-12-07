"""Make the L-pocket from the review in setup millimetres. No split at X40."""
from math import isclose, pi
from pathlib import Path
import build123d as bd

root = Path(__file__).parent
plate = bd.Pos(-5,-5,-12) * bd.Box(90,70,12,align=(bd.Align.MIN,)*3)
# The review drawing's upper-left Y0 is setup Y60, with +Y going up.
profile = bd.Polygon((0,0),(80,0),(80,26),(46,26),(46,60),(0,60),align=None)
cut = bd.Pos(0,0,-6) * bd.extrude(profile,amount=7)
island = bd.Pos(21,33,-6) * bd.Cylinder(8,6,align=(bd.Align.CENTER,bd.Align.CENTER,bd.Align.MIN))
part = (plate-cut)+island
part.label = 'L-pocket with island'
output = root/'L-pocket with island.step'
assert bd.export_step(part,output)
loaded = bd.import_step(output)
assert len(loaded.solids()) == 1 and loaded.is_valid
area = 80*60 - 34*34 - 64*pi
assert isclose(loaded.volume,90*70*12 - area*6,abs_tol=1e-5)
floors = [f for f in loaded.faces() if abs(f.center().Z+6)<1e-6 and abs(f.area-area)<1e-5]
assert len(floors)==1 and len(floors[0].wires())==2
print(output, 'one L-shaped floor, two wires, no X40 face split')
