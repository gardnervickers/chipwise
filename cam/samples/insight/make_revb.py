"""Generate bracket-revB.step from the acceptance bracket with build123d 0.13."""

from pathlib import Path

import build123d as bd


def main():
    root = Path(__file__).resolve().parent
    part = bd.import_step(root.parent / "bracket.step")
    bottom = (bd.Align.CENTER, bd.Align.CENTER, bd.Align.MIN)

    # Overlap the old bore with a plug, then move the 4.2 mm tap-drill 3 mm in Y.
    part += bd.Pos(38, 20, 2.9) * bd.Cylinder(2.2, 12.1, align=bottom)
    part -= bd.Pos(38, 23, 3) * bd.Cylinder(2.1, 13, align=bottom)

    # Enlarge one through bore and add a blind one away from neighbouring cuts.
    part -= bd.Pos(55, -25, -1) * bd.Cylinder(3.2, 10, align=bottom)
    part -= bd.Pos(11, 12, 18) * bd.Cylinder(2.25, 8, align=bottom)

    assert part.is_valid and len(part.solids()) == 1
    sizes = part.bounding_box().size
    assert all(abs(actual - expected) < 1e-5 for actual, expected in zip(sizes, (120, 80, 25)))
    bd.export_step(part, root / "bracket-revB.step")


if __name__ == "__main__":
    main()
