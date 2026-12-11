"""Write saddle.step with exact bilinear patches and shared straight edges."""

from functools import cache
from math import dist
from pathlib import Path


def write_saddle(path: Path) -> None:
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

    @cache
    def edge(start, end):
        length = dist(start, end)
        tangent = tuple((b - a) / length for a, b in zip(start, end))
        vector = record(f"VECTOR('',{direction(tangent)},1.0)")
        line = record(f"LINE('',{point(start)},{vector})")
        return record(f"EDGE_CURVE('',{vertex(start)},{vertex(end)},{line},.T.)")

    def bound(polygon):
        boundary = []
        for start, end in zip(polygon, polygon[1:] + polygon[:1]):
            vertices = sorted((start, end))
            forward = ".T." if start == vertices[0] else ".F."
            boundary.append(record(f"ORIENTED_EDGE('',*,*,{edge(*vertices)},{forward})"))
        loop = record(f"EDGE_LOOP('',{refs(boundary)})")
        return record(f"FACE_OUTER_BOUND('',{loop},.T.)")

    def placement(origin, normal, u):
        return record(f"AXIS2_PLACEMENT_3D('',{point(origin)},{direction(normal)},{direction(u)})")

    def plane_face(name, polygon, normal, u):
        plane = record(f"PLANE('',{placement(polygon[0], normal, u)})")
        return record(f"ADVANCED_FACE('{name}',({bound(polygon)}),{plane},.T.)")

    def top_face(name, polygon):
        low_left, low_right, high_right, high_left = polygon
        # The first index increases with u (+X), the second with v (+Y).
        poles = refs(
            refs(point(p) for p in pair)
            for pair in [(low_left, high_left), (low_right, high_right)]
        )
        surface = record(
            f"B_SPLINE_SURFACE_WITH_KNOTS('',1,1,{poles},.UNSPECIFIED.,"
            ".F.,.F.,.F.,(2,2),(2,2),(0.0,1.0),(0.0,1.0),.UNSPECIFIED.)"
        )
        return record(f"ADVANCED_FACE('{name}',({bound(polygon)}),{surface},.T.)")

    perimeter = [(-5, -5), (0, -5), (5, -5), (5, 5), (0, 5), (-5, 5)]
    a, b, c, d, e, f = [(x, y, x * y / 25) for x, y in perimeter]
    sw, se, ne, nw = [(x, y, -3) for x, y in (perimeter[i] for i in [0, 2, 3, 5])]
    faces = [
        top_face("saddle-left", (a, b, e, f)),
        top_face("saddle-right", (b, c, d, e)),
        plane_face("south", (sw, se, c, b, a), (0, -1, 0), (1, 0, 0)),
        plane_face("east", (se, ne, d, c), (1, 0, 0), (0, 1, 0)),
        plane_face("north", (ne, nw, f, e, d), (0, 1, 0), (-1, 0, 0)),
        plane_face("west", (nw, sw, a, f), (-1, 0, 0), (0, -1, 0)),
        plane_face("bottom", (sw, nw, ne, se), (0, 0, -1), (1, 0, 0)),
    ]
    shell = record(f"CLOSED_SHELL('',{refs(faces)})")
    solid = record(f"MANIFOLD_SOLID_BREP('saddle',{shell})")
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
    product = record(f"PRODUCT('saddle','saddle','',({product_context}))")
    formation = record(f"PRODUCT_DEFINITION_FORMATION('','',{product})")
    design = record(f"PRODUCT_DEFINITION_CONTEXT('part definition',{application},'design')")
    definition = record(f"PRODUCT_DEFINITION('design','',{formation},{design})")
    product_shape = record(f"PRODUCT_DEFINITION_SHAPE('','',{definition})")
    record(f"SHAPE_DEFINITION_REPRESENTATION({product_shape},{shape})")

    header = """ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Two bilinear saddle patches in millimetres'),'2;1');
FILE_NAME('saddle','',(''),(''),'make_saddle.py','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
"""
    data = "".join(f"#{index}={entity};\n" for index, entity in enumerate(entities, 1))
    path.write_text(header + data + "ENDSEC;\nEND-ISO-10303-21;\n", encoding="ascii")


if __name__ == "__main__":
    write_saddle(Path(__file__).with_name("saddle.step"))
