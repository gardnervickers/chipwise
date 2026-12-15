"""Generate the blind 3-axis trials. All dimensions in mm, underside at Z0."""
from pathlib import Path

import build123d as b

ROOT = Path(__file__).parent
MIN = (b.Align.MIN,) * 3


def block(x, y, z, w, h, t):
    return b.Pos(x, y, z) * b.Box(w, h, t, align=MIN)


def bore(x, y, z, r, top):
    return b.Pos(x, y, (z + top) / 2) * b.Cylinder(r, top - z)


def pocket(x, y, w, h, r, floor, top):
    face = b.RectangleRounded(w, h, r)
    return b.Pos(x, y, floor) * b.extrude(face, amount=top - floor)


def comb():
    part = block(0, 0, 0, 112, 72, 18)
    # Open U slots. The last opening faces the opposite side.
    for x, y, width, floor, rear in [
        (20, 36, 12, 7, False), (40, 36, 8, 7, False),
        (58, 43, 8, 10, False), (79, 26, 12, 7, True),
    ]:
        lo, hi = (y, 76) if rear else (-4, y)
        cut = block(x - width / 2, lo, floor, width, hi - lo, 20)
        part -= cut + bore(x, y, floor, width / 2, 20)
    slot = b.SlotOverall(37, 8, rotation=14)
    part -= b.Pos(36, 56, 13) * b.extrude(slot, amount=7)
    for x in (7, 105):
        for y in (8, 64):
            part -= bore(x, y, -1, 3, 20)
    part -= pocket(102, 36, 26, 22, 5, 12, 20)
    return part


def carrier():
    part = block(0, 0, 0, 120, 78, 22)
    for x in (35, 85):
        part -= bore(x, 39, -1, 11, 23)
        part -= bore(x, 39, 15, 16, 23)
    for y in (10, 68):
        for x in (10, 60, 110):
            part -= bore(x, y, -1, 3, 24)
            if x == 60:
                part -= bore(x, y, -1, 6, 5)
            else:
                part -= bore(x, y, 16, 6, 24)
    part -= pocket(60, 39, 14, 32, 4, 17, 24)
    for y in (31, 47):
        part -= bore(60, y, 8, 3, 24)
    # Deliberately asymmetric rear anti-rotation key.
    part -= pocket(26, 61, 24, 8, 3.5, -1, 3)
    return part


def cooler():
    part = block(0, 0, 0, 132, 88, 16)
    # Four connected lanes. The inside turn radius is 4 mm.
    cut = block(24, 12, 7, 84, 10, 11)
    for i in range(3):
        x, y = (108 if i % 2 == 0 else 24), 26 + i * 18
        arc = bore(x, y, 7, 14, 18) - bore(x, y, 6, 4, 19)
        half = block(x if x == 108 else x - 16, y - 15, 6, 16, 30, 14)
        cut += arc & half
        cut += block(24, y + 4, 7, 84, 10, 11)
    for y in (17, 71):
        cut += bore(24, y, 7, 5, 18)
    part -= cut
    for y in (17, 71):
        part -= bore(24, y, -1, 3, 18)
    for x in (7, 66, 125):
        for y in (6, 82):
            part -= bore(x, y, -1, 2.75, 18)
    return part


def die():
    part = block(0, 0, 0, 126, 84, 24)
    tray = pocket(63, 42, 100, 60, 9, 19, 26)
    # Two spherical caps and an eccentric locating pad in one recessed land.
    part -= tray - bore(64, 57, 18, 6, 27)
    for x, y, r, sag in [(37, 39, 24, 12), (88, 44, 28, 8)]:
        part -= b.Pos(x, y, 19 + r - sag) * b.Sphere(r)
    part -= bore(64, 57, 12, 2.5, 25)
    for x in (8, 118):
        for y in (8, 76):
            part -= bore(x, y, -1, 3, 26)
    return part


PARTS = {"guide-comb": comb, "bearing-carrier": carrier,
         "return-plate": cooler, "forming-die": die}

if __name__ == "__main__":
    for name, make in PARTS.items():
        shape = make().clean()
        assert shape.is_valid and len(shape.solids()) == 1
        path = ROOT / f"{name}.step"
        b.export_step(shape, path)
        saved = b.import_step(path)
        assert saved.is_valid and len(saved.solids()) == 1
        assert abs(shape.volume - saved.volume) < 1e-4
        print(name, len(saved.faces()), saved.volume, flush=True)
