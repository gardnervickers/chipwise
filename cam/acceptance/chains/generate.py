"""Generate and verify the independent four-feature CAM coupon (mm).

Check: cad step dfm challenge.step --process cnc --material aluminum --axes 3 --tools 6
"""
from math import isclose, pi
from pathlib import Path

import build123d as bd

OUTPUT = Path(__file__).with_name("challenge.step")


def model():
    """Return the finished coupon in stock-top work coordinates."""
    stock = bd.Pos(0, 0, -16) * bd.Box(
        110, 72, 16, align=(bd.Align.MIN, bd.Align.MIN, bd.Align.MIN)
    )
    pocket = bd.Pos(30, 46, -5) * bd.extrude(
        bd.RectangleRounded(38, 24, 5), amount=6
    )
    slot = bd.Pos(75, 48, -8) * bd.extrude(
        bd.SlotOverall(34, 12, rotation=25), amount=9
    )
    recess = bd.Pos(111, 16, -4) * bd.extrude(
        bd.RectangleRounded(36, 16, 5), amount=5
    )
    drills = [
        bd.Pos(x, y, -17)
        * bd.Cylinder(3, 18, align=(bd.Align.CENTER, bd.Align.CENTER, bd.Align.MIN))
        for x, y in [(24, 16), (51, 17)]
    ]

    finished = stock - pocket - slot - recess - drills[0] - drills[1]
    finished.label = "Four-feature milling coupon"
    return finished


def verify(part):
    """Check analytic dimensions and sample solid membership on either side of floors."""
    solids = part.solids()
    assert len(solids) == 1 and solids[0].is_valid
    solid = solids[0]
    bounds = solid.bounding_box()
    expected_bounds = (0, 0, -16, 110, 72, 0)
    assert all(
        isclose(actual, expected, abs_tol=1e-7)
        for actual, expected in zip((*bounds.min, *bounds.max), expected_bounds)
    )
    assert isclose(solid.volume, 119660 - 751 * pi, abs_tol=1e-6)
    for x, y, floor in [(30, 46, -5), (75, 48, -8), (109, 16, -4)]:
        assert not solid.is_inside((x, y, floor + 0.01))
        assert solid.is_inside((x, y, floor - 0.01))
    for x, y in [(24, 16), (51, 17)]:
        assert not solid.is_inside((x, y, -15.99))
        assert solid.is_inside((x + 3.01, y, -15.99))
    assert solid.is_inside((109, 7, -2))
    assert solid.is_inside((92, 16, -2))
    assert not solid.is_inside((109.999, 16, -2))


if __name__ == "__main__":
    coupon = model()
    verify(coupon)
    assert bd.export_step(coupon, OUTPUT)
    imported = bd.import_step(OUTPUT)
    verify(imported)
    print(f"{OUTPUT}: one valid solid, {imported.volume:.6f} mm³ after STEP round-trip")
