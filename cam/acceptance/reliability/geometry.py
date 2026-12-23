"""Analytic drawing and portable STEP generation for the machining requests."""
from math import acos, cos, pi, radians, sin, sqrt
import re

import numpy as np


def bounds(case):
    if case["family"] == "wrapped":
        length, radius = case["blank"]
        return np.array([[0, -radius, -radius], [length, radius, radius]])
    length, width, height = case["blank"]
    if case["family"] == "indexed":
        return np.array([[0, -width / 2, -height / 2], [length, width / 2, height / 2]])
    return np.array([[0, 0, -height], [length, width, 0]])


def blank_measures(case):
    if case["family"] == "wrapped":
        length, radius = case["blank"]
        return (2 * radius, length), pi * radius**2 * length
    return (), float(np.prod(case["blank"]))


def rotate_x(points, degrees):
    points = np.asarray(points)
    angle = np.deg2rad(degrees)
    c, s = np.cos(angle), np.sin(angle)
    x, y, z = np.moveaxis(points, -1, 0)
    return np.stack((np.broadcast_to(x, np.shape(c * y)), c * y - s * z,
                     s * y + c * z), axis=-1)


def axes_xy(feature, xy):
    u, v = np.moveaxis(np.asarray(xy) - feature["xy"], -1, 0)
    angle = radians(feature.get("angle", 0))
    return cos(angle) * u + sin(angle) * v, -sin(angle) * u + cos(angle) * v


def profile_distance(feature, xy):
    """Signed distance to a vertical opening, including explicit islands."""
    u, v = axes_xy(feature, xy)
    shape, size = feature["shape"], feature["size"]
    if shape == "pocket":
        w, h = size
        r = feature["radius"]
        a, b = abs(u) - w / 2 + r, abs(v) - h / 2 + r
        distance = np.hypot(np.maximum(a, 0), np.maximum(b, 0)) + np.minimum(np.maximum(a, b), 0) - r
        for cx, cy, radius in feature.get("islands", ()):
            dx, dy = np.moveaxis(np.asarray(xy) - [cx, cy], -1, 0)
            distance = np.maximum(distance, radius - np.hypot(dx, dy))
        return distance
    if shape == "slot":
        length, width = size
        return np.hypot(np.maximum(abs(u) - (length - width) / 2, 0), v) - width / 2
    if shape == "bore":
        return np.hypot(u, v) - size[0] / 2
    if shape == "dish":
        return np.hypot(u, v) - sqrt(size[0]**2 - (size[0] + feature["floor"])**2)
    if shape == "trough":
        length, radius = size
        return np.maximum(abs(u) - length / 2, abs(v) - sqrt(radius**2 - (radius + feature["floor"])**2))
    raise ValueError(f"No planar profile for {shape}")


def top_height(case, feature):
    if case["family"] != "indexed":
        return 0
    _, width, height = case["blank"]
    return width / 2 if feature.get("index", 0) % 180 else height / 2


def floor_height(feature, xy):
    """Height in the cutting chart. Outside curved domains use the circle equator."""
    u, v = axes_xy(feature, xy)
    height = feature["floor"]
    if feature["shape"] == "dish":
        r = feature["size"][0]
        return height + r - np.sqrt(np.maximum(r**2 - u**2 - v**2, 0))
    if feature["shape"] == "trough":
        r = feature["size"][1]
        return height + r - np.sqrt(np.maximum(r**2 - v**2, 0))
    sx, sy = feature.get("slope", (0, 0))
    return height + sx * u + sy * v


def sector_distance(feature, points):
    """Axial and angular wall distance in millimetres at the part radius."""
    x, y, z = np.moveaxis(np.asarray(points), -1, 0)
    angle = np.rad2deg(np.arctan2(-y, z))
    delta = (angle - feature["angle"] + 180) % 360 - 180
    return np.maximum(abs(x - feature["xy"][0]) - feature["size"][0] / 2,
                      np.deg2rad(abs(delta) - feature["size"][1] / 2) * np.hypot(y, z))


def cylinder(bd, radius, length):
    return bd.Pos(length / 2, 0, 0) * bd.Rot(0, 90, 0) * bd.Cylinder(radius, length)


def cavity(bd, case, feature):
    shape, size, (x, y), floor = (feature[key] for key in ("shape", "size", "xy", "floor"))
    if shape == "sector":
        length, sweep = size
        radius = case["blank"][1]
        half = radians(sweep / 2)
        # Extend the cutting wedge past the bar at both angular edges.
        extent = (radius + 2) / cos(half)
        dy, dz = extent * sin(half), extent * cos(half)
        triangle = bd.Plane.YZ * bd.Polygon((0, 0), (-dy, dz), (dy, dz), align=None)
        wedge = bd.extrude(triangle, amount=length, dir=(1, 0, 0))
        solid = wedge - cylinder(bd, floor, length)
        volume = pi * (radius**2 - floor**2) * length * sweep / 360
        return bd.Pos(x - length / 2, 0, 0) * bd.Rot(feature["angle"], 0, 0) * solid, volume
    if shape == "dish":
        radius = size[0]
        cap = -floor
        return (bd.Pos(x, y, radius + floor) * bd.Sphere(radius),
                pi * cap**2 * (radius - cap / 3))
    if shape == "trough":
        length, radius = size
        offset = radius + floor
        area = radius**2 * acos(offset / radius) - offset * sqrt(radius**2 - offset**2)
        solid = bd.Pos(-length / 2, 0, offset) * cylinder(bd, radius, length)
        return bd.Pos(x, y, 0) * bd.Rot(0, 0, feature["angle"]) * solid, area * length

    top = top_height(case, feature)
    if shape == "pocket":
        w, h = size
        r = feature["radius"]
        profile = bd.RectangleRounded(w, h, r)
        area = w * h - (4 - pi) * r**2
        for cx, cy, radius in feature.get("islands", ()):
            profile -= bd.Pos(cx - x, cy - y) * bd.Circle(radius)
            area -= pi * radius**2
    elif shape == "slot":
        length, width = size
        profile = bd.SlotOverall(length, width, rotation=feature["angle"])
        area = (length - width) * width + pi * (width / 2)**2
    elif shape == "bore":
        radius = size[0] / 2
        profile = bd.Circle(radius)
        area = pi * radius**2
    else:
        raise ValueError(f"Unknown cavity shape {shape}")
    if "slope" in feature:
        sx, sy = feature["slope"]
        outer = bd.Pos(0, 0, floor - 10) * bd.extrude(profile, amount=top - floor + 12)
        plane = bd.Plane(origin=(0, 0, floor), z_dir=(-sx, -sy, 1))
        tool = plane * bd.Box(100, 100, 25, align=(bd.Align.CENTER, bd.Align.CENTER, bd.Align.MIN))
        solid = outer & tool
    else:
        solid = bd.Pos(0, 0, floor) * bd.extrude(profile, amount=top - floor + 1)
    placed = bd.Rot(-feature.get("index", 0), 0, 0) * bd.Pos(x, y, 0) * solid
    return placed, area * (top - floor)


def generate(case, path):
    # CAD is only needed when freezing source geometry. The runner and oracle do
    # not consult OCC or the production geometry implementation.
    import build123d as bd
    diam_length, volume = blank_measures(case)
    box = bounds(case)
    if diam_length:
        diameter, length = diam_length
        part = cylinder(bd, diameter / 2, length)
    else:
        part = bd.Pos(*box.mean(axis=0)) * bd.Box(*(box[1] - box[0]))
    for feature in case["features"]:
        void, removed = cavity(bd, case, feature)
        part -= void
        volume -= removed
    if not bd.export_step(part, path):
        raise ValueError("STEP export failed")
    # Remove wall-clock and local author metadata from the OCCT header.
    text = path.read_text()
    stable, replacements = re.subn(r"FILE_NAME\(.*?\);",
        f"FILE_NAME('{case['id']}.step','2000-01-01T00:00:00',(''),(''),'OCCT','','');",
        text, count=1, flags=re.S)
    if replacements != 1:
        raise ValueError("Unknown STEP header")
    path.write_text(stable)
    restored = bd.import_step(path)
    bb = restored.bounding_box()
    if len(restored.solids()) != 1 or not restored.is_valid:
        raise ValueError("STEP round trip was not one valid solid")
    if not np.allclose([tuple(bb.min), tuple(bb.max)], box, atol=.001, rtol=0):
        raise ValueError("STEP round trip bounds disagreed with drawing")
    if abs(restored.volume - volume) > .0001:
        raise ValueError(f"STEP and analytic volumes differ: {restored.volume} vs {volume}")
    return volume
