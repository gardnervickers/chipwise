"""Four-axis trial solids. The A axis runs along +X through Y0 Z0, in mm."""
from math import radians, sin, cos, isclose, pi
from pathlib import Path

import build123d as b

ROOT = Path(__file__).parent


def bar(radius, length):
    return b.Pos(length / 2, 0, 0) * b.Rot(0, 90, 0) * b.Cylinder(radius, length)


def recess(x, floor, angle, length, width):
    tool = b.extrude(b.RectangleRounded(length, width, 5), amount=24)
    return b.Rot(angle, 0, 0) * b.Pos(x, 0, floor) * tool


def sector(x, length, angle, sweep, floor):
    half = radians(sweep / 2)
    dy, dz = 50 * sin(half), 50 * cos(half)
    wedge = b.Plane.YZ * b.Polygon((0, 0), (-dy, dz), (dy, dz), align=None)
    prism = b.extrude(wedge, amount=length, dir=(1, 0, 0))
    return b.Rot(angle, 0, 0) * b.Pos(x, 0, 0) * (prism - bar(floor, length))


def selector():
    body = bar(21, 76)
    # Equal pockets, one non-cardinal index. The third floor is coaxial.
    for angle in (0, 120):
        body -= recess(23, 15, angle, 22, 22)
    return body - sector(44, 20, 0, 80, 18)


def distributor():
    body = bar(21, 76)
    for x, angle in [(12, 45), (42, 225)]:
        body -= sector(x, 22, angle, 120, 17)
    assert isclose(body.volume, pi * (21**2 * 76 - 44 * (21**2 - 17**2) / 3), rel_tol=1e-7)
    return body


def bridged_blank():
    # Two sacrificial end pads. Each has two 4 x 2 mm bridges to the part.
    body = b.Pos(46, 0, 0) * b.Box(44, 28, 24)
    for direction in (-1, 1):
        for y in (-7, 7):
            body += b.Pos(46 + direction * 28, y, 0) * b.Box(12, 4, 2)
        body += b.Pos(46 + direction * 40, 0, 0) * b.Box(12, 32, 32)
    # A cutter approaching along Z can clear between the bridges without
    # demanding sharp internal corners at either attachment.
    roots = [edge for edge in body.edges().filter_by(b.Axis.Z) if isclose(edge.length, 2)]
    assert len(roots) == 16
    return b.fillet(roots, radius=2.25)


def bridge():
    # A plain bar isolates relief access from recess selection. Looking along
    # Y now exposes the tab roots that the carrier presents along Z.
    return b.Rot(90, 0, 0) * bridged_blank()


def carrier():
    body = bridged_blank()
    body -= recess(46, 6, 0, 28, 16)
    body -= recess(46, 9, 90, 20, 12)
    body -= recess(46, 8, 180, 24, 14)
    return body


if __name__ == "__main__":
    for name, make in [('selector', selector), ('distributor', distributor), ('carrier', carrier), ('bridge', bridge)]:
        solid = make()
        path = ROOT / f"rotary-{name}.step"
        assert b.export_step(solid, path)
        check = b.import_step(path)
        assert check.is_valid and len(check.solids()) == 1
        assert isclose(check.volume, solid.volume, rel_tol=1e-7)
        print(path.name, check.bounding_box().size, round(check.volume, 3))
