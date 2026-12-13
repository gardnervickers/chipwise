"""Single-sided fixture insert. Dimensions and elevations in millimetres."""
import build123d as bd
from cad import model


def rounded(x0, y0, x1, y1, radius, z, top):
    face = bd.RectangleRounded(x1 - x0, y1 - y0, radius)
    return bd.Pos((x0 + x1) / 2, (y0 + y1) / 2, z) * bd.extrude(face, amount=top - z)


@model
def plate():
    width, height, top = 88, 58, 18
    body = bd.Box(width, height, top, align=(bd.Align.MIN,) * 3)
    # Two nested levels with an eccentric locating boss. Leave a four mm shelf.
    bowl = rounded(11, 7, 55, 51, 7, 13, top + 1)
    bowl += rounded(15, 11, 51, 47, 4, 6, top + 1)
    boss = bd.Pos(29, 29, top / 2) * bd.Cylinder(7, top + 4)
    body -= bowl - boss
    # A narrow closed keyway and an edge relief with a genuinely open entry.
    body -= rounded(62, 10, 70, 48, 3, 11, top + 1)
    body -= rounded(75, 17, width + 7, 41, 5, 9, top + 1)
    for x in (6, width - 6):
        for y in (6, height - 6):
            body -= bd.Pos(x, y, top / 2) * bd.Cylinder(2.75, top + 2)
    assert body.is_valid and len(body.solids()) == 1
    body.label = "Locating plate"
    body.color = "#7896ae"
    return body


if __name__ == "__main__":
    plate()
