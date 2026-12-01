# /// script
# requires-python = ">=3.13"
# dependencies = ["build123d==0.11.1", "numpy==2.5.4", "shapely==2.2.0"]
# ///
"""Regenerate the geometry in bracket.js with 'uv run project_bracket.py'."""
import json
from math import pi
from pathlib import Path

import build123d as bd
import numpy as np
from shapely import LineString, Point, Polygon, STRtree, unary_union
from shapely.geometry import GeometryCollection

HERE = Path(__file__).resolve().parent
SAMPLE = HERE.parents[2] / "samples/bracket.step"
FEATURES = {
    "pocket": [4, 6, 8, 22], "slot": [30, 31, 32, 33, 34, 39], "round": [20, 21],
    "hole1": [18], "hole2": [19], "small1": [40, 43], "small2": [41, 44],
    "small3": [42, 45], "counter1": [16, 35, 37], "counter2": [17, 36, 38],
}
FLOORS = {6, 39, 21, 37, 38, 43, 44, 45}
SHADES = {
    0: "left", 1: "leftRound", 5: "frontRound", 12: "front", 13: "rightRound",
    11: "top", 26: "shelf", 28: "low", 4: "far", 32: "far", 8: "near",
    33: "near", 22: "end", **dict.fromkeys(FLOORS, "floor"),
    **dict.fromkeys((2, 7, 9, 23, 24, 29), "bevel"),
}
EYE = np.array([-.58, -1, 2.2])
EYE /= np.linalg.norm(EYE)
RIGHT = np.cross([0, 0, 1], EYE)
RIGHT /= np.linalg.norm(RIGHT)
BASIS = 4.82 * np.array([RIGHT, -np.cross(EYE, RIGHT), EYE])


def project(xyz):
    return (np.array(xyz) - [0, 0, 12.5]) @ BASIS.T + [425, 373, 0]


def merge(polygons):
    if not polygons:
        return GeometryCollection()
    # Heal subpixel slivers from clipping independently sampled curved faces.
    merged = unary_union(polygons, grid_size=.0001)
    return merged.buffer(.012, join_style="mitre").buffer(-.012, join_style="mitre").simplify(.04)


def visible_surfaces(part):
    """Resolve depth at each overlapping pair. Disjoint triangles cannot exchange depth within their overlap."""
    faces = part.faces()
    part.tessellate(.025, .12)
    polygons, depths, depth_ranges, owners, fronts = [], [], [], [], []
    total = [[] for _ in faces]
    visible = [[] for _ in faces]

    for face_index, face in enumerate(faces):
        vertices, triangles = face.tessellate(.025, .12)
        xyz = np.array([list(vertex) for vertex in vertices])
        projected = project(xyz)
        for a, b, c in triangles:
            triangle = projected[[a, b, c]]
            polygon = Polygon(triangle[:, :2])
            if polygon.area < 1e-8:
                continue
            normal = np.cross(xyz[b] - xyz[a], xyz[c] - xyz[a])
            fronts.append(np.dot(normal, EYE) > 0)
            depths.append(np.linalg.solve(np.column_stack((triangle[:, :2], np.ones(3))), triangle[:, 2]))
            depth_ranges.append((triangle[:, 2].min(), triangle[:, 2].max()))
            owners.append(face_index)
            polygons.append(polygon)
            total[face_index].append(polygon)

    tree = STRtree(polygons)
    for i, polygon in enumerate(polygons):
        if not fronts[i]:
            continue
        blockers = []
        for j in tree.query(polygon):
            if i == j or not fronts[j] or depth_ranges[j][1] < depth_ranges[i][0] - 1e-6:
                continue
            overlap = polygon.intersection(polygons[j])
            if overlap.area < 1e-7:
                continue
            center = overlap.centroid
            if np.dot(depths[j] - depths[i], [center.x, center.y, 1]) > 1e-6:
                blockers.append(overlap)
        pixels = polygon.difference(unary_union(blockers))
        if pixels.area > 1e-8:
            visible[owners[i]].append(pixels)
    return list(map(merge, visible)), list(map(merge, total))


def coords(points):
    return " ".join(f"{x:.2f},{y:.2f}" for x, y in points)


def svg_path(geometry):
    if geometry.is_empty:
        return ""
    if geometry.geom_type == "Polygon":
        if geometry.area < .06:
            return ""
        rings = [geometry.exterior, *(h for h in geometry.interiors if Polygon(h).area > .05)]
        return " ".join("M" + coords(list(ring.coords)[:-1]) + "Z" for ring in rings)
    if geometry.geom_type == "LineString":
        return "M" + coords(geometry.coords)
    if hasattr(geometry, "geoms"):
        return " ".join(filter(None, map(svg_path, geometry.geoms)))
    return ""


def circular_rims(visible):
    bores = [("hole1", 55, -25, 8, 3, 28), ("hole2", 55, 25, 8, 3, 28),
             ("small1", 38, -20, 15, 2.1, 26), ("small2", 38, 0, 15, 2.1, 26),
             ("small3", 38, 20, 15, 2.1, 26), ("counter1", -30, -25, 25, 7.5, 11),
             ("counter2", 10, -25, 25, 7.5, 11)]
    rims = []
    for feature, x, y, z, radius, face in bores:
        angles = np.linspace(0, 2*pi, 120)
        rim = np.column_stack((x + radius*np.cos(angles), y + radius*np.sin(angles), np.full_like(angles, z)))
        line = LineString(project(rim)[:, :2]).intersection(visible[face].buffer(.32))
        rims.append(dict(part=feature, d=svg_path(line.simplify(.06))))
    return rims


def geometry():
    visible, total = visible_surfaces(bd.import_step(SAMPLE))
    shell = merge(visible)
    features = {i: name for name, indices in FEATURES.items() for i in indices}
    faces = [dict(face=i, part=features.get(i, "face"), shade=SHADES.get(i, "bore"), d=svg_path(v))
             for i, v in enumerate(visible) if v.area > .1]
    ghosts = []
    for feature, ids in FEATURES.items():
        front = merge([visible[i] for i in ids])
        for i in ids:
            if i not in FLOORS:
                hidden = total[i].difference(front.buffer(.18)).intersection(shell)
                if hidden.area > .15:
                    ghosts.append(dict(face=i, part=feature, d=svg_path(hidden)))

    # The tangent run stops at the open mouth and the sharp shoulder.
    chain = [[-59, -6, 25], [-59, -32, 25]]
    chain.extend([[-52 + 7*np.cos(a), -32 + 7*np.sin(a), 25] for a in np.linspace(pi, 1.5*pi, 30)])
    chain.append([30, -39, 25])
    cursor_points = {
        "pocket": [-46, 1.25, 15], "slot": [2, 25, 21], "round": [-24, 15, 19],
        "hole1": [55, -23.25, 5.9], "hole2": [55, 26.75, 5.9], "chain": [-19, -39, 25],
        "small1": [38, -18.1, 12.8], "small2": [38, 1.9, 12.8], "small3": [38, 21.9, 12.8],
        "counter1": [-30, -20, 19], "counter2": [10, -20, 19],
    }
    anchors = {key: project(point)[:2].round(3).tolist() for key, point in cursor_points.items()}
    for key, face in [("pocket", 6), ("slot", 39), ("hole1", 18), ("hole2", 19)]:
        assert visible[face].covers(Point(anchors[key])), f"{key} cursor misses face {face}"
    return dict(silhouette=svg_path(shell), faces=faces, ghosts=ghosts, rims=circular_rims(visible),
                chain=svg_path(LineString(project(chain)[:, :2])), anchors=anchors)


if __name__ == "__main__":
    target = HERE / "bracket.js"
    header, rest = target.read_text().split("  const projection = ", 1)
    _, renderer = rest.split(";\n\n  const neutral", 1)
    data = json.dumps(geometry(), indent=2).replace("\n", "\n  ")
    target.write_text(f"{header}  const projection = {data};\n\n  const neutral{renderer}")
