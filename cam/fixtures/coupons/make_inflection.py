"""Write square polynomial STEP coupons with exact shared trim edges."""

from functools import cache
from math import dist
from pathlib import Path


def write_surface(path: Path, net=None) -> None:
    entities = []

    def record(entity):
        entities.append(entity)
        return f"#{len(entities)}"

    def refs(values):
        return "(" + ",".join(values) + ")"

    def xyz(coordinates):
        return refs(str(float(value)) for value in coordinates)

    @cache
    def point(position):
        return record(f"CARTESIAN_POINT('',{xyz(position)})")

    @cache
    def direction(vector):
        return record(f"DIRECTION('',{xyz(vector)})")

    @cache
    def vertex(position):
        return record(f"VERTEX_POINT('',{point(position)})")

    def row(x):
        # y = -5 + 10t has evenly spaced poles. The cubic z(y) has
        # endpoint values -0.45, 0.45 and dz/dt = 5.4 at both ends.
        return (
            (x, -5, -0.45),
            (x, -5 / 3, 1.35),
            (x, 5 / 3, -1.35),
            (x, 5, 0.45),
        )

    net = net or [row(-5), row(5)]
    west, east = net[0], net[-1]
    edges = [west, east, *[tuple(col[i] for col in net) for i in (0, -1)]]
    curved = {(p[0], p[-1]): p for p in edges if len(p) > 2}

    @cache
    def edge(start, end):
        if poles := curved.get((start, end)):
            n = len(poles)
            control = refs(point(pole) for pole in poles)
            curve = record(
                f"B_SPLINE_CURVE_WITH_KNOTS('',{n-1},{control},.UNSPECIFIED.,"
                f".F.,.F.,({n},{n}),(0.0,1.0),.UNSPECIFIED.)"
            )
        else:
            length = dist(start, end)
            tangent = tuple((b - a) / length for a, b in zip(start, end))
            vector = record(f"VECTOR('',{direction(tangent)},1.0)")
            curve = record(f"LINE('',{point(start)},{vector})")
        return record(f"EDGE_CURVE('',{vertex(start)},{vertex(end)},{curve},.T.)")

    def face(name, polygon, surface):
        boundary = []
        for start, end in zip(polygon, polygon[1:] + polygon[:1]):
            canonical = sorted((start, end))
            forward = ".T." if start == canonical[0] else ".F."
            boundary.append(record(f"ORIENTED_EDGE('',*,*,{edge(*canonical)},{forward})"))
        loop = record(f"EDGE_LOOP('',{refs(boundary)})")
        bound = record(f"FACE_OUTER_BOUND('',{loop},.T.)")
        return record(f"ADVANCED_FACE('{name}',({bound}),{surface},.T.)")

    def placement(origin, normal, u):
        return record(f"AXIS2_PLACEMENT_3D('',{point(origin)},{direction(normal)},{direction(u)})")

    def plane_face(name, polygon, normal, u):
        plane = record(f"PLANE('',{placement(polygon[0], normal, u)})")
        return face(name, polygon, plane)

    # Control-net columns follow +Y, with one column at either X endpoint.
    control = refs(refs(point(pole) for pole in column) for column in net)
    m, n = len(net), len(west)
    top = record(
        f"B_SPLINE_SURFACE_WITH_KNOTS('',{m-1},{n-1},{control},.UNSPECIFIED.,"
        f".F.,.F.,.F.,({m},{m}),({n},{n}),(0.0,1.0),(0.0,1.0),.UNSPECIFIED.)"
    )
    a, b, c, d = west[0], east[0], east[-1], west[-1]
    sw, se, ne, nw = [(x, y, -3) for x, y, _ in (a, b, c, d)]
    faces = [
        face("inflection-top", (a, b, c, d), top),
        plane_face("south", (sw, se, b, a), (0, -1, 0), (1, 0, 0)),
        plane_face("east", (se, ne, c, b), (1, 0, 0), (0, 1, 0)),
        plane_face("north", (ne, nw, d, c), (0, 1, 0), (-1, 0, 0)),
        plane_face("west", (nw, sw, a, d), (-1, 0, 0), (0, -1, 0)),
        plane_face("bottom", (sw, nw, ne, se), (0, 0, -1), (1, 0, 0)),
    ]
    shell = record(f"CLOSED_SHELL('',{refs(faces)})")
    solid = record(f"MANIFOLD_SOLID_BREP('inflection',{shell})")
    frame = placement((0, 0, 0), (0, 0, 1), (1, 0, 0))
    length = record("(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))")
    angle = record("(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))")
    context = record(
        f"(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT(({length},{angle})) "
        "REPRESENTATION_CONTEXT('',''))"
    )
    shape = record(f"ADVANCED_BREP_SHAPE_REPRESENTATION('',({frame},{solid}),{context})")
    application = record("APPLICATION_CONTEXT('mechanical design')")
    product_context = record(f"PRODUCT_CONTEXT('',{application},'mechanical')")
    product = record(f"PRODUCT('inflection','inflection','',({product_context}))")
    formation = record(f"PRODUCT_DEFINITION_FORMATION('','',{product})")
    design = record(f"PRODUCT_DEFINITION_CONTEXT('part definition',{application},'design')")
    definition = record(f"PRODUCT_DEFINITION('design','',{formation},{design})")
    product_shape = record(f"PRODUCT_DEFINITION_SHAPE('','',{definition})")
    record(f"SHAPE_DEFINITION_REPRESENTATION({product_shape},{shape})")

    header = """ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('An extruded cubic with a cross-row inflection in millimetres'),'2;1');
FILE_NAME('inflection','',(''),(''),'make_inflection.py','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
"""
    if path.stem != "inflection":
        header = header.replace("An extruded cubic with a cross-row inflection", "A quadratic patch")
        header = header.replace("'inflection'", repr(path.stem))
        entities = [e.replace("inflection", path.stem) for e in entities]
    data = "".join(f"#{index}={entity};\n" for index, entity in enumerate(entities, 1))
    path.write_text(header + data + "ENDSEC;\nEND-ISO-10303-21;\n", encoding="ascii")


if __name__ == "__main__":
    write_surface(Path(__file__).with_name("inflection.step"))
    # Quadratic Bernstein coefficients for z = k(x + b*y)^2 + l(x + b*y).
    for name, k, b, l in [
        ("trough", 0.014, 1, 0),
        ("crown", -0.014, -1, 0),
        ("ramp", 0, 1, 0.16),
        ("bank", 0, -1, 0.09),
        ("skew", -0.019, 0.5, 0.04),
        ("channel", 0.04, 0, 0.05),
        ("bevel", 0, -0.7, 0.12),
        ("incline", 0, 1, -0.11),
        ("flute", 0.006, -1, 0.06),
    ]:
        def pole(x, y):
            square = (2*x*x-25) + 2*b*x*y + b*b*(2*y*y-25)
            return (x, y, k*square + l*(x+b*y))

        knots = (-5, 0, 5)
        write_surface(Path(__file__).with_name(name+".step"),
                      [[pole(x, y) for y in knots] for x in knots])
